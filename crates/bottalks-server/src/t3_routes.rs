//! Bind a Campfire root message to one project-scoped T3 thread.
//! The stored value contains no prompt, tool log, message text or credential.
mod center;
mod github;

use crate::{
    extractors::{ApiError, ExtractOwner, json_no_store},
    state::AppState,
    t3_history::{History, Operation, Outcome},
};
use axum::{
    Json, Router,
    extract::{Path, RawQuery, State},
    http::{StatusCode, request::Parts},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use bottalks_core::{
    asks::answers,
    error::CoreError,
    models::{Message, Room, now_ms},
    room_logic::post as post_message,
};
use bottalks_t3::{Connector, Refusal, SendError, Status, Thread, valid_text};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    env,
    sync::{Arc, Mutex as StdMutex},
    time::Instant,
};
use tokio::sync::Mutex;

pub(crate) struct RootLockGuard<'a> {
    active: &'a StdMutex<HashSet<String>>,
    key: String,
}
impl Drop for RootLockGuard<'_> {
    fn drop(&mut self) {
        let mut set = self.active.lock().unwrap_or_else(|e| e.into_inner());
        set.remove(&self.key);
    }
}

pub(crate) struct Development {
    target: Option<Connector>,
    audit_root: Option<std::path::PathBuf>,
    audit_guard: Arc<Mutex<()>>,
    active_roots: StdMutex<HashSet<String>>,
}
impl Development {
    pub(crate) fn from_env() -> Self {
        let target = env::var("BOTTALKS_T3_PORT")
            .ok()
            .and_then(|v| v.parse::<u16>().ok())
            .zip(env::var("BOTTALKS_T3_PROJECT").ok())
            .and_then(|(port, id)| {
                Connector::new(
                    port,
                    &id,
                    env::var("BOTTALKS_T3_WRITE").as_deref() == Ok("1"),
                    env::var("BOTTALKS_T3_FULL_ACCESS").as_deref() == Ok("1"),
                )
                .ok()
            });
        Self {
            target,
            audit_root: env::var_os("BOTTALKS_T3_AUDIT_ROOT")
                .map(std::path::PathBuf::from)
                .filter(|p| p.is_absolute()),
            audit_guard: Arc::new(Mutex::new(())),
            active_roots: StdMutex::new(HashSet::new()),
        }
    }
    fn lock_root(&self, key: &str) -> Result<RootLockGuard<'_>, ApiError> {
        let mut set = self.active_roots.lock().unwrap_or_else(|e| e.into_inner());
        if !set.insert(key.to_owned()) {
            return Err(coded(400, "t3_busy", "요청을 처리 중입니다."));
        }
        Ok(RootLockGuard {
            active: &self.active_roots,
            key: key.to_owned(),
        })
    }
    fn connector(&self) -> Result<&Connector, ApiError> {
        self.target
            .as_ref()
            .ok_or_else(|| ApiError::bad("T3 연결 설정이 없습니다."))
    }
}

pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/t3/center", post(center::handle))
        .route("/api/t3/connect", post(connect))
        .route("/api/t3/disconnect", post(disconnect))
        .route("/api/t3/callback", get(callback))
        .route("/api/rooms/{room}/t3/{n}", post(task))
        .layer(axum::extract::DefaultBodyLimit::max(64 * 1024))
}

