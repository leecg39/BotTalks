//! A single local T3 installation, with one operator-selected project.
mod oauth;
use oauth::{Access, OAuth};
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
use std::time::Duration;
use url::Url;

const INVALID: &str = "T3 응답 형식을 확인할 수 없습니다.";
const AUTH: &str = "T3 연결을 다시 승인하세요.";
const NETWORK: &str = "T3 서버가 응답하지 않습니다. 연결을 확인하세요.";
const EXPIRED: &str = "T3 세션이 만료되었습니다. 연결을 확인하세요.";
const MAX_BODY: usize = 4 * 1024 * 1024;
const LIST: &str = "t3_thread_list";
const READ: &str = "t3_thread_read";
const LAUNCH: &str = "t3_thread_launch";
const SEND: &str = "t3_thread_send";
const SUPERVISED: &str = "approval-required";
const DENIED: &str = "T3에서 요청을 거부했습니다. 권한을 확인하세요.";
const REJECTED: &str = "T3 작업 요청이 거절됐습니다. 프로젝트와 권한을 확인하세요.";
const CHECK_INPUT: &str = "실행 권한과 요청 내용을 확인하세요.";
const MAX_TEXT: usize = 8000;
const SEND_TRIES: usize = 3;
const SEND_PAUSE: Duration = Duration::from_millis(500);

pub fn failure_code(message: &str) -> &'static str {
    match message {
        NETWORK => "network",
        AUTH => "auth",
        INVALID => "invalid",
        _ => "rejected",
    }
}

/// Why a request brought no usable answer.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Fault {
    /// There was no connection, so T3 saw nothing.
    Unreachable,
    /// The connection or the server broke before the answer was complete.
    Broken,
    Auth,
    Expired,
    Invalid,
    /// The HTTP layer of T3 turned the request away.
    Denied,
    Rejected,
}
impl Fault {
    fn text(self) -> &'static str {
        match self {
            Self::Unreachable | Self::Broken => NETWORK,
            Self::Auth => AUTH,
            Self::Expired => EXPIRED,
            Self::Invalid => INVALID,
            Self::Denied => DENIED,
            Self::Rejected => REJECTED,
        }
    }
}
impl From<Fault> for String {
    fn from(fault: Fault) -> Self {
        fault.text().into()
    }
}
fn broken(error: reqwest::Error) -> Fault {
    if error.is_connect() {
        Fault::Unreachable
    } else {
        Fault::Broken
    }
}

/// What T3 says about a message that it took.
#[derive(Clone, Debug, PartialEq)]
pub struct Sent {
    pub status: Status,
    pub run_id: Option<String>,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SendError {
    /// T3 answered that it did not take the message.
    Refused(Refusal),
    /// The message never reached T3. The text is one of the fixed ones of this module.
    NotSent(&'static str),
    /// It may have arrived.
    Uncertain,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Refusal {
    /// The thread runs with more rights than BotTalks may use.
    Mode,
    /// The thread waits for the answer to a question of its own.
    Waiting,
    NotFound,
    /// Archived, read-only or broken.
    NotSendable,
    /// T3 takes no such request from BotTalks.
    Denied,
}

/// Any other code, such as `orchestration_error`, can come after T3 took the message.
fn refusal(failure: &Value) -> Option<Refusal> {
    Some(match failure["code"].as_str()? {
        "runtime_mode_escalation_denied" | "interaction_mode_escalation_denied" => Refusal::Mode,
        "thread_not_found" => Refusal::NotFound,
        "thread_not_sendable" => Refusal::NotSendable,
        // Only the message tells this one apart.
        "invalid_request"
            if failure["message"]
                .as_str()
                .is_some_and(|m| m.contains("waiting on a question")) =>
        {
            Refusal::Waiting
        }
        "invalid_request" | "capability_denied" => Refusal::Denied,
        _ => return None,
    })
}

/// Why no task is known after a launch.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LaunchError {
    /// One of the fixed texts of this module.
    pub text: &'static str,
    /// T3 has no such task for certain. Otherwise it may still appear there.
    pub refused: bool,
}
impl std::fmt::Display for LaunchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.text)
    }
}

