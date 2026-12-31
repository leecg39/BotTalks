use bottalks_core::auth::write_file_atomic_600;
use bottalks_core::config::{AppConfig, MachineConfig, load_config, save_config};
use bottalks_core::models::now_ms;
use qrcode::{EcLevel, QrCode, render::svg};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::process::Stdio;
use std::sync::OnceLock;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use url::Url;

const FUNNEL_PORT: u16 = 443;
const OLD_FUNNEL_PORT: u16 = 8443;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServedState {
    pub url: String,
    pub host: String,
    pub at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TailscalePeer {
    pub name: String,
    pub dns: String,
    pub os: String,
    pub online: bool,
    pub added: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TailscaleSelf {
    pub name: Option<String>,
    pub dns: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TailscaleServeInfo {
    pub on: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    pub https: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TailscaleStatus {
    pub installed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub running: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub self_info: Option<TailscaleSelf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub serve: Option<TailscaleServeInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub peers: Option<Vec<TailscalePeer>>,
}

impl TailscaleStatus {
    pub fn to_json_value(&self) -> Value {
        if !self.installed {
            return serde_json::json!({ "installed": false });
        }
        if let Some(err) = &self.error {
            return serde_json::json!({
                "installed": true,
                "running": false,
                "error": err,
            });
        }
        serde_json::json!({
            "installed": true,
            "running": self.running.unwrap_or(false),
            "state": self.state,
            "self": self.self_info,
            "serve": self.serve,
            "peers": self.peers.clone().unwrap_or_default(),
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FunnelState {
    pub available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

struct RunOut {
    code: i32,
    out: String,
    err: String,
}

fn enable_url_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)To enable,\s*visit:\s*(https://\S+)").unwrap())
}

fn access_denied_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)Access denied|serve config denied|Write access requires|requires membership in the admin group|--operator=").unwrap()
    })
}

fn operator_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"--operator=([A-Za-z0-9._-]+)").unwrap())
}

fn dns_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"^(?:[A-Za-z0-9][A-Za-z0-9._-]*@)?[A-Za-z0-9][A-Za-z0-9.-]*$").unwrap()
    })
}

#[cfg(unix)]
async fn terminate_process_group(child: &mut tokio::process::Child) {
    if let Some(pid) = child.id() {
        let pgid = -(pid as libc::pid_t);
        // SAFETY: terminates only the detached child's own process group before reaping `child.wait()`.
        unsafe {
            libc::kill(pgid, libc::SIGTERM);
        }
        if tokio::time::timeout(Duration::from_millis(800), child.wait())
            .await
            .is_ok()
        {
            return;
        }
        unsafe {
            libc::kill(pgid, libc::SIGKILL);
        }
    }
    let _ = child.kill().await;
    let _ = child.wait().await;
}

#[cfg(not(unix))]
async fn terminate_process_group(child: &mut tokio::process::Child) {
    let _ = child.kill().await;
    let _ = child.wait().await;
}

async fn run_cmd(cmd_bin: &str, args: &[String], timeout_ms: u64, stop_on_enable: bool) -> RunOut {
    let mut cmd = Command::new(cmd_bin);
    cmd.args(args)
        .env("TAILSCALE_BE_CLI", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    {
        cmd.process_group(0);
    }

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            return RunOut {
                code: -1,
                out: String::new(),
                err: e.to_string(),
            };
        }
    };
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let (tx_stop, mut rx_stop) = tokio::sync::mpsc::channel::<()>(2);

    let tx1 = tx_stop.clone();
    let out_task = tokio::spawn(async move {
        let mut acc = String::new();
        if let Some(s) = stdout {
            let mut reader = BufReader::new(s);
            let mut line = String::new();
            while let Ok(n) = reader.read_line(&mut line).await {
                if n == 0 {
                    break;
                }
                acc.push_str(&line);
                if stop_on_enable && enable_url_re().is_match(&acc) {
                    let _ = tx1.try_send(());
                }
                line.clear();
            }
        }
        acc
    });

    let err_task = tokio::spawn(async move {
        let mut acc = String::new();
        if let Some(s) = stderr {
            let mut reader = BufReader::new(s);
            let mut line = String::new();
            while let Ok(n) = reader.read_line(&mut line).await {
                if n == 0 {
                    break;
                }
                acc.push_str(&line);
                if stop_on_enable && enable_url_re().is_match(&acc) {
                    let _ = tx_stop.try_send(());
                }
                line.clear();
            }
        }
        acc
    });

    let deadline = tokio::time::sleep(Duration::from_millis(timeout_ms));
    tokio::pin!(deadline);

    let code = tokio::select! {
        status = child.wait() => {
            match status {
                Ok(s) => s.code().unwrap_or(-1),
                Err(_) => -1,
            }
        }
        _ = rx_stop.recv(), if stop_on_enable => {
            tokio::time::sleep(Duration::from_millis(150)).await;
            terminate_process_group(&mut child).await;
            -2
        }
        _ = &mut deadline => {
            terminate_process_group(&mut child).await;
            -1
        }
    };

    let out = out_task.await.unwrap_or_default();
    let mut err = err_task.await.unwrap_or_default();
    if code == -1 && err.is_empty() {
        err = "시간 초과".to_string();
    }
    RunOut { code, out, err }
}