async fn connect(
    _: ExtractOwner,
    State(state): State<Arc<AppState>>,
) -> Result<Response, ApiError> {
    let t3 = state.t3.connector()?;
    let url = t3.begin(state.port).await.map_err(ApiError::bad)?;
    let access = match (t3.writable(), t3.accepts_full()) {
        (true, true) => "full",
        (true, false) => "write",
        _ => "read",
    };
    Ok(json_no_store(json!({"url":url,"access":access})))
}
async fn disconnect(
    _: ExtractOwner,
    State(state): State<Arc<AppState>>,
) -> Result<Response, ApiError> {
    state.t3.connector()?.disconnect().await;
    Ok(json_no_store(json!({"ok":true})))
}
const FAILED: &str = "T3 연결에 실패했습니다. 다시 연결하세요.";
// After a failure the tab still offers the used sign-in link until the connection is checked.
const AGAIN: &str = "봇톡스 개발 탭에서 「연결 확인」을 누르면 「T3 연결」 단추가 다시 나옵니다.";
#[derive(Default)]
struct Callback {
    state: Option<String>,
    code: Option<String>,
    iss: Option<String>,
    error: Option<String>,
}
fn parse_callback_query(raw: &str) -> Result<Callback, ()> {
    let mut cb = Callback::default();
    for (k, v) in url::form_urlencoded::parse(raw.as_bytes()) {
        let slot = match k.as_ref() {
            "state" => &mut cb.state,
            "code" => &mut cb.code,
            "iss" => &mut cb.iss,
            "error" => &mut cb.error,
            _ => continue,
        };
        if slot.is_some() {
            return Err(());
        }
        *slot = Some(v.into_owned());
    }
    Ok(cb)
}
async fn callback(
    State(state): State<Arc<AppState>>,
    RawQuery(raw_query): RawQuery,
    parts: Parts,
) -> Result<Response, ApiError> {
    let host = parts
        .headers
        .get(axum::http::header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if host != format!("127.0.0.1:{}", state.port) {
        return Err(ApiError::forbidden("허용되지 않은 주소"));
    }
    let parsed = parse_callback_query(raw_query.as_deref().unwrap_or(""));
    let result = match (state.t3.target.as_ref(), parsed) {
        (None, _) | (_, Err(_)) => Err(FAILED.to_string()),
        (Some(connector), Ok(q)) if q.error.is_some() => {
            if let Some(st) = q.state.as_deref() {
                connector.cancel_pending(st).await;
            }
            Err("T3에서 거부해 연결하지 않았습니다.".to_string())
        }
        (Some(connector), Ok(q)) => match (q.state.as_deref(), q.code.as_deref()) {
            (Some(st), Some(code)) => connector.finish(st, code, q.iss.as_deref()).await,
            _ => Err(FAILED.to_string()),
        },
    };
    // The reasons are fixed texts of our own, never a value from the request or from T3.
    let (code, msg) = match result {
        Ok(()) => (
            StatusCode::OK,
            "T3 연결 완료. 이 탭을 닫고 봇톡스 개발 탭에서 「연결 확인」을 누르세요.".to_string(),
        ),
        Err(reason) => (StatusCode::BAD_REQUEST, format!("{reason} {AGAIN}")),
    };
    Ok((
        code,
        [
            ("content-type", "text/plain; charset=utf-8"),
            ("x-content-type-options", "nosniff"),
            ("cache-control", "no-store"),
            ("referrer-policy", "no-referrer"),
            (
                "content-security-policy",
                "default-src 'none'; frame-ancestors 'none'",
            ),
        ],
        msg,
    )
        .into_response())
}

#[derive(Deserialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum Action {
    Status,
    List,
    Link {
        thread_id: String,
    },
    Refresh {
        thread_id: String,
    },
    Launch {
        prompt: String,
    },
    ClearPending {
        request_id: String,
    },
    Unlink {
        thread_id: String,
    },
    Share {
        thread_id: String,
        text: String,
    },
    /// Sends `text`, the owner's version of message `n`, to the linked thread.
    Send {
        thread_id: String,
        n: usize,
        text: String,
        /// The last time this answer was sent, as far as the owner saw it.
        #[serde(default)]
        sent_at: Option<i64>,
    },
    ClearOutgoing {
        request_id: String,
    },
}
impl Action {
    fn operation(&self) -> Option<Operation> {
        Some(match self {
            Self::Status => return None,
            Self::List => Operation::List,
            Self::Link { .. } => Operation::Link,
            Self::Refresh { .. } => Operation::Refresh,
            Self::Launch { .. } => Operation::Launch,
            Self::Share { .. } => Operation::Share,
            Self::Unlink { .. } => Operation::Unlink,
            Self::ClearPending { .. } => Operation::ClearPending,
            Self::Send { .. } => Operation::Send,
            Self::ClearOutgoing { .. } => Operation::ClearOutgoing,
        })
    }
}

fn coded(status: u16, code: &str, message: &str) -> ApiError {
    ApiError(CoreError::with_code(status, code, message))
}