fn receipt(reply: Value, thread: &str) -> Result<Sent, SendError> {
    let failed = reply["isError"] == true;
    let result = content(reply).map_err(|_| SendError::Uncertain)?;
    if failed {
        return Err(refusal(&result).map_or(SendError::Uncertain, SendError::Refused));
    }
    if result["threadId"] != thread {
        return Err(SendError::Uncertain);
    }
    Ok(Sent {
        status: status(&result),
        run_id: run_id(&result["runId"]),
    })
}

fn content(mut reply: Value) -> Result<Value, Fault> {
    if reply["structuredContent"].is_object() {
        return Ok(reply["structuredContent"].take());
    }
    serde_json::from_str(reply["content"][0]["text"].as_str().ok_or(Fault::Invalid)?)
        .map_err(|_| Fault::Invalid)
}

struct McpSession {
    id: Option<String>,
    next_id: AtomicU64,
}

pub struct Connector {
    http: Client,
    auth: OAuth,
    origin: String,
    project: String,
    write: bool,
    full: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Thread {
    pub id: String,
    pub title: String,
    pub status: Status,
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    /// It runs with more rights than BotTalks may use, so T3 refuses messages from here.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub wide: bool,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Running,
    NeedsInput,
    Done,
    Failed,
    Unknown,
}

/// The name of a task in T3 that was started with this request number.
pub fn task_title(request: &str) -> String {
    format!("BotTalks · {}", request.chars().take(8).collect::<String>())
}

fn valid_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 200
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
}

/// T3 names threads and runs itself, for example `mcp:launch:<hash>` and
/// `run:thread:mcp%3Alaunch%3A<hash>:ordinal:1`.
fn valid_name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 500
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_:%".contains(&b))
}

/// A prompt or a message that T3 may get from here.
pub fn valid_text(text: &str) -> bool {
    !text.trim().is_empty() && text.chars().count() <= MAX_TEXT
}

fn thread_url(link: &str, id: &str) -> Option<String> {
    let u = Url::parse(link).ok()?;
    let p: Vec<_> = u.path_segments()?.collect();
    // T3 escapes the name in a web link, but not in its own scheme.
    let name = id.replace('%', "%25").replace(':', "%3A");
    let env = match (u.scheme(), u.host_str(), p.as_slice()) {
        ("t3-thread", Some("v2"), [env, t]) if *t == id => env,
        ("https", Some("app.t3.codes"), ["threads", env, t]) if *t == name => env,
        _ => return None,
    };
    valid_id(env).then(|| format!("https://app.t3.codes/threads/{env}/{name}"))
}

fn status(v: &Value) -> Status {
    match v["status"].as_str().unwrap_or_default() {
        "running" | "waiting"
            if v["waitingForInput"] == true
                || v["pendingRequestCount"].as_u64().unwrap_or_default() > 0 =>
        {
            Status::NeedsInput
        }
        "preparing" | "queued" | "starting" | "running" => Status::Running,
        "waiting" => Status::NeedsInput,
        "completed" => Status::Done,
        "cancelled" | "failed" | "interrupted" | "rolled_back" => Status::Failed,
        _ => Status::Unknown,
    }
}

fn run_id(v: &Value) -> Option<String> {
    v.as_str().filter(|s| valid_name(s)).map(str::to_owned)
}

fn parse_thread(v: &Value, project: &str) -> Result<Thread, String> {
    let id = v["threadId"]
        .as_str()
        .filter(|x| valid_name(x))
        .ok_or(INVALID)?;
    if v["projectId"] != project {
        return Err("허용된 T3 프로젝트가 아닙니다.".into());
    }
    Ok(Thread {
        id: id.into(),
        title: v["title"]
            .as_str()
            .unwrap_or("T3 Code")
            .chars()
            .take(160)
            .collect(),
        status: status(v),
        url: v["link"].as_str().and_then(|s| thread_url(s, id)),
        summary: None,
        run_id: run_id(&v["latestRunId"]),
        wide: v["runtimeMode"]
            .as_str()
            .is_some_and(|mode| mode != SUPERVISED),
    })
}

