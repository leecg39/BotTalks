//! OpenBot Local Scripts API client and Signed Webhook Routine notifier.

use crate::net_guard::{resolve_and_check_public, test_webhook_http_enabled, validate_webhook_url};
use base64::Engine;
use bottalks_core::auth::write_file_atomic_600;
use bottalks_core::error::{CoreError, CoreResult};
use bottalks_core::models::{deserialize_null_default, now_ms};
use bottalks_core::secret::SecretString;
use hmac::{Hmac, Mac};
use rand::RngCore;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::Sha256;
use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, UNIX_EPOCH};

pub const DEFAULT_EVENT_TYPE: &str = "bottalks.message";
pub const PING_EVENT_TYPE: &str = "bottalks.ping";

fn event_type_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[A-Za-z0-9._:-]{1,64}$").unwrap())
}

fn agent_id_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[A-Za-z0-9_.-]{1,80}$").unwrap())
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenBotWebhookConfig {
    pub url: String,
    pub secret: String,
    #[serde(
        default = "default_event_type",
        deserialize_with = "deserialize_null_default"
    )]
    pub event_type: String,
    #[serde(default)]
    pub updated_at: Option<i64>,
}

impl fmt::Debug for OpenBotWebhookConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenBotWebhookConfig")
            .field("url", &self.url)
            .field("secret", &"[REDACTED]")
            .field("event_type", &self.event_type)
            .field("updated_at", &self.updated_at)
            .finish()
    }
}

fn default_event_type() -> String {
    DEFAULT_EVENT_TYPE.to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenBotWebhookPublic {
    pub configured: bool,
    pub url: Option<String>,
    pub event_type: String,
    pub has_secret: bool,
    pub updated_at: Option<i64>,
}

impl OpenBotWebhookPublic {
    pub fn from_config(cfg: Option<&OpenBotWebhookConfig>) -> Self {
        match cfg {
            Some(c) if !c.url.is_empty() && !c.secret.is_empty() => Self {
                configured: true,
                url: Some(c.url.clone()),
                event_type: c.event_type.clone(),
                has_secret: true,
                updated_at: c.updated_at,
            },
            _ => Self {
                configured: false,
                url: None,
                event_type: DEFAULT_EVENT_TYPE.to_string(),
                has_secret: false,
                updated_at: None,
            },
        }
    }
}

pub fn sign_openbot_webhook(
    secret: &str,
    timestamp: &str,
    delivery_id: &str,
    raw_body: &str,
) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("HMAC accepts any key");
    mac.update(format!("{timestamp}.{delivery_id}.{raw_body}").as_bytes());
    format!("sha256={}", hex::encode(mac.finalize().into_bytes()))
}

pub fn make_delivery_id(prefix: &str) -> String {
    let mut bytes = [0u8; 12];
    rand::thread_rng().fill_bytes(&mut bytes);
    format!(
        "{prefix}_{}",
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
    )
}

pub fn validate_webhook_input(
    url: &str,
    secret_in: Option<&str>,
    event_type_in: Option<&str>,
    existing: Option<&OpenBotWebhookConfig>,
    allow_test_http: bool,
) -> CoreResult<OpenBotWebhookConfig> {
    let parsed = validate_webhook_url(url, allow_test_http)
        .ok_or_else(|| CoreError::bad("공개 HTTPS OpenBot 웹훅 주소를 넣어 주세요."))?;
    let secret = secret_in
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| existing.map(|e| e.secret.clone()))
        .ok_or_else(|| CoreError::bad("OpenBot 웹훅 서명 비밀키(Signing secret)를 넣어 주세요."))?;
    if secret.len() < 8 || secret.len() > 512 {
        return Err(CoreError::bad("서명 비밀키는 8~512자여야 합니다."));
    }
    let event_type = match event_type_in.map(str::trim).filter(|s| !s.is_empty()) {
        None => DEFAULT_EVENT_TYPE.to_string(),
        Some(et) if event_type_re().is_match(et) => et.to_string(),
        Some(_) => {
            return Err(CoreError::bad(
                "이벤트 종류는 영문·숫자와 . _ : - 만 최대 64자까지 쓸 수 있습니다.",
            ));
        }
    };
    Ok(OpenBotWebhookConfig {
        url: parsed.to_string(),
        secret,
        event_type,
        updated_at: Some(now_ms()),
    })
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct OpenBotWebhookState {
    #[serde(default)]
    pub seen: HashMap<String, usize>,
}