fn failure(message: &str) -> Outcome {
    match bottalks_t3::failure_code(message) {
        "network" => Outcome::Network,
        "auth" => Outcome::Auth,
        "invalid" => Outcome::Invalid,
        _ => Outcome::Rejected,
    }
}

fn observed(status: Status) -> Outcome {
    match status {
        Status::Running => Outcome::Running,
        Status::NeedsInput => Outcome::NeedsInput,
        Status::Done => Outcome::Done,
        Status::Failed => Outcome::Failed,
        Status::Unknown => Outcome::Unknown,
    }
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "phase")]
enum Binding {
    Starting {
        request: String,
    },
    Linked {
        thread: Thread,
        checked: i64,
        #[serde(default)]
        review: Box<center::Review>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        outgoing: Option<Outgoing>,
    },
}

/// A message to T3 whose result is not known. It is stored before the call, and nothing else is
/// sent until T3 answers or the owner has looked.
#[derive(Clone, Serialize, Deserialize)]
struct Outgoing {
    request: String,
    n: usize,
    at: i64,
}

const UNCONFIRMED: &str = "t3_send_unconfirmed";
/// These errors are fixed texts, because those of T3 can quote the message.
fn explain(error: SendError) -> (&'static str, &'static str, Outcome) {
    let (code, text) = match error {
        SendError::Uncertain => {
            return (
                UNCONFIRMED,
                "T3에 도착했는지 확인하지 못했습니다. T3에서 확인하세요. 자동으로 다시 보내지 않습니다.",
                Outcome::Unknown,
            );
        }
        SendError::NotSent(reason) => {
            return (
                "t3_send_offline",
                "T3에 연결하지 못해 보내지 않았습니다. 연결을 확인하세요.",
                failure(reason),
            );
        }
        SendError::Refused(Refusal::Mode) => (
            "t3_send_mode",
            "이 작업은 봇톡스보다 넓은 권한으로 실행됩니다. 보내지 않았습니다. T3에서 직접 보내세요.",
        ),
        SendError::Refused(Refusal::Waiting) => (
            "t3_send_waiting",
            "이 작업은 질문에 대한 답을 기다립니다. 보내지 않았습니다. T3에서 먼저 답하세요.",
        ),
        SendError::Refused(Refusal::NotFound) => (
            "t3_send_missing",
            "T3에 이 작업이 없습니다. 보내지 않았습니다.",
        ),
        SendError::Refused(Refusal::NotSendable) => (
            "t3_send_closed",
            "이 작업은 메시지를 받지 않습니다. 보내지 않았습니다. T3에서 보관됐는지 확인하세요.",
        ),
        SendError::Refused(Refusal::Denied) => (
            "t3_send_denied",
            "T3에서 메시지를 받지 않았습니다. 보내지 않았습니다. 연결 권한을 확인하세요.",
        ),
    };
    (code, text, Outcome::Rejected)
}

fn validate_root(room: Option<&Room>, n: usize, allow_archived: bool) -> Result<&Room, ApiError> {
    room.filter(|r| {
        r.is_chat()
            && (allow_archived || r.archived != Some(true))
            && r.messages
                .iter()
                .any(|m| m.n == n && m.kind != "note" && !m.text.starts_with("↳ #"))
    })
    .ok_or_else(|| ApiError::not_found("열린 채팅방의 원글을 선택하세요."))
}

fn validate(room: Option<&Room>, n: usize) -> Result<&Room, ApiError> {
    validate_root(room, n, false)
}

