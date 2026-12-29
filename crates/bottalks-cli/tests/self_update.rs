//! The whole one-button update, with a copy of the built program and a local release server.
//! The address of that server is only read in debug builds.
#![cfg(all(unix, debug_assertions))]

use axum::Router;
use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use axum::routing::get;
use bottalks_core::models::Room;
use bottalks_core::store::Store;
use bottalks_server::update::asset_name;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const NEW: &str = "99.0.0";
const OLD: &str = env!("CARGO_PKG_VERSION");

/// A program that another test is still copying cannot be started, so these run one by one.
static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

type Files = Arc<Mutex<HashMap<&'static str, Vec<u8>>>>;

struct App {
    dir: PathBuf,
    home: PathBuf,
    exe: PathBuf,
    port: u16,
    serve: Command,
    server: Child,
    token: String,
    files: Files,
    http: reqwest::Client,
}

impl Drop for App {
    fn drop(&mut self) {
        // The process id never changes, so this also stops whatever program took over.
        let _ = self.server.kill();
        let _ = self.server.wait();
        if std::thread::panicking() {
            let log = fs::read_to_string(self.dir.join("server.txt")).unwrap_or_default();
            eprintln!("--- server ---\n{log}");
        }
        let _ = fs::remove_dir_all(&self.dir);
    }
}