impl Connector {
    /// `full` also accepts a grant of T3's "Full access". It does not change what BotTalks asks T3 to do.
    pub fn new(port: u16, project: &str, write: bool, full: bool) -> Result<Self, String> {
        if port == 0 || !valid_id(project) {
            return Err("T3 포트와 프로젝트 ID를 확인하세요.".into());
        }
        let http = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .timeout(Duration::from_secs(20))
            .build()
            .map_err(|_| NETWORK)?;
        Ok(Self {
            http,
            auth: OAuth::default(),
            origin: format!("http://127.0.0.1:{port}"),
            project: project.into(),
            write,
            full: write && full,
        })
    }
    pub fn origin(&self) -> &str {
        &self.origin
    }
    pub fn project(&self) -> &str {
        &self.project
    }
    pub fn writable(&self) -> bool {
        self.write
    }
    pub fn accepts_full(&self) -> bool {
        self.full
    }
    pub async fn connected(&self) -> bool {
        self.auth.access().await.is_some()
    }
    pub async fn begin(&self, port: u16) -> Result<String, String> {
        self.auth
            .begin(
                &self.http,
                &self.origin,
                &format!("http://127.0.0.1:{port}/api/t3/callback"),
                self.write,
                self.full,
            )
            .await
    }
    pub async fn finish(
        &self,
        state: &str,
        code: &str,
        issuer: Option<&str>,
    ) -> Result<(), String> {
        self.auth
            .finish(&self.http, &self.origin, state, code, issuer)
            .await
    }
    pub async fn cancel_pending(&self, state: &str) {
        self.auth.cancel_pending(state).await
    }
    pub async fn disconnect(&self) {
        self.auth.clear().await
    }
    async fn rpc(
        &self,
        access: &Arc<Access>,
        session: &mut Option<String>,
        body: Value,
    ) -> Result<Value, Fault> {
        if !self.auth.current(access).await {
            return Err(Fault::Auth);
        }
        let mut request = self
            .http
            .post(format!("{}/mcp", self.origin))
            .bearer_auth(&access.token)
            .header("accept", "application/json, text/event-stream")
            .header("T3-Mode-Limit", "approval-required/default");
        if body["method"] != "initialize" {
            request = request.header("mcp-protocol-version", "2025-06-18");
        }
        if let Some(id) = session.as_ref() {
            request = request.header("mcp-session-id", id);
        }
        let mut response = request.json(&body).send().await.map_err(broken)?;
        if response.status() == StatusCode::UNAUTHORIZED {
            self.auth.revoke(access).await;
            return Err(Fault::Auth);
        }
        if response.status() == StatusCode::NOT_FOUND && session.is_some() {
            return Err(Fault::Expired);
        }
        if response.status().is_server_error() {
            return Err(Fault::Broken);
        }
        if !response.status().is_success() {
            return Err(Fault::Denied);
        }
        if body["method"] == "initialize"
            && let Some(s) = response.headers().get("mcp-session-id")
        {
            *session = Some(s.to_str().map_err(|_| Fault::Invalid)?.into());
        }
        if body["id"].is_null() {
            return Ok(Value::Null);
        }
        let mut buf = Vec::new();
        let mut sse_cursor = 0usize;
        let stream = response
            .headers()
            .get("content-type")
            .and_then(|h| h.to_str().ok())
            .is_some_and(|s| {
                s.trim_start()
                    .get(..17)
                    .is_some_and(|p| p.eq_ignore_ascii_case("text/event-stream"))
            });
        while let Some(chunk) = response.chunk().await.map_err(broken)? {
            if buf.len().saturating_add(chunk.len()) > MAX_BODY {
                return Err(Fault::Invalid);
            }
            buf.extend_from_slice(&chunk);
            if stream
                && let Some(reply) = stream_reply_incremental(&buf, &mut sse_cursor, &body["id"])
            {
                return reply;
            }
        }
        let result: Value = serde_json::from_slice(&buf).map_err(|_| Fault::Invalid)?;
        rpc_result(result, &body["id"])
    }
    async fn session(&self, access: &Arc<Access>) -> Result<Arc<McpSession>, Fault> {
        // Only serialize the handshake. Separate rooms may use the session concurrently.
        let mut cached = access.transport.lock().await;
        if let Some(session) = cached.as_ref() {
            return Ok(session.clone());
        }
        let mut sid = None;
        self.rpc(
            access,
            &mut sid,
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
                "protocolVersion":"2025-06-18","capabilities":{},
                "clientInfo":{"name":"bottalks","version":env!("CARGO_PKG_VERSION")}
            }}),
        )
        .await?;
        self.rpc(
            access,
            &mut sid,
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        )
        .await?;
        let session = Arc::new(McpSession {
            id: sid,
            next_id: AtomicU64::new(2),
        });
        *cached = Some(session.clone());
        Ok(session)
    }

    async fn tool(
        &self,
        access: &Arc<Access>,
        session: &Arc<McpSession>,
        name: &str,
        arguments: &Value,
    ) -> Result<Value, Fault> {
        let id = session.next_id.fetch_add(1, Ordering::Relaxed);
        let body = json!({"jsonrpc":"2.0","id":id,"method":"tools/call",
            "params":{"name":name,"arguments":arguments}});
        let result = self.rpc(access, &mut session.id.clone(), body).await;
        if matches!(result, Err(Fault::Expired)) {
            // A late 404 must not remove a session another reader just renewed.
            let mut cached = access.transport.lock().await;
            if cached.as_ref().is_some_and(|s| Arc::ptr_eq(s, session)) {
                *cached = None;
            }
        }
        result
    }

    async fn call(&self, name: &str, arguments: Value) -> Result<Value, String> {
        let access = self.auth.access().await.ok_or(AUTH)?;
        let mut retry = matches!(name, READ | LIST);
        let reply = loop {
            let session = self.session(&access).await?;
            let result = self.tool(&access, &session, name, &arguments).await;
            if !self.auth.current(&access).await {
                return Err(AUTH.into());
            }
            if !retry || !matches!(result, Err(Fault::Expired)) {
                break result?;
            }
            retry = false;
        };
        if reply["isError"] == true {
            return Err(REJECTED.into());
        }
        Ok(content(reply)?)
    }
    /// Gives a thread one more message without interrupting it. T3 keeps one message for all tries,
    /// because they have the same `request` and text.
    pub async fn send(&self, thread: &str, text: &str, request: &str) -> Result<Sent, SendError> {
        if !self.write || !valid_name(thread) || !valid_text(text) {
            return Err(SendError::NotSent(CHECK_INPUT));
        }
        let access = self.auth.access().await.ok_or(SendError::NotSent(AUTH))?;
        let message = json!({
            "threadId": thread, "message": text, "mode": "queue", "clientRequestId": request
        });
        let mut arrived = false;
        let mut tries = SEND_TRIES;
        loop {
            tries -= 1;
            let result = match self.session(&access).await {
                Ok(session) => {
                    let result = self.tool(&access, &session, SEND, &message).await;
                    arrived |= matches!(
                        result,
                        Err(Fault::Broken | Fault::Invalid | Fault::Rejected)
                    );
                    result
                }
                Err(fault) => Err(fault),
            };
            let error = match result {
                Ok(reply) => match receipt(reply, thread) {
                    Ok(sent) => return Ok(sent),
                    Err(error) => error,
                },
                Err(Fault::Unreachable | Fault::Broken | Fault::Expired) if tries > 0 => {
                    tokio::time::sleep(SEND_PAUSE).await;
                    continue;
                }
                Err(fault) => SendError::NotSent(fault.text()),
            };
            // A failure now says nothing about an earlier try.
            return Err(if arrived { SendError::Uncertain } else { error });
        }
    }
    pub async fn list(&self, request: Option<&str>) -> Result<Vec<Thread>, String> {
        let mut args = json!({"projectId":self.project,"limit":100});
        if let Some(id) = request {
            args["clientRequestId"] = json!(id);
        }
        let res = self.call(LIST, args).await?;
        if res["projectId"] != self.project {
            return Err(INVALID.into());
        }
        res["threads"]
            .as_array()
            .ok_or(INVALID)?
            .iter()
            .map(|v| {
                let mut row = v.clone();
                if row.get("projectId").is_none() {
                    row["projectId"] = json!(self.project);
                }
                parse_thread(&row, &self.project)
            })
            .collect()
    }
    /// A running job only needs status. Fetch the full preview once completion is observed.
    pub async fn poll(&self, id: &str) -> Result<Thread, String> {
        let (_, thread) = self.read_page(id, 1, 64).await?;
        if thread.status == Status::Done {
            return self.read(id).await;
        }
        Ok(thread)
    }
    async fn read_page(
        &self,
        id: &str,
        limit: usize,
        chars: usize,
    ) -> Result<(Value, Thread), String> {
        if !valid_name(id) {
            return Err(INVALID.into());
        }
        let res = self
            .call(
                READ,
                json!({"threadId":id,"view":"messages","limit":limit,"maxCharsPerItem":chars}),
            )
            .await?;
        let thread = parse_thread(&res["thread"], &self.project)?;
        if thread.id != id {
            return Err(INVALID.into());
        }
        Ok((res, thread))
    }
    pub async fn read(&self, id: &str) -> Result<Thread, String> {
        let (res, mut thread) = self.read_page(id, 12, 3000).await?;
        if thread.status == Status::Done {
            thread.summary = res["items"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|i| {
                    i["createdBy"] == "agent"
                        && i["text"].is_string()
                        && i["runId"].is_string()
                        && i["visibility"].as_str().is_none_or(|v| v == "local")
                        && i["senderThreadId"].is_null()
                        && i["runId"] == res["thread"]["latestRunId"]
                        && i["sourceThreadId"].as_str().is_none_or(|s| s == id)
                })
                .max_by_key(|i| i["position"].as_u64())
                .and_then(|i| i["text"].as_str())
                .map(|s| s.chars().take(3000).collect());
        }
        Ok(thread)
    }
    pub async fn launch(&self, prompt: &str, request: &str) -> Result<Thread, LaunchError> {
        let refused = |text| LaunchError {
            text,
            refused: true,
        };
        let unsure = |fault: Fault| LaunchError {
            text: fault.text(),
            refused: false,
        };
        if !self.write || !valid_text(prompt) {
            return Err(refused(CHECK_INPUT));
        }
        let title = task_title(request);
        let args = json!({
            "projectId": self.project, "clientRequestId": request, "title": title,
            "runtimeMode": SUPERVISED, "workspaceStrategy": {"type":"worktree"},
            "message": prompt
        });
        let access = self.auth.access().await.ok_or(refused(AUTH))?;
        let session = self.session(&access).await.map_err(|f| refused(f.text()))?;
        let result = self.tool(&access, &session, LAUNCH, &args).await;
        if !self.auth.current(&access).await {
            return Err(LaunchError {
                text: AUTH,
                refused: matches!(result, Err(Fault::Auth)),
            });
        }
        let reply = result.map_err(|fault| LaunchError {
            refused: matches!(
                fault,
                Fault::Unreachable | Fault::Auth | Fault::Expired | Fault::Denied
            ),
            ..unsure(fault)
        })?;
        let failed = reply["isError"] == true;
        let content = content(reply);
        if failed {
            let certain = content.is_ok_and(|v| refusal(&v).is_some());
            return Err(LaunchError {
                refused: certain,
                ..unsure(Fault::Rejected)
            });
        }
        let mut t = parse_thread(&content.map_err(unsure)?, &self.project)
            .map_err(|_| unsure(Fault::Invalid))?;
        t.title = title;
        Ok(t)
    }
}