pub struct OpenBotWebhookStore {
    file: PathBuf,
    state_file: PathBuf,
    file_lock: Mutex<()>,
    test_http_override: AtomicBool,
}

impl OpenBotWebhookStore {
    pub fn new(home: &Path) -> Self {
        Self {
            file: home.join("openbot.json"),
            state_file: home.join("openbot-state.json"),
            file_lock: Mutex::new(()),
            test_http_override: AtomicBool::new(false),
        }
    }

    pub fn set_test_http(&self, enabled: bool) {
        self.test_http_override.store(enabled, Ordering::Relaxed);
    }

    pub fn allow_test_http(&self) -> bool {
        self.test_http_override.load(Ordering::Relaxed) || test_webhook_http_enabled()
    }

    fn read_unlocked(&self) -> Option<OpenBotWebhookConfig> {
        let raw = fs::read_to_string(&self.file).ok()?;
        let mut cfg: OpenBotWebhookConfig = serde_json::from_str(&raw).ok()?;
        if cfg.url.is_empty() || cfg.secret.is_empty() {
            return None;
        }
        if !event_type_re().is_match(cfg.event_type.trim()) {
            cfg.event_type = DEFAULT_EVENT_TYPE.to_string();
        }
        Some(cfg)
    }

    pub fn read(&self) -> Option<OpenBotWebhookConfig> {
        let _g = self.file_lock.lock().unwrap();
        self.read_unlocked()
    }

    pub fn save(
        &self,
        url: &str,
        secret: Option<&str>,
        event_type: Option<&str>,
        allow_test_http: bool,
    ) -> CoreResult<OpenBotWebhookPublic> {
        let _g = self.file_lock.lock().unwrap();
        let cfg = validate_webhook_input(
            url,
            secret,
            event_type,
            self.read_unlocked().as_ref(),
            allow_test_http,
        )?;
        let raw = serde_json::to_string(&cfg)
            .map_err(|e| CoreError::internal(format!("OpenBot 설정 직렬화 실패: {e}")))?;
        write_file_atomic_600(&self.file, raw.as_bytes())
            .map_err(|e| CoreError::internal(format!("OpenBot 설정 저장 실패: {e}")))?;
        Ok(OpenBotWebhookPublic::from_config(Some(&cfg)))
    }

    pub fn clear(&self) {
        let _g = self.file_lock.lock().unwrap();
        let _ = fs::remove_file(&self.file);
        let _ = fs::remove_file(&self.state_file);
    }

    pub fn status(&self) -> OpenBotWebhookPublic {
        OpenBotWebhookPublic::from_config(self.read().as_ref())
    }

    pub fn read_state(&self) -> OpenBotWebhookState {
        let _g = self.file_lock.lock().unwrap();
        fs::read_to_string(&self.state_file)
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default()
    }

