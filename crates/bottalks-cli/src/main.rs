use anyhow::{Result, bail};
use bottalks_cli::client::{
    HelloCheck, check_hello, cmd_call, cmd_desk, cmd_end, cmd_leave, cmd_pass, cmd_peers,
    cmd_reach, cmd_say, cmd_show, cmd_tell, cmd_wait, ensure_dir_700, ensure_server_up,
    format_status_text,
};
use bottalks_cli::mcp_stdio::{McpContext, run_stdio_mcp};
use bottalks_cli::service;
use bottalks_connectors::net_guard::test_webhook_http_enabled;
use bottalks_connectors::openbot::{
    OpenBotWebhookStore, read_local_openbot_connection, test_openbot_webhook,
};
use bottalks_core::auth::{AuthTokens, write_file_atomic_600};
use bottalks_core::config::{AppConfig, AppPaths, load_config, save_config};
use bottalks_core::migrate::migrate_home;
use bottalks_core::service::connect_or_disconnect_tool;
use bottalks_server::{ServerOptions, run_server};
use clap::{Parser, Subcommand};
use serde_json::json;
use std::fs;
use std::io::{self, IsTerminal, Write};
use std::path::PathBuf;
use std::time::{Duration, SystemTime};
use tracing_subscriber::EnvFilter;
use uuid::Uuid;

#[derive(Parser, Debug)]
#[command(
    name = "bottalks",
    version,
    about = "BotTalkS (봇톡스) — 단일 바이너리 Rust AI 에이전트 메신저"
)]
struct Cli {
    /// 데이터 폴더 경로 (기본: ~/.bottalks 또는 AGENTTALK_HOME)
    #[arg(long, global = true)]
    home: Option<PathBuf>,

    /// 서버 포트 (기본: 49610 또는 AGENTTALK_PORT)
    #[arg(long, global = true, value_parser = clap::value_parser!(u16).range(1..=65500))]
    port: Option<u16>,

    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// BotTalkS Rust 서버(Owner + Guest/MCP + 스케줄러 + 로컬 러너) 실행
    Serve {
        /// Guest/MCP 서버(PORT+20)를 띄우지 않음
        #[arg(long)]
        no_guest: bool,
        /// 내장 로컬 CLI/OpenBot 러너를 끔
        #[arg(long)]
        no_builtin_runners: bool,
        /// 업데이트가 새 버전이 켜지는지만 볼 때 사용. 이전 버전이 부르므로 이름을 바꾸지 않음
        #[arg(long, hide = true)]
        trial: bool,
    },
    /// 앱 안 업데이트의 뒷부분. 서버가 스스로 실행하며 직접 부르는 명령이 아님
    #[cfg(unix)]
    #[command(hide = true)]
    ApplyUpdate {
        #[arg(long)]
        exe: PathBuf,
        #[arg(long)]
        staged: PathBuf,
        #[arg(long)]
        to: bottalks_server::update::Version,
        #[arg(long)]
        no_guest: bool,
        #[arg(long)]
        no_builtin_runners: bool,
    },
    /// Stdio JSON-RPC 2.0 MCP 서버 실행 (Claude/Codex/Antigravity/Gemini/Cursor/Kimi/OpenBot용)
    Mcp,
    /// 실행 중인 서버·에이전트·MCP 도구·OpenBot·GrokBot·Dots 상태 확인
    Status,
    /// 서버를 확인(필요 시 실행)하고 브라우저로 개인 BotTalkS 열기
    Open,
    /// 기본 설정 생성 및 로그인 시 자동 실행 등록 (launchd / systemd / Windows Startup)
    Setup,
    /// 자동 실행 해제 (데이터·설정은 보존)
    Uninstall,
    /// 외부 AI 도구(claude/codex/antigravity/gemini/cursor/kimi) 또는 브리지 연결
    Connect { target: String },
    /// 외부 AI 도구 또는 브리지 연결 해제
    Disconnect { target: String },
    /// 기존 ~/.bottalks JSON 데이터를 백업 후 SQLite(bottalks.db)로 안전 변환 및 검증
    Migrate {
        /// 원본 데이터 폴더 (기본: --home 또는 ~/.bottalks)
        #[arg(long)]
        from: Option<PathBuf>,
        /// 출력 SQLite 파일 경로 (기본: <from>/bottalks.db)
        #[arg(long)]
        to: Option<PathBuf>,
        /// 실제 백업/변환 없이 대상 항목만 점검
        #[arg(long)]
        dry_run: bool,
    },
    /// OpenBot 서명 웹훅 설정 / 테스트 / 삭제
    #[command(name = "configure-openbot")]
    ConfigureOpenbot {
        /// 웹훅 URL, "test", 또는 "remove"
        action: String,
        /// 이벤트 타입 (기본: bottalks.message)
        #[arg(long)]
        event_type: Option<String>,
        /// 서명 비밀키 (권장: OPENBOT_WEBHOOK_SECRET 환경변수 또는 --secret-stdin 사용)
        #[arg(long)]
        secret: Option<String>,
        /// 표준 입력 첫 줄에서 서명 비밀키 읽기 (프롬프트 없이 파이프 입력용)
        #[arg(long)]
        secret_stdin: bool,
    },
    /// Ego Browser 기반 브라우저 에이전트 탭 설정 (`muse`, `dots-ego`, `duet-ego`)
    #[command(name = "configure-browser")]
    ConfigureBrowser {
        /// 서비스 이름 (`muse`, `dots-ego`, `duet-ego`)
        service: String,
        /// Ego Browser 작업 공간 번호 (양의 정수)
        space: u64,
        /// 페이지 라벨 (예: `p1`, `p2`)
        page: String,
    },