fn rpc_result(mut reply: Value, id: &Value) -> Result<Value, Fault> {
    if reply.get("error").is_some() {
        return Err(Fault::Rejected);
    }
    if reply["id"] != *id || !reply["result"].is_object() {
        return Err(Fault::Invalid);
    }
    Ok(reply["result"].take())
}

fn next_sse_frame(data: &[u8], cursor: &mut usize) -> Option<(usize, usize)> {
    let slice = data.get(*cursor..)?;
    let mut i = 0;
    while i < slice.len() {
        if slice[i] == b'\n' {
            if i + 1 < slice.len() && slice[i + 1] == b'\n' {
                let start = *cursor;
                let end = start + i;
                *cursor = end + 2;
                return Some((start, end));
            }
            if i + 2 < slice.len() && slice[i + 1] == b'\r' && slice[i + 2] == b'\n' {
                let start = *cursor;
                let end = start + i;
                *cursor = end + 3;
                return Some((start, end));
            }
        } else if slice[i] == b'\r'
            && i + 3 < slice.len()
            && slice[i + 1] == b'\n'
            && slice[i + 2] == b'\r'
            && slice[i + 3] == b'\n'
        {
            let start = *cursor;
            let end = start + i;
            *cursor = end + 4;
            return Some((start, end));
        }
        i += 1;
    }
    None
}

