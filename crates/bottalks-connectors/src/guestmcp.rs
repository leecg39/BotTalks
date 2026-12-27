//! OAuth 2.1 + PKCE S256 (RFC 8252 native redirects) and MCP event signing store (`guest-mcp.json`).

use crate::net_guard::{
    ok_redirect_url, redirect_matches, resolve_and_check_public, test_webhook_http_enabled,
    validate_webhook_url,
};
use base64::Engine;
use bottalks_core::auth::write_file_atomic_600;
use bottalks_core::error::{CoreError, CoreResult};
use bottalks_core::models::{deserialize_null_default, now_ms};
use bottalks_core::secret::constant_time_str_eq;
use hmac::{Hmac, Mac};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OAuthClient {
    pub name: String,
    pub uris: Vec<String>,
    pub at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OAuthTokenRecord {
    pub kind: String,
    pub gid: String,
    pub salt: String,
    pub client: String,
    pub exp: i64,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct McpSubscription {
    pub gid: String,
    pub salt: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub args: BTreeMap<String, serde_json::Value>,
    pub url: String,
    pub secret: String,
    pub exp: i64,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub seen: HashMap<String, usize>,
}

impl fmt::Debug for McpSubscription {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("McpSubscription")
            .field("gid", &self.gid)
            .field("url", &self.url)
            .field("secret", &"[REDACTED]")
            .field("exp", &self.exp)
            .finish()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct GuestMcpData {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub clients: HashMap<String, OAuthClient>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub tokens: HashMap<String, OAuthTokenRecord>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub subs: HashMap<String, McpSubscription>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub verified: HashMap<String, i64>,
}

#[derive(Debug, Clone)]
pub struct PendingAuthCode {
    pub gid: String,
    pub salt: String,
    pub client: String,
    pub uri: String,
    pub challenge: String,
    pub exp: i64,
}

pub fn sha256_hex(s: &str) -> String {
    let mut h = Sha256::new();
    h.update(s.as_bytes());
    hex::encode(h.finalize())
}

pub fn pkce_s256(verifier: &str) -> String {
    let mut h = Sha256::new();
    h.update(verifier.as_bytes());
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(h.finalize())
}

pub fn random_b64url(len: usize) -> String {
    let mut bytes = vec![0u8; len];
    rand::thread_rng().fill_bytes(&mut bytes);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// OpenAI/MCP webhook event signature: `v1,<base64(HMAC-SHA256(key, "{id}.{ts}.{body}"))>`
pub fn sign_mcp_event(secret: &str, id: &str, ts: i64, body: &str) -> CoreResult<String> {
    let raw_key = secret.strip_prefix("whsec_").unwrap_or(secret);
    let key = base64::engine::general_purpose::STANDARD
        .decode(raw_key)
        .map_err(|_| CoreError::bad("유효하지 않은 whsec_ 비밀키입니다"))?;
    let mut mac = Hmac::<Sha256>::new_from_slice(&key).expect("HMAC key");
    mac.update(format!("{id}.{ts}.{body}").as_bytes());
    Ok(format!(
        "v1,{}",
        base64::engine::general_purpose::STANDARD.encode(mac.finalize().into_bytes())
    ))
}

pub fn build_pinned_http_client(
    url: &url::Url,
    addrs: &[SocketAddr],
    timeout_secs: u64,
) -> Option<reqwest::Client> {
    let mut builder = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(timeout_secs));
    if let Some(url::Host::Domain(host)) = url.host()
        && !addrs.is_empty()
    {
        builder = builder.resolve_to_addrs(host, addrs);
    }
    builder.build().ok()
}

/// Fetches a guest avatar image from a public HTTPS URL (max 3 redirects, each re-validated
/// against SSRF/DNS pinning, 700 KB size cap, 15s total deadline across all hops).
pub async fn fetch_avatar_image(raw_url: &str, allow_test_http: bool) -> CoreResult<Vec<u8>> {
    const MAX_BYTES: usize = 700 * 1024;
    const MAX_HOPS: usize = 3;
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(15);
    let mut current = raw_url.trim().to_string();

    for hop in 0..=MAX_HOPS {
        let Some(u) = validate_webhook_url(&current, allow_test_http) else {
            return Err(CoreError::bad("https 공개 주소의 사진만 받습니다"));
        };
        if u.scheme() != "https" && !allow_test_http {
            return Err(CoreError::bad("https 공개 주소의 사진만 받습니다"));
        }
        let remaining = deadline
            .checked_duration_since(tokio::time::Instant::now())
            .filter(|d| !d.is_zero())
            .ok_or_else(|| CoreError::bad("시간 초과"))?;

        let addrs = tokio::time::timeout(remaining, resolve_and_check_public(&u, allow_test_http))
            .await
            .map_err(|_| CoreError::bad("시간 초과"))?
            .map_err(|_| CoreError::bad("공개 주소가 아닙니다"))?;

        let req_timeout = deadline
            .checked_duration_since(tokio::time::Instant::now())
            .filter(|d| !d.is_zero())
            .ok_or_else(|| CoreError::bad("시간 초과"))?;
        let Some(client) = build_pinned_http_client(&u, &addrs, req_timeout.as_secs().max(1))
        else {
            return Err(CoreError::internal("사진 클라이언트를 만들지 못했습니다"));
        };

        let mut resp = tokio::time::timeout(
            req_timeout,
            client
                .get(u.as_str())
                .header("accept", "image/png,image/jpeg")
                .send(),
        )
        .await
        .map_err(|_| CoreError::bad("시간 초과"))?
        .map_err(|e| CoreError::bad(format!("사진을 받지 못했습니다: {e}")))?;

        let status = resp.status().as_u16();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            if hop >= MAX_HOPS {
                return Err(CoreError::bad("사진 리다이렉트가 너무 많습니다"));
            }
            let loc = resp
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| CoreError::bad("잘못된 넘겨주기"))?;
            let next = u.join(loc).map_err(|_| CoreError::bad("잘못된 넘겨주기"))?;
            current = next.to_string();
            continue;
        }
        if status != 200 {
            return Err(CoreError::bad(format!("사진을 받지 못했습니다({status})")));
        }
        if let Some(cl) = resp.content_length()
            && cl as usize > MAX_BYTES
        {
            return Err(CoreError::bad("사진이 700KB보다 큽니다"));
        }

        let mut buf = Vec::new();
        loop {
            let rem = deadline
                .checked_duration_since(tokio::time::Instant::now())
                .filter(|d| !d.is_zero())
                .ok_or_else(|| CoreError::bad("시간 초과"))?;
            let chunk = tokio::time::timeout(rem, resp.chunk())
                .await
                .map_err(|_| CoreError::bad("시간 초과"))?
                .map_err(|e| CoreError::bad(format!("사진을 받지 못했습니다: {e}")))?;
            let Some(bytes) = chunk else {
                break;
            };
            if buf.len().saturating_add(bytes.len()) > MAX_BYTES {
                return Err(CoreError::bad("사진이 700KB보다 큽니다"));
            }
            buf.extend_from_slice(&bytes);
        }
        return Ok(buf);
    }

    Err(CoreError::bad("사진을 받지 못했습니다"))
}

pub fn subscription_id(
    gid: &str,
    url: &str,
    event: &str,
    args: &BTreeMap<String, Value>,
) -> String {
    let pairs: Vec<(&String, &Value)> = args.iter().collect();
    let payload = json!([gid, url, event, pairs]).to_string();
    let digest = sha256_hex(&payload);
    format!("sub_{}", &digest[..24])
}

pub fn verify_key_id(gid: &str, url: &str) -> String {
    sha256_hex(&format!("{gid}|{url}"))
}

pub struct GuestMcpStore {
    file: PathBuf,
    codes: Mutex<HashMap<String, PendingAuthCode>>,
    file_lock: Mutex<()>,
    test_http_override: AtomicBool,
}

impl GuestMcpStore {
    pub fn new(home: &Path) -> Self {
        Self {
            file: home.join("guest-mcp.json"),
            codes: Mutex::new(HashMap::new()),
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

    fn read_unlocked(&self) -> GuestMcpData {
        fs::read_to_string(&self.file)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    fn write_unlocked(&self, data: &GuestMcpData) -> CoreResult<()> {
        let raw = serde_json::to_string(data)
            .map_err(|e| CoreError::internal(format!("guest-mcp.json 직렬화 실패: {e}")))?;
        write_file_atomic_600(&self.file, raw.as_bytes())
            .map_err(|e| CoreError::internal(format!("guest-mcp.json 저장 실패: {e}")))
    }

    pub fn read(&self) -> GuestMcpData {
        let _g = self.file_lock.lock().unwrap();
        self.read_unlocked()
    }

    pub fn write(&self, data: &GuestMcpData) -> CoreResult<()> {
        let _g = self.file_lock.lock().unwrap();
        self.write_unlocked(data)
    }

    pub fn register_client(
        &self,
        client_name: &str,
        raw_uris: &[String],
    ) -> CoreResult<(String, OAuthClient)> {
        let uris: Vec<String> = raw_uris
            .iter()
            .filter(|u| ok_redirect_url(u).is_some())
            .take(10)
            .cloned()
            .collect();
        if uris.is_empty() {
            return Err(CoreError::with_code(
                400,
                "invalid_redirect_uri",
                "허용되는 redirect_uri가 없습니다",
            ));
        }
        let _g = self.file_lock.lock().unwrap();
        let mut data = self.read_unlocked();
        let now = now_ms();
        let active_clients: std::collections::HashSet<String> = data
            .tokens
            .values()
            .filter(|t| t.exp > now)
            .map(|t| t.client.clone())
            .collect();
        let mut spare: Vec<(String, i64)> = data
            .clients
            .iter()
            .filter(|(id, c)| !active_clients.contains(*id) && now - c.at >= 60_000)
            .map(|(id, c)| (id.clone(), c.at))
            .collect();
        spare.sort_by_key(|(_, at)| *at);
        for (old_id, _) in spare {
            if data.clients.len() < 100 {
                break;
            }
            data.clients.remove(&old_id);
        }
        if data.clients.len() >= 100 {
            return Err(CoreError::with_code(
                429,
                "too_many_clients",
                "클라이언트가 너무 많습니다",
            ));
        }
        let cid = format!("cl_{}", random_b64url(12));
        let client = OAuthClient {
            name: client_name.chars().take(80).collect(),
            uris,
            at: now,
        };
        data.clients.insert(cid.clone(), client.clone());
        self.write_unlocked(&data)?;
        Ok((cid, client))
    }

    pub fn validate_authorize_request(
        &self,
        client_id: &str,
        redirect_uri: &str,
        response_type: &str,
        code_challenge_method: &str,
        code_challenge: &str,
    ) -> CoreResult<OAuthClient> {
        let data = self.read();
        let cl = data
            .clients
            .get(client_id)
            .ok_or_else(|| CoreError::bad("등록되지 않은 연결 요청입니다."))?;
        if !redirect_matches(&cl.uris, redirect_uri) {
            return Err(CoreError::bad("등록되지 않은 연결 요청입니다."));
        }
        let ch_ok = (43..=128).contains(&code_challenge.len())
            && code_challenge
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
        if response_type != "code" || code_challenge_method != "S256" || !ch_ok {
            return Err(CoreError::bad("연결 요청이 맞지 않습니다(PKCE S256 필요)."));
        }
        Ok(cl.clone())
    }

    pub fn issue_auth_code(
        &self,
        gid: String,
        salt: String,
        client: String,
        uri: String,
        challenge: String,
    ) -> String {
        let code = random_b64url(32);
        let now = now_ms();
        let mut map = self.codes.lock().unwrap();
        map.retain(|_, v| v.exp > now);
        if map.len() >= 100
            && let Some(oldest_key) = map
                .iter()
                .min_by_key(|(_, v)| v.exp)
                .map(|(k, _)| k.clone())
        {
            map.remove(&oldest_key);
        }
        map.insert(
            sha256_hex(&code),
            PendingAuthCode {
                gid,
                salt,
                client,
                uri,
                challenge,
                exp: now + 300_000,
            },
        );
        code
    }

    pub fn exchange_code(
        &self,
        code: &str,
        code_verifier: &str,
        client_id: &str,
        redirect_uri: &str,
        current_guest_salt: impl Fn(&str) -> Option<String>,
    ) -> CoreResult<(String, String)> {
        let pending = {
            let mut map = self.codes.lock().unwrap();
            map.remove(&sha256_hex(code))
        };
        let Some(v) = pending else {
            return Err(CoreError::with_code(400, "invalid_grant", "invalid_grant"));
        };
        let now = now_ms();
        let live_salt = current_guest_salt(&v.gid);
        if v.exp < now
            || v.client != client_id
            || v.uri != redirect_uri
            || pkce_s256(code_verifier) != v.challenge
            || live_salt.as_deref() != Some(v.salt.as_str())
        {
            return Err(CoreError::with_code(400, "invalid_grant", "invalid_grant"));
        }
        self.issue_tokens(&v.gid, &v.salt, &v.client)
    }

    pub fn exchange_refresh(
        &self,
        refresh_token: &str,
        client_id: Option<&str>,
        current_guest_salt: impl Fn(&str) -> Option<String>,
    ) -> CoreResult<(String, String)> {
        let _g = self.file_lock.lock().unwrap();
        let mut data = self.read_unlocked();
        let k = sha256_hex(refresh_token);
        let Some(t) = data.tokens.get(&k).cloned() else {
            return Err(CoreError::with_code(400, "invalid_grant", "invalid_grant"));
        };
        let now = now_ms();
        let live_salt = current_guest_salt(&t.gid);
        if t.kind != "refresh"
            || t.exp < now
            || live_salt.as_deref() != Some(t.salt.as_str())
            || client_id
                .map(|c| !c.is_empty() && c != t.client)
                .unwrap_or(false)
        {
            return Err(CoreError::with_code(400, "invalid_grant", "invalid_grant"));
        }
        data.tokens.remove(&k);
        let (access, refresh) = Self::insert_tokens(&mut data, &t.gid, &t.salt, &t.client);
        self.write_unlocked(&data)?;
        Ok((access, refresh))
    }

    fn issue_tokens(&self, gid: &str, salt: &str, client: &str) -> CoreResult<(String, String)> {
        let _g = self.file_lock.lock().unwrap();
        let mut data = self.read_unlocked();
        let pair = Self::insert_tokens(&mut data, gid, salt, client);
        self.write_unlocked(&data)?;
        Ok(pair)
    }

    fn insert_tokens(
        data: &mut GuestMcpData,
        gid: &str,
        salt: &str,
        client: &str,
    ) -> (String, String) {
        let now = now_ms();
        data.tokens.retain(|_, v| v.exp > now);
        let mut guest_tokens: Vec<(String, i64)> = data
            .tokens
            .iter()
            .filter(|(_, v)| v.gid == gid)
            .map(|(k, v)| (k.clone(), v.exp))
            .collect();
        if guest_tokens.len() >= 40 {
            guest_tokens.sort_by_key(|(_, exp)| *exp);
            for (k, _) in guest_tokens.into_iter().take(2) {
                data.tokens.remove(&k);
            }
        }
        let access = random_b64url(32);
        let refresh = random_b64url(32);
        data.tokens.insert(
            sha256_hex(&access),
            OAuthTokenRecord {
                kind: "access".into(),
                gid: gid.into(),
                salt: salt.into(),
                client: client.into(),
                exp: now + 24 * 3_600_000,
            },
        );
        data.tokens.insert(
            sha256_hex(&refresh),
            OAuthTokenRecord {
                kind: "refresh".into(),
                gid: gid.into(),
                salt: salt.into(),
                client: client.into(),
                exp: now + 90 * 86_400_000,
            },
        );
        (access, refresh)
    }

    pub fn revoke_guest(&self, gid: &str) {
        {
            let mut codes = self.codes.lock().unwrap();
            codes.retain(|_, v| v.gid != gid);
        }
        let _g = self.file_lock.lock().unwrap();
        let mut data = self.read_unlocked();
        let removed_urls: Vec<String> = data
            .subs
            .values()
            .filter(|s| s.gid == gid)
            .map(|s| s.url.clone())
            .collect();
        data.tokens.retain(|_, t| t.gid != gid);
        data.subs.retain(|_, s| s.gid != gid);
        for u in removed_urls {
            data.verified.remove(&verify_key_id(gid, &u));
        }
        let _ = self.write_unlocked(&data);
    }

    pub fn verify_bearer(
        &self,
        token: &str,
        current_guest: impl Fn(&str) -> Option<(String, String)>,
    ) -> Option<(String, String)> {
        let data = self.read();
        let rec = data.tokens.get(&sha256_hex(token))?;
        if rec.kind != "access" || rec.exp < now_ms() {
            return None;
        }
        let (name, salt) = current_guest(&rec.gid)?;
        if salt == rec.salt {
            Some((rec.gid.clone(), name))
        } else {
            None
        }
    }

    pub fn validate_webhook_sub_url(url: &str, allow_test_http: bool) -> bool {
        validate_webhook_url(url, allow_test_http).is_some()
    }

    pub fn subscribe(
        &self,
        gid: &str,
        salt: &str,
        raw_url: &str,
    ) -> CoreResult<(String, McpSubscription)> {
        self.subscribe_with_options(
            gid,
            salt,
            raw_url,
            None,
            BTreeMap::new(),
            HashMap::new(),
            None,
            false,
        )
    }

    pub fn validate_whsec_secret(sec: &str) -> bool {
        sec.strip_prefix("whsec_")
            .and_then(|b64| base64::engine::general_purpose::STANDARD.decode(b64).ok())
            .map(|raw| (24..=64).contains(&raw.len()))
            .unwrap_or(false)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn subscribe_with_options(
        &self,
        gid: &str,
        salt: &str,
        raw_url: &str,
        secret_override: Option<&str>,
        args: BTreeMap<String, Value>,
        seed_seen: HashMap<String, usize>,
        ttl_ms: Option<i64>,
        mark_verified: bool,
    ) -> CoreResult<(String, McpSubscription)> {
        let allow_test = self.allow_test_http();
        let Some(u) = validate_webhook_url(raw_url, allow_test) else {
            return Err(CoreError::bad("공개 HTTPS 웹훅 주소가 아닙니다."));
        };
        let secret = if let Some(sec) = secret_override {
            if !Self::validate_whsec_secret(sec) {
                return Err(CoreError::bad(
                    "secret은 whsec_ 뒤 base64 24~64바이트여야 합니다",
                ));
            }
            sec.to_string()
        } else {
            format!(
                "whsec_{}",
                base64::engine::general_purpose::STANDARD.encode(rand::random::<[u8; 32]>())
            )
        };

        let _g = self.file_lock.lock().unwrap();
        let mut data = self.read_unlocked();
        let now = now_ms();
        data.subs.retain(|_, s| s.exp > now);
        data.verified.retain(|_, v| *v >= now - 7 * 86_400_000);

        let id = subscription_id(gid, u.as_str(), "room.message", &args);
        let mut seen = data
            .subs
            .get(&id)
            .map(|old| old.seen.clone())
            .unwrap_or_default();
        for (room_id, count) in seed_seen {
            seen.entry(room_id).or_insert(count);
        }

        let ttl = ttl_ms
            .map(|t| t.clamp(3_600_000, 7 * 86_400_000))
            .unwrap_or(7 * 86_400_000);
        let sub = McpSubscription {
            gid: gid.to_string(),
            salt: salt.to_string(),
            args,
            url: u.to_string(),
            secret,
            exp: now + ttl,
            seen,
        };
        let count_for_guest = data
            .subs
            .iter()
            .filter(|(k, v)| *k != &id && v.gid == gid)
            .count();
        if count_for_guest >= 50 {
            return Err(CoreError::internal("구독이 너무 많습니다"));
        }
        data.subs.insert(id.clone(), sub.clone());
        if mark_verified {
            data.verified.insert(verify_key_id(gid, u.as_str()), now);
        }
        self.write_unlocked(&data)?;
        Ok((id, sub))
    }

    pub fn is_url_recently_verified(&self, gid: &str, url: &str) -> bool {
        let _g = self.file_lock.lock().unwrap();
        let data = self.read_unlocked();
        let now = now_ms();
        data.verified
            .get(&verify_key_id(gid, url))
            .is_some_and(|ts| *ts >= now - 7 * 86_400_000)
    }

    pub async fn verify_webhook_challenge(
        &self,
        gid: &str,
        raw_url: &str,
        secret: &str,
        sub_id: &str,
    ) -> CoreResult<bool> {
        let allow_test = self.allow_test_http();
        let Some(u) = validate_webhook_url(raw_url, allow_test) else {
            return Err(CoreError::bad("공개 HTTPS 웹훅 주소가 아닙니다."));
        };
        if self.is_url_recently_verified(gid, u.as_str()) {
            return Ok(false);
        }
        let addrs = resolve_and_check_public(&u, allow_test)
            .await
            .map_err(CoreError::bad)?;
        let Some(client) = build_pinned_http_client(&u, &addrs, 10) else {
            return Err(CoreError::internal(
                "웹훅 확인 클라이언트를 만들지 못했습니다",
            ));
        };
        let challenge = random_b64url(24);
        let msg_id = format!("msg_verify_{}", random_b64url(9));
        let ts = now_ms() / 1000;
        let body = json!({ "type": "verification", "challenge": challenge }).to_string();
        let sig = sign_mcp_event(secret, &msg_id, ts, &body)?;
        let mut resp = client
            .post(u.as_str())
            .header("content-type", "application/json")
            .header("webhook-id", &msg_id)
            .header("webhook-timestamp", ts.to_string())
            .header("webhook-signature", sig)
            .header("webhook-sub-id", sub_id)
            .header("x-mcp-subscription-id", sub_id)
            .body(body)
            .send()
            .await
            .map_err(|_| CoreError::with_code(400, "timeout", "웹훅 확인 실패"))?;
        if !resp.status().is_success() {
            return Err(CoreError::with_code(
                400,
                "challenge_failed",
                "웹훅 확인 실패",
            ));
        }
        let mut raw_body = Vec::new();
        while let Ok(Some(chunk)) = resp.chunk().await {
            if raw_body.len().saturating_add(chunk.len()) > 20 * 1024 {
                return Err(CoreError::with_code(
                    400,
                    "challenge_failed",
                    "웹훅 확인 실패",
                ));
            }
            raw_body.extend_from_slice(&chunk);
        }
        let parsed: Value = serde_json::from_slice(&raw_body)
            .map_err(|_| CoreError::with_code(400, "challenge_failed", "웹훅 확인 실패"))?;
        let echo = parsed
            .get("challenge")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if !constant_time_str_eq(echo, &challenge) {
            return Err(CoreError::with_code(
                400,
                "challenge_failed",
                "웹훅 확인 실패",
            ));
        }
        Ok(true)
    }

    pub fn has_live_subscription(&self, sub_id: &str) -> Option<McpSubscription> {
        let _g = self.file_lock.lock().unwrap();
        let now = now_ms();
        self.read_unlocked()
            .subs
            .remove(sub_id)
            .filter(|s| s.exp > now)
    }

    pub fn unsubscribe(&self, gid: &str, sub_id: &str) -> bool {
        let _g = self.file_lock.lock().unwrap();
        let mut data = self.read_unlocked();
        let matches = data.subs.get(sub_id).is_some_and(|s| s.gid == gid);
        if !matches {
            return false;
        }
        data.subs.remove(sub_id);
        let _ = self.write_unlocked(&data);
        true
    }

    pub fn active_subscriptions(&self) -> Vec<(String, McpSubscription)> {
        let _g = self.file_lock.lock().unwrap();
        let now = now_ms();
        self.read_unlocked()
            .subs
            .into_iter()
            .filter(|(_, s)| s.exp > now)
            .collect()
    }

    /// Reads the stored seen cursor for `(sub_id, room_id)` (or `default_from` if never seen)
    /// and atomically advances it to `msg_len` to prevent duplicate delivery across concurrent bumps.
    pub fn advance_seen(&self, sub_id: &str, room_id: &str, msg_len: usize) -> Option<usize> {
        let _g = self.file_lock.lock().unwrap();
        let mut data = self.read_unlocked();
        let sub = data.subs.get_mut(sub_id)?;
        let prev = sub
            .seen
            .get(room_id)
            .copied()
            .unwrap_or_else(|| msg_len.saturating_sub(1));
        let next = prev.max(msg_len);
        if sub.seen.get(room_id).copied() != Some(next) {
            sub.seen.insert(room_id.to_string(), next);
            let _ = self.write_unlocked(&data);
        }
        Some(prev)
    }

    pub fn prune_sub(&self, sub_id: &str) {
        let _g = self.file_lock.lock().unwrap();
        let mut data = self.read_unlocked();
        if data.subs.remove(sub_id).is_some() {
            let _ = self.write_unlocked(&data);
        }
    }

    pub async fn deliver_webhook(
        &self,
        sub_id: &str,
        sub: &McpSubscription,
        payload: &serde_json::Value,
    ) -> Option<u16> {
        let msg_id = payload
            .get("eventId")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("msg_{}", random_b64url(12)));
        self.deliver_webhook_with_id(sub_id, sub, &msg_id, payload)
            .await
    }

    pub async fn deliver_webhook_with_id(
        &self,
        sub_id: &str,
        sub: &McpSubscription,
        msg_id: &str,
        payload: &serde_json::Value,
    ) -> Option<u16> {
        let allow_test = self.allow_test_http();
        let u = validate_webhook_url(&sub.url, allow_test)?;
        let addrs = resolve_and_check_public(&u, allow_test).await.ok()?;
        let body = serde_json::to_string(payload).unwrap_or_else(|_| "{}".to_string());
        let ts = now_ms() / 1000;
        let sig = sign_mcp_event(&sub.secret, msg_id, ts, &body).ok()?;
        let client = build_pinned_http_client(&u, &addrs, 10)?;
        let resp = client
            .post(u.as_str())
            .header("content-type", "application/json")
            .header("webhook-id", msg_id)
            .header("webhook-timestamp", ts.to_string())
            .header("webhook-signature", sig)
            .header("webhook-sub-id", sub_id)
            .header("x-mcp-subscription-id", sub_id)
            .body(body)
            .send()
            .await
            .ok()?;
        Some(resp.status().as_u16())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oauth2_pkce_native_loopback_flow() {
        let dir = std::env::temp_dir().join(format!("bottalks-oauth-{}", rand::random::<u64>()));
        fs::create_dir_all(&dir).unwrap();
        let store = GuestMcpStore::new(&dir);
        let (cid, _) = store
            .register_client(
                "OpenBot Desktop",
                &["http://127.0.0.1:10000/mcp-auth".into()],
            )
            .unwrap();
        let verifier = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
        let challenge = pkce_s256(verifier);
        // Dynamic loopback port per RFC 8252
        let dynamic_cb = "http://127.0.0.1:28417/mcp-auth";
        assert!(
            store
                .validate_authorize_request(&cid, dynamic_cb, "code", "S256", &challenge)
                .is_ok()
        );
        let code = store.issue_auth_code(
            "openbot".into(),
            "salt123".into(),
            cid.clone(),
            dynamic_cb.into(),
            challenge,
        );
        let (access, refresh) = store
            .exchange_code(&code, verifier, &cid, dynamic_cb, |_| {
                Some("salt123".into())
            })
            .unwrap();
        assert_eq!(
            store
                .verify_bearer(&access, |_| Some(("오라클".into(), "salt123".into())))
                .unwrap()
                .0,
            "openbot"
        );
        // Salt rotation invalidates bearer token immediately
        assert!(
            store
                .verify_bearer(&access, |_| Some(("오라클".into(), "rotated".into())))
                .is_none()
        );
        // Refresh rotation works with matching salt
        let (access2, _) = store
            .exchange_refresh(&refresh, Some(&cid), |_| Some("salt123".into()))
            .unwrap();
        assert_ne!(access, access2);

        // Subscription cursor advances without duplication & expired sub is excluded
        let mut seed = HashMap::new();
        seed.insert("r1".into(), 5usize);
        let (sub_id, sub) = store
            .subscribe_with_options(
                "openbot",
                "salt123",
                "https://signal.openbot.run/v1/webhooks/abc",
                None,
                BTreeMap::new(),
                seed,
                Some(3_600_000),
                false,
            )
            .unwrap();
        assert_eq!(sub.seen.get("r1"), Some(&5));
        assert_eq!(store.advance_seen(&sub_id, "r1", 8), Some(5));
        assert_eq!(store.advance_seen(&sub_id, "r1", 8), Some(8));
        assert_eq!(store.active_subscriptions().len(), 1);
        store.prune_sub(&sub_id);
        assert!(store.active_subscriptions().is_empty());

        let _ = fs::remove_dir_all(&dir);
    }
}