fn linked(id: &str, binding: &Option<Binding>) -> Result<(), ApiError> {
    if matches!(binding,Some(Binding::Linked{thread,..}) if thread.id==id) {
        Ok(())
    } else {
        Err(ApiError::bad(
            "연결된 작업이 바뀌었습니다. 다시 확인하세요.",
        ))
    }
}
fn confirmed(binding: &Option<Binding>) -> Result<(), ApiError> {
    if matches!(
        binding,
        Some(Binding::Linked {
            outgoing: Some(_),
            ..
        })
    ) {
        return Err(coded(
            409,
            UNCONFIRMED,
            "앞서 보낸 메시지가 도착했는지 T3에서 먼저 확인하세요.",
        ));
    }
    Ok(())
}
/// T3 already knows what came from there.
fn sendable(room: &Room, root: usize) -> impl Iterator<Item = &Message> {
    answers(room, root).filter(|m| !m.extra.contains_key("t3Share"))
}
fn sent_at(message: &Message) -> Option<i64> {
    message.extra.get("t3Sent")?["at"].as_i64()
}
/// The room may have changed during the call, so this marks the message in the room of now.
async fn mark_sent(
    state: &Arc<AppState>,
    room: &str,
    n: usize,
    thread: &str,
) -> Result<(), ApiError> {
    let missing = || ApiError::not_found("보낸 답을 찾을 수 없습니다.");
    let mut rooms = state.rooms.write().await;
    let mut copy = rooms.get(room).ok_or_else(missing)?.clone();
    copy.messages
        .iter_mut()
        .find(|m| m.n == n)
        .ok_or_else(missing)?
        .extra
        .insert("t3Sent".into(), json!({"thread":thread,"at":now_ms()}));
    state.store.save_room(&copy)?;
    rooms.insert(room.to_owned(), copy);
    drop(rooms);
    state.bump_room(room).await;
    Ok(())
}
fn share_tag(n: usize, thread: &str) -> String {
    format!("{n}:{thread}")
}
/// One result is shared once. An answer that went to T3 after that asks for a new result.
fn shared(room: &Room, n: usize, thread: &str) -> bool {
    let tag = share_tag(n, thread);
    let share = room
        .messages
        .iter()
        .rfind(|m| m.extra.get("t3Share").and_then(Value::as_str) == Some(&tag));
    share.is_some_and(|share| {
        !room.messages.iter().any(|m| {
            m.extra
                .get("t3Sent")
                .is_some_and(|sent| sent["thread"] == thread)
                && sent_at(m) > Some(share.at)
        })
    })
}
async fn record(
    state: &AppState,
    room: &str,
    n: usize,
    key: &str,
    previous: Option<&Binding>,
    mut thread: Thread,
) -> Result<Binding, ApiError> {
    // Never recreate metadata if the room disappeared during the network call,
    // but preserve completed launch/refresh state even if the room was archived mid-flight.
    let rooms = state.rooms.read().await;
    validate_root(rooms.get(room), n, true)?;
    let summary = thread.summary.take();
    // Never carry a decision across runs, unlink/relink, or an ambiguous result.
    let review = match previous {
        Some(Binding::Linked {
            thread: old,
            review,
            ..
        }) if thread.status == Status::Done
            && old.status == Status::Done
            && old.id == thread.id
            && old.run_id.is_some()
            && old.run_id == thread.run_id =>
        {
            review.clone()
        }
        _ => Box::new(center::Review::new()),
    };
    let outgoing = match previous {
        Some(Binding::Linked { outgoing, .. }) => outgoing.clone(),
        _ => None,
    };
    let mut entry = Binding::Linked {
        review,
        thread,
        checked: now_ms(),
        outgoing,
    };
    state.store.save_kv(key, &json!(entry))?;
    if let Binding::Linked { thread, .. } = &mut entry {
        thread.summary = summary;
    }
    Ok(entry)
}
fn keep_outgoing(
    state: &AppState,
    key: &str,
    binding: &mut Option<Binding>,
    message: Option<Outgoing>,
) -> Result<(), ApiError> {
    if let Some(Binding::Linked { outgoing, .. }) = binding {
        *outgoing = message;
    }
    Ok(state.store.save_kv(key, &json!(binding))?)
}
fn binding_key(room: &str, n: usize, t: &Connector) -> String {
    format!(
        "t3:{}:{n}:{}:{}",
        hex::encode(room),
        t.origin(),
        t.project()
    )
}

