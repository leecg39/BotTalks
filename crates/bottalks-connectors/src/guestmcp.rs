//! OAuth 2.1 + PKCE S256 (RFC 8252 native redirects) and MCP event signing store (`guest-mcp.json`).

use crate::net_guard::{ok_redirect_url, redirect_matches, validate_webhook_url};
use base64::Engine;
use bottalks_core::auth::write_file_atomic_600;
use bottalks_core::error::{CoreError, CoreResult};
use bottalks_core::models::now_ms;
use hmac::{Hmac, Mac};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpSubscription {
    pub gid: String,
    pub salt: String,
    #[serde(default)]
    pub args: BTreeMap<String, serde_json::Value>,
    pub url: String,
    pub secret: String,
    pub exp: i64,
    #[serde(default)]
    pub seen: HashMap<String, usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct GuestMcpData {
    #[serde(default)]
    pub clients: HashMap<String, OAuthClient>,
    #[serde(default)]
    pub tokens: HashMap<String, OAuthTokenRecord>,
    #[serde(default)]
    pub subs: HashMap<String, McpSubscription>,
    #[serde(default)]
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

pub struct GuestMcpStore {
    file: PathBuf,
    codes: Mutex<HashMap<String, PendingAuthCode>>,
}

impl GuestMcpStore {
    pub fn new(home: &Path) -> Self {
        Self {
            file: home.join("guest-mcp.json"),
            codes: Mutex::new(HashMap::new()),
        }
    }

    pub fn read(&self) -> GuestMcpData {
        fs::read_to_string(&self.file)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn write(&self, data: &GuestMcpData) -> CoreResult<()> {
        let raw = serde_json::to_string(data)
            .map_err(|e| CoreError::internal(format!("guest-mcp.json 직렬화 실패: {e}")))?;
        write_file_atomic_600(&self.file, raw.as_bytes())
            .map_err(|e| CoreError::internal(format!("guest-mcp.json 저장 실패: {e}")))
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
        let mut data = self.read();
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
            .filter(|(id, _)| !active_clients.contains(*id))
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
        self.write(&data)?;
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
        let mut data = self.read();
        let k = sha256_hex(refresh_token);
        let Some(t) = data.tokens.get(&k).cloned() else {
            return Err(CoreError::with_code(400, "invalid_grant", "invalid_grant"));
        };
        let now = now_ms();
        let live_salt = current_guest_salt(&t.gid);
        if t.kind != "refresh"
            || t.exp < now
            || live_salt.as_deref() != Some(t.salt.as_str())
            || client_id.map(|c| !c.is_empty() && c != t.client).unwrap_or(false)
        {
            return Err(CoreError::with_code(400, "invalid_grant", "invalid_grant"));
        }
        data.tokens.remove(&k);
        self.write(&data)?;
        self.issue_tokens(&t.gid, &t.salt, &t.client)
    }

    fn issue_tokens(&self, gid: &str, salt: &str, client: &str) -> CoreResult<(String, String)> {
        let mut data = self.read();
        let now = now_ms();
        data.tokens.retain(|_, v| v.exp > now);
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
        self.write(&data)?;
        Ok((access, refresh))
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
        let allow_test = std::env::var("AGENTTALK_TEST_WEBHOOK_HTTP").is_ok();
        let Some(u) = validate_webhook_url(raw_url, allow_test) else {
            return Err(CoreError::bad("공개 HTTPS 웹훅 주소가 아닙니다."));
        };
        let mut data = self.read();
        let id = format!("sub_{}", random_b64url(12));
        let secret = format!("whsec_{}", random_b64url(24));
        let sub = McpSubscription {
            gid: gid.to_string(),
            salt: salt.to_string(),
            args: BTreeMap::new(),
            url: u.to_string(),
            secret,
            exp: now_ms() + 90 * 86_400_000,
            seen: HashMap::new(),
        };
        data.subs.insert(id.clone(), sub.clone());
        self.write(&data)?;
        Ok((id, sub))
    }

    pub fn unsubscribe(&self, gid: &str, sub_id: &str) -> bool {
        let mut data = self.read();
        let matches = data
            .subs
            .get(sub_id)
            .is_some_and(|s| s.gid == gid);
        if !matches {
            return false;
        }
        data.subs.remove(sub_id);
        let _ = self.write(&data);
        true
    }

    pub fn active_subscriptions(&self) -> Vec<McpSubscription> {
        self.read().subs.into_values().collect()
    }

    pub async fn deliver_webhook(&self, sub: &McpSubscription, payload: &serde_json::Value) -> bool {
        let allow_test = std::env::var("AGENTTALK_TEST_WEBHOOK_HTTP").is_ok();
        let Some(u) = validate_webhook_url(&sub.url, allow_test) else {
            return false;
        };
        if crate::net_guard::resolve_and_check_public(&u, allow_test)
            .await
            .is_err()
        {
            return false;
        }
        let body = serde_json::to_string(payload).unwrap_or_else(|_| "{}".to_string());
        let msg_id = format!("msg_{}", random_b64url(12));
        let ts = now_ms() / 1000;
        let Ok(sig) = sign_mcp_event(&sub.secret, &msg_id, ts, &body) else {
            return false;
        };
        let Ok(client) = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(10))
            .build()
        else {
            return false;
        };
        client
            .post(u.as_str())
            .header("content-type", "application/json")
            .header("webhook-id", &msg_id)
            .header("webhook-timestamp", ts.to_string())
            .header("webhook-signature", sig)
            .body(body)
            .send()
            .await
            .map(|r| r.status().is_success())
            .unwrap_or(false)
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
            .register_client("OpenBot Desktop", &["http://127.0.0.1:10000/mcp-auth".into()])
            .unwrap();
        let verifier = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
        let challenge = pkce_s256(verifier);
        // Dynamic loopback port per RFC 8252
        let dynamic_cb = "http://127.0.0.1:28417/mcp-auth";
        assert!(store
            .validate_authorize_request(&cid, dynamic_cb, "code", "S256", &challenge)
            .is_ok());
        let code = store.issue_auth_code(
            "openbot".into(),
            "salt123".into(),
            cid.clone(),
            dynamic_cb.into(),
            challenge,
        );
        let (access, refresh) = store
            .exchange_code(&code, verifier, &cid, dynamic_cb, |_| Some("salt123".into()))
            .unwrap();
        assert_eq!(
            store
                .verify_bearer(&access, |_| Some(("오라클".into(), "salt123".into())))
                .unwrap()
                .0,
            "openbot"
        );
        // Salt rotation invalidates bearer token immediately
        assert!(store
            .verify_bearer(&access, |_| Some(("오라클".into(), "rotated".into())))
            .is_none());
        // Refresh rotation works with matching salt
        let (access2, _) = store
            .exchange_refresh(&refresh, Some(&cid), |_| Some("salt123".into()))
            .unwrap();
        assert_ne!(access, access2);
        let _ = fs::remove_dir_all(&dir);
    }
}