    // ---------- Participant CLI (invite code: <port>.<room>.<token>) ----------
    /// 참가자: 차례가 올 때까지 대기
    Wait {
        /// 초대코드 (<port>.<room>.<token>)
        code: String,
        #[arg(long)]
        once: bool,
    },
    /// 참가자: 발언 올리기 (글 생략 시 표준 입력 읽기)
    Say {
        /// 초대코드 (<port>.<room>.<token>)
        code: String,
        #[arg(long)]
        once: bool,
        /// 발언 내용 (생략 시 stdin)
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        text: Vec<String>,
    },
    /// 참가자: 차례 넘기기
    Pass {
        /// 초대코드 (<port>.<room>.<token>)
        code: String,
        #[arg(long)]
        once: bool,
    },
    /// 참가자: 방에서 나가기
    Leave {
        /// 초대코드 (<port>.<room>.<token>)
        code: String,
    },
    /// 참가자: 회의 목표 도달 선언 (진행자용)
    Reach {
        /// 초대코드 (<port>.<room>.<token>)
        code: String,
        #[arg(long)]
        once: bool,
    },

    // ---------- Plugin CLI Shortcuts (uses plugin.token via McpContext) ----------
    /// 플러그인: 대화방 목록 보기
    Rooms {
        #[arg(long)]
        archived: bool,
    },
    /// 플러그인: 새 대화방 열기 (`bottalks new <에이전트,에이전트> [첫 글]`)
    New {
        /// 부를 에이전트 이름들 (쉼표 구분)
        agents: String,
        #[arg(long)]
        title: Option<String>,
        #[arg(long = "as")]
        as_name: Option<String>,
        /// 첫 글 (선택)
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        message: Vec<String>,
    },
    /// 플러그인: 대화방에 발언 올리기 (`bottalks post <방> <글>`)
    Post {
        room: String,
        #[arg(long = "as")]
        as_name: Option<String>,
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        text: Vec<String>,
    },
    /// 플러그인: 대화방 글 읽기 (`bottalks read <방> [after] [wait_seconds]`)
    Read {
        room: String,
        #[arg(allow_hyphen_values = true)]
        after: Option<i64>,
        wait_seconds: Option<f64>,
        #[arg(long = "as")]
        as_name: Option<String>,
    },
    /// 플러그인: 기존 대화방에 참가
    Join {
        room: String,
        #[arg(long = "as")]
        as_name: Option<String>,
    },
    /// 플러그인: 대화방에서 나오기
    Out {
        room: String,
        #[arg(long = "as")]
        as_name: Option<String>,
    },

