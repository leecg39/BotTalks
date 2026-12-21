use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalPeerEntry {
    pub session_id: Option<String>,
    pub app_id: Option<String>,
    pub name: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bridge_session_id: Option<String>,
    pub last: i64,
}

fn read_json(path: &Path) -> Option<Value> {
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

fn list_dir(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir)
        .ok()
        .map(|rd| rd.filter_map(|e| e.ok().map(|x| x.path())).collect())
        .unwrap_or_default()
}

#[cfg(unix)]
pub fn pid_alive(pid: i64) -> bool {
    if pid <= 0 || pid > i32::MAX as i64 {
        return false;
    }
    // SAFETY: kill(pid, 0) checks process existence without delivering a signal.
    let rc = unsafe { libc::kill(pid as libc::pid_t, 0) };
    if rc == 0 {
        return true;
    }
    std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(windows)]
pub fn pid_alive(pid: i64) -> bool {
    if pid <= 0 || pid > u32::MAX as i64 {
        return false;
    }
    let pid_field = format!(",\"{pid}\",");
    std::process::Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .output()
        .is_ok_and(|o| {
            o.status.success() && String::from_utf8_lossy(&o.stdout).contains(&pid_field)
        })
}

#[cfg(not(any(unix, windows)))]
pub fn pid_alive(pid: i64) -> bool {
    let _ = pid;
    false
}

fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn claude_app_dir(home: &Path) -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        home.join("Library")
            .join("Application Support")
            .join("Claude")
    }
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join("AppData").join("Roaming"))
            .join("Claude")
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"))
            .join("Claude")
    }
}

/// Discovers local Claude sessions without ever reading credentials or secret files.
pub fn local_peers() -> Vec<LocalPeerEntry> {
    local_peers_in(&home_dir())
}

