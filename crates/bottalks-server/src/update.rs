//! Self-update in two halves.
//!
//! The running server downloads and checks the new program and changes nothing that is live.
//! It then `exec`s itself as `apply-update` in the same process id, because launchd and systemd
//! track that id. `apply-update` is still the old code: it backs up, swaps, tries the new program
//! and puts everything back when the new program does not start.

use bottalks_core::auth::write_file_atomic_600;
use bottalks_core::error::CoreError;
use bottalks_core::models::{Room, now_ms};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::str::FromStr;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::sync::{Mutex, OwnedMutexGuard};

use crate::state::{AppState, VERSION};

#[cfg(unix)]
pub use apply::{ApplyUpdate, apply_update};

const REPO: &str = "leecg39/BotTalks";
const CHECKSUMS: &str = "SHA256SUMS.txt";
const FAILURE_NOTE: &str = "update-failed.json";
pub const UPDATE_LOCK: &str = ".update.lock";
/// Replaces both GitHub addresses in debug builds, so the tests can use a local release server.
const TEST_URL: &str = "BOTTALKS_UPDATE_TEST_URL";

const MAX_RELEASE_JSON: u64 = 1 << 20;
const MAX_CHECKSUMS: u64 = 64 << 10;
const MAX_PROGRAM: u64 = 200 << 20;

/// A strict `X.Y.Z`. Download addresses are built from this, never from text in the release JSON.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version([u64; 3]);

impl Version {
    fn running() -> Option<Self> {
        VERSION.parse().ok()
    }
}

impl FromStr for Version {
    type Err = &'static str;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let mut parts = text.split('.');
        let mut numbers = [0; 3];
        for number in &mut numbers {
            *number = parts
                .next()
                .filter(|p| p.bytes().all(|b| b.is_ascii_digit()))
                .filter(|p| *p == "0" || !p.starts_with('0'))
                .and_then(|p| p.parse().ok())
                .ok_or("expected X.Y.Z")?;
        }
        match parts.next() {
            None => Ok(Self(numbers)),
            Some(_) => Err("expected X.Y.Z"),
        }
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let [major, minor, patch] = self.0;
        write!(f, "{major}.{minor}.{patch}")
    }
}

/// The release file for a platform. Windows is absent: a running program cannot be replaced there.
pub fn asset_name(os: &str, arch: &str) -> Option<&'static str> {
    match (os, arch) {
        ("macos", "aarch64") => Some("bottalks-darwin-arm64"),
        ("macos", "x86_64") => Some("bottalks-darwin-x64"),
        ("linux", "x86_64") => Some("bottalks-linux-x64"),
        _ => None,
    }
}

/// How this copy of BotTalkS can be updated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Install {
    Ready {
        asset: &'static str,
        exe: PathBuf,
    },
    /// A developer's build, or `app` is set in the config.
    Pinned,
    /// The owner has to replace the program by hand.
    Manual,
}

impl Install {
    pub fn detect(pinned: bool) -> Self {
        let exe = std::env::current_exe().and_then(fs::canonicalize).ok();
        let asset = asset_name(std::env::consts::OS, std::env::consts::ARCH);
        Self::decide(pinned, asset, exe)
    }

    fn decide(pinned: bool, asset: Option<&'static str>, exe: Option<PathBuf>) -> Self {
        if pinned || exe.as_deref().is_some_and(in_cargo_target) {
            return Self::Pinned;
        }
        match (asset, exe) {
            (Some(asset), Some(exe)) if exe.parent().is_some_and(writable) => {
                Self::Ready { asset, exe }
            }
            _ => Self::Manual,
        }
    }
}

/// Somewhere below `target/debug/` or `target/<triple>/release/`: where cargo puts tests differs
/// between its versions. A folder that merely happens to be called `release` has no such tag.
fn in_cargo_target(exe: &Path) -> bool {
    exe.ancestors().skip(1).any(|dir| {
        (dir.ends_with("debug") || dir.ends_with("release"))
            && dir
                .ancestors()
                .skip(1)
                .take(2)
                .any(|d| d.join("CACHEDIR.TAG").is_file())
    })
}

#[cfg(unix)]
fn writable(dir: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::CString::new(dir.as_os_str().as_bytes())
        .is_ok_and(|dir| unsafe { libc::access(dir.as_ptr(), libc::W_OK | libc::X_OK) } == 0)
}

#[cfg(not(unix))]
fn writable(_dir: &Path) -> bool {
    false
}

/// The part of the server state that belongs to updates.
pub struct Updater {
    pub install: Install,
    /// Set by `run_server`, so the restarted program gets the flags it has now.
    pub start_guest_server: OnceLock<bool>,
    /// Cloned into every in-process agent job. A job can outlive its turn, which ends after 5
    /// minutes, so the rooms alone do not tell whether an agent is still working.
    pub agent_jobs: Arc<()>,
    running: Arc<Mutex<()>>,
}

impl Updater {
    pub fn new(pinned: bool) -> Self {
        Self {
            install: Install::detect(pinned),
            start_guest_server: OnceLock::new(),
            agent_jobs: Arc::new(()),
            running: Arc::new(Mutex::new(())),
        }
    }
}

fn waits_for_an_answer(room: &Room) -> bool {
    room.status != "done"
        && match &room.active {
            Some(active) => !active.is_empty(),
            None => room.turn.is_some(),
        }
}

async fn refuse_while_answering(state: &AppState) -> Result<(), CoreError> {
    if Arc::strong_count(&state.updater.agent_jobs) > 1
        || state.rooms.read().await.values().any(waits_for_an_answer)
    {
        return Err(CoreError::with_code(
            409,
            "upd_answering",
            "에이전트가 답하는 중입니다. 답이 끝난 뒤 다시 눌러 주세요.",
        ));
    }
    Ok(())
}

