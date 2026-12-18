#[cfg(any(target_os = "macos", target_os = "linux"))]
use anyhow::bail;
use anyhow::{Context, Result};
use bottalks_core::config::AppPaths;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn service_label(prefix: &str) -> String {
    format!("{prefix}.server")
}

fn user_home() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

#[cfg(any(target_os = "macos", test))]
fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(any(target_os = "macos", test))]
pub fn plist_path(prefix: &str) -> PathBuf {
    user_home()
        .join("Library")
        .join("LaunchAgents")
        .join(format!("{}.plist", service_label(prefix)))
}

#[allow(dead_code)]
pub fn systemd_unit_path(prefix: &str) -> PathBuf {
    user_home()
        .join(".config")
        .join("systemd")
        .join("user")
        .join(format!("{}.service", service_label(prefix)))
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
        let appdata = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| user_home().join("AppData").join("Roaming"));
        appdata
            .join("Microsoft/Windows/Start Menu/Programs/Startup")
            .join(format!("{}.vbs", service_label(prefix)))
            .exists()
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        let _ = prefix;
        false
    }
}

pub fn install_autostart(paths: &AppPaths, port: u16, prefix: &str) -> Result<String> {
    fs::create_dir_all(&paths.home)?;
    let exe = std::env::current_exe().context("bottalks 바이너리 경로를 찾지 못했습니다")?;
    #[cfg(target_os = "macos")]
    let log_file = paths.home.join("server-rust.out");

    #[cfg(target_os = "macos")]
    {
        let p = plist_path(prefix);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent)?;
        }
        let lbl = service_label(prefix);
        let path_env = build_service_path();
        let plist = format!(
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
            path_env = xml_escape(&path_env),
            log = xml_escape(&log_file.to_string_lossy()),
        );
        fs::write(&p, plist)?;
        let uid = unsafe { libc_uid() };
        let _ = Command::new("launchctl")
            .args(["bootout", &format!("gui/{uid}/{lbl}")])
            .output();
        let out = Command::new("launchctl")
            .args(["bootstrap", &format!("gui/{uid}"), &p.to_string_lossy()])
            .output()?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            bail!("launchd 자동 실행 등록 실패: {}", err.trim());
        }
        Ok(format!(
            "대화방 서버(Rust)가 로그인할 때 뜨게 등록했습니다 ({}).",
            p.display()
        ))
    }

    #[cfg(target_os = "linux")]
    {
        let p = systemd_unit_path(prefix);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent)?;
        }
        let lbl = service_label(prefix);
        let unit = format!(
            "[Unit]\nDescription=BotTalkS Rust Server\n\n[Service]\nExecStart=\"{}\" serve --port {} --home \"{}\"\nRestart=on-failure\nRestartSec=30\n\n[Install]\nWantedBy=default.target\n",
            exe.display(),
            port,
            paths.home.display()
        );
        fs::write(&p, unit)?;
        let _ = Command::new("systemctl")
            .args(["--user", "daemon-reload"])
            .output();
        let out = Command::new("systemctl")
            .args(["--user", "enable", "--now", &lbl])
            .output()?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            bail!("systemd 등록 실패: {}", err.trim());
        }
        Ok(format!(
            "대화방 서버(Rust)를 systemd 사용자 서비스로 등록했습니다 ({}).",
            p.display()
        ))
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = (exe, port, prefix);
        Ok("이 운영체제에서는 `bottalks serve`를 직접 실행해 주세요.".to_string())
    }
}

pub fn uninstall_autostart(home: &Path, prefix: &str) -> Result<String> {
    let lbl = service_label(prefix);
    #[cfg(target_os = "macos")]
    {
        let uid = unsafe { libc_uid() };
        let _ = Command::new("launchctl")
            .args(["bootout", &format!("gui/{uid}/{lbl}")])
            .output();
        let _ = fs::remove_file(plist_path(prefix));
    }
    #[cfg(target_os = "linux")]
    {
        let _ = Command::new("systemctl")
            .args(["--user", "disable", "--now", &lbl])
            .output();
        let _ = fs::remove_file(systemd_unit_path(prefix));
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = lbl;
    }
    Ok(format!(
        "자동 실행을 해제했습니다. 대화 기록과 설정은 {}에 그대로 남아 있습니다.",
        home.display()
    ))
}

#[cfg(target_os = "macos")]
fn build_service_path() -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut push = |s: String| {
        if !s.is_empty() && s != "." && !parts.contains(&s) {
            parts.push(s);
        }
    };
    if let Ok(cur) = std::env::var("PATH") {
        for p in cur.split(':') {
            push(p.to_string());
        }
    }
    let home = user_home();
    push(home.join(".local/bin").to_string_lossy().to_string());
    push(home.join(".bottalks/bin").to_string_lossy().to_string());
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

#[cfg(target_os = "macos")]
unsafe fn libc_uid() -> u32 {
    unsafe extern "C" {
        fn getuid() -> u32;
    }
    unsafe { getuid() }
}

pub fn open_browser(url: &str) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        Command::new("open").arg(url).spawn()?;
    }
    #[cfg(target_os = "linux")]
    {
        Command::new("xdg-open").arg(url).spawn()?;
    }
    #[cfg(target_os = "windows")]
    {
        Command::new("cmd").args(["/c", "start", "", url]).spawn()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_escape_and_plist_path_work() {
        assert_eq!(xml_escape("a&b<c>d"), "a&amp;b&lt;c&gt;d");
        let p = plist_path("com.bottalks");
        assert!(p.to_string_lossy().ends_with("com.bottalks.server.plist"));
    }
}
