//! Cross-platform autostart service management (macOS launchd, Linux systemd --user, Windows Startup VBS)
//! and external AI tool MCP configuration (`claude`, `codex`, `antigravity`, `gemini`, `cursor`, `kimi`).

use crate::auth::write_file_atomic_600;
use crate::config::AppPaths;
use crate::error::{CoreError, CoreResult};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub fn service_label(prefix: &str) -> String {
    let clean: String = prefix
        .trim_end_matches('.')
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(*c, '.' | '_' | '-'))
        .collect();
    let safe = if clean.is_empty() || clean.contains("..") {
        "com.bottalks".to_string()
    } else {
        clean
    };
    format!("{safe}.server")
}

pub fn user_home() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

pub fn systemd_escape(s: &str) -> String {
    let sanitized: String = s
        .chars()
        .filter(|c| !matches!(*c, '\r' | '\n' | '\0'))
        .collect();
    let escaped = sanitized
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%")
        .replace('$', "$$");
    format!("\"{escaped}\"")
}

pub fn plist_path(prefix: &str) -> PathBuf {
    user_home()
        .join("Library")
        .join("LaunchAgents")
        .join(format!("{}.plist", service_label(prefix)))
}

pub fn systemd_unit_path(prefix: &str) -> PathBuf {
    user_home()
        .join(".config")
        .join("systemd")
        .join("user")
        .join(format!("{}.service", service_label(prefix)))
}

pub fn vbs_startup_path(prefix: &str) -> PathBuf {
    let appdata = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| user_home().join("AppData").join("Roaming"));
    appdata
        .join("Microsoft")
        .join("Windows")
        .join("Start Menu")
        .join("Programs")
        .join("Startup")
        .join(format!("{}.vbs", service_label(prefix)))
}

pub fn build_service_path() -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut push = |s: String| {
        if !s.is_empty() && s != "." && !parts.contains(&s) {
            parts.push(s);
        }
    };
    if let Ok(cur) = std::env::var("PATH") {
        for p in std::env::split_paths(&cur) {
            push(p.to_string_lossy().to_string());
        }
    }
    let home = user_home();
    push(home.join(".local/bin").to_string_lossy().to_string());
    push(home.join("bin").to_string_lossy().to_string());
    push(home.join(".bottalks/bin").to_string_lossy().to_string());
    #[cfg(not(windows))]
    {
        for d in [
            "/opt/homebrew/bin",
            "/usr/local/bin",
            "/usr/bin",
            "/bin",
            "/usr/sbin",
            "/sbin",
        ] {
            push(d.to_string());
        }
        parts.join(":")
    }
    #[cfg(windows)]
    {
        parts.join(";")
    }
}

pub fn render_launchd_plist(
    exe: &Path,
    paths: &AppPaths,
    port: u16,
    prefix: &str,
    path_env: &str,
) -> String {
    let lbl = service_label(prefix);
    let log_file = paths.home.join("server-rust.out");
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
 <key>Label</key><string>{lbl}</string>
 <key>ProgramArguments</key><array>
  <string>{exe}</string>
  <string>serve</string>
  <string>--port</string>
  <string>{port}</string>
  <string>--home</string>
  <string>{home}</string>
 </array>
 <key>EnvironmentVariables</key><dict>
  <key>PATH</key><string>{path_env}</string>
  <key>AGENTTALK_HOME</key><string>{home}</string>
  <key>AGENTTALK_PORT</key><string>{port}</string>
 </dict>
 <key>RunAtLoad</key><true/>
 <key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict>
 <key>ThrottleInterval</key><integer>30</integer>
 <key>StandardOutPath</key><string>{log}</string>
 <key>StandardErrorPath</key><string>{log}</string>
</dict></plist>
"#,
        lbl = xml_escape(&lbl),
        exe = xml_escape(&exe.to_string_lossy()),
        port = port,
        home = xml_escape(&paths.home.to_string_lossy()),
        path_env = xml_escape(path_env),
        log = xml_escape(&log_file.to_string_lossy()),
    )
}

pub fn render_systemd_unit(exe: &Path, paths: &AppPaths, port: u16, path_env: &str) -> String {
    let exe_s = systemd_escape(&exe.to_string_lossy());
    let home_s = systemd_escape(&paths.home.to_string_lossy());
    let env_path = systemd_escape(&format!("PATH={path_env}"));
    let env_home = systemd_escape(&format!("AGENTTALK_HOME={}", paths.home.display()));
    let env_port = systemd_escape(&format!("AGENTTALK_PORT={port}"));
    format!(
        "[Unit]\nDescription=BotTalkS Rust Server\n\n[Service]\nExecStart={exe_s} serve --port {port} --home {home_s}\nEnvironment={env_path}\nEnvironment={env_home}\nEnvironment={env_port}\nRestart=on-failure\nRestartSec=30\n\n[Install]\nWantedBy=default.target\n"
    )
}