// ---------- The release on GitHub ----------

#[derive(Debug, Default, PartialEq)]
struct Release {
    /// `None` when the tag is not a strict `vX.Y.Z`.
    version: Option<Version>,
    date: Option<String>,
    assets: Vec<String>,
}

impl Release {
    fn from_json(release: &Value) -> Self {
        let text = |v: &Value, key: &str| v.get(key).and_then(Value::as_str).map(str::to_string);
        Self {
            version: text(release, "tag_name")
                .and_then(|tag| tag.strip_prefix('v')?.parse::<Version>().ok()),
            date: text(release, "published_at"),
            assets: release
                .get("assets")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|asset| text(asset, "name"))
                .collect(),
        }
    }

    /// The version to offer: newer than ours and, when we install it ourselves, complete.
    fn newer(&self, install: &Install, current: Option<Version>) -> Option<Version> {
        let version = self.version.filter(|v| current.is_some_and(|c| *v > c))?;
        let listed = |name: &str| self.assets.iter().any(|a| a == name);
        match install {
            Install::Ready { asset, .. } => (listed(asset) && listed(CHECKSUMS)).then_some(version),
            Install::Manual => Some(version),
            Install::Pinned => None,
        }
    }

    fn describe(&self, install: &Install, current: Option<Version>, failed: Value) -> Value {
        let page = format!("https://github.com/{REPO}/releases");
        json!({
            "manual": *install == Install::Manual,
            "pinned": *install == Install::Pinned,
            "available": self.newer(install, current).is_some(),
            "current": { "version": VERSION },
            "latest": {
                "version": self.version.map(|v| v.to_string()),
                "url": self.version.map_or(page.clone(), |v| format!("{page}/tag/v{v}")),
                "date": self.date,
            },
            "failed": failed,
        })
    }
}

/// The hash on the line for exactly `asset`, as written by `sha256sum`.
fn checksum_of(checksums: &str, asset: &str) -> Option<String> {
    checksums.lines().find_map(|line| {
        let (hash, name) = line.split_at_checked(64)?;
        let name = name
            .strip_prefix("  ")
            .or_else(|| name.strip_prefix(" *"))?;
        (name == asset && hash.bytes().all(|b| b.is_ascii_hexdigit()))
            .then(|| hash.to_ascii_lowercase())
    })
}

struct GitHub {
    client: reqwest::Client,
    api: String,
    site: String,
}

fn is_allowed_github_redirect(url: &reqwest::Url) -> bool {
    let host = url.host_str().unwrap_or("");
    url.scheme() == "https"
        && (host == "github.com"
            || host.ends_with(".github.com")
            || host.ends_with(".githubusercontent.com"))
}

impl GitHub {
    fn new() -> anyhow::Result<Self> {
        let test_url = if cfg!(debug_assertions) {
            std::env::var(TEST_URL).ok()
        } else {
            None
        };
        let redirect_policy = if test_url.is_none() {
            reqwest::redirect::Policy::custom(|attempt| {
                if attempt.previous().len() >= 10 {
                    return attempt.error("too many redirects");
                }
                if is_allowed_github_redirect(attempt.url()) {
                    attempt.follow()
                } else {
                    attempt.error("disallowed redirect host")
                }
            })
        } else {
            reqwest::redirect::Policy::limited(10)
        };
        let client = reqwest::Client::builder()
            .no_proxy()
            .https_only(test_url.is_none())
            .redirect(redirect_policy)
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(Duration::from_secs(30))
            .user_agent("bottalks-updater")
            .build()?;
        Ok(match test_url {
            Some(url) => Self {
                client,
                api: url.clone(),
                site: url,
            },
            None => Self {
                client,
                api: "https://api.github.com".to_string(),
                site: "https://github.com".to_string(),
            },
        })
    }

    /// Streams the body into `out`, and stops once it grows past `limit`.
    async fn fetch(
        &self,
        url: &str,
        limit: u64,
        timeout: Duration,
        mut out: impl FnMut(&[u8]) -> io::Result<()>,
    ) -> anyhow::Result<()> {
        let request = self.client.get(url).timeout(timeout);
        let mut response = request.send().await?.error_for_status()?;
        let mut size = 0;
        while let Some(chunk) = response.chunk().await? {
            size += chunk.len() as u64;
            anyhow::ensure!(size <= limit, "the answer is larger than {limit} bytes");
            out(&chunk)?;
        }
        Ok(())
    }

    async fn fetch_small(&self, url: &str, limit: u64) -> anyhow::Result<Vec<u8>> {
        let mut body = Vec::new();
        self.fetch(url, limit, Duration::from_secs(20), |chunk| {
            body.extend_from_slice(chunk);
            Ok(())
        })
        .await?;
        Ok(body)
    }

    async fn latest(&self) -> anyhow::Result<Release> {
        let url = format!("{}/repos/{REPO}/releases/latest", self.api);
        let body = self.fetch_small(&url, MAX_RELEASE_JSON).await?;
        Ok(Release::from_json(&serde_json::from_slice(&body)?))
    }

    fn asset_url(&self, version: Version, asset: &str) -> String {
        format!("{}/{REPO}/releases/download/v{version}/{asset}", self.site)
    }
}

async fn latest_release() -> Result<(GitHub, Release), CoreError> {
    let found = async {
        let github = GitHub::new()?;
        let release = github.latest().await?;
        anyhow::Ok((github, release))
    };
    found.await.map_err(|e| {
        tracing::warn!(error = %e, "could not read the latest release");
        CoreError::with_code(
            502,
            "upd_check",
            "새 버전을 확인하지 못했습니다. 잠시 후 다시 시도해 주세요.",
        )
    })
}

