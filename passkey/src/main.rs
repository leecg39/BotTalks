use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use reqwest::header::{ACCEPT, CONTENT_TYPE, HeaderMap, HeaderValue, USER_AGENT};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;
use webauthn_authenticator_rs::AuthenticatorBackendHashedClientData;
use webauthn_authenticator_rs::cable::connect_cable_authenticator;
use webauthn_authenticator_rs::prelude::WebauthnCError;
use webauthn_authenticator_rs::types::{CableRequestType, CableState, EnrollSampleStatus};
use webauthn_authenticator_rs::ui::UiCallback;
use webauthn_rs_proto::RequestChallengeResponse;

const PICKLE_BASE: &str = "https://character-api-prod.picklemem.com";
const EXPECTED_RP_ID: &str = "pickle.com";
const VERSION: &str = env!("CARGO_PKG_VERSION");

static STDOUT_LOCK: Mutex<()> = Mutex::new(());

fn emit(v: Value) {
    let _g = STDOUT_LOCK.lock().ok();
    let mut out = io::stdout().lock();
    let _ = writeln!(out, "{v}");
    let _ = out.flush();
}

fn emit_status(state: &str) {
    emit(json!({ "event": "status", "state": state }));
}

fn emit_error_and_exit(code: &str, message: &str, exit_code: i32) -> ! {
    emit(json!({ "event": "error", "code": code, "message": message }));
    std::process::exit(exit_code);
}

#[derive(Debug)]
struct JsonUi;

impl UiCallback for JsonUi {
    fn request_pin(&self) -> Option<String> {
        None
    }

    fn request_touch(&self) {
        emit_status("waiting_touch");
    }

    fn processing(&self) {
        emit_status("processing");
    }

    fn fingerprint_enrollment_feedback(
        &self,
        _remaining_samples: u32,
        _feedback: Option<EnrollSampleStatus>,
    ) {
    }

    fn cable_qr_code(&self, _request_type: CableRequestType, url: String) {
        emit(json!({ "event": "qr", "url": url }));
    }

    fn dismiss_qr_code(&self) {
        emit_status("connected");
    }

    fn cable_status_update(&self, state: CableState) {
        let s = match state {
            CableState::ConnectingToTunnelServer => "connecting",
            CableState::Handshaking => "handshaking",
            CableState::WaitingForAuthenticatorResponse => "waiting_touch",
            CableState::Processing => "processing",
            _ => "connecting",
        };
        emit_status(s);
    }
}

fn app_headers() -> HeaderMap {
    let mut h = HeaderMap::new();
    h.insert(
        USER_AGENT,
        HeaderValue::from_static("Pickle/202611071128 CFNetwork/3860.700.1 Darwin/25.6.0"),
    );
    h.insert("x-client-platform", HeaderValue::from_static("ios"));
    h.insert("x-client-version", HeaderValue::from_static("1.1.23"));
    h.insert("x-client-build", HeaderValue::from_static("202611301928"));
    h.insert(
        "x-client-launch-id",
        HeaderValue::from_str(&Uuid::new_v4().to_string().to_uppercase()).unwrap(),
    );
    h.insert("x-client-timezone", HeaderValue::from_static("Asia/Seoul"));
    h.insert("x-pickle-language", HeaderValue::from_static("ko"));
    h.insert("x-pickle-device-region", HeaderValue::from_static("KR"));
    h.insert(
        "x-pickle-storefront-country",
        HeaderValue::from_static("KOR"),
    );
    h.insert(
        "x-pickle-vocabulary",
        HeaderValue::from_static("6d926b057792cf46"),
    );
    h.insert(ACCEPT, HeaderValue::from_static("application/json"));
    h.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    h
}

fn validate_rp_id(pk_val: &Value, expected: &str) -> Result<(), String> {
    let rp_id = pk_val.get("rpId").and_then(Value::as_str).unwrap_or("");
    if rp_id != expected {
        return Err(format!("unexpected rpId: `{rp_id}`"));
    }
    Ok(())
}

fn build_client_data_json(challenge_b64url: &str, rp_id: &str) -> String {
    // W3C WebAuthn §5.8.1: origin has NO trailing slash and crossOrigin is boolean false.
    serde_json::to_string(&json!({
        "type": "webauthn.get",
        "challenge": challenge_b64url,
        "origin": format!("https://{rp_id}"),
        "crossOrigin": false,
    }))
    .expect("serialize clientDataJSON")
}