pub fn render_windows_vbs_utf16le(exe: &Path, paths: &AppPaths, port: u16) -> Vec<u8> {
    let strip_ctl = |s: &str| -> String {
        s.chars()
            .filter(|c| !matches!(*c, '\r' | '\n' | '\0'))
            .collect()
    };
    let q = |s: &str| format!("\"\"{}\"", strip_ctl(s).replace('"', "\"\"")) + "\"";
    let home_str = strip_ctl(&paths.home.to_string_lossy());
    let exe_str = strip_ctl(&exe.to_string_lossy());
    let script = format!(
        "Set sh = CreateObject(\"WScript.Shell\")\r\n\
sh.Environment(\"Process\")(\"AGENTTALK_HOME\") = \"{}\"\r\n\
sh.Environment(\"Process\")(\"AGENTTALK_PORT\") = \"{port}\"\r\n\
sh.Run \"{} serve --port {port} --home {}\", 0, False\r\n",
        home_str.replace('"', "\"\""),
        q(&exe_str),
        q(&home_str),
    );
    let mut out = Vec::with_capacity(2 + script.len() * 2);
    out.extend_from_slice(&[0xFF, 0xFE]); // UTF-16LE BOM for Windows Script Host
    for u in script.encode_utf16() {
        out.extend_from_slice(&u.to_le_bytes());
    }
    out
}

pub fn is_autostart_installed(prefix: &str) -> bool {
    #[cfg(target_os = "macos")]
    {
        plist_path(prefix).exists()
    }
    #[cfg(target_os = "linux")]
    {
        systemd_unit_path(prefix).exists()
    }
    #[cfg(target_os = "windows")]
    {
        vbs_startup_path(prefix).exists()
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        let _ = prefix;
        false
    }
}

pub fn install_autostart(paths: &AppPaths, port: u16, prefix: &str) -> CoreResult<String> {
    install_autostart_opts(paths, port, prefix, false)
}

pub fn install_autostart_opts(
    paths: &AppPaths,
    port: u16,
    prefix: &str,
    in_server: bool,
) -> CoreResult<String> {
    fs::create_dir_all(&paths.home)
        .map_err(|e| CoreError::internal(format!("홈 디렉터리를 만들지 못했습니다: {e}")))?;
    let exe = std::env::current_exe().map_err(|e| {
        CoreError::internal(format!("bottalks 바이너리 경로를 찾지 못했습니다: {e}"))
    })?;

    #[cfg(target_os = "macos")]
    {
        let path_env = build_service_path();
        let p = plist_path(prefix);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| CoreError::internal(format!("LaunchAgents 폴더 생성 실패: {e}")))?;
        }
        let lbl = service_label(prefix);
        let plist = render_launchd_plist(&exe, paths, port, prefix, &path_env);
        fs::write(&p, plist).map_err(|e| CoreError::internal(format!("plist 저장 실패: {e}")))?;
        if !in_server {
            let uid = unsafe { libc_uid() };
            let _ = Command::new("launchctl")
                .args(["bootout", &format!("gui/{uid}/{lbl}")])
                .output();
            let out = Command::new("launchctl")
                .args(["bootstrap", &format!("gui/{uid}"), &p.to_string_lossy()])
                .output()
                .map_err(|e| CoreError::internal(format!("launchctl 실행 실패: {e}")))?;
            if !out.status.success() {
                let err = String::from_utf8_lossy(&out.stderr);
                return Err(CoreError::bad(format!(
                    "launchd 자동 실행 등록 실패: {}",
                    err.trim()
                )));
            }
        }
        Ok(format!(
            "대화방 서버(Rust)가 로그인할 때 뜨게 등록했습니다 ({}).",
            p.display()
        ))
    }

    #[cfg(target_os = "linux")]
    {
        let path_env = build_service_path();
        let p = systemd_unit_path(prefix);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| CoreError::internal(format!("systemd 폴더 생성 실패: {e}")))?;
        }
        let lbl = service_label(prefix);
        let unit = render_systemd_unit(&exe, paths, port, &path_env);
        fs::write(&p, unit)
            .map_err(|e| CoreError::internal(format!("systemd 유닛 저장 실패: {e}")))?;
        let _ = Command::new("systemctl")
            .args(["--user", "daemon-reload"])
            .output();
        let enable_args: &[&str] = if in_server {
            &["--user", "enable", &lbl]
        } else {
            &["--user", "enable", "--now", &lbl]
        };
        let out = Command::new("systemctl")
            .args(enable_args)
            .output()
            .map_err(|e| CoreError::bad(format!("systemctl 실행 실패: {e}")))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            return Err(CoreError::bad(format!("systemd 등록 실패: {}", err.trim())));
        }
        Ok(format!(
            "대화방 서버(Rust)를 systemd 사용자 서비스로 등록했습니다 ({}).",
            p.display()
        ))
    }

    #[cfg(target_os = "windows")]
    {
        let p = vbs_startup_path(prefix);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| CoreError::internal(format!("시작프로그램 폴더 생성 실패: {e}")))?;
        }
        let bytes = render_windows_vbs_utf16le(&exe, paths, port);
        fs::write(&p, bytes)
            .map_err(|e| CoreError::internal(format!("시작 스크립트 저장 실패: {e}")))?;
        if !in_server {
            let _ = Command::new("wscript").arg(&p).spawn();
        }
        Ok(format!(
            "대화방 서버(Rust)가 로그인할 때 뜨게 등록했습니다 ({}).",
            p.display()
        ))
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        let _ = (exe, port, prefix, in_server);
        Ok("이 운영체제에서는 `bottalks serve`를 직접 실행해 주세요.".to_string())
    }
}

pub fn uninstall_autostart(home: &Path, prefix: &str) -> CoreResult<String> {
    uninstall_autostart_opts(home, prefix, false)
}

