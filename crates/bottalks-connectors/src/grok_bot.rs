//! Grok Bot desktop non-secret status, roster, and avatar cache reader.
//! Reads ONLY: `desktop-status.json`, `sand-client-persistence/*.roster.last-roster` &
//! `*.selection.last-agent`, `roster-avatars/*`.
//! NEVER accesses `sand-secrets.json`, `Cookies`, or `automation-webhook-keys`.

use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::UNIX_EPOCH;

const B32: &[u8] = b"abcdefghijklmnopqrstuvwxyz234567";

fn safe_key_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[A-Za-z0-9_.-]{1,80}$").unwrap())
}

pub fn decode_base32(input: &str) -> String {
    let mut bits: u32 = 0;
    let mut val: u32 = 0;
    let mut out = Vec::new();
    for b in input.to_ascii_lowercase().bytes() {
        let Some(idx) = B32.iter().position(|&c| c == b) else {
            continue;
        };
        val = (val << 5) | (idx as u32);
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push(((val >> bits) & 0xff) as u8);
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn grok_bot_data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("GROK_BOT_DIR") {
        return PathBuf::from(dir);
    }
    let home = bottalks_core::config::default_home_dir();
    #[cfg(target_os = "macos")]
    {
        home.join("Library/Application Support/Grok Bot")
    }
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join("AppData/Roaming"))
            .join("Grok Bot")
    }
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"))
            .join("Grok Bot")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GrokBotAgent {
    pub id: String,
    pub name: String,
    pub description: String,
    pub avatar_key: Option<String>,
    pub avatar_sig: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GrokBotPrimary {
    pub id: String,
    pub name: String,
    pub avatar_key: Option<String>,
    pub avatar_sig: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct GrokBotInfo {
    pub installed: bool,
    pub running: bool,
    pub signed_in: bool,
    pub app_version: Option<String>,
    pub primary: Option<GrokBotPrimary>,
    pub agents: Vec<GrokBotAgent>,
    pub agent_count: usize,
}

#[derive(Debug, Clone)]
pub struct AvatarFile {
    pub file_path: PathBuf,
    pub size: u64,
    pub sig: String,
}

pub fn find_grok_bot_avatar(avatar_key: &str, data_dir: &Path) -> Option<AvatarFile> {
    if !safe_key_re().is_match(avatar_key) {
        return None;
    }
    let file_path = data_dir.join("roster-avatars").join(avatar_key);
    let meta = fs::metadata(&file_path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > 1_500_000 {
        return None;
    }
    let mtime_sec = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    Some(AvatarFile {
        file_path,
        size: meta.len(),
        sig: format!("{}:{}:{}", avatar_key, meta.len(), mtime_sec),
    })
}

fn pid_alive(pid: i64) -> bool {
    if pid <= 0 || pid > i32::MAX as i64 {
        return false;
    }
    #[cfg(unix)]
    {
        // SAFETY: kill(pid, 0) only probes process existence without sending a signal.
        let rc = unsafe { libc::kill(pid as libc::pid_t, 0) };
        if rc == 0 {
            return true;
        }
        std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
    #[cfg(windows)]
    {
        std::process::Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH"])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).contains(&pid.to_string()))
            .unwrap_or(false)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = pid;
        false
    }
}

fn read_json(path: &Path) -> Option<Value> {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
}

pub fn read_grok_bot_info(data_dir: &Path) -> GrokBotInfo {
    let app_bundle = cfg!(target_os = "macos")
        && std::env::var_os("GROK_BOT_DIR").is_none()
        && Path::new("/Applications/Grok Bot.app").exists();
    let installed = app_bundle || data_dir.exists();
    if !installed {
        return GrokBotInfo::default();
    }

    let st = read_json(&data_dir.join("desktop-status.json")).unwrap_or(Value::Null);
    let running = st.get("pid").and_then(|v| v.as_i64()).map(pid_alive).unwrap_or(false);
    let signed_in = st.get("signedIn").and_then(|v| v.as_bool()).unwrap_or(false);
    let app_version = st
        .get("appVersion")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().chars().take(32).collect::<String>())
        .filter(|s| !s.is_empty());

    let persist_dir = data_dir.join("sand-client-persistence");
    let mut rosters: Vec<(String, PathBuf, u128)> = Vec::new();
    let mut selections: HashMap<String, String> = HashMap::new();

    if let Ok(entries) = fs::read_dir(&persist_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name_str) = name.to_str() else {
                continue;
            };
            if !name_str.ends_with(".blob") {
                continue;
            }
            let key = decode_base32(&name_str[..name_str.len() - 5]);
            let fp = entry.path();
            if let Some(account) = key.strip_suffix(".roster.last-roster") {
                let mtime = fs::metadata(&fp)
                    .ok()
                    .and_then(|m| m.modified().ok())
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_millis())
                    .unwrap_or(0);
                rosters.push((account.to_string(), fp, mtime));
            } else if let Some(account) = key.strip_suffix(".selection.last-agent")
                && let Some(j) = read_json(&fp)
                    && let Some(aid) = j
                        .pointer("/value/agentId")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        selections.insert(account.to_string(), aid.to_string());
                    }
        }
    }

    rosters.sort_by_key(|r| std::cmp::Reverse(r.2));
    let mut agents = Vec::new();
    let mut primary = None;

    if let Some((account, fp, _)) = rosters.first() {
        if let Some(j) = read_json(fp)
            && let Some(rows) = j.pointer("/value/rows").and_then(|v| v.as_array()) {
                for r in rows {
                    if r.get("isHiddenFromSidebar").and_then(|v| v.as_bool()) == Some(true)
                        || r.get("isRemovedFromSidebar").and_then(|v| v.as_bool()) == Some(true)
                    {
                        continue;
                    }
                    let id = r
                        .get("id")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .unwrap_or("");
                    let name: String = r
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                        .chars()
                        .take(60)
                        .collect();
                    if id.is_empty() || name.is_empty() {
                        continue;
                    }
                    let description: String = r
                        .get("description")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                        .chars()
                        .take(140)
                        .collect();
                    let av_key = r
                        .pointer("/avatarPhoto/key")
                        .and_then(|v| v.as_str())
                        .filter(|k| safe_key_re().is_match(k));
                    let av = av_key.and_then(|k| find_grok_bot_avatar(k, data_dir));
                    agents.push(GrokBotAgent {
                        id: id.to_string(),
                        name,
                        description,
                        avatar_key: av.as_ref().and_then(|_| av_key.map(str::to_string)),
                        avatar_sig: av.map(|a| a.sig),
                    });
                    if agents.len() >= 50 {
                        break;
                    }
                }
            }
        let sel_id = selections.get(account).map(String::as_str);
        primary = sel_id
            .and_then(|sid| agents.iter().find(|a| a.id == sid))
            .or_else(|| agents.first())
            .map(|a| GrokBotPrimary {
                id: a.id.clone(),
                name: a.name.clone(),
                avatar_key: a.avatar_key.clone(),
                avatar_sig: a.avatar_sig.clone(),
            });
    }

    let agent_count = agents.len();
    GrokBotInfo {
        installed,
        running,
        signed_in,
        app_version,
        primary,
        agents,
        agent_count,
    }
}