fn normalize_assertion(mut val: Value) -> Value {
    if let Some(obj) = val.as_object_mut() {
        let mut ext = obj.remove("extensions").unwrap_or_else(|| json!({}));
        if let Some(ext_map) = ext.as_object_mut() {
            ext_map.retain(|_, v| !v.is_null());
        }
        obj.insert("clientExtensionResults".to_owned(), ext);
        obj.insert(
            "authenticatorAttachment".to_owned(),
            Value::String("platform".to_owned()),
        );
        if let Some(resp) = obj.get_mut("response").and_then(Value::as_object_mut) {
            if resp.get("userHandle").is_some_and(Value::is_null) {
                resp.remove("userHandle");
            }
        }
    }
    val
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    s.chars().take(max_chars).collect()
}

fn save_session_file(path: &Path, token: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            let existed = parent.exists();
            fs::create_dir_all(parent).map_err(|e| format!("create_dir_all failed: {e}"))?;
            #[cfg(unix)]
            if !existed {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o700));
            }
        }
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let tmp = path.with_extension(format!("tmp.{}.{nanos:x}", std::process::id()));
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts
        .open(&tmp)
        .map_err(|e| format!("open temp session failed: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = f.set_permissions(fs::Permissions::from_mode(0o600));
    }
    let payload = serde_json::to_string(&json!({ "login_session_token": token }))
        .map_err(|e| format!("serialize session failed: {e}"))?;
    f.write_all(payload.as_bytes())
        .map_err(|e| format!("write session failed: {e}"))?;
    f.sync_all()
        .map_err(|e| format!("sync session failed: {e}"))?;
    drop(f);
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("rename session failed: {e}")
    })?;
    Ok(())
}

fn classify_cable_error(e: &WebauthnCError) -> (&'static str, String) {
    match e {
        WebauthnCError::PermissionDenied => {
            ("bluetooth_denied", "Bluetooth permission denied".to_owned())
        }
        WebauthnCError::NoBluetoothAdapter => (
            "bluetooth_unavailable",
            format!("Bluetooth adapter unavailable: {e:?}"),
        ),
        WebauthnCError::Cancelled => ("cancelled", "Cancelled on phone".to_owned()),
        WebauthnCError::Ctap(ctap) => {
            let s = format!("{ctap:?}");
            let lower = s.to_lowercase();
            if lower.contains("timeout") {
                ("timeout", s)
            } else if lower.contains("denied") || lower.contains("cancel") {
                ("cancelled", s)
            } else {
                ("unknown", s)
            }
        }
        other => {
            let s = format!("{other:?}");
            let lower = s.to_lowercase();
            if lower.contains("cancel") || lower.contains("operationdenied") {
                ("cancelled", s)
            } else if lower.contains("permission") || lower.contains("denied") {
                ("bluetooth_denied", s)
            } else if lower.contains("bluetooth")
                || lower.contains("adapter")
                || lower.contains("powered")
            {
                ("bluetooth_unavailable", s)
            } else {
                ("unknown", s)
            }
        }
    }
}