pub fn uninstall_autostart_opts(home: &Path, prefix: &str, in_server: bool) -> CoreResult<String> {
    let lbl = service_label(prefix);
    #[cfg(target_os = "macos")]
    {
        if !in_server {
            let uid = unsafe { libc_uid() };
            let _ = Command::new("launchctl")
                .args(["bootout", &format!("gui/{uid}/{lbl}")])
                .output();
        }
        let _ = fs::remove_file(plist_path(prefix));
    }
    #[cfg(target_os = "linux")]
    {
        let disable_args: &[&str] = if in_server {
            &["--user", "disable", &lbl]
        } else {
            &["--user", "disable", "--now", &lbl]
        };
        let _ = Command::new("systemctl").args(disable_args).output();
        let _ = fs::remove_file(systemd_unit_path(prefix));
    }
    #[cfg(target_os = "windows")]
    {
        let _ = lbl;
        if !in_server && let Ok(pid_raw) = fs::read_to_string(home.join("server.pid")) {
            let pid = pid_raw.trim();
            if pid.chars().all(|c| c.is_ascii_digit()) && !pid.is_empty() {
                let _ = Command::new("taskkill").args(["/PID", pid, "/F"]).output();
            }
        }
        let _ = fs::remove_file(vbs_startup_path(prefix));
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        let _ = (lbl, in_server);
    }
    Ok(format!(
        "자동 실행을 해제했습니다. 대화 기록과 설정은 {}에 그대로 남아 있습니다.",
        home.display()
    ))
}

#[cfg(target_os = "macos")]
unsafe fn libc_uid() -> u32 {
    unsafe extern "C" {
        fn getuid() -> u32;
    }
    unsafe { getuid() }
}

pub fn open_browser(url: &str) -> CoreResult<()> {
    let trimmed = url.trim();
    if !(trimmed.starts_with("http://127.0.0.1:")
        || trimmed.starts_with("http://localhost:")
        || trimmed.starts_with("https://"))
        || trimmed.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(CoreError::bad("열 수 없는 주소입니다"));
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg(trimmed)
            .spawn()
            .map_err(|e| CoreError::internal(format!("브라우저 열기 실패: {e}")))?;
    }
    #[cfg(target_os = "linux")]
    {
        Command::new("xdg-open")
            .arg(trimmed)
            .spawn()
            .map_err(|e| CoreError::internal(format!("브라우저 열기 실패: {e}")))?;
    }
    #[cfg(target_os = "windows")]
    {
        // Use explorer.exe directly instead of `cmd /c start` to avoid shell metacharacter parsing
        Command::new("explorer.exe")
            .arg(trimmed)
            .spawn()
            .map_err(|e| CoreError::internal(format!("브라우저 열기 실패: {e}")))?;
    }
    Ok(())
}

/// Opens a local `.html` file (e.g. a `0600` one-shot redirect stub) in the user's browser
/// without passing sensitive URL fragments on the process command line.
pub fn open_local_html_file(path: &Path) -> CoreResult<()> {
    let canonical = fs::canonicalize(path)
        .map_err(|e| CoreError::bad(format!("열 파일을 찾지 못했습니다: {e}")))?;
    if !canonical.is_file() || canonical.extension().and_then(|e| e.to_str()) != Some("html") {
        return Err(CoreError::bad("로컬 HTML 파일만 열 수 있습니다"));
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg(&canonical)
            .spawn()
            .map_err(|e| CoreError::internal(format!("브라우저 열기 실패: {e}")))?;
    }
    #[cfg(target_os = "linux")]
    {
        Command::new("xdg-open")
            .arg(&canonical)
            .spawn()
            .map_err(|e| CoreError::internal(format!("브라우저 열기 실패: {e}")))?;
    }
    #[cfg(target_os = "windows")]
    {
        Command::new("explorer.exe")
            .arg(&canonical)
            .spawn()
            .map_err(|e| CoreError::internal(format!("브라우저 열기 실패: {e}")))?;
    }
    Ok(())
}

// ---------- External AI Tool MCP Connection (`claude`, `codex`, `antigravity`, `gemini`, `cursor`, `kimi`) ----------

#[derive(Debug, Clone, Serialize)]
pub struct ToolStatus {
    pub label: String,
    pub found: bool,
    pub connected: bool,
}

