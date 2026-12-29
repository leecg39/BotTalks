//! A question from asking to answer, with the built program, its `mcp` tools and a fake Claude
//! that thinks until the test lets it speak, or one on another computer behind a fake ssh.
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

/// Does what the test writes to `line`. `$cmd` is the command for the other computer.
const SSH: &str = r#"#!/bin/sh
for cmd; do :; done
case $cmd in
  *--remote*) echo '[{"kind":"tool","tool":"claude","name":"Claude Code"}]' ;;
  *) . "$HOME/line" ;;
esac
"#;
/// The Claude of the other computer. Every prompt that arrives there is added to `sent`.
const MAC_CLAUDE: &str = r#"#!/bin/sh
printf '%s\0' "$2" >>"$HOME/sent"
echo hello from the mac
"#;
/// Runs the real command of the server.
const ON: &str = r#"echo Welcome; PATH="$HOME/mac:/usr/bin:/bin"; export PATH; exec sh -c "$cmd""#;
const OFF: &str = "echo 'ssh: connect to host mac port 22: Operation timed out' >&2; exit 255";
const REFUSED: &str = "echo 'me@mac: Permission denied (publickey).' >&2; exit 255";
const CUT: &str = r#"echo '{"ready":true}'; { cat; printf '\0'; } >>"$HOME/sent"; exit 255"#;