// ---------- The note about a failed update ----------

fn write_failure_note(home: &Path, version: Version) {
    let note = json!({ "version": version.to_string(), "at": now_ms() });
    if let Err(e) = write_file_atomic_600(&home.join(FAILURE_NOTE), note.to_string().as_bytes()) {
        tracing::error!(error = %e, "could not save the note about the failed update");
    }
}

/// The note, while it still matters: once that version or a newer one runs, it is history.
fn read_failure_note(home: &Path, current: Option<Version>) -> Value {
    let read = || {
        let note: Value = serde_json::from_slice(&fs::read(home.join(FAILURE_NOTE)).ok()?).ok()?;
        let version: Version = note.get("version")?.as_str()?.parse().ok()?;
        let at = note.get("at")?.as_i64()?;
        (version > current?).then(|| json!({ "version": version.to_string(), "at": at }))
    };
    read().unwrap_or(Value::Null)
}

// ---------- What the running server does ----------

/// `GET /api/setup/update`
pub async fn status(state: &AppState) -> Result<Value, CoreError> {
    let install = &state.updater.install;
    let current = Version::running();
    if *install == Install::Pinned {
        return Ok(Release::default().describe(install, current, Value::Null));
    }
    let (_, release) = latest_release().await?;
    let failed = read_failure_note(&state.paths.home, current);
    Ok(release.describe(install, current, failed))
}

/// `POST /api/setup/update`. The work runs in its own task: a closed browser drops this future.
pub async fn start(state: Arc<AppState>) -> Result<Value, CoreError> {
    tokio::spawn(prepare(state))
        .await
        .unwrap_or_else(|e| Err(CoreError::internal(format!("update task failed: {e}"))))
}

async fn prepare(state: Arc<AppState>) -> Result<Value, CoreError> {
    let (asset, exe) = match state.updater.install.clone() {
        Install::Ready { asset, exe } => (asset, exe),
        Install::Pinned => {
            return Err(CoreError::with_code(
                409,
                "upd_pinned",
                "개발용으로 고정된 설치라 앱 안에서 업데이트하지 않습니다.",
            ));
        }
        Install::Manual => {
            return Err(CoreError::with_code(
                409,
                "upd_manual",
                "이 설치는 앱 안에서 업데이트할 수 없습니다. GitHub Releases에서 최신 버전을 받아 교체해 주세요.",
            ));
        }
    };
    let Ok(running) = state.updater.running.clone().try_lock_owned() else {
        return Err(CoreError::with_code(
            409,
            "upd_busy",
            "이미 업데이트하고 있습니다. 잠시 후 다시 확인해 주세요.",
        ));
    };
    refuse_while_answering(&state).await?;
    let (github, release) = latest_release().await?;
    let Some(version) = release.newer(&state.updater.install, Version::running()) else {
        return Err(CoreError::with_code(
            409,
            "upd_latest",
            "설치할 새 버전이 없습니다.",
        ));
    };
    let staged = download(&github, version, asset, &exe).await?;
    if !reports_version(&staged.0, version).await {
        return Err(CoreError::with_code(
            502,
            "upd_start",
            "내려받은 프로그램이 이 컴퓨터에서 실행되지 않아 설치하지 않았습니다. 지금 버전은 그대로입니다.",
        ));
    }
    refuse_while_answering(&state).await?;
    tokio::spawn(hand_over(state, exe, staged, version, running));
    Ok(json!({
        "ok": true,
        "from": { "version": VERSION },
        "to": { "version": version.to_string() },
        "pid": std::process::id(),
    }))
}

/// A downloaded program next to the current one. Dropping it removes the file.
struct Staged(PathBuf);

impl Drop for Staged {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

impl Staged {
    fn create(exe: &Path) -> io::Result<(Self, File)> {
        let (Some(dir), Some(name)) = (exe.parent(), exe.file_name()) else {
            return Err(io::ErrorKind::InvalidInput.into());
        };
        for entry in fs::read_dir(dir)?.flatten() {
            if is_staged_name(name, &entry.file_name()) {
                let _ = fs::remove_file(entry.path());
            }
        }
        let mut staged = staged_prefix(name);
        staged.push(hex::encode(rand::random::<[u8; 8]>()));
        let staged = Self(dir.join(staged));
        let file = create_new(&staged.0, 0o600)?;
        Ok((staged, file))
    }
}

fn staged_prefix(exe_name: &OsStr) -> OsString {
    let mut prefix = OsString::from(".");
    prefix.push(exe_name);
    prefix.push(".update-");
    prefix
}

fn is_staged_name(exe_name: &OsStr, name: &OsStr) -> bool {
    name.as_encoded_bytes()
        .strip_prefix(staged_prefix(exe_name).as_encoded_bytes())
        .is_some_and(|id| {
            id.len() == 16
                && id
                    .iter()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b))
        })
}

/// Creates a file that did not exist, with exactly these permissions whatever the umask is.
fn create_new(path: &Path, mode: u32) -> io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(mode);
    }
    let file = opts.open(path)?;
    set_mode(&file, mode)?;
    Ok(file)
}

#[cfg(unix)]
fn set_mode(file: &File, mode: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    file.set_permissions(fs::Permissions::from_mode(mode))
}

#[cfg(not(unix))]
fn set_mode(_file: &File, _mode: u32) -> io::Result<()> {
    Ok(())
}