static CLI_CACHE: OnceLock<String> = OnceLock::new();

pub async fn cli() -> Option<String> {
    if let Ok(over) = std::env::var("TAILSCALE_CLI")
        && !over.trim().is_empty()
    {
        return Some(over);
    }
    if let Some(found) = CLI_CACHE.get() {
        return Some(found.clone());
    }
    let candidates: Vec<&str> = if cfg!(target_os = "macos") {
        vec![
            "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
            "/usr/local/bin/tailscale",
            "/opt/homebrew/bin/tailscale",
            "tailscale",
        ]
    } else if cfg!(target_os = "windows") {
        vec![r"C:\Program Files\Tailscale\tailscale.exe", "tailscale"]
    } else {
        vec![
            "/usr/bin/tailscale",
            "/usr/sbin/tailscale",
            "/usr/local/bin/tailscale",
            "tailscale",
        ]
    };
    for c in candidates {
        if c != "tailscale" && !Path::new(c).exists() {
            continue;
        }
        let r = run_cmd(c, &["version".to_string()], 5000, false).await;
        if r.code == 0 {
            let bin = c.to_string();
            let _ = CLI_CACHE.set(bin.clone());
            return Some(bin);
        }
    }
    None
}

async fn ts(args: &[&str], timeout_ms: u64, stop_on_enable: bool) -> RunOut {
    let Some(bin) = cli().await else {
        return RunOut {
            code: -1,
            out: String::new(),
            err: "Tailscale이 설치되어 있지 않습니다".to_string(),
        };
    };
    let list: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    run_cmd(&bin, &list, timeout_ms, stop_on_enable).await
}

pub fn served(home: &Path) -> Option<ServedState> {
    let raw = fs::read_to_string(home.join("tailscale.json")).ok()?;
    serde_json::from_str(&raw).ok()
}

pub fn format_tailscale_permission_error(
    raw: &str,
    fallback_prefix: &str,
    enable_url: &str,
) -> String {
    let text = raw.trim();
    if access_denied_re().is_match(text) {
        let user = operator_re()
            .captures(text)
            .and_then(|c| c.get(1))
            .map(|m| m.as_str().to_string())
            .or_else(|| std::env::var("USER").ok())
            .or_else(|| std::env::var("USERNAME").ok())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                if cfg!(windows) {
                    "%USERNAME%".to_string()
                } else {
                    "$USER".to_string()
                }
            });
        let mut msg = if cfg!(windows) {
            format!(
                "Tailscale 권한이 필요합니다. 관리자 PowerShell에서 `tailscale set --operator={user}`를 한 번 실행한 뒤 다시 시도해 주세요."
            )
        } else {
            format!(
                "Tailscale 권한이 필요합니다. 관리자(admin) 계정 터미널에서 `sudo tailscale set --operator={user}`를 한 번 실행한 뒤 다시 시도해 주세요."
            )
        };
        if !enable_url.is_empty() {
            msg.push_str(&format!(
                "\n\n또한 Tailnet에서 Serve/HTTPS가 꺼져 있습니다. 아래 링크에서 활성화해 주세요:\n{enable_url}"
            ));
        }
        return msg;
    }
    let found_url = enable_url_re()
        .captures(text)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str())
        .unwrap_or(enable_url);
    if !found_url.is_empty() {
        return format!(
            "Tailnet에서 Tailscale 기능이 꺼져 있습니다. 아래 링크를 브라우저에서 열어 활성화한 뒤 다시 시도해 주세요:\n{found_url}"
        );
    }
    let clipped: String = text.chars().take(300).collect();
    format!("{fallback_prefix}: {clipped}")
}

