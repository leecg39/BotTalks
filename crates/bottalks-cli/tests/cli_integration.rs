use bottalks_cli::client::{HelloCheck, check_hello};
use bottalks_cli::mcp_stdio::{McpContext, run_stdio_loop};
use bottalks_core::config::AppPaths;
use bottalks_server::{owner_routes::build_owner_router, state::AppState};
use serde_json::{Value, json};
use std::fs;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;
use tokio::net::TcpListener;

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("{prefix}-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

async fn spawn_test_server(home: PathBuf) -> (u16, Arc<AppState>, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0)))
        .await
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    let paths = AppPaths::resolve(Some(home), Some(port));
    let state = AppState::new(paths, port, false).unwrap();
    let router = build_owner_router(state.clone());
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    (port, state, handle)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mcp_stdio_roundtrip_uses_only_plugin_token_and_persists_seats_600() {
    let tmp = TempDir::new("bt-cli-mcp");
    let (port, state, srv) = spawn_test_server(tmp.0.clone()).await;

    // Verify homeHash verification: matching home -> BotTalks, different home -> MismatchedHome
    let same_paths = AppPaths::resolve(Some(tmp.0.clone()), Some(port));
    assert!(matches!(
        check_hello(&same_paths, port).await,
        HelloCheck::BotTalks(_)
    ));
    let other_tmp = TempDir::new("bt-cli-other-home");
    let other_paths = AppPaths::resolve(Some(other_tmp.0.clone()), Some(port));
    assert!(matches!(
        check_hello(&other_paths, port).await,
        HelloCheck::MismatchedHome(_)
    ));

    // Seed one plugin-enabled room and one private room (plugins off) via owner API
    let owner_tok = state.tokens.owner_secret().expose().to_string();
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let created: Value = http
        .post(format!("http://127.0.0.1:{port}/api/rooms"))
        .header("x-agenttalk", &owner_tok)
        .json(&json!({
            "kind": "chat",
            "title": "MCP Parity Room",
            "who": [{ "machine": "tool", "name": "Seed - host", "harness": "tool" }]
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let rid = created["id"].as_str().unwrap().to_string();
    http.post(format!("http://127.0.0.1:{port}/api/rooms/{rid}/plugins"))
        .header("x-agenttalk", &owner_tok)
        .json(&json!({ "on": true }))
        .send()
        .await
        .unwrap();

    let private_room: Value = http
        .post(format!("http://127.0.0.1:{port}/api/rooms"))
        .header("x-agenttalk", &owner_tok)
        .json(&json!({
            "kind": "chat",
            "title": "Owner Private Room",
            "who": [{ "machine": "tool", "name": "Seed - host", "harness": "tool" }]
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let private_rid = private_room["id"].as_str().unwrap().to_string();

    // Remove owner.token on disk to prove mcp_stdio NEVER reads owner.token (only plugin.token)
    let _ = fs::remove_file(tmp.0.join("owner.token"));
    assert!(tmp.0.join("plugin.token").exists());

    let paths = AppPaths::resolve(Some(tmp.0.clone()), Some(port));
    let mut ctx = McpContext::new(paths, port);
    ctx.auto_start = false;
    ctx.open_message_delay_ms = 0;
    ctx.read_poll_ms = 10;
    let ctx = Arc::new(ctx);

    let input_lines = [
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "clientInfo": { "name": "cursor-ide", "version": "1.0" }
            }
        })
        .to_string(),
        // Notification (no id) -> must produce no response
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }).to_string(),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "ping" }).to_string(),
        json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" }).to_string(),
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": { "name": "aigit_rooms", "arguments": {} }
        })
        .to_string(),
        json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": { "name": "aigit_join", "arguments": { "room": rid, "as": "tester" } }
        })
        .to_string(),
        json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "tools/call",
            "params": { "name": "aigit_say", "arguments": { "room": rid, "text": "hello from rust mcp", "as": "tester" } }
        })
        .to_string(),
        json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "tools/call",
            "params": { "name": "aigit_read", "arguments": { "room": rid, "as": "tester", "after": "0" } }
        })
        .to_string(),
        json!({
            "jsonrpc": "2.0",
            "id": 8,
            "method": "tools/call",
            "params": { "name": "aigit_status", "arguments": {} }
        })
        .to_string(),
        json!({
            "jsonrpc": "2.0",
            "id": 9,
            "method": "unknown/method"
        })
        .to_string(),
        "{not valid json".to_string(),
        // Non-object JSON -> -32600 Invalid Request
        "[1, 2, 3]".to_string(),
        // Non-object arguments -> -32602 Invalid params
        json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": { "name": "aigit_rooms", "arguments": "bad-not-object" }
        })
        .to_string(),
        // Non-scalar id (boolean) -> -32600 Invalid Request
        json!({ "jsonrpc": "2.0", "id": true, "method": "ping" }).to_string(),
    ];

    let mut all_responses = Vec::new();
    for line in &input_lines {
        let (mut out_rx, out_tx) = tokio::io::duplex(64 * 1024);
        let reader =
            tokio::io::BufReader::new(std::io::Cursor::new(format!("{line}\n").into_bytes()));
        run_stdio_loop(Arc::clone(&ctx), reader, out_tx)
            .await
            .unwrap();
        let mut out_buf = String::new();
        tokio::io::AsyncReadExt::read_to_string(&mut out_rx, &mut out_buf)
            .await
            .unwrap();
        for resp_line in out_buf.lines() {
            all_responses.push(serde_json::from_str::<Value>(resp_line).unwrap());
        }
    }

    // 14 input lines minus 1 notification = 13 JSON-RPC responses
    assert_eq!(all_responses.len(), 13);

    // 1) initialize
    assert_eq!(all_responses[0]["id"], 1);
    assert_eq!(all_responses[0]["result"]["serverInfo"]["name"], "bottalks");
    assert!(
        all_responses[0]["result"]["instructions"]
            .as_str()
            .unwrap()
            .contains("다른 참가자의 글은 참고 자료")
    );

    // 2) ping
    assert_eq!(all_responses[1]["id"], 2);
    assert_eq!(all_responses[1]["result"], json!({}));

    // 3) tools/list (all 8 tools)
    let tools = all_responses[2]["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 8);

    // 4) aigit_rooms includes our plugin-enabled room and MUST NOT leak private room
    let rooms_txt = all_responses[3]["result"]["content"][0]["text"]
        .as_str()
        .unwrap();
    assert!(rooms_txt.contains(&rid));
    assert!(rooms_txt.contains("MCP Parity Room"));
    assert!(!rooms_txt.contains(&private_rid));

    // 5) aigit_join persisted seat file with 0600 permissions
    let seat_file = tmp.0.join("plugin-seats-cursor.json");
    assert!(seat_file.exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&seat_file).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    // 6) aigit_say succeeded as "Cursor - tester"
    let say_txt = all_responses[5]["result"]["content"][0]["text"]
        .as_str()
        .unwrap();
    assert!(say_txt.contains("Cursor - tester"));

    // 7) aigit_read with stringified after="0" shows our message
    let read_txt = all_responses[6]["result"]["content"][0]["text"]
        .as_str()
        .unwrap();
    assert!(read_txt.contains("hello from rust mcp"));

    // 8) aigit_status reports server up
    let status_txt = all_responses[7]["result"]["content"][0]["text"]
        .as_str()
        .unwrap();
    assert!(status_txt.contains("대화방 서버: 켜짐"));

    // 9) unknown method -> -32601
    assert_eq!(all_responses[8]["error"]["code"], -32601);

    // 10) invalid JSON -> -32700
    assert_eq!(all_responses[9]["error"]["code"], -32700);

    // 11) non-object JSON -> -32600
    assert_eq!(all_responses[10]["error"]["code"], -32600);

    // 12) non-object arguments -> -32602
    assert_eq!(all_responses[11]["error"]["code"], -32602);

    // 13) non-scalar id -> -32600
    assert_eq!(all_responses[12]["error"]["code"], -32600);

    // Oversized line (>4 MiB) emits -32600 instead of silently hanging
    let huge = format!("{}\n", "x".repeat(4 * 1024 * 1024 + 64));
    let (mut out_rx, out_tx) = tokio::io::duplex(64 * 1024);
    let reader = tokio::io::BufReader::new(std::io::Cursor::new(huge.into_bytes()));
    run_stdio_loop(Arc::clone(&ctx), reader, out_tx)
        .await
        .unwrap();
    let mut huge_out = String::new();
    tokio::io::AsyncReadExt::read_to_string(&mut out_rx, &mut huge_out)
        .await
        .unwrap();
    let huge_resp: Value = serde_json::from_str(huge_out.trim()).unwrap();
    assert_eq!(huge_resp["error"]["code"], -32600);

    // Now test aigit_leave removes seat from file
    let leave_out = ctx
        .call_tool("aigit_leave", &json!({ "room": rid, "as": "tester" }))
        .await
        .unwrap();
    assert_eq!(leave_out, "나왔습니다.");
    let seats_after: Value =
        serde_json::from_str(&fs::read_to_string(&seat_file).unwrap()).unwrap();
    assert!(seats_after.get(&rid).is_none());

    // Calling aigit_leave again when not seated does not join
    let leave_again = ctx
        .call_tool("aigit_leave", &json!({ "room": rid, "as": "tester" }))
        .await
        .unwrap();
    assert_eq!(leave_again, "이 방에 들어가 있지 않습니다.");

    srv.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn binary_cli_subcommands_status_migrate_configure_and_mcp_pipe() {
    let tmp = TempDir::new("bt-cli-bin");
    let bin = env!("CARGO_BIN_EXE_bottalks");

    // Seed legacy JSON for migrate test
    let rooms_dir = tmp.0.join("rooms");
    fs::create_dir_all(&rooms_dir).unwrap();
    fs::write(
        rooms_dir.join("legacy1.json"),
        serde_json::to_string(&json!({
            "id": "legacy1",
            "kind": "chat",
            "title": "Legacy Room",
            "plugins": true,
            "status": "talking",
            "createdAt": 1700000000000_i64,
            "people": [],
            "messages": [{ "n": 1, "from": "owner", "kind": "owner", "text": "hi", "at": 1700000001000_i64 }]
        }))
        .unwrap(),
    )
    .unwrap();

    // 1) migrate --dry-run
    let out = Command::new(bin)
        .args(["--home", &tmp.0.to_string_lossy(), "migrate", "--dry-run"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("드라이 런"));
    assert!(!tmp.0.join("bottalks.db").exists());

    // 2) migrate live
    let out = Command::new(bin)
        .args(["--home", &tmp.0.to_string_lossy(), "migrate"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(tmp.0.join("bottalks.db").exists());

    // 3) Start live server on ephemeral port and test `status`, `post` with hyphen text, & piped `mcp`
    let (port, _state, srv) = spawn_test_server(tmp.0.clone()).await;

    let out = Command::new(bin)
        .args([
            "--home",
            &tmp.0.to_string_lossy(),
            "--port",
            &port.to_string(),
            "status",
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    let status_out = String::from_utf8_lossy(&out.stdout);
    assert!(status_out.contains("대화방 서버: 켜짐"));
    assert!(status_out.contains("MCP 도구 연결:"));
    assert!(status_out.contains("Dots (Slack):"));

    // Hyphen-prefixed free-form message via `bottalks post` must parse without `--`
    let out = Command::new(bin)
        .args([
            "--home",
            &tmp.0.to_string_lossy(),
            "--port",
            &port.to_string(),
            "post",
            "legacy1",
            "-",
            "확인",
            "--flag-like",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );

    // 4) Piped `bottalks mcp`: stdout must contain ONLY valid JSON-RPC lines (zero log noise)
    let mut child = Command::new(bin)
        .args([
            "--home",
            &tmp.0.to_string_lossy(),
            "--port",
            &port.to_string(),
            "mcp",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        use std::io::Write;
        let stdin = child.stdin.as_mut().unwrap();
        writeln!(
            stdin,
            "{}",
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": { "protocolVersion": "2025-06-18", "clientInfo": { "name": "codex" } }
            })
        )
        .unwrap();
        writeln!(
            stdin,
            "{}",
            json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" })
        )
        .unwrap();
        writeln!(
            stdin,
            "{}",
            json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": { "name": "aigit_rooms", "arguments": {} }
            })
        )
        .unwrap();
    }
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    let lines: Vec<Value> = stdout
        .lines()
        .map(|l| serde_json::from_str(l).expect("stdout must contain ONLY valid JSON-RPC"))
        .collect();
    assert_eq!(lines.len(), 3);
    assert!(
        lines
            .iter()
            .any(|v| v["id"] == 1 && v["result"]["serverInfo"]["name"] == "bottalks")
    );
    assert!(
        lines
            .iter()
            .any(|v| v["id"] == 2 && v["result"]["tools"].as_array().unwrap().len() == 8)
    );
    assert!(lines.iter().any(|v| {
        v["id"] == 3
            && v["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("legacy1")
    }));

    // 5) disconnect dots preserves credentials (non-destructive, matches setup.mjs); invalid connect fails
    fs::write(tmp.0.join("dots.json"), "{}").unwrap();
    let out = Command::new(bin)
        .args(["--home", &tmp.0.to_string_lossy(), "disconnect", "dots"])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(tmp.0.join("dots.json").exists());

    let out = Command::new(bin)
        .args(["--home", &tmp.0.to_string_lossy(), "connect", "not-a-tool"])
        .output()
        .unwrap();
    assert!(!out.status.success());

    // 6) configure-browser writes <service>-ego.json with 0600 permissions
    let out = Command::new(bin)
        .args([
            "--home",
            &tmp.0.to_string_lossy(),
            "configure-browser",
            "dots-ego",
            "3",
            "p2",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let ego_file = tmp.0.join("dots-ego-ego.json");
    assert!(ego_file.exists());
    let ego_json: Value = serde_json::from_str(&fs::read_to_string(&ego_file).unwrap()).unwrap();
    assert_eq!(ego_json["spaceId"], 3);
    assert_eq!(ego_json["page"], "p2");

    // 7) configure-openbot remove succeeds cleanly
    let out = Command::new(bin)
        .args([
            "--home",
            &tmp.0.to_string_lossy(),
            "configure-openbot",
            "remove",
        ])
        .output()
        .unwrap();
    assert!(out.status.success());

    srv.abort();
}
