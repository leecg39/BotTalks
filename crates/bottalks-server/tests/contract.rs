use axum::extract::State as AxumState;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::post as axum_post;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use bottalks_connectors::guestmcp::{pkce_s256, sign_mcp_event};
use bottalks_connectors::openbot::{
    OpenBotWebhookConfig, sign_openbot_webhook, test_openbot_webhook,
};
use bottalks_core::config::AppPaths;
use bottalks_core::migrate::migrate_home;
use bottalks_server::guest_server::build_guest_router;
use bottalks_server::owner_routes::build_owner_router;
use bottalks_server::state::AppState;
use serde_json::{Value, json};
use std::fs;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU16, Ordering as AtomicOrdering};
use std::time::Duration;
use tokio::net::TcpListener;

#[tokio::test]
async fn pickle_passkey_routes_forward_to_owner_authenticated_bridge() {
    let (h, listener) = loop {
        let h = spawn_test_servers().await;
        if let Some(port) = h.owner_port.checked_add(21)
            && let Ok(listener) = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], port))).await
        {
            break (h, listener);
        }
    };
    let expected = h.owner_token.clone();
    let router = axum::Router::new().route(
        "/passkey/{action}",
        axum::routing::get(move |headers: HeaderMap| {
            let expected = expected.clone();
            async move {
                assert_eq!(headers["x-agenttalk"].to_str().unwrap(), expected);
                axum::Json(
                    json!({ "ok": true, "active": true, "state": "qr", "qr": "<svg></svg>" }),
                )
            }
        })
        .post(|| async { axum::Json(json!({ "ok": true, "active": true, "state": "preparing" })) }),
    );
    let control = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let base = format!("http://127.0.0.1:{}", h.owner_port);
    let denied = h
        .client
        .post(format!("{base}/api/setup/pickle/passkey/start"))
        .header("x-agenttalk", &h.plugin_token)
        .send()
        .await
        .unwrap();
    assert_eq!(denied.status(), 403);
    let started: Value = h
        .client
        .post(format!("{base}/api/setup/pickle/passkey/start"))
        .header("x-agenttalk", &h.owner_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(started["state"], "preparing");
    let status: Value = h
        .client
        .get(format!("{base}/api/setup/pickle/passkey/status"))
        .header("x-agenttalk", &h.owner_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(status["qr"], "<svg></svg>");
    assert!(!status.to_string().contains(&h.owner_token));
    control.abort();
}

#[tokio::test]
async fn pickle_setup_does_not_confuse_process_heartbeat_with_authenticated_connection() {
    let h = spawn_test_servers().await;
    fs::write(
        h.dir.join("pickle-session.json"),
        r#"{"login_session_token":"test-only"}"#,
    )
    .unwrap();
    fs::write(h.dir.join("pickle-bridge-status.json"), json!({
        "state": "app_proof_required", "connected": false, "updatedAt": bottalks_core::models::now_ms(),
    }).to_string()).unwrap();
    h.state.bridges.lock().await.pickle_seen = bottalks_core::models::now_ms();
    let setup: Value = h
        .client
        .get(format!("http://127.0.0.1:{}/api/setup", h.owner_port))
        .header("x-agenttalk", &h.owner_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(setup["agents"]["pickle"]["running"], true);
    assert_eq!(setup["agents"]["pickle"]["connected"], false);
    assert_eq!(setup["agents"]["pickle"]["need"], "app_proof");
}

struct TestHarness {
    dir: PathBuf,
    owner_port: u16,
    guest_port: u16,
    owner_token: String,
    plugin_token: String,
    state: Arc<AppState>,
    client: reqwest::Client,
}

impl Drop for TestHarness {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

async fn spawn_test_servers() -> TestHarness {
    let dir = std::env::temp_dir().join(format!("bottalks-it-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&dir).unwrap();

    let owner_listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0)))
        .await
        .unwrap();
    let owner_port = owner_listener.local_addr().unwrap().port();

    let guest_listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0)))
        .await
        .unwrap();
    let guest_port = guest_listener.local_addr().unwrap().port();

    let paths = AppPaths::resolve(Some(dir.clone()), Some(owner_port));
    let state = AppState::new(paths, owner_port, true).unwrap();
    let owner_token = state.tokens.owner_secret().expose().to_string();
    let plugin_token = state.tokens.plugin_secret().expose().to_string();

    let owner_router = build_owner_router(state.clone());
    tokio::spawn(async move {
        let _ = axum::serve(owner_listener, owner_router).await;
    });

    let guest_router = build_guest_router(state.clone());
    tokio::spawn(async move {
        let _ = axum::serve(guest_listener, guest_router).await;
    });

    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();

    TestHarness {
        dir,
        owner_port,
        guest_port,
        owner_token,
        plugin_token,
        state,
        client,
    }
}