pub async fn status(home: &Path, cfg: &AppConfig) -> TailscaleStatus {
    if cli().await.is_none() {
        return TailscaleStatus {
            installed: false,
            running: None,
            state: None,
            error: None,
            self_info: None,
            serve: None,
            peers: None,
        };
    }
    let r = ts(&["status", "--json"], 8000, false).await;
    let Ok(j) = serde_json::from_str::<Value>(&r.out) else {
        return TailscaleStatus {
            installed: true,
            running: Some(false),
            state: None,
            error: Some(r.err.trim().chars().take(200).collect()),
            self_info: None,
            serve: None,
            peers: None,
        };
    };

    let host_of = |p: &Value| {
        p.get("DNSName")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim_end_matches('.')
            .to_string()
    };

    let mut mine: HashSet<String> = HashSet::new();
    for m in &cfg.machines {
        if let Some(ssh) = &m.ssh {
            mine.insert(ssh.clone());
            if let Some(stripped) = ssh.split('@').next_back() {
                mine.insert(stripped.to_string());
            }
            if dns_re().is_match(ssh) {
                let g = run_cmd(
                    "ssh",
                    &["-G".to_string(), "--".to_string(), ssh.clone()],
                    4000,
                    false,
                )
                .await;
                for line in g.out.lines() {
                    if let Some(h) = line.strip_prefix("hostname ") {
                        mine.insert(h.trim().to_string());
                    }
                }
            }
        }
    }

    let mut peers = Vec::new();
    if let Some(obj) = j.get("Peer").and_then(|v| v.as_object()) {
        for p in obj.values() {
            let os = p.get("OS").and_then(|v| v.as_str()).unwrap_or("");
            if !matches!(os, "macOS" | "linux" | "windows") {
                continue;
            }
            let dns = host_of(p);
            let name = p
                .get("HostName")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let online = p.get("Online").and_then(|v| v.as_bool()).unwrap_or(false);
            let ip_added = p
                .get("TailscaleIPs")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str())
                        .any(|ip| mine.contains(ip))
                })
                .unwrap_or(false);
            let added = mine.contains(&dns) || mine.contains(&name) || ip_added;
            peers.push(TailscalePeer {
                name,
                dns,
                os: os.to_string(),
                online,
                added,
            });
        }
    }

    let sv = served(home);
    let serve = match sv {
        Some(s) => TailscaleServeInfo {
            on: true,
            https: s.url.starts_with("https://"),
            url: Some(s.url),
        },
        None => TailscaleServeInfo {
            on: false,
            url: None,
            https: false,
        },
    };

    let self_obj = j.get("Self").cloned().unwrap_or(Value::Null);
    let backend_state = j
        .get("BackendState")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    TailscaleStatus {
        installed: true,
        running: Some(backend_state.as_deref() == Some("Running")),
        state: backend_state,
        error: None,
        self_info: Some(TailscaleSelf {
            name: self_obj
                .get("HostName")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string()),
            dns: host_of(&self_obj),
        }),
        serve: Some(serve),
        peers: Some(peers),
    }
}

pub async fn serve_on(home: &Path, port: u16, cfg: &AppConfig) -> Result<String, String> {
    let st = status(home, cfg).await;
    if !st.installed {
        return Err("Tailscale이 설치되어 있지 않습니다".to_string());
    }
    if st.running != Some(true) {
        return Err("Tailscale이 꺼져 있습니다. Tailscale 앱에서 먼저 연결해 주세요".to_string());
    }
    let self_dns = st
        .self_info
        .as_ref()
        .map(|s| s.dns.clone())
        .unwrap_or_default();
    let https_port = port;
    let http_port = port + 10;
    let target = format!("http://127.0.0.1:{port}");
    let https_flag = format!("--https={https_port}");

    let r = ts(&["serve", "--bg", &https_flag, &target], 30_000, true).await;
    let url = if r.code == 0 {
        format!("https://{self_dns}:{https_port}/")
    } else {
        let first_raw = format!("{}\n{}", r.err, r.out).trim().to_string();
        if access_denied_re().is_match(&first_raw) {
            return Err(format_tailscale_permission_error(
                &first_raw,
                "Tailscale serve를 켜지 못했습니다",
                "",
            ));
        }
        let enable_url = enable_url_re()
            .captures(&first_raw)
            .and_then(|c| c.get(1))
            .map(|m| m.as_str().to_string())
            .unwrap_or_default();
        let http_flag = format!("--http={http_port}");
        let r2 = ts(&["serve", "--bg", &http_flag, &target], 30_000, true).await;
        if r2.code != 0 {
            let second_raw = format!("{}\n{}", r2.err, r2.out).trim().to_string();
            let raw = if second_raw.is_empty() {
                first_raw
            } else {
                second_raw
            };
            return Err(format_tailscale_permission_error(
                &raw,
                "Tailscale serve를 켜지 못했습니다",
                &enable_url,
            ));
        }
        format!("http://{self_dns}:{http_port}/")
    };

    let host = Url::parse(&url)
        .ok()
        .and_then(|u| {
            u.host_str().map(|h| match u.port() {
                Some(p) => format!("{h}:{p}"),
                None => h.to_string(),
            })
        })
        .unwrap_or_default();
    let state = ServedState {
        url: url.clone(),
        host,
        at: now_ms(),
    };
    let bytes = serde_json::to_vec(&state).map_err(|e| e.to_string())?;
    write_file_atomic_600(&home.join("tailscale.json"), &bytes).map_err(|e| e.to_string())?;
    Ok(url)
}