fn is_exec(p: &Path) -> bool {
    let Ok(meta) = fs::metadata(p) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && (meta.permissions().mode() & 0o111) != 0
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

pub fn find_binary(cmd: &str) -> Option<PathBuf> {
    let home = user_home();
    let mut dirs = Vec::new();
    let mut seen = HashSet::new();
    if let Some(path_os) = std::env::var_os("PATH") {
        for p in std::env::split_paths(&path_os) {
            if seen.insert(p.clone()) {
                dirs.push(p);
            }
        }
    }
    let extra: Vec<PathBuf> = {
        #[cfg(windows)]
        {
            let mut v = vec![home.join(".local/bin")];
            if let Some(ap) = std::env::var_os("APPDATA") {
                v.push(PathBuf::from(ap).join("npm"));
            }
            if let Some(lp) = std::env::var_os("LOCALAPPDATA") {
                let lb = PathBuf::from(lp);
                v.push(lb.join("Microsoft/WindowsApps"));
                v.push(lb.join("Programs/claude"));
                v.push(lb.join("Programs/codex"));
            }
            v
        }
        #[cfg(not(windows))]
        {
            vec![
                home.join(".local/bin"),
                home.join("bin"),
                home.join(".npm-global/bin"),
                home.join(".bun/bin"),
                home.join(".kimi-code/bin"),
                PathBuf::from("/opt/homebrew/bin"),
                PathBuf::from("/usr/local/bin"),
                PathBuf::from("/usr/bin"),
            ]
        }
    };
    for p in extra {
        if seen.insert(p.clone()) {
            dirs.push(p);
        }
    }
    #[cfg(windows)]
    let names = [
        format!("{cmd}.exe"),
        format!("{cmd}.cmd"),
        format!("{cmd}.bat"),
    ];
    #[cfg(not(windows))]
    let names = [cmd.to_string()];

    for d in dirs {
        for n in &names {
            let full = d.join(n);
            if is_exec(&full) {
                return Some(full);
            }
        }
    }
    None
}

fn run_tool_cli(bin: &Path, args: &[String]) -> std::io::Result<std::process::Output> {
    use std::io::Read;
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    let mut cmd = {
        #[cfg(windows)]
        {
            let low = bin.to_string_lossy().to_ascii_lowercase();
            if low.ends_with(".cmd") || low.ends_with(".bat") {
                let raw = fs::read_to_string(bin).unwrap_or_default();
                let parent = bin.parent().unwrap_or_else(|| Path::new("."));
                let mut resolved = None;
                for line in raw.lines() {
                    if let Some(pos) = line.find("%dp0%\\") {
                        let rest = &line[pos + 6..];
                        let end = rest.find('"').unwrap_or(rest.len());
                        let rel = rest[..end].trim();
                        if rel.ends_with(".js") || rel.ends_with(".mjs") || rel.ends_with(".cjs") {
                            let script = parent.join(rel);
                            if script.is_file() {
                                let node = find_binary("node")
                                    .unwrap_or_else(|| PathBuf::from("node.exe"));
                                resolved = Some((node, script));
                                break;
                            }
                        }
                    }
                }
                if let Some((node, script)) = resolved {
                    let mut c = Command::new(node);
                    c.arg(script).args(args);
                    c
                } else {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        "Windows .cmd/.bat 래퍼를 안전하게 실행하지 못했습니다",
                    ));
                }
            } else {
                let mut c = Command::new(bin);
                c.args(args);
                c
            }
        }
        #[cfg(not(windows))]
        {
            let mut c = Command::new(bin);
            c.args(args);
            c
        }
    };
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut out_pipe = child.stdout.take();
    let mut err_pipe = child.stderr.take();
    let out_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(ref mut r) = out_pipe {
            let _ = r.read_to_end(&mut buf);
        }
        buf
    });
    let err_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(ref mut r) = err_pipe {
            let _ = r.read_to_end(&mut buf);
        }
        buf
    });

    let deadline = Instant::now() + Duration::from_secs(30);
    let status = loop {
        if let Some(st) = child.try_wait()? {
            break st;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "CLI 명령 시간이 초과되었습니다(30초)",
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let stdout = out_handle.join().unwrap_or_default();
    let stderr = err_handle.join().unwrap_or_default();
    Ok(std::process::Output {
        status,
        stdout,
        stderr,
    })
}

pub fn edit_mcp_json_file(
    file: &Path,
    tool_id: &str,
    client_name: &str,
    exe: &Path,
    paths: &AppPaths,
    port: u16,
    connect: bool,
) -> CoreResult<()> {
    let mut root: Value = if file.exists() {
        let raw = fs::read_to_string(file).map_err(|e| {
            CoreError::bad(format!("{}을(를) 읽지 못했습니다: {e}", file.display()))
        })?;
        let parsed = if raw.trim().is_empty() {
            json!({})
        } else {
            serde_json::from_str::<Value>(&raw).map_err(|_| {
                CoreError::bad(format!(
                    "{}를 읽지 못해 건드리지 않았습니다(주석이나 끝 쉼표가 있는 것 같습니다). 그 파일의 mcpServers에 {tool_id} 항목을 직접 넣어 주세요.",
                    file.display()
                ))
            })?
        };
        if !parsed.is_object() {
            return Err(CoreError::bad(format!(
                "{} 형식이 JSON 객체가 아닙니다.",
                file.display()
            )));
        }
        let backup = PathBuf::from(format!("{}.bak-{tool_id}", file.display()));
        let _ = write_file_atomic_600(&backup, raw.as_bytes());
        parsed
    } else {
        json!({})
    };

    let obj = root
        .as_object_mut()
        .ok_or_else(|| CoreError::bad("JSON 객체가 아닙니다"))?;
    if !obj.contains_key("mcpServers") || !obj["mcpServers"].is_object() {
        obj.insert("mcpServers".to_string(), json!({}));
    }
    if let Some(servers) = obj.get_mut("mcpServers").and_then(|v| v.as_object_mut()) {
        if connect {
            servers.insert(
                tool_id.to_string(),
                json!({
                    "command": exe.to_string_lossy(),
                    "args": ["mcp"],
                    "env": {
                        "AIGIT_CLIENT": client_name,
                        "AGENTTALK_HOME": paths.home.to_string_lossy(),
                        "AGENTTALK_PORT": port.to_string(),
                    }
                }),
            );
        } else {
            servers.remove(tool_id);
            servers.remove("aigit");
        }
    }
    let pretty = serde_json::to_string_pretty(&root)
        .map_err(|e| CoreError::internal(format!("JSON 직렬화 실패: {e}")))?;
    write_file_atomic_600(file, pretty.as_bytes())
        .map_err(|e| CoreError::internal(format!("{} 저장 실패: {e}", file.display())))?;
    Ok(())
}

pub fn mcp_json_has_entry(file: &Path, tool_id: &str) -> bool {
    let Ok(raw) = fs::read_to_string(file) else {
        return false;
    };
    let Ok(val) = serde_json::from_str::<Value>(&raw) else {
        return false;
    };
    val.pointer(&format!("/mcpServers/{tool_id}")).is_some()
        || val.pointer("/mcpServers/aigit").is_some()
}

pub fn tool_status_all() -> BTreeMap<String, ToolStatus> {
    let home = user_home();
    let mut map = BTreeMap::new();

    // 1) Claude Code
    let claude_bin = find_binary("claude");
    let claude_connected = claude_bin.as_ref().is_some_and(|_| {
        let claude_json = home.join(".claude.json");
        let has_mcp = mcp_json_has_entry(&claude_json, "bottalks");
        if has_mcp {
            return true;
        }
        let settings = fs::read_to_string(home.join(".claude/settings.json")).unwrap_or_default();
        settings.contains("bottalks@bottalks") || settings.contains("aigit@aigit")
    });
    map.insert(
        "claude".to_string(),
        ToolStatus {
            label: "Claude Code".to_string(),
            found: claude_bin.is_some(),
            connected: claude_connected,
        },
    );

    // 2) Codex
    let codex_bin = find_binary("codex");
    let codex_home = std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".codex"));
    let codex_cfg = fs::read_to_string(codex_home.join("config.toml")).unwrap_or_default();
    let codex_connected = codex_bin.is_some()
        && (codex_cfg.contains("[mcp_servers.bottalks]")
            || codex_cfg.contains("[mcp_servers.aigit]"));
    map.insert(
        "codex".to_string(),
        ToolStatus {
            label: "Codex".to_string(),
            found: codex_bin.is_some(),
            connected: codex_connected,
        },
    );

    // 3) Antigravity (inspect local config files directly — never spawn blocking CLI on status poll)
    let agy_bin = find_binary("agy");
    let agy_connected = agy_bin.is_some()
        && [
            home.join(".gemini/antigravity/mcp_config.json"),
            home.join(".config/antigravity/mcp.json"),
            home.join(".antigravity/mcp.json"),
        ]
        .iter()
        .any(|p| mcp_json_has_entry(p, "bottalks"));
    map.insert(
        "antigravity".to_string(),
        ToolStatus {
            label: "Antigravity".to_string(),
            found: agy_bin.is_some(),
            connected: agy_connected,
        },
    );

    // 4) Gemini CLI
    let gemini_bin = find_binary("gemini");
    let gemini_cfg = fs::read_to_string(home.join(".gemini/settings.json")).unwrap_or_default();
    let gemini_connected = gemini_bin.is_some()
        && (gemini_cfg.contains("\"bottalks\"") || gemini_cfg.contains("\"aigit\""));
    map.insert(
        "gemini".to_string(),
        ToolStatus {
            label: "Gemini CLI".to_string(),
            found: gemini_bin.is_some(),
            connected: gemini_connected,
        },
    );

    // 5) Cursor
    let cursor_file = home.join(".cursor/mcp.json");
    let cursor_found = cursor_file.parent().is_some_and(|p| p.exists())
        || (cfg!(target_os = "macos") && Path::new("/Applications/Cursor.app").exists());
    map.insert(
        "cursor".to_string(),
        ToolStatus {
            label: "Cursor".to_string(),
            found: cursor_found,
            connected: mcp_json_has_entry(&cursor_file, "bottalks"),
        },
    );

    // 6) Kimi Code
    let kimi_file = home.join(".kimi-code/mcp.json");
    let kimi_found =
        kimi_file.parent().is_some_and(|p| p.exists()) || find_binary("kimi").is_some();
    map.insert(
        "kimi".to_string(),
        ToolStatus {
            label: "Kimi Code".to_string(),
            found: kimi_found,
            connected: mcp_json_has_entry(&kimi_file, "bottalks"),
        },
    );

    // 7) Claude Desktop
    let claude_desktop_file = claude_desktop_config_path(&home);
    let claude_desktop_found = claude_desktop_file.exists()
        || (cfg!(target_os = "macos") && Path::new("/Applications/Claude.app").exists());
    map.insert(
        "claude-desktop".to_string(),
        ToolStatus {
            label: "Claude Desktop".to_string(),
            found: claude_desktop_found,
            connected: mcp_json_has_entry(&claude_desktop_file, "bottalks"),
        },
    );

    // 8) OpenCode
    let opencode_file = home.join(".config/opencode/opencode.json");
    let opencode_found = find_binary("opencode").is_some() || opencode_file.exists();
    let opencode_connected = opencode_found && opencode_has_bottalks(&opencode_file);
    map.insert(
        "opencode".to_string(),
        ToolStatus {
            label: "OpenCode".to_string(),
            found: opencode_found,
            connected: opencode_connected,
        },
    );

    // 9) Hermes
    let hermes_cfg = home.join(".hermes/config.yaml");
    let hermes_found = find_binary("hermes").is_some() || hermes_cfg.exists();
    let hermes_connected = hermes_found
        && fs::read_to_string(&hermes_cfg)
            .map(|s| s.contains("bottalks:"))
            .unwrap_or(false);
    map.insert(
        "hermes".to_string(),
        ToolStatus {
            label: "Hermes".to_string(),
            found: hermes_found,
            connected: hermes_connected,
        },
    );

    map
}