fn stream_reply_incremental(
    data: &[u8],
    cursor: &mut usize,
    id: &Value,
) -> Option<Result<Value, Fault>> {
    while let Some((start, end)) = next_sse_frame(data, cursor) {
        let Ok(block) = std::str::from_utf8(&data[start..end]) else {
            continue;
        };
        let mut payload = String::new();
        for line in block.lines() {
            if let Some(rest) = line.strip_prefix("data:") {
                if !payload.is_empty() {
                    payload.push('\n');
                }
                payload.push_str(rest.strip_prefix(' ').unwrap_or(rest));
            }
        }
        if payload.is_empty() {
            continue;
        }
        if let Ok(reply) = serde_json::from_str::<Value>(&payload) {
            if reply["id"] == *id {
                return Some(rpc_result(reply, id));
            }
            if reply["id"].is_null() && reply.get("error").is_some() {
                return Some(rpc_result(reply, id));
            }
        }
    }
    None
}

#[cfg(test)]
fn stream_reply(data: &[u8], id: &Value) -> Option<Result<Value, Fault>> {
    let mut cursor = 0;
    stream_reply_incremental(data, &mut cursor, id)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn threads_stay_in_scope() {
        let row = json!({"projectId":"alpha","threadId":"th","status":"waiting","link":"t3-thread://v2/env/th"});
        assert!(parse_thread(&row, "beta").is_err());
        let t = parse_thread(&row, "alpha").unwrap();
        assert_eq!(t.status, Status::NeedsInput);
        let pending =
            json!({"projectId":"alpha","threadId":"th","status":"running","pendingRequestCount":1});
        assert_eq!(
            parse_thread(&pending, "alpha").unwrap().status,
            Status::NeedsInput
        );
        assert_eq!(
            t.url.as_deref(),
            Some("https://app.t3.codes/threads/env/th")
        );
        assert!(thread_url("https://evil.invalid/threads/env/th", "th").is_none());
        assert!(thread_url("t3-thread://v2/env/another", "th").is_none());
        assert!(Connector::new(9, "bad?a", true, false).is_err());
    }
    #[test]
    fn names_that_t3_makes_are_accepted_and_escaped_in_links() {
        // As T3 0.1.18 answered.
        let id = "mcp:launch:da9905159ff5c661";
        let link = "https://app.t3.codes/threads/20040758-b7ea/mcp%3Alaunch%3Ada9905159ff5c661";
        let run = "run:thread:mcp%3Alaunch%3Ada9905159ff5c661:ordinal:1";
        let row = json!({"projectId":"alpha","threadId":id,"link":link,"latestRunId":run});
        let t = parse_thread(&row, "alpha").unwrap();
        assert_eq!((t.id.as_str(), t.run_id.as_deref()), (id, Some(run)));
        assert_eq!(t.url.as_deref(), Some(link));
        let own = format!("t3-thread://v2/20040758-b7ea/{id}");
        assert_eq!(thread_url(&own, id).as_deref(), Some(link));
        assert!(thread_url(link, "mcp:launch:another").is_none());
        for bad in ["", "a/b", "a?b", "a#b", "a b", "a\\b", "가", ".."] {
            assert!(!valid_name(bad), "{bad}");
        }
    }
    #[test]
    fn a_thread_with_more_rights_than_ours_is_marked() {
        for (mode, wide) in [
            (json!("approval-required"), false),
            (json!("auto-accept-edits"), true),
            (json!("full-access"), true),
            (Value::Null, false),
        ] {
            let row = json!({"projectId":"alpha","threadId":"th","runtimeMode":mode});
            assert_eq!(parse_thread(&row, "alpha").unwrap().wide, wide, "{mode}");
        }
    }
    #[test]
    fn only_a_clear_refusal_counts_as_not_taken() {
        use SendError::{Refused, Uncertain};
        let refused = |code: &str, message: &str| {
            let failure = json!({"_tag":"OrchestratorMcpFailure","code":code,"message":message});
            let reply = json!({"isError":true,"content":[{"text":failure.to_string()}]});
            receipt(reply, "th").unwrap_err()
        };
        for (code, message, expected) in [
            ("runtime_mode_escalation_denied", "", Refused(Refusal::Mode)),
            (
                "interaction_mode_escalation_denied",
                "",
                Refused(Refusal::Mode),
            ),
            ("thread_not_found", "", Refused(Refusal::NotFound)),
            ("thread_not_sendable", "", Refused(Refusal::NotSendable)),
            (
                "invalid_request",
                "Nothing was sent: thread th is waiting on a question, and a message cannot reach it.",
                Refused(Refusal::Waiting),
            ),
            ("invalid_request", "", Refused(Refusal::Denied)),
            ("orchestration_error", "", Uncertain),
            ("new_in_a_later_t3", "", Uncertain),
        ] {
            assert_eq!(refused(code, message), expected, "{code} {message}");
        }
        let unreadable = json!({"isError":true,"content":[{"text":"no JSON"}]});
        assert_eq!(receipt(unreadable, "th"), Err(Uncertain));
        let sent = json!({"structuredContent":{"threadId":"th","runId":"run-1","status":"queued"}});
        assert_eq!(receipt(sent.clone(), "another"), Err(Uncertain));
        let sent = receipt(sent, "th").unwrap();
        assert_eq!(sent.status, Status::Running);
        assert_eq!(sent.run_id.as_deref(), Some("run-1"));
    }
    #[test]
    fn text_is_counted_in_characters() {
        assert!(valid_text(&"가".repeat(8000)));
        assert!(!valid_text(&"가".repeat(8001)));
        assert!(!valid_text(" \n "));
    }
    #[test]
    fn event_stream_matches_id() {
        let data = b"event: message\ndata: {\"id\":2,\"result\":{\"ok\":true}}\n\n";
        assert!(stream_reply(data, &json!(1)).is_none());
        assert_eq!(stream_reply(data, &json!(2)).unwrap().unwrap()["ok"], true);
        let multiline =
            b"event: message\r\ndata: {\"id\":3,\r\ndata: \"result\":{\"ok\":true}}\r\n\r\n";
        assert_eq!(
            stream_reply(multiline, &json!(3)).unwrap().unwrap()["ok"],
            true
        );
        let rpc_err = b"data: {\"id\":null,\"error\":{\"code\":-32600,\"message\":\"denied\"}}\n\n";
        assert!(stream_reply(rpc_err, &json!(2)).unwrap().is_err());

        // Incremental SSE parsing handles split multibyte UTF-8 in trailing incomplete frames.
        let mut buf = Vec::new();
        let mut cursor = 0;
        buf.extend_from_slice(b"data: {\"id\":99,\"result\":{\"ok\":true}}\n\ndata: ");
        buf.push(0xEC); // Incomplete leading byte of Korean UTF-8 character in next event
        assert_eq!(
            stream_reply_incremental(&buf, &mut cursor, &json!(99))
                .unwrap()
                .unwrap()["ok"],
            true
        );
    }
}