pub async fn serve_off(home: &Path, port: u16) -> bool {
    let had = served(home).is_some();
    let https_flag = format!("--https={port}");
    let http_flag = format!("--http={}", port + 10);
    let _ = ts(&["serve", &https_flag, "off"], 15_000, false).await;
    let _ = ts(&["serve", &http_flag, "off"], 15_000, false).await;
    let _ = fs::remove_file(home.join("tailscale.json"));
    had
}

pub fn qr_svg(text: &str) -> Result<String, String> {
    let code = QrCode::with_error_correction_level(text.as_bytes(), EcLevel::M)
        .map_err(|e| format!("QR 생성 실패: {e}"))?;
    Ok(code
        .render::<svg::Color>()
        .min_dimensions(200, 200)
        .quiet_zone(true)
        .dark_color(svg::Color("#000000"))
        .light_color(svg::Color("#ffffff"))
        .build())
}

pub async fn probe_peer_ssh(dns: &str) -> Result<String, String> {
    let dns = dns.trim();
    if !dns_re().is_match(dns) {
        return Err("기기 주소가 올바르지 않습니다".to_string());
    }
    let test = run_cmd(
        "ssh",
        &[
            "-T".into(),
            "-o".into(),
            "BatchMode=yes".into(),
            "-o".into(),
            "ConnectTimeout=8".into(),
            dns.to_string(),
            "echo ok".into(),
        ],
        15_000,
        false,
    )
    .await;
    if test.code != 0 || !test.out.contains("ok") {
        let tail = test
            .err
            .trim()
            .lines()
            .last()
            .unwrap_or("")
            .chars()
            .take(160)
            .collect::<String>();
        return Err(format!(
            "SSH로 들어가지 못했습니다. 그 PC에서 원격 로그인(SSH)을 켜고, 이 PC의 SSH 키를 등록해 주세요. ({tail})"
        ));
    }
    Ok(dns.to_string())
}

pub fn persist_peer_config(
    home: &Path,
    dns: &str,
    label: Option<&str>,
) -> Result<Option<MachineConfig>, String> {
    let dns = dns.trim();
    if !dns_re().is_match(dns) {
        return Err("기기 주소가 올바르지 않습니다".to_string());
    }

    let cfg_path = home.join("config.json");
    let mut cfg = if cfg_path.exists() {
        let raw = fs::read_to_string(&cfg_path)
            .map_err(|_| "설정 파일을 읽지 못해 건드리지 않았습니다".to_string())?;
        serde_json::from_str::<AppConfig>(&raw)
            .map_err(|_| "설정 파일을 읽지 못해 건드리지 않았습니다".to_string())?
    } else {
        load_config(home)
    };

    if cfg.machines.iter().any(|m| m.ssh.as_deref() == Some(dns)) {
        return Ok(None);
    }

    let host_part = dns.split('@').next_back().unwrap_or(dns);
    let first = host_part.split('.').next().unwrap_or("pc");
    let mut base_id: String = first
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect();
    base_id = base_id.trim_matches('-').chars().take(24).collect();
    if base_id.is_empty() {
        base_id = "pc".to_string();
    }
    let id = if cfg.machines.iter().any(|x| x.id == base_id) {
        format!("{base_id}-{}", cfg.machines.len() + 1)
    } else {
        base_id
    };
    let machine = MachineConfig {
        id,
        label: label
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(first)
            .to_string(),
        ssh: Some(dns.to_string()),
    };
    cfg.machines.push(machine.clone());
    save_config(home, &cfg).map_err(|e| e.to_string())?;
    Ok(Some(machine))
}

pub async fn add_peer(
    home: &Path,
    dns: &str,
    label: Option<&str>,
) -> Result<Option<MachineConfig>, String> {
    let validated = probe_peer_ssh(dns).await?;
    persist_peer_config(home, &validated, label)
}