async fn task(
    _: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Path((room, n)): Path<(String, usize)>,
    Json(action): Json<Action>,
) -> Result<Response, ApiError> {
    let development = &state.t3;
    let Some(t) = &development.target else {
        if !matches!(action, Action::Status) {
            return Err(ApiError::bad("T3 연결 설정이 없습니다."));
        }
        return Ok(json_no_store(json!({"mode":"offline","link":null})));
    };
    let key = binding_key(&room, n, t);
    // Bound memory independently of the number of archived threads.
    let _lock = development.lock_root(&key)?;
    validate(state.rooms.read().await.get(&room), n)?;
    let op = action.operation();
    let started = Instant::now();
    let result = execute(&state, &room, n, &key, t, action).await;
    let duration = started.elapsed().as_millis() as u64;
    let (mut data, outcome, status, skip_history, recovered_launch) = match result {
        Ok((body, outcome, skip_history, recovered_launch)) => (
            body,
            outcome,
            StatusCode::OK,
            skip_history,
            recovered_launch,
        ),
        Err(ApiError(e)) => {
            let outcome = if e.code.as_deref() == Some("t3_auth_required") {
                Outcome::Auth
            } else {
                failure(&e.message)
            };
            let mut body = json!({"error":e.message});
            if let Some(code) = e.code {
                body["code"] = json!(code);
            }
            (
                body,
                outcome,
                StatusCode::from_u16(e.status).unwrap_or(StatusCode::BAD_REQUEST),
                false,
                false,
            )
        }
    };

    // The root lock covers both updates. A deleted room must not regain history after a slow call.
    let rooms = state.rooms.read().await;
    validate_root(rooms.get(&room), n, true)?;
    let history_key = format!("{key}:history");
    let history = state.store.load_kv(&history_key).and_then(|raw| {
        let mut history: History = raw
            .map(serde_json::from_value)
            .transpose()
            .map_err(|_| CoreError::internal("작업 기록을 읽지 못했습니다."))?
            .unwrap_or_default();
        if let Some(op) = op
            && !skip_history
        {
            let ts = now_ms();
            history.record(ts, op, outcome, duration);
            if recovered_launch {
                history.recover_action(ts, Operation::Launch);
            }
            state.store.save_kv(&history_key, &json!(history))?;
        }
        Ok(history)
    });
    drop(rooms);
    // A bookkeeping error must never prompt a second launch or share.
    match history {
        Ok(history) => data["history"] = history.report(),
        Err(_) => tracing::warn!("T3 history unavailable"),
    }
    let mut response = json_no_store(data);
    *response.status_mut() = status;
    Ok(response)
}

