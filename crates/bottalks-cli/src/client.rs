use anyhow::{Result, anyhow, bail};
use bottalks_agents::cli_runner::available_tools;
use bottalks_connectors::grok_bot::{grok_bot_data_dir, read_grok_bot_info};
use bottalks_connectors::openbot::{OpenBotWebhookStore, read_local_openbot_connection};
use bottalks_core::config::{AppPaths, home_fingerprint, load_config};
use bottalks_core::service::{is_autostart_installed, tool_status_all};
use reqwest::{Method, redirect::Policy};
use serde_json::{Value, json};
use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::Duration;
use uuid::Uuid;

#[derive(Debug)]
pub enum ApiError {
    Http { status: u16, message: String },
    Transport(String),
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ApiError::Http { message, .. } => write!(f, "{message}"),
            ApiError::Transport(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for ApiError {}

impl ApiError {
    pub fn is_retryable(&self) -> bool {
        match self {
            ApiError::Transport(_) => true,
            ApiError::Http { status, .. } => *status >= 500,
        }
    }

    pub fn is_auth_error(&self) -> bool {
        matches!(
            self,
            ApiError::Http {
                status: 401 | 403,
                ..
            }
        )
    }
}

pub enum HelloCheck {
    BotTalks(Value),
    MismatchedHome(Value),
    OtherServer,
    Down,
}

fn shared_http_client() -> Result<&'static reqwest::Client> {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    if let Some(c) = CLIENT.get() {
        return Ok(c);
    }
    let built = reqwest::Client::builder()
        .no_proxy()
        .redirect(Policy::none())
        .build()
        .map_err(|e| anyhow!("HTTP 클라이언트 생성 실패: {e}"))?;
    Ok(CLIENT.get_or_init(|| built))
}

fn ensure_server_lock() -> &'static tokio::sync::Mutex<()> {
    static LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

#[cfg(target_os = "linux")]
fn pid_owned_by_current_user(pid: u64) -> bool {
    use std::os::unix::fs::MetadataExt;
    if pid == 0 {
        return true;
    }
    let proc_path = format!("/proc/{pid}");
    match fs::metadata(&proc_path) {
        Ok(meta) => {
            // SAFETY: `geteuid` has no preconditions and always succeeds.
            let my_uid = unsafe { libc::geteuid() };
            meta.uid() == my_uid
        }
        // If `/proc` is unavailable or restricted, fall back to homeHash verification.
        Err(_) => true,
    }
}

#[cfg(not(target_os = "linux"))]
fn pid_owned_by_current_user(_pid: u64) -> bool {
    true
}

pub async fn check_hello(paths: &AppPaths, port: u16) -> HelloCheck {
    let Ok(client) = shared_http_client() else {
        return HelloCheck::Down;
    };
    let url = format!("http://127.0.0.1:{port}/api/hello");
    match client
        .get(&url)
        .timeout(Duration::from_secs(2))
        .send()
        .await
    {
        Ok(resp) => {
            if resp.status().is_success()
                && let Ok(j) = resp.json::<Value>().await
                && j.get("app").and_then(|v| v.as_str()) == Some("agenttalk")
            {
                if let Some(pid) = j.get("pid").and_then(|v| v.as_u64())
                    && !pid_owned_by_current_user(pid)
                {
                    return HelloCheck::OtherServer;
                }
                if let Some(remote_hash) = j.get("homeHash").and_then(|v| v.as_str()) {
                    let expected = home_fingerprint(&paths.home);
                    if remote_hash != expected {
                        return HelloCheck::MismatchedHome(j);
                    }
                }
                return HelloCheck::BotTalks(j);
            }
            HelloCheck::OtherServer
        }
        Err(_) => HelloCheck::Down,
    }
}

fn is_fresh_update_lock(path: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    if !meta.file_type().is_file() {
        return false;
    }
    meta.modified()
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age < Duration::from_secs(60))
}

