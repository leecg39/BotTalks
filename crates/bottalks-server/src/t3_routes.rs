//! Bind a Campfire root message to one project-scoped T3 thread.
//! The stored value contains no prompt, tool log, message text or credential.
use crate::{
    extractors::{ApiError, ExtractOwner, json_no_store},
    state::AppState,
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
};
use tokio::sync::Mutex;

pub(crate) struct Development {
    target: Option<Connector>,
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
            stripes: std::array::from_fn(|_| Mutex::new(())),
            hashes: RandomState::new(),
        }
    }
    fn connector(&self) -> Result<&Connector, ApiError> {
        self.target
            .as_ref()
            .ok_or_else(|| ApiError::bad("T3 연결 설정이 없습니다."))
    }
}

pub fn router() -> Router<Arc<AppState>> {
    Router::new()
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
#[derive(Serialize, Deserialize)]
#[serde(tag = "phase")]
enum Binding {
    Starting { request: String },
    Linked { thread: Thread, checked: i64 },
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
    mut thread: Thread,
) -> Result<Binding, ApiError> {
    // Never recreate metadata if the room disappeared during the network call,
    // but preserve completed launch/refresh state even if the room was archived mid-flight.
    let rooms = state.rooms.read().await;
    validate_root(rooms.get(room), n, true)?;
    let summary = thread.summary.take();
    let mut entry = Binding::Linked {
        thread,
        checked: now_ms(),
    };
    state.store.save_kv(key, &json!(entry))?;
    if let Binding::Linked { thread, .. } = &mut entry {
        thread.summary = summary;
    }
    Ok(entry)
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
    let key = format!(
        "t3:{}:{n}:{}:{}",
        hex::encode(&room),
        t.origin(),
        t.project()
    );
    // Bound memory independently of the number of archived threads.
    let slot = development.hashes.hash_one(&key) as usize % development.stripes.len();
    let _lock = development.stripes[slot]
        .try_lock()
        .map_err(|_| ApiError::bad("요청을 처리 중입니다."))?;
    validate(state.rooms.read().await.get(&room), n)?;
    let mut binding: Option<Binding> = state
        .store
        .load_kv(&key)?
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
            binding = Some(record(&state, &room, n, &key, row).await?);
        }
        Action::Refresh { thread_id } => {
            linked(&thread_id, &binding)?;
            match t.read(&thread_id).await {
                Ok(row) => binding = Some(record(&state, &room, n, &key, row).await?),
                Err(e) => error = Some(e),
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
                validate(rooms.get(&room), n)?;
                state.store.save_kv(&key, &json!(binding))?;
            }
            match t.launch(&prompt, &request).await {
                Ok(thread) => binding = Some(record(&state, &room, n, &key, thread).await?),
                Err(e) => {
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
            state.store.delete_kv(&key)?;
            binding = None;
        }
        Action::Unlink { thread_id } => {
            linked(&thread_id, &binding)?;
            state.store.delete_kv(&key)?;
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
            let mut copy = validate(rooms.get(&room), n)?.clone();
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
                rooms.insert(room.clone(), copy);
                posted = true;
            }
            drop(rooms);
            if posted {
                state.bump_room(&room).await;
            } else {
                state.room_notifier(&room).await.notify_waiters();
            }
        }
    }
    let rooms = state.rooms.read().await;
    let r = validate_root(rooms.get(&room), n, true)?;
    data["link"] = match binding {
        Some(Binding::Starting { request }) => {
            let short: String = request.chars().take(8).collect();
            json!({"id":"","requestId":request,"title":format!("BotTalks · {short}"),"status":"starting"})
        }
        Some(Binding::Linked { thread, checked }) => {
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
    Ok(json_no_store(data))
}
