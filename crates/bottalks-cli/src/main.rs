mod service;

use anyhow::{Result, bail};
use bottalks_agents::cli_runner::available_tools;
use bottalks_connectors::grok_bot::{grok_bot_data_dir, read_grok_bot_info};
use bottalks_connectors::net_guard::test_webhook_http_enabled;
use bottalks_connectors::openbot::{
    OpenBotWebhookStore, read_local_openbot_connection, test_openbot_webhook,
};
use bottalks_core::auth::AuthTokens;
use bottalks_core::config::{AppPaths, load_config};
use bottalks_core::migrate::migrate_home;
use bottalks_server::{ServerOptions, run_server};
use clap::{Parser, Subcommand};
use std::io::{self, Write};
use std::path::PathBuf;
use std::time::Duration;
use tracing_subscriber::EnvFilter;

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
    #[arg(long, global = true)]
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
    },
    /// 실행 중인 서버·에이전트·도구·OpenBot·GrokBot 상태 확인
    Status,
    /// 브라우저로 개인 BotTalkS 열기
    Open,
    /// 로그인 시 자동 실행 등록 (launchd / systemd)
    Setup,
    /// 자동 실행 해제 (데이터·설정은 보존)
    Uninstall,
    /// 도구/에이전트 연결
    Connect { target: String },
    /// 도구/에이전트 연결 해제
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
        /// 서명 비밀키 (미지정 시 OPENBOT_WEBHOOK_SECRET 환경변수 또는 프롬프트 사용)
        #[arg(long)]
        secret: Option<String>,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_target(false)
        .init();

    let cli = Cli::parse();
    let paths = AppPaths::resolve(cli.home, cli.port);
    let port = paths.port;

    match cli.command.unwrap_or(Commands::Serve {
        no_guest: false,
        no_builtin_runners: false,
    }) {
        Commands::Serve {
            no_guest,
            no_builtin_runners,
        } => {
            run_server(ServerOptions {
                paths,
                port,
                start_guest_server: !no_guest,
                enable_builtin_runners: !no_builtin_runners,
            })
            .await?;
        }
        Commands::Status => {
            cmd_status(&paths, port).await?;
        }
        Commands::Open => {
            cmd_open(&paths, port).await?;
        }
        Commands::Setup => {
            let cfg = load_config(&paths.home);
            let prefix = cfg.service_prefix.trim_end_matches('.');
            let msg = service::install_autostart(&paths, port, prefix)?;
            println!("{msg}");
        }
        Commands::Uninstall => {
            let cfg = load_config(&paths.home);
            let prefix = cfg.service_prefix.trim_end_matches('.');
            let msg = service::uninstall_autostart(&paths.home, prefix)?;
            println!("{msg}");
        }
        Commands::Connect { target } => {
            println!(
                "연결 대상 '{target}': 내장 CLI(claude/codex/gemini) 및 OpenBot Local scripts는 `bottalks serve`에서 자동 감지됩니다. 웹 연결·GrokBot·OpenBot 웹훅은 웹 UI 설정 패널 또는 `bottalks configure-openbot`으로 설정해 주세요."
            );
        }
        Commands::Disconnect { target } => {
            println!(
                "연결 해제 대상 '{target}': 웹 연결·웹훅 설정은 웹 UI 설정 패널 또는 `bottalks configure-openbot remove`로 해제할 수 있습니다."
            );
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
                if report.has_owner_token { "확인됨(비공개)" } else { "없음" },
                if report.has_plugin_token { "확인됨(비공개)" } else { "없음" },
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
        } => {
            cmd_configure_openbot(&paths, &action, event_type, secret).await?;
        }
    }
    Ok(())
}

async fn cmd_status(paths: &AppPaths, port: u16) -> Result<()> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(2))
        .build()?;
    let url = format!("http://127.0.0.1:{port}/api/hello");
    let hello = match client.get(&url).send().await {
        Ok(resp) if resp.status().is_success() => {
            resp.json::<serde_json::Value>().await.ok()
        }
        _ => None,
    };

    let cfg = load_config(&paths.home);
    let prefix = cfg.service_prefix.trim_end_matches('.');
    let autostart = service::is_autostart_installed(prefix);

    match hello {
        Some(h) if h.get("app").and_then(|v| v.as_str()) == Some("agenttalk") => {
            let ver = h.get("version").and_then(|v| v.as_str()).unwrap_or("?");
            let rt = h.get("runtime").and_then(|v| v.as_str()).unwrap_or("node");
            let pid = h.get("pid").and_then(|v| v.as_u64()).unwrap_or(0);
            println!(
                "대화방 서버: 켜짐 ({rt} v{ver}, PID {pid}, 포트 {port}){}",
                if autostart { " · 자동 실행 등록됨" } else { "" }
            );
        }
        _ => {
            println!(
                "대화방 서버: 꺼짐 (포트 {port}){}",
                if autostart { " · 자동 실행 등록됨" } else { "" }
            );
        }
    }

    println!("데이터 위치: {}", paths.home.display());
    println!(
        "SQLite DB: {}",
        if paths.db_path().exists() {
            "사용 중 (bottalks.db)"
        } else {
            "아직 생성 안 됨 (`bottalks migrate` 또는 `bottalks serve` 시 자동 생성)"
        }
    );

    let tools = available_tools();
    if tools.is_empty() {
        println!("로컬 CLI 도구: 감지된 도구 없음");
    } else {
        let names: Vec<String> = tools.iter().map(|t| t.name.clone()).collect();
        println!("로컬 CLI 도구: {}", names.join(", "));
    }

    let ob_local = read_local_openbot_connection();
    let ob_wh = OpenBotWebhookStore::new(&paths.home).status();
    println!(
        "OpenBot: 로컬={} · 웹훅={}",
        if ob_local.is_some() { "연결됨" } else { "꺼짐" },
        if ob_wh.configured { "설정됨" } else { "미설정" }
    );

    let grok = read_grok_bot_info(&grok_bot_data_dir());
    if grok.installed {
        println!("GrokBot: 설치됨 (에이전트 {}명)", grok.agents.len());
    } else {
        println!("GrokBot: 미설치");
    }
    Ok(())
}

async fn cmd_open(paths: &AppPaths, port: u16) -> Result<()> {
    let tokens = AuthTokens::load_or_create(&paths.home)?;
    let url = format!(
        "http://127.0.0.1:{port}/#{}",
        tokens.owner_secret().expose()
    );
    service::open_browser(&url)?;
    println!("브라우저에서 BotTalkS를 열었습니다 (http://127.0.0.1:{port}/).");
    Ok(())
}

async fn cmd_configure_openbot(
    paths: &AppPaths,
    action: &str,
    event_type: Option<String>,
    secret_arg: Option<String>,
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
        println!(
            "{} (HTTP {}, {})",
            res.message,
            res.status,
            res.delivery_id
        );
        return Ok(());
    }

    let existing = store.read();
    let mut secret = secret_arg
        .or_else(|| std::env::var("OPENBOT_WEBHOOK_SECRET").ok())
        .unwrap_or_default();
    if secret.is_empty() {
        let prompt = if existing.is_some() {
            "OpenBot Webhook Signing secret (비우면 기존 비밀키 유지): "
        } else {
            "OpenBot Webhook Signing secret: "
        };
        print!("{prompt}");
        io::stdout().flush()?;
        let mut line = String::new();
        io::stdin().read_line(&mut line)?;
        secret = line.trim().to_string();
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
