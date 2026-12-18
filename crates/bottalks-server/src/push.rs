use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use bottalks_core::auth::write_file_atomic_600;
use bottalks_core::error::CoreError;
use bottalks_core::models::now_ms;
use p256::ecdsa::{Signature, SigningKey, signature::Signer};
use p256::elliptic_curve::Generate;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::sync::Mutex;
use url::Url;

const FCM_AUD: &str = "https://fcm.googleapis.com";
const MAX_DEVICES: usize = 16;
const POLL_MS: i64 = 12_000;
const RETRY_WAKE_MS: i64 = 10 * 60 * 1000;

fn endpoint_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"^https://fcm\.googleapis\.com/(?:fcm/send|wp)/[A-Za-z0-9_.:-]{10,2048}$")
            .unwrap()
    })
}

#[derive(Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct VapidJwk {
    pub kty: String,
    pub crv: String,
    pub d: String,
    pub x: String,
    pub y: String,
}

impl std::fmt::Debug for VapidJwk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VapidJwk")
            .field("kty", &self.kty)
            .field("crv", &self.crv)
            .field("d", &"[REDACTED]")
            .field("x", &self.x)
            .field("y", &self.y)
            .finish()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PushStateFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub private_key: Option<VapidJwk>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_key: Option<String>,
    #[serde(default)]
    pub endpoints: Vec<String>,
}

fn generate_vapid_keys() -> Result<(VapidJwk, String), CoreError> {
    let signing_key = SigningKey::generate();
    let d_bytes = signing_key.to_bytes();
    let point = signing_key.verifying_key().to_sec1_point(false);
    let uncompressed = point.as_bytes();
    if uncompressed.len() != 65 || uncompressed[0] != 0x04 {
        return Err(CoreError::internal("VAPID 키 생성에 실패했습니다"));
    }
    let x = URL_SAFE_NO_PAD.encode(&uncompressed[1..33]);
    let y = URL_SAFE_NO_PAD.encode(&uncompressed[33..65]);
    let d = URL_SAFE_NO_PAD.encode(d_bytes.as_slice());
    let pub_b64 = URL_SAFE_NO_PAD.encode(uncompressed);
    Ok((
        VapidJwk {
            kty: "EC".to_string(),
            crv: "P-256".to_string(),
            d,
            x,
            y,
        },
        pub_b64,
    ))
}

pub fn vapid_authorization(state: &PushStateFile, subject: &str) -> Result<String, CoreError> {
    let jwk = state
        .private_key
        .as_ref()
        .ok_or_else(|| CoreError::internal("VAPID 개인키가 없습니다"))?;
    let pub_key = state
        .public_key
        .as_deref()
        .ok_or_else(|| CoreError::internal("VAPID 공개키가 없습니다"))?;
    let d_bytes = URL_SAFE_NO_PAD
        .decode(&jwk.d)
        .map_err(|_| CoreError::internal("VAPID 개인키 형식이 잘못되었습니다"))?;
    let signing_key = SigningKey::from_slice(&d_bytes)
        .map_err(|_| CoreError::internal("VAPID 개인키를 읽지 못했습니다"))?;

    let header = URL_SAFE_NO_PAD.encode(json!({ "typ": "JWT", "alg": "ES256" }).to_string());
    let exp = chrono::Utc::now().timestamp() + 3600;
    let payload =
        URL_SAFE_NO_PAD.encode(json!({ "aud": FCM_AUD, "exp": exp, "sub": subject }).to_string());
    let claims = format!("{header}.{payload}");
    let sig: Signature = signing_key.sign(claims.as_bytes());
    let sig_b64 = URL_SAFE_NO_PAD.encode(sig.to_bytes().as_slice());
    Ok(format!("vapid t={claims}.{sig_b64}, k={pub_key}"))
}

struct WakeRuntime {
    last_tick: i64,
    expires: i64,
    delivered: HashSet<String>,
    in_flight: bool,
    retrigger: bool,
    generation: u64,
}

#[derive(Clone)]
pub struct SelfChatPush {
    home: PathBuf,
    file: PathBuf,
    state: Arc<Mutex<Option<PushStateFile>>>,
    runtime: Arc<Mutex<WakeRuntime>>,
}

