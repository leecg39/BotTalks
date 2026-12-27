//! Status and passkey login for the separately supervised Pickle bridge.
use bottalks_core::models::now_ms;
use serde::Deserialize;
use serde_json::{Value, json};
use std::fs;
use std::path::Path;
use std::time::Duration;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BridgeStatus {
    state: String,
    connected: bool,
    updated_at: i64,
}

pub fn logged_in(home: &Path) -> bool {
    fs::read(home.join("pickle-session.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|v| {
            v["login_session_token"]
                .as_str()
                .map(|s| !s.trim().is_empty())
        })
        .unwrap_or(false)
}

/// None means an older bridge without a status file; preserve its heartbeat.
pub fn live_connection(home: &Path) -> Option<bool> {
    let bytes = fs::read(home.join("pickle-bridge-status.json")).ok()?;
    let st: BridgeStatus = match serde_json::from_slice(&bytes) {
        Ok(st) => st,
        Err(_) => return Some(false),
    };
    Some(logged_in(home) && fresh(&st) && st.state == "connected" && st.connected)
}

fn fresh(st: &BridgeStatus) -> bool {
    (0..35_000).contains(&(now_ms() - st.updated_at))
}

fn known_state(state: &str) -> bool {
    matches!(
        state,
        "waiting_login"
            | "auth_required"
            | "app_proof_required"
            | "connecting"
            | "reconnecting"
            | "connected"
            | "stopped"
    )
}

pub fn agent_status(home: &Path, heartbeat: bool) -> Value {
    let logged = logged_in(home);
    let raw_bytes = fs::read(home.join("pickle-bridge-status.json")).ok();
    let has_status_file = raw_bytes.is_some();
    let st = raw_bytes
        .as_deref()
        .and_then(|b| serde_json::from_slice::<BridgeStatus>(b).ok());
    let running = st
        .as_ref()
        .is_some_and(|s| fresh(s) && s.state != "stopped");
    let connected = logged
        && match (&st, has_status_file) {
            (Some(s), _) => fresh(s) && s.state == "connected" && s.connected,
            (None, false) => heartbeat,
            (None, true) => false,
        };
    let state = if !logged {
        "waiting_login"
    } else if let Some(st) = st.as_ref().filter(|s| fresh(s) && known_state(&s.state)) {
        st.state.as_str()
    } else if connected {
        "connected"
    } else {
        "stopped"
    };
    let (need, why) = match state {
        "waiting_login" => (
            Some("login"),
            Some("피클 로그인이 필요합니다. 패스키로 로그인하면 자동으로 연결됩니다."),
        ),
        "auth_required" => (
            Some("login"),
            Some("피클 로그인이 만료되었습니다. 패스키로 다시 로그인해 주세요."),
        ),
        "app_proof_required" => (
            Some("app_proof"),
            Some(
                "피클 서버가 공식 앱 로그인만 허용하고 있습니다. 아래 「웹 연결」로 피클을 초대해 주세요.",
            ),
        ),
        "connecting" | "reconnecting" => (None, Some("피클 연결을 자동으로 복구하고 있습니다.")),
        "connected" => (None, None),
        _ => (None, Some("피클 자동 연결 브리지가 멈췄습니다.")),
    };
    json!({
        "label": "피클", "connected": connected, "running": running || (!has_status_file && heartbeat),
        "ready": connected, "need": need, "why": why, "state": state, "autoConnect": running,
    })
}

pub async fn passkey_request(port: u16, owner_token: &str, action: &str) -> Value {
    let unavailable = || {
        json!({
            "ok": false, "active": false, "state": "error", "errorCode": "bridge_unavailable",
            "error": "피클 자동 연결 브리지가 실행 중인지 확인해 주세요.",
        })
    };
    let Some(control_port) = port.checked_add(21) else {
        return unavailable();
    };
    let Ok(client) = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(3))
        .build()
    else {
        return unavailable();
    };
    let url = format!("http://127.0.0.1:{control_port}/passkey/{action}");
    let request = if action == "status" {
        client.get(url)
    } else {
        client.post(url)
    };
    match request.header("x-agenttalk", owner_token).send().await {
        Ok(response) if response.status().is_success() => response
            .json::<Value>()
            .await
            .ok()
            .filter(|v| {
                !owner_token.is_empty()
                    && !v.to_string().contains(owner_token)
                    && v.get("qr").is_none_or(|q| {
                        q.is_null()
                            || q.as_str().is_some_and(|s| {
                                s.trim_start().starts_with("<svg")
                                    && !s.to_ascii_lowercase().contains("<script")
                            })
                    })
            })
            .unwrap_or_else(unavailable),
        _ => unavailable(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_and_fresh_health_are_required_for_connected_status() {
        let home = std::env::temp_dir().join(format!("pickle-status-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&home).unwrap();
        assert_eq!(agent_status(&home, true)["connected"], false);
        fs::write(
            home.join("pickle-session.json"),
            r#"{"login_session_token":"test"}"#,
        )
        .unwrap();
        let write = |state: &str, connected: bool, at: i64| {
            fs::write(
                home.join("pickle-bridge-status.json"),
                json!({"state":state,"connected":connected,"updatedAt":at}).to_string(),
            )
            .unwrap();
        };
        write("app_proof_required", false, now_ms());
        assert_eq!(agent_status(&home, true)["need"], "app_proof");
        assert_eq!(live_connection(&home), Some(false));
        write("connected", true, now_ms());
        assert_eq!(live_connection(&home), Some(true));
        write("connected", true, now_ms() - 40_000);
        assert_eq!(agent_status(&home, true)["connected"], false);
        assert_eq!(agent_status(&home, true)["need"], Value::Null);
        assert_eq!(live_connection(&home), Some(false));
        fs::write(home.join("pickle-bridge-status.json"), "{corrupt").unwrap();
        assert_eq!(agent_status(&home, true)["connected"], false);
        assert_eq!(live_connection(&home), Some(false));
        fs::write(home.join("pickle-session.json"), "{broken").unwrap();
        write("connected", true, now_ms());
        assert_eq!(agent_status(&home, true)["need"], "login");
        assert_eq!(live_connection(&home), Some(false));
        fs::remove_dir_all(home).unwrap();
    }
}
