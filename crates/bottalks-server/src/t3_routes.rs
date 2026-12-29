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
    extract::{Path, Query, State},
    http::{StatusCode, request::Parts},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use bottalks_core::{
    error::CoreError,
    models::{Room, now_ms},
    room_logic::post as post_message,
};
use bottalks_t3::{Connector, Status, Thread};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    env,
    hash::{BuildHasher, RandomState},
    sync::Arc,
    time::Instant,
};
use tokio::sync::Mutex;

pub(crate) struct Development {
    target: Option<Connector>,
    audit_root: Option<std::path::PathBuf>,
    audit_guard: Arc<Mutex<()>>,
    stripes: [Mutex<()>; 64],
    hashes: RandomState,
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
                )
                .ok()
            });
        Self {
            target,
            audit_root: env::var_os("BOTTALKS_T3_AUDIT_ROOT")
                .map(std::path::PathBuf::from)
                .filter(|p| p.is_absolute()),
            audit_guard: Arc::new(Mutex::new(())),
            stripes: std::array::from_fn(|_| Mutex::new(())),
            hashes: RandomState::new(),
        }
    }
    fn lock_root(&self, key: &str) -> Result<tokio::sync::MutexGuard<'_, ()>, ApiError> {
        let slot = self.hashes.hash_one(key) as usize % self.stripes.len();
        self.stripes[slot]
            .try_lock()
            .map_err(|_| ApiError::bad("요청을 처리 중입니다."))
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
    let url = state
        .t3
        .connector()?
        .begin(state.port)
        .await
        .map_err(ApiError::bad)?;
    Ok(json_no_store(json!({"url":url})))
}
async fn disconnect(
    _: ExtractOwner,
    State(state): State<Arc<AppState>>,
) -> Result<Response, ApiError> {
    state.t3.connector()?.disconnect().await;
    Ok(json_no_store(json!({"ok":true})))
}
#[derive(Deserialize)]
struct Callback {
    state: Option<String>,
    code: Option<String>,
    iss: Option<String>,
    error: Option<String>,
}
async fn callback(
    State(state): State<Arc<AppState>>,
    Query(q): Query<Callback>,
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
    let result = match state.t3.target.as_ref() {
        None => Err("unconfigured".to_string()),
        Some(connector) if q.error.is_some() => {
            if let Some(st) = q.state.as_deref() {
                connector.cancel_pending(st).await;
            }
            Err("denied".to_string())
        }
        Some(connector) => match (q.state.as_deref(), q.code.as_deref()) {
            (Some(st), Some(code)) => connector.finish(st, code, q.iss.as_deref()).await,
            _ => Err("invalid".to_string()),
        },
    };
    let (code, msg) = match result {
        Ok(()) => (
            StatusCode::OK,
            "T3 연결 완료. 이 탭을 닫고 봇톡스 개발 탭에서 「연결 확인」을 누르세요.",
        ),
        Err(_) => (
            StatusCode::BAD_REQUEST,
            "T3 연결에 실패했습니다. 봇톡스에서 다시 연결하세요.",
        ),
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
    Link { thread_id: String },
    Refresh { thread_id: String },
    Launch { prompt: String },
    ClearPending { request_id: String },
    Unlink { thread_id: String },
    Share { thread_id: String, text: String },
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
        })
    }
}

fn failure(message: &str) -> Outcome {
    match bottalks_t3::failure_code(message) {
        "network" => Outcome::Network,
        "auth" => Outcome::Auth,
        "invalid" => Outcome::Invalid,
        _ => Outcome::Rejected,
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
    },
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
fn shared(room: &Room, tag: &str) -> bool {
    room.messages
        .iter()
        .any(|m| m.extra.get("t3Share").and_then(Value::as_str) == Some(tag))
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
    let mut entry = Binding::Linked {
        review,
        thread,
        checked: now_ms(),
    };
    state.store.save_kv(key, &json!(entry))?;
    if let Binding::Linked { thread, .. } = &mut entry {
        thread.summary = summary;
    }
    Ok(entry)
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
    let (mut data, outcome, status) = match result {
        Ok((body, outcome)) => (body, outcome, StatusCode::OK),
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
            )
        }
    };

    // The stripe covers both updates. A deleted room must not regain history after a slow call.
    let rooms = state.rooms.read().await;
    validate_root(rooms.get(&room), n, true)?;
    let history_key = format!("{key}:history");
    let history = state.store.load_kv(&history_key).and_then(|raw| {
        let mut history: History = raw
            .map(serde_json::from_value)
            .transpose()
            .map_err(|_| CoreError::internal("작업 기록을 읽지 못했습니다."))?
            .unwrap_or_default();
        if let Some(op) = op {
            history.record(now_ms(), op, outcome, duration);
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
) -> Result<(Value, Outcome), ApiError> {
    let mut binding: Option<Binding> = state
        .store
        .load_kv(key)?
        .map(serde_json::from_value)
        .transpose()
        .map_err(|_| ApiError::bad("연결 기록을 읽지 못했습니다."))?;
    let mut data = json!({"project":t.project(),"environment":t.origin(),"link":null});
    if !matches!(action, Action::Status) && !t.connected().await {
        return Err(ApiError(CoreError::with_code(
            403,
            "t3_auth_required",
            "T3 연결을 다시 승인하세요.",
        )));
    }
    let mut error = None;
    let mut failed = None;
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
                    failed = Some(failure(&e));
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
            let tag = format!("{n}:{thread_id}");
            let mut posted = false;
            if !shared(&copy, &tag) {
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
                    .insert("t3Share".into(), json!(tag));
                state.store.save_room(&copy)?;
                rooms.insert(room.to_owned(), copy);
                posted = true;
            }
            drop(rooms);
            if posted {
                state.bump_room(room).await;
            } else {
                state.room_notifier(room).await.notify_waiters();
            }
        }
    }
    let rooms = state.rooms.read().await;
    let r = validate_root(rooms.get(room), n, true)?;
    let outcome = match (&binding, failed) {
        (_, Some(reason)) => reason,
        (Some(Binding::Linked { thread, .. }), None) if observes_thread => match thread.status {
            Status::Running => Outcome::Running,
            Status::NeedsInput => Outcome::NeedsInput,
            Status::Done => Outcome::Done,
            Status::Failed => Outcome::Failed,
            Status::Unknown => Outcome::Unknown,
        },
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
            ..
        }) => {
            thread.run_id = None;
            let mut row = json!(thread);
            row["checkedAt"] = json!(checked);
            row["shared"] = json!(shared(r, &format!("{n}:{}", thread.id)));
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
    Ok((data, outcome))
}