impl App {
    /// `None` on a platform without a release file, where the app does not update itself.
    async fn start() -> Option<Self> {
        asset_name(std::env::consts::OS, std::env::consts::ARCH)?;
        let dir = std::env::temp_dir().join(format!("bottalks-update-{}", uuid::Uuid::new_v4()));
        let (home, bin, tools) = (dir.join("data"), dir.join("bin"), dir.join("tools"));
        for folder in [&home, &bin, &tools] {
            fs::create_dir_all(folder).unwrap();
        }
        let claude = tools.join("claude");
        fs::write(&claude, "#!/bin/sh\nsleep 2\necho finally\n").unwrap();
        fs::set_permissions(&claude, fs::Permissions::from_mode(0o755)).unwrap();
        let exe = bin.join("bottalks");
        fs::copy(env!("CARGO_BIN_EXE_bottalks"), &exe).unwrap();

        let files = Files::default();
        let releases = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let release_url = format!("http://{}", releases.local_addr().unwrap());
        let router = Router::new()
            .route("/repos/leecg39/BotTalks/releases/latest", get(latest))
            .route(
                "/leecg39/BotTalks/releases/download/v99.0.0/{file}",
                get(download),
            )
            .with_state(files.clone());
        tokio::spawn(async move { axum::serve(releases, router).await });

        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .and_then(|l| l.local_addr())
            .unwrap()
            .port();
        let mut serve = Command::new(&exe);
        serve
            .args(["serve", "--no-guest", "--port", &port.to_string(), "--home"])
            .arg(&home)
            .env("BOTTALKS_UPDATE_TEST_URL", release_url)
            .env("HOME", &dir)
            .env("PATH", format!("{}:/usr/bin:/bin", tools.display()))
            .env("TOOL_REPLY_MS", "300")
            .stdin(Stdio::null())
            .stderr(fs::File::create(dir.join("server.txt")).unwrap());
        let server = serve.spawn().unwrap();
        let mut app = Self {
            dir,
            home,
            exe,
            port,
            serve,
            server,
            token: String::new(),
            files,
            http: reqwest::Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(20))
                .build()
                .unwrap(),
        };
        app.until("the first start", |hello| hello["version"] == OLD)
            .await;
        app.token = fs::read_to_string(app.home.join("owner.token")).unwrap();
        Some(app)
    }

    fn stop(&mut self) {
        self.server.kill().unwrap();
        self.server.wait().unwrap();
    }

    /// Changes the only room while no server runs, and returns what is saved.
    fn edit_room(&self, change: impl Fn(&mut Room)) -> Value {
        let store = Store::open(&self.home).unwrap();
        let mut rooms = store.load_all_rooms().unwrap();
        assert_eq!(rooms.len(), 1);
        change(&mut rooms[0]);
        store.save_room(&rooms[0]).unwrap();
        serde_json::to_value(&rooms[0]).unwrap()
    }

    /// Publishes `program` as the new version. The checksum file is right unless `sums` is given.
    fn publish(&self, program: &str, sums: Option<&str>) {
        let asset = asset_name(std::env::consts::OS, std::env::consts::ARCH).unwrap();
        let sums = sums.map_or_else(
            || {
                format!(
                    "{}  {asset}\n",
                    hex::encode(Sha256::digest(program.as_bytes()))
                )
            },
            str::to_string,
        );
        let mut files = self.files.lock().unwrap();
        files.insert(asset, program.into());
        files.insert("SHA256SUMS.txt", sums.into_bytes());
    }

    async fn send(&self, request: reqwest::RequestBuilder) -> (u16, Value) {
        let answer = request
            .header("x-agenttalk", self.token.trim())
            .send()
            .await
            .unwrap();
        let status = answer.status().as_u16();
        (status, answer.json().await.unwrap())
    }

    async fn get(&self, path: &str) -> (u16, Value) {
        self.send(self.http.get(self.url(path))).await
    }

    async fn post(&self, path: &str, body: Value) -> (u16, Value) {
        self.send(self.http.post(self.url(path)).json(&body)).await
    }

    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}/api/{path}", self.port)
    }

    /// A room with the fake Claude, which thinks longer than its turn lasts. Returns its address.
    async fn new_room(&self, title: &str) -> String {
        let who = json!([{ "machine": "toolrun", "key": "tool:claude" }]);
        let room = json!({ "kind": "chat", "title": title, "who": who });
        let started = Instant::now();
        loop {
            // The server looks for the installed agents in the background when it starts.
            let (_, answer) = self.post("rooms", room.clone()).await;
            if let Some(id) = answer["id"].as_str() {
                return format!("rooms/{id}");
            }
            assert!(started.elapsed() < Duration::from_secs(30), "{answer}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    async fn until_message(&self, room: &str, text: &str) {
        let started = Instant::now();
        while !self.get(room).await.1["messages"]
            .to_string()
            .contains(text)
        {
            assert!(
                started.elapsed() < Duration::from_secs(30),
                "timeout: {text}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    async fn refused(&self, status: u16, code: &str) {
        let (got, answer) = self.post("setup/update", json!({})).await;
        assert_eq!((got, answer["code"].as_str()), (status, Some(code)));
    }

    async fn update(&self) {
        let (status, answer) = self.post("setup/update", json!({})).await;
        assert_eq!(status, 200, "{answer}");
        assert_eq!(
            answer,
            json!({
                "ok": true, "from": { "version": OLD }, "to": { "version": NEW },
                "pid": self.server.id(),
            })
        );
    }

    /// Waits until our process answers like that. The trial has another process id.
    async fn until(&self, what: &str, done: impl Fn(&Value) -> bool) -> Value {
        let started = Instant::now();
        loop {
            if let Ok(answer) = self.http.get(self.url("hello")).send().await
                && let Ok(hello) = answer.json::<Value>().await
                && hello["pid"] == self.server.id()
                && done(&hello)
            {
                return hello;
            }
            assert!(
                started.elapsed() < Duration::from_secs(30),
                "timeout: {what}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    async fn until_file(&self, name: &str) {
        let started = Instant::now();
        while !self.home.join(name).exists() {
            assert!(
                started.elapsed() < Duration::from_secs(30),
                "timeout: {name}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    fn program_folder(&self) -> Vec<String> {
        names(self.exe.parent().unwrap())
    }

    fn update_backups(&self) -> Vec<String> {
        let mut found = names(&self.home.join("backups"));
        found.retain(|n| n.starts_with("pre-update-"));
        found
    }
}

async fn latest(State(files): State<Files>) -> axum::Json<Value> {
    let files = files.lock().unwrap();
    axum::Json(json!({
        "tag_name": format!("v{NEW}"),
        "published_at": "2026-12-29T00:00:00Z",
        "assets": files.keys().map(|name| json!({ "name": name })).collect::<Vec<_>>(),
    }))
}

async fn download(
    State(files): State<Files>,
    UrlPath(file): UrlPath<String>,
) -> Result<Vec<u8>, StatusCode> {
    let files = files.lock().unwrap();
    files
        .get(file.as_str())
        .cloned()
        .ok_or(StatusCode::NOT_FOUND)
}

/// Names in a folder, sorted; none when the folder does not exist.
fn names(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// A new version as a shell script: `--version` works, `serve` runs the given line.
/// There, `$home` is the data folder and `$port` the port.
fn script(serve: &str) -> String {
    format!(
        "#!/bin/sh\n[ \"$1\" = --version ] && echo 'bottalks {NEW}' && exit\n\
         port=$3 home=$5\necho \"$*\" >> \"$home/starts.log\"\n{serve}\n"
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_update_changes_nothing() {
    let _turn = ONE_AT_A_TIME.lock().await;
    let Some(app) = App::start().await else {
        return;
    };
    let program = fs::metadata(&app.exe).unwrap();

    app.refused(409, "upd_latest").await;
    app.publish(&script("exit 1"), None);
    let (_, offered) = app.get("setup/update").await;
    assert_eq!(
        offered,
        json!({
            "manual": false, "pinned": false, "available": true,
            "current": { "version": OLD },
            "latest": {
                "version": NEW,
                "url": "https://github.com/leecg39/BotTalks/releases/tag/v99.0.0",
                "date": "2026-12-29T00:00:00Z",
            },
            "failed": null,
        })
    );

    let no_key = app.http.post(app.url("setup/update")).json(&json!({}));
    assert_eq!(no_key.send().await.unwrap().status(), 403);

    let room = app.new_room("Update").await;
    let (status, _) = app
        .post(&format!("{room}/tell"), json!({ "text": "hello" }))
        .await;
    assert_eq!(status, 200);
    app.refused(409, "upd_answering").await;
    app.until_message(&room, "아직 생각 중입니다").await;
    app.refused(409, "upd_answering").await;
    app.publish(&script("exit 1"), Some("0000  something-else\n"));
    app.until_message(&room, "finally").await;
    // The work ends a moment after its message.
    while app.post("setup/update", json!({})).await.1["code"] == "upd_answering" {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    app.refused(502, "upd_checksum").await;
    let asset = asset_name(std::env::consts::OS, std::env::consts::ARCH).unwrap();
    app.publish(
        &script("exit 1"),
        Some(&format!("{}  {asset}\n", "0".repeat(64))),
    );
    app.refused(502, "upd_checksum").await;
    app.publish("#!/bin/sh\necho bottalks 98.0.0\n", None);
    app.refused(502, "upd_start").await;

    // Longer than the moment between an accepted update and the restart.
    tokio::time::sleep(Duration::from_millis(700)).await;
    app.until("the same server", |hello| hello["version"] == OLD)
        .await;
    assert_eq!(app.program_folder(), ["bottalks"]);
    let after = fs::metadata(&app.exe).unwrap();
    assert_eq!(
        (after.ino(), after.mtime()),
        (program.ino(), program.mtime())
    );
    assert_eq!(names(&app.home.join("backups")), [""; 0]);
    assert!(!app.home.join("update-failed.json").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_program_that_does_not_serve_is_rolled_back_with_its_data() {
    let _turn = ONE_AT_A_TIME.lock().await;
    let Some(app) = App::start().await else {
        return;
    };
    let program = fs::metadata(&app.exe).unwrap().ino();
    let room = app.new_room("Keep me").await;
    fs::write(app.home.join("notes.json"), "mine").unwrap();
    fs::set_permissions(
        app.home.join("notes.json"),
        fs::Permissions::from_mode(0o640),
    )
    .unwrap();

    app.publish(
        &script(
            "for f in bottalks.db bottalks.db-wal owner.token notes.json; do echo broken > \"$home/$f\"; done; exit 3",
        ),
        None,
    );
    app.update().await;
    app.until_file("update-failed.json").await;
    app.until("the old version", |hello| hello["version"] == OLD)
        .await;

    assert_eq!(fs::metadata(&app.exe).unwrap().ino(), program);
    assert_eq!(app.program_folder(), ["bottalks"]);
    assert_eq!(
        fs::read_to_string(app.home.join("owner.token")).unwrap(),
        app.token
    );
    let notes = app.home.join("notes.json");
    assert_eq!(fs::read_to_string(&notes).unwrap(), "mine");
    assert_eq!(
        fs::metadata(&notes).unwrap().permissions().mode() & 0o777,
        0o640
    );
    assert_eq!(app.get(&room).await.1["title"], "Keep me");

    let (_, status) = app.get("setup/update").await;
    assert_eq!(status["failed"]["version"], NEW);
    assert!(status["failed"]["at"].as_i64().unwrap() > 0);
    assert_eq!(status["available"], true, "the owner can try again");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_good_new_program_takes_over_the_same_process() {
    let _turn = ONE_AT_A_TIME.lock().await;
    let Some(app) = App::start().await else {
        return;
    };
    let program = fs::metadata(&app.exe).unwrap().ino();
    fs::write(app.home.join("update-failed.json"), "{}").unwrap();
    for old in [
        "pre-update-1.0.0-20200101-000000000",
        "pre-update-1.9.0-20200103-000000000",
        "pre-update-1.10.0-20200102-000000000",
        "pre-rust-20200101-000000",
    ] {
        fs::create_dir_all(app.home.join("backups").join(old)).unwrap();
    }

    let this_test = std::env::current_exe().unwrap();
    app.publish(
        &script(&format!(
            "FAKE_SERVER_PORT=$port exec '{}' --exact a_tiny_new_version --nocapture",
            this_test.display()
        )),
        None,
    );
    app.update().await;
    app.until("the new version", |hello| hello["version"] == NEW)
        .await;

    assert_eq!(
        fs::read_to_string(&app.exe).unwrap().lines().next(),
        Some("#!/bin/sh")
    );
    assert_eq!(app.program_folder(), ["bottalks", "bottalks.prev"]);
    let previous = fs::metadata(app.exe.with_extension("prev")).unwrap();
    assert_eq!(previous.ino(), program);

    let serve = format!(
        "serve --port {} --home {} --no-guest",
        app.port,
        app.home.display()
    );
    assert_eq!(
        fs::read_to_string(app.home.join("starts.log")).unwrap(),
        format!("{serve} --trial\n{serve}\n"),
        "first the trial, then the owner's own flags"
    );
    assert!(!app.home.join("update-failed.json").exists());

    let backups = app.update_backups();
    assert_eq!(backups.len(), 3, "{backups:?}");
    assert!(!backups.contains(&"pre-update-1.0.0-20200101-000000000".to_string()));
    assert!(app.home.join("backups/pre-rust-20200101-000000").is_dir());
    let prefix = format!("pre-update-{OLD}-");
    let backup = backups.iter().find(|n| n.starts_with(&prefix)).unwrap();
    let backup = app.home.join("backups").join(backup);
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&backup), 0o700);
    assert_eq!(mode(&backup.join("bottalks.db")), 0o600);
    assert_eq!(
        fs::read_to_string(backup.join("owner.token")).unwrap(),
        app.token
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_during_the_trial_goes_back_and_ends() {
    let _turn = ONE_AT_A_TIME.lock().await;
    let Some(mut app) = App::start().await else {
        return;
    };
    let program = fs::metadata(&app.exe).unwrap().ino();
    app.publish(&script("exec sleep 30"), None);
    app.update().await;
    app.until_file("starts.log").await;

    let pid = app.server.id().to_string();
    let sent = Command::new("kill").args(["-TERM", &pid]).status().unwrap();
    assert!(sent.success());
    let started = Instant::now();
    let ended = loop {
        if let Some(status) = app.server.try_wait().unwrap() {
            break status;
        }
        assert!(started.elapsed() < Duration::from_secs(20), "still running");
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert!(
        ended.success(),
        "launchd and systemd restart a failed program"
    );
    assert_eq!(fs::metadata(&app.exe).unwrap().ino(), program);
    assert_eq!(app.program_folder(), ["bottalks"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_trial_only_answers_hello_and_leaves_due_work_alone() {
    let _turn = ONE_AT_A_TIME.lock().await;
    let Some(mut app) = App::start().await else {
        return;
    };
    let room = app.new_room("Daily").await;
    app.post(&format!("{room}/tell"), json!({ "text": "hello" }))
        .await;
    app.until_message(&room, "finally").await;
    let agent = app.get(&room).await.1["people"][0]["id"].clone();
    let daily =
        json!({ "action": "save", "time": "08:00", "targetId": agent, "task": "Daily report" });
    let (status, answer) = app.post(&format!("{room}/schedules"), daily).await;
    assert_eq!(status, 200, "{answer}");
    app.stop();
    app.edit_room(|room| room.schedules.as_mut().unwrap()[0].next_run_at = Some(1));
    let due = app.edit_room(|_| ());

    app.serve.arg("--trial");
    app.server = app.serve.spawn().unwrap();
    app.until("the trial", |hello| hello["version"] == OLD)
        .await;
    let (status, _) = app
        .post(&format!("{room}/tell"), json!({ "text": "lost" }))
        .await;
    assert_eq!(status, 503);
    // The scheduler of a normal server looks as soon as it starts.
    tokio::time::sleep(Duration::from_millis(500)).await;
    app.stop();
    assert_eq!(app.edit_room(|_| ()), due);
}

/// Not a test of its own: the new program in the test above runs this as its server.
#[test]
fn a_tiny_new_version() {
    let Ok(port) = std::env::var("FAKE_SERVER_PORT") else {
        return;
    };
    // Never outlive a test that was killed.
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(40));
        std::process::exit(1);
    });
    let listener = std::net::TcpListener::bind(format!("127.0.0.1:{port}")).unwrap();
    let hello = json!({ "app": "agenttalk", "version": NEW, "pid": std::process::id() });
    let hello = hello.to_string();
    for stream in listener.incoming() {
        let mut stream = stream.unwrap();
        let _ = stream.read(&mut [0; 4096]);
        let _ = write!(
            stream,
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{hello}",
            hello.len()
        );
    }
}