async fn download(
    github: &GitHub,
    version: Version,
    asset: &str,
    exe: &Path,
) -> Result<Staged, CoreError> {
    let not_downloaded = |e: anyhow::Error| {
        tracing::warn!(error = %e, "could not download the new version");
        CoreError::with_code(
            502,
            "upd_download",
            "새 버전을 내려받지 못했습니다. 지금 버전은 그대로입니다.",
        )
    };
    let bad_checksum = || {
        CoreError::with_code(
            502,
            "upd_checksum",
            "내려받은 파일이 배포된 파일과 달라 설치하지 않았습니다. 지금 버전은 그대로입니다.",
        )
    };

    let checksums = github
        .fetch_small(&github.asset_url(version, CHECKSUMS), MAX_CHECKSUMS)
        .await
        .map_err(not_downloaded)?;
    let expected =
        checksum_of(&String::from_utf8_lossy(&checksums), asset).ok_or_else(bad_checksum)?;

    let (staged, mut file) = Staged::create(exe).map_err(|e| not_downloaded(e.into()))?;
    let mut hash = Sha256::new();
    github
        .fetch(
            &github.asset_url(version, asset),
            MAX_PROGRAM,
            Duration::from_secs(15 * 60),
            |chunk| {
                hash.update(chunk);
                file.write_all(chunk)
            },
        )
        .await
        .map_err(not_downloaded)?;
    if hex::encode(hash.finalize()) != expected {
        return Err(bad_checksum());
    }
    set_mode(&file, 0o755).map_err(|e| not_downloaded(e.into()))?;
    // The file must also be closed here: a program that is open for writing cannot be started.
    tokio::task::spawn_blocking(move || file.sync_all())
        .await
        .map_err(anyhow::Error::from)
        .and_then(|saved| Ok(saved?))
        .map_err(not_downloaded)?;
    Ok(staged)
}

/// Runs the program with `--version`: it has to start here and be the version it was sold as.
async fn reports_version(program: &Path, version: Version) -> bool {
    use tokio::io::AsyncReadExt;
    const MAX_VERSION_OUT: u64 = 64 << 10;

    let run = async {
        let mut command = tokio::process::Command::new(program);
        command
            .arg("--version")
            .env_clear()
            .current_dir(std::env::temp_dir())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        for key in ["PATH", "HOME", "SystemRoot", "SYSTEMDRIVE"] {
            if let Ok(val) = std::env::var(key) {
                command.env(key, val);
            }
        }
        // Another thread that starts a process holds a copy of our closed file for a moment.
        let mut child = loop {
            match command.spawn() {
                Err(e) if e.kind() == io::ErrorKind::ExecutableFileBusy => {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                done => break done?,
            }
        };
        let mut stdout_buf = Vec::new();
        if let Some(stdout) = child.stdout.take() {
            let mut limited = stdout.take(MAX_VERSION_OUT);
            limited.read_to_end(&mut stdout_buf).await?;
        }
        let status = child.wait().await?;
        io::Result::Ok((status, stdout_buf))
    };
    // macOS checks a program that it has not seen before, which can take a while.
    match tokio::time::timeout(Duration::from_secs(30), run).await {
        Ok(Ok((status, stdout))) => {
            let said = String::from_utf8_lossy(&stdout);
            let as_expected = status.success() && said.trim_end() == format!("bottalks {version}");
            if !as_expected {
                tracing::warn!(status = %status, "the downloaded program is not {version}");
            }
            as_expected
        }
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "the downloaded program does not start");
            false
        }
        Err(_) => {
            tracing::warn!("the downloaded program does not answer --version");
            false
        }
    }
}

/// Replaces this process with `apply-update`, a moment after the browser got its answer.
/// `_running` stays locked until then, so no second update can start.
async fn hand_over(
    state: Arc<AppState>,
    exe: PathBuf,
    staged: Staged,
    version: Version,
    _running: OwnedMutexGuard<()>,
) {
    tokio::time::sleep(Duration::from_millis(500)).await;
    let home = &state.paths.home;
    state.store.checkpoint_wal();
    let lock_path = home.join(UPDATE_LOCK);
    if let Err(e) = write_file_atomic_600(&lock_path, now_ms().to_string().as_bytes()) {
        tracing::warn!(error = %e, "could not write update lock marker");
    }
    let mut args: Vec<OsString> = vec![
        "apply-update".into(),
        "--home".into(),
        std::path::absolute(home)
            .unwrap_or_else(|_| home.clone())
            .into(),
        "--port".into(),
        state.port.to_string().into(),
        "--exe".into(),
        exe.clone().into(),
        "--staged".into(),
        staged.0.clone().into(),
        "--to".into(),
        version.to_string().into(),
    ];
    if state.updater.start_guest_server.get() == Some(&false) {
        args.push("--no-guest".into());
    }
    if !state.enable_builtin_runners {
        args.push("--no-builtin-runners".into());
    }
    tracing::info!("restarting to install BotTalkS {version}");
    let e = exec(&exe, &args);
    let _ = fs::remove_file(&lock_path);
    tracing::error!(error = %e, "could not start the update; this server keeps running");
    write_failure_note(home, version);
}

/// Becomes `program` in this process id. It only returns when that is not possible.
#[cfg(unix)]
fn exec(program: &Path, args: &[OsString]) -> io::Error {
    use std::os::unix::process::CommandExt;
    std::process::Command::new(program).args(args).exec()
}

#[cfg(not(unix))]
fn exec(_program: &Path, _args: &[OsString]) -> io::Error {
    io::ErrorKind::Unsupported.into()
}

// ---------- What `apply-update` does, with no server running ----------

#[cfg(unix)]
mod apply {
    use super::{Version, create_new, exec, set_mode, write_failure_note};
    use crate::state::VERSION;
    use anyhow::{Context, bail};
    use serde_json::Value;
    use std::ffi::OsString;
    use std::fs::{self, File};
    use std::io;
    use std::net::TcpListener;
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    use std::path::{Path, PathBuf};
    use std::process::Stdio;
    use std::time::Duration;
    use tokio::process::{Child, Command};
    use tokio::signal::unix::{SignalKind, signal};
    use tokio::sync::watch;

