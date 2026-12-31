//! Web Guest store (`web.json`) compatible with Node.js `webguest.mjs` scrypt hashes and sessions.

use base64::Engine;
use bottalks_core::asks::WakePolicy;
use bottalks_core::auth::write_file_atomic_600;
use bottalks_core::error::{CoreError, CoreResult};
use bottalks_core::models::{deserialize_null_default, now_ms};
use bottalks_core::secret::constant_time_str_eq;
use rand::RngCore;
use scrypt::{Params, scrypt};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const PRESETS: &[(&str, &str, &str)] = &[
    ("pickle", "피클 (웹)", "aigit"),
    ("keyring", "키링 (웹)", "keyring"),
    ("dots", "닷츠 (웹)", "dots"),
    ("grok", "그록봇 (웹)", "grok"),
    ("openbot", "오픈봇 (웹)", "openbot"),
];

pub fn preset_info(id: &str) -> Option<(&'static str, &'static str)> {
    PRESETS
        .iter()
        .find(|(pid, _, _)| *pid == id)
        .map(|(_, name, user)| (*name, *user))
}

pub fn guest_of(p: &bottalks_core::models::Person) -> Option<&str> {
    if p.machine == "tool" && p.mux.as_deref() == Some(bottalks_core::models::WEB_MUX) {
        Some(p.harness.as_deref().unwrap_or("pickle"))
    } else {
        None
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GuestSessionRecord {
    pub h: String,
    pub exp: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebGuestRecord {
    pub id: String,
    pub name: String,
    pub user: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub salt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hash: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub sessions: Vec<GuestSessionRecord>,
    #[serde(default)]
    pub wake: WakePolicy,
}

impl WebGuestRecord {
    pub fn is_ready(&self) -> bool {
        self.salt.as_deref().map(|s| !s.is_empty()).unwrap_or(false)
            && self.hash.as_deref().map(|h| !h.is_empty()).unwrap_or(false)
    }

    /// 만료되지 않은 웹 로그인이 하나라도 있는지(MCP 손님은 OAuth를 쓰므로 해당 없음)
    pub fn has_live_session(&self, now: i64) -> bool {
        self.is_ready() && self.sessions.iter().any(|s| s.exp > now)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct WebConfig {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub on: bool,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub guests: Vec<WebGuestRecord>,
}

/// Legacy single-guest `web.json` shape (`webguest.mjs` `norm()` compatibility).
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyWebConfigRaw {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    on: bool,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    guests: Option<Vec<WebGuestRecord>>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    user: Option<String>,
    #[serde(default)]
    salt: Option<String>,
    #[serde(default)]
    hash: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    sessions: Vec<GuestSessionRecord>,
}

impl LegacyWebConfigRaw {
    fn into_config(self) -> WebConfig {
        if let Some(guests) = self.guests.filter(|g| !g.is_empty()) {
            return WebConfig {
                on: self.on,
                url: self.url,
                guests,
            };
        }
        let mut guests = Vec::new();
        if self.salt.is_some() || self.hash.is_some() || self.user.is_some() {
            guests.push(WebGuestRecord {
                id: "pickle".to_string(),
                name: self
                    .name
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "피클 (웹)".to_string()),
                user: self
                    .user
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "aigit".to_string()),
                salt: self.salt,
                hash: self.hash,
                sessions: self.sessions,
                wake: WakePolicy::All,
            });
        }
        WebConfig {
            on: self.on,
            url: self.url,
            guests,
        }
    }
}

fn sha256_hex(input: &str) -> String {
    let mut h = Sha256::new();
    h.update(input.as_bytes());
    hex::encode(h.finalize())
}

/// Computes scrypt with Node.js default parameters (N=16384, r=8, p=1, dkLen=32) so existing
/// `web.json` password hashes created by Node's `crypto.scryptSync(pass, saltHex, 32)` verify identically.
pub fn scrypt_hash_node_compat(pass: &str, salt: &str) -> String {
    let params = Params::new(14, 8, 1, 32).expect("valid scrypt params");
    let clipped: String = pass.chars().take(200).collect();
    let mut out = [0u8; 32];
    scrypt(clipped.as_bytes(), salt.as_bytes(), &params, &mut out).expect("scrypt succeeded");
    hex::encode(out)
}

pub struct WebStore {
    file: PathBuf,
    io_lock: Mutex<()>,
}

impl WebStore {
    pub fn new(home: &Path) -> Self {
        Self {
            file: home.join("web.json"),
            io_lock: Mutex::new(()),
        }
    }

    fn read_checked_unlocked(&self) -> CoreResult<WebConfig> {
        match fs::read_to_string(&self.file) {
            Ok(s) => serde_json::from_str::<LegacyWebConfigRaw>(&s)
                .map(LegacyWebConfigRaw::into_config)
                .map_err(|e| CoreError::internal(format!("web.json 파싱 실패: {e}"))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(WebConfig::default()),
            Err(e) => Err(CoreError::internal(format!("web.json 읽기 실패: {e}"))),
        }
    }

    fn read_unlocked(&self) -> WebConfig {
        self.read_checked_unlocked().unwrap_or_default()
    }

    fn write_unlocked(&self, cfg: &WebConfig) -> CoreResult<()> {
        let raw = serde_json::to_string(cfg)
            .map_err(|e| CoreError::internal(format!("web.json 직렬화 실패: {e}")))?;
        write_file_atomic_600(&self.file, raw.as_bytes())
            .map_err(|e| CoreError::internal(format!("web.json 저장 실패: {e}")))
    }

    pub fn read(&self) -> WebConfig {
        let _guard = self.io_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.read_unlocked()
    }

    pub fn write(&self, cfg: &WebConfig) -> CoreResult<()> {
        let _guard = self.io_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.write_unlocked(cfg)
    }

    /// Changes the file in one step, so that no other change gets lost.
    /// Refuses to overwrite an existing corrupted web.json with empty defaults.
    pub fn change(&self, edit: impl FnOnce(&mut WebConfig) -> CoreResult<()>) -> CoreResult<()> {
        let _guard = self.io_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut cfg = self.read_checked_unlocked()?;
        edit(&mut cfg)?;
        self.write_unlocked(&cfg)
    }

    pub fn ready_guests(&self) -> Vec<WebGuestRecord> {
        self.read()
            .guests
            .into_iter()
            .filter(|g| g.is_ready())
            .collect()
    }

    pub fn add_guest(&self, id: &str) -> CoreResult<()> {
        let (name, user) =
            preset_info(id).ok_or_else(|| CoreError::bad("더할 수 없는 손님입니다"))?;
        let _guard = self.io_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut cfg = self.read_checked_unlocked()?;
        if !cfg.guests.iter().any(|g| g.id == id) {
            cfg.guests.push(WebGuestRecord {
                id: id.to_string(),
                name: name.to_string(),
                user: user.to_string(),
                salt: None,
                hash: None,
                sessions: Vec::new(),
                wake: WakePolicy::None,
            });
            self.write_unlocked(&cfg)?;
        }
        Ok(())
    }

    /// Whom the guest can wake now. One that was removed can wake nobody.
    pub fn wake_policy(&self, id: &str) -> WakePolicy {
        let guests = self.read().guests.into_iter();
        guests
            .filter(|g| g.id == id)
            .map(|g| g.wake)
            .next()
            .unwrap_or(WakePolicy::None)
    }

    pub fn set_wake(&self, id: &str, wake: WakePolicy) -> CoreResult<()> {
        self.change(|cfg| {
            let g = cfg.guests.iter_mut().find(|g| g.id == id);
            g.ok_or_else(|| CoreError::bad("없는 손님입니다"))?.wake = wake;
            Ok(())
        })
    }

    pub fn remove_guest(&self, id: &str) -> CoreResult<()> {
        let _guard = self.io_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut cfg = self.read_checked_unlocked()?;
        cfg.guests.retain(|g| g.id != id);
        self.write_unlocked(&cfg)
    }

    pub fn new_pass(&self, id: &str) -> CoreResult<(String, String)> {
        let _guard = self.io_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut cfg = self.read_checked_unlocked()?;
        let g = cfg
            .guests
            .iter_mut()
            .find(|g| g.id == id)
            .ok_or_else(|| CoreError::bad("없는 손님입니다"))?;
        let mut pbytes = [0u8; 15];
        let mut sbytes = [0u8; 16];
        rand::thread_rng().fill_bytes(&mut pbytes);
        rand::thread_rng().fill_bytes(&mut sbytes);
        let pass = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(pbytes);
        let salt = hex::encode(sbytes);
        let hash = scrypt_hash_node_compat(&pass, &salt);
        g.salt = Some(salt);
        g.hash = Some(hash);
        g.sessions.clear();
        let user = g.user.clone();
        self.write_unlocked(&cfg)?;
        Ok((user, pass))
    }

    pub fn check_credentials(&self, user: &str, pass: &str) -> Option<String> {
        let cfg = self.read();
        let g = cfg.guests.iter().find(|x| x.is_ready() && x.user == user);
        let salt = g
            .and_then(|x| x.salt.as_deref())
            .unwrap_or("00000000000000000000000000000000");
        let computed = scrypt_hash_node_compat(pass, salt);
        let guest = g?;
        let expected = guest.hash.as_deref()?;
        if constant_time_str_eq(&computed, expected) {
            Some(guest.id.clone())
        } else {
            None
        }
    }

    pub fn create_session(&self, guest_id: &str) -> CoreResult<String> {
        let _guard = self.io_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut cfg = self.read_checked_unlocked()?;
        let g = cfg
            .guests
            .iter_mut()
            .find(|g| g.id == guest_id)
            .ok_or_else(|| CoreError::bad("없는 손님입니다"))?;
        let mut raw = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut raw);
        let token = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw);
        let now = now_ms();
        g.sessions.retain(|s| s.exp > now);
        if g.sessions.len() >= 20 {
            let drain = g.sessions.len() - 19;
            g.sessions.drain(0..drain);
        }
        g.sessions.push(GuestSessionRecord {
            h: sha256_hex(&token),
            exp: now + 30 * 86_400_000,
        });
        self.write_unlocked(&cfg)?;
        Ok(token)
    }

    pub fn who(&self, cookie_token: &str) -> Option<(String, String)> {
        if cookie_token.is_empty() {
            return None;
        }
        let h = sha256_hex(cookie_token);
        let now = now_ms();
        let cfg = self.read();
        cfg.guests
            .into_iter()
            .find(|g| g.is_ready() && g.sessions.iter().any(|s| s.h == h && s.exp > now))
            .map(|g| (g.id, g.name))
    }

    pub fn logout(&self, cookie_token: &str) -> CoreResult<()> {
        if cookie_token.is_empty() {
            return Ok(());
        }
        let h = sha256_hex(cookie_token);
        let _guard = self.io_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut cfg = self.read_checked_unlocked()?;
        for g in &mut cfg.guests {
            g.sessions.retain(|s| s.h != h);
        }
        self.write_unlocked(&cfg)
    }

    pub fn end_all_sessions(&self) -> CoreResult<()> {
        let _guard = self.io_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut cfg = self.read_checked_unlocked()?;
        for g in &mut cfg.guests {
            g.sessions.clear();
        }
        self.write_unlocked(&cfg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrypt_matches_and_cookie_sessions_work() {
        let dir = std::env::temp_dir().join(format!("bottalks-web-{}", rand::random::<u64>()));
        fs::create_dir_all(&dir).unwrap();
        let store = WebStore::new(&dir);
        store.add_guest("grok").unwrap();
        let (user, pass) = store.new_pass("grok").unwrap();
        assert_eq!(user, "grok");
        assert_eq!(
            store.check_credentials(&user, &pass).as_deref(),
            Some("grok")
        );
        assert!(store.check_credentials(&user, "wrong-password").is_none());
        let tok = store.create_session("grok").unwrap();
        assert_eq!(store.who(&tok).unwrap().0, "grok");
        store.logout(&tok).unwrap();
        assert!(store.who(&tok).is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_new_guest_wakes_nobody_and_an_older_one_keeps_what_it_could() {
        let dir = std::env::temp_dir().join(format!("bottalks-web-wake-{}", rand::random::<u64>()));
        fs::create_dir_all(&dir).unwrap();
        let older = serde_json::json!({
            "on": true,
            "guests": [{ "id": "grok", "name": "그록", "user": "grok" }],
        });
        fs::write(dir.join("web.json"), older.to_string()).unwrap();
        let store = WebStore::new(&dir);
        store.add_guest("openbot").unwrap();
        assert_eq!(store.wake_policy("grok"), WakePolicy::All);
        assert_eq!(store.wake_policy("openbot"), WakePolicy::None);

        let picked = WakePolicy::Only(vec!["s1".to_string()]);
        store.set_wake("openbot", picked.clone()).unwrap();
        assert!(store.set_wake("dots", WakePolicy::All).is_err());
        store.new_pass("openbot").unwrap();
        let again = WebStore::new(&dir);
        assert_eq!(again.wake_policy("openbot"), picked);
        assert_eq!(again.wake_policy("grok"), WakePolicy::All);
        assert_eq!(again.read().guests.len(), 2);

        store.remove_guest("grok").unwrap();
        assert_eq!(store.wake_policy("grok"), WakePolicy::None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_single_guest_web_json_migrates_to_pickle_guest() {
        let dir = std::env::temp_dir().join(format!("bottalks-web-leg-{}", rand::random::<u64>()));
        fs::create_dir_all(&dir).unwrap();
        let salt = "0123456789abcdef0123456789abcdef";
        let hash = scrypt_hash_node_compat("secret-pass", salt);
        let legacy = serde_json::json!({
            "on": true,
            "url": "https://box.tail.ts.net",
            "user": "aigit",
            "salt": salt,
            "hash": hash,
            "sessions": []
        });
        fs::write(dir.join("web.json"), legacy.to_string()).unwrap();

        let store = WebStore::new(&dir);
        let cfg = store.read();
        assert!(cfg.on);
        assert_eq!(cfg.guests.len(), 1);
        assert_eq!(cfg.guests[0].id, "pickle");
        assert_eq!(cfg.guests[0].wake, WakePolicy::All, "as it was before");
        assert_eq!(
            store.check_credentials("aigit", "secret-pass").as_deref(),
            Some("pickle")
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