fn claude_desktop_config_path(home: &Path) -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        home.join("Library/Application Support/Claude/claude_desktop_config.json")
    }
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join("AppData/Roaming"))
            .join("Claude/claude_desktop_config.json")
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        home.join(".config/Claude/claude_desktop_config.json")
    }
}

fn opencode_has_bottalks(file: &Path) -> bool {
    let Ok(raw) = fs::read_to_string(file) else {
        return false;
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return false;
    };
    let Some(mcp) = val.get("mcp").and_then(|v| v.as_object()) else {
        return false;
    };
    if mcp.contains_key("bottalks") || mcp.contains_key("aigit") {
        return true;
    }
    mcp.get("servers")
        .and_then(|v| v.as_object())
        .is_some_and(|s| s.contains_key("bottalks") || s.contains_key("aigit"))
}

pub fn connect_or_disconnect_tool(
    target: &str,
    paths: &AppPaths,
    port: u16,
    connect: bool,
) -> CoreResult<String> {
    let exe = std::env::current_exe().map_err(|e| {
        CoreError::internal(format!("bottalks 바이너리 경로를 찾지 못했습니다: {e}"))
    })?;
    let exe_str = exe.to_string_lossy().to_string();
    let home_str = paths.home.to_string_lossy().to_string();
    let port_str = port.to_string();
    let home = user_home();

    match target {
        "cursor" => {
            let f = home.join(".cursor/mcp.json");
            edit_mcp_json_file(&f, "bottalks", "cursor", &exe, paths, port, connect)?;
            Ok(if connect {
                "Cursor: 봇톡스 도구를 붙였습니다. 그 앱을 다시 켜면 보입니다.".to_string()
            } else {
                "Cursor: 봇톡스 도구를 뺐습니다.".to_string()
            })
        }
        "kimi" => {
            let f = home.join(".kimi-code/mcp.json");
            edit_mcp_json_file(&f, "bottalks", "kimi", &exe, paths, port, connect)?;
            Ok(if connect {
                "Kimi Code: 봇톡스 도구를 붙였습니다. 그 앱을 다시 켜면 보입니다.".to_string()
            } else {
                "Kimi Code: 봇톡스 도구를 뺐습니다.".to_string()
            })
        }
        "claude-desktop" => {
            let f = claude_desktop_config_path(&home);
            edit_mcp_json_file(&f, "bottalks", "claude-desktop", &exe, paths, port, connect)?;
            Ok(if connect {
                "Claude Desktop: 봇톡스 도구를 붙였습니다. 앱을 다시 켜면 보입니다.".to_string()
            } else {
                "Claude Desktop: 봇톡스 도구를 뺐습니다.".to_string()
            })
        }
        "opencode" => {
            let Some(bin) = find_binary("opencode") else {
                return Err(CoreError::bad(
                    "OpenCode(opencode)를 찾지 못했습니다. 먼저 설치해 주세요.",
                ));
            };
            if connect {
                let args = vec![
                    "mcp".into(),
                    "add".into(),
                    "--global".into(),
                    "--env".into(),
                    "AIGIT_CLIENT=opencode".into(),
                    "--env".into(),
                    format!("AGENTTALK_HOME={home_str}"),
                    "--env".into(),
                    format!("AGENTTALK_PORT={port_str}"),
                    "bottalks".into(),
                    "--".into(),
                    exe_str,
                    "mcp".into(),
                ];
                let out = run_tool_cli(&bin, &args)
                    .map_err(|e| CoreError::bad(format!("OpenCode 실행 실패: {e}")))?;
                if !out.status.success() {
                    let msg = String::from_utf8_lossy(&out.stderr);
                    return Err(CoreError::bad(format!("OpenCode: {}", msg.trim())));
                }
                Ok(
                    "OpenCode: 봇톡스 도구를 붙였습니다. 새 세션부터 aigit_ 도구가 보입니다."
                        .to_string(),
                )
            } else {
                let file = home.join(".config/opencode/opencode.json");
                if let Ok(raw) = fs::read_to_string(&file)
                    && let Ok(mut root) = serde_json::from_str::<serde_json::Value>(&raw)
                {
                    if let Some(mcp) = root.get_mut("mcp").and_then(|v| v.as_object_mut()) {
                        mcp.remove("bottalks");
                        mcp.remove("aigit");
                        if let Some(srv) = mcp.get_mut("servers").and_then(|v| v.as_object_mut()) {
                            srv.remove("bottalks");
                            srv.remove("aigit");
                        }
                    }
                    let rendered = serde_json::to_string_pretty(&root).unwrap_or(raw);
                    write_file_atomic_600(&file, rendered.as_bytes()).map_err(|e| {
                        CoreError::internal(format!("OpenCode 설정 저장 실패: {e}"))
                    })?;
                }
                Ok("OpenCode: 봇톡스 도구를 뺐습니다.".to_string())
            }
        }
        "hermes" => {
            let Some(bin) = find_binary("hermes") else {
                return Err(CoreError::bad(
                    "Hermes(hermes)를 찾지 못했습니다. 먼저 설치해 주세요.",
                ));
            };
            if connect {
                let mut child = std::process::Command::new(&bin)
                    .args([
                        "mcp",
                        "add",
                        "bottalks",
                        "--env",
                        &format!("AGENTTALK_HOME={home_str}"),
                        &format!("AGENTTALK_PORT={port_str}"),
                        "AIGIT_CLIENT=hermes",
                        "--",
                        &exe_str,
                        "mcp",
                    ])
                    .stdin(std::process::Stdio::piped())
                    .stdout(std::process::Stdio::piped())
                    .stderr(std::process::Stdio::piped())
                    .spawn()
                    .map_err(|e| CoreError::bad(format!("Hermes 실행 실패: {e}")))?;
                if let Some(mut stdin) = child.stdin.take() {
                    let _ = std::io::Write::write_all(&mut stdin, b"Y\n");
                }
                let out = child
                    .wait_with_output()
                    .map_err(|e| CoreError::bad(format!("Hermes 실행 실패: {e}")))?;
                if !out.status.success() {
                    let msg = String::from_utf8_lossy(&out.stderr);
                    return Err(CoreError::bad(format!("Hermes: {}", msg.trim())));
                }
                Ok("Hermes: 봇톡스 도구를 붙였습니다.".to_string())
            } else {
                let out = run_tool_cli(&bin, &["mcp".into(), "remove".into(), "bottalks".into()])
                    .map_err(|e| CoreError::bad(format!("Hermes 실행 실패: {e}")))?;
                if !out.status.success() {
                    let msg = String::from_utf8_lossy(&out.stderr);
                    return Err(CoreError::bad(format!("Hermes: {}", msg.trim())));
                }
                Ok("Hermes: 봇톡스 도구를 뺐습니다.".to_string())
            }
        }
        "claude" => {
            let Some(bin) = find_binary("claude") else {
                return Err(CoreError::bad(
                    "Claude Code(claude)를 찾지 못했습니다. 먼저 설치해 주세요.",
                ));
            };
            let args: Vec<String> = if connect {
                let _ = run_tool_cli(
                    &bin,
                    &[
                        "mcp".into(),
                        "remove".into(),
                        "--scope".into(),
                        "user".into(),
                        "bottalks".into(),
                    ],
                );
                vec![
                    "mcp".into(),
                    "add".into(),
                    "--scope".into(),
                    "user".into(),
                    "-e".into(),
                    "AIGIT_CLIENT=claude".into(),
                    "-e".into(),
                    format!("AGENTTALK_HOME={home_str}"),
                    "-e".into(),
                    format!("AGENTTALK_PORT={port_str}"),
                    "bottalks".into(),
                    "--".into(),
                    exe_str,
                    "mcp".into(),
                ]
            } else {
                let _ = run_tool_cli(
                    &bin,
                    &[
                        "mcp".into(),
                        "remove".into(),
                        "--scope".into(),
                        "user".into(),
                        "aigit".into(),
                    ],
                );
                vec![
                    "mcp".into(),
                    "remove".into(),
                    "--scope".into(),
                    "user".into(),
                    "bottalks".into(),
                ]
            };
            let out = run_tool_cli(&bin, &args)
                .map_err(|e| CoreError::bad(format!("Claude Code 실행 실패: {e}")))?;
            if !out.status.success() {
                let msg = String::from_utf8_lossy(&out.stderr);
                return Err(CoreError::bad(format!("Claude Code: {}", msg.trim())));
            }
            Ok(if connect {
                "Claude Code: 봇톡스 도구를 붙였습니다. 새 세션부터 aigit_ 도구가 보입니다."
                    .to_string()
            } else {
                "Claude Code: 봇톡스 도구를 뺐습니다.".to_string()
            })
        }
        "codex" => {
            let Some(bin) = find_binary("codex") else {
                return Err(CoreError::bad(
                    "Codex(codex)를 찾지 못했습니다. 먼저 설치해 주세요.",
                ));
            };
            let args: Vec<String> = if connect {
                let _ = run_tool_cli(&bin, &["mcp".into(), "remove".into(), "bottalks".into()]);
                vec![
                    "mcp".into(),
                    "add".into(),
                    "bottalks".into(),
                    "--env".into(),
                    "AIGIT_CLIENT=codex".into(),
                    "--env".into(),
                    format!("AGENTTALK_HOME={home_str}"),
                    "--env".into(),
                    format!("AGENTTALK_PORT={port_str}"),
                    "--".into(),
                    exe_str,
                    "mcp".into(),
                ]
            } else {
                let _ = run_tool_cli(&bin, &["mcp".into(), "remove".into(), "aigit".into()]);
                vec!["mcp".into(), "remove".into(), "bottalks".into()]
            };
            let out = run_tool_cli(&bin, &args)
                .map_err(|e| CoreError::bad(format!("Codex 실행 실패: {e}")))?;
            if !out.status.success() {
                let msg = String::from_utf8_lossy(&out.stderr);
                return Err(CoreError::bad(format!("Codex: {}", msg.trim())));
            }
            Ok(if connect {
                "Codex: 봇톡스 도구를 붙였습니다. 새 세션부터 aigit_ 도구가 보입니다.".to_string()
            } else {
                "Codex: 봇톡스 도구를 뺐습니다.".to_string()
            })
        }
        "antigravity" => {
            let Some(bin) = find_binary("agy") else {
                return Err(CoreError::bad(
                    "Antigravity(agy)를 찾지 못했습니다. 먼저 설치해 주세요.",
                ));
            };
            let args: Vec<String> = if connect {
                let _ = run_tool_cli(&bin, &["mcp".into(), "remove".into(), "bottalks".into()]);
                vec![
                    "mcp".into(),
                    "add".into(),
                    "--env".into(),
                    "AIGIT_CLIENT=antigravity".into(),
                    "--env".into(),
                    format!("AGENTTALK_HOME={home_str}"),
                    "--env".into(),
                    format!("AGENTTALK_PORT={port_str}"),
                    "bottalks".into(),
                    exe_str,
                    "mcp".into(),
                ]
            } else {
                let _ = run_tool_cli(&bin, &["mcp".into(), "remove".into(), "aigit".into()]);
                vec!["mcp".into(), "remove".into(), "bottalks".into()]
            };
            let out = run_tool_cli(&bin, &args)
                .map_err(|e| CoreError::bad(format!("Antigravity 실행 실패: {e}")))?;
            if !out.status.success() {
                let msg = String::from_utf8_lossy(&out.stderr);
                return Err(CoreError::bad(format!("Antigravity: {}", msg.trim())));
            }
            Ok(if connect {
                "Antigravity: 봇톡스 도구를 붙였습니다. 새 세션부터 aigit_ 도구가 보입니다."
                    .to_string()
            } else {
                "Antigravity: 봇톡스 도구를 뺐습니다.".to_string()
            })
        }
        "gemini" => {
            let Some(bin) = find_binary("gemini") else {
                return Err(CoreError::bad(
                    "Gemini CLI(gemini)를 찾지 못했습니다. 먼저 설치해 주세요.",
                ));
            };
            let args: Vec<String> = if connect {
                let _ = run_tool_cli(
                    &bin,
                    &[
                        "mcp".into(),
                        "remove".into(),
                        "--scope".into(),
                        "user".into(),
                        "bottalks".into(),
                    ],
                );
                vec![
                    "mcp".into(),
                    "add".into(),
                    "--scope".into(),
                    "user".into(),
                    "-e".into(),
                    "AIGIT_CLIENT=gemini".into(),
                    "-e".into(),
                    format!("AGENTTALK_HOME={home_str}"),
                    "-e".into(),
                    format!("AGENTTALK_PORT={port_str}"),
                    "bottalks".into(),
                    exe_str,
                    "mcp".into(),
                ]
            } else {
                let _ = run_tool_cli(
                    &bin,
                    &[
                        "mcp".into(),
                        "remove".into(),
                        "--scope".into(),
                        "user".into(),
                        "aigit".into(),
                    ],
                );
                vec![
                    "mcp".into(),
                    "remove".into(),
                    "--scope".into(),
                    "user".into(),
                    "bottalks".into(),
                ]
            };
            let out = run_tool_cli(&bin, &args)
                .map_err(|e| CoreError::bad(format!("Gemini CLI 실행 실패: {e}")))?;
            if !out.status.success() {
                let msg = String::from_utf8_lossy(&out.stderr);
                return Err(CoreError::bad(format!("Gemini CLI: {}", msg.trim())));
            }
            Ok(if connect {
                "Gemini CLI: 봇톡스 도구를 붙였습니다. 새 세션부터 aigit_ 도구가 보입니다."
                    .to_string()
            } else {
                "Gemini CLI: 봇톡스 도구를 뺐습니다.".to_string()
            })
        }
        _ => Err(CoreError::bad(
            "연결할 수 있는 도구: claude, claude-desktop, codex, antigravity, gemini, cursor, kimi, opencode, hermes",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_unit_rendering_and_mcp_json_backup_work() {
        let dir = std::env::temp_dir().join(format!("bt-svc-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let paths = AppPaths::resolve(Some(dir.clone()), Some(49610));
        let exe = PathBuf::from("/usr/local/bin/bottalks");

        let plist = render_launchd_plist(&exe, &paths, 49610, "com.bottalks", "/usr/bin");
        assert!(plist.contains("<string>com.bottalks.server</string>"));
        assert!(plist.contains("AGENTTALK_PORT"));

        let unit = render_systemd_unit(&exe, &paths, 49610, "/usr/local/bin:/usr/bin");
        assert!(unit.contains("Environment=\"PATH=/usr/local/bin:/usr/bin\""));
        assert!(unit.contains("Environment=\"AGENTTALK_PORT=49610\""));
        assert_eq!(systemd_escape("a%b$c\"d"), "\"a%%b$$c\\\"d\"");

        let vbs = render_windows_vbs_utf16le(&exe, &paths, 49610);
        assert_eq!(&vbs[..2], &[0xFF, 0xFE]);

        // MCP JSON edit creates backup & rejects malformed JSON without touching it
        let mcp_file = dir.join("mcp.json");
        fs::write(&mcp_file, r#"{"mcpServers":{"other":{"command":"x"}}}"#).unwrap();
        edit_mcp_json_file(&mcp_file, "bottalks", "cursor", &exe, &paths, 49610, true).unwrap();
        assert!(PathBuf::from(format!("{}.bak-bottalks", mcp_file.display())).exists());
        assert!(mcp_json_has_entry(&mcp_file, "bottalks"));

        edit_mcp_json_file(&mcp_file, "bottalks", "cursor", &exe, &paths, 49610, false).unwrap();
        assert!(!mcp_json_has_entry(&mcp_file, "bottalks"));

        // Corrupt JSON is refused
        let bad_file = dir.join("bad.json");
        fs::write(&bad_file, "{ invalid json, }").unwrap();
        assert!(
            edit_mcp_json_file(&bad_file, "bottalks", "cursor", &exe, &paths, 49610, true).is_err()
        );
        assert_eq!(fs::read_to_string(&bad_file).unwrap(), "{ invalid json, }");

        let _ = fs::remove_dir_all(&dir);
    }
}