impl SelfChatPush {
    pub fn new(home: impl AsRef<Path>) -> Self {
        let home = home.as_ref().to_path_buf();
        let file = home.join("self-chat-push.json");
        Self {
            home,
            file,
            state: Arc::new(Mutex::new(None)),
            runtime: Arc::new(Mutex::new(WakeRuntime {
                last_tick: now_ms(),
                expires: 0,
                delivered: HashSet::new(),
                in_flight: false,
                retrigger: false,
                generation: 0,
            })),
        }
    }

    async fn read_state(&self) -> Result<PushStateFile, CoreError> {
        let mut guard = self.state.lock().await;
        if let Some(ref s) = *guard {
            return Ok(s.clone());
        }
        let loaded = match fs::read_to_string(&self.file) {
            Ok(raw) => serde_json::from_str::<PushStateFile>(&raw)
                .map_err(|_| CoreError::internal("동기화 알림 설정을 읽지 못했습니다"))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => PushStateFile::default(),
            Err(_) => return Err(CoreError::internal("동기화 알림 설정을 읽지 못했습니다")),
        };
        *guard = Some(loaded.clone());
        Ok(loaded)
    }

    async fn save_state(&self, next: PushStateFile) -> Result<(), CoreError> {
        let bytes = serde_json::to_vec(&next)
            .map_err(|_| CoreError::internal("동기화 알림 설정을 저장하지 못했습니다"))?;
        write_file_atomic_600(&self.file, &bytes)
            .map_err(|_| CoreError::internal("동기화 알림 설정을 저장하지 못했습니다"))?;
        *self.state.lock().await = Some(next);
        Ok(())
    }

    pub async fn get_public_key(&self) -> Result<Value, CoreError> {
        let mut current = self.read_state().await?;
        if current.public_key.is_none() {
            let (priv_jwk, pub_b64) = generate_vapid_keys()?;
            current.private_key = Some(priv_jwk);
            current.public_key = Some(pub_b64);
            self.save_state(current.clone()).await?;
        }
        Ok(json!({ "publicKey": current.public_key }))
    }

    pub async fn subscribe(&self, endpoint: &str) -> Result<Value, CoreError> {
        if !endpoint_re().is_match(endpoint) {
            return Err(CoreError::bad("Chrome 알림 주소를 확인해 주세요"));
        }
        let mut current = self.read_state().await?;
        if !current.endpoints.iter().any(|e| e == endpoint) {
            if current.public_key.is_none() {
                return Err(CoreError::bad("알림 설정을 다시 열어 주세요"));
            }
            if current.endpoints.len() >= MAX_DEVICES {
                return Err(CoreError::bad("동기화 알림은 기기 16대까지 켤 수 있습니다"));
            }
            current.endpoints.push(endpoint.to_string());
            self.save_state(current).await?;
        }
        Ok(json!({ "ok": true }))
    }

    pub async fn unsubscribe(&self, endpoint: &str) -> Result<Value, CoreError> {
        if !endpoint_re().is_match(endpoint) {
            return Err(CoreError::bad("Chrome 알림 주소를 확인해 주세요"));
        }
        let mut current = self.read_state().await?;
        let before = current.endpoints.len();
        current.endpoints.retain(|e| e != endpoint);
        if current.endpoints.len() != before {
            self.save_state(current).await?;
        }
        Ok(json!({ "ok": true }))
    }

    pub async fn trigger_wake(&self) -> Result<Value, CoreError> {
        let count = self.read_state().await?.endpoints.len();
        {
            let mut rt = self.runtime.lock().await;
            let now = now_ms();
            rt.last_tick = now;
            rt.expires = now + RETRY_WAKE_MS;
            rt.delivered.clear();
            rt.generation = rt.generation.wrapping_add(1);
            if rt.in_flight {
                rt.retrigger = true;
            }
        }
        let this = self.clone();
        tokio::spawn(async move {
            this.tick().await;
        });
        Ok(json!({ "ok": true, "count": count }))
    }

    pub async fn tick(&self) {
        let mut my_gen = {
            let mut rt = self.runtime.lock().await;
            let now = now_ms();
            if now - rt.last_tick > POLL_MS + 8_000 {
                rt.expires = now + RETRY_WAKE_MS;
                rt.delivered.clear();
                rt.generation = rt.generation.wrapping_add(1);
            }
            rt.last_tick = now;
            if rt.in_flight || now > rt.expires {
                return;
            }
            rt.in_flight = true;
            rt.generation
        };

        loop {
            let _ = self.tick_inner(my_gen).await;
            let mut rt = self.runtime.lock().await;
            if rt.retrigger && now_ms() <= rt.expires {
                rt.retrigger = false;
                my_gen = rt.generation;
                continue;
            }
            rt.retrigger = false;
            rt.in_flight = false;
            break;
        }
    }