    // ---------- Owner CLI (uses owner.token) ----------
    /// 방 주인: 초대 가능한 에이전트 목록 보기
    Peers,
    /// 방 주인: 대화방 상태와 메시지 보기
    Show { room: String },
    /// 방 주인: 대화방에 지시/메시지 보내기
    Tell {
        room: String,
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        text: Vec<String>,
    },
    /// 방 주인: 대화방/회의 끝내기
    End { room: String },
    /// 방 주인: 대기 중인 초대장 받아오기
    Desk,
    /// 방 주인: 회의 모드(목표/진행자) 대화방 소집
    Call {
        #[arg(long)]
        topic: String,
        #[arg(long)]
        goal: String,
        #[arg(long = "mod")]
        mod_name: String,
        /// 참가자 목록 (쉼표 구분, 예: 이름,이름@pc)
        #[arg(long)]
        who: String,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let is_mcp = matches!(cli.command, Some(Commands::Mcp));

    // Always log to stderr so stdout stays strictly clean for JSON-RPC (mcp) and CLI pipes.
    let default_level = if is_mcp { "error" } else { "info" };
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(default_level)),
        )
        .with_target(false)
        .init();

    let paths = AppPaths::resolve(cli.home, cli.port);
    let port = paths.port;

    match cli.command.unwrap_or(Commands::Serve {
        no_guest: false,
        no_builtin_runners: false,
        trial: false,
    }) {
        Commands::Serve {
            no_guest,
            no_builtin_runners,
            trial,
        } => {
            run_server(ServerOptions {
                paths,
                port,
                start_guest_server: !no_guest,
                enable_builtin_runners: !no_builtin_runners,
                trial,
            })
            .await?;
        }
        #[cfg(unix)]
        Commands::ApplyUpdate {
            exe,
            staged,
            to,
            no_guest,
            no_builtin_runners,
        } => {
            use bottalks_server::update::{ApplyUpdate, apply_update};
            apply_update(ApplyUpdate {
                home: paths.home,
                port,
                exe,
                staged,
                version: to,
                no_guest,
                no_builtin_runners,
            })
            .await?;
        }
        Commands::Mcp => {
            run_stdio_mcp(paths, port).await?;
        }
        Commands::Status => {
            let text = format_status_text(&paths, port).await?;
            println!("{text}");
        }
        Commands::Open => {
            cmd_open(&paths, port).await?;
        }
        Commands::Setup => {
            cmd_setup(&paths, port).await?;
        }
        Commands::Uninstall => {
            let cfg = load_config(&paths.home);
            let prefix = cfg.service_prefix.trim_end_matches('.');
            let msg = service::uninstall_autostart(&paths.home, prefix)?;
            println!("{msg}");
        }
        Commands::Connect { target } => {
            cmd_connect(&paths, port, &target)?;
        }
        Commands::Disconnect { target } => {
            cmd_disconnect(&paths, port, &target)?;
        }
        Commands::Migrate { from, to, dry_run } => {
            let src = from.unwrap_or_else(|| paths.home.clone());
            let report = migrate_home(&src, to.as_deref(), dry_run)?;
            println!("=== BotTalkS 데이터 마이그레이션 검증 리포트 ===");
            println!(
                "모드: {}",
                if report.dry_run {
                    "드라이 런 (변경 없음)"
                } else {
                    "실행 완료"
                }
            );
            println!("원본 디렉터리: {}", report.source_dir);
            if let Some(ref b) = report.backup_dir {
                println!("백업 경로: {b}");
            }
            println!("SQLite DB: {}", report.target_db);
            println!(
                "대화방: 원본 {}개 → 변환 {}개 (메시지 원본 {}개 → 변환 {}개)",
                report.rooms_source,
                report.rooms_migrated,
                report.messages_source,
                report.messages_migrated
            );
            println!(
                "나와의 채팅 메모: 원본 {}개 → 변환 {}개 (초안 {}개 → {}개)",
                report.self_chat_notes_source,
                report.self_chat_notes_migrated,
                report.self_chat_drafts_source,
                report.self_chat_drafts_migrated
            );
            println!(
                "프로필 항목: 원본 {}개 → 변환 {}개",
                report.profiles_source, report.profiles_migrated
            );
            println!("미디어 파일: {}개", report.media_files);
            println!(
                "토큰/설정: config={} · owner={} · plugin={} · web={} · openbot={} · push={}",
                report.has_config,
                if report.has_owner_token {
                    "확인됨(비공개)"
                } else {
                    "없음"
                },
                if report.has_plugin_token {
                    "확인됨(비공개)"
                } else {
                    "없음"
                },
                report.has_web_config,
                report.has_openbot_config,
                report.has_push_config,
            );
            if !report.warnings.is_empty() {
                println!("주의/건너뛴 항목: {}", report.warnings.join("; "));
            }
            println!(
                "검증 결과: {}",
                if report.verified {
                    "통과 (원본 JSON 파일은 롤백용으로 보존됨)"
                } else {
                    "실패 — 백업 폴더를 확인해 주세요"
                }
            );
        }
        Commands::ConfigureOpenbot {
            action,
            event_type,
            secret,
            secret_stdin,
        } => {
            cmd_configure_openbot(&paths, &action, event_type, secret, secret_stdin).await?;
        }
        Commands::ConfigureBrowser {
            service: svc,
            space,
            page,
        } => {
            cmd_configure_browser(&paths, &svc, space, &page)?;
        }
        Commands::Wait { code, once } => cmd_wait(&code, once).await?,
        Commands::Say { code, once, text } => cmd_say(&code, &text, once).await?,
        Commands::Pass { code, once } => cmd_pass(&code, once).await?,
        Commands::Leave { code } => cmd_leave(&code).await?,
        Commands::Reach { code, once } => cmd_reach(&code, once).await?,
        Commands::Rooms { archived } => {
            let ctx = McpContext::new(paths, port).with_client_override("terminal");
            let out = ctx
                .call_tool("aigit_rooms", &json!({ "archived": archived }))
                .await?;
            println!("{out}");
        }
        Commands::New {
            agents,
            title,
            as_name,
            message,
        } => {
            let list: Vec<String> = agents
                .split(',')
                .map(|x| x.trim().to_string())
                .filter(|x| !x.is_empty())
                .collect();
            if list.is_empty() {
                bail!("bottalks new <에이전트,에이전트> [첫 글]");
            }
            let mut args = json!({ "agents": list });
            if let Some(t) = title {
                args["title"] = json!(t);
            }
            if let Some(a) = as_name {
                args["as"] = json!(a);
            }
            if !message.is_empty() {
                args["message"] = json!(message.join(" "));
            }
            let ctx = McpContext::new(paths, port).with_client_override("terminal");
            let out = ctx.call_tool("aigit_open", &args).await?;
            println!("{out}");
        }
        Commands::Post {
            room,
            as_name,
            text,
        } => {
            if text.is_empty() {
                bail!("bottalks post <방> <글>");
            }
            let mut args = json!({ "room": room, "text": text.join(" ") });
            if let Some(a) = as_name {
                args["as"] = json!(a);
            }
            let ctx = McpContext::new(paths, port).with_client_override("terminal");
            let out = ctx.call_tool("aigit_say", &args).await?;
            println!("{out}");
        }
        Commands::Read {
            room,
            after,
            wait_seconds,
            as_name,
        } => {
            let mut args = json!({ "room": room });
            if let Some(n) = after {
                args["after"] = json!(n);
            }
            if let Some(w) = wait_seconds {
                args["wait_seconds"] = json!(w);
            }
            if let Some(a) = as_name {
                args["as"] = json!(a);
            }
            let ctx = McpContext::new(paths, port).with_client_override("terminal");
            let out = ctx.call_tool("aigit_read", &args).await?;
            println!("{out}");
        }
        Commands::Join { room, as_name } => {
            let mut args = json!({ "room": room });
            if let Some(a) = as_name {
                args["as"] = json!(a);
            }
            let ctx = McpContext::new(paths, port).with_client_override("terminal");
            let out = ctx.call_tool("aigit_join", &args).await?;
            println!("{out}");
        }
        Commands::Out { room, as_name } => {
            let mut args = json!({ "room": room });
            if let Some(a) = as_name {
                args["as"] = json!(a);
            }
            let ctx = McpContext::new(paths, port).with_client_override("terminal");
            let out = ctx.call_tool("aigit_leave", &args).await?;
            println!("{out}");
        }
        Commands::Peers => cmd_peers(&paths, port).await?,
        Commands::Show { room } => cmd_show(&paths, port, &room).await?,
        Commands::Tell { room, text } => cmd_tell(&paths, port, &room, &text).await?,
        Commands::End { room } => cmd_end(&paths, port, &room).await?,
        Commands::Desk => cmd_desk(&paths, port).await?,
        Commands::Call {
            topic,
            goal,
            mod_name,
            who,
        } => cmd_call(&paths, port, &topic, &goal, &mod_name, &who).await?,
    }
    Ok(())
}