#[tokio::test]
async fn static_ui_headers_and_host_guard() {
    let h = spawn_test_servers().await;
    let base = format!("http://127.0.0.1:{}", h.owner_port);

    // GET / serves ui-chat.html with brand & CSP
    let r = h.client.get(format!("{base}/")).send().await.unwrap();
    assert_eq!(r.status(), 200);
    let csp = r
        .headers()
        .get("content-security-policy")
        .unwrap()
        .to_str()
        .unwrap();
    assert!(csp.contains("frame-ancestors 'none'"));
    let html = r.text().await.unwrap();
    assert!(html.contains("봇톡스(BotTalkS)"));

    // GET /sw.js
    let sw = h.client.get(format!("{base}/sw.js")).send().await.unwrap();
    assert_eq!(sw.status(), 200);
    assert_eq!(
        sw.headers()
            .get("service-worker-allowed")
            .unwrap()
            .to_str()
            .unwrap(),
        "/"
    );

    // Embedded CSS, JS, and PNG icon
    assert!(html.contains(r#"class="bottalks campfire""#));
    let worker = sw.text().await.unwrap();
    for (prefix, marker) in [
        ("assets/campfire.js?", "resize-thread"),
        ("assets/dev-center.js?", "setupDevCenter"),
        ("assets/dev-center.css?", ".dc"),
        ("assets/locales.js?", "Tiếng Việt"),
        ("assets/bottalks.css?", "[data-edition=\"christmas\"]"),
    ] {
        let asset = html.split('"').find(|s| s.starts_with(prefix)).unwrap();
        assert!(worker.contains(&format!("'/{asset}'")));
        let response = h
            .client
            .get(format!("{base}/{asset}"))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        assert!(response.text().await.unwrap().contains(marker));
    }
    assert_eq!(
        h.client
            .get(format!("{base}/assets/bottalksicon.png"))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(
        h.client
            .get(format!("{base}/assets/santareindeer.png"))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(
        h.client
            .get(format!("{base}/assets/selfchat.js"))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(
        h.client
            .get(format!("{base}/assets/secret.txt"))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );

    // GET /api/hello returns app=agenttalk & runtime=rust
    let hello: Value = h
        .client
        .get(format!("{base}/api/hello"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(hello["app"], "agenttalk");
    assert_eq!(hello["runtime"], "rust");

    // Evil Host header rejected with 403
    let evil = h
        .client
        .get(format!("{base}/api/hello"))
        .header("host", "evil.example.com")
        .send()
        .await
        .unwrap();
    assert_eq!(evil.status(), 403);
}

#[tokio::test]
async fn owner_plugin_guest_security_boundaries() {
    let h = spawn_test_servers().await;
    let owner_base = format!("http://127.0.0.1:{}", h.owner_port);
    let guest_base = format!("http://127.0.0.1:{}", h.guest_port);

    // Unauthenticated rejected on Owner APIs
    assert_eq!(
        h.client
            .get(format!("{owner_base}/api/rooms"))
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    assert_eq!(
        h.client
            .get(format!("{owner_base}/api/self-chat"))
            .send()
            .await
            .unwrap()
            .status(),
        403
    );

    // Plugin token rejected on Owner-only endpoints
    for path in ["/api/self-chat", "/api/setup", "/api/self-chat/push"] {
        let resp = h
            .client
            .get(format!("{owner_base}{path}"))
            .header("x-agenttalk", &h.plugin_token)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 403, "plugin must not access {path}");
    }

    // Plugin CAN open a chat room containing itself (`machine: "tool"`)
    let created: Value = h
        .client
        .post(format!("{owner_base}/api/rooms"))
        .header("x-agenttalk", &h.plugin_token)
        .json(&json!({
            "kind": "chat",
            "title": "플러그인 테스트 방",
            "who": [{ "machine": "tool", "name": "CodexHelper", "harness": "codex" }]
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let room_id = created["id"].as_str().unwrap().to_string();
    assert_eq!(created["via"], "plugin");

    // Plugin can read the room it opened
    assert_eq!(
        h.client
            .get(format!("{owner_base}/api/rooms/{room_id}"))
            .header("x-agenttalk", &h.plugin_token)
            .send()
            .await
            .unwrap()
            .status(),
        200
    );

    // Owner disables plugin access -> plugin immediately gets 403
    assert_eq!(
        h.client
            .post(format!("{owner_base}/api/rooms/{room_id}/plugins"))
            .header("x-agenttalk", &h.owner_token)
            .json(&json!({ "on": false }))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(
        h.client
            .get(format!("{owner_base}/api/rooms/{room_id}"))
            .header("x-agenttalk", &h.plugin_token)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );

    // Guest server (PORT+20) NEVER exposes Owner APIs even with Owner token!
    for path in ["/api/rooms", "/api/setup", "/api/self-chat", "/api/hello"] {
        let resp = h
            .client
            .get(format!("{guest_base}{path}"))
            .header("x-agenttalk", &h.owner_token)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 404, "guest server must never expose {path}");
    }

    // An answer goes to T3 only at the owner's own click.
    let agent_token = h.state.rooms.read().await[&room_id].people[0]
        .token
        .clone()
        .unwrap();
    for (base, token, status) in [
        (&owner_base, "", 403),
        (&owner_base, h.plugin_token.as_str(), 403),
        (&owner_base, agent_token.as_str(), 403),
        (&guest_base, h.owner_token.as_str(), 404),
        // Past the guard: this server has no T3.
        (&owner_base, h.owner_token.as_str(), 400),
    ] {
        let resp = h
            .client
            .post(format!("{base}/api/rooms/{room_id}/t3/1"))
            .header("x-agenttalk", token)
            .json(&json!({"action":"send","threadId":"one","n":2,"text":"x"}))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), status);
    }
}

#[tokio::test]
async fn self_chat_notes_drafts_upload_media_and_push() {
    let h = spawn_test_servers().await;
    let base = format!("http://127.0.0.1:{}", h.owner_port);

    // 1) Chunked upload (2 chunks -> PNG)
    let mut png = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    png.extend_from_slice(&[0u8; 32]);
    let c0 = STANDARD.encode(&png[..20]);
    let c1 = STANDARD.encode(&png[20..]);
    let up0: Value = h
        .client
        .post(format!("{base}/api/upload"))
        .header("x-agenttalk", &h.owner_token)
        .json(&json!({ "id": "0123456789abcdef", "i": 0, "n": 2, "name": "pic.png", "b64": c0 }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(up0["ok"], true);
    assert_eq!(up0["got"], 0);

    let up1: Value = h
        .client
        .post(format!("{base}/api/upload"))
        .header("x-agenttalk", &h.owner_token)
        .json(&json!({ "id": "0123456789abcdef", "i": 1, "n": 2, "name": "pic.png", "b64": c1 }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let media_name = up1["media"].as_str().unwrap().to_string();
    assert!(media_name.ends_with(".png"));

    // Serve uploaded media with sandbox CSP
    let media_resp = h
        .client
        .get(format!("{base}/api/media/{media_name}"))
        .header("x-agenttalk", &h.owner_token)
        .send()
        .await
        .unwrap();
    assert_eq!(media_resp.status(), 200);
    assert_eq!(
        media_resp
            .headers()
            .get("content-security-policy")
            .unwrap()
            .to_str()
            .unwrap(),
        "default-src 'none'; sandbox"
    );
    assert_eq!(media_resp.bytes().await.unwrap().as_ref(), png.as_slice());

    // 2) Self-chat note + idempotency + 409 conflict
    let note_id = uuid::Uuid::new_v4().to_string();
    let n1 = h
        .client
        .post(format!("{base}/api/self-chat/notes"))
        .header("x-agenttalk", &h.owner_token)
        .json(&json!({
            "id": note_id,
            "text": "Rust 마이그레이션 메모",
            "attachments": [{ "name": "pic.png", "media": media_name }]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(n1.status(), 200);

    // Same ID & same text -> idempotent 200
    let n_dup = h
        .client
        .post(format!("{base}/api/self-chat/notes"))
        .header("x-agenttalk", &h.owner_token)
        .json(&json!({
            "id": note_id,
            "text": "Rust 마이그레이션 메모",
            "attachments": [{ "name": "pic.png", "media": media_name }]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(n_dup.status(), 200);

    // Same ID & different text -> 409
    let n_conflict = h
        .client
        .post(format!("{base}/api/self-chat/notes"))
        .header("x-agenttalk", &h.owner_token)
        .json(&json!({ "id": note_id, "text": "다른 내용" }))
        .send()
        .await
        .unwrap();
    assert_eq!(n_conflict.status(), 409);

    // 3) Draft save & optimistic lock conflict (409)
    let d1 = h
        .client
        .post(format!("{base}/api/self-chat/drafts"))
        .header("x-agenttalk", &h.owner_token)
        .json(&json!({ "id": note_id, "format": "blog", "revision": 0, "text": "초안 v1" }))
        .send()
        .await
        .unwrap();
    assert_eq!(d1.status(), 200);

    let d_stale = h
        .client
        .post(format!("{base}/api/self-chat/drafts"))
        .header("x-agenttalk", &h.owner_token)
        .json(&json!({ "id": note_id, "format": "blog", "revision": 0, "text": "충돌 초안" }))
        .send()
        .await
        .unwrap();
    assert_eq!(d_stale.status(), 409);

    // 4) VAPID push key + FCM validation
    let pk: Value = h
        .client
        .get(format!("{base}/api/self-chat/push"))
        .header("x-agenttalk", &h.owner_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(pk["publicKey"].as_str().unwrap().len() > 60);

    let bad_sub = h
        .client
        .post(format!("{base}/api/self-chat/push/subscribe"))
        .header("x-agenttalk", &h.owner_token)
        .json(&json!({ "endpoint": "https://evil.example/push/123" }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_sub.status(), 400);

    let ok_sub = h
        .client
        .post(format!("{base}/api/self-chat/push/subscribe"))
        .header("x-agenttalk", &h.owner_token)
        .json(
            &json!({ "endpoint": "https://fcm.googleapis.com/fcm/send/test-device-endpoint-0001" }),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(ok_sub.status(), 200);
}

#[cfg(unix)]
#[tokio::test]
async fn multi_agent_fake_cli_collaboration_and_kst_scheduler() {
    use bottalks_core::models::now_ms;
    use bottalks_server::state::ToolItem;
    use std::os::unix::fs::PermissionsExt;
    let h = spawn_test_servers().await;
    let base = format!("http://127.0.0.1:{}", h.owner_port);

    // Create 2 fake CLI scripts (Claude & Codex)
    let fake_claude = h.dir.join("fake-claude.sh");
    fs::write(&fake_claude, "#!/bin/sh\necho \"CLAUDE_OK\"\n").unwrap();
    fs::set_permissions(&fake_claude, fs::Permissions::from_mode(0o755)).unwrap();

    let fake_codex = h.dir.join("fake-codex.sh");
    // codex gets: exec --skip-git-repo-check -o <outfile> <prompt>
    fs::write(
        &fake_codex,
        "#!/bin/sh\nout=\"\"\nwhile [ $# -gt 0 ]; do\n  if [ \"$1\" = \"-o\" ]; then shift; out=\"$1\"; fi\n  shift\ndone\nprintf 'CODEX_OK' > \"$out\"\n",
    )
    .unwrap();
    fs::set_permissions(&fake_codex, fs::Permissions::from_mode(0o755)).unwrap();

    h.state.cli_runner.set_override("claude", fake_claude).await;
    h.state.cli_runner.set_override("codex", fake_codex).await;
    {
        let mut b = h.state.bridges.lock().await;
        b.tool_seen = now_ms();
        b.tool_list = vec![
            ToolItem {
                tool: "claude".into(),
                name: "Claude Code".into(),
                harness: "claude".into(),
            },
            ToolItem {
                tool: "codex".into(),
                name: "Codex".into(),
                harness: "codex".into(),
            },
        ];
    }

    // Create room with both local CLI agents
    let created: Value = h
        .client
        .post(format!("{base}/api/rooms"))
        .header("x-agenttalk", &h.owner_token)
        .json(&json!({
            "kind": "chat",
            "title": "멀티에이전트 테스트",
            "who": [
                { "machine": "toolrun", "key": "tool:claude" },
                { "machine": "toolrun", "key": "tool:codex" }
            ]
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let room_id = created["id"].as_str().unwrap().to_string();
    let target_id = created["people"][0]["id"].as_str().unwrap().to_string();

    // Send @모두 message -> both fake CLIs execute and reply!
    assert_eq!(
        h.client
            .post(format!("{base}/api/rooms/{room_id}/tell"))
            .header("x-agenttalk", &h.owner_token)
            .json(&json!({ "text": "@모두 상태 보고해줘" }))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );

    let mut got_claude = false;
    let mut got_codex = false;
    for _ in 0..40 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let view: Value = h
            .client
            .get(format!("{base}/api/rooms/{room_id}"))
            .header("x-agenttalk", &h.owner_token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if let Some(msgs) = view["messages"].as_array() {
            got_claude = msgs.iter().any(|m| m["text"] == "CLAUDE_OK");
            got_codex = msgs.iter().any(|m| m["text"] == "CODEX_OK");
            if got_claude && got_codex {
                break;
            }
        }
    }
    assert!(got_claude, "Claude fake CLI did not reply");
    assert!(got_codex, "Codex fake CLI did not reply");

    // KST daily schedule CRUD on the room
    let sched: Value = h
        .client
        .post(format!("{base}/api/rooms/{room_id}/schedules"))
        .header("x-agenttalk", &h.owner_token)
        .json(&json!({
            "action": "save",
            "time": "09:30",
            "targetId": target_id,
            "task": "아침 뉴스 요약해줘"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(sched["schedules"].as_array().unwrap().len(), 1);
    let sid = sched["schedules"][0]["id"].as_str().unwrap().to_string();

    let sched2: Value = h
        .client
        .post(format!("{base}/api/rooms/{room_id}/schedules"))
        .header("x-agenttalk", &h.owner_token)
        .json(&json!({ "action": "remove", "id": sid }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(sched2["schedules"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn oauth2_pkce_rfc8252_mcp_and_ssrf_guard() {
    let h = spawn_test_servers().await;
    let owner_base = format!("http://127.0.0.1:{}", h.owner_port);
    let guest_base = format!("http://127.0.0.1:{}", h.guest_port);

    // Enable web guest "openbot"
    h.state.web_store.add_guest("openbot").unwrap();
    let (user, pass) = h.state.web_store.new_pass("openbot").unwrap();
    let mut wcfg = h.state.web_store.read();
    wcfg.on = true;
    wcfg.url = Some(guest_base.clone());
    h.state.web_store.write(&wcfg).unwrap();

    // Owner creates a chat room with web guest "openbot"
    let created: Value = h
        .client
        .post(format!("{owner_base}/api/rooms"))
        .header("x-agenttalk", &h.owner_token)
        .json(&json!({
            "kind": "chat",
            "title": "오픈봇 MCP 테스트 방",
            "who": [{ "machine": "web", "key": "web:openbot" }]
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let room_id = created["id"].as_str().unwrap().to_string();

    // 1) Discovery metadata
    let meta: Value = h
        .client
        .get(format!(
            "{guest_base}/.well-known/oauth-authorization-server"
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(meta["code_challenge_methods_supported"][0], "S256");

    // 2) Dynamic Client Registration with RFC 8252 loopback redirect URI
    let reg: Value = h
        .client
        .post(format!("{guest_base}/oauth/register"))
        .json(&json!({
            "client_name": "OpenBot Test",
            "redirect_uris": ["http://127.0.0.1:10000/mcp-auth"]
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let client_id = reg["client_id"].as_str().unwrap().to_string();

    // 3) Authorize using dynamic loopback port (RFC 8252) + PKCE S256
    let verifier = "test_verifier_0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let challenge = pkce_s256(verifier);
    let dynamic_cb = "http://127.0.0.1:28999/mcp-auth";

    let auth_resp = h
        .client
        .post(format!("{guest_base}/oauth/authorize"))
        .form(&[
            ("client_id", client_id.as_str()),
            ("redirect_uri", dynamic_cb),
            ("response_type", "code"),
            ("state", "xyz123"),
            ("code_challenge", challenge.as_str()),
            ("code_challenge_method", "S256"),
            ("user", user.as_str()),
            ("pass", pass.as_str()),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(auth_resp.status(), 303);
    let loc = auth_resp
        .headers()
        .get("location")
        .unwrap()
        .to_str()
        .unwrap();
    let parsed_loc = url::Url::parse(loc).unwrap();
    let code = parsed_loc
        .query_pairs()
        .find(|(k, _)| k == "code")
        .unwrap()
        .1
        .to_string();
    assert_eq!(
        parsed_loc
            .query_pairs()
            .find(|(k, _)| k == "state")
            .unwrap()
            .1,
        "xyz123"
    );

    // 4) Exchange code for access + refresh tokens
    let tok_resp: Value = h
        .client
        .post(format!("{guest_base}/oauth/token"))
        .form(&[
            ("grant_type", "authorization_code"),
            ("client_id", client_id.as_str()),
            ("code", code.as_str()),
            ("redirect_uri", dynamic_cb),
            ("code_verifier", verifier),
        ])
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let access_token = tok_resp["access_token"].as_str().unwrap().to_string();
    assert!(!access_token.is_empty());

    // Confirm Guest Bearer token CANNOT be used on Owner APIs
    assert_eq!(
        h.client
            .get(format!("{owner_base}/api/rooms"))
            .header("x-agenttalk", &access_token)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );

    // 5) MCP initialize + aigit_rooms + aigit_say
    let init: Value = h
        .client
        .post(format!("{guest_base}/mcp"))
        .header("authorization", format!("Bearer {access_token}"))
        .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(init["result"]["serverInfo"]["name"], "bottalks");

    let say_res: Value = h
        .client
        .post(format!("{guest_base}/mcp"))
        .header("authorization", format!("Bearer {access_token}"))
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "aigit_say",
                "arguments": { "room": room_id, "text": "오픈봇 MCP에서 안녕하세요!" }
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(say_res["error"].is_null());

    // Owner sees guest's message in room
    let room_view: Value = h
        .client
        .get(format!("{owner_base}/api/rooms/{room_id}"))
        .header("x-agenttalk", &h.owner_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        room_view["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["text"] == "오픈봇 MCP에서 안녕하세요!")
    );

    // 6) SSRF check on events/subscribe (private/loopback HTTP rejected!)
    let ssrf: Value = h
        .client
        .post(format!("{guest_base}/mcp"))
        .header("authorization", format!("Bearer {access_token}"))
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "events/subscribe",
            "params": { "webhookUrl": "http://127.0.0.1:9999/internal" }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        !ssrf["error"].is_null(),
        "SSRF loopback webhook must be blocked"
    );
}

#[test]
fn migrate_home_backs_up_verifies_and_never_leaks_secrets() {
    let dir = std::env::temp_dir().join(format!("bottalks-mig-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(dir.join("rooms")).unwrap();
    fs::create_dir_all(dir.join("media")).unwrap();

    let secret_owner = "0123456789abcdef0123456789abcdef0123456789abcdef";
    let secret_ob = "whsec_super_secret_do_not_leak_9999";
    fs::write(dir.join("owner.token"), secret_owner).unwrap();
    fs::write(
        dir.join("openbot.json"),
        json!({ "url": "https://signal.openbot.run/v1/webhooks/abc", "secret": secret_ob })
            .to_string(),
    )
    .unwrap();
    fs::write(
        dir.join("self-chat.json"),
        json!({
            "version": 1,
            "notes": [{
                "id": "11111111-1111-4111-8111-111111111111",
                "text": "보존할 메모",
                "at": 1700000000000i64,
                "drafts": { "blog": { "text": "블로그 초안", "revision": 1 } }
            }]
        })
        .to_string(),
    )
    .unwrap();
    fs::write(
        dir.join("rooms").join("room01.json"),
        json!({
            "id": "room01",
            "kind": "chat",
            "topic": "테스트",
            "status": "talking",
            "createdAt": 1700000000000i64,
            "messages": [{ "n": 1, "from": "주최자", "text": "안녕", "kind": "owner", "at": 1700000000001i64 }],
            "people": []
        })
        .to_string(),
    )
    .unwrap();
    fs::write(
        dir.join("media").join("0123456789abcdef01234567.png"),
        b"fakepng",
    )
    .unwrap();

    let report = migrate_home(&dir, None, false).unwrap();
    assert!(report.verified);
    assert_eq!(report.rooms_source, 1);
    assert_eq!(report.rooms_migrated, 1);
    assert_eq!(report.messages_migrated, 1);
    assert_eq!(report.self_chat_notes_migrated, 1);
    assert_eq!(report.self_chat_drafts_migrated, 1);
    assert_eq!(report.media_files, 1);
    assert!(report.has_owner_token);
    assert!(report.has_openbot_config);
    assert!(report.backup_dir.is_some());
    assert!(PathBuf::from(report.backup_dir.as_ref().unwrap()).exists());
    assert!(dir.join("bottalks.db").exists());

    // Report must NEVER contain any secret strings!
    let report_str = serde_json::to_string(&report).unwrap();
    assert!(!report_str.contains(secret_owner));
    assert!(!report_str.contains(secret_ob));

    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn program_bridge_aside_card_numeric_answer_and_rejoin() {
    let h = spawn_test_servers().await;
    let base = format!("http://127.0.0.1:{}", h.owner_port);

    // Activate pickle bridge presence
    let hb = h
        .client
        .get(format!("{base}/api/pickle"))
        .header("x-agenttalk", &h.owner_token)
        .send()
        .await
        .unwrap();
    assert_eq!(hb.status(), 200);

    // Create chat room with pickle
    let created: Value = h
        .client
        .post(format!("{base}/api/rooms"))
        .header("x-agenttalk", &h.owner_token)
        .json(&json!({
            "kind": "chat",
            "title": "카드 및 aside QA 방",
            "who": [{ "machine": "pickle", "key": "pickle:피클 - 피클" }]
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let room_id = created["id"].as_str().unwrap().to_string();
    let p_id = created["people"][0]["id"].as_str().unwrap().to_string();

    // Fetch participant token directly from AppState
    let p_tok = h.state.rooms.read().await.get(&room_id).unwrap().people[0]
        .token
        .clone()
        .unwrap();

    // 1) Delayed/bridge aside reply must succeed for non-tool participant (was rejected by chat_post!)
    let aside_resp = h
        .client
        .post(format!("{base}/api/rooms/{room_id}/aside"))
        .header("x-agenttalk", &p_tok)
        .json(&json!({ "text": "작업 결과를 뒤늦게 올립니다." }))
        .send()
        .await
        .unwrap();
    assert_eq!(aside_resp.status(), 200);

    // 2) Empty kind="card" status update must NOT create an empty stub card
    let empty_card_resp = h
        .client
        .post(format!("{base}/api/rooms/{room_id}/card"))
        .header("x-agenttalk", &p_tok)
        .json(&json!({ "id": "c_empty", "kind": "card", "state": "expired" }))
        .send()
        .await
        .unwrap();
    assert_eq!(empty_card_resp.status(), 200);

    // 3) Real choice card with numeric option ID + unwhitelisted field
    let card_resp = h
        .client
        .post(format!("{base}/api/rooms/{room_id}/card"))
        .header("x-agenttalk", &p_tok)
        .json(&json!({
            "id": "c_num",
            "kind": "choice",
            "question": "배포할까요?",
            "state": "pending",
            "injectedField": "must_be_stripped",
            "options": [
                { "id": 1, "label": "진행" },
                { "id": 2, "label": "취소" }
            ]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(card_resp.status(), 200);

    let room_view: Value = h
        .client
        .get(format!("{base}/api/rooms/{room_id}"))
        .header("x-agenttalk", &h.owner_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let msgs = room_view["messages"].as_array().unwrap();
    assert_eq!(msgs.len(), 2, "empty card must not be stored");
    assert_eq!(msgs[0]["kind"], "talk");
    assert_eq!(msgs[0]["text"], "작업 결과를 뒤늦게 올립니다.");
    assert!(msgs[1]["card"].get("injectedField").is_none());

    // 4) Owner answers with numeric option ID = 1 (previously failed numeric/string mismatch!)
    let ans_resp = h
        .client
        .post(format!("{base}/api/rooms/{room_id}/answer"))
        .header("x-agenttalk", &h.owner_token)
        .json(&json!({ "card": "c_num", "option": 1, "action": "answer" }))
        .send()
        .await
        .unwrap();
    assert_eq!(ans_resp.status(), 200);

    // 5) Dismissing card without note must clear previous note
    let dismiss_resp = h
        .client
        .post(format!("{base}/api/rooms/{room_id}/card"))
        .header("x-agenttalk", &p_tok)
        .json(&json!({ "id": "c_num", "kind": "choice", "state": "dismissed" }))
        .send()
        .await
        .unwrap();
    assert_eq!(dismiss_resp.status(), 200);

    let room_after: Value = h
        .client
        .get(format!("{base}/api/rooms/{room_id}"))
        .header("x-agenttalk", &h.owner_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(room_after["messages"][1]["card"].get("note").is_none());

    // 6) Participant leaves & is re-added -> must reuse existing slot (no duplicate person!)
    let leave_resp = h
        .client
        .post(format!("{base}/api/rooms/{room_id}/leave"))
        .header("x-agenttalk", &p_tok)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(leave_resp.status(), 200);

    let readd_resp: Value = h
        .client
        .post(format!("{base}/api/rooms/{room_id}/add"))
        .header("x-agenttalk", &h.owner_token)
        .json(&json!({
            "who": [{ "machine": "pickle", "key": "pickle:피클 - 피클" }]
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(readd_resp["ok"], true);
    let people_after = h
        .state
        .rooms
        .read()
        .await
        .get(&room_id)
        .unwrap()
        .people
        .clone();
    assert_eq!(
        people_after.len(),
        1,
        "re-added left member must reuse slot"
    );
    assert_eq!(people_after[0].id, p_id);
}

#[tokio::test]
async fn guest_csrf_null_origin_mcp_batch_and_dots_parity() {
    let h = spawn_test_servers().await;
    let owner_base = format!("http://127.0.0.1:{}", h.owner_port);
    let guest_base = format!("http://127.0.0.1:{}", h.guest_port);

    // Configure web guest & Dots config (non-secret dummy channel)
    h.state.web_store.add_guest("openbot").unwrap();
    let _ = h.state.web_store.new_pass("openbot").unwrap();
    let mut wcfg = h.state.web_store.read();
    wcfg.on = true;
    wcfg.url = Some(guest_base.clone());
    h.state.web_store.write(&wcfg).unwrap();

    fs::write(
        h.dir.join("dots.json"),
        json!({ "channel": "C12345678", "name": "DotBot" }).to_string(),
    )
    .unwrap();

    // 1) Origin: null CSRF attempt must be rejected with 403
    let csrf_res = h
        .client
        .post(format!("{guest_base}/login"))
        .header("origin", "null")
        .body("user=openbot&pass=wrong")
        .send()
        .await
        .unwrap();
    assert_eq!(csrf_res.status(), 403);

    // 2) Dots appears in /api/peers?v=2 & /api/setup
    let peers: Value = h
        .client
        .get(format!("{owner_base}/api/peers?v=2"))
        .header("x-agenttalk", &h.owner_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let sessions = peers["machines"][0]["sessions"].as_array().unwrap();
    assert!(
        sessions
            .iter()
            .any(|s| s["machine"] == "dots" && s["name"] == "Dots - DotBot"),
        "dots session must be exposed in peers v2"
    );

    let setup: Value = h
        .client
        .get(format!("{owner_base}/api/setup"))
        .header("x-agenttalk", &h.owner_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(setup["agents"]["dots"]["connected"], true);
    assert_eq!(setup["agents"]["dots"]["ready"], true);

    // 3) MCP JSON-RPC batch rejected & generic notifications accepted (202)
    let client_reg = h
        .state
        .guest_mcp
        .register_client("Test", &["http://127.0.0.1:9999/cb".into()])
        .unwrap()
        .0;
    let code = h.state.guest_mcp.issue_auth_code(
        "openbot".into(),
        h.state.web_store.read().guests[0].salt.clone().unwrap(),
        client_reg.clone(),
        "http://127.0.0.1:9999/cb".into(),
        pkce_s256("verifier-1234567890-verifier-1234567890-verifier"),
    );
    let (access, _) = h
        .state
        .guest_mcp
        .exchange_code(
            &code,
            "verifier-1234567890-verifier-1234567890-verifier",
            &client_reg,
            "http://127.0.0.1:9999/cb",
            |_| h.state.web_store.read().guests[0].salt.clone(),
        )
        .unwrap();

    let batch_res = h
        .client
        .post(format!("{guest_base}/mcp"))
        .header("authorization", format!("Bearer {access}"))
        .json(&json!([{ "jsonrpc": "2.0", "id": 1, "method": "ping" }]))
        .send()
        .await
        .unwrap();
    assert_eq!(batch_res.status(), 400);

    let notif_res = h
        .client
        .post(format!("{guest_base}/mcp"))
        .header("authorization", format!("Bearer {access}"))
        .json(&json!({ "jsonrpc": "2.0", "method": "notifications/cancelled" }))
        .send()
        .await
        .unwrap();
    assert_eq!(notif_res.status(), 202);
}

#[tokio::test]
async fn phase2_oauth_mcp_tools_wait_profile_and_portal_parity() {
    let h = spawn_test_servers().await;
    let owner_base = format!("http://127.0.0.1:{}", h.owner_port);
    let guest_base = format!("http://127.0.0.1:{}", h.guest_port);

    // Enable web guest "openbot"
    h.state.web_store.add_guest("openbot").unwrap();
    let (user, pass) = h.state.web_store.new_pass("openbot").unwrap();
    let mut wcfg = h.state.web_store.read();
    wcfg.on = true;
    wcfg.url = Some(format!("{guest_base}/ignored/path"));
    h.state.web_store.write(&wcfg).unwrap();

    // Create chat room with openbot
    let created: Value = h
        .client
        .post(format!("{owner_base}/api/rooms"))
        .header("x-agenttalk", &h.owner_token)
        .json(&json!({
            "kind": "chat",
            "title": "Phase2 MCP 방",
            "who": [{ "machine": "web", "key": "web:openbot" }]
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let room_id = created["id"].as_str().unwrap().to_string();

    // 1) Discovery metadata: token_endpoint_auth_methods_supported == ["none"], origin normalized, unknown .well-known -> 404
    let meta: Value = h
        .client
        .get(format!(
            "{guest_base}/.well-known/oauth-authorization-server"
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(meta["issuer"], guest_base);
    assert_eq!(
        meta["token_endpoint_auth_methods_supported"],
        json!(["none"])
    );

    let unknown_wk = h
        .client
        .get(format!("{guest_base}/.well-known/something-else"))
        .send()
        .await
        .unwrap();
    assert_eq!(unknown_wk.status(), 404);

    // 2) Register client & verify GET /oauth/authorize CSP form-action & hidden inputs
    let reg: Value = h
        .client
        .post(format!("{guest_base}/oauth/register"))
        .json(&json!({
            "client_name": "Phase2 Client",
            "redirect_uris": ["http://127.0.0.1:10000/cb"]
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let cid = reg["client_id"].as_str().unwrap().to_string();
    assert!(reg["client_id_issued_at"].as_i64().is_some());

    let verifier = "phase2_verifier_0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let challenge = pkce_s256(verifier);
    let cb = "http://127.0.0.1:28911/cb";
    let auth_get = h
        .client
        .get(format!(
            "{guest_base}/oauth/authorize?client_id={cid}&redirect_uri={}&response_type=code&code_challenge={challenge}&code_challenge_method=S256&resource=https://example.com/mcp",
            url::form_urlencoded::byte_serialize(cb.as_bytes()).collect::<String>()
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(auth_get.status(), 200);
    let csp = auth_get
        .headers()
        .get("content-security-policy")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert!(csp.contains("form-action 'self' https: http://127.0.0.1:28911;"));
    let html_form = auth_get.text().await.unwrap();
    assert!(html_form.contains(r#"name="response_type""#));
    assert!(html_form.contains(r#"name="resource""#));

    // Reject explicit response_type=token on POST
    let bad_rt = h
        .client
        .post(format!("{guest_base}/oauth/authorize"))
        .form(&[
            ("client_id", cid.as_str()),
            ("redirect_uri", cb),
            ("response_type", "token"),
            ("code_challenge", challenge.as_str()),
            ("code_challenge_method", "S256"),
            ("user", user.as_str()),
            ("pass", pass.as_str()),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(bad_rt.status(), 400);

    // Valid authorize POST -> code
    let auth_post = h
        .client
        .post(format!("{guest_base}/oauth/authorize"))
        .form(&[
            ("client_id", cid.as_str()),
            ("redirect_uri", cb),
            ("response_type", "code"),
            ("code_challenge", challenge.as_str()),
            ("code_challenge_method", "S256"),
            ("user", user.as_str()),
            ("pass", pass.as_str()),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(auth_post.status(), 303);
    let code = url::Url::parse(
        auth_post
            .headers()
            .get("location")
            .unwrap()
            .to_str()
            .unwrap(),
    )
    .unwrap()
    .query_pairs()
    .find(|(k, _)| k == "code")
    .unwrap()
    .1
    .to_string();

    // Exchange code via HTTP Basic auth (percent-encoded client_id) & verify wrong PKCE fails
    let basic = STANDARD.encode(format!("{cid}:unused"));
    let bad_pkce = h
        .client
        .post(format!("{guest_base}/oauth/token"))
        .header("authorization", format!("Basic {basic}"))
        .form(&[
            ("grant_type", "authorization_code"),
            ("code", "nonexistent"),
            ("redirect_uri", cb),
            ("code_verifier", "wrong_verifier"),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(bad_pkce.status(), 400);

    let tok: Value = h
        .client
        .post(format!("{guest_base}/oauth/token"))
        .header("authorization", format!("Basic {basic}"))
        .form(&[
            ("grant_type", "authorization_code"),
            ("code", code.as_str()),
            ("redirect_uri", cb),
            ("code_verifier", verifier),
        ])
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let access1 = tok["access_token"].as_str().unwrap().to_string();
    let refresh1 = tok["refresh_token"].as_str().unwrap().to_string();

    // Refresh token rotation
    let tok2: Value = h
        .client
        .post(format!("{guest_base}/oauth/token"))
        .form(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh1.as_str()),
            ("client_id", cid.as_str()),
        ])
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let access2 = tok2["access_token"].as_str().unwrap().to_string();
    assert_ne!(access1, access2);

    // 3) Case-insensitive bearer, GET /mcp -> 405 Allow: POST, initialize protocolVersion + instructions
    let get_mcp = h
        .client
        .get(format!("{guest_base}/mcp"))
        .header("authorization", format!("bearer {access2}"))
        .send()
        .await
        .unwrap();
    assert_eq!(get_mcp.status(), 405);
    assert_eq!(get_mcp.headers().get("allow").unwrap(), "POST");

    let init: Value = h
        .client
        .post(format!("{guest_base}/mcp"))
        .header("authorization", format!("bearer {access2}"))
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": "2025-11-25" }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(init["result"]["protocolVersion"], "2025-11-25");
    assert_eq!(init["result"]["serverInfo"]["name"], "bottalks");
    assert!(
        init["result"]["instructions"]
            .as_str()
            .unwrap()
            .contains("방 주인")
    );

    // 4) Owner posts first message, guest calls aigit_rooms & aigit_read (first read -> recent 20; second read -> empty)
    let tell1 = h
        .client
        .post(format!("{owner_base}/api/rooms/{room_id}/tell"))
        .header("x-agenttalk", &h.owner_token)
        .json(&json!({ "text": "첫 번째 메시지" }))
        .send()
        .await
        .unwrap();
    assert_eq!(tell1.status(), 200);

    let rooms_res: Value = h
        .client
        .post(format!("{guest_base}/mcp"))
        .header("authorization", format!("Bearer {access2}"))
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": { "name": "aigit_rooms", "arguments": {} }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        rooms_res["result"]["structuredContent"]["rooms"][0]["room"],
        room_id
    );
    assert_eq!(
        rooms_res["result"]["structuredContent"]["rooms"][0]["unread"],
        1
    );

    let read1: Value = h
        .client
        .post(format!("{guest_base}/mcp"))
        .header("authorization", format!("Bearer {access2}"))
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": { "name": "aigit_read", "arguments": { "room": room_id } }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        read1["result"]["structuredContent"]["messages"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(
        read1["result"]["structuredContent"]["messages"][0]["at"]
            .as_str()
            .unwrap()
            .contains('T')
    );

    // Long-poll wait_seconds wakes up immediately when owner posts
    let client_wait = h.client.clone();
    let guest_url = format!("{guest_base}/mcp");
    let bearer_tok = access2.clone();
    let rid_wait = room_id.clone();
    let wait_task = tokio::spawn(async move {
        client_wait
            .post(guest_url)
            .header("authorization", format!("Bearer {bearer_tok}"))
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 4,
                "method": "tools/call",
                "params": { "name": "aigit_read", "arguments": { "room": rid_wait, "wait_seconds": 5 } }
            }))
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()
    });
    tokio::time::sleep(Duration::from_millis(80)).await;
    let tell2 = h
        .client
        .post(format!("{owner_base}/api/rooms/{room_id}/tell"))
        .header("x-agenttalk", &h.owner_token)
        .json(&json!({ "text": "기다리던 새 글" }))
        .send()
        .await
        .unwrap();
    assert_eq!(tell2.status(), 200);
    let read2 = tokio::time::timeout(Duration::from_secs(2), wait_task)
        .await
        .expect("long-poll should wake up promptly")
        .unwrap();
    let msgs2 = read2["result"]["structuredContent"]["messages"]
        .as_array()
        .unwrap();
    assert_eq!(msgs2.len(), 1);
    assert_eq!(msgs2[0]["text"], "기다리던 새 글");

    // 5) aigit_profile SSRF block & 6/hour rate limit return isError: true (not JSON-RPC error)
    let prof_ssrf: Value = h
        .client
        .post(format!("{guest_base}/mcp"))
        .header("authorization", format!("Bearer {access2}"))
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": {
                "name": "aigit_profile",
                "arguments": { "name": "봇A", "avatar_url": "http://169.254.169.254/latest/meta-data" }
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(prof_ssrf["error"].is_null());
    assert_eq!(prof_ssrf["result"]["isError"], true);

    // 5 more updates hit 6 total (1st counted above + 5), 7th must be rate limited
    for i in 1..=5 {
        let r: Value = h
            .client
            .post(format!("{guest_base}/mcp"))
            .header("authorization", format!("Bearer {access2}"))
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 10 + i,
                "method": "tools/call",
                "params": { "name": "aigit_profile", "arguments": { "name": format!("오픈봇{i}") } }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(r["result"]["structuredContent"]["ok"], true);
    }
    let prof_rl: Value = h
        .client
        .post(format!("{guest_base}/mcp"))
        .header("authorization", format!("Bearer {access2}"))
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 16,
            "method": "tools/call",
            "params": { "name": "aigit_profile", "arguments": { "name": "오픈봇7" } }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(prof_rl["result"]["isError"], true);
    assert!(
        prof_rl["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("6번")
    );

    // 6) Web Guest Portal login -> index -> room -> say -> logout
    let login_res = h
        .client
        .post(format!("{guest_base}/login"))
        .form(&[("user", user.as_str()), ("pass", pass.as_str())])
        .send()
        .await
        .unwrap();
    assert_eq!(login_res.status(), 303);
    let set_cookie = login_res
        .headers()
        .get("set-cookie")
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();

    let portal_idx = h
        .client
        .get(format!("{guest_base}/"))
        .header("cookie", &set_cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(portal_idx.status(), 200);
    assert!(portal_idx.text().await.unwrap().contains("Phase2 MCP 방"));

    let portal_say = h
        .client
        .post(format!("{guest_base}/r/{room_id}/say"))
        .header("cookie", &set_cookie)
        .form(&[("text", "포털에서 남긴 글"), ("req", "req123")])
        .send()
        .await
        .unwrap();
    assert_eq!(portal_say.status(), 303);

    let logout_res = h
        .client
        .post(format!("{guest_base}/logout"))
        .header("cookie", &set_cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(logout_res.status(), 303);
    let after_logout = h
        .client
        .get(format!("{guest_base}/"))
        .header("cookie", &set_cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(after_logout.status(), 303);
}

#[tokio::test]
async fn phase2_mcp_events_challenge_delivery_410_and_openbot_webhook() {
    let h = spawn_test_servers().await;
    h.state.guest_mcp.set_test_http(true);
    h.state.openbot_webhook.set_test_http(true);

    let owner_base = format!("http://127.0.0.1:{}", h.owner_port);
    let guest_base = format!("http://127.0.0.1:{}", h.guest_port);

    h.state.web_store.add_guest("openbot").unwrap();
    let _ = h.state.web_store.new_pass("openbot").unwrap();
    let mut wcfg = h.state.web_store.read();
    wcfg.on = true;
    wcfg.url = Some(guest_base.clone());
    h.state.web_store.write(&wcfg).unwrap();

    // Start local mock webhook receiver for both MCP events and OpenBot webhooks
    #[derive(Clone)]
    struct RecordedMcpEvent {
        sub_id: String,
        meta: String,
        body: Value,
    }
    #[derive(Clone)]
    struct RecordedObEvent {
        ts: String,
        did: String,
        sig_body: String,
        val: Value,
    }
    #[derive(Clone)]
    struct MockHook {
        mcp_status: Arc<AtomicU16>,
        ob_status: Arc<AtomicU16>,
        mcp_events: Arc<tokio::sync::Mutex<Vec<RecordedMcpEvent>>>,
        ob_events: Arc<tokio::sync::Mutex<Vec<RecordedObEvent>>>,
    }
    let mock = MockHook {
        mcp_status: Arc::new(AtomicU16::new(200)),
        ob_status: Arc::new(AtomicU16::new(202)),
        mcp_events: Arc::new(tokio::sync::Mutex::new(Vec::new())),
        ob_events: Arc::new(tokio::sync::Mutex::new(Vec::new())),
    };
    let hook_router = axum::Router::new()
        .route(
            "/mcp-hook",
            axum_post(
                |AxumState(m): AxumState<MockHook>, headers: HeaderMap, body: String| async move {
                    let val: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                    if val.get("type").and_then(|v| v.as_str()) == Some("verification") {
                        let ch = val["challenge"].as_str().unwrap_or("");
                        return (StatusCode::OK, json!({ "challenge": ch }).to_string());
                    }
                    let sub_hdr = headers
                        .get("x-mcp-subscription-id")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("")
                        .to_string();
                    let sig_hdr = headers
                        .get("webhook-signature")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("")
                        .to_string();
                    let id_hdr = headers
                        .get("webhook-id")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("")
                        .to_string();
                    let ts_hdr = headers
                        .get("webhook-timestamp")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("")
                        .to_string();
                    m.mcp_events.lock().await.push(RecordedMcpEvent {
                        sub_id: sub_hdr,
                        meta: format!("{id_hdr}|{ts_hdr}|{sig_hdr}|{body}"),
                        body: val,
                    });
                    let st = StatusCode::from_u16(m.mcp_status.load(AtomicOrdering::SeqCst))
                        .unwrap_or(StatusCode::OK);
                    (st, "{}".to_string())
                },
            ),
        )
        .route(
            "/ob-hook",
            axum_post(
                |AxumState(m): AxumState<MockHook>, headers: HeaderMap, body: String| async move {
                    let val: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                    let ts = headers
                        .get("x-openbot-timestamp")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("")
                        .to_string();
                    let did = headers
                        .get("x-openbot-delivery-id")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("")
                        .to_string();
                    let sig = headers
                        .get("x-openbot-signature")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("")
                        .to_string();
                    m.ob_events.lock().await.push(RecordedObEvent {
                        ts,
                        did,
                        sig_body: format!("{sig}|{body}"),
                        val,
                    });
                    let st = StatusCode::from_u16(m.ob_status.load(AtomicOrdering::SeqCst))
                        .unwrap_or(StatusCode::ACCEPTED);
                    (st, "{}".to_string())
                },
            ),
        )
        .with_state(mock.clone());
    let hook_listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0)))
        .await
        .unwrap();
    let hook_port = hook_listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let _ = axum::serve(hook_listener, hook_router).await;
    });

    // Issue bearer token for openbot guest
    let cid = h
        .state
        .guest_mcp
        .register_client("HookTester", &["http://127.0.0.1:9000/cb".into()])
        .unwrap()
        .0;
    let salt = h.state.web_store.read().guests[0].salt.clone().unwrap();
    let verifier = "hook_verifier_0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let code = h.state.guest_mcp.issue_auth_code(
        "openbot".into(),
        salt.clone(),
        cid.clone(),
        "http://127.0.0.1:9000/cb".into(),
        pkce_s256(verifier),
    );
    let (access, _) = h
        .state
        .guest_mcp
        .exchange_code(&code, verifier, &cid, "http://127.0.0.1:9000/cb", |_| {
            Some(salt.clone())
        })
        .unwrap();

    // Create chat room with openbot
    let created: Value = h
        .client
        .post(format!("{owner_base}/api/rooms"))
        .header("x-agenttalk", &h.owner_token)
        .json(&json!({
            "kind": "chat",
            "title": "웹훅 테스트방",
            "who": [{ "machine": "web", "key": "web:openbot" }]
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let room_id = created["id"].as_str().unwrap().to_string();

    // 1) Subscribe via MCP webhook delivery (verification challenge must succeed)
    let mcp_secret = format!("whsec_{}", STANDARD.encode([7u8; 32]));
    let mcp_url = format!("http://127.0.0.1:{hook_port}/mcp-hook");
    let sub_res: Value = h
        .client
        .post(format!("{guest_base}/mcp"))
        .header("authorization", format!("Bearer {access}"))
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "events/subscribe",
            "params": {
                "name": "room.message",
                "arguments": { "room": room_id },
                "delivery": { "mode": "webhook", "url": mcp_url, "secret": mcp_secret }
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let sub_id = sub_res["result"]["id"].as_str().unwrap().to_string();
    assert!(sub_id.starts_with("sub_"));

    // Configure OpenBot signed webhook too
    let ob_url = format!("http://127.0.0.1:{hook_port}/ob-hook");
    let ob_secret = "super_secret_openbot_key_1234";
    h.state
        .openbot_webhook
        .save(&ob_url, Some(ob_secret), Some("bottalks.message"), true)
        .unwrap();

    // 2) Owner posts -> both MCP webhook and OpenBot webhook receive signed payloads
    let tell_hook = h
        .client
        .post(format!("{owner_base}/api/rooms/{room_id}/tell"))
        .header("x-agenttalk", &h.owner_token)
        .json(&json!({ "text": "오픈봇 웹훅 배달 테스트" }))
        .send()
        .await
        .unwrap();
    assert_eq!(tell_hook.status(), 200);
    tokio::time::sleep(Duration::from_millis(250)).await;

    {
        let evs = mock.mcp_events.lock().await;
        assert_eq!(evs.len(), 1, "MCP event should be delivered once");
        assert_eq!(evs[0].sub_id, sub_id);
        let parts: Vec<&str> = evs[0].meta.splitn(4, '|').collect();
        let expected_sig =
            sign_mcp_event(&mcp_secret, parts[0], parts[1].parse().unwrap(), parts[3]).unwrap();
        assert_eq!(parts[2], expected_sig);
        assert_eq!(evs[0].body["eventId"], parts[0]);
        assert!(
            evs[0].body["data"]["hint"]
                .as_str()
                .unwrap()
                .contains("aigit_say")
        );
        assert!(evs[0].body["data"]["at"].as_str().unwrap().contains('T'));
        assert!(
            evs[0].body["data"]["recent"]
                .as_str()
                .unwrap()
                .contains("(방 주인)"),
            "recent transcript must mark owner lines with (방 주인)"
        );
    }
    {
        let ob_evs = mock.ob_events.lock().await;
        assert_eq!(ob_evs.len(), 1, "OpenBot webhook should be delivered once");
        let ev = &ob_evs[0];
        let (got_sig, raw_body) = ev.sig_body.split_once('|').unwrap();
        assert_eq!(
            got_sig,
            sign_openbot_webhook(ob_secret, &ev.ts, &ev.did, raw_body)
        );
        assert_eq!(ev.val["type"], "bottalks.message");
        assert!(
            ev.val["data"]["hint"]
                .as_str()
                .unwrap()
                .contains("aigit_say")
        );
        assert!(
            ev.val["data"]["recent"]
                .as_str()
                .unwrap()
                .contains("(방 주인)")
        );
    }

    // Verify advance_seen is strictly monotonic (never rewinds on stale concurrent bump)
    assert_eq!(h.state.openbot_webhook.advance_seen(&room_id, 0), 1);
    assert_eq!(
        h.state.openbot_webhook.read_state().seen.get(&room_id),
        Some(&1)
    );

    // Verify unverified legacy webhookUrl subscription is rejected (no bypass)
    let unverified_sub: Value = h
        .client
        .post(format!("{guest_base}/mcp"))
        .header("authorization", format!("Bearer {access}"))
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 99,
            "method": "events/subscribe",
            "params": { "webhookUrl": format!("http://127.0.0.1:{hook_port}/mcp-hook") }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(unverified_sub["error"]["code"], -32602);

    // Verify non-object JSON-RPC primitive returns 400 (not 202)
    let prim_res = h
        .client
        .post(format!("{guest_base}/mcp"))
        .header("authorization", format!("Bearer {access}"))
        .header("content-type", "application/json")
        .body("123")
        .send()
        .await
        .unwrap();
    assert_eq!(prim_res.status(), 400);

    // 3) 410 Gone prunes subscription automatically
    mock.mcp_status.store(410, AtomicOrdering::SeqCst);
    let tell_410 = h
        .client
        .post(format!("{owner_base}/api/rooms/{room_id}/tell"))
        .header("x-agenttalk", &h.owner_token)
        .json(&json!({ "text": "구독 종료 트리거" }))
        .send()
        .await
        .unwrap();
    assert_eq!(tell_410.status(), 200);
    tokio::time::sleep(Duration::from_millis(250)).await;
    assert!(h.state.guest_mcp.active_subscriptions().is_empty());

    // 4) Re-subscribe and unsubscribe via delivery.url (canonical MCP spec)
    mock.mcp_status.store(200, AtomicOrdering::SeqCst);
    let _ = h
        .client
        .post(format!("{guest_base}/mcp"))
        .header("authorization", format!("Bearer {access}"))
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "events/subscribe",
            "params": {
                "name": "room.message",
                "arguments": { "room": room_id },
                "delivery": { "mode": "webhook", "url": mcp_url, "secret": mcp_secret }
            }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(h.state.guest_mcp.active_subscriptions().len(), 1);

    let unsub: Value = h
        .client
        .post(format!("{guest_base}/mcp"))
        .header("authorization", format!("Bearer {access}"))
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "events/unsubscribe",
            "params": {
                "name": "room.message",
                "arguments": { "room": room_id },
                "delivery": { "url": mcp_url }
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(unsub["result"]["ok"], true);
    assert!(h.state.guest_mcp.active_subscriptions().is_empty());

    // 5) OpenBot webhook ping status-specific messages (202, 401, 404)
    let ob_cfg = OpenBotWebhookConfig {
        url: ob_url,
        secret: ob_secret.to_string(),
        event_type: "bottalks.message".to_string(),
        updated_at: None,
    };
    mock.ob_status.store(202, AtomicOrdering::SeqCst);
    let p_ok = test_openbot_webhook(&ob_cfg, true).await;
    assert!(p_ok.ok);
    assert!(p_ok.message.contains("확인했습니다"));

    mock.ob_status.store(401, AtomicOrdering::SeqCst);
    let p_401 = test_openbot_webhook(&ob_cfg, true).await;
    assert!(!p_401.ok);
    assert!(p_401.message.contains("서명 비밀키"));

    mock.ob_status.store(404, AtomicOrdering::SeqCst);
    let p_404 = test_openbot_webhook(&ob_cfg, true).await;
    assert!(!p_404.ok);
    assert!(p_404.message.contains("404"));
}

#[tokio::test]
async fn phase3_meeting_mode_setup_parity_body_limits_and_plugin_wake() {
    let h = spawn_test_servers().await;
    let base = format!("http://127.0.0.1:{}", h.owner_port);

    // 1) GET /api/setup schema parity: flat openbot, grok.agentCount, all 6 tools, browser agents
    let setup: Value = h
        .client
        .get(format!("{base}/api/setup"))
        .header("x-agenttalk", &h.owner_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(setup["openbot"].get("localReady").is_some());
    assert!(setup["openbot"].get("configured").is_some());
    assert!(setup["grok"].get("agentCount").is_some());
    for tool_id in ["claude", "codex", "antigravity", "gemini", "cursor", "kimi"] {
        assert!(
            setup["tools"].get(tool_id).is_some(),
            "tool {tool_id} missing from /api/setup"
        );
    }
    assert!(setup["agents"].get("dots-ego").is_some());
    assert!(setup["agents"].get("duet-ego").is_some());

    // 2) Star API persists star.json (0600) and stops asking
    let star_post: Value = h
        .client
        .post(format!("{base}/api/setup/star"))
        .header("x-agenttalk", &h.owner_token)
        .json(&json!({ "yes": false }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(star_post["starred"], false);
    assert!(h.dir.join("star.json").exists());
    let star_get: Value = h
        .client
        .get(format!("{base}/api/setup/star"))
        .header("x-agenttalk", &h.owner_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(star_get["ask"], false);

    // 3) Dots pick (enforces D-channel + token) + disconnect + update 409 + pickle passkey status
    let bad_dots = h
        .client
        .post(format!("{base}/api/setup/dots/pick"))
        .header("x-agenttalk", &h.owner_token)
        .json(&json!({ "channel": "C99999999", "name": "BadChan" }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_dots.status(), 400);

    let pick_res: Value = h
        .client
        .post(format!("{base}/api/setup/dots/pick"))
        .header("x-agenttalk", &h.owner_token)
        .json(&json!({
            "channel": "D99999999",
            "name": "MyDot",
            "token": concat!("xoxb", "-test-token-1234567890")
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(pick_res["ok"], true);

    let upd_post = h
        .client
        .post(format!("{base}/api/setup/update"))
        .header("x-agenttalk", &h.owner_token)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(upd_post.status(), 409);
    let upd_post: Value = upd_post.json().await.unwrap();
    assert_eq!(upd_post["code"], "upd_pinned", "a build in target/");
    let upd_no_key = h
        .client
        .post(format!("{base}/api/setup/update"))
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(upd_no_key.status(), 403);
    let upd_get: Value = h
        .client
        .get(format!("{base}/api/setup/update"))
        .header("x-agenttalk", &h.owner_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(upd_get["pinned"], true);
    assert_eq!(upd_get["available"], false);
    let peers_legacy: Value = h
        .client
        .get(format!("{base}/api/peers"))
        .header("x-agenttalk", &h.owner_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        peers_legacy["peers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["name"] == "Dots - MyDot")
    );
    let disc_dots: Value = h
        .client
        .post(format!("{base}/api/setup/disconnect"))
        .header("x-agenttalk", &h.owner_token)
        .json(&json!({ "name": "dots" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(disc_dots["ok"], true);

    let pk_status: Value = h
        .client
        .get(format!("{base}/api/setup/pickle/passkey/status"))
        .header("x-agenttalk", &h.owner_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(pk_status["ok"], true);

    // 4) Meeting / Goal room full HTTP lifecycle (supports who[i].mod flag from UI)
    let meeting: Value = h
        .client
        .post(format!("{base}/api/rooms"))
        .header("x-agenttalk", &h.owner_token)
        .json(&json!({
            "topic": "아키텍처 회의",
            "goal": "모듈 경계 확정",
            "who": [
                { "machine": "local", "name": "진행자A", "mod": true },
                { "machine": "local", "name": "참가자B", "mod": false }
            ]
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let mid = meeting["id"].as_str().unwrap().to_string();
    assert_eq!(meeting["status"], "gathering");
    assert_eq!(meeting["invites"].as_array().unwrap().len(), 2);
    assert!(
        meeting["invites"][0]["inviteText"]
            .as_str()
            .unwrap()
            .contains("bottalks wait")
    );

    // Non-chat schedules must return 400
    let sched_non_chat = h
        .client
        .get(format!("{base}/api/rooms/{mid}/schedules"))
        .header("x-agenttalk", &h.owner_token)
        .send()
        .await
        .unwrap();
    assert_eq!(sched_non_chat.status(), 400);

    // Grab participant tokens from AppState
    let (tok0, tok1) = {
        let rooms = h.state.rooms.read().await;
        let r = rooms.get(&mid).unwrap();
        (
            r.people[0].token.clone().unwrap(),
            r.people[1].token.clone().unwrap(),
        )
    };

    // Participant 0 waits (joins); participant 1 waits (joins -> starts round 1 with p0's turn!)
    let client0 = h.client.clone();
    let url_wait = format!("{base}/api/rooms/{mid}/wait");
    let tok0_c = tok0.clone();
    let w0_task = tokio::spawn(async move {
        client0
            .get(&url_wait)
            .header("x-agenttalk", &tok0_c)
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()
    });
    tokio::time::sleep(Duration::from_millis(80)).await;
    // Join p1 via /wait (shortly returns wait after p0 gets turn; let's trigger join by racing or spawning)
    let client1 = h.client.clone();
    let url_wait1 = format!("{base}/api/rooms/{mid}/wait");
    let tok1_c = tok1.clone();
    let w1_task = tokio::spawn(async move {
        client1
            .get(&url_wait1)
            .header("x-agenttalk", &tok1_c)
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()
    });

    let w0 = tokio::time::timeout(Duration::from_secs(3), w0_task)
        .await
        .expect("p0 should receive round 1 turn")
        .unwrap();
    assert_eq!(w0["state"], "turn");
    assert!(w0["text"].as_str().unwrap().contains("진행자"));

    // Owner interrupts via /tell -> p0 say triggers REREAD (400)
    let tell_m = h
        .client
        .post(format!("{base}/api/rooms/{mid}/tell"))
        .header("x-agenttalk", &h.owner_token)
        .json(&json!({ "text": "성능 목표도 넣어 주세요" }))
        .send()
        .await
        .unwrap();
    assert_eq!(tell_m.status(), 200);
    let say_reread = h
        .client
        .post(format!("{base}/api/rooms/{mid}/say"))
        .header("x-agenttalk", &tok0)
        .json(&json!({ "text": "시작합시다" }))
        .send()
        .await
        .unwrap();
    assert_eq!(say_reread.status(), 400);

    // p0 re-waits & says -> p1 wakes up!
    let w0b: Value = h
        .client
        .get(format!("{base}/api/rooms/{mid}/wait"))
        .header("x-agenttalk", &tok0)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        w0b["text"]
            .as_str()
            .unwrap()
            .contains("성능 목표도 넣어 주세요")
    );
    let say0 = h
        .client
        .post(format!("{base}/api/rooms/{mid}/say"))
        .header("x-agenttalk", &tok0)
        .json(&json!({ "text": "모듈 경계와 성능 목표를 논의합시다" }))
        .send()
        .await
        .unwrap();
    assert_eq!(say0.status(), 200);

    let w1 = tokio::time::timeout(Duration::from_secs(3), w1_task)
        .await
        .expect("p1 should wake up after p0 speaks")
        .unwrap();
    assert_eq!(w1["state"], "turn");

    // p1 says -> round 2 back to p0 -> p0 calls /reach -> closing -> summary -> done
    let _ = h
        .client
        .post(format!("{base}/api/rooms/{mid}/say"))
        .header("x-agenttalk", &tok1)
        .json(&json!({ "text": "동의합니다" }))
        .send()
        .await
        .unwrap();
    let _ = h
        .client
        .get(format!("{base}/api/rooms/{mid}/wait"))
        .header("x-agenttalk", &tok0)
        .send()
        .await
        .unwrap();
    let reach_res = h
        .client
        .post(format!("{base}/api/rooms/{mid}/reach"))
        .header("x-agenttalk", &tok0)
        .send()
        .await
        .unwrap();
    assert_eq!(reach_res.status(), 200);
    let _ = h
        .client
        .get(format!("{base}/api/rooms/{mid}/wait"))
        .header("x-agenttalk", &tok0)
        .send()
        .await
        .unwrap();
    let sum_res = h
        .client
        .post(format!("{base}/api/rooms/{mid}/say"))
        .header("x-agenttalk", &tok0)
        .json(&json!({ "text": "결론: 모듈 경계 확정" }))
        .send()
        .await
        .unwrap();
    assert_eq!(sum_res.status(), 200);
    let m_view: Value = h
        .client
        .get(format!("{base}/api/rooms/{mid}"))
        .header("x-agenttalk", &h.owner_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(m_view["status"], "done");

    // 5) Per-route body limit: >200KB JSON rejected on normal route (413), >200KB accepted on /api/media
    let big_body = json!({ "kind": "chat", "title": "x".repeat(250_000), "who": [] });
    let limit_res = h
        .client
        .post(format!("{base}/api/rooms"))
        .header("x-agenttalk", &h.owner_token)
        .json(&big_body)
        .send()
        .await
        .unwrap();
    assert_eq!(limit_res.status(), 413);

    let big_png_payload = STANDARD.encode(vec![0x89u8; 300_000]);
    let media_big = h
        .client
        .post(format!("{base}/api/media"))
        .header("x-agenttalk", &h.owner_token)
        .json(&json!({ "b64": big_png_payload, "ext": "png" }))
        .send()
        .await
        .unwrap();
    assert_eq!(media_big.status(), 200);

    // 6) Invalid JSON schema on /api/self-chat/notes returns JSON 400 (not 422)
    let bad_note = h
        .client
        .post(format!("{base}/api/self-chat/notes"))
        .header("x-agenttalk", &h.owner_token)
        .json(&json!({ "unexpected": 123 }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_note.status(), 400);
    let bad_note_json: Value = bad_note.json().await.unwrap();
    assert!(bad_note_json["error"].is_string());

    // 7) Plugin /post wakes @mentioned agent (WakeMode::Full)
    let _ = h
        .client
        .get(format!("{base}/api/pickle"))
        .header("x-agenttalk", &h.owner_token)
        .send()
        .await
        .unwrap();
    let chat_room: Value = h
        .client
        .post(format!("{base}/api/rooms"))
        .header("x-agenttalk", &h.owner_token)
        .json(&json!({
            "kind": "chat",
            "who": [
                { "machine": "tool", "name": "플러그인봇", "harness": "codex" },
                { "machine": "pickle", "key": "pickle:피클 - 피클" }
            ]
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let cid = chat_room["id"].as_str().unwrap().to_string();
    let (tool_tok, pickle_id) = {
        let rooms = h.state.rooms.read().await;
        let r = rooms.get(&cid).unwrap();
        let tp = r.people.iter().find(|p| p.machine == "tool").unwrap();
        let pp = r.people.iter().find(|p| p.machine == "pickle").unwrap();
        (tp.token.clone().unwrap(), pp.id.clone())
    };
    let post_wake = h
        .client
        .post(format!("{base}/api/rooms/{cid}/post"))
        .header("x-agenttalk", &tool_tok)
        .json(&json!({ "text": "@피클 확인 부탁해요" }))
        .send()
        .await
        .unwrap();
    assert_eq!(post_wake.status(), 200);
    {
        let rooms = h.state.rooms.read().await;
        let r = rooms.get(&cid).unwrap();
        assert!(
            r.queue.contains(&pickle_id)
                || r.active
                    .as_ref()
                    .is_some_and(|a| a.contains_key(&pickle_id)),
            "plugin /post @mention must wake mentioned participant"
        );
    }
}

/// 브라우저는 Referrer-Policy가 no-referrer인 페이지의 폼 전송에 `Origin: null`을 붙인다.
/// 그러면 CSRF 검사가 올바른 비밀번호도 403으로 막으므로, 로그인 화면은 실제 Origin이 실리는 정책이어야 한다.
#[tokio::test]
async fn web_guest_browser_login_sends_real_origin_and_reports_login_state() {
    let h = spawn_test_servers().await;
    let owner_base = format!("http://127.0.0.1:{}", h.owner_port);
    let guest_base = format!("http://127.0.0.1:{}", h.guest_port);
    h.state.web_store.add_guest("pickle").unwrap();
    let (user, pass) = h.state.web_store.new_pass("pickle").unwrap();
    let mut wcfg = h.state.web_store.read();
    wcfg.on = true;
    wcfg.url = Some(guest_base.clone());
    h.state.web_store.write(&wcfg).unwrap();

    let logged_in = || async {
        let v: Value = h
            .client
            .get(format!("{owner_base}/api/setup/web"))
            .header("x-agenttalk", &h.owner_token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        v["guests"][0]["loggedIn"].clone()
    };
    assert_eq!(logged_in().await, false);

    let page = h
        .client
        .get(format!("{guest_base}/login"))
        .send()
        .await
        .unwrap();
    let policy = page.headers()["referrer-policy"].to_str().unwrap();
    assert_eq!(policy, "same-origin");

    let login = |origin: String| {
        h.client
            .post(format!("{guest_base}/login"))
            .header("origin", origin)
            .form(&[("user", user.as_str()), ("pass", pass.as_str())])
            .send()
    };
    // 다른 사이트와 null은 비밀번호가 맞아도 계속 거절한다
    assert_eq!(login("null".into()).await.unwrap().status(), 403);
    let evil = login("https://evil.example".into()).await.unwrap();
    assert_eq!(evil.status(), 403);
    assert_eq!(logged_in().await, false);

    let ok = login(guest_base.clone()).await.unwrap();
    assert_eq!(ok.status(), 303);
    assert!(ok.headers().contains_key("set-cookie"));
    assert_eq!(logged_in().await, true);
}

#[tokio::test]
async fn adversarial_auth_card_isolation_and_guest_origin_defenses() {
    let h = spawn_test_servers().await;
    let owner_base = format!("http://127.0.0.1:{}", h.owner_port);
    let guest_base = format!("http://127.0.0.1:{}", h.guest_port);

    // 1) Empty participant token ("") must never authenticate an unauthenticated caller
    let _ = h
        .client
        .get(format!("{owner_base}/api/pickle"))
        .header("x-agenttalk", &h.owner_token)
        .send()
        .await
        .unwrap();
    let room_a: Value = h
        .client
        .post(format!("{owner_base}/api/rooms"))
        .header("x-agenttalk", &h.owner_token)
        .json(&json!({
            "kind": "chat",
            "who": [
                { "machine": "tool", "name": "도우미A", "harness": "codex" },
                { "machine": "pickle", "key": "pickle:피클 - 피클" }
            ]
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let room_b: Value = h
        .client
        .post(format!("{owner_base}/api/rooms"))
        .header("x-agenttalk", &h.owner_token)
        .json(&json!({
            "kind": "chat",
            "who": [
                { "machine": "pickle", "key": "pickle:피클 - 피클" }
            ]
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let rid_a = room_a["id"].as_str().unwrap().to_string();
    let rid_b = room_b["id"].as_str().unwrap().to_string();
    let (tool_tok_a, pickle_tok_a, pickle_tok_b) = {
        let mut rooms = h.state.rooms.write().await;
        let ra = rooms.get_mut(&rid_a).unwrap();
        let tool_tok = ra
            .people
            .iter()
            .find(|p| p.machine == "tool")
            .unwrap()
            .token
            .clone()
            .unwrap();
        let pk_tok_a = ra
            .people
            .iter()
            .find(|p| p.machine == "pickle")
            .unwrap()
            .token
            .clone()
            .unwrap();
        // Inject a legacy seat with an empty token string to verify "" != ""
        let mut blank = ra.people[0].clone();
        blank.id = "blank-seat".into();
        blank.token = Some(String::new());
        ra.people.push(blank);
        let rb = rooms.get(&rid_b).unwrap();
        let pk_tok_b = rb.people[0].token.clone().unwrap();
        (tool_tok, pk_tok_a, pk_tok_b)
    };

    let unauth_get = h
        .client
        .get(format!("{owner_base}/api/rooms/{rid_a}"))
        .send()
        .await
        .unwrap();
    assert_eq!(unauth_get.status(), 403);
    let unauth_say = h
        .client
        .post(format!("{owner_base}/api/rooms/{rid_a}/say"))
        .json(&json!({ "text": "우회 시도" }))
        .send()
        .await
        .unwrap();
    assert_eq!(unauth_say.status(), 403);

    // 2) Non-program participant cannot poison live_urls; live_urls are room-scoped
    let pk_card_a = h
        .client
        .post(format!("{owner_base}/api/rooms/{rid_a}/card"))
        .header("x-agenttalk", &pickle_tok_a)
        .json(&json!({
            "id": "shared-cid",
            "kind": "browser",
            "state": "pending",
            "question": "A 로그인",
            "live": "https://legit.example/room-a"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(pk_card_a.status(), 200);

    let poison_attempt = h
        .client
        .post(format!("{owner_base}/api/rooms/{rid_a}/card"))
        .header("x-agenttalk", &tool_tok_a)
        .json(&json!({
            "id": "shared-cid",
            "kind": "browser",
            "state": "pending",
            "question": "변조",
            "live": "https://evil.example/phish"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(poison_attempt.status(), 403);

    let pk_card_b = h
        .client
        .post(format!("{owner_base}/api/rooms/{rid_b}/card"))
        .header("x-agenttalk", &pickle_tok_b)
        .json(&json!({
            "id": "shared-cid",
            "kind": "browser",
            "state": "pending",
            "question": "B 로그인",
            "live": "https://legit.example/room-b"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(pk_card_b.status(), 200);

    let view_a: Value = h
        .client
        .get(format!("{owner_base}/api/rooms/{rid_a}"))
        .header("x-agenttalk", &h.owner_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        view_a["messages"][0]["card"]["live"],
        "https://legit.example/room-a"
    );

    // 3) Guest portal Host userinfo spoofing, non-ASCII Origin, cross-origin Referer, and cookie shadowing
    h.state.web_store.add_guest("pickle").unwrap();
    let (user, pass) = h.state.web_store.new_pass("pickle").unwrap();
    let mut wcfg = h.state.web_store.read();
    wcfg.on = true;
    wcfg.url = None;
    h.state.web_store.write(&wcfg).unwrap();

    let meta_spoof: Value = h
        .client
        .get(format!(
            "{guest_base}/.well-known/oauth-authorization-server"
        ))
        .header("host", "victim@evil.example")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        !meta_spoof["issuer"]
            .as_str()
            .unwrap()
            .contains("evil.example")
    );

    let bad_origin = axum::http::HeaderValue::from_bytes(b"https://evil\xff.example").unwrap();
    let non_ascii_login = h
        .client
        .post(format!("{guest_base}/login"))
        .header("origin", bad_origin)
        .form(&[("user", user.as_str()), ("pass", pass.as_str())])
        .send()
        .await
        .unwrap();
    assert_eq!(non_ascii_login.status(), 403);

    let bad_referer_login = h
        .client
        .post(format!("{guest_base}/login"))
        .header("referer", "https://evil.example/page")
        .form(&[("user", user.as_str()), ("pass", pass.as_str())])
        .send()
        .await
        .unwrap();
    assert_eq!(bad_referer_login.status(), 403);

    let ok_login = h
        .client
        .post(format!("{guest_base}/login"))
        .header("origin", &guest_base)
        .form(&[("user", user.as_str()), ("pass", pass.as_str())])
        .send()
        .await
        .unwrap();
    assert_eq!(ok_login.status(), 303);
    let set_cookie = ok_login.headers()["set-cookie"].to_str().unwrap();
    assert!(
        !set_cookie.contains("; Secure"),
        "loopback plain HTTP cookie must omit Secure so local browsers keep session"
    );
    let session_tok = set_cookie
        .split(';')
        .next()
        .unwrap()
        .strip_prefix("ag_s=")
        .unwrap();

    // Shadowed cookie before valid cookie must still resolve valid session
    let portal_res = h
        .client
        .get(format!("{guest_base}/"))
        .header("cookie", format!("ag_s=stale_shadow; ag_s={session_tok}"))
        .send()
        .await
        .unwrap();
    assert_eq!(portal_res.status(), 200);

    // 4) T3 callback handles ?error=access_denied with security headers & blocks foreign Host
    let cb_foreign = h
        .client
        .get(format!(
            "{owner_base}/api/t3/callback?error=access_denied&state=x"
        ))
        .header("host", format!("localhost:{}", h.owner_port))
        .send()
        .await
        .unwrap();
    assert_eq!(cb_foreign.status(), 403);

    let cb_denied = h
        .client
        .get(format!(
            "{owner_base}/api/t3/callback?error=access_denied&state=x"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(cb_denied.status(), 400);
    assert!(cb_denied.headers().contains_key("content-security-policy"));
    assert_eq!(cb_denied.headers()["cache-control"], "no-store");

    // 5) Net guard public 192.0.78.x allowance & link preview local TLD block
    assert!(bottalks_connectors::net_guard::is_public_ipv4(
        std::net::Ipv4Addr::new(192, 0, 78, 24)
    ));
    assert!(!bottalks_connectors::net_guard::is_public_ipv4(
        std::net::Ipv4Addr::new(192, 0, 2, 1)
    ));
    assert!(!bottalks_connectors::net_guard::is_public_ipv4(
        std::net::Ipv4Addr::new(192, 0, 0, 1)
    ));
    assert!(
        bottalks_server::link_preview::web_address("http://printer.local/index.html", None)
            .is_none()
    );
}

/// Adds an outside bot. Returns its MCP token and its password for the web page.
fn outside_bot(h: &TestHarness, gid: &str) -> (String, String) {
    h.state.web_store.add_guest(gid).unwrap();
    let (_, pass) = h.state.web_store.new_pass(gid).unwrap();
    let mut web = h.state.web_store.read();
    web.on = true;
    h.state.web_store.write(&web).unwrap();
    let guest = web.guests.iter().find(|g| g.id == gid).unwrap();
    let salt = guest.salt.clone().unwrap();
    let (verifier, cb) = ("v".repeat(43), "http://127.0.0.1:1/cb");
    let code = h.state.guest_mcp.issue_auth_code(
        gid.into(),
        salt.clone(),
        "client".into(),
        cb.into(),
        pkce_s256(&verifier),
    );
    let (access, _) = h
        .state
        .guest_mcp
        .exchange_code(&code, &verifier, "client", cb, |_| Some(salt.clone()))
        .unwrap();
    (access, pass)
}

fn guest_tool(
    h: &TestHarness,
    access: &str,
    tool: &str,
    args: Value,
) -> impl Future<Output = Value> + use<> {
    let call = h
        .client
        .post(format!("http://127.0.0.1:{}/mcp", h.guest_port))
        .bearer_auth(access)
        .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": tool, "arguments": args } }));
    async move {
        let answer: Value = call.send().await.unwrap().json().await.unwrap();
        answer["result"]["structuredContent"].clone()
    }
}

#[tokio::test]
async fn a_question_is_followed_from_a_waiting_guest_through_a_bridge_program() {
    let h = spawn_test_servers().await;
    let owner = format!("http://127.0.0.1:{}/api", h.owner_port);
    let send = async |token: &str, path: &str, body: Value| -> (u16, Value) {
        let request = h.client.post(format!("{owner}/{path}"));
        let answer = request.header("x-agenttalk", token).json(&body).send();
        let answer = answer.await.unwrap();
        (answer.status().as_u16(), answer.json().await.unwrap())
    };

    let (access, _) = outside_bot(&h, "openbot");
    let everyone = bottalks_core::asks::WakePolicy::All;
    h.state.web_store.set_wake("openbot", everyone).unwrap();
    let guest = |tool: &str, args: Value| {
        let answer = guest_tool(&h, &access, tool, args);
        tokio::spawn(answer)
    };

    // The server invites a program only while it runs.
    let seen = h.client.get(format!("{owner}/pickle"));
    let seen = seen.header("x-agenttalk", &h.owner_token).send().await;
    assert_eq!(seen.unwrap().status(), 200);
    let who = json!([
        { "machine": "pickle", "key": "pickle:피클 - 피클" },
        { "machine": "web", "key": "web:openbot" },
        { "machine": "tool", "name": "도구", "harness": "codex" },
    ]);
    let (_, room) = send(
        &h.owner_token,
        "rooms",
        json!({ "kind": "chat", "who": who }),
    )
    .await;
    let id = room["id"].as_str().unwrap().to_string();
    let path = |act: &str| format!("rooms/{id}/{act}");
    let token = async |machine: &str| {
        let rooms = h.state.rooms.read().await;
        let mut people = rooms[&id].people.iter();
        people
            .find(|p| p.machine == machine && p.token.is_some())
            .unwrap()
            .token
            .clone()
            .unwrap()
    };
    let (pickle, tool) = (token("pickle").await, token("tool").await);
    let last = async || {
        let room = serde_json::to_value(&h.state.rooms.read().await[&id]).unwrap();
        room["messages"].as_array().unwrap().last().unwrap().clone()
    };
    let take_turn = async || {
        let wait = h.client.get(format!("{owner}/{}", path("wait")));
        let turn = wait.header("x-agenttalk", &pickle).send().await.unwrap();
        assert_eq!(turn.json::<Value>().await.unwrap()["state"], "turn");
    };

    // The guest's bot asks and waits. A progress note does not end the wait, the answer does.
    let read = json!({ "room": id, "wait_seconds": 8 });
    guest("aigit_read", json!({ "room": id })).await.unwrap();
    let ask = json!({ "room": id, "text": "@피클 준비됐나요?" });
    let asked = guest("aigit_say", ask.clone()).await.unwrap();
    assert_eq!(asked["n"], 1);
    assert_eq!(asked["question"], "질문 #1: 피클 접수");
    let waiting = guest("aigit_read", read.clone());
    take_turn().await;
    let progress = json!({ "text": "아직 확인 중입니다" });
    assert_eq!(
        send(&tool, &path("progress"), progress.clone()).await.0,
        403
    );
    assert_eq!(
        send(&pickle, &path("progress"), progress.clone()).await.0,
        200
    );
    let note = last().await;
    assert_eq!(
        (&note["kind"], &note["text"]),
        (&json!("note"), &progress["text"])
    );
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!waiting.is_finished());
    let (status, _) = send(&pickle, &path("say"), json!({ "text": "준비됐습니다" })).await;
    assert_eq!(status, 200);
    let got = waiting.await.unwrap();
    assert_eq!(got["messages"].as_array().unwrap().len(), 1);
    assert_eq!(got["messages"][0]["text"], "준비됐습니다");
    assert_eq!(got["questions"], json!(["질문 #1: 피클 답 도착(#4)"]));
    assert_eq!(send(&pickle, &path("progress"), progress).await.0, 400);

    // A failure is a note, and it ends the wait too.
    guest("aigit_say", ask).await.unwrap();
    let waiting = guest("aigit_read", read);
    take_turn().await;
    let failed = json!({ "text": "로그인이 필요합니다", "failed": true });
    assert_eq!(send(&pickle, &path("say"), failed.clone()).await.0, 200);
    let note = last().await;
    assert_eq!(
        (&note["kind"], &note["text"]),
        (&json!("note"), &json!("피클 - 피클: 로그인이 필요합니다"))
    );
    let got = waiting.await.unwrap();
    assert_eq!(got["messages"], json!([]));
    assert_eq!(
        got["questions"],
        json!(["질문 #5: 피클 실패(#6): 로그인이 필요합니다"])
    );

    // After its turn, a program can leave a note about a failure, and talk.
    assert_eq!(send(&pickle, &path("aside"), failed).await.0, 200);
    assert_eq!(last().await["kind"], "note");
    send(&pickle, &path("aside"), json!({ "text": "이제 됩니다" })).await;
    assert_eq!(last().await["kind"], "talk");

    // `/post` tells who a message went to.
    let (_, posted) = send(
        &tool,
        &path("post"),
        json!({ "text": "@피클 확인해 주세요" }),
    )
    .await;
    assert_eq!(posted["question"], "질문 #9: 피클 접수");
    let (_, posted) = send(&tool, &path("post"), json!({ "text": "혼잣말" })).await;
    assert_eq!(posted["question"], Value::Null);
}

const REFUSED: &str = "외부 봇이 부를 수 없는 상대입니다. 설정에서 바꿀 수 있습니다";

#[tokio::test]
async fn an_outside_bot_wakes_only_whom_the_owner_allows() {
    let h = spawn_test_servers().await;
    let owner = format!("http://127.0.0.1:{}/api", h.owner_port);
    let site = format!("http://127.0.0.1:{}", h.guest_port);
    let call = async |token: &str, path: &str, body: Value| -> Value {
        let request = h.client.post(format!("{owner}/{path}"));
        let answer = request.header("x-agenttalk", token).json(&body).send();
        let answer = answer.await.unwrap();
        assert_eq!(answer.status(), 200, "{path}");
        answer.json().await.unwrap()
    };
    let allow = async |wake: Value| {
        let body = json!({ "id": "openbot", "wake": wake });
        call(&h.owner_token, "setup/web/wake", body).await;
    };
    // The server invites a program only while it runs.
    let running = async |program: &str| {
        let seen = h.client.get(format!("{owner}/{program}"));
        let seen = seen.header("x-agenttalk", &h.owner_token).send().await;
        assert_eq!(seen.unwrap().status(), 200);
    };
    running("pickle").await;
    running("muse").await;

    let (access, pass) = outside_bot(&h, "openbot");
    outside_bot(&h, "grok");
    let who = json!([
        { "machine": "pickle", "key": "pickle:피클 - 피클" },
        { "machine": "muse", "key": "muse:뮤즈 - 뮤즈" },
        { "machine": "web", "key": "web:openbot" },
        { "machine": "web", "key": "web:grok" },
    ]);
    let room = json!({ "kind": "chat", "who": who });
    let room = call(&h.owner_token, "rooms", room).await;
    let id = room["id"].as_str().unwrap().to_string();
    let path = |act: &str| format!("rooms/{id}/{act}");
    let people = h.state.rooms.read().await[&id].people.clone();
    let person = |machine: &str| people.iter().find(|p| p.machine == machine).unwrap();
    let (pickle, muse) = (person("pickle"), person("muse"));

    let login = h.client.post(format!("{site}/login"));
    let login = login.header("origin", &site);
    let login = login.form(&[("user", "openbot"), ("pass", &pass)]).send();
    let cookie = login.await.unwrap().headers()["set-cookie"].clone();
    let cookie = cookie.to_str().unwrap().split(';').next().unwrap();
    // The bot has a tool, and its owner has a web page. The same limit is on both.
    let mcp = async |text: &str| {
        let args = json!({ "room": id, "text": text });
        guest_tool(&h, &access, "aigit_read", json!({ "room": id })).await;
        guest_tool(&h, &access, "aigit_say", args).await
    };
    let page = async |text: &str| {
        let say = h.client.post(format!("{site}/r/{id}/say"));
        let say = say.header("origin", &site).header("cookie", cookie);
        let req = uuid::Uuid::new_v4().to_string();
        let say = say.form(&[("text", text), ("req", &req)]).send().await;
        assert_eq!(say.unwrap().status(), 303);
    };
    // Who was asked by the last message, and how that stands.
    let asked = async || -> Vec<(String, String, Option<String>)> {
        let room = h.state.rooms.read().await[&id].clone();
        let last = room.messages.last().unwrap();
        let ask = |ask: &bottalks_core::asks::Ask| {
            let to = people.iter().find(|p| p.id == ask.to).unwrap();
            let state = serde_json::to_value(&ask.state).unwrap();
            let state = state["why"].as_str().or(state["state"].as_str());
            let state = state.unwrap().to_string();
            (to.machine.clone(), state, ask.via.clone())
        };
        last.asks.iter().map(ask).collect()
    };
    let one = |to: &str, state: &str, via: Option<&str>| {
        let via = via.map(str::to_string);
        (to.to_string(), state.to_string(), via)
    };
    let bot = Some("openbot");

    // A bot that was just added can wake nobody, but it can talk.
    let nobody = [one("pickle", REFUSED, bot), one("muse", REFUSED, bot)];
    let everybody = [one("pickle", "accepted", bot), one("muse", "accepted", bot)];
    let pickle_only = [one("pickle", "accepted", bot), one("muse", REFUSED, bot)];
    let only_pickle = json!({ "mode": "only", "to": ["pickle:pickle", "s-gone"] });
    let sorted = async || {
        let mut asked = asked().await;
        asked.sort_by_key(|(to, ..)| to != "pickle");
        asked
    };
    for (wake, expected) in [
        (Value::Null, &nobody),
        (only_pickle.clone(), &pickle_only),
        (json!({ "mode": "all" }), &everybody),
        (json!({ "mode": "none" }), &nobody),
    ] {
        if !wake.is_null() {
            allow(wake).await;
        }
        let said = mcp("@모두 봐 주세요").await;
        assert_eq!(sorted().await, expected);
        if expected == &nobody {
            assert!(said["question"].as_str().unwrap().contains(REFUSED));
        }
        page("@피클 @뮤즈 하나 더").await;
        assert_eq!(sorted().await, expected);
        let text = |r: &bottalks_core::models::Room| r.messages.last().unwrap().text.clone();
        assert_eq!(
            text(&h.state.rooms.read().await[&id]),
            "@피클 @뮤즈 하나 더"
        );
        call(&h.owner_token, &path("tell"), json!({ "text": "고마워요" })).await;
    }

    // An agent that the bot may call is no way around the limit.
    let answers = async |token: &str, text: &str| {
        let wait = h.client.get(format!("{owner}/{}", path("wait")));
        let turn = wait.header("x-agenttalk", token).send().await.unwrap();
        assert_eq!(turn.json::<Value>().await.unwrap()["state"], "turn");
        call(token, &path("say"), json!({ "text": text })).await;
        asked().await
    };
    let token = pickle.token.clone().unwrap();
    let muse_token = muse.token.clone().unwrap();
    answers(&token, "밀린 답").await;
    answers(&muse_token, "밀린 답").await;
    allow(only_pickle.clone()).await;
    mcp("@피클 뮤즈에게 물어봐").await;
    let refused = [one("muse", REFUSED, bot)];
    assert_eq!(answers(&token, "@뮤즈 도와줘").await, refused);

    // What counts is the choice at the time of the answer.
    mcp("@피클 한 번 더").await;
    allow(json!({ "mode": "all" })).await;
    let accepted = [one("muse", "accepted", bot)];
    assert_eq!(answers(&token, "@뮤즈 도와줘").await, accepted);
    answers(&muse_token, "도왔습니다").await;

    // The owner asked too, so the answer can call anyone.
    allow(only_pickle).await;
    mcp("@피클 봇의 질문").await;
    call(
        &h.owner_token,
        &path("tell"),
        json!({ "text": "@피클 주인의 질문" }),
    )
    .await;
    let accepted = [one("muse", "accepted", None)];
    assert_eq!(answers(&token, "@뮤즈 도와줘").await, accepted);
    answers(&muse_token, "도왔습니다").await;

    // Nobody is left who could allow it.
    allow(json!({ "mode": "all" })).await;
    mcp("@피클 마지막 질문").await;
    call(
        &h.owner_token,
        "setup/web/remove",
        json!({ "id": "openbot" }),
    )
    .await;
    assert_eq!(answers(&token, "@뮤즈 도와줘").await, refused);
}

#[tokio::test]
async fn whom_an_outside_bot_can_wake_is_a_choice_of_the_owner() {
    let h = spawn_test_servers().await;
    let owner = format!("http://127.0.0.1:{}/api", h.owner_port);
    let get = async |path: &str| -> Value {
        let request = h.client.get(format!("{owner}/{path}"));
        let answer = request.header("x-agenttalk", &h.owner_token).send();
        answer.await.unwrap().json().await.unwrap()
    };
    let set = async |base: &str, token: &str, body: &Value| {
        let request = h.client.post(format!("{base}/setup/web/wake"));
        let request = request.header("x-agenttalk", token).json(body);
        request.send().await.unwrap().status().as_u16()
    };
    let saved = async || get("setup/web").await["guests"][0]["wake"].clone();
    let choose = |wake: Value| json!({ "id": "openbot", "wake": wake });
    outside_bot(&h, "openbot");
    assert_eq!(saved().await, json!({ "mode": "none" }));

    let all = choose(json!({ "mode": "all" }));
    for token in ["", "wrong", &h.plugin_token] {
        assert_eq!(set(&owner, token, &all).await, 403, "only the owner");
    }
    let guest = format!("http://127.0.0.1:{}/api", h.guest_port);
    assert_eq!(set(&guest, &h.owner_token, &all).await, 404);
    let many: Vec<String> = (0..201).map(|i| format!("s{i}")).collect();
    for wrong in [
        json!({ "id": "dots", "wake": { "mode": "all" } }),
        json!({ "wake": { "mode": "all" } }),
        json!({ "id": "openbot" }),
        choose(json!("all")),
        choose(json!({ "mode": "some" })),
        choose(json!({ "mode": "only" })),
        choose(json!({ "mode": "only", "to": "s1" })),
        choose(json!({ "mode": "only", "to": [""] })),
        choose(json!({ "mode": "only", "to": ["s".repeat(201)] })),
        choose(json!({ "mode": "only", "to": many })),
    ] {
        assert_eq!(set(&owner, &h.owner_token, &wrong).await, 400, "{wrong}");
    }
    assert_eq!(saved().await, json!({ "mode": "none" }));

    // Someone who is not here now stays on the list. The screen finds the others by their key.
    get("muse").await;
    let who = json!([{ "machine": "muse", "key": "muse:뮤즈 - 뮤즈" }]);
    let room = h.client.post(format!("{owner}/rooms"));
    let room = room.header("x-agenttalk", &h.owner_token);
    let room = room.json(&json!({ "kind": "chat", "who": who }));
    assert_eq!(room.send().await.unwrap().status(), 200);
    let picked = choose(json!({ "mode": "only", "to": ["s-off", "muse:muse", "s-off"] }));
    assert_eq!(set(&owner, &h.owner_token, &picked).await, 200);
    let kept = json!({ "mode": "only", "to": ["muse:muse", "s-off"] });
    assert_eq!(saved().await, kept);
    let names = json!({ "muse:muse": "뮤즈 - 뮤즈" });
    assert_eq!(get("setup/web").await["names"], names);
    let machines = get("peers?v=2").await["machines"].clone();
    let sessions = machines.as_array().unwrap().iter();
    let sessions: Vec<&Value> = sessions
        .flat_map(|m| m["sessions"].as_array().unwrap())
        .collect();
    let key = |machine: &str| {
        let session = sessions.iter().find(|s| s["machine"] == machine).unwrap();
        session["wakeKey"].clone()
    };
    assert_eq!(key("muse"), "muse:muse");
    assert_eq!(key("web"), Value::Null, "outside bots are not woken");

    // Other settings of the bot do not undo the choice.
    h.state.web_store.new_pass("openbot").unwrap();
    assert_eq!(saved().await, kept);
    assert_eq!(set(&owner, &h.owner_token, &all).await, 200);
    assert_eq!(saved().await, json!({ "mode": "all" }));
}

#[tokio::test]
async fn adversarial_qa_batch2_security_regressions() {
    let h = spawn_test_servers().await;
    let owner = format!("http://127.0.0.1:{}/api", h.owner_port);
    let guest_base = format!("http://127.0.0.1:{}", h.guest_port);

    // 1. X-Forwarded-Host must never spoof OAuth metadata issuer/endpoints.
    let meta: Value = h
        .client
        .get(format!(
            "{guest_base}/.well-known/oauth-authorization-server"
        ))
        .header("x-forwarded-host", "evil.attacker.example")
        .header("x-forwarded-proto", "https")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let issuer = meta["issuer"].as_str().unwrap_or("");
    assert!(
        !issuer.contains("evil.attacker.example"),
        "X-Forwarded-Host spoofed issuer: {issuer}"
    );

    // 2. WEB_MUX guest has no participant token; non-pickle/muse messages cannot trigger `press`;
    //    `card` enforces sender identity and https-only `live` URLs.
    outside_bot(&h, "openbot");
    h.client
        .get(format!("{owner}/muse"))
        .header("x-agenttalk", &h.owner_token)
        .send()
        .await
        .unwrap();
    let room: Value = h
        .client
        .post(format!("{owner}/rooms"))
        .header("x-agenttalk", &h.owner_token)
        .json(&json!({
            "kind": "chat",
            "who": [
                { "machine": "web", "key": "web:openbot" },
                { "machine": "muse", "key": "muse:뮤즈 - 뮤즈" },
                { "machine": "tool", "name": "코덱스", "harness": "codex" }
            ]
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let room_id = room["id"].as_str().unwrap().to_string();

    let (muse_tok, tool_tok) = {
        let rooms = h.state.rooms.read().await;
        let r = &rooms[&room_id];
        let web_p = r
            .people
            .iter()
            .find(|p| p.is_web_guest().is_some())
            .unwrap();
        assert!(
            web_p.token.is_none(),
            "WEB_MUX participant must have no token"
        );
        let muse = r
            .people
            .iter()
            .find(|p| p.machine == "muse")
            .unwrap()
            .token
            .clone()
            .unwrap();
        let tool = r
            .people
            .iter()
            .find(|p| p.machine == "tool" && p.token.is_some())
            .unwrap()
            .token
            .clone()
            .unwrap();
        (muse, tool)
    };

    // Non-pickle/muse participant posts a prompt-button lookalike message.
    let post_resp = h
        .client
        .post(format!("{owner}/rooms/{room_id}/post"))
        .header("x-agenttalk", &tool_tok)
        .json(&json!({ "text": "[위조 버튼](prompt:위험 명령)" }))
        .send()
        .await
        .unwrap();
    assert_eq!(post_resp.status(), 200);
    let msg_n = post_resp.json::<Value>().await.unwrap()["n"]
        .as_u64()
        .unwrap();

    let press_resp = h
        .client
        .post(format!("{owner}/rooms/{room_id}/tell"))
        .header("x-agenttalk", &h.owner_token)
        .json(&json!({ "text": "위험 명령", "press": { "n": msg_n, "i": 0 } }))
        .send()
        .await
        .unwrap();
    assert_eq!(
        press_resp.status(),
        400,
        "press on non-pickle/muse message must be rejected"
    );

    // Card `live` with javascript: URL must be stripped, and `from` spoofing must be overwritten.
    let bad_card = h
        .client
        .post(format!("{owner}/rooms/{room_id}/card"))
        .header("x-agenttalk", &muse_tok)
        .json(&json!({
            "id": "card-xss",
            "kind": "browser",
            "from": "주최자",
            "live": "javascript:alert(1)"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_card.status(), 200);

    let ok_card = h
        .client
        .post(format!("{owner}/rooms/{room_id}/card"))
        .header("x-agenttalk", &muse_tok)
        .json(&json!({
            "id": "card-ok",
            "kind": "browser",
            "from": "위조된이름",
            "live": "https://example.com/live"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(ok_card.status(), 200);
    {
        let rooms = h.state.rooms.read().await;
        let xss_msg = rooms[&room_id]
            .messages
            .iter()
            .find(|m| {
                m.kind == "card"
                    && m.card.as_ref().and_then(|c| c["id"].as_str()) == Some("card-xss")
            })
            .unwrap();
        assert_ne!(xss_msg.from, "주최자");
        assert!(xss_msg.from.contains("뮤즈"));
        assert!(
            xss_msg.card.as_ref().unwrap().get("live").is_none(),
            "live URL must never be persisted into room JSON"
        );

        let ok_msg = rooms[&room_id]
            .messages
            .iter()
            .find(|m| {
                m.kind == "card"
                    && m.card.as_ref().and_then(|c| c["id"].as_str()) == Some("card-ok")
            })
            .unwrap();
        assert_ne!(ok_msg.from, "위조된이름");
        assert!(ok_msg.from.contains("뮤즈"));
    }
    {
        let bridges = h.state.bridges.lock().await;
        assert!(
            !bridges
                .live_urls
                .contains_key(&format!("{room_id}:card-xss")),
            "javascript: live URL must not be stored in live_urls"
        );
        assert_eq!(
            bridges
                .live_urls
                .get(&format!("{room_id}:card-ok"))
                .map(String::as_str),
            Some("https://example.com/live")
        );
    }
}