    async fn tick_inner(&self, my_gen: u64) -> Result<(), ()> {
        let current = self.read_state().await.map_err(|_| ())?;
        let pending: Vec<String> = {
            let rt = self.runtime.lock().await;
            current
                .endpoints
                .iter()
                .filter(|e| !rt.delivered.contains(*e))
                .cloned()
                .collect()
        };
        if pending.is_empty() {
            let mut rt = self.runtime.lock().await;
            if rt.generation == my_gen {
                rt.expires = 0;
            }
            return Ok(());
        }

        let served = bottalks_remote::tailscale::served(&self.home).ok_or(())?;
        let url = Url::parse(&served.url).map_err(|_| ())?;
        if url.scheme() != "https" || !url.host_str().unwrap_or("").ends_with(".ts.net") {
            return Ok(());
        }
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(8))
            .build()
            .map_err(|_| ())?;
        let hello_url = url.join("/api/hello").map_err(|_| ())?;
        let health = client.get(hello_url).send().await.map_err(|_| ())?;
        if !health.status().is_success() {
            return Ok(());
        }
        let hj: Value = health.json().await.map_err(|_| ())?;
        if hj.get("pid").and_then(|v| v.as_u64()) != Some(std::process::id() as u64) {
            return Ok(());
        }

        let origin = format!("{}/", url.origin().ascii_serialization());
        let auth = vapid_authorization(&current, &origin).map_err(|_| ())?;

        let mut join_set = tokio::task::JoinSet::new();
        for endpoint in pending {
            let c = client.clone();
            let a = auth.clone();
            join_set.spawn(async move {
                let status = c
                    .post(&endpoint)
                    .header("Authorization", &a)
                    .header("TTL", "21600")
                    .header("Topic", "bottalks-notes-wake")
                    .header("Urgency", "normal")
                    .header("Content-Length", "0")
                    .send()
                    .await
                    .ok()
                    .map(|r| r.status().as_u16());
                (endpoint, status)
            });
        }
        let mut dead_endpoints = Vec::new();
        while let Some(res) = join_set.join_next().await {
            if let Ok((endpoint, Some(code))) = res {
                if (200..300).contains(&code) || code == 404 || code == 410 {
                    let mut rt = self.runtime.lock().await;
                    if rt.generation == my_gen {
                        rt.delivered.insert(endpoint.clone());
                    }
                }
                if code == 404 || code == 410 {
                    dead_endpoints.push(endpoint);
                }
            }
        }
        for ep in dead_endpoints {
            let _ = self.unsubscribe(&ep).await;
        }
        Ok(())
    }

    pub fn spawn_background(&self) -> tokio::task::JoinHandle<()> {
        let this = self.clone();
        tokio::spawn(async move {
            {
                let mut rt = this.runtime.lock().await;
                let now = now_ms();
                rt.last_tick = now;
                rt.expires = now + RETRY_WAKE_MS;
                rt.delivered.clear();
            }
            this.tick().await;
            let mut interval = tokio::time::interval(Duration::from_millis(POLL_MS as u64));
            loop {
                interval.tick().await;
                this.tick().await;
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn generates_vapid_keys_and_signs_jwt() {
        let dir = std::env::temp_dir().join(format!("bt-push-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let push = SelfChatPush::new(&dir);
        let pub_res = push.get_public_key().await.unwrap();
        assert!(pub_res["publicKey"].as_str().unwrap().len() > 60);

        let st = push.read_state().await.unwrap();
        let auth = vapid_authorization(&st, "https://box.tail.ts.net/").unwrap();
        assert!(auth.starts_with("vapid t="));
        assert!(auth.contains(", k="));

        // Reject invalid endpoint
        assert!(
            push.subscribe("https://evil.example.com/wp/123")
                .await
                .is_err()
        );
        // Accept valid FCM endpoint
        let ep = "https://fcm.googleapis.com/fcm/send/abcdefghijklmnop";
        push.subscribe(ep).await.unwrap();
        push.unsubscribe(ep).await.unwrap();
        let _ = fs::remove_dir_all(&dir);
    }
}