    /// Atomically reads `seen[room_id]` (defaulting to `msg_len.saturating_sub(1)`) and advances
    /// the stored cursor to `msg_len` in `openbot-state.json` so concurrent bumps do not double-send.
    pub fn advance_seen(&self, room_id: &str, msg_len: usize) -> usize {
        let _g = self.file_lock.lock().unwrap();
        let mut st: OpenBotWebhookState = fs::read_to_string(&self.state_file)
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        let from = st
            .seen
            .get(room_id)
            .copied()
            .unwrap_or_else(|| msg_len.saturating_sub(1));
        let next = from.max(msg_len);
        if st.seen.get(room_id).copied() != Some(next) {
            st.seen.insert(room_id.to_string(), next);
            if let Ok(raw) = serde_json::to_string(&st) {
                let _ = write_file_atomic_600(&self.state_file, raw.as_bytes());
            }
        }
        from
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebhookTestResult {
    pub ok: bool,
    pub status: u16,
    pub delivery_id: String,
    pub message: String,
}

pub async fn post_openbot_webhook(
    cfg: &OpenBotWebhookConfig,
    payload: &Value,
    allow_test_http: bool,
) -> WebhookTestResult {
    post_openbot_webhook_with_id(cfg, payload, None, allow_test_http).await
}

pub async fn post_openbot_webhook_with_id(
    cfg: &OpenBotWebhookConfig,
    payload: &Value,
    delivery_id_override: Option<&str>,
    allow_test_http: bool,
) -> WebhookTestResult {
    let delivery_id = delivery_id_override
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| make_delivery_id("bt"));
    let ts = (now_ms() / 1000).to_string();
    let Some(u) = validate_webhook_url(&cfg.url, allow_test_http) else {
        return WebhookTestResult {
            ok: false,
            status: 0,
            delivery_id,
            message: "공개 HTTPS OpenBot 웹훅 주소를 넣어 주세요.".into(),
        };
    };
    let addrs = match resolve_and_check_public(&u, allow_test_http).await {
        Ok(addrs) => addrs,
        Err(e) => {
            return WebhookTestResult {
                ok: false,
                status: 0,
                delivery_id,
                message: e,
            };
        }
    };
    let raw_body = serde_json::to_string(payload).unwrap_or_else(|_| "{}".into());
    let sig = sign_openbot_webhook(&cfg.secret, &ts, &delivery_id, &raw_body);
    let mut builder = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none());
    if let Some(url::Host::Domain(host)) = u.host()
        && !addrs.is_empty()
    {
        builder = builder.resolve_to_addrs(host, &addrs);
    }
    let client = match builder.build() {
        Ok(c) => c,
        Err(e) => {
            return WebhookTestResult {
                ok: false,
                status: 0,
                delivery_id,
                message: format!("HTTP 클라이언트 오류: {e}"),
            };
        }
    };
    match client
        .post(u)
        .header("content-type", "application/json")
        .header("x-openbot-signature", sig)
        .header("x-openbot-timestamp", ts)
        .header("x-openbot-delivery-id", &delivery_id)
        .body(raw_body)
        .send()
        .await
    {
        Ok(resp) => {
            let status = resp.status().as_u16();
            let ok = resp.status().is_success();
            let message = if ok {
                "OpenBot 웹훅 연결을 확인했습니다.".into()
            } else if status == 401 || status == 403 {
                format!(
                    "서명 비밀키가 맞지 않습니다(HTTP {status}). OpenBot 루틴의 Signing secret을 다시 확인해 주세요."
                )
            } else if status == 404 {
                "웹훅 주소를 찾지 못했습니다(404). OpenBot 웹훅 루틴 URL을 확인해 주세요.".into()
            } else {
                format!("OpenBot 웹훅 응답 오류(HTTP {status}).")
            };
            WebhookTestResult {
                ok,
                status,
                delivery_id,
                message,
            }
        }
        Err(e) => {
            let why: String = e.to_string().chars().take(120).collect();
            WebhookTestResult {
                ok: false,
                status: 0,
                delivery_id,
                message: format!("OpenBot 웹훅에 닿지 못했습니다({why})"),
            }
        }
    }
}

pub async fn test_openbot_webhook(
    cfg: &OpenBotWebhookConfig,
    allow_test_http: bool,
) -> WebhookTestResult {
    let payload = json!({
        "type": PING_EVENT_TYPE,
        "data": {
            "ping": true,
            "app": "bottalks",
            "at": chrono::Utc::now().to_rfc3339(),
        },
    });
    let ping_id = make_delivery_id("bt_ping");
    post_openbot_webhook_with_id(cfg, &payload, Some(&ping_id), allow_test_http).await
}