struct App {
    env: Vec<(&'static str, &'static str)>,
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
        Self::with(json!([{ "machine": "toolrun", "key": "tool:claude" }]), &[]).await
    }

    /// The same with the Claude of the other computer.
    async fn on_mac(env: &[(&'static str, &'static str)]) -> Self {
        let who = json!([{ "machine": "mac", "key": "remote-tool:claude" }]);
        Self::with(who, env).await
    }

    async fn with(who: Value, env: &[(&'static str, &'static str)]) -> Self {
        let dir = std::env::temp_dir().join(format!("bottalks-ask-{}", uuid::Uuid::new_v4()));
        for (file, text) in [
            ("tools/claude", CLAUDE),
            ("tools/ssh", SSH),
            ("mac/claude", MAC_CLAUDE),
            (
                "data/config.json",
                r#"{"machines":[{"id":"mac","label":"맥북","ssh":"mac"}]}"#,
            ),
        ] {
            let file = dir.join(file);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, text).unwrap();
            fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .and_then(|l| l.local_addr())
            .unwrap()
            .port();
        let mut app = Self {
            server: serve(&dir, port, env),
            env: env.to_vec(),
            dir,
            port,
            http: reqwest::Client::builder().no_proxy().build().unwrap(),
            room: String::new(),
            claude: String::new(),
        };
        // The server looks for the installed agents in the background when it starts.
        app.room = app
            .until("the room", async || app.new_room(&who).await)
            .await;
        let name = &app.view().await["people"][0]["name"];
        app.claude = name.as_str().unwrap().to_string();
        app
    }

    async fn new_room(&self, who: &Value) -> Option<String> {
        let body = json!({ "kind": "chat", "title": "Ask", "who": who });
        let room = self.post("rooms", body).await?["id"].as_str()?.to_string();
        self.post(&format!("rooms/{room}/plugins"), json!({ "on": true }))
            .await?;
        Some(room)
    }

    fn restart(&mut self) {
        self.server.kill().unwrap();
        self.server.wait().unwrap();
        self.server = serve(&self.dir, self.port, &self.env);
    }

    fn claude_says(&self, script: &str) {
        self.replace("reply", script);
    }

    /// From now on ssh does this.
    fn line(&self, script: &str) {
        self.replace("line", script);
    }

    fn replace(&self, file: &str, text: &str) {
        fs::write(self.dir.join("next"), text).unwrap();
        fs::rename(self.dir.join("next"), self.dir.join(file)).unwrap();
    }

    /// The prompts that arrived at the other computer.
    fn sent(&self) -> Vec<String> {
        let sent = fs::read_to_string(self.dir.join("sent")).unwrap_or_default();
        sent.split_terminator('\0').map(str::to_string).collect()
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

    async fn get(&self, path: &str) -> Value {
        let url = format!("http://127.0.0.1:{}/api/{path}", self.port);
        self.until("the server", async || self.send(self.http.get(&url)).await)
            .await
    }

    async fn view(&self) -> Value {
        self.get(&format!("rooms/{}", self.room)).await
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

fn serve(dir: &std::path::Path, port: u16, env: &[(&str, &str)]) -> Child {
    program(dir, port)
        .env("AGENTTALK_HOLD_CHECK_MS", "100")
        .env("TAILSCALE_CLI", "false") // Not the one of this computer.
        .envs(env.iter().copied())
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

/// The number of notes that contain `text`.
fn notes(room: &Value, text: &str) -> usize {
    let messages = room["messages"].as_array().unwrap().iter();
    messages
        .filter(|m| m["kind"] == "note" && m["text"].as_str().unwrap().contains(text))
        .count()
}

/// Long enough for several looks at the computers with held questions.
async fn some_checks() {
    tokio::time::sleep(Duration::from_millis(800)).await;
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

#[tokio::test(flavor = "multi_thread")]
async fn a_question_for_a_computer_that_is_off_is_sent_once_when_it_is_back() {
    let mut app = App::on_mac(&[]).await;
    app.line(OFF);
    let first = app.ask("하나", "첫 질문").await;
    let got = app.read("하나", first).await.unwrap();
    let line = format!("질문 #{first}: {} 보관 중(연결되면 보냄)", app.claude);
    assert!(got.contains(&line), "{got}");
    let until = app.until_ask(first, "held").await["until"].clone();
    let asked_at = message(&app.view().await, first)["at"].as_i64().unwrap();
    assert_eq!(until, asked_at + 24 * 3_600_000);

    let second = app.ask("하나", "둘째 질문").await;
    app.until_ask(second, "held").await;
    app.restart();
    some_checks().await;
    assert_eq!(app.until_ask(first, "held").await["until"], until);
    assert_eq!(app.sent(), [""; 0]);

    app.line(ON);
    let answer = app.until_ask(first, "answered").await["n"].clone();
    assert_eq!(app.until_ask(second, "answered").await["n"], answer);
    some_checks().await;
    let sent = app.sent();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(sent[0].contains("첫 질문") && sent[0].contains("둘째 질문"));
    let room = app.view().await;
    let answer = message(&room, answer.as_u64().unwrap());
    assert_eq!(answer["text"], "hello from the mac");
    assert_eq!(notes(&room, "질문을 보관합니다. 24시간"), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_prompt_that_was_cut_off_from_its_answer_is_never_sent_again() {
    let app = App::on_mac(&[]).await;
    app.line(CUT);
    let lost = app.ask("하나", "첫 질문").await;
    let failed = app.until_ask(lost, "failed").await;
    let why = failed["why"].as_str().unwrap();
    assert!(why.contains("두 번 보내지 않습니다"), "{why}");
    app.line(ON);
    some_checks().await;
    assert_eq!(app.sent().len(), 1);

    let next = app.ask("하나", "둘째 질문").await;
    app.until_ask(next, "answered").await;
    let sent = app.sent();
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert!(sent[1].contains("둘째 질문") && !sent[1].contains("첫 질문"));
    assert_eq!(app.until_ask(lost, "failed").await, failed);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_login_is_not_held() {
    let app = App::on_mac(&[]).await;
    app.line(REFUSED);
    let refused = app.ask("하나", "질문").await;
    let refused = app.until_ask(refused, "failed").await;
    assert!(refused["why"].to_string().contains("SSH 키 인증 실패"));
    assert_eq!(notes(&app.view().await, "보관"), 0);

    app.line(OFF);
    let held = app.ask("하나", "질문").await;
    app.until_ask(held, "held").await;
    app.line(REFUSED);
    let held = app.until_ask(held, "failed").await;
    assert_eq!(held["why"], refused["why"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_held_question_is_given_up_when_its_time_is_over() {
    let app = App::on_mac(&[("AGENTTALK_HOLD_MS", "1500")]).await;
    app.line(OFF);
    let late = app.ask("하나", "첫 질문").await;
    let failed = app.until_ask(late, "failed").await;
    let why = "보관 기한(1시간)이 지나 보내지 않았습니다";
    assert_eq!(failed["why"], why);
    let room = app.view().await;
    let note = message(&room, failed["n"].as_u64().unwrap());
    assert!(note["text"].as_str().unwrap().contains(why));
    assert_eq!(notes(&room, "보관합니다"), 1);

    app.line(ON);
    let next = app.ask("하나", "둘째 질문").await;
    app.until_ask(next, "answered").await;
    let sent = app.sent();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(!sent[0].contains("첫 질문"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cancelled_question_is_not_sent_with_the_others() {
    let app = App::on_mac(&[]).await;
    app.line(OFF);
    let first = app.ask("하나", "첫 질문").await;
    app.until_ask(first, "held").await;
    let second = app.ask("하나", "둘째 질문").await;
    app.until_ask(second, "held").await;
    let to = app.view().await["people"][0]["id"].clone();
    let cancel = async |n: u64| {
        let path = format!("rooms/{}/asks/{n}/cancel", app.room);
        app.post(&path, json!({ "to": to })).await.unwrap()
    };
    assert_eq!(cancel(first).await["ok"], true);
    let cancelled = app.until_ask(first, "failed").await;
    assert_eq!(cancelled["why"], "보관을 취소했습니다");

    app.line(ON);
    app.until_ask(second, "answered").await;
    let sent = app.sent();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(sent[0].contains("둘째 질문") && !sent[0].contains("첫 질문"));
    for n in [first, second, 999] {
        assert_ne!(cancel(n).await["ok"], true, "#{n}");
    }
    assert_eq!(app.until_ask(first, "failed").await, cancelled);
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_hold_time_the_question_fails_at_once() {
    let mut app = App::on_mac(&[]).await;
    assert_eq!(app.get("setup/tailscale").await["holdHours"], 24);
    let bad = app.post("setup/hold", json!({ "hours": 5 })).await.unwrap();
    assert_ne!(bad["ok"], true);
    let set = app.post("setup/hold", json!({ "hours": 0 })).await.unwrap();
    assert_eq!(set["holdHours"], 0);
    app.line(OFF);
    for _ in 0..2 {
        let question = app.ask("하나", "질문").await;
        let failed = app.until_ask(question, "failed").await;
        assert!(failed["why"].as_str().unwrap().contains("연결 안 됨"));
        app.restart();
    }
    assert_eq!(app.get("setup/tailscale").await["holdHours"], 0);
    assert_eq!(notes(&app.view().await, "보관"), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn many_rooms_try_the_same_sleeping_computer_only_once() {
    let mut app = App::on_mac(&[("AGENTTALK_HOLD_CHECK_MS", "3600000")]).await;
    app.line(r#"echo >>"$HOME/tries"; until [ -f "$HOME/off" ]; do sleep 0.05; done; exit 255"#);
    let who = json!([{ "machine": "mac", "key": "remote-tool:claude" }]);
    let mut asked = Vec::new();
    for _ in 0..4 {
        app.room = app.new_room(&who).await.unwrap();
        let question = app.ask("하나", "질문").await;
        app.until_ask(question, "working").await;
        asked.push((app.room.clone(), question));
    }
    some_checks().await;
    fs::write(app.dir.join("off"), "").unwrap();
    for (room, question) in asked {
        app.room = room;
        app.until_ask(question, "held").await;
    }
    assert_eq!(fs::read_to_string(app.dir.join("tries")).unwrap(), "\n");
}