pub fn remove_peer(home: &Path, dns: Option<&str>, id: Option<&str>) -> Result<bool, String> {
    let cfg_path = home.join("config.json");
    if !cfg_path.exists() {
        return Ok(false);
    }
    let raw = fs::read_to_string(&cfg_path)
        .map_err(|_| "설정 파일을 읽지 못해 건드리지 않았습니다".to_string())?;
    let mut cfg: AppConfig = serde_json::from_str(&raw)
        .map_err(|_| "설정 파일을 읽지 못해 건드리지 않았습니다".to_string())?;
    if cfg.machines.is_empty() {
        return Ok(false);
    }
    let target_dns = dns.unwrap_or("").trim();
    let target_host = target_dns.split('@').next_back().unwrap_or("");
    let target_id = id.unwrap_or("").trim();
    let before = cfg.machines.len();
    cfg.machines.retain(|m| {
        if !target_dns.is_empty()
            && let Some(ssh) = &m.ssh
        {
            let m_host = ssh.split('@').next_back().unwrap_or("");
            if ssh == target_dns || ssh == target_host || m_host == target_host {
                return false;
            }
        }
        target_id.is_empty() || m.id != target_id
    });
    if cfg.machines.len() == before {
        return Ok(false);
    }
    save_config(home, &cfg).map_err(|e| e.to_string())?;
    Ok(true)
}

pub async fn funnel_state(home: &Path, cfg: &AppConfig) -> FunnelState {
    let st = status(home, cfg).await;
    if !st.installed {
        return FunnelState {
            available: false,
            url: None,
            why: Some("Tailscale이 설치되어 있지 않습니다".to_string()),
        };
    }
    if st.running != Some(true) {
        return FunnelState {
            available: false,
            url: None,
            why: Some("Tailscale이 꺼져 있습니다".to_string()),
        };
    }
    let r = ts(&["status", "--json"], 8000, false).await;
    let j: Value = serde_json::from_str(&r.out).unwrap_or(Value::Null);
    let caps = format!(
        "{}{}",
        j.get("Self")
            .and_then(|s| s.get("Capabilities"))
            .map(|v| v.to_string())
            .unwrap_or_default(),
        j.get("Self")
            .and_then(|s| s.get("CapMap"))
            .map(|v| v.to_string())
            .unwrap_or_default()
    );
    let self_dns = st
        .self_info
        .as_ref()
        .map(|s| s.dns.clone())
        .unwrap_or_default();
    if caps.contains("funnel") {
        FunnelState {
            available: true,
            url: Some(format!("https://{self_dns}/")),
            why: None,
        }
    } else {
        FunnelState {
            available: false,
            url: None,
            why: Some(
                "Tailscale 관리 화면에서 이 기기의 Funnel을 허용해 주세요(Access controls → nodeAttrs \"funnel\")"
                    .to_string(),
            ),
        }
    }
}

pub async fn funnel_on(home: &Path, local_port: u16, cfg: &AppConfig) -> Result<String, String> {
    let f = funnel_state(home, cfg).await;
    if !f.available {
        return Err(f
            .why
            .unwrap_or_else(|| "Funnel을 사용할 수 없습니다".to_string()));
    }
    let flag = format!("--https={FUNNEL_PORT}");
    let target = format!("http://127.0.0.1:{local_port}");
    let r = ts(&["funnel", "--bg", &flag, &target], 30_000, true).await;
    if r.code != 0 {
        let raw = format!("{}\n{}", r.err, r.out).trim().to_string();
        return Err(format_tailscale_permission_error(
            &raw,
            "공개 주소를 열지 못했습니다",
            "",
        ));
    }
    Ok(f.url.unwrap_or_default())
}

pub async fn funnel_off() {
    let f1 = format!("--https={FUNNEL_PORT}");
    let f2 = format!("--https={OLD_FUNNEL_PORT}");
    let _ = ts(&["funnel", &f1, "off"], 15_000, false).await;
    let _ = ts(&["funnel", &f2, "off"], 15_000, false).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_access_denied_with_operator_hint() {
        let msg = format_tailscale_permission_error(
            "Access denied: serve config denied. Run 'tailscale set --operator=user01'",
            "Tailscale serve를 켜지 못했습니다",
            "",
        );
        assert!(msg.contains("--operator=user01"));
    }

    #[test]
    fn generates_qr_svg() {
        let svg = qr_svg("https://example.ts.net/#token").unwrap();
        assert!(svg.contains("<svg"));
        assert!(svg.contains("</svg>"));
    }
}