pub fn local_peers_in(home: &Path) -> Vec<LocalPeerEntry> {
    let mut live: HashMap<String, Value> = HashMap::new();
    let sessions_dir = home.join(".claude").join("sessions");
    for path in list_dir(&sessions_dir) {
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Some(d) = read_json(&path) else { continue };
        let Some(sid) = d.get("sessionId").and_then(|v| v.as_str()) else {
            continue;
        };
        let pid = d.get("pid").and_then(|v| v.as_i64()).unwrap_or(0);
        let name = d.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let has_sock = d
            .get("messagingSocketPath")
            .and_then(|v| v.as_str())
            .is_some_and(|s| !s.is_empty());
        if pid_alive(pid) && !name.is_empty() && has_sock {
            live.insert(sid.to_string(), d);
        }
    }

    let mut by_id: HashMap<String, Value> = HashMap::new();
    let app_sessions = claude_app_dir(home).join("claude-code-sessions");
    for a in list_dir(&app_sessions) {
        for b in list_dir(&a) {
            for file in list_dir(&b) {
                let fname = file.file_name().and_then(|s| s.to_str()).unwrap_or("");
                if !fname.starts_with("local_") || !fname.ends_with(".json") {
                    continue;
                }
                let Some(d) = read_json(&file) else { continue };
                let Some(sid) = d.get("sessionId").and_then(|v| v.as_str()) else {
                    continue;
                };
                if !sid.starts_with("local_") {
                    continue;
                }
                let next_last = d
                    .get("lastActivityAt")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0);
                if let Some(prev) = by_id.get(sid) {
                    let prev_last = prev
                        .get("lastActivityAt")
                        .and_then(|v| v.as_i64())
                        .unwrap_or(0);
                    if prev_last >= next_last {
                        continue;
                    }
                }
                by_id.insert(sid.to_string(), d);
            }
        }
    }

    let mut seen_live: HashSet<String> = HashSet::new();
    let mut out: Vec<LocalPeerEntry> = Vec::new();
    for d in by_id.values() {
        if d.get("isArchived").and_then(|v| v.as_bool()) == Some(true) {
            continue;
        }
        let app_sid = d
            .get("sessionId")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let cli_sid = d.get("cliSessionId").and_then(|v| v.as_str());
        let l = cli_sid.and_then(|id| live.get(id)).or_else(|| {
            live.values()
                .find(|x| x.get("hostSessionId").and_then(|v| v.as_str()) == Some(app_sid.as_str()))
        });
        if let Some(lv) = l
            && let Some(lsid) = lv.get("sessionId").and_then(|v| v.as_str())
        {
            seen_live.insert(lsid.to_string());
        }
        let title = d
            .get("title")
            .and_then(|v| v.as_str())
            .or_else(|| l.and_then(|lv| lv.get("name").and_then(|v| v.as_str())))
            .unwrap_or("")
            .trim();
        let name = if title.is_empty() {
            "이름 없는 세션".to_string()
        } else {
            title.to_string()
        };
        let status = l
            .and_then(|lv| lv.get("status").and_then(|v| v.as_str()))
            .map(|s| s.to_string())
            .unwrap_or_else(|| {
                if l.is_some() {
                    "idle".to_string()
                } else {
                    "resting".to_string()
                }
            });
        out.push(LocalPeerEntry {
            session_id: l
                .and_then(|lv| lv.get("sessionId").and_then(|v| v.as_str()))
                .map(|s| s.to_string()),
            app_id: Some(app_sid),
            name,
            status,
            bridge_session_id: l
                .and_then(|lv| lv.get("bridgeSessionId").and_then(|v| v.as_str()))
                .map(|s| s.to_string()),
            last: d
                .get("lastActivityAt")
                .and_then(|v| v.as_i64())
                .unwrap_or(0),
        });
    }

    let gone: HashSet<&str> = by_id
        .iter()
        .filter(|(_, v)| v.get("isArchived").and_then(|b| b.as_bool()) == Some(true))
        .map(|(k, _)| k.as_str())
        .collect();
    let gone_cli: HashSet<&str> = by_id
        .values()
        .filter(|v| v.get("isArchived").and_then(|b| b.as_bool()) == Some(true))
        .filter_map(|v| v.get("cliSessionId").and_then(|s| s.as_str()))
        .collect();

    for (k, d) in &live {
        if seen_live.contains(k) {
            continue;
        }
        let host_sid = d.get("hostSessionId").and_then(|v| v.as_str());
        if host_sid.is_some_and(|h| gone.contains(h)) || gone_cli.contains(k.as_str()) {
            continue;
        }
        out.push(LocalPeerEntry {
            session_id: Some(k.clone()),
            app_id: host_sid.map(|s| s.to_string()),
            name: d
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("이름 없는 세션")
                .to_string(),
            status: d
                .get("status")
                .and_then(|v| v.as_str())
                .unwrap_or("idle")
                .to_string(),
            bridge_session_id: d
                .get("bridgeSessionId")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string()),
            last: d.get("updatedAt").and_then(|v| v.as_i64()).unwrap_or(0),
        });
    }

    out.sort_by(|a, b| {
        let ar = a.status == "resting";
        let br = b.status == "resting";
        ar.cmp(&br).then_with(|| b.last.cmp(&a.last))
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_process_is_alive() {
        assert!(pid_alive(std::process::id() as i64));
        assert!(!pid_alive(999_999_999));
    }

    #[test]
    fn discovers_live_session_file() {
        let dir = std::env::temp_dir().join(format!("bt-peers-{}", uuid::Uuid::new_v4()));
        let sdir = dir.join(".claude").join("sessions");
        fs::create_dir_all(&sdir).unwrap();
        let pid = std::process::id();
        fs::write(
            sdir.join("s1.json"),
            serde_json::json!({
                "sessionId": "cli-123",
                "pid": pid,
                "name": "Dev Session",
                "status": "idle",
                "messagingSocketPath": "/tmp/fake.sock",
                "updatedAt": 100
            })
            .to_string(),
        )
        .unwrap();

        let peers = local_peers_in(&dir);
        assert_eq!(peers.len(), 1);
        assert_eq!(peers[0].name, "Dev Session");
        assert_eq!(peers[0].session_id.as_deref(), Some("cli-123"));
        let _ = fs::remove_dir_all(&dir);
    }
}