    const DATABASE: &str = "bottalks.db";
    const BACKUPS_KEPT: usize = 3;

    pub struct ApplyUpdate {
        pub home: PathBuf,
        pub port: u16,
        pub exe: PathBuf,
        pub staged: PathBuf,
        pub version: Version,
        pub no_guest: bool,
        pub no_builtin_runners: bool,
    }

    impl ApplyUpdate {
        fn previous(&self) -> PathBuf {
            let mut previous = self.exe.clone().into_os_string();
            previous.push(".prev");
            previous.into()
        }

        fn serve_args(&self) -> Vec<OsString> {
            let mut args: Vec<OsString> = vec![
                "serve".into(),
                "--port".into(),
                self.port.to_string().into(),
                "--home".into(),
                self.home.clone().into(),
            ];
            if self.no_guest {
                args.push("--no-guest".into());
            }
            if self.no_builtin_runners {
                args.push("--no-builtin-runners".into());
            }
            args
        }
    }

    /// Installs the staged program, or leaves everything as it was, and then becomes the server
    /// again. It returns only when it was asked to stop, or when no program can be started.
    pub async fn apply_update(update: ApplyUpdate) -> anyhow::Result<()> {
        let stop = stop_requests()?;
        let mut installed = install(&update, &stop).await;
        loop {
            match &installed {
                Ok(_) => {
                    tracing::info!("BotTalkS {} is installed", update.version);
                    let _ = fs::remove_file(update.home.join(super::FAILURE_NOTE));
                }
                Err(e) => {
                    tracing::error!("BotTalkS {} was not installed: {e:#}", update.version);
                    let _ = fs::remove_file(&update.staged);
                    write_failure_note(&update.home, update.version);
                }
            }
            remove_old_backups(&update.home);
            if *stop.borrow() {
                let _ = fs::remove_file(update.home.join(super::UPDATE_LOCK));
                return Ok(());
            }
            let e = exec(&update.exe, &update.serve_args());
            match installed {
                Ok(backup) => {
                    put_back(&update, &backup).await;
                    installed = Err(anyhow::Error::new(e).context("it could not be started again"));
                }
                Err(_) => {
                    let _ = fs::remove_file(update.home.join(super::UPDATE_LOCK));
                    return Err(e).context("could not start the previous program");
                }
            }
        }
    }

    /// Returns the folder of the backup, once the new program has proved that it starts.
    async fn install(
        update: &ApplyUpdate,
        stop: &watch::Receiver<bool>,
    ) -> anyhow::Result<PathBuf> {
        // Every `bottalks mcp` client starts a server when nobody listens on the port. Such a
        // server would open the data while it is copied, and take the port from the new program.
        let port = hold_port(update.port).await.context("the port is in use")?;
        let backup = back_up(update).context("could not back up the data")?;
        if *stop.borrow() {
            bail!("asked to stop");
        }
        swap(update).context("could not replace the program")?;
        drop(port);
        if let Err(e) = try_new_program(update, stop.clone()).await {
            put_back(update, &backup).await;
            return Err(e);
        }
        Ok(backup)
    }

    fn stop_requests() -> io::Result<watch::Receiver<bool>> {
        let (tx, rx) = watch::channel(false);
        let mut terminate = signal(SignalKind::terminate())?;
        let mut interrupt = signal(SignalKind::interrupt())?;
        tokio::spawn(async move {
            tokio::select! {
                _ = terminate.recv() => {}
                _ = interrupt.recv() => {}
            }
            let _ = tx.send(true);
            // Keep the sender: a closed channel would look like a request to stop.
            std::future::pending::<()>().await;
        });
        Ok(rx)
    }

