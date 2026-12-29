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

pub fn failure_code(message: &str) -> &'static str {
    match message {
        NETWORK => "network",
        AUTH => "auth",
        INVALID => "invalid",
        _ => "rejected",
    }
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

fn valid_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 200
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
}

fn thread_url(link: &str, id: &str) -> Option<String> {
    let u = Url::parse(link).ok()?;
    let p: Vec<_> = u.path_segments()?.collect();
    let env = match (u.scheme(), u.host_str(), p.as_slice()) {
        ("t3-thread", Some("v2"), [env, t]) if *t == id => env,
        ("https", Some("app.t3.codes"), ["threads", env, t]) if *t == id => env,
        _ => return None,
    };
    valid_id(env).then(|| format!("https://app.t3.codes/threads/{env}/{id}"))
}

fn parse_thread(v: &Value, project: &str) -> Result<Thread, String> {
    let id = v["threadId"]
        .as_str()
        .filter(|x| valid_id(x))
        .ok_or(INVALID)?;
    if v["projectId"] != project {
        return Err("허용된 T3 프로젝트가 아닙니다.".into());
    }
    let status = match v["status"].as_str().unwrap_or_default() {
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
    };
    Ok(Thread {
        id: id.into(),
        title: v["title"]
            .as_str()
            .unwrap_or("T3 Code")
            .chars()
            .take(160)
            .collect(),
        status,
        url: v["link"].as_str().and_then(|s| thread_url(s, id)),
        summary: None,
        run_id: v["latestRunId"]
            .as_str()
            .filter(|s| valid_id(s))
            .map(str::to_owned),
    })
}

impl Connector {
    pub fn new(port: u16, project: &str, write: bool) -> Result<Self, String> {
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
    ) -> Result<Value, String> {
        if !self.auth.current(access).await {
            return Err(AUTH.into());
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
        let mut response = request.json(&body).send().await.map_err(|_| NETWORK)?;
        if response.status() == StatusCode::UNAUTHORIZED {
            self.auth.revoke(access).await;
            return Err(AUTH.into());
        }
        if response.status() == StatusCode::NOT_FOUND && session.is_some() {
            return Err(EXPIRED.into());
        }
        if response.status().is_server_error() {
            return Err(NETWORK.into());
        }
        if !response.status().is_success() {
            return Err("T3에서 요청을 거부했습니다. 권한을 확인하세요.".into());
        }
        if body["method"] == "initialize"
            && let Some(s) = response.headers().get("mcp-session-id")
        {
            *session = Some(s.to_str().map_err(|_| INVALID)?.into());
        }
        if body["id"].is_null() {
            return Ok(Value::Null);
        }
        let mut buf = Vec::new();
        let stream = response
            .headers()
            .get("content-type")
            .and_then(|h| h.to_str().ok())
            .is_some_and(|s| {
                s.trim_start()
                    .get(..17)
                    .is_some_and(|p| p.eq_ignore_ascii_case("text/event-stream"))
            });
        while let Some(chunk) = response.chunk().await.map_err(|_| NETWORK)? {
            if buf.len() + chunk.len() > MAX_BODY {
                return Err(INVALID.into());
            }
            buf.extend_from_slice(&chunk);
            if stream && let Some(reply) = stream_reply(&buf, &body["id"]) {
                return reply;
            }
        }
        let result: Value = serde_json::from_slice(&buf).map_err(|_| INVALID)?;
        rpc_result(result, &body["id"])
    }
    async fn session(&self, access: &Arc<Access>) -> Result<Arc<McpSession>, String> {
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

    async fn call(&self, name: &str, arguments: Value) -> Result<Value, String> {
        let access = self.auth.access().await.ok_or(AUTH)?;
        let mut retry = matches!(name, READ | LIST);
        let mut reply = loop {
            let session = self.session(&access).await?;
            let id = session.next_id.fetch_add(1, Ordering::Relaxed);
            let body = json!({"jsonrpc":"2.0","id":id,"method":"tools/call",
                "params":{"name":name,"arguments":arguments}});
            let result = self.rpc(&access, &mut session.id.clone(), body).await;
            if !self.auth.current(&access).await {
                return Err(AUTH.into());
            }
            if !matches!(&result, Err(error) if error == EXPIRED) {
                break result?;
            }
            // A late 404 must not remove a session another reader just renewed.
            let mut cached = access.transport.lock().await;
            if cached.as_ref().is_some_and(|s| Arc::ptr_eq(s, &session)) {
                *cached = None;
            }
            if !retry {
                return Err(EXPIRED.into());
            }
            retry = false;
        };
        if reply["isError"] == true {
            return Err("T3 작업 요청이 거절됐습니다. 프로젝트와 권한을 확인하세요.".into());
        }
        if reply["structuredContent"].is_object() {
            return Ok(reply["structuredContent"].take());
        }
        serde_json::from_str(reply["content"][0]["text"].as_str().ok_or(INVALID)?)
            .map_err(|_| INVALID.into())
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
        if !valid_id(id) {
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
    pub async fn launch(&self, prompt: &str, request: &str) -> Result<Thread, String> {
        if !self.write || prompt.trim().is_empty() || prompt.chars().count() > 8000 {
            return Err("실행 권한과 요청 내용을 확인하세요.".into());
        }
        let title = format!("BotTalks · {}", request.chars().take(8).collect::<String>());
        let args = json!({
            "projectId": self.project, "clientRequestId": request, "title": title,
            "runtimeMode": "approval-required", "workspaceStrategy": {"type":"worktree"},
            "message": prompt
        });
        let res = self.call(LAUNCH, args).await?;
        let mut t = parse_thread(&res, &self.project)?;
        t.title = title;
        Ok(t)
    }
}

fn rpc_result(mut reply: Value, id: &Value) -> Result<Value, String> {
    if reply.get("error").is_some() {
        return Err("T3 작업 요청이 거절됐습니다. 프로젝트와 권한을 확인하세요.".into());
    }
    if reply["id"] != *id || !reply["result"].is_object() {
        return Err(INVALID.into());
    }
    Ok(reply["result"].take())
}

fn stream_reply(data: &[u8], id: &Value) -> Option<Result<Value, String>> {
    let input = std::str::from_utf8(data).ok()?;
    let normalized = input.replace("\r\n", "\n");
    let end = normalized.rfind("\n\n")?;
    for block in normalized[..end].split("\n\n") {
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
        assert!(Connector::new(9, "bad?a", true).is_err());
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
    }
}
