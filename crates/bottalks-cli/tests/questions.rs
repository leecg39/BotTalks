//! A question from asking to answer, with the built program, its `mcp` tools and a fake Claude
//! that thinks until the test lets it speak.
#![cfg(unix)]

use serde_json::{Value, json};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::task::JoinHandle;

/// Runs what the test writes to `reply`, and gives up when the test is gone.
const CLAUDE: &str = "#!/bin/sh
until [ -f \"$HOME/reply\" ]; do [ -d \"$HOME\" ] || exit; sleep 0.05; done
. \"$HOME/reply\"
";

struct App {
    dir: PathBuf,
    port: u16,
    server: Child,
    http: reqwest::Client,
    room: String,
    claude: String,
}

impl Drop for App {
    fn drop(&mut self) {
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
    /// A server with one room that has the fake Claude in it and is open for the `mcp` tools.
    async fn start() -> Self {
        let dir = std::env::temp_dir().join(format!("bottalks-ask-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(dir.join("tools")).unwrap();
        let claude = dir.join("tools/claude");
        fs::write(&claude, CLAUDE).unwrap();
        fs::set_permissions(&claude, fs::Permissions::from_mode(0o755)).unwrap();
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .and_then(|l| l.local_addr())
            .unwrap()
            .port();
        let mut app = Self {
            server: serve(&dir, port),
            dir,
            port,
            http: reqwest::Client::builder().no_proxy().build().unwrap(),
            room: String::new(),
            claude: String::new(),
        };
        let who = json!([{ "machine": "toolrun", "key": "tool:claude" }]);
        // The server looks for the installed agents in the background when it starts.
        app.room = app
            .until("the room", async || {
                let body = json!({ "kind": "chat", "title": "Ask", "who": who });
                Some(app.post("rooms", body).await?["id"].as_str()?.to_string())
            })
            .await;
        app.post(
            &format!("rooms/{}/plugins", app.room),
            json!({ "on": true }),
        )
        .await
        .unwrap();
        let name = &app.view().await["people"][0]["name"];
        app.claude = name.as_str().unwrap().to_string();
        app
    }

    fn restart(&mut self) {
        self.server.kill().unwrap();
        self.server.wait().unwrap();
        self.server = serve(&self.dir, self.port);
    }

    fn claude_says(&self, script: &str) {
        fs::write(self.dir.join("next"), script).unwrap();
        fs::rename(self.dir.join("next"), self.dir.join("reply")).unwrap();
    }

    async fn send(&self, request: reqwest::RequestBuilder) -> Option<Value> {
        let token = fs::read_to_string(self.dir.join("data/owner.token")).ok()?;
        let request = request.header("x-agenttalk", token.trim());
        request.send().await.ok()?.json().await.ok()
    }

    async fn post(&self, path: &str, body: Value) -> Option<Value> {
        let url = format!("http://127.0.0.1:{}/api/{path}", self.port);
        self.send(self.http.post(url).json(&body)).await
    }

    async fn view(&self) -> Value {
        let url = format!("http://127.0.0.1:{}/api/rooms/{}", self.port, self.room);
        self.until("the server", async || self.send(self.http.get(&url)).await)
            .await
    }

    async fn until<T>(&self, what: &str, check: impl AsyncFn() -> Option<T>) -> T {
        let started = Instant::now();
        loop {
            if let Some(found) = check().await {
                return found;
            }
            assert!(
                started.elapsed() < Duration::from_secs(30),
                "timeout: {what}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Waits until the only ask of message `n` has this state, and returns the ask.
    async fn until_ask(&self, n: u64, state: &str) -> Value {
        self.until(&format!("#{n} {state}"), async || {
            let ask = message(&self.view().await, n)["asks"][0].clone();
            (ask["state"] == state).then_some(ask)
        })
        .await
    }

    /// One tool call of the agent called `name`, in a `mcp` program of its own.
    fn call(&self, name: &str, tool: &str, mut args: Value) -> JoinHandle<String> {
        args["room"] = json!(self.room);
        args["as"] = json!(name);
        let call = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": tool, "arguments": args } });
        let mcp = tokio::process::Command::from(program(&self.dir, self.port))
            .arg("mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        tokio::spawn(async move {
            let mut mcp = mcp; // A task that takes only the pipes would end the program here.
            // The program stops waiting for an answer when its input closes.
            let stdin = mcp.stdin.as_mut().unwrap();
            stdin
                .write_all(format!("{call}\n").as_bytes())
                .await
                .unwrap();
            let mut line = String::new();
            let mut stdout = BufReader::new(mcp.stdout.as_mut().unwrap());
            stdout.read_line(&mut line).await.unwrap();
            let answer: Value = serde_json::from_str(&line).unwrap();
            let text = answer["result"]["content"][0]["text"].as_str();
            text.unwrap_or_else(|| panic!("{answer}")).to_string()
        })
    }

    /// Asks the fake Claude something and returns the number of the question.
    async fn ask(&self, name: &str, text: &str) -> u64 {
        let text = format!("@{} {text}", self.claude);
        let said = self.call(name, "aigit_say", json!({ "text": text }));
        let said = said.await.unwrap();
        let n = said[1..].split(' ').next().unwrap().parse().unwrap();
        assert!(said.contains(&format!("질문 #{n}: ")), "{said}");
        n
    }

    fn read(&self, name: &str, after: u64) -> JoinHandle<String> {
        self.call(
            name,
            "aigit_read",
            json!({ "after": after, "wait_seconds": 30 }),
        )
    }
}

fn program(dir: &std::path::Path, port: u16) -> Command {
    let mut program = Command::new(env!("CARGO_BIN_EXE_bottalks"));
    program
        .args(["--port", &port.to_string(), "--home"])
        .arg(dir.join("data"))
        .env("HOME", dir)
        .env("PATH", format!("{}/tools:/usr/bin:/bin", dir.display()))
        .env("TOOL_REPLY_MS", "300");
    program
}

fn serve(dir: &std::path::Path, port: u16) -> Child {
    program(dir, port)
        .args(["serve", "--no-guest"])
        .stdin(Stdio::null())
        .stderr(fs::File::create(dir.join("server.txt")).unwrap())
        .spawn()
        .unwrap()
}

fn message(room: &Value, n: u64) -> &Value {
    let mut messages = room["messages"].as_array().unwrap().iter();
    messages.find(|m| m["n"] == n).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_agent_keeps_its_turn_and_a_waiting_reader_gets_the_real_answer() {
    let app = App::start().await;
    let first = app.ask("하나", "첫 질문").await;
    let read = app.read("하나", first);
    let progress = app
        .until("the progress note", async || {
            let room = app.view().await;
            let mut messages = room["messages"].as_array()?.iter();
            messages
                .find(|m| m["text"].to_string().contains("아직 생각 중입니다"))
                .cloned()
        })
        .await;
    assert_eq!(progress["kind"], "note");
    assert_eq!(app.until_ask(first, "working").await["n"], Value::Null);

    // The talk of another agent, which is also a second question.
    let second = app.ask("둘", "둘째 질문").await;
    // Longer than the time between two looks of the reader.
    tokio::time::sleep(Duration::from_millis(2500)).await;
    let room = app.view().await;
    assert_eq!(room["typing"], json!([room["people"][0]["id"]]));
    assert_eq!(message(&room, second)["asks"][0]["state"], "accepted");
    assert!(!read.is_finished(), "{}", read.await.unwrap());

    app.claude_says("echo finally");
    let got = read.await.unwrap();
    let answer = app.until_ask(first, "answered").await["n"]
        .as_u64()
        .unwrap();
    assert!(
        got.contains(&format!("질문 #{first}: {} 답 도착(#{answer})", app.claude)),
        "{got}"
    );
    assert!(got.contains("finally"), "{got}");
    let next = app.until_ask(second, "answered").await["n"]
        .as_u64()
        .unwrap();
    assert!(next > answer);
    let room = app.view().await;
    for n in [answer, next] {
        assert_eq!(message(&room, n)["text"], "finally");
        assert_eq!(message(&room, n)["by"], room["people"][0]["id"]);
    }
    assert_eq!(room["typing"], json!([]));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failing_agent_leaves_a_note_and_not_an_answer() {
    let app = App::start().await;
    app.claude_says("echo 'please log in' >&2; exit 1");
    let question = app.ask("하나", "질문").await;
    let got = app.read("하나", question).await.unwrap();
    let failed = app.until_ask(question, "failed").await;
    let line = format!("{} 실패(#{}): please log in", app.claude, failed["n"]);
    assert!(got.contains(&line), "{got}");

    let room = app.view().await;
    let note = message(&room, failed["n"].as_u64().unwrap());
    assert_eq!(note["kind"], "note");
    assert!(note["text"].as_str().unwrap().contains("please log in"));
    let claude = &room["people"][0]["id"];
    let mut messages = room["messages"].as_array().unwrap().iter();
    assert!(messages.all(|m| m["by"] != *claude), "{room}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restart_closes_the_lost_turn_and_runs_the_next_question() {
    let mut app = App::start().await;
    let lost = app.ask("하나", "첫 질문").await;
    app.until_ask(lost, "working").await;
    let queued = app.ask("둘", "둘째 질문").await;
    app.restart();

    let failed = app.until_ask(lost, "failed").await;
    let room = app.view().await;
    let note = message(&room, failed["n"].as_u64().unwrap());
    assert_eq!(note["kind"], "note");
    assert!(failed["why"].as_str().unwrap().contains("다시 시작"));
    app.until_ask(queued, "working").await;
    app.claude_says("echo finally");
    let answer = app.until_ask(queued, "answered").await["n"]
        .as_u64()
        .unwrap();
    assert_eq!(message(&app.view().await, answer)["text"], "finally");
    assert_eq!(app.until_ask(lost, "failed").await, failed);
}