async fn cmd_open(paths: &AppPaths, port: u16) -> Result<()> {
    ensure_server_up(paths, port).await?;
    ensure_dir_700(&paths.home)?;
    cleanup_stale_open_stubs(&paths.home);
    let tokens = AuthTokens::load_or_create(&paths.home)?;
    let url = format!(
        "http://127.0.0.1:{port}/#{}",
        tokens.owner_secret().expose()
    );
    // Write a 0600 local redirect stub so `owner.token` never appears in process argv (`ps`).
    let stub = paths
        .home
        .join(format!(".open-redirect-{}.html", Uuid::new_v4()));
    let html = format!(
        "<!doctype html><meta charset=\"utf-8\"><meta name=\"referrer\" content=\"no-referrer\"><meta http-equiv=\"refresh\" content=\"0;url={url}\"><title>BotTalkS</title>"
    );
    write_file_atomic_600(&stub, html.as_bytes())?;
    service::open_local_html_file(&stub)?;
    println!("브라우저에서 BotTalkS를 열었습니다 (http://127.0.0.1:{port}/).");
    Ok(())
}

fn cleanup_stale_open_stubs(home: &std::path::Path) {
    let Ok(entries) = fs::read_dir(home) else {
        return;
    };
    let cutoff = SystemTime::now()
        .checked_sub(Duration::from_secs(60))
        .unwrap_or(SystemTime::UNIX_EPOCH);
    for entry in entries.flatten() {
        let name = entry.file_name();
        let s = name.to_string_lossy();
        if s.starts_with(".open-redirect-")
            && s.ends_with(".html")
            && let Ok(meta) = entry.metadata()
            && meta.modified().is_ok_and(|m| m < cutoff)
        {
            let _ = fs::remove_file(entry.path());
        }
    }
}