fn spawn_stdin_watchdog() {
    std::thread::spawn(|| {
        let mut buf = [0u8; 32];
        let mut stdin = io::stdin();
        loop {
            match stdin.read(&mut buf) {
                Ok(0) | Err(_) => std::process::exit(0),
                Ok(_) => {}
            }
        }
    });
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut out_path: Option<PathBuf> = None;
    let mut timeout_secs: u64 = 180;
    let mut watch_stdin = false;
    let mut check_options = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--out" => {
                i += 1;
                if let Some(p) = args.get(i) {
                    out_path = Some(PathBuf::from(p));
                }
            }
            "--timeout-secs" => {
                i += 1;
                if let Some(v) = args.get(i).and_then(|s| s.parse::<u64>().ok()) {
                    timeout_secs = v.clamp(15, 600);
                }
            }
            "--watch-stdin" => watch_stdin = true,
            "--check-options" => check_options = true,
            "--version" => {
                println!("aigit-passkey {VERSION}");
                return;
            }
            "--help" | "-h" => {
                println!(
                    "usage: aigit-passkey --out <session.json> [--timeout-secs 180] [--watch-stdin] [--check-options] [--version]"
                );
                return;
            }
            _ => {}
        }
        i += 1;
    }

    if watch_stdin {
        spawn_stdin_watchdog();
    }

    let http = match reqwest::Client::builder()
        .default_headers(app_headers())
        .timeout(Duration::from_secs(20))
        .build()
    {
        Ok(c) => c,
        Err(e) => emit_error_and_exit("network", &format!("http client init: {e}"), 1),
    };

    if check_options {
        match http
            .post(format!("{PICKLE_BASE}/api/login-sessions/passkey-options"))
            .json(&json!({}))
            .send()
            .await
        {
            Ok(r) => {
                let st = r.status().as_u16();
                let ok = r.status().is_success();
                emit(json!({ "event": "check", "ok": ok, "http": st }));
                std::process::exit(if ok { 0 } else { 1 });
            }
            Err(e) => emit_error_and_exit("network", &e.to_string(), 1),
        }
    }

    emit_status("initializing");
    let ui: &'static JsonUi = Box::leak(Box::new(JsonUi));

    // 1) Wait for QR scan + BLE proximity + caBLE tunnel BEFORE requesting challenge (avoids 60s expiry while scanning)
    let connect_res = tokio::time::timeout(
        Duration::from_secs(timeout_secs),
        connect_cable_authenticator(CableRequestType::GetAssertion, ui),
    )
    .await;

    let mut backend = match connect_res {
        Err(_) => emit_error_and_exit("timeout", "QR scan timed out", 3),
        Ok(Err(e)) => {
            let (code, msg) = classify_cable_error(&e);
            emit_error_and_exit(code, &msg, 2);
        }
        Ok(Ok(b)) => b,
    };

    // 2) Fetch fresh WebAuthn challenge from Pickle
    emit_status("fetching_challenge");
    let opt_res = match http
        .post(format!("{PICKLE_BASE}/api/login-sessions/passkey-options"))
        .json(&json!({}))
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => emit_error_and_exit("network", &format!("passkey-options: {e}"), 1),
    };

    let opt_status = opt_res.status();
    let opt_text = opt_res.text().await.unwrap_or_default();
    if !opt_status.is_success() {
        emit_error_and_exit(
            "server_rejected",
            &format!(
                "passkey-options HTTP {}: {}",
                opt_status.as_u16(),
                truncate_chars(&opt_text, 200)
            ),
            1,
        );
    }

    let opt_json: Value = match serde_json::from_str(&opt_text) {
        Ok(v) => v,
        Err(e) => emit_error_and_exit("server_rejected", &format!("invalid options json: {e}"), 1),
    };
    let pk_val = opt_json
        .get("options")
        .cloned()
        .unwrap_or_else(|| opt_json.clone());
    let challenge_id = opt_json
        .get("challenge_id")
        .and_then(Value::as_str)
        .map(str::to_owned);

    if let Err(msg) = validate_rp_id(&pk_val, EXPECTED_RP_ID) {
        emit_error_and_exit("server_rejected", &msg, 1);
    }

    let challenge_b64url = pk_val
        .get("challenge")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    if challenge_b64url.is_empty() {
        emit_error_and_exit("server_rejected", "missing challenge", 1);
    }

    let rcr: RequestChallengeResponse = match serde_json::from_value(json!({ "publicKey": pk_val }))
    {
        Ok(v) => v,
        Err(e) => emit_error_and_exit("server_rejected", &format!("options parse: {e}"), 1),
    };

    let client_data_json = build_client_data_json(&challenge_b64url, EXPECTED_RP_ID);
    let client_data_bytes = client_data_json.into_bytes();
    let client_data_hash = Sha256::digest(&client_data_bytes).to_vec();
    let timeout_ms = rcr
        .public_key
        .timeout
        .map(|t| t.min(60_000))
        .unwrap_or(60_000);

    // 3) Request passkey signature from phone over caBLE
    emit_status("signing");
    let auth_res = tokio::task::spawn_blocking(move || {
        let mut cred = backend.perform_auth(client_data_hash, rcr.public_key, timeout_ms)?;
        cred.response.client_data_json = client_data_bytes;
        Ok::<_, WebauthnCError>(cred)
    })
    .await;

    let cred = match auth_res {
        Ok(Ok(c)) => c,
        Ok(Err(e)) => {
            let (code, msg) = classify_cable_error(&e);
            emit_error_and_exit(code, &msg, 1);
        }
        Err(e) => emit_error_and_exit("unknown", &format!("join error: {e}"), 1),
    };

    let assertion_val =
        normalize_assertion(serde_json::to_value(&cred).expect("serialize PublicKeyCredential"));

    // 4) Exchange assertion for Pickle independent login_session_token
    emit_status("verifying");
    let mut body = json!({
        "kind": "passkey",
        "assertion": assertion_val,
    });
    if let Some(cid) = challenge_id {
        body["challenge_id"] = Value::String(cid);
    }

    let login_res = match http
        .post(format!("{PICKLE_BASE}/api/login-sessions"))
        .json(&body)
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => emit_error_and_exit("network", &format!("login-sessions: {e}"), 1),
    };

    let status = login_res.status();
    let res_text = login_res.text().await.unwrap_or_default();
    if !status.is_success() {
        emit_error_and_exit(
            "server_rejected",
            &format!(
                "HTTP {}: {}",
                status.as_u16(),
                truncate_chars(&res_text, 200)
            ),
            1,
        );
    }

    let parsed: Value = serde_json::from_str(&res_text).unwrap_or(Value::Null);
    let login_status = parsed.get("status").and_then(Value::as_str).unwrap_or("ok");
    if login_status == "phone_verification_required" {
        emit_error_and_exit(
            "phone_verification_required",
            "Pickle requires phone verification on the mobile app first",
            1,
        );
    }

    let token = match parsed.get("login_session_token").and_then(Value::as_str) {
        Some(t) if !t.is_empty() => t,
        _ => emit_error_and_exit(
            "server_rejected",
            "missing login_session_token in response",
            1,
        ),
    };

    let mut saved = false;
    if let Some(ref path) = out_path {
        if let Err(e) = save_session_file(path, token) {
            emit_error_and_exit("unknown", &e, 1);
        }
        saved = true;
    }

    let user_id = parsed.get("user_id").and_then(Value::as_str).unwrap_or("");
    let expires_at = parsed
        .get("expires_at")
        .and_then(Value::as_str)
        .unwrap_or("");

    emit(json!({
        "event": "done",
        "user_id": user_id,
        "expires_at": expires_at,
        "saved": saved,
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_wrong_rp_id() {
        assert!(validate_rp_id(&json!({ "rpId": "evil.example" }), EXPECTED_RP_ID).is_err());
        assert!(validate_rp_id(&json!({ "rpId": "pickle.com" }), EXPECTED_RP_ID).is_ok());
    }

    #[test]
    fn builds_w3c_client_data_without_trailing_slash() {
        let raw = build_client_data_json("chal_123", EXPECTED_RP_ID);
        let v: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(v["type"], json!("webauthn.get"));
        assert_eq!(v["challenge"], json!("chal_123"));
        assert_eq!(v["origin"], json!("https://pickle.com"));
        assert_eq!(v["crossOrigin"], json!(false));
    }

    #[test]
    fn normalizes_assertion_strips_nulls() {
        let raw = json!({
            "id": "cred1",
            "rawId": "cred1",
            "type": "public-key",
            "extensions": { "appid": null, "hmac_get_secret": null },
            "response": { "authenticatorData": "AA", "clientDataJSON": "e30", "signature": "BB", "userHandle": null }
        });
        let norm = normalize_assertion(raw);
        assert!(norm.get("extensions").is_none());
        assert_eq!(norm["clientExtensionResults"], json!({}));
        assert_eq!(norm["authenticatorAttachment"], json!("platform"));
        assert!(norm["response"].get("userHandle").is_none());
    }

    #[test]
    fn saves_session_file_atomically() {
        let dir = std::env::temp_dir().join(format!("aigit-passkey-test-{}", Uuid::new_v4()));
        let p = dir.join("pickle-session.json");
        save_session_file(&p, "ls_fake_test_token").unwrap();
        let data: Value = serde_json::from_str(&fs::read_to_string(&p).unwrap()).unwrap();
        assert_eq!(data["login_session_token"], json!("ls_fake_test_token"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn truncates_multibyte_utf8_safely() {
        let ko = "한글오류메시지".repeat(40);
        let out = truncate_chars(&ko, 200);
        assert_eq!(out.chars().count(), 200);
    }

    #[test]
    fn classifies_ctap_operation_denied_as_cancelled() {
        let (code, _) = classify_cable_error(&WebauthnCError::Ctap(
            webauthn_authenticator_rs::error::CtapError::Ctap2OperationDenied,
        ));
        assert_eq!(code, "cancelled");
        let (code2, _) = classify_cable_error(&WebauthnCError::PermissionDenied);
        assert_eq!(code2, "bluetooth_denied");
    }
}