/// Starts a non-blocking filesystem watcher on Grok Bot's persistence directory so cache
/// changes trigger profile/roster refreshes automatically.
pub fn watch_grok_bot_dir<F>(data_dir: &Path, mut on_change: F) -> Option<RecommendedWatcher>
where
    F: FnMut() + Send + 'static,
{
    let persist = data_dir.join("sand-client-persistence");
    if !persist.exists() {
        return None;
    }
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        if res.is_ok() {
            on_change();
        }
    })
    .ok()?;
    watcher.watch(&persist, RecursiveMode::NonRecursive).ok()?;
    Some(watcher)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_b32(s: &str) -> String {
        let mut bits = 0u32;
        let mut val = 0u32;
        let mut out = String::new();
        for b in s.bytes() {
            val = (val << 8) | (b as u32);
            bits += 8;
            while bits >= 5 {
                bits -= 5;
                out.push(B32[((val >> bits) & 31) as usize] as char);
            }
        }
        if bits > 0 {
            out.push(B32[((val << (5 - bits)) & 31) as usize] as char);
        }
        out
    }

    #[test]
    fn reads_non_secret_roster_and_skips_hidden() {
        let dir = std::env::temp_dir().join(format!("bottalks-gb-{}", rand::random::<u64>()));
        let persist = dir.join("sand-client-persistence");
        let avatars = dir.join("roster-avatars");
        fs::create_dir_all(&persist).unwrap();
        fs::create_dir_all(&avatars).unwrap();
        fs::write(
            dir.join("desktop-status.json"),
            format!(r#"{{"pid":{},"appVersion":"1.11.1","signedIn":true}}"#, std::process::id()),
        )
        .unwrap();
        fs::write(avatars.join("av1"), b"\x89PNG\r\n\x1a\n1234567890").unwrap();
        let acct = "sand.client.slice.account.test";
        fs::write(
            persist.join(format!("{}.blob", encode_b32(&format!("{acct}.roster.last-roster")))),
            r#"{"value":{"rows":[{"id":"a1","name":"안나","description":"대표","avatarPhoto":{"key":"av1"}},{"id":"a2","name":"숨김","isHiddenFromSidebar":true}]}}"#,
        )
        .unwrap();
        let info = read_grok_bot_info(&dir);
        assert!(info.installed);
        assert!(info.signed_in);
        assert_eq!(info.agent_count, 1);
        assert_eq!(info.primary.as_ref().unwrap().name, "안나");
        assert!(info.agents[0].avatar_sig.is_some());
        let _ = fs::remove_dir_all(&dir);
    }
}
