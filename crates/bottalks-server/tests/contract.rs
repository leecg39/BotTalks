use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use bottalks_connectors::guestmcp::pkce_s256;
use bottalks_core::config::AppPaths;
use bottalks_core::migrate::migrate_home;
use bottalks_core::models::now_ms;
use bottalks_server::guest_server::build_guest_router;
use bottalks_server::owner_routes::build_owner_router;
use bottalks_server::state::{AppState, ToolItem};
use serde_json::{Value, json};
use std::fs;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;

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
    assert_eq!(
        h.client
            .get(format!("{base}/assets/bottalks.css"))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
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
        .json(&json!({ "endpoint": "https://fcm.googleapis.com/fcm/send/test-device-endpoint-0001" }))
        .send()
        .await
        .unwrap();
    assert_eq!(ok_sub.status(), 200);
}

#[cfg(unix)]
#[tokio::test]
async fn multi_agent_fake_cli_collaboration_and_kst_scheduler() {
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

    h.state
        .cli_runner
        .set_override("claude", fake_claude)
        .await;
    h.state
        .cli_runner
        .set_override("codex", fake_codex)
        .await;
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
        .get(format!("{guest_base}/.well-known/oauth-authorization-server"))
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
    assert!(!ssrf["error"].is_null(), "SSRF loopback webhook must be blocked");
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
    fs::write(dir.join("media").join("0123456789abcdef01234567.png"), b"fakepng").unwrap();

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
    let p_tok = h
        .state
        .rooms
        .read()
        .await
        .get(&room_id)
        .unwrap()
        .people[0]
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
    let people_after = h.state.rooms.read().await.get(&room_id).unwrap().people.clone();
    assert_eq!(people_after.len(), 1, "re-added left member must reuse slot");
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
        sessions.iter().any(|s| s["machine"] == "dots" && s["name"] == "Dots - DotBot"),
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