async fn cmd_setup(paths: &AppPaths, port: u16) -> Result<()> {
    match check_hello(paths, port).await {
        HelloCheck::MismatchedHome(_) => {
            bail!(
                "포트 {port}에 다른 데이터 폴더(--home)의 BotTalkS 서버가 이미 떠 있습니다. 다른 --port를 지정해 주세요."
            );
        }
        HelloCheck::OtherServer => {
            bail!("포트 {port}에 다른 서버가 이미 떠 있습니다. 다른 --port를 지정해 주세요.");
        }
        HelloCheck::BotTalks(_) | HelloCheck::Down => {}
    }

    ensure_dir_700(&paths.home)?;
    if !paths.config_path().exists() {
        save_config(&paths.home, &AppConfig::default())?;
    }
    let cfg = load_config(&paths.home);
    let prefix = cfg.service_prefix.trim_end_matches('.');
    let msg = service::install_autostart(paths, port, prefix).map_err(|e| {
        anyhow::anyhow!(
            "자동 실행 등록 실패: {e}\n헤드리스 서버/컨테이너 환경이라면 `bottalks serve --port {port}`로 직접 실행해 주세요."
        )
    })?;
    println!("{msg}");
    for _ in 0..150 {
        if matches!(check_hello(paths, port).await, HelloCheck::BotTalks(_)) {
            println!("대화방 서버 응답 확인 완료 (http://127.0.0.1:{port}/).");
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    bail!(
        "자동 실행은 등록되었으나 15초 내에 대화방 서버 응답을 확인하지 못했습니다. `bottalks status` 또는 `bottalks serve --port {port}`로 확인해 주세요."
    )
}

fn cmd_connect(paths: &AppPaths, port: u16, target: &str) -> Result<()> {
    let t = target.trim().to_ascii_lowercase();
    if matches!(
        t.as_str(),
        "claude"
            | "claude-desktop"
            | "codex"
            | "antigravity"
            | "gemini"
            | "cursor"
            | "kimi"
            | "opencode"
            | "hermes"
    ) {
        let msg = connect_or_disconnect_tool(&t, paths, port, true)?;
        println!("{msg}");
        return Ok(());
    }
    match t.as_str() {
        "openbot" => {
            if read_local_openbot_connection().is_some() {
                println!(
                    "OpenBot 로컬 연결이 활성화되어 있습니다. 원격 웹훅은 `bottalks configure-openbot <URL>`로 설정할 수 있습니다."
                );
                Ok(())
            } else {
                bail!(
                    "OpenBot 로컬 연결이 꺼져 있습니다. OpenBot 앱에서 Local scripts를 켜거나 `bottalks configure-openbot <URL>`로 웹훅을 설정해 주세요."
                );
            }
        }
        "dots" => {
            if paths.home.join("dots.json").exists() {
                println!("Dots(Slack) 설정이 확인되었습니다.");
                Ok(())
            } else {
                bail!(
                    "Dots 설정이 아직 없습니다. 웹 UI 설정 › 에이전트 › Dots에서 Slack 토큰을 넣고 DM을 먼저 선택해 주세요 (`bottalks open`)."
                );
            }
        }
        "pickle" => {
            if paths.home.join("pickle-session.json").exists() {
                println!("피클 세션이 확인되었습니다.");
                Ok(())
            } else {
                bail!(
                    "피클 로그인이 먼저 필요합니다. 웹 UI 설정 › 에이전트 › 피클에서 로그인해 주세요."
                );
            }
        }
        "muse" | "dots-ego" | "duet-ego" => {
            let file = paths.home.join(format!("{t}-ego.json"));
            if file.exists() {
                println!(
                    "{t} Ego Browser 탭 설정이 확인되었습니다 ({}).",
                    file.display()
                );
                Ok(())
            } else {
                bail!(
                    "{t} 탭 설정이 없습니다. `bottalks configure-browser {t} <spaceId> <page>` 또는 웹 UI에서 먼저 지정해 주세요."
                );
            }
        }
        "aside" => {
            println!("Aside: Aside 브리지를 실행하면 자동으로 연결됩니다.");
            Ok(())
        }
        _ => bail!(
            "알 수 없는 연결 대상 '{target}'. 지원 대상: claude, claude-desktop, codex, antigravity, gemini, cursor, kimi, opencode, hermes, openbot, dots, pickle, muse, aside, dots-ego, duet-ego"
        ),
    }
}

fn cmd_disconnect(paths: &AppPaths, port: u16, target: &str) -> Result<()> {
    let t = target.trim().to_ascii_lowercase();
    if matches!(
        t.as_str(),
        "claude"
            | "claude-desktop"
            | "codex"
            | "antigravity"
            | "gemini"
            | "cursor"
            | "kimi"
            | "opencode"
            | "hermes"
    ) {
        let msg = connect_or_disconnect_tool(&t, paths, port, false)?;
        println!("{msg}");
        return Ok(());
    }
    match t.as_str() {
        "openbot" => {
            println!(
                "원격 OpenBot 웹훅을 지우려면 `bottalks configure-openbot remove`를 실행하고, 로컬 연결은 OpenBot 앱의 Local scripts에서 꺼 주세요."
            );
            Ok(())
        }
        // Preserve credential/session files on CLI bridge disconnect (matches setup.mjs behavior).
        "dots" | "pickle" | "muse" | "dots-ego" | "duet-ego" | "aside" => {
            println!(
                "{t}: 실행 중인 브리지 프로세스를 종료하면 연결이 해제됩니다. 저장된 로그인·탭 설정은 보존됩니다(완전 삭제는 웹 UI 설정에서 해제)."
            );
            Ok(())
        }
        _ => bail!(
            "알 수 없는 연결 해제 대상 '{target}'. 지원 대상: claude, claude-desktop, codex, antigravity, gemini, cursor, kimi, opencode, hermes, openbot, dots, pickle, muse, aside, dots-ego, duet-ego"
        ),
    }
}

fn cmd_configure_browser(paths: &AppPaths, svc: &str, space_id: u64, page: &str) -> Result<()> {
    let svc_clean = svc.trim().to_ascii_lowercase();
    if !matches!(svc_clean.as_str(), "muse" | "dots-ego" | "duet-ego") {
        bail!("지원하는 브라우저 에이전트: muse, dots-ego, duet-ego");
    }
    if space_id == 0 {
        bail!("space-id는 1 이상의 양의 정수여야 합니다");
    }
    let page_clean = page.trim();
    let valid_page = page_clean.starts_with('p')
        && page_clean.len() >= 2
        && page_clean.as_bytes()[1].is_ascii_digit()
        && page_clean.as_bytes()[1] != b'0'
        && page_clean[1..].bytes().all(|b| b.is_ascii_digit());
    if !valid_page {
        bail!("page 라벨은 p1, p2 같은 형식이어야 합니다: {page}");
    }
    ensure_dir_700(&paths.home)?;
    let dest = paths.home.join(format!("{svc_clean}-ego.json"));
    let body = format!(
        "{}\n",
        serde_json::to_string(&json!({
            "spaceId": space_id,
            "page": page_clean,
            "resumeKeptTab": true,
        }))?
    );
    write_file_atomic_600(&dest, body.as_bytes())?;
    println!(
        "{svc_clean}: Ego Browser 탭 설정을 저장했습니다 (space={space_id}, page={page_clean})."
    );
    Ok(())
}

#[cfg(unix)]
struct TermEchoGuard {
    fd: i32,
    orig: libc::termios,
}

#[cfg(unix)]
impl TermEchoGuard {
    fn disable_echo() -> Option<Self> {
        use std::os::unix::io::AsRawFd;
        let fd = io::stdin().as_raw_fd();
        let mut orig: libc::termios = unsafe { std::mem::zeroed() };
        // SAFETY: `tcgetattr` populates `orig` for a valid stdin TTY descriptor.
        if unsafe { libc::tcgetattr(fd, &mut orig) } != 0 {
            return None;
        }
        let mut noecho = orig;
        noecho.c_lflag &= !libc::ECHO;
        if unsafe { libc::tcsetattr(fd, libc::TCSANOW, &noecho) } != 0 {
            return None;
        }
        Some(Self { fd, orig })
    }
}

#[cfg(unix)]
impl Drop for TermEchoGuard {
    fn drop(&mut self) {
        // SAFETY: restores the saved terminal attributes on the same descriptor.
        unsafe {
            let _ = libc::tcsetattr(self.fd, libc::TCSANOW, &self.orig);
        }
    }
}

async fn cmd_configure_openbot(
    paths: &AppPaths,
    action: &str,
    event_type: Option<String>,
    secret_arg: Option<String>,
    secret_stdin: bool,
) -> Result<()> {
    let store = OpenBotWebhookStore::new(&paths.home);
    let allow_test = test_webhook_http_enabled();
    if action == "remove" {
        store.clear();
        println!("OpenBot 웹훅 설정을 지웠습니다.");
        return Ok(());
    }
    if action == "test" {
        let Some(cfg) = store.read() else {
            bail!("저장된 OpenBot 웹훅 설정이 없습니다. 먼저 웹훅 주소와 비밀키를 설정해 주세요.");
        };
        let res = test_openbot_webhook(&cfg, allow_test).await;
        if !res.ok {
            bail!("{}", res.message);
        }
        println!("{} (HTTP {}, {})", res.message, res.status, res.delivery_id);
        return Ok(());
    }

    let existing = store.read();
    let mut secret = if secret_stdin {
        let mut line = String::new();
        io::stdin().read_line(&mut line)?;
        line.trim().to_string()
    } else {
        secret_arg
            .or_else(|| std::env::var("OPENBOT_WEBHOOK_SECRET").ok())
            .unwrap_or_default()
    };

    if secret.is_empty() && !secret_stdin {
        if io::stdin().is_terminal() {
            let prompt = if existing.is_some() {
                "OpenBot Webhook Signing secret (비우면 기존 비밀키 유지): "
            } else {
                "OpenBot Webhook Signing secret: "
            };
            print!("{prompt}");
            io::stdout().flush()?;
            #[cfg(unix)]
            let _echo_guard = TermEchoGuard::disable_echo();
            let mut line = String::new();
            io::stdin().read_line(&mut line)?;
            #[cfg(unix)]
            {
                drop(_echo_guard);
                println!();
            }
            secret = line.trim().to_string();
        } else if existing.is_none() {
            bail!(
                "비대화형 환경에서는 OPENBOT_WEBHOOK_SECRET 환경변수 또는 --secret-stdin으로 서명 비밀키를 전달해 주세요."
            );
        }
    }

    let st = store
        .save(
            action,
            if secret.is_empty() {
                None
            } else {
                Some(secret.as_str())
            },
            event_type.as_deref(),
            allow_test,
        )
        .map_err(|e| anyhow::anyhow!(e))?;
    println!(
        "OpenBot 웹훅을 저장했습니다: {} ({})",
        st.url.as_deref().unwrap_or("-"),
        st.event_type
    );
    Ok(())
}