async fn execute(
    state: &Arc<AppState>,
    room: &str,
    n: usize,
    key: &str,
    t: &Connector,
    action: Action,
) -> Result<(Value, Outcome, bool, bool), ApiError> {
    let mut binding: Option<Binding> = state
        .store
        .load_kv(key)?
        .map(serde_json::from_value)
        .transpose()
        .map_err(|_| ApiError::bad("연결 기록을 읽지 못했습니다."))?;
    let mut data = json!({"project":t.project(),"environment":t.origin(),"link":null});
    // An open message must be possible to close without T3 too.
    if !matches!(action, Action::Status | Action::ClearOutgoing { .. }) && !t.connected().await {
        return Err(ApiError(CoreError::with_code(
            403,
            "t3_auth_required",
            "T3 연결을 다시 승인하세요.",
        )));
    }
    let mut error = None;
    let mut failed = None;
    let mut skip_history = false;
    let mut recovered_launch = false;
    let picks_answer = matches!(action, Action::Status | Action::Send { .. });
    let observes_thread = matches!(
        action,
        Action::Refresh { .. } | Action::Link { .. } | Action::Launch { .. }
    );
    match action {
        Action::Status => {}
        Action::List => {
            let pending = match &binding {
                Some(Binding::Starting { request }) => Some(request.as_str()),
                _ => None,
            };
            let rows = t.list(pending).await.map_err(ApiError::bad)?;
            data["threads"] = json!(rows);
        }
        Action::Link { thread_id } => {
            let was_starting = matches!(&binding, Some(Binding::Starting { .. }));
            let request = match &binding {
                Some(Binding::Linked { .. }) => {
                    return Err(ApiError::bad("이미 연결된 작업이 있습니다."));
                }
                Some(Binding::Starting { request }) => Some(request.as_str()),
                None => None,
            };
            if !t
                .list(request)
                .await
                .map_err(ApiError::bad)?
                .iter()
                .any(|r| r.id == thread_id)
            {
                return Err(ApiError::forbidden("허용된 작업 목록에서 선택하세요."));
            }
            let row = t.read(&thread_id).await.map_err(ApiError::bad)?;
            binding = Some(record(state, room, n, key, binding.as_ref(), row).await?);
            recovered_launch = was_starting;
        }
        Action::Refresh { thread_id } => {
            linked(&thread_id, &binding)?;
            let result = match &binding {
                Some(Binding::Linked { thread, .. }) if thread.status == Status::Running => {
                    t.poll(&thread_id).await
                }
                _ => t.read(&thread_id).await,
            };
            match result {
                Ok(row) => {
                    binding = Some(record(state, room, n, key, binding.as_ref(), row).await?)
                }
                Err(e) => {
                    failed = Some(failure(&e));
                    error = Some(e);
                }
            }
        }
        Action::Launch { prompt } => {
            if !t.writable() {
                return Err(ApiError::forbidden("읽기 전용입니다."));
            }
            if binding.is_some() || prompt.trim().is_empty() || prompt.chars().count() > 8000 {
                return Err(ApiError::bad("기존 작업 또는 요청 내용을 확인하세요."));
            }
            let request = uuid::Uuid::new_v4().to_string();
            binding = Some(Binding::Starting {
                request: request.clone(),
            });
            {
                let rooms = state.rooms.read().await;
                validate(rooms.get(room), n)?;
                state.store.save_kv(key, &json!(binding))?;
            }
            match t.launch(&prompt, &request).await {
                Ok(thread) => binding = Some(record(state, room, n, key, None, thread).await?),
                Err(e) => {
                    failed = Some(failure(e.text));
                    error = Some(format!(
                        "{e} 시작 여부를 확인하세요. 자동으로 재실행하지 않습니다."
                    ))
                }
            }
        }
        // A failed transport is not proof that no task was created.
        // Require a matching, user-acknowledged attempt and a fresh successful lookup.
        Action::ClearPending { request_id } => {
            if !matches!(&binding, Some(Binding::Starting { request }) if request == &request_id)
                || !t
                    .list(Some(&request_id))
                    .await
                    .map_err(ApiError::bad)?
                    .is_empty()
            {
                return Err(ApiError::bad("기존 작업을 다시 확인하세요."));
            }
            state.store.delete_kv(key)?;
            binding = None;
        }
        Action::Unlink { thread_id } => {
            linked(&thread_id, &binding)?;
            confirmed(&binding)?;
            state.store.delete_kv(key)?;
            binding = None;
        }
        Action::Share { thread_id, text } => {
            linked(&thread_id, &binding)?;
            if text.trim().is_empty()
                || text.chars().count() > 3000
                || !matches!(binding,Some(Binding::Linked{ref thread,..}) if thread.status==Status::Done)
            {
                return Err(ApiError::bad("완료된 작업과 공유 내용을 확인하세요."));
            }
            let mut rooms = state.rooms.write().await;
            let mut copy = validate(rooms.get(room), n)?.clone();
            let mut posted = false;
            if !shared(&copy, n, &thread_id) {
                post_message(
                    &mut copy,
                    "T3 Code",
                    &format!("↳ #{n} {}", text.trim()),
                    "talk",
                    None,
                )?;
                copy.messages
                    .last_mut()
                    .unwrap()
                    .extra
                    .insert("t3Share".into(), json!(share_tag(n, &thread_id)));
                state.store.save_room(&copy)?;
                rooms.insert(room.to_owned(), copy);
                posted = true;
            }
            drop(rooms);
            if posted {
                state.bump_room(room).await;
            } else {
                skip_history = true;
                state.room_notifier(room).await.notify_waiters();
            }
        }
        Action::Send {
            thread_id,
            n: answer,
            text,
            sent_at: seen,
        } => {
            if !t.writable() {
                return Err(ApiError::forbidden("읽기 전용입니다."));
            }
            linked(&thread_id, &binding)?;
            confirmed(&binding)?;
            if !valid_text(&text) {
                return Err(ApiError::bad("보낼 내용을 1~8000자로 입력하세요."));
            }
            let request = uuid::Uuid::new_v4().to_string();
            {
                let rooms = state.rooms.read().await;
                let message = sendable(validate(rooms.get(room), n)?, n)
                    .find(|m| m.n == answer)
                    .ok_or_else(|| ApiError::bad("이 원글의 답만 보낼 수 있습니다."))?;
                if sent_at(message) != seen {
                    return Err(coded(
                        409,
                        "t3_send_repeated",
                        "이미 T3로 보낸 답입니다. 다시 보내려면 새로 확인하세요.",
                    ));
                }
                keep_outgoing(
                    state,
                    key,
                    &mut binding,
                    Some(Outgoing {
                        request: request.clone(),
                        n: answer,
                        at: now_ms(),
                    }),
                )?;
            }
            match t.send(&thread_id, &text, &request).await {
                Ok(sent) => {
                    let saved = async {
                        mark_sent(state, room, answer, &thread_id).await?;
                        let Some(Binding::Linked { thread, .. }) = &binding else {
                            unreachable!("linked() has checked it")
                        };
                        let thread = Thread {
                            status: sent.status,
                            run_id: sent.run_id,
                            ..thread.clone()
                        };
                        record(state, room, n, key, None, thread).await
                    };
                    match saved.await {
                        Ok(entry) => binding = Some(entry),
                        Err(_) => {
                            data["code"] = json!("t3_send_unsaved");
                            error = Some(
                                "T3로 보냈지만 기록을 저장하지 못했습니다. 다시 보내지 마세요."
                                    .into(),
                            );
                        }
                    }
                }
                Err(reason) => {
                    let (code, message, outcome) = explain(reason);
                    if reason != SendError::Uncertain {
                        let rooms = state.rooms.read().await;
                        validate_root(rooms.get(room), n, true)?;
                        keep_outgoing(state, key, &mut binding, None)?;
                    }
                    data["code"] = json!(code);
                    error = Some(message.into());
                    failed = Some(outcome);
                }
            }
        }
        // The owner has looked in T3. Only they can tell whether the message is there.
        Action::ClearOutgoing { request_id } => {
            if !matches!(
                &binding,
                Some(Binding::Linked { outgoing: Some(open), .. }) if open.request == request_id
            ) {
                return Err(ApiError::bad("보낸 메시지를 다시 확인하세요."));
            }
            let rooms = state.rooms.read().await;
            validate_root(rooms.get(room), n, true)?;
            keep_outgoing(state, key, &mut binding, None)?;
        }
    }
    let rooms = state.rooms.read().await;
    let r = validate_root(rooms.get(room), n, true)?;
    let outcome = match (&binding, failed) {
        (_, Some(reason)) => reason,
        (Some(Binding::Linked { thread, .. }), None) if observes_thread => observed(thread.status),
        _ => Outcome::Ok,
    };
    data["link"] = match binding {
        Some(Binding::Starting { request }) => {
            let short: String = request.chars().take(8).collect();
            json!({"id":"","requestId":request,"title":format!("BotTalks · {short}"),"status":"starting"})
        }
        Some(Binding::Linked {
            mut thread,
            checked,
            outgoing,
            ..
        }) => {
            thread.run_id = None;
            let mut row = json!(thread);
            row["checkedAt"] = json!(checked);
            row["shared"] = json!(shared(r, n, &thread.id));
            if let Some(open) = outgoing {
                row["status"] = json!("sendUnconfirmed");
                row["requestId"] = json!(open.request);
                row["n"] = json!(open.n);
            }
            if picks_answer && t.writable() {
                data["answers"] = json!(sendable(r, n).map(|m| m.n).collect::<Vec<_>>());
            }
            row
        }
        None => Value::Null,
    };
    drop(rooms);
    let online = t.connected().await;
    data["canConnect"] = json!(!online);
    data["mode"] = json!(if !online {
        "offline"
    } else if t.writable() {
        "write"
    } else {
        "read"
    });
    data["error"] = json!(error);
    Ok((data, outcome, skip_history, recovered_launch))
}