    async fn hold_port(port: u16) -> io::Result<TcpListener> {
        let mut tries = 0;
        loop {
            match TcpListener::bind(("127.0.0.1", port)) {
                Err(e) if e.kind() == io::ErrorKind::AddrInUse && tries < 20 => {
                    tries += 1;
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                done => return done,
            }
        }
    }

    // ---------- Data ----------

    fn back_up(update: &ApplyUpdate) -> io::Result<PathBuf> {
        let mut folder = fs::DirBuilder::new();
        folder.recursive(true).mode(0o700);
        let backups = update.home.join("backups");
        folder.create(&backups)?;
        let stamp = chrono::Utc::now().format("%Y%m%d-%H%M%S%3f");
        let backup = backups.join(format!("pre-update-{VERSION}-{stamp}"));
        folder.recursive(false).create(&backup)?;
        copy_data(update, &backup).inspect_err(|_| {
            let _ = fs::remove_dir_all(&backup);
        })?;
        Ok(backup)
    }

    fn copy_data(update: &ApplyUpdate, backup: &Path) -> io::Result<()> {
        // The program can live in the data folder. It has its own way back.
        let programs =
            [&update.exe, &update.staged, &update.previous()].map(|p| p.canonicalize().ok());
        for entry in fs::read_dir(&update.home)? {
            let entry = entry?;
            let (path, name) = (entry.path(), entry.file_name());
            let ending = name.to_string_lossy();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if [".log", ".pid", "-shm"].iter().any(|e| ending.ends_with(e))
                || ending.starts_with(".open-redirect-")
                || ending == super::UPDATE_LOCK
                || !meta.file_type().is_file()
                || programs.contains(&path.canonicalize().ok())
            {
                continue;
            }
            let mut to = create_new(&backup.join(&name), 0o600)?;
            io::copy(&mut File::open(&path)?, &mut to)?;
        }
        Ok(())
    }

    fn restore_data(home: &Path, backup: &Path) -> io::Result<()> {
        // These belong to the database that is about to be replaced, and would be replayed into it.
        for sidecar in ["-wal", "-shm"] {
            match fs::remove_file(home.join(format!("{DATABASE}{sidecar}"))) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        for entry in fs::read_dir(backup)? {
            let entry = entry?;
            let target = home.join(entry.file_name());
            let target_meta = fs::symlink_metadata(&target).ok();
            let mode = match &target_meta {
                Some(m) if m.file_type().is_file() => m.permissions().mode() & 0o777,
                _ => 0o600,
            };
            if target_meta.is_some_and(|m| m.file_type().is_symlink()) {
                fs::remove_file(&target)?;
            }
            let mut beside = OsString::from(".");
            beside.push(entry.file_name());
            beside.push(".restore-");
            beside.push(hex::encode(rand::random::<[u8; 8]>()));
            let beside = home.join(beside);
            let mut to = create_new(&beside, 0o600)?;
            io::copy(&mut File::open(entry.path())?, &mut to)?;
            set_mode(&to, mode)?;
            to.sync_all()?;
            fs::rename(&beside, &target)?;
        }
        Ok(())
    }

    /// The time of a `pre-update-X.Y.Z-YYYYMMDD-HHMMSSmmm` folder; `None` for any other name.
    fn backup_time(name: &str) -> Option<&str> {
        let (version, time) = name.strip_prefix("pre-update-")?.split_once('-')?;
        version.parse::<Version>().ok()?;
        let (day, clock) = time.split_once('-')?;
        let digits = |s: &str, len| s.len() == len && s.bytes().all(|b| b.is_ascii_digit());
        (digits(day, 8) && digits(clock, 9)).then_some(time)
    }

    fn remove_old_backups(home: &Path) {
        let Ok(entries) = fs::read_dir(home.join("backups")) else {
            return;
        };
        let mut backups: Vec<(String, PathBuf)> = entries
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .filter_map(|e| Some((backup_time(e.file_name().to_str()?)?.to_string(), e.path())))
            .collect();
        backups.sort();
        backups.reverse();
        for (_, backup) in backups.into_iter().skip(BACKUPS_KEPT) {
            if let Err(e) = fs::remove_dir_all(&backup) {
                tracing::warn!(error = %e, "could not remove an old backup");
            }
        }
    }

    // ---------- Program ----------

    /// The program file is replaced by a rename and never written to: macOS kills a signed program
    /// that changes in place.
    fn swap(update: &ApplyUpdate) -> io::Result<()> {
        let previous = update.previous();
        match fs::remove_file(&previous) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        if fs::hard_link(&update.exe, &previous).is_err() {
            fs::copy(&update.exe, &previous)?;
        }
        fs::rename(&update.staged, &update.exe)
    }

    async fn put_back(update: &ApplyUpdate, backup: &Path) {
        if let Err(e) = fs::rename(update.previous(), &update.exe) {
            tracing::error!(error = %e, "could not put the previous program back");
        }
        // Somebody else's server on this port works with these files now; do not change them.
        let restored = match hold_port(update.port).await {
            Ok(_port) => restore_data(&update.home, backup),
            Err(e) => Err(e),
        };
        if let Err(e) = restored {
            tracing::error!(error = %e, backup = %backup.display(), "could not put the data back");
        }
    }

    /// Starts the new program as a server, and stops it again as soon as it answers.
    async fn try_new_program(
        update: &ApplyUpdate,
        mut stop: watch::Receiver<bool>,
    ) -> anyhow::Result<()> {
        let mut child = Command::new(&update.exe)
            .args(update.serve_args())
            .arg("--trial")
            .stdin(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .context("the new program does not start")?;
        let pid = child.id();
        let tried = tokio::select! {
            answered = answers(update, pid) => answered,
            status = child.wait() => match status {
                Ok(status) => Err(anyhow::anyhow!("the new program ended early: {status}")),
                Err(e) => Err(e.into()),
            },
            _ = stop.wait_for(|stop| *stop) => Err(anyhow::anyhow!("asked to stop")),
            _ = tokio::time::sleep(Duration::from_secs(45)) => {
                Err(anyhow::anyhow!("the new program did not answer in 45 seconds"))
            }
        };
        stop_child(&mut child).await;
        tried
    }

    /// Waits until the new program itself, and no other server, answers on our port.
    async fn answers(update: &ApplyUpdate, pid: Option<u32>) -> anyhow::Result<()> {
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(2))
            .build()?;
        let url = format!("http://127.0.0.1:{}/api/hello", update.port);
        let (version, pid) = (update.version.to_string(), pid.map(u64::from));
        loop {
            if let Ok(response) = client.get(&url).send().await
                && let Ok(hello) = response.json::<Value>().await
                && hello.get("version").and_then(Value::as_str) == Some(&version)
                && hello.get("pid").and_then(Value::as_u64) == pid
            {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    async fn stop_child(child: &mut Child) {
        if let Some(pid) = child.id() {
            unsafe {
                libc::kill(pid as libc::pid_t, libc::SIGTERM);
            }
        }
        if tokio::time::timeout(Duration::from_secs(3), child.wait())
            .await
            .is_err()
        {
            let _ = child.kill().await;
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn only_our_own_backups_have_a_time() {
            assert_eq!(
                backup_time("pre-update-2.1.0-20261229-104417123"),
                Some("20261229-104417123")
            );
            for other in [
                "pre-rust-20261229-104417",
                "pre-update-2.1.0",
                "pre-update-2.1.0-20261229",
                "pre-update-2.1-20261229-104417123",
                "pre-update-2.1.0-20261229-104417123-mine",
                "pre-update-2.1.0-2026122x-104417123",
            ] {
                assert_eq!(backup_time(other), None, "{other}");
            }
        }

        #[test]
        fn copy_and_restore_data_refuse_symlinks_and_temp_markers() {
            use std::os::unix::fs::symlink;
            let root = std::env::temp_dir().join(format!("bt-upd-sec-{}", uuid::Uuid::new_v4()));
            let home = root.join("home");
            let backup = root.join("backup");
            let outside = root.join("outside.txt");
            fs::create_dir_all(&home).unwrap();
            fs::create_dir_all(&backup).unwrap();
            fs::write(&outside, "secret-outside").unwrap();
            fs::write(home.join("config.json"), "{\"ok\":1}").unwrap();
            fs::write(home.join(".open-redirect-tmp"), "tmp").unwrap();
            fs::write(home.join(super::super::UPDATE_LOCK), "12345").unwrap();
            symlink(&outside, home.join("leak.json")).unwrap();

            let upd = ApplyUpdate {
                home: home.clone(),
                port: 0,
                exe: root.join("bottalks"),
                staged: root.join("bottalks.staged"),
                version: "2.3.0".parse().unwrap(),
                no_guest: true,
                no_builtin_runners: true,
            };
            copy_data(&upd, &backup).unwrap();
            assert!(backup.join("config.json").is_file());
            assert!(!backup.join("leak.json").exists());
            assert!(!backup.join(".open-redirect-tmp").exists());
            assert!(!backup.join(super::super::UPDATE_LOCK).exists());

            // Replace target with symlink pointing outside before restore; restore must unlink
            // the symlink and never overwrite the outside file.
            fs::remove_file(home.join("config.json")).unwrap();
            symlink(&outside, home.join("config.json")).unwrap();
            restore_data(&home, &backup).unwrap();
            assert_eq!(fs::read_to_string(&outside).unwrap(), "secret-outside");
            assert!(
                !fs::symlink_metadata(home.join("config.json"))
                    .unwrap()
                    .file_type()
                    .is_symlink()
            );
            assert_eq!(
                fs::read_to_string(home.join("config.json")).unwrap(),
                "{\"ok\":1}"
            );
            fs::remove_dir_all(&root).unwrap();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn github_redirect_policy_allows_only_https_github_hosts() {
        for ok in [
            "https://github.com/leecg39/BotTalks/releases/download/v2.3.0/bottalks-darwin-arm64",
            "https://api.github.com/repos/leecg39/BotTalks/releases/latest",
            "https://objects.githubusercontent.com/github-production-release-asset/foo",
            "https://release-assets.githubusercontent.com/bar",
        ] {
            assert!(
                is_allowed_github_redirect(&reqwest::Url::parse(ok).unwrap()),
                "{ok}"
            );
        }
        for bad in [
            "http://github.com/leecg39/BotTalks",
            "https://evil-github.com/payload",
            "https://github.com.evil.test/payload",
            "https://127.0.0.1:8080/ssrf",
            "https://169.254.169.254/latest/meta-data/",
        ] {
            assert!(
                !is_allowed_github_redirect(&reqwest::Url::parse(bad).unwrap()),
                "{bad}"
            );
        }
    }

    fn version(text: &str) -> Version {
        text.parse().unwrap()
    }

    fn ready() -> Install {
        Install::Ready {
            asset: "bottalks-linux-x64",
            exe: PathBuf::from("/opt/bottalks/bottalks"),
        }
    }

    #[test]
    fn versions_are_strict_and_compare_as_numbers() {
        assert!(version("2.10.0") > version("2.9.9"));
        assert!(version("10.0.0") > version("9.99.99"));
        assert_eq!(version("0.1.20").to_string(), "0.1.20");
        for bad in [
            "",
            "2",
            "2.1",
            "2.1.0.1",
            "v2.1.0",
            "2.1.0-rc1",
            "2.01.0",
            "+2.1.0",
            "2..0",
            " 2.1.0",
            "2.1.0/../x",
            "99999999999999999999.0.0",
        ] {
            assert!(bad.parse::<Version>().is_err(), "{bad:?}");
        }
        assert!(
            Version::running().is_some(),
            "a release must know its own version"
        );
    }

    #[test]
    fn the_checksum_comes_from_the_exact_line() {
        let (a, b) = ("a".repeat(64), "B".repeat(64));
        let list = format!(
            "{a}  bottalks-linux-x64.old\n{a}  dist/bottalks-linux-x64\n{b}  bottalks-linux-x64\n{a} *bottalks-darwin-x64\nshort  bottalks-win32-x64.exe\n"
        );
        assert_eq!(
            checksum_of(&list, "bottalks-linux-x64"),
            Some("b".repeat(64))
        );
        assert_eq!(checksum_of(&list, "bottalks-darwin-x64"), Some(a));
        assert_eq!(checksum_of(&list, "bottalks-darwin-arm64"), None);
        assert_eq!(checksum_of(&list, "bottalks-win32-x64.exe"), None);
        let not_hex = format!("{}  bottalks-linux-x64", "z".repeat(64));
        assert_eq!(checksum_of(&not_hex, "bottalks-linux-x64"), None);
    }

    #[test]
    fn a_release_is_offered_only_when_it_can_be_installed() {
        let release = |tag: &str, assets: &[&str]| {
            Release::from_json(&json!({
                "tag_name": tag,
                "html_url": "https://example.com/elsewhere",
                "published_at": "2026-12-29T01:02:03Z",
                "assets": assets.iter().map(|a| json!({ "name": a })).collect::<Vec<_>>(),
            }))
        };
        let now = Some(version("2.1.0"));
        let full = ["bottalks-linux-x64", CHECKSUMS];

        let new = release("v2.2.0", &full);
        assert_eq!(
            new.describe(&ready(), now, Value::Null),
            json!({
                "manual": false, "pinned": false, "available": true,
                "current": { "version": VERSION },
                "latest": {
                    "version": "2.2.0",
                    "url": "https://github.com/leecg39/BotTalks/releases/tag/v2.2.0",
                    "date": "2026-12-29T01:02:03Z",
                },
                "failed": null,
            })
        );
        for (tag, assets) in [
            ("v2.1.0", &full[..]),
            ("v2.0.9", &full[..]),
            ("2.2.0", &full[..]),
            ("v2.2.0-rc1", &full[..]),
            ("v2.2.0", &full[..1]),
            ("v2.2.0", &full[1..]),
        ] {
            assert_eq!(
                release(tag, assets).newer(&ready(), now),
                None,
                "{tag} {assets:?}"
            );
        }

        let bare = release("v2.2.0", &[]);
        assert_eq!(
            bare.newer(&Install::Manual, now),
            Some(version("2.2.0")),
            "a manual install only has to know about it"
        );
        assert_eq!(new.newer(&Install::Pinned, now), None);

        let odd = release("nightly", &full).describe(&Install::Manual, now, Value::Null);
        assert_eq!(odd["latest"]["version"], Value::Null);
        assert_eq!(
            odd["latest"]["url"],
            "https://github.com/leecg39/BotTalks/releases"
        );
    }

    #[test]
    fn only_leftover_downloads_match_the_staged_name() {
        let exe = OsStr::new("bottalks");
        assert!(is_staged_name(
            exe,
            OsStr::new(".bottalks.update-0123456789abcdef")
        ));
        for other in [
            "bottalks",
            "bottalks.prev",
            ".bottalks.update-",
            ".bottalks.update-0123456789abcdeg",
            ".bottalks.update-0123456789abcdef0",
            ".other.update-0123456789abcdef",
        ] {
            assert!(!is_staged_name(exe, OsStr::new(other)), "{other}");
        }
    }

    #[test]
    fn a_room_waits_for_an_answer_until_it_is_done() {
        let room = |extra: Value| -> Room {
            let mut room =
                json!({ "id": "r", "status": "open", "people": [], "msgs": [], "active": null });
            room.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            serde_json::from_value(room).unwrap()
        };
        assert!(!waits_for_an_answer(&room(json!({}))));
        assert!(!waits_for_an_answer(&room(json!({ "active": {} }))));
        assert!(waits_for_an_answer(&room(json!({ "active": { "p": 1 } }))));
        assert!(waits_for_an_answer(&room(json!({ "turn": "p" }))));
        assert!(!waits_for_an_answer(&room(
            json!({ "turn": "p", "active": {} })
        )));
        assert!(!waits_for_an_answer(&room(
            json!({ "active": { "p": 1 }, "status": "done" })
        )));
    }

    #[test]
    fn a_failure_is_forgotten_once_that_version_runs() {
        let home = temp_dir();
        let now = Some(version("2.1.0"));
        assert_eq!(read_failure_note(&home, now), Value::Null);
        write_failure_note(&home, version("2.2.0"));
        let note = read_failure_note(&home, now);
        assert_eq!(note["version"], "2.2.0");
        assert!(note["at"].as_i64().unwrap() > 0);
        assert_eq!(
            read_failure_note(&home, Some(version("2.2.0"))),
            Value::Null
        );
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn a_platform_without_a_release_file_is_updated_by_hand() {
        assert_eq!(asset_name("windows", "x86_64"), None);
        assert_eq!(asset_name("linux", "aarch64"), None);
        let exe = std::env::temp_dir().join("bottalks");
        assert_eq!(
            Install::decide(false, None, Some(exe.clone())),
            Install::Manual
        );
        assert_eq!(
            Install::decide(false, asset_name("linux", "x86_64"), None),
            Install::Manual
        );
        assert_eq!(Install::decide(true, None, Some(exe)), Install::Pinned);
        assert_eq!(
            Install::detect(false),
            Install::Pinned,
            "this test runs from a cargo target folder"
        );
    }

    #[cfg(unix)]
    #[test]
    fn the_folder_of_the_program_decides_how_it_is_updated() {
        let root = temp_dir();
        let asset = asset_name("linux", "x86_64");
        let decide = |folder: &str| {
            let folder = root.join(folder);
            fs::create_dir_all(&folder).unwrap();
            Install::decide(false, asset, Some(folder.join("bottalks")))
        };
        assert!(matches!(decide("release"), Install::Ready { .. }));
        assert_eq!(decide("folder/that/is/fine"), {
            let exe = root.join("folder/that/is/fine/bottalks");
            Install::Ready {
                asset: "bottalks-linux-x64",
                exe,
            }
        });

        fs::create_dir_all(root.join("target")).unwrap();
        fs::write(root.join("target/CACHEDIR.TAG"), "").unwrap();
        for built in [
            "target/debug",
            "target/release",
            "target/debug/deps",
            "target/debug/build/bottalks-cli/0123/out",
            "target/x86_64-unknown-linux-musl/release",
        ] {
            assert_eq!(decide(built), Install::Pinned, "{built}");
        }
        assert!(matches!(decide("target/other"), Install::Ready { .. }));

        // Root may write anywhere, so there is no folder to refuse in a root container.
        if unsafe { libc::geteuid() } != 0 {
            assert_eq!(
                Install::decide(false, asset, Some(PathBuf::from("/bottalks"))),
                Install::Manual
            );
        }
        fs::remove_dir_all(root).unwrap();
    }

    fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("bottalks-update-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }
}