// ---- Local Scripts OpenBot connection ----

pub fn openbot_automation_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("OPENBOT_AUTOMATION_DIR") {
        return PathBuf::from(dir);
    }
    let home = bottalks_core::config::default_home_dir();
    #[cfg(target_os = "macos")]
    {
        home.join("Library/Application Support/OpenBot/automation")
    }
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join("AppData/Roaming"))
            .join("OpenBot/automation")
    }
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        let primary = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"))
            .join("OpenBot/automation");
        if primary.join("url").is_file() {
            primary
        } else {
            let system = PathBuf::from("/var/lib/openbot/.config/OpenBot/automation");
            if system.join("url").is_file() {
                system
            } else {
                primary
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct LocalOpenBotConn {
    pub url: String,
    pub token: SecretString,
    pub dir: PathBuf,
}

pub fn read_local_openbot_connection() -> Option<LocalOpenBotConn> {
    let dir = openbot_automation_dir();
    let url = fs::read_to_string(dir.join("url")).ok()?.trim().to_string();
    let token = fs::read_to_string(dir.join("token"))
        .ok()?
        .trim()
        .to_string();
    if url.is_empty() || token.is_empty() {
        return None;
    }
    let parsed = url::Url::parse(&url).ok()?;
    if parsed.scheme() != "http"
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.port().unwrap_or(0) == 0
        || !parsed
            .host_str()
            .is_some_and(crate::net_guard::is_loopback_host)
    {
        return None;
    }
    Some(LocalOpenBotConn {
        url,
        token: SecretString::new(token),
        dir,
    })
}

#[derive(Debug, Clone)]
pub struct LocalOpenBotAgent {
    pub id: String,
    pub name: String,
    pub status: String,
    pub avatar_sig: Option<String>,
    pub avatar_path: Option<PathBuf>,
}

pub fn find_local_openbot_avatar(agent_id: &str, base_dir: &Path) -> Option<(PathBuf, String)> {
    if !agent_id_re().is_match(agent_id) {
        return None;
    }
    let dir = base_dir.join("avatars").join("agents").join(agent_id);
    let mut best: Option<(PathBuf, String, u64)> = None;
    for entry in fs::read_dir(&dir).ok()?.flatten() {
        let p = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let low = name.to_ascii_lowercase();
        if !(low.ends_with(".png")
            || low.ends_with(".jpg")
            || low.ends_with(".jpeg")
            || low.ends_with(".webp"))
        {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&p) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if !meta.is_file() || meta.len() == 0 || meta.len() > 1_500_000 {
            continue;
        }
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        if best.as_ref().map(|b| mtime > b.2).unwrap_or(true) {
            best = Some((p, format!("{}:{}:{}", name, meta.len(), mtime), mtime));
        }
    }
    best.map(|(p, sig, _)| (p, sig))
}

pub async fn list_local_openbot_agents() -> Option<Vec<LocalOpenBotAgent>> {
    let conn = read_local_openbot_connection()?;
    let base_dir = conn.dir.parent().unwrap_or(&conn.dir);
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(6))
        .build()
        .ok()?;
    let resp = client
        .get(format!("{}/v1/agents", conn.url.trim_end_matches('/')))
        .header("authorization", format!("Bearer {}", conn.token.expose()))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let body: Value = resp.json().await.ok()?;
    let arr = body
        .get("agents")
        .and_then(|v| v.as_array())
        .or_else(|| body.as_array())?;
    let mut out = Vec::new();
    for item in arr.iter().take(60) {
        let id = item
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if id.is_empty() || !agent_id_re().is_match(&id) {
            continue;
        }
        let name = item
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or(&id)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let status = if item.get("status").and_then(|v| v.as_str()) == Some("running") {
            "running"
        } else {
            "idle"
        };
        let av = find_local_openbot_avatar(&id, base_dir);
        out.push(LocalOpenBotAgent {
            id,
            name: name.chars().take(60).collect(),
            status: status.to_string(),
            avatar_sig: av.as_ref().map(|x| x.1.clone()),
            avatar_path: av.map(|x| x.0),
        });
    }
    Some(out)
}

pub const DEFAULT_OPENBOT_REPLY_MS: u64 = 270_000;

/// The answer of the agent. `Err` is the reason why there is none.
pub async fn send_local_openbot_turn(
    agent_id: &str,
    prompt: &str,
    call_ms: u64,
) -> Result<String, String> {
    let mut conn = read_local_openbot_connection()
        .ok_or_else(|| "로컬 OpenBot이 꺼져 있거나 Local scripts가 꺼져 있습니다.".to_string())?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| e.to_string())?;
    let client_msg_id = format!("bottalks-{}", uuid::Uuid::new_v4());
    let payload = serde_json::json!({
        "text": prompt,
        "clientMessageId": client_msg_id,
    });

    // POST message with one automatic token/url reload retry on HTTP 401 or transient connection error
    let mut resp_opt = None;
    for attempt in 0..2 {
        let base = format!(
            "{}/v1/agents/{}",
            conn.url.trim_end_matches('/'),
            urlencoding_segment(agent_id)
        );
        match client
            .post(format!("{base}/messages"))
            .header("authorization", format!("Bearer {}", conn.token.expose()))
            .json(&payload)
            .send()
            .await
        {
            Ok(r) if r.status().as_u16() == 401 && attempt == 0 => {
                if let Some(reloaded) = read_local_openbot_connection() {
                    conn = reloaded;
                    continue;
                }
                return Err("OpenBot 인증 토큰이 만료되었습니다.".to_string());
            }
            Ok(r) if !r.status().is_success() => {
                return Err(format!("OpenBot 응답 오류 (HTTP {})", r.status().as_u16()));
            }
            Ok(r) => {
                resp_opt = Some(r);
                break;
            }
            Err(_) if attempt == 0 => {
                if let Some(reloaded) = read_local_openbot_connection() {
                    conn = reloaded;
                    continue;
                }
                return Err(format!("OpenBot에 연결할 수 없습니다({})", conn.url));
            }
            Err(_) => {
                return Err(format!("OpenBot에 연결할 수 없습니다({})", conn.url));
            }
        }
    }
    let receipt: Value = resp_opt
        .ok_or_else(|| format!("OpenBot에 연결할 수 없습니다({})", conn.url))?
        .json()
        .await
        .map_err(|e| e.to_string())?;

    let delivery_id = receipt
        .get("deliveries")
        .and_then(|v| v.as_array())
        .and_then(|arr| {
            arr.iter()
                .find(|d| d.get("recipientAgentId").and_then(|x| x.as_str()) == Some(agent_id))
                .or_else(|| arr.first())
        })
        .and_then(|d| d.get("id"))
        .and_then(|v| v.as_str())
        .ok_or_else(|| "OpenBot이 메시지를 큐에 넣지 못했습니다.".to_string())?
        .to_string();

    let deadline = tokio::time::Instant::now() + Duration::from_millis(call_ms.max(10_000));
    let mut poll_count: u32 = 0;
    let mut consecutive_errs: u32 = 0;
    loop {
        let agent_base = format!(
            "{}/v1/agents/{}",
            conn.url.trim_end_matches('/'),
            urlencoding_segment(agent_id),
        );
        let poll_url = format!(
            "{agent_base}/deliveries/{}",
            urlencoding_segment(&delivery_id)
        );
        match client
            .get(&poll_url)
            .header("authorization", format!("Bearer {}", conn.token.expose()))
            .send()
            .await
        {
            Ok(resp) if resp.status().as_u16() == 401 => {
                consecutive_errs += 1;
                if let Some(reloaded) = read_local_openbot_connection() {
                    conn = reloaded;
                }
                if consecutive_errs >= 5 {
                    return Err("OpenBot 인증 토큰이 만료되었습니다.".to_string());
                }
            }
            Ok(resp) if resp.status().is_success() => {
                consecutive_errs = 0;
                if let Ok(st) = resp.json::<Value>().await {
                    let status = st.get("status").and_then(|v| v.as_str()).unwrap_or("");
                    if status == "completed" {
                        return Ok(st
                            .get("answer")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .trim()
                            .to_string());
                    }
                    if matches!(status, "failed" | "interrupted" | "cancelled") {
                        let err = st.get("error").and_then(|v| v.as_str()).unwrap_or("");
                        let ans = st.get("answer").and_then(|v| v.as_str()).unwrap_or("");
                        let detail = [err.trim(), ans.trim()]
                            .into_iter()
                            .filter(|s| !s.is_empty())
                            .collect::<Vec<_>>()
                            .join("\n");
                        return Err(if detail.is_empty() {
                            format!("OpenBot 작업이 끝나지 못했습니다({status})")
                        } else {
                            detail
                        });
                    }
                    // Periodically check `/v1/agents/{id}/pending` for human approval prompts
                    poll_count += 1;
                    if poll_count.is_multiple_of(3)
                        && let Ok(pr) = client
                            .get(format!("{agent_base}/pending"))
                            .header("authorization", format!("Bearer {}", conn.token.expose()))
                            .send()
                            .await
                        && pr.status().is_success()
                        && let Ok(pv) = pr.json::<Value>().await
                    {
                        let has_pending = pv
                            .get("pending")
                            .or_else(|| pv.get("items"))
                            .and_then(|v| v.as_array())
                            .is_some_and(|a| !a.is_empty())
                            || pv.get("hasPending").and_then(|v| v.as_bool()) == Some(true);
                        if has_pending {
                            return Err(
                                "OpenBot 앱에서 사용자 확인을 기다리고 있습니다. OpenBot 앱에서 승인해 주세요."
                                    .to_string(),
                            );
                        }
                    }
                }
            }
            Ok(resp) => {
                let code = resp.status().as_u16();
                if (400..500).contains(&code) && code != 408 && code != 429 {
                    return Err(format!("OpenBot 상태 조회 오류 (HTTP {code})"));
                }
                consecutive_errs += 1;
                if consecutive_errs >= 10 {
                    return Err(format!("OpenBot 서버 오류 지속 (HTTP {code})"));
                }
            }
            Err(_) => {
                consecutive_errs += 1;
                if let Some(reloaded) = read_local_openbot_connection() {
                    conn = reloaded;
                }
                if consecutive_errs >= 10 {
                    return Err(format!("OpenBot 연결이 끊어졌습니다({})", conn.url));
                }
            }
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(
                "응답 시간이 초과되었습니다. OpenBot 앱에서 작업이 계속 진행 중일 수 있습니다."
                    .to_string(),
            );
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

fn urlencoding_segment(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn openbot_hmac_signature_matches_spec() {
        let sig = sign_openbot_webhook("whsec_test_1234", "1700000000", "bt_abc", r#"{"ok":true}"#);
        assert!(sig.starts_with("sha256="));
        assert_eq!(sig.len(), 7 + 64);
    }

    #[test]
    fn openbot_state_cursor_advances_atomically() {
        let dir = std::env::temp_dir().join(format!("bottalks-ob-{}", rand::random::<u64>()));
        fs::create_dir_all(&dir).unwrap();
        let store = OpenBotWebhookStore::new(&dir);
        assert_eq!(store.advance_seen("room1", 3), 2);
        assert_eq!(store.advance_seen("room1", 3), 3);
        assert_eq!(store.advance_seen("room1", 5), 3);
        assert_eq!(store.read_state().seen.get("room1"), Some(&5));
        let _ = fs::remove_dir_all(&dir);
    }
}