pub async fn ensure_server_up(paths: &AppPaths, port: u16) -> Result<()> {
    let _guard = ensure_server_lock().lock().await;
    match check_hello(paths, port).await {
        HelloCheck::BotTalks(_) => return Ok(()),
        HelloCheck::MismatchedHome(_) => {
            bail!(
                "포트 {port}에 다른 데이터 폴더(--home)의 BotTalkS 서버가 실행 중입니다. 보안을 위해 토큰을 보내지 않았습니다. 다른 --port를 지정해 주세요."
            );
        }
        HelloCheck::OtherServer => {
            bail!("포트 {port}에 다른 서버가 이미 떠 있습니다. 다른 --port를 지정해 주세요.");
        }
        HelloCheck::Down => {}
    }

    let update_lock = paths.home.join(".update.lock");
    if is_fresh_update_lock(&update_lock) {
        for _ in 0..75 {
            tokio::time::sleep(Duration::from_millis(200)).await;
            match check_hello(paths, port).await {
                HelloCheck::BotTalks(_) => return Ok(()),
                HelloCheck::MismatchedHome(_) => {
                    bail!(
                        "포트 {port}에 다른 데이터 폴더(--home)의 BotTalkS 서버가 실행 중입니다. 보안을 위해 토큰을 보내지 않았습니다. 다른 --port를 지정해 주세요."
                    );
                }
                HelloCheck::OtherServer => {
                    bail!(
                        "포트 {port}에 다른 서버가 이미 떠 있습니다. 다른 --port를 지정해 주세요."
                    );
                }
                HelloCheck::Down => {
                    if !is_fresh_update_lock(&update_lock) {
                        break;
                    }
                }
            }
        }
    }

    ensure_dir_700(&paths.home)?;
    let log_path = paths.home.join("server.log");
    let log_out = open_log_file_600(&log_path)?;
    let log_err = log_out.try_clone()?;

    let exe = std::env::current_exe()
        .map_err(|e| anyhow!("bottalks 실행 파일 경로를 찾지 못했습니다: {e}"))?;

    let mut home_flag = OsString::from("--home=");
    home_flag.push(&paths.home);
    let port_flag = format!("--port={port}");

    let mut cmd = Command::new(exe);
    cmd.arg("serve")
        .arg(home_flag)
        .arg(port_flag)
        .stdin(Stdio::null())
        .stdout(Stdio::from(log_out))
        .stderr(Stdio::from(log_err));

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: `setsid()` is async-signal-safe and detaches the spawned server from this
        // controlling terminal so it survives after the CLI process exits.
        unsafe {
            cmd.pre_exec(|| {
                let _ = libc::setsid();
                Ok(())
            });
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        cmd.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| anyhow!("대화방 서버 실행 실패: {e}"))?;

    for _ in 0..80 {
        match check_hello(paths, port).await {
            HelloCheck::BotTalks(_) => {
                // Reap the spawned child if it ever exits while this CLI/MCP process stays alive.
                let _ = std::thread::Builder::new()
                    .name("bottalks-reaper".to_string())
                    .spawn(move || {
                        let _ = child.wait();
                    });
                return Ok(());
            }
            HelloCheck::MismatchedHome(_) => {
                let _ = child.kill();
                let _ = child.wait();
                bail!("포트 {port}에 다른 데이터 폴더(--home)의 BotTalkS 서버가 감지되었습니다.");
            }
            HelloCheck::OtherServer => {
                let _ = child.kill();
                let _ = child.wait();
                bail!("포트 {port}에 다른 서버가 이미 떠 있습니다.");
            }
            HelloCheck::Down => {
                if let Ok(Some(status)) = child.try_wait() {
                    bail!(
                        "대화방 서버가 시작 직후 종료되었습니다 ({status}): {}",
                        log_path.display()
                    );
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let _ = std::thread::Builder::new()
        .name("bottalks-reaper".to_string())
        .spawn(move || {
            let _ = child.wait();
        });
    bail!("대화방 서버가 뜨지 않았습니다: {}", log_path.display())
}

pub fn ensure_dir_700(dir: &Path) -> Result<()> {
    fs::create_dir_all(dir)?;
    let meta = fs::symlink_metadata(dir)?;
    if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
        bail!(
            "데이터 폴더 경로가 일반 디렉터리가 아닙니다: {}",
            dir.display()
        );
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

fn open_log_file_600(path: &Path) -> Result<fs::File> {
    let mut opts = OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let f = opts.open(path)?;
    let meta = f.metadata()?;
    if !meta.is_file() {
        bail!("로그 경로가 일반 파일이 아닙니다: {}", path.display());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = f.set_permissions(fs::Permissions::from_mode(0o600));
    }
    Ok(f)
}

pub fn validate_room_id(room: &str) -> Result<&str> {
    let trimmed = room.trim();
    if trimmed.is_empty()
        || trimmed.len() > 128
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
    {
        bail!("올바르지 않은 방 ID입니다: {room}");
    }
    Ok(trimmed)
}

pub fn parse_invite_code(code: &str) -> Result<(u16, String, String)> {
    let parts: Vec<&str> = code.trim().split('.').collect();
    if parts.len() != 3 {
        bail!("초대코드가 필요합니다 (형식: <포트>.<방ID>.<토큰>)");
    }
    let port: u16 = parts[0]
        .parse()
        .map_err(|_| anyhow!("초대코드의 포트 번호가 올바르지 않습니다"))?;
    if port == 0 {
        bail!("초대코드의 포트 번호가 올바르지 않습니다");
    }
    let room = validate_room_id(parts[1])?.to_string();
    let token = parts[2].trim().to_string();
    if token.is_empty()
        || token.len() > 256
        || token.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        bail!("초대코드의 토큰이 올바르지 않습니다");
    }
    Ok((port, room, token))
}

pub fn read_owner_token(home: &Path) -> Result<String> {
    let p = home.join("owner.token");
    let raw = fs::read_to_string(&p)
        .map_err(|_| anyhow!("owner.token을 읽지 못했습니다: {}", p.display()))?;
    let tok = raw.trim().to_string();
    if tok.is_empty() {
        bail!("owner.token이 비어 있습니다");
    }
    Ok(tok)
}

pub fn read_plugin_token(home: &Path) -> Result<String> {
    let p = home.join("plugin.token");
    let raw = fs::read_to_string(&p)
        .map_err(|_| anyhow!("plugin.token을 읽지 못했습니다: {}", p.display()))?;
    let tok = raw.trim().to_string();
    if tok.is_empty() {
        bail!("plugin.token이 비어 있습니다");
    }
    Ok(tok)
}

pub async fn api_json(
    method: Method,
    port: u16,
    path: &str,
    token: &str,
    body: Option<Value>,
    timeout: Duration,
) -> std::result::Result<Value, ApiError> {
    let client = shared_http_client().map_err(|e| ApiError::Transport(e.to_string()))?;
    let url = format!("http://127.0.0.1:{port}{path}");
    let mut req = client
        .request(method, &url)
        .timeout(timeout)
        .header("x-agenttalk", token);
    if let Some(b) = body {
        req = req.header("content-type", "application/json").json(&b);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| ApiError::Transport(format!("서버 연결 실패: {e}")))?;
    let status = resp.status();
    if !status.is_success() {
        let json_val: Value = resp.json().await.unwrap_or_else(|_| json!({}));
        let msg = json_val
            .get("error")
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .unwrap_or_else(|| format!("HTTP {}", status.as_u16()));
        return Err(ApiError::Http {
            status: status.as_u16(),
            message: msg,
        });
    }
    resp.json::<Value>()
        .await
        .map_err(|e| ApiError::Transport(format!("서버 응답 JSON 해석 실패: {e}")))
}

async fn send_participant_action(
    port: u16,
    room: &str,
    token: &str,
    action: &str,
    mut body: Value,
) -> Result<Value> {
    let req_id = Uuid::new_v4().to_string();
    if let Some(obj) = body.as_object_mut() {
        obj.insert("req".to_string(), json!(req_id));
    }
    let path = format!("/api/rooms/{room}/{action}");
    for i in 0..60u64 {
        match api_json(
            Method::POST,
            port,
            &path,
            token,
            Some(body.clone()),
            Duration::from_secs(40),
        )
        .await
        {
            Ok(v) => return Ok(v),
            Err(e) if !e.is_retryable() => bail!("에이지트 오류: {e}"),
            Err(_) => {
                let wait_secs = (1 + i).min(5);
                tokio::time::sleep(Duration::from_secs(wait_secs)).await;
            }
        }
    }
    bail!("에이지트: 대화방 서버와 연결이 끊겨 글이 올라가지 않았습니다.")
}

async fn wait_loop(port: u16, room: &str, token: &str) -> Result<()> {
    let path = format!("/api/rooms/{room}/wait");
    let mut fails = 0u32;
    loop {
        match api_json(
            Method::GET,
            port,
            &path,
            token,
            None,
            Duration::from_secs(120),
        )
        .await
        {
            Ok(j) => {
                fails = 0;
                if j.get("state").and_then(|v| v.as_str()) != Some("wait") {
                    if let Some(txt) = j.get("text").and_then(|v| v.as_str()) {
                        println!("{txt}");
                    }
                    return Ok(());
                }
            }
            Err(e) if !e.is_retryable() => bail!("에이지트 오류: {e}"),
            Err(_) => {
                fails += 1;
                if fails > 120 {
                    bail!(
                        "에이지트: 대화방 서버와 연결이 끊겼습니다. 회의에서 빠진 것으로 보고 하던 일로 돌아가세요."
                    );
                }
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
        }
    }
}

pub async fn cmd_wait(code: &str, once: bool) -> Result<()> {
    let (port, room, token) = parse_invite_code(code)?;
    if once {
        println!("올렸습니다.");
    } else {
        wait_loop(port, &room, &token).await?;
    }
    Ok(())
}

pub async fn cmd_say(code: &str, text_parts: &[String], once: bool) -> Result<()> {
    let (port, room, token) = parse_invite_code(code)?;
    let text = if !text_parts.is_empty() {
        text_parts.join(" ")
    } else {
        let mut buf = String::new();
        std::io::stdin().read_to_string(&mut buf)?;
        buf
    };
    if text.trim().is_empty() {
        bail!("글이 비었습니다");
    }
    send_participant_action(port, &room, &token, "say", json!({ "text": text })).await?;
    if once {
        println!("올렸습니다.");
    } else {
        wait_loop(port, &room, &token).await?;
    }
    Ok(())
}

pub async fn cmd_pass(code: &str, once: bool) -> Result<()> {
    let (port, room, token) = parse_invite_code(code)?;
    send_participant_action(port, &room, &token, "pass", json!({})).await?;
    if once {
        println!("올렸습니다.");
    } else {
        wait_loop(port, &room, &token).await?;
    }
    Ok(())
}

pub async fn cmd_leave(code: &str) -> Result<()> {
    let (port, room, token) = parse_invite_code(code)?;
    send_participant_action(port, &room, &token, "leave", json!({})).await?;
    Ok(())
}

pub async fn cmd_reach(code: &str, once: bool) -> Result<()> {
    let (port, room, token) = parse_invite_code(code)?;
    send_participant_action(port, &room, &token, "reach", json!({})).await?;
    if once {
        println!("올렸습니다.");
    } else {
        wait_loop(port, &room, &token).await?;
    }
    Ok(())
}

// ---------- Owner Commands ----------

async fn owner_api(
    paths: &AppPaths,
    port: u16,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> Result<Value> {
    ensure_server_up(paths, port).await?;
    let tok = read_owner_token(&paths.home)?;
    api_json(method, port, path, &tok, body, Duration::from_secs(90))
        .await
        .map_err(|e| anyhow!("에이지트 오류: {e}"))
}

async fn show_invites(paths: &AppPaths, port: u16, invites: &[Value]) -> Result<()> {
    let got: Vec<Value> = invites
        .iter()
        .map(|x| {
            json!({
                "room": x.get("room").and_then(|v| v.as_str()).unwrap_or(""),
                "pid": x.get("pid").and_then(|v| v.as_str()).unwrap_or(""),
            })
        })
        .collect();
    owner_api(
        paths,
        port,
        Method::POST,
        "/api/desk",
        Some(json!({ "got": got })),
    )
    .await?;
    println!(
        "아래 초대를 한 통씩, message를 글자 그대로 보내세요. 받는 세션이 자기 자신이면 보내지 말고 안내대로 직접 들어오세요."
    );
    println!(
        "- 「앱」 줄: mcp__ccd_session_mgmt__send_message(session_id=to, message) — 쉬는 세션도 깨우고 권한 모드가 달라도 보류되지 않습니다."
    );
    println!("- 「원격」·「이름」 줄: SendMessage(to, message).");
    for x in invites {
        let via = match x.get("via").and_then(|v| v.as_str()) {
            Some("app") => "앱",
            Some("bridge") => "원격",
            _ => "이름",
        };
        let to = x.get("to").and_then(|v| v.as_str()).unwrap_or("");
        let name = x.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let msg = x
            .get("message")
            .or_else(|| x.get("inviteText"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        println!("\n===== {via} to: {to}  ({name})\n{msg}\n=====");
    }
    Ok(())
}

pub async fn cmd_peers(paths: &AppPaths, port: u16) -> Result<()> {
    let res = owner_api(paths, port, Method::GET, "/api/peers", None).await?;
    if let Some(machines) = res.get("machines").and_then(|v| v.as_array()) {
        for m in machines {
            let id = m.get("id").and_then(|v| v.as_str()).unwrap_or("?");
            let err = m.get("error").and_then(|v| v.as_str()).unwrap_or("");
            println!("[{id}] {err}");
            if let Some(sessions) = m.get("sessions").and_then(|v| v.as_array()) {
                for s in sessions {
                    let name = s.get("name").and_then(|v| v.as_str()).unwrap_or("");
                    let status = s.get("status").and_then(|v| v.as_str()).unwrap_or("");
                    println!("  {name}  ({status})");
                }
            }
        }
    }
    Ok(())
}

pub async fn cmd_show(paths: &AppPaths, port: u16, room: &str) -> Result<()> {
    let rid = validate_room_id(room)?;
    let r = owner_api(paths, port, Method::GET, &format!("/api/rooms/{rid}"), None).await?;
    let title = r
        .get("title")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .or_else(|| r.get("topic").and_then(|v| v.as_str()))
        .unwrap_or("");
    let status = r.get("status").and_then(|v| v.as_str()).unwrap_or("-");
    let mod_name = r.get("modName").and_then(|v| v.as_str()).unwrap_or("-");
    let turn_name = r.get("turnName").and_then(|v| v.as_str()).unwrap_or("-");
    println!("{title} · {status} · 진행자: {mod_name} · 차례: {turn_name}");
    if let Some(goal) = r
        .get("goal")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
    {
        println!("목표: {goal}");
    }
    if let Some(people) = r.get("people").and_then(|v| v.as_array()) {
        for p in people {
            let name = p.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let machine = p.get("machine").and_then(|v| v.as_str()).unwrap_or("");
            let st = p.get("state").and_then(|v| v.as_str()).unwrap_or("");
            let err = p.get("error").and_then(|v| v.as_str()).unwrap_or("");
            println!("  {name}@{machine}: {st} {err}");
        }
    }
    if let Some(msgs) = r.get("messages").and_then(|v| v.as_array()) {
        for m in msgs {
            let from = m.get("from").and_then(|v| v.as_str()).unwrap_or("");
            let text = m.get("text").and_then(|v| v.as_str()).unwrap_or("");
            println!("[{from}] {text}");
        }
    }
    Ok(())
}

pub async fn cmd_tell(
    paths: &AppPaths,
    port: u16,
    room: &str,
    text_parts: &[String],
) -> Result<()> {
    let rid = validate_room_id(room)?;
    let text = text_parts.join(" ");
    if text.trim().is_empty() {
        bail!("보낼 글이 비었습니다");
    }
    owner_api(
        paths,
        port,
        Method::POST,
        &format!("/api/rooms/{rid}/tell"),
        Some(json!({ "text": text })),
    )
    .await?;
    Ok(())
}

pub async fn cmd_end(paths: &AppPaths, port: u16, room: &str) -> Result<()> {
    let rid = validate_room_id(room)?;
    owner_api(
        paths,
        port,
        Method::POST,
        &format!("/api/rooms/{rid}/end"),
        Some(json!({})),
    )
    .await?;
    Ok(())
}

pub async fn cmd_desk(paths: &AppPaths, port: u16) -> Result<()> {
    let mut fails = 0u32;
    loop {
        if let Err(e) = ensure_server_up(paths, port).await {
            fails += 1;
            if fails > 20 {
                return Err(e);
            }
            tokio::time::sleep(Duration::from_secs(3)).await;
            continue;
        }
        let tok = match read_owner_token(&paths.home) {
            Ok(t) => t,
            Err(e) => {
                fails += 1;
                if fails > 20 {
                    return Err(e);
                }
                tokio::time::sleep(Duration::from_secs(3)).await;
                continue;
            }
        };
        match api_json(
            Method::GET,
            port,
            "/api/desk",
            &tok,
            None,
            Duration::from_secs(90),
        )
        .await
        {
            Ok(res) => {
                fails = 0;
                if let Some(invites) = res.get("invites").and_then(|v| v.as_array())
                    && !invites.is_empty()
                {
                    show_invites(paths, port, invites).await?;
                    println!("\n다 보냈으면 bottalks desk를 다시 백그라운드로 실행하세요.");
                    return Ok(());
                }
            }
            Err(e) if !e.is_retryable() && !e.is_auth_error() => bail!("에이지트 오류: {e}"),
            Err(_) => {
                fails += 1;
                if fails > 20 {
                    bail!("대화방 서버와 연결이 끊겼습니다");
                }
                tokio::time::sleep(Duration::from_secs(3)).await;
            }
        }
    }
}

pub async fn cmd_call(
    paths: &AppPaths,
    port: u16,
    topic: &str,
    goal: &str,
    mod_name: &str,
    who_csv: &str,
) -> Result<()> {
    if topic.trim().is_empty() || who_csv.trim().is_empty() {
        bail!("--topic 과 --who 가 필요합니다");
    }
    if goal.trim().is_empty() || mod_name.trim().is_empty() {
        bail!("--goal(어디까지 가면 끝인지)과 --mod(진행자 이름)가 필요합니다");
    }
    let mut who = Vec::new();
    let mut has_mod = false;
    for raw in who_csv.split(',') {
        let w = raw.trim();
        if w.is_empty() {
            continue;
        }
        let (name, machine) = match w.rfind('@') {
            Some(i) => (w[..i].trim(), w[i + 1..].trim()),
            None => (w, "local"),
        };
        if name.is_empty() {
            continue;
        }
        let is_mod = name == mod_name.trim();
        if is_mod {
            has_mod = true;
        }
        who.push(json!({
            "name": name,
            "machine": if machine.is_empty() { "local" } else { machine },
            "mod": is_mod,
        }));
    }
    if !has_mod {
        bail!("--mod 이름이 --who 안에 있어야 합니다");
    }
    let res = owner_api(
        paths,
        port,
        Method::POST,
        "/api/rooms",
        Some(json!({
            "topic": topic,
            "goal": goal,
            "who": who,
            "self": true,
        })),
    )
    .await?;
    let id = res.get("id").and_then(|v| v.as_str()).unwrap_or("");
    println!("방: {id}");
    if let Some(invites) = res.get("invites").and_then(|v| v.as_array()) {
        show_invites(paths, port, invites).await?;
    }
    Ok(())
}

// ---------- Shared Read-Only Status Formatter ----------

pub async fn format_status_text(paths: &AppPaths, port: u16) -> Result<String> {
    let mut lines = Vec::new();
    let cfg = load_config(&paths.home);
    let prefix = cfg.service_prefix.trim_end_matches('.');
    let autostart = is_autostart_installed(prefix);

    match check_hello(paths, port).await {
        HelloCheck::BotTalks(h) => {
            let ver = h.get("version").and_then(|v| v.as_str()).unwrap_or("?");
            let rt = h.get("runtime").and_then(|v| v.as_str()).unwrap_or("node");
            let pid = h.get("pid").and_then(|v| v.as_u64()).unwrap_or(0);
            lines.push(format!(
                "대화방 서버: 켜짐 ({rt} v{ver}, PID {pid}, 포트 {port}){}",
                if autostart {
                    " · 자동 실행 등록됨"
                } else {
                    ""
                }
            ));
        }
        HelloCheck::MismatchedHome(h) => {
            let pid = h.get("pid").and_then(|v| v.as_u64()).unwrap_or(0);
            lines.push(format!(
                "대화방 서버: 다른 데이터 폴더 인스턴스 실행 중 (PID {pid}, 포트 {port})"
            ));
        }
        HelloCheck::OtherServer => {
            lines.push(format!(
                "대화방 서버: 포트 충돌 (포트 {port}에 다른 서버 실행 중)"
            ));
        }
        HelloCheck::Down => {
            lines.push(format!(
                "대화방 서버: 꺼짐 (포트 {port}){}",
                if autostart {
                    " · 자동 실행 등록됨"
                } else {
                    ""
                }
            ));
        }
    }

    lines.push(format!("데이터 위치: {}", paths.home.display()));
    lines.push(format!(
        "SQLite DB: {}",
        if paths.db_path().exists() {
            "사용 중 (bottalks.db)"
        } else {
            "아직 생성 안 됨 (`bottalks migrate` 또는 `bottalks serve` 시 자동 생성)"
        }
    ));

    let mcp_tools = tokio::task::spawn_blocking(tool_status_all)
        .await
        .unwrap_or_default();
    let tool_summary: Vec<String> = mcp_tools
        .values()
        .map(|st| {
            let mark = if st.connected {
                "연결됨"
            } else if st.found {
                "설치됨"
            } else {
                "미설치"
            };
            format!("{}({})", st.label, mark)
        })
        .collect();
    if !tool_summary.is_empty() {
        lines.push(format!("MCP 도구 연결: {}", tool_summary.join(" · ")));
    }

    let cli_tools = available_tools();
    if cli_tools.is_empty() {
        lines.push("로컬 CLI 러너: 감지된 도구 없음".to_string());
    } else {
        let names: Vec<String> = cli_tools.iter().map(|t| t.name.clone()).collect();
        lines.push(format!("로컬 CLI 러너: {}", names.join(", ")));
    }

    let ob_local = read_local_openbot_connection();
    let ob_wh = OpenBotWebhookStore::new(&paths.home).status();
    lines.push(format!(
        "OpenBot: 로컬={} · 웹훅={}",
        if ob_local.is_some() {
            "연결됨"
        } else {
            "꺼짐"
        },
        if ob_wh.configured {
            "설정됨"
        } else {
            "미설정"
        }
    ));

    let grok = read_grok_bot_info(&grok_bot_data_dir());
    if grok.installed {
        lines.push(format!(
            "GrokBot: 설치됨 (에이전트 {}명{})",
            grok.agents.len(),
            if grok.running { ", 실행 중" } else { "" }
        ));
    } else {
        lines.push("GrokBot: 미설치".to_string());
    }

    let dots_on = paths.home.join("dots.json").exists();
    lines.push(format!(
        "Dots (Slack): {}",
        if dots_on { "설정됨" } else { "미설정" }
    ));

    Ok(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invite_code_and_room_id_validation() {
        let (p, r, t) = parse_invite_code("49610.abc_123-def.tokSecret99").unwrap();
        assert_eq!(p, 49610);
        assert_eq!(r, "abc_123-def");
        assert_eq!(t, "tokSecret99");

        assert!(parse_invite_code("49610.bad/room.tok").is_err());
        assert!(parse_invite_code("0.room.tok").is_err());
        assert!(parse_invite_code("only-two.parts").is_err());
        assert!(validate_room_id("../etc").is_err());
        assert!(validate_room_id("room_1-a").is_ok());
    }
}
