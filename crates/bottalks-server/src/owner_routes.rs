use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::header::{
    CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_SECURITY_POLICY, CONTENT_TYPE, HOST,
    REFERRER_POLICY, X_CONTENT_TYPE_OPTIONS,
};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use bottalks_agents::browser::BROWSER_AGENTS;
use bottalks_connectors::grok_bot::{grok_bot_data_dir, read_grok_bot_info};
use bottalks_connectors::openbot::{
    read_local_openbot_connection, test_openbot_webhook, validate_webhook_input,
};
use bottalks_connectors::webguest::{PRESETS, WebGuestRecord, guest_of};
use bottalks_core::asks::{WakePolicy, question_line};
use bottalks_core::auth::write_file_atomic_600;
use bottalks_core::config::{DEFAULT_HOLD_HOURS, save_hold_hours};
use bottalks_core::error::CoreError;
use bottalks_core::models::{Message, Person, ProfileEntry, Room, WEB_MUX, now_ms};
use bottalks_core::room_logic::{
    NewChatMember, WakeMode, chat_add, chat_cancel_held, chat_fail, chat_join, chat_late,
    chat_leave, chat_pass, chat_post, chat_progress, chat_say, chat_tell, chat_wait_for,
    finish_room, meeting_begin, meeting_close, meeting_join, meeting_leave, meeting_pass,
    meeting_reach, meeting_reinvite, meeting_resume, meeting_say, meeting_tell, meeting_wait_for,
    new_chat, new_room, post as room_post, short_name,
};
use bottalks_core::secret::{SecretString, constant_time_str_eq};
use bottalks_core::self_chat::{AddNoteInput, SaveDraftInput, add_note, save_draft};
use bottalks_core::service::{
    connect_or_disconnect_tool, find_binary, install_autostart_opts, is_autostart_installed,
    tool_status_all, uninstall_autostart_opts,
};
use bottalks_remote::tailscale;
use bottalks_scheduler::{
    ScheduleActionInput, apply_schedule_action, snapshot as schedule_snapshot,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::sync::Arc;
use std::time::Duration;

use crate::assets::{
    EmbeddedAssets, SW_JS, app_names, is_allowed_image_asset, is_allowed_js_asset, render_ui_html,
};
use crate::extractors::{ApiError, ExtractOwner, ExtractOwnerOrPlugin, RoomCaller, json_no_store};
use crate::state::{
    ASIDE, AppState, AsideSessionItem, DOTS, MUSE, OPENBOT, ORCA, OpenBotItem, PICKLE, TOOL,
    ToolItem, UploadBuffer, VERSION, WEB, app_dir_string, file_content_type, is_program_machine,
    is_valid_media_name, plug_harness, prompts_of, read_dots_config, room_logo_harnesses,
    self_codes,
};
use crate::update;

pub fn build_owner_router(state: Arc<AppState>) -> Router {
    Router::new()
        .merge(crate::t3_routes::router())
        // Static UI & PWA
        .route("/", get(get_index))
        .route("/manifest.webmanifest", get(get_manifest))
        .route("/sw.js", get(get_sw))
        .route("/assets/{name}", get(get_asset))
        // Health & presence
        .route("/api/hello", get(get_hello))
        .route("/api/mobile-presence", get(get_mobile_presence))
        // Self-chat
        .route("/api/self-chat", get(get_self_chat))
        .route("/api/self-chat/notes", post(post_self_chat_note))
        .route("/api/self-chat/drafts", post(post_self_chat_draft))
        .route("/api/self-chat/link-preview", post(post_link_preview))
        .route("/api/self-chat/link-image/{key}", get(get_link_image))
        .route("/api/self-chat/push", get(get_push_key))
        .route("/api/self-chat/push/subscribe", post(post_push_subscribe))
        .route(
            "/api/self-chat/push/unsubscribe",
            post(post_push_unsubscribe),
        )
        .route("/api/self-chat/push/wake", post(post_push_wake))
        // Peers
        .route("/api/peers", get(get_peers))
        // Rooms
        .route("/api/rooms", get(get_rooms).post(post_rooms))
        .route("/api/rooms-order", post(post_rooms_order))
        .route("/api/rooms/{id}", get(get_room))
        .route("/api/rooms/{id}/tell", post(post_room_tell))
        .route("/api/rooms/{id}/add", post(post_room_add))
        .route("/api/rooms/{id}/kick", post(post_room_kick))
        .route(
            "/api/rooms/{id}/asks/{n}/cancel",
            post(post_room_ask_cancel),
        )
        .route("/api/rooms/{id}/rename", post(post_room_rename))
        .route("/api/rooms/{id}/pin", post(post_room_pin))
        .route("/api/rooms/{id}/archive", post(post_room_archive))
        .route("/api/rooms/{id}/plugins", post(post_room_plugins))
        .route("/api/rooms/{id}/delete", post(post_room_delete))
        .route("/api/rooms/{id}/resume", post(post_room_resume))
        .route("/api/rooms/{id}/reinvite", post(post_room_reinvite))
        .route("/api/rooms/{id}/begin", post(post_room_begin))
        .route("/api/rooms/{id}/close", post(post_room_close))
        .route("/api/rooms/{id}/end", post(post_room_end))
        .route("/api/rooms/{id}/fix", post(post_room_fix))
        .route("/api/rooms/{id}/answer", post(post_room_answer))
        .route(
            "/api/rooms/{id}/schedules",
            get(get_room_schedules).post(post_room_schedules),
        )
        // Participant turn endpoints
        .route("/api/rooms/{id}/wait", get(get_room_wait))
        .route("/api/rooms/{id}/say", post(post_room_say))
        .route("/api/rooms/{id}/progress", post(post_room_progress))
        .route("/api/rooms/{id}/pass", post(post_room_pass))
        .route("/api/rooms/{id}/leave", post(post_room_leave))
        .route("/api/rooms/{id}/reach", post(post_room_reach))
        .route("/api/rooms/{id}/post", post(post_room_post))
        .route("/api/rooms/{id}/card", post(post_room_card))
        .route("/api/rooms/{id}/aside", post(post_room_aside))
        .route("/api/rooms/{id}/choose", post(post_room_choose))
        // Media & chunked upload (per-route body limits)
        .route(
            "/api/media",
            post(post_media).layer(DefaultBodyLimit::max(12 * 1024 * 1024)),
        )
        .route("/api/media/{name}", get(get_media))
        .route(
            "/api/upload",
            post(post_upload).layer(DefaultBodyLimit::max(4 * 1024 * 1024)),
        )
        // Bridges
        .route("/api/pickle", get(bridge_pickle).post(bridge_pickle))
        .route(
            "/api/pickle/profile",
            post(post_pickle_profile).layer(DefaultBodyLimit::max(4 * 1024 * 1024)),
        )
        .route("/api/muse", get(bridge_muse).post(bridge_muse))
        .route(
            "/api/muse/profile",
            post(post_muse_profile).layer(DefaultBodyLimit::max(4 * 1024 * 1024)),
        )
        .route("/api/aside", get(bridge_aside).post(bridge_aside))
        .route("/api/openbot", get(bridge_openbot).post(bridge_openbot))
        .route(
            "/api/openbot/avatar",
            post(post_openbot_avatar).layer(DefaultBodyLimit::max(4 * 1024 * 1024)),
        )
        .route("/api/dots", get(bridge_dots).post(bridge_dots))
        .route("/api/toolrun", get(bridge_toolrun).post(bridge_toolrun))
        .route("/api/browser-agent/{id}", get(bridge_browser_agent))
        .route("/api/desk", get(get_desk).post(post_desk))
        // Setup
        .route("/api/setup", get(get_setup))
        .route("/api/setup/star", get(get_setup_star).post(post_setup_star))
        .route(
            "/api/setup/update",
            get(get_setup_update).post(post_setup_update),
        )
        .route("/api/setup/web", get(get_setup_web))
        .route("/api/setup/web/on", post(post_setup_web_on))
        .route("/api/setup/web/guest", post(post_setup_web_guest))
        .route("/api/setup/web/pass", post(post_setup_web_pass))
        .route("/api/setup/web/remove", post(post_setup_web_remove))
        .route("/api/setup/web/wake", post(post_setup_web_wake))
        .route(
            "/api/setup/openbot",
            get(get_setup_openbot).post(post_setup_openbot),
        )
        .route("/api/setup/openbot/test", post(post_setup_openbot_test))
        .route("/api/setup/openbot/remove", post(post_setup_openbot_remove))
        .route("/api/setup/tailscale", get(get_setup_tailscale))
        .route(
            "/api/setup/tailscale/serve",
            post(post_setup_tailscale_serve),
        )
        .route("/api/setup/tailscale/qr", get(get_setup_tailscale_qr))
        .route("/api/setup/tailscale/add", post(post_setup_tailscale_add))
        .route(
            "/api/setup/tailscale/remove",
            post(post_setup_tailscale_remove),
        )
        .route("/api/setup/hold", post(post_setup_hold))
        .route("/api/setup/autostart", post(post_setup_autostart))
        .route("/api/setup/connect", post(post_setup_connect))
        .route("/api/setup/disconnect", post(post_setup_disconnect))
        .route("/api/setup/dots/token", post(post_setup_dots_token))
        .route("/api/setup/dots/pick", post(post_setup_dots_pick))
        .route(
            "/api/setup/pickle/passkey/start",
            post(post_setup_pickle_passkey_start),
        )
        .route(
            "/api/setup/pickle/passkey/cancel",
            post(post_setup_pickle_passkey_cancel),
        )
        .route(
            "/api/setup/pickle/passkey/status",
            get(get_setup_pickle_passkey_status),
        )
        .layer(DefaultBodyLimit::max(200 * 1024))
        .with_state(state)
}

async fn check_host_headers(state: &AppState, headers: &HeaderMap) -> Result<String, ApiError> {
    let host = headers
        .get(HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let rport = state.port.saturating_add(1);
    let allowed_local = [
        format!("127.0.0.1:{}", state.port),
        format!("127.0.0.1:{rport}"),
        format!("localhost:{}", state.port),
    ];
    if allowed_local.iter().any(|h| h == host) {
        return Ok(host.to_string());
    }
    if let Some(ts) = state.ts_host().await
        && ts == host
    {
        return Ok(host.to_string());
    }
    Err(ApiError::forbidden("허용되지 않은 주소"))
}

// ---------- Static UI & PWA ----------

async fn get_index(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    check_host_headers(&state, &headers).await?;
    let old_ui = std::env::var("AGENTTALK_OLD_UI").is_ok_and(|v| !v.is_empty());
    let html = render_ui_html(old_ui);
    let mut resp = (StatusCode::OK, html).into_response();
    let h = resp.headers_mut();
    h.insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    h.insert(CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    h.insert(
        CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(
            "default-src 'none'; style-src 'self' 'unsafe-inline'; script-src 'self' 'unsafe-inline'; connect-src 'self'; img-src 'self' blob: data:; media-src 'self' blob:; manifest-src 'self'; worker-src 'self'; frame-ancestors 'none'",
        ),
    );
    h.insert(REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    Ok(resp)
}

#[derive(Deserialize)]
struct ManifestQuery {
    k: Option<String>,
}

async fn get_manifest(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(q): Query<ManifestQuery>,
) -> Result<Response, ApiError> {
    check_host_headers(&state, &headers).await?;
    let (app_name, _) = app_names();
    let start_url = match q.k.as_deref() {
        Some(k) if state.tokens.verify_owner(Some(k)).is_ok() => {
            format!("/?k={}", state.tokens.owner_secret().expose())
        }
        _ => "/".to_string(),
    };
    let manifest = json!({
        "name": app_name,
        "short_name": "봇톡스",
        "id": "/",
        "start_url": start_url,
        "scope": "/",
        "display": "standalone",
        "display_override": ["window-controls-overlay", "standalone"],
        "background_color": "#171b25",
        "theme_color": "#171b25",
        "icons": [
            { "src": "/assets/bottalksiconsmall.png?v=4", "sizes": "192x192", "type": "image/png", "purpose": "any" },
            { "src": "/assets/bottalksicon.png?v=4", "sizes": "512x512", "type": "image/png", "purpose": "any maskable" }
        ]
    });
    let mut resp = (StatusCode::OK, manifest.to_string()).into_response();
    resp.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static("application/manifest+json; charset=utf-8"),
    );
    resp.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(resp)
}

async fn get_sw(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    check_host_headers(&state, &headers).await?;
    let mut resp = (StatusCode::OK, SW_JS).into_response();
    let h = resp.headers_mut();
    h.insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/javascript; charset=utf-8"),
    );
    h.insert(CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    h.insert(
        HeaderName::from_static("service-worker-allowed"),
        HeaderValue::from_static("/"),
    );
    Ok(resp)
}

async fn get_asset(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Result<Response, ApiError> {
    check_host_headers(&state, &headers).await?;
    let (content_type, cache, nosniff) =
        if matches!(name.as_str(), "bottalks.css" | "dev-center.css") {
            ("text/css; charset=utf-8", "no-cache", false)
        } else if is_allowed_js_asset(&name) {
            ("text/javascript; charset=utf-8", "no-cache", true)
        } else if is_allowed_image_asset(&name) {
            let ct = if name.ends_with(".svg") {
                "image/svg+xml"
            } else {
                "image/png"
            };
            (ct, "max-age=86400", false)
        } else {
            return Err(ApiError::not_found("없는 주소"));
        };

    let file = EmbeddedAssets::get(&name).ok_or_else(|| ApiError::not_found("없는 주소"))?;
    let mut resp = (StatusCode::OK, file.data.into_owned()).into_response();
    let h = resp.headers_mut();
    h.insert(CONTENT_TYPE, HeaderValue::from_static(content_type));
    h.insert(CACHE_CONTROL, HeaderValue::from_static(cache));
    if nosniff {
        h.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    }
    Ok(resp)
}

// ---------- Health & Presence ----------

async fn get_hello(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    check_host_headers(&state, &headers).await?;
    Ok(json_no_store(json!({
        "app": "agenttalk",
        "version": VERSION,
        "dir": app_dir_string(),
        "pid": std::process::id(),
        "runtime": "rust",
        "homeHash": bottalks_core::config::home_fingerprint(&state.paths.home),
    })))
}

async fn get_mobile_presence(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let host = headers
        .get(HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if host != format!("127.0.0.1:{}", state.port) {
        return Err(ApiError::forbidden("권한 없음"));
    }
    let connected = state.mobile_presence.lock().await.connected();
    Ok(json_no_store(json!({ "connected": connected })))
}

// ---------- Self-Chat ----------

#[derive(Deserialize)]
struct SelfChatQuery {
    status: Option<String>,
    since: Option<u64>,
}

async fn get_self_chat(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Query(q): Query<SelfChatQuery>,
) -> Result<Response, ApiError> {
    let sc = state.self_chat.lock().await;
    if q.status.is_some() || q.since == Some(sc.version) {
        return Ok(json_no_store(json!({ "version": sc.version })));
    }
    Ok(json_no_store(
        serde_json::to_value(&*sc).unwrap_or_else(|_| json!({ "version": 0, "notes": [] })),
    ))
}

async fn post_self_chat_note(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Json(raw): Json<Value>,
) -> Result<Response, ApiError> {
    let body: AddNoteInput =
        serde_json::from_value(raw).map_err(|_| ApiError::bad("메모 형식이 올바르지 않습니다"))?;
    let media_dir = state.paths.media_dir();
    let mut sc = state.self_chat.lock().await;
    add_note(&mut sc, body, |name| {
        let Some(ext) = is_valid_media_name(name) else {
            return false;
        };
        let Some(ct) = file_content_type(ext) else {
            return false;
        };
        (ct.starts_with("image/") || ct.starts_with("video/")) && media_dir.join(name).exists()
    })?;
    let snap = sc.clone();
    drop(sc);
    state
        .store
        .save_self_chat(&snap)
        .map_err(|_| ApiError(CoreError::internal("메모를 저장하지 못했습니다")))?;
    Ok(json_no_store(
        serde_json::to_value(&snap).unwrap_or_else(|_| json!({})),
    ))
}

async fn post_self_chat_draft(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Json(raw): Json<Value>,
) -> Result<Response, ApiError> {
    let body: SaveDraftInput =
        serde_json::from_value(raw).map_err(|_| ApiError::bad("초안 형식이 올바르지 않습니다"))?;
    let mut sc = state.self_chat.lock().await;
    save_draft(&mut sc, body)?;
    let snap = sc.clone();
    drop(sc);
    state
        .store
        .save_self_chat(&snap)
        .map_err(|_| ApiError(CoreError::internal("초안을 저장하지 못했습니다")))?;
    Ok(json_no_store(
        serde_json::to_value(&snap).unwrap_or_else(|_| json!({})),
    ))
}

async fn post_link_preview(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let url = body.get("url").and_then(|v| v.as_str()).unwrap_or("");
    let preview = state.links.preview(url).await;
    Ok(json_no_store(json!({ "preview": preview })))
}

async fn get_link_image(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Path(key): Path<String>,
) -> Result<Response, ApiError> {
    let img = state
        .links
        .image(&key)
        .await
        .ok_or_else(|| ApiError::not_found("미리보기 이미지가 없습니다"))?;
    let mut resp = (StatusCode::OK, img.bytes).into_response();
    let h = resp.headers_mut();
    if let Ok(ct) = HeaderValue::from_str(&img.content_type) {
        h.insert(CONTENT_TYPE, ct);
    }
    h.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(
        CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; sandbox"),
    );
    Ok(resp)
}

async fn get_push_key(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
) -> Result<Response, ApiError> {
    Ok(json_no_store(state.push.get_public_key().await?))
}

async fn post_push_subscribe(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let ep = body.get("endpoint").and_then(|v| v.as_str()).unwrap_or("");
    Ok(json_no_store(state.push.subscribe(ep).await?))
}

async fn post_push_unsubscribe(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let ep = body.get("endpoint").and_then(|v| v.as_str()).unwrap_or("");
    Ok(json_no_store(state.push.unsubscribe(ep).await?))
}

async fn post_push_wake(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
) -> Result<Response, ApiError> {
    Ok(json_no_store(state.push.trigger_wake().await?))
}

// ---------- Peers ----------

#[derive(Deserialize)]
struct PeersQuery {
    v: Option<String>,
}

async fn get_peers(
    _auth: ExtractOwnerOrPlugin,
    State(state): State<Arc<AppState>>,
    Query(q): Query<PeersQuery>,
) -> Result<Response, ApiError> {
    let machines = state.peer_list_v2().await;
    if q.v.as_deref() == Some("2") {
        let mut list = json!(machines);
        for (i, m) in machines.iter().enumerate() {
            for (j, s) in m
                .sessions
                .iter()
                .enumerate()
                .filter(|(_, s)| s.machine != WEB)
            {
                list[i]["sessions"][j]["wakeKey"] = json!(s.wake_keys()[0]);
            }
        }
        Ok(json_no_store(json!({ "machines": list })))
    } else {
        let peers: Vec<_> = machines
            .iter()
            .flat_map(|m| m.sessions.iter().cloned())
            .collect();
        Ok(json_no_store(
            json!({ "peers": peers, "machines": machines }),
        ))
    }
}

// ---------- Rooms List & Create ----------

async fn get_rooms(
    ExtractOwnerOrPlugin(auth): ExtractOwnerOrPlugin,
    State(state): State<Arc<AppState>>,
) -> Result<Response, ApiError> {
    let is_owner = auth.is_owner();
    let order = state.order.read().await.clone();
    let profiles = state.profiles.read().await.clone();
    let desk_seen = state.bridges.lock().await.desk_seen;
    let desk = now_ms() - desk_seen < 35_000;

    let mut list: Vec<Room> = state
        .rooms
        .read()
        .await
        .values()
        .filter(|r| is_owner || r.plug_ok())
        .cloned()
        .collect();

    list.sort_by(|a, b| {
        let pin_a = a.pin == Some(true);
        let pin_b = b.pin == Some(true);
        pin_b.cmp(&pin_a).then_with(|| {
            let ia = order.iter().position(|x| x == &a.id);
            let ib = order.iter().position(|x| x == &b.id);
            match (ia, ib) {
                (None, Some(_)) => std::cmp::Ordering::Less,
                (Some(_), None) => std::cmp::Ordering::Greater,
                (Some(x), Some(y)) => x.cmp(&y),
                (None, None) => b.last_at().cmp(&a.last_at()),
            }
        })
    });

    let items: Vec<Value> = list
        .iter()
        .map(|r| {
            let live_count = r.people.iter().filter(|p| p.state != "left").count();
            let count = if live_count > 0 {
                live_count
            } else {
                r.people.len()
            };
            json!({
                "id": r.id,
                "topic": r.topic,
                "title": r.title,
                "archived": r.archived == Some(true),
                "pin": r.pin == Some(true),
                "plugins": r.plug_ok(),
                "lastAt": r.last_at(),
                "unread": if is_owner { r.unread_count() } else { 0 },
                "status": r.status,
                "createdAt": r.created_at,
                "count": count,
                "hs": room_logo_harnesses(r),
            })
        })
        .collect();

    Ok(json_no_store(json!({
        "desk": desk,
        "profiles": profiles,
        "rooms": items,
    })))
}

fn resolve_web_pick(
    state: &AppState,
    key: &str,
) -> Result<(String, String, Option<String>), CoreError> {
    let raw = key.strip_prefix("web:").unwrap_or(key);
    let cfg = state.web_store.read();
    let guests = state.web_store.ready_guests();
    if let Some(agent_id) = raw.strip_prefix("grok:") {
        let aid = agent_id.trim();
        let g = if cfg.on {
            guests.iter().find(|x| x.id == "grok")
        } else {
            None
        }
        .ok_or_else(|| CoreError::bad("웹 연결이 꺼져 있거나 없는 손님입니다"))?;
        let info = read_grok_bot_info(&grok_bot_data_dir());
        let agent = info
            .agents
            .iter()
            .find(|a| a.id == aid)
            .ok_or_else(|| CoreError::bad("없는 GrokBot 에이전트입니다"))?;
        return Ok((g.id.clone(), agent.name.clone(), Some(agent.id.clone())));
    }
    let id = if raw == "guest" { "pickle" } else { raw };
    let g = if cfg.on {
        guests.iter().find(|x| x.id == id)
    } else {
        None
    }
    .ok_or_else(|| CoreError::bad("웹 연결이 꺼져 있거나 없는 손님입니다"))?;
    Ok((g.id.clone(), g.name.clone(), None))
}

async fn post_rooms(
    ExtractOwnerOrPlugin(auth): ExtractOwnerOrPlugin,
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let is_owner = auth.is_owner();
    let is_plugin = auth.is_plugin();
    let kind = body.get("kind").and_then(|v| v.as_str()).unwrap_or("");
    if is_plugin && kind != "chat" {
        return Err(ApiError::forbidden("권한 없음"));
    }

    if kind == "chat" {
        let want = body
            .get("who")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        if want.is_empty() || want.len() > 10 {
            return Err(ApiError::bad("에이전트를 1~10명 골라 주세요"));
        }
        let all_sessions: Vec<_> = state
            .peer_list_v2()
            .await
            .into_iter()
            .flat_map(|m| m.sessions)
            .collect();

        struct PickedEntry {
            pkey: String,
            member: NewChatMember,
            is_web: bool,
            raw_name: String,
            has_agent_id: bool,
        }
        let mut entries: Vec<PickedEntry> = Vec::new();
        let mut fake_people: Vec<Person> = Vec::new();

        for w in &want {
            let machine = w.get("machine").and_then(|v| v.as_str()).unwrap_or("");
            let key = w.get("key").and_then(|v| v.as_str()).unwrap_or("");

            if machine == WEB {
                if !is_owner {
                    return Err(ApiError::forbidden(
                        "웹 연결 참가자는 방 주인 화면에서만 초대할 수 있습니다",
                    ));
                }
                let (gid, raw_name, agent_id) = resolve_web_pick(&state, key)?;
                let pkey = match &agent_id {
                    Some(aid) => format!("web:{gid}:{aid}"),
                    None => format!("tool:{raw_name}"),
                };
                if !entries.iter().any(|e| e.pkey == pkey) {
                    let inp = NewChatMember {
                        name: raw_name.clone(),
                        session_id: agent_id.clone(),
                        machine: "tool".to_string(),
                        bridge: None,
                        orca: None,
                        remote: None,
                        harness: Some(gid),
                        mux: Some(WEB_MUX.to_string()),
                        app_id: None,
                    };
                    fake_people.push(preview_person(&inp));
                    entries.push(PickedEntry {
                        pkey,
                        member: inp,
                        is_web: true,
                        raw_name,
                        has_agent_id: agent_id.is_some(),
                    });
                }
                continue;
            }

            if machine == "tool" {
                let raw_name = w.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let name = state
                    .validate_tool_name(raw_name, &fake_people, true)
                    .await?;
                let pkey = format!("tool:{name}");
                if !entries.iter().any(|e| e.pkey == pkey) {
                    let h = plug_harness(w.get("harness").and_then(|v| v.as_str()));
                    let inp = NewChatMember {
                        name: name.clone(),
                        session_id: None,
                        machine: "tool".to_string(),
                        bridge: None,
                        orca: None,
                        remote: None,
                        harness: Some(h),
                        mux: Some("플러그인".to_string()),
                        app_id: None,
                    };
                    fake_people.push(preview_person(&inp));
                    entries.push(PickedEntry {
                        pkey,
                        member: inp,
                        is_web: false,
                        raw_name: name,
                        has_agent_id: false,
                    });
                }
                continue;
            }

            let found = all_sessions
                .iter()
                .find(|y| y.machine == machine && y.key == key)
                .ok_or_else(|| ApiError::bad("보관했거나 없는 세션입니다"))?;

            if found.machine != "local"
                && found.machine != ORCA
                && !is_program_machine(&found.machine)
                && found.remote.is_none()
                && found.bridge_session_id.is_none()
            {
                return Err(ApiError::bad(format!(
                    "{}: 원격 제어가 꺼져 있어 초대가 닿지 않습니다",
                    found.name
                )));
            }

            let pkey = format!("{}:{}", found.machine, found.key);
            if !entries.iter().any(|e| e.pkey == pkey) {
                let inp = NewChatMember {
                    name: found.name.clone(),
                    session_id: found.session_id.clone(),
                    machine: found.machine.clone(),
                    bridge: if found.machine == "local" {
                        None
                    } else {
                        found.bridge_session_id.clone()
                    },
                    orca: found.orca.clone(),
                    remote: found.remote.clone(),
                    harness: Some(found.harness.clone()),
                    mux: Some(found.mux.clone()),
                    app_id: if found.machine == "local" {
                        found.app_id.clone()
                    } else {
                        None
                    },
                };
                fake_people.push(preview_person(&inp));
                entries.push(PickedEntry {
                    pkey,
                    member: inp,
                    is_web: false,
                    raw_name: found.name.clone(),
                    has_agent_id: false,
                });
            }
        }

        // Second pass: disambiguate GrokBot names against ALL selected members and validate tool names
        for i in 0..entries.len() {
            if entries[i].is_web && entries[i].has_agent_id {
                let cur_name = entries[i].member.name.clone();
                let clash = (0..entries.len()).any(|j| {
                    j != i
                        && (entries[j].member.name == cur_name
                            || short_name(&entries[j].member.name) == short_name(&cur_name))
                });
                if clash {
                    let disambig = format!("{} (GrokBot)", entries[i].raw_name);
                    entries[i].member.name = disambig.clone();
                    fake_people[i].name = disambig;
                }
            }
            if entries[i].member.machine == "tool" {
                let others: Vec<Person> = fake_people
                    .iter()
                    .enumerate()
                    .filter(|(idx, _)| *idx != i)
                    .map(|(_, p)| p.clone())
                    .collect();
                let validated = state
                    .validate_tool_name(&entries[i].member.name, &others, !entries[i].is_web)
                    .await?;
                entries[i].member.name = validated.clone();
                fake_people[i].name = validated;
            }
        }

        let picked: Vec<(String, NewChatMember)> =
            entries.into_iter().map(|e| (e.pkey, e.member)).collect();

        if is_plugin && picked.iter().any(|(_, x)| x.machine == ASIDE) {
            return Err(ApiError::forbidden(
                "어사이드는 브라우저를 직접 움직여서 방 주인 화면에서만 초대할 수 있습니다",
            ));
        }
        if is_plugin && !picked.iter().any(|(_, x)| x.machine == "tool") {
            return Err(ApiError::forbidden(
                "플러그인으로 여는 방에는 나(플러그인 참가자)가 있어야 합니다",
            ));
        }

        let inputs: Vec<NewChatMember> = picked.into_iter().map(|(_, v)| v).collect();
        let mut room = new_chat(inputs);
        if is_plugin {
            room.via = Some("plugin".to_string());
        }
        if let Some(t) = body.get("title").and_then(|v| v.as_str()) {
            let trimmed: String = t.trim().chars().take(200).collect();
            if !trimmed.is_empty() {
                room.title = Some(trimmed);
            }
        }
        room.ready = Some(true);
        let rid = room.id.clone();
        let scodes = self_codes(&room.people, state.port, &rid);
        state.rooms.write().await.insert(rid.clone(), room.clone());
        state.save_room(&room).await;
        state.desk_notify.notify_waiters();

        let invites = build_room_invites(&room, state.port);
        let mut view = state.room_view(&room, is_plugin).await;
        if let Some(obj) = view.as_object_mut() {
            obj.insert("invites".to_string(), Value::Array(invites));
            obj.insert("self".to_string(), Value::Array(scodes));
        }
        return Ok(json_no_store(view));
    }

    // Meeting / Goal room creation (owner-only, >= 2 participants)
    let topic: String = body
        .get("topic")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .chars()
        .take(200)
        .collect();
    if topic.is_empty() {
        return Err(ApiError::bad("회의 주제를 적어 주세요"));
    }
    let goal: String = body
        .get("goal")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .chars()
        .take(500)
        .collect();
    let rounds = body
        .get("rounds")
        .and_then(|v| v.as_u64())
        .filter(|n| *n > 0)
        .map(|n| n.clamp(1, 20) as u32);
    let want = body
        .get("who")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    if want.len() < 2 || want.len() > 10 {
        return Err(ApiError::bad("회의 참가자를 2~10명 골라 주세요"));
    }
    let all_sessions: Vec<_> = state
        .peer_list_v2()
        .await
        .into_iter()
        .flat_map(|m| m.sessions)
        .collect();
    let mut members: Vec<NewChatMember> = Vec::new();
    let mut seen_keys = std::collections::HashSet::new();
    let mut explicit_mods: Vec<usize> = Vec::new();
    for w in &want {
        let machine = w.get("machine").and_then(|v| v.as_str()).unwrap_or("");
        let key = w.get("key").and_then(|v| v.as_str()).unwrap_or("");
        let is_mod_flag = w.get("mod").and_then(|v| v.as_bool()) == Some(true);
        if let Some(found) = all_sessions
            .iter()
            .find(|y| y.machine == machine && y.key == key)
        {
            if found.machine != "local"
                && found.machine != ORCA
                && !is_program_machine(&found.machine)
                && found.remote.is_none()
                && found.bridge_session_id.is_none()
            {
                return Err(ApiError::bad(format!(
                    "{}: 원격 제어가 꺼져 있어 초대가 닿지 않습니다",
                    found.name
                )));
            }
            let dedup = format!("{}:{}", found.machine, found.key);
            if !seen_keys.insert(dedup) {
                continue;
            }
            if is_mod_flag {
                explicit_mods.push(members.len());
            }
            members.push(NewChatMember {
                name: found.name.clone(),
                session_id: found.session_id.clone(),
                machine: found.machine.clone(),
                bridge: if found.machine == "local" {
                    None
                } else {
                    found.bridge_session_id.clone()
                },
                orca: found.orca.clone(),
                remote: found.remote.clone(),
                harness: Some(found.harness.clone()),
                mux: Some(found.mux.clone()),
                app_id: if found.machine == "local" {
                    found.app_id.clone()
                } else {
                    None
                },
            });
        } else if let Some(raw_name) = w
            .get("name")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let m_clean = if machine.is_empty() { "local" } else { machine };
            let dedup = format!("{m_clean}:{raw_name}");
            if !seen_keys.insert(dedup) {
                continue;
            }
            if is_mod_flag {
                explicit_mods.push(members.len());
            }
            members.push(NewChatMember {
                name: raw_name.chars().take(60).collect(),
                session_id: w
                    .get("sessionId")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                machine: m_clean.to_string(),
                bridge: None,
                orca: None,
                remote: None,
                harness: w
                    .get("harness")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                mux: w.get("mux").and_then(|v| v.as_str()).map(str::to_string),
                app_id: None,
            });
        } else {
            return Err(ApiError::bad("보관했거나 없는 세션입니다"));
        }
    }
    if members.len() < 2 {
        return Err(ApiError::bad(
            "서로 다른 회의 참가자를 2명 이상 골라 주세요",
        ));
    }
    if explicit_mods.len() > 1 {
        return Err(ApiError::bad("진행자는 한 명만 고를 수 있습니다"));
    }
    let mod_idx = if let Some(&idx) = explicit_mods.first() {
        idx
    } else if let Some(raw_mod) = body.get("mod").and_then(|v| v.as_u64()) {
        let idx = raw_mod as usize;
        if idx >= members.len() {
            return Err(ApiError::bad("진행자 번호가 올바르지 않습니다"));
        }
        idx
    } else {
        0
    };
    if members[mod_idx].machine == PICKLE {
        return Err(ApiError::bad("피클은 회의 진행자를 맡을 수 없습니다"));
    }
    let room = new_room(topic, goal, rounds, members, mod_idx);
    let rid = room.id.clone();
    let invites = build_room_invites(&room, state.port);
    state.rooms.write().await.insert(rid.clone(), room.clone());
    state.save_room(&room).await;
    state.desk_notify.notify_waiters();

    let mut view = state.room_view(&room, false).await;
    if let Some(obj) = view.as_object_mut() {
        obj.insert("invites".to_string(), Value::Array(invites));
    }
    Ok(json_no_store(view))
}

fn format_invite_text(
    is_chat: bool,
    room_id: &str,
    title: &str,
    goal: &str,
    p: &Person,
    port: u16,
) -> String {
    let code = format!("{}.{}.{}", port, room_id, p.token.as_deref().unwrap_or(""));
    if is_chat {
        format!(
            "봇톡스 대화방 초대({title}). 아래 명령으로 참가해 주세요:\n\
             `bottalks wait {code}` (차례 대기)\n\
             `bottalks say {code} \"내용\"` (말하기)\n\
             `bottalks pass {code}` (넘기기)\n\
             `bottalks leave {code}` (나가기)"
        )
    } else {
        let goal_line = if goal.is_empty() {
            String::new()
        } else {
            format!("\n목표: {goal}")
        };
        format!(
            "봇톡스 회의 초대({title}){goal_line}\n\
             `bottalks wait {code}` / `bottalks say {code} \"내용\"` / `bottalks pass {code}` / `bottalks reach {code}` / `bottalks leave {code}`"
        )
    }
}

fn build_room_invites(room: &Room, port: u16) -> Vec<Value> {
    let title = room.title.as_deref().unwrap_or(&room.topic);
    let is_chat = room.is_chat();
    room.people
        .iter()
        .filter(|p| {
            !is_program_machine(&p.machine)
                && p.machine != ORCA
                && p.machine != "tool"
                && p.remote.is_none()
                && p.state == "invited"
        })
        .map(|p| {
            let code = format!("{}.{}.{}", port, room.id, p.token.as_deref().unwrap_or(""));
            let (to, via) = if let Some(ref b) = p.bridge {
                (format!("bridge:{b}"), "bridge")
            } else if let Some(ref app) = p.app_id {
                (app.clone(), "app")
            } else {
                (p.name.clone(), "name")
            };
            let invite_txt = format_invite_text(is_chat, &room.id, title, &room.goal, p, port);
            json!({
                "room": room.id,
                "pid": p.id,
                "to": to,
                "via": via,
                "name": p.name,
                "code": code,
                "message": invite_txt,
                "inviteText": invite_txt,
            })
        })
        .collect()
}

fn keep_src(raw: Option<Value>) -> Option<Value> {
    let arr = raw?.as_array()?.clone();
    let cleaned: Vec<Value> = arr
        .into_iter()
        .take(10)
        .filter_map(|item| {
            let obj = item.as_object()?;
            let id = obj.get("id")?.as_str()?.trim();
            if id.is_empty() || id.chars().count() >= 200 {
                return None;
            }
            let n = obj.get("n").and_then(|v| v.as_u64()).unwrap_or(0).min(20);
            Some(json!({ "id": id, "n": n }))
        })
        .collect();
    if cleaned.is_empty() {
        None
    } else {
        Some(Value::Array(cleaned))
    }
}

fn preview_person(inp: &NewChatMember) -> Person {
    Person {
        id: String::new(),
        token: None,
        name: inp.name.clone(),
        session_id: inp.session_id.clone(),
        machine: inp.machine.clone(),
        bridge: inp.bridge.clone(),
        orca: inp.orca.clone(),
        remote: inp.remote.clone(),
        harness: inp.harness.clone(),
        mux: inp.mux.clone(),
        state: "invited".to_string(),
        seen: 0,
        given: 0,
        strikes: 0,
        error: None,
        app_id: inp.app_id.clone(),
        handed: None,
        leased: None,
        parked: None,
        wait_at: None,
        last_req: None,
        mcp_read: None,
        web_read: None,
        pushed_at: None,
        busy_until: None,
        lost_note: None,
        extra: BTreeMap::new(),
    }
}

async fn post_rooms_order(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let rooms = state.rooms.read().await;
    let ids: Vec<String> = body
        .get("ids")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str())
                .filter(|id| rooms.contains_key(*id))
                .take(500)
                .map(|s| s.to_string())
                .collect()
        })
        .unwrap_or_default();
    drop(rooms);
    *state.order.write().await = ids.clone();
    let _ = state.store.save_order(&ids);
    Ok(json_no_store(json!({ "ok": true })))
}

// ---------- Individual Room Routes ----------

async fn get_room(
    caller: RoomCaller,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let mut rooms = state.rooms.write().await;
    let room = rooms
        .get_mut(&id)
        .ok_or_else(|| ApiError::not_found("없는 방"))?;
    let is_owner = caller.owner.is_some();
    let is_plugin = caller.plugin.is_some();
    let is_participant = !caller.raw_token.is_empty()
        && room.people.iter().any(|p| {
            p.token
                .as_deref()
                .filter(|t| !t.is_empty())
                .is_some_and(|t| constant_time_str_eq(t, &caller.raw_token))
        });
    if !(is_owner || is_participant || (is_plugin && room.plug_ok())) {
        return Err(ApiError::forbidden("권한 없음"));
    }
    if is_owner && room.read_n != Some(room.messages.len()) {
        room.read_n = Some(room.messages.len());
        let clone = room.clone();
        drop(rooms);
        state.save_room(&clone).await;
        return Ok(json_no_store(state.room_view(&clone, false).await));
    }
    let clone = room.clone();
    drop(rooms);
    Ok(json_no_store(
        state
            .room_view(&clone, is_plugin && !is_participant && !is_owner)
            .await,
    ))
}

async fn post_room_tell(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let saved = {
        let mut rooms = state.rooms.write().await;
        let room = rooms
            .get_mut(&id)
            .ok_or_else(|| ApiError::not_found("없는 방"))?;
        let mut text = body
            .get("text")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let mut ctx: Option<Value> = None;

        let mut press_chosen: Option<(usize, usize)> = None;
        if let Some(press) = body.get("press").and_then(|v| v.as_object())
            && let (Some(n), Some(i)) = (
                press.get("n").and_then(|v| v.as_u64()).map(|x| x as usize),
                press.get("i").and_then(|v| v.as_u64()).map(|x| x as usize),
            )
        {
            let m_idx = room
                .messages
                .iter()
                .position(|x| x.n == n)
                .ok_or_else(|| ApiError::bad("누를 수 없는 단추입니다"))?;
            let ps = prompts_of(&room.messages[m_idx].text);
            if room.messages[m_idx].chosen.is_some() || i >= ps.len() {
                return Err(ApiError::bad("누를 수 없는 단추입니다"));
            }
            let by_id = room.messages[m_idx].by.clone();
            let author_machine = by_id.as_deref().and_then(|bid| {
                room.people
                    .iter()
                    .find(|p| p.id == bid)
                    .map(|p| p.machine.as_str())
            });
            if !matches!(author_machine, Some(PICKLE | MUSE)) {
                return Err(ApiError::bad("누를 수 없는 단추입니다"));
            }
            text = ps[i].clone();
            press_chosen = Some((m_idx, i));
            let author_is_muse = author_machine == Some(MUSE);
            if let Some(src_arr) = room.messages[m_idx].src.as_ref().and_then(|v| v.as_array()) {
                let mut k = i;
                for s in src_arr {
                    let sn = s.get("n").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                    if k < sn {
                        let sid = s.get("id").and_then(|v| v.as_str()).unwrap_or("");
                        ctx = Some(if author_is_muse {
                            json!({ "kind": "act", "id": sid, "label": text })
                        } else {
                            json!({ "kind": "button", "id": sid, "button_index": k })
                        });
                        break;
                    }
                    k -= sn;
                }
            }
        }

        if room.is_chat() {
            chat_tell(room, &text, ctx, None)?;
        } else {
            meeting_tell(room, &text)?;
        }
        if let Some((m_idx, i)) = press_chosen {
            room.messages[m_idx].chosen = Some(i);
        }
        room.clone()
    };
    state.save_room(&saved).await;
    state.bump_room(&saved.id).await;
    state.dispatch_turns(&saved.id).await;
    Ok(json_no_store(json!({ "ok": true })))
}

async fn post_room_add(
    ExtractOwnerOrPlugin(auth): ExtractOwnerOrPlugin,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let is_owner = auth.is_owner();
    let is_plugin = auth.is_plugin();
    let want = body
        .get("who")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    if want.is_empty() || want.len() > 10 {
        return Err(ApiError::bad("에이전트를 1~10명 골라 주세요"));
    }
    if is_plugin
        && want
            .iter()
            .any(|w| w.get("machine").and_then(|v| v.as_str()) != Some("tool"))
    {
        return Err(ApiError::forbidden(
            "플러그인은 자기 자신만 더할 수 있습니다",
        ));
    }

    let all_sessions: Vec<_> = state
        .peer_list_v2()
        .await
        .into_iter()
        .flat_map(|m| m.sessions)
        .collect();

    let (saved, added_people) = {
        let mut rooms = state.rooms.write().await;
        let room = rooms
            .get_mut(&id)
            .ok_or_else(|| ApiError::not_found("없는 방"))?;
        if is_plugin && !room.plug_ok() {
            return Err(ApiError::forbidden("권한 없음"));
        }
        if !room.is_chat() {
            return Err(ApiError::bad("대화방에서만 더할 수 있습니다"));
        }
        let live_len = room.people.iter().filter(|p| p.state != "left").count();
        if live_len + want.len() > 12 {
            return Err(ApiError::bad("한 방에는 12명까지입니다"));
        }

        let mut added = Vec::new();
        for w in &want {
            let machine = w.get("machine").and_then(|v| v.as_str()).unwrap_or("");
            let key = w.get("key").and_then(|v| v.as_str()).unwrap_or("");
            if machine == WEB {
                if !is_owner {
                    return Err(ApiError::forbidden(
                        "웹 연결 참가자는 방 주인 화면에서만 초대할 수 있습니다",
                    ));
                }
                let (gid, raw_name, agent_id) = resolve_web_pick(&state, key)?;
                let same_slot = |x: &Person| {
                    guest_of(x) == Some(gid.as_str())
                        && match &agent_id {
                            Some(aid) => x.session_id.as_deref() == Some(aid.as_str()),
                            None => x.session_id.is_none(),
                        }
                };
                let back_name = room
                    .people
                    .iter()
                    .find(|x| same_slot(x))
                    .map(|x| x.name.clone());
                let mut target_name = back_name.unwrap_or_else(|| raw_name.clone());
                let has_clash = |nm: &str| {
                    room.people.iter().any(|x| {
                        x.state != "left"
                            && !same_slot(x)
                            && (x.name == nm || short_name(&x.name) == short_name(nm))
                    })
                };
                if agent_id.is_some() && has_clash(&target_name) {
                    target_name = format!("{raw_name} (GrokBot)");
                }
                if has_clash(&target_name) {
                    return Err(ApiError::bad(format!(
                        "방에 같은 이름의 다른 참가자가 있어 손님을 넣지 못합니다: {target_name}"
                    )));
                }
                let inp = NewChatMember {
                    name: target_name,
                    session_id: agent_id.clone(),
                    machine: "tool".to_string(),
                    bridge: None,
                    orca: None,
                    remote: None,
                    harness: Some(gid.clone()),
                    mux: Some(WEB_MUX.to_string()),
                    app_id: None,
                };
                if let Some(pid) = chat_add(room, inp, same_slot)
                    && let Some(p) = room.people.iter().find(|x| x.id == pid)
                {
                    added.push(p.clone());
                }
                continue;
            }
            if machine == "tool" {
                let raw_name = w.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let name = state
                    .validate_tool_name(raw_name, &room.people, true)
                    .await?;
                let h = plug_harness(w.get("harness").and_then(|v| v.as_str()));
                let inp = NewChatMember {
                    name,
                    session_id: None,
                    machine: "tool".to_string(),
                    bridge: None,
                    orca: None,
                    remote: None,
                    harness: Some(h),
                    mux: Some("플러그인".to_string()),
                    app_id: None,
                };
                if let Some(pid) = chat_add(room, inp, |x| x.mux.as_deref() != Some(WEB_MUX))
                    && let Some(p) = room.people.iter().find(|x| x.id == pid)
                {
                    added.push(p.clone());
                }
                continue;
            }
            let found = all_sessions
                .iter()
                .find(|y| y.machine == machine && y.key == key)
                .ok_or_else(|| ApiError::bad("보관했거나 없는 세션입니다"))?;
            if found.machine != "local"
                && found.machine != ORCA
                && !is_program_machine(&found.machine)
                && found.remote.is_none()
                && found.bridge_session_id.is_none()
            {
                return Err(ApiError::bad(format!(
                    "{}: 원격 제어가 꺼져 있어 초대가 닿지 않습니다",
                    found.name
                )));
            }
            let inp = NewChatMember {
                name: found.name.clone(),
                session_id: found.session_id.clone(),
                machine: found.machine.clone(),
                bridge: if found.machine == "local" {
                    None
                } else {
                    found.bridge_session_id.clone()
                },
                orca: found.orca.clone(),
                remote: found.remote.clone(),
                harness: Some(found.harness.clone()),
                mux: Some(found.mux.clone()),
                app_id: if found.machine == "local" {
                    found.app_id.clone()
                } else {
                    None
                },
            };
            if let Some(pid) = chat_add(room, inp, |_| true)
                && let Some(p) = room.people.iter().find(|x| x.id == pid)
            {
                added.push(p.clone());
            }
        }
        (room.clone(), added)
    };

    state.save_room(&saved).await;
    state.bump_room(&saved.id).await;
    state.desk_notify.notify_waiters();
    let scodes = self_codes(&added_people, state.port, &saved.id);
    Ok(json_no_store(json!({
        "ok": true,
        "added": added_people.len(),
        "self": scodes,
    })))
}

async fn post_room_kick(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let pid = body.get("pid").and_then(|v| v.as_str()).unwrap_or("");
    state.kick_room_person(&id, pid).await?;
    state.prune_disallowed_held(Some(&id)).await;
    Ok(json_no_store(json!({ "ok": true })))
}

async fn post_room_ask_cancel(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Path((id, n)): Path<(String, usize)>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let to = body.get("to").and_then(|v| v.as_str()).unwrap_or("");
    let saved = {
        let mut rooms = state.rooms.write().await;
        let room = rooms
            .get_mut(&id)
            .ok_or_else(|| ApiError::not_found("없는 방"))?;
        chat_cancel_held(room, n, to)?;
        room.clone()
    };
    state.save_room(&saved).await;
    state.bump_room(&saved.id).await;
    Ok(json_no_store(json!({ "ok": true })))
}

async fn post_room_rename(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let title: String = body
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .chars()
        .take(200)
        .collect();
    if title.is_empty() {
        return Err(ApiError::bad("이름을 적어 주세요"));
    }
    let saved = {
        let mut rooms = state.rooms.write().await;
        let room = rooms
            .get_mut(&id)
            .ok_or_else(|| ApiError::not_found("없는 방"))?;
        room.title = Some(title);
        room.clone()
    };
    state.save_room(&saved).await;
    Ok(json_no_store(json!({ "ok": true })))
}

async fn post_room_pin(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let on = body.get("on").and_then(|v| v.as_bool()).unwrap_or(false);
    let saved = {
        let mut rooms = state.rooms.write().await;
        let room = rooms
            .get_mut(&id)
            .ok_or_else(|| ApiError::not_found("없는 방"))?;
        room.pin = Some(on);
        room.clone()
    };
    state.save_room(&saved).await;
    Ok(json_no_store(json!({ "ok": true })))
}

async fn post_room_archive(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let on = body.get("on").and_then(|v| v.as_bool()).unwrap_or(false);
    let saved = {
        let mut rooms = state.rooms.write().await;
        let room = rooms
            .get_mut(&id)
            .ok_or_else(|| ApiError::not_found("없는 방"))?;
        room.archived = Some(on);
        room.clone()
    };
    state.save_room(&saved).await;
    Ok(json_no_store(json!({ "ok": true })))
}

async fn post_room_plugins(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let on = body.get("on").and_then(|v| v.as_bool()).unwrap_or(false);
    let saved = {
        let mut rooms = state.rooms.write().await;
        let room = rooms
            .get_mut(&id)
            .ok_or_else(|| ApiError::not_found("없는 방"))?;
        room.plugins = Some(on);
        room.clone()
    };
    state.save_room(&saved).await;
    Ok(json_no_store(json!({ "ok": true })))
}

async fn post_room_delete(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let removed = {
        let mut rooms = state.rooms.write().await;
        if let Some(mut r) = rooms.remove(&id) {
            if r.status != "done" {
                finish_room(&mut r, Some("주최자가 방을 지웠습니다."));
            }
            Some(r)
        } else {
            return Err(ApiError::not_found("없는 방"));
        }
    };
    if let Some(r) = removed {
        state.bump_room(&r.id).await;
        let _ = state.store.delete_room(&r.id);
    }
    Ok(json_no_store(json!({ "ok": true })))
}

async fn post_room_resume(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let text = body.get("text").and_then(|v| v.as_str()).unwrap_or("");
    let saved = {
        let mut rooms = state.rooms.write().await;
        let room = rooms
            .get_mut(&id)
            .ok_or_else(|| ApiError::not_found("없는 방"))?;
        if room.is_chat() {
            room.status = "talking".to_string();
            room.ended_at = None;
            room.resumed = Some(room.resumed.unwrap_or(0) + 1);
            if !text.trim().is_empty() {
                chat_tell(room, text, None, None)?;
            }
        } else {
            let now = now_ms();
            meeting_resume(room, text, |p| p.wait_at.is_some_and(|w| now - w < 60_000))?;
        }
        room.clone()
    };
    state.save_room(&saved).await;
    state.bump_room(&saved.id).await;
    state.dispatch_turns(&saved.id).await;
    state.desk_notify.notify_waiters();
    Ok(json_no_store(json!({ "ok": true })))
}

async fn post_room_reinvite(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let pid = body.get("pid").and_then(|v| v.as_str()).unwrap_or("");
    let saved = {
        let mut rooms = state.rooms.write().await;
        let room = rooms
            .get_mut(&id)
            .ok_or_else(|| ApiError::not_found("없는 방"))?;
        if room.is_chat() {
            let p = room
                .people
                .iter_mut()
                .find(|x| x.id == pid)
                .ok_or_else(|| ApiError::not_found("없는 참가자"))?;
            p.state = "invited".to_string();
            p.handed = Some(false);
            p.leased = Some(0);
            p.error = None;
        } else {
            meeting_reinvite(room, pid)?;
        }
        room.clone()
    };
    state.save_room(&saved).await;
    state.bump_room(&saved.id).await;
    state.desk_notify.notify_waiters();
    Ok(json_no_store(json!({ "ok": true })))
}

async fn post_room_begin(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let saved = {
        let mut rooms = state.rooms.write().await;
        let room = rooms
            .get_mut(&id)
            .ok_or_else(|| ApiError::not_found("없는 방"))?;
        if room.is_chat() {
            if room.status == "waiting" {
                room.status = "talking".to_string();
            }
        } else {
            meeting_begin(room)?;
        }
        room.clone()
    };
    state.save_room(&saved).await;
    state.bump_room(&saved.id).await;
    Ok(json_no_store(json!({ "ok": true })))
}

async fn post_room_close(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let saved = {
        let mut rooms = state.rooms.write().await;
        let room = rooms
            .get_mut(&id)
            .ok_or_else(|| ApiError::not_found("없는 방"))?;
        if room.is_chat() {
            room.status = "closing".to_string();
        } else {
            meeting_close(room);
        }
        room.clone()
    };
    state.save_room(&saved).await;
    state.bump_room(&saved.id).await;
    Ok(json_no_store(json!({ "ok": true })))
}

async fn post_room_end(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let saved = {
        let mut rooms = state.rooms.write().await;
        let room = rooms
            .get_mut(&id)
            .ok_or_else(|| ApiError::not_found("없는 방"))?;
        finish_room(room, Some("주최자가 회의를 끝냈습니다."));
        room.clone()
    };
    state.save_room(&saved).await;
    state.bump_room(&saved.id).await;
    Ok(json_no_store(json!({ "ok": true })))
}

async fn post_room_fix(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let n = body.get("n").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
    let new_text = body.get("text").and_then(|v| v.as_str());
    let saved = {
        let mut rooms = state.rooms.write().await;
        let room = rooms
            .get_mut(&id)
            .ok_or_else(|| ApiError::not_found("없는 방"))?;
        let m_idx = room
            .messages
            .iter()
            .position(|x| x.n == n && x.kind == "talk")
            .ok_or_else(|| ApiError::bad("피클·뮤즈 글이 아닙니다"))?;
        let by = room.messages[m_idx].by.clone();
        let from = room.messages[m_idx].from.clone();
        let ok_prog = room.people.iter().any(|p| {
            (by.as_deref() == Some(p.id.as_str()) || p.name == from)
                && is_program_machine(&p.machine)
        });
        if !ok_prog {
            return Err(ApiError::bad("피클·뮤즈 글이 아닙니다"));
        }
        if let Some(txt) = new_text {
            room.messages[m_idx].text = txt.chars().take(20_000).collect();
        }
        room.clone()
    };
    state.save_room(&saved).await;
    state.bump_room(&saved.id).await;
    Ok(json_no_store(json!({ "ok": true })))
}

async fn post_room_answer(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let card_id = body.get("card").and_then(|v| v.as_str()).unwrap_or("");
    let action = body
        .get("action")
        .and_then(|v| v.as_str())
        .unwrap_or("answer");
    let raw_val = body
        .get("value")
        .and_then(|v| v.as_str())
        .map(|s| s.chars().take(200).collect::<String>());
    if action == "text"
        && !matches!(
            raw_val.as_deref(),
            Some("아이디가 기억나지 않아요") | Some("비밀번호를 모르겠어요")
        )
    {
        return Err(ApiError::bad("보낼 수 없는 글입니다"));
    }

    let (saved, answer_payload) = {
        let mut rooms = state.rooms.write().await;
        let room = rooms
            .get_mut(&id)
            .ok_or_else(|| ApiError::not_found("없는 방"))?;
        let m_idx = room
            .messages
            .iter()
            .position(|x| {
                x.kind == "card"
                    && x.card
                        .as_ref()
                        .and_then(|c| c.get("id"))
                        .and_then(|v| v.as_str())
                        == Some(card_id)
            })
            .ok_or_else(|| ApiError::not_found("없는 카드"))?;
        let card = room.messages[m_idx]
            .card
            .as_mut()
            .and_then(|v| v.as_object_mut())
            .ok_or_else(|| ApiError::not_found("없는 카드"))?;
        let st = card.get("state").and_then(|v| v.as_str()).unwrap_or("");
        if st != "pending" && !(action == "reopen" && st == "expired") {
            return Err(ApiError::bad("이미 처리됐거나 만료된 카드입니다"));
        }
        let kind = card
            .get("kind")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let rid = card.get("rid").cloned().unwrap_or(Value::Null);
        let opt_val = body.get("option").cloned().filter(|v| !v.is_null());
        let mut label: Option<String> = None;
        if let Some(ref ov) = opt_val {
            let ov_s = match ov {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            let list = card
                .get("options")
                .or_else(|| card.get("approval_options"))
                .and_then(|v| v.as_array());
            let found = list.and_then(|arr| {
                arr.iter().find(|x| {
                    x.get("id")
                        .map(|v| match v {
                            Value::String(s) => s == &ov_s,
                            Value::Number(n) => n.to_string() == ov_s,
                            Value::Bool(b) => (if *b { "true" } else { "false" }) == ov_s,
                            _ => false,
                        })
                        .unwrap_or(false)
                })
            });
            let o = found.ok_or_else(|| ApiError::bad("없는 선택지"))?;
            label = Some(
                o.get("label")
                    .or_else(|| o.get("title"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
                    .unwrap_or(ov_s),
            );
        }

        let note = if let Some(ref lbl) = label {
            format!("「{lbl}」 보냄")
        } else if action == "text" {
            format!("「{}」 보냄", raw_val.as_deref().unwrap_or(""))
        } else if action == "dismiss" {
            "닫힘".to_string()
        } else if raw_val.is_some() {
            "값 입력함".to_string()
        } else if action == "done" {
            if matches!(kind.as_str(), "connection" | "connections") {
                "연결 완료 알림 보냄".to_string()
            } else {
                "다 했다고 알림".to_string()
            }
        } else {
            "보냄".to_string()
        };

        card.insert(
            "state".to_string(),
            Value::String(
                if action == "text" {
                    "pending"
                } else {
                    "sending"
                }
                .to_string(),
            ),
        );
        card.insert("note".to_string(), Value::String(note));

        let ans = json!({
            "room": id,
            "card": card_id,
            "rid": rid,
            "kind": kind,
            "option": opt_val,
            "label": label,
            "value": raw_val,
            "action": action,
        });
        (room.clone(), ans)
    };

    state.bridges.lock().await.answers.push(answer_payload);
    state.save_room(&saved).await;
    state.bump_room(&saved.id).await;
    Ok(json_no_store(json!({ "ok": true })))
}

async fn get_room_schedules(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let rooms = state.rooms.read().await;
    let room = rooms
        .get(&id)
        .ok_or_else(|| ApiError::not_found("없는 방"))?;
    if !room.is_chat() {
        return Err(ApiError::bad("대화방에서만 예약을 쓸 수 있습니다"));
    }
    let snap = schedule_snapshot(room, now_ms());
    Ok(json_no_store(
        serde_json::to_value(snap).unwrap_or_else(|_| json!({})),
    ))
}

async fn post_room_schedules(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(raw): Json<Value>,
) -> Result<Response, ApiError> {
    let body: ScheduleActionInput = serde_json::from_value(raw)
        .map_err(|_| ApiError::bad("예약 요청 형식이 올바르지 않습니다"))?;
    let snap = {
        let mut rooms = state.rooms.write().await;
        let room = rooms
            .get_mut(&id)
            .ok_or_else(|| ApiError::not_found("없는 방"))?;
        let mut draft = room.clone();
        let (changed, snap) = apply_schedule_action(&mut draft, body, now_ms())?;
        if changed {
            state
                .store
                .save_room(&draft)
                .map_err(|_| ApiError(CoreError::internal("예약을 저장하지 못했습니다")))?;
            *room = draft;
        }
        snap
    };
    Ok(json_no_store(
        serde_json::to_value(snap).unwrap_or_else(|_| json!({})),
    ))
}

// ---------- Participant Turn Endpoints ----------

async fn resolve_participant_id(
    state: &AppState,
    room_id: &str,
    raw_token: &str,
) -> Result<String, ApiError> {
    if raw_token.is_empty() {
        return Err(ApiError::forbidden("권한 없음"));
    }
    let rooms = state.rooms.read().await;
    let room = rooms
        .get(room_id)
        .ok_or_else(|| ApiError::not_found("없는 방"))?;
    room.people
        .iter()
        .find(|p| {
            p.token
                .as_deref()
                .filter(|t| !t.is_empty())
                .is_some_and(|t| constant_time_str_eq(t, raw_token))
        })
        .map(|p| p.id.clone())
        .ok_or_else(|| ApiError::forbidden("권한 없음"))
}

async fn get_room_wait(
    caller: RoomCaller,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let pid = resolve_participant_id(&state, &id, &caller.raw_token).await?;
    let owner_lbl = state.owner_label().await;
    {
        let mut rooms = state.rooms.write().await;
        let room = rooms
            .get_mut(&id)
            .ok_or_else(|| ApiError::not_found("없는 방"))?;
        if let Some(p) = room.people.iter_mut().find(|x| x.id == pid) {
            p.wait_at = Some(now_ms());
        }
        if room.is_chat() {
            chat_join(room, &pid);
        } else {
            meeting_join(room, &pid);
        }
        let clone = room.clone();
        drop(rooms);
        state.save_room(&clone).await;
    }
    state.bump_room(&id).await;
    state.dispatch_turns(&id).await;

    let notifier = state.room_notifier(&id).await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(25);
    loop {
        let notified = notifier.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        {
            let mut rooms = state.rooms.write().await;
            if let Some(room) = rooms.get_mut(&id) {
                let res = if room.is_chat() {
                    chat_wait_for(room, &pid, &owner_lbl)
                } else {
                    meeting_wait_for(room, &pid)
                };
                if res.state != "wait" {
                    let clone = room.clone();
                    drop(rooms);
                    state.save_room(&clone).await;
                    return Ok(json_no_store(
                        serde_json::to_value(res).unwrap_or_else(|_| json!({ "state": "wait" })),
                    ));
                }
            } else {
                return Ok(json_no_store(json!({ "state": "done" })));
            }
        }
        if tokio::time::timeout_at(deadline, notified).await.is_err() {
            return Ok(json_no_store(json!({ "state": "wait" })));
        }
    }
}

async fn post_room_say(
    caller: RoomCaller,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let pid = resolve_participant_id(&state, &id, &caller.raw_token).await?;
    let req_id = body
        .get("req")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let text = body.get("text").and_then(|v| v.as_str()).unwrap_or("");
    let src = keep_src(body.get("src").cloned());
    let failed = is_failed(&body);

    let saved = {
        let mut rooms = state.rooms.write().await;
        let room = rooms
            .get_mut(&id)
            .ok_or_else(|| ApiError::not_found("없는 방"))?;
        if let Some(p) = room.people.iter().find(|x| x.id == pid)
            && req_id.is_some()
            && p.last_req == req_id
        {
            return Ok(json_no_store(json!({ "ok": true })));
        }
        if room.is_chat() && failed {
            chat_fail(room, &pid, text)?;
        } else if room.is_chat() {
            chat_say(room, &pid, text, |gid| state.web_store.wake_policy(gid))?;
        } else {
            meeting_say(room, &pid, text)?;
        }
        if let Some(p) = room.people.iter_mut().find(|x| x.id == pid) {
            if is_program_machine(&p.machine)
                && let Some(src_val) = src
                && let Some(last) = room.messages.last_mut()
                && last.kind != "note"
            {
                last.src = Some(src_val);
            }
            p.last_req = req_id;
        }
        room.clone()
    };
    state.save_room(&saved).await;
    state.bump_room(&saved.id).await;
    state.dispatch_turns(&saved.id).await;
    Ok(json_no_store(json!({ "ok": true })))
}

/// A program tells that its answer failed.
fn is_failed(body: &Value) -> bool {
    body.get("failed").and_then(|v| v.as_bool()) == Some(true)
}

async fn post_room_progress(
    caller: RoomCaller,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let pid = resolve_participant_id(&state, &id, &caller.raw_token).await?;
    let text = body.get("text").and_then(|v| v.as_str()).unwrap_or("");
    let saved = {
        let mut rooms = state.rooms.write().await;
        let room = rooms
            .get_mut(&id)
            // A program that gets a 404 ends its turn with the text, which is what a meeting needs.
            .filter(|r| r.is_chat())
            .ok_or_else(|| ApiError::not_found("없는 대화방"))?;
        if !room
            .people
            .iter()
            .any(|p| p.id == pid && is_program_machine(&p.machine))
        {
            return Err(ApiError::forbidden("권한 없음"));
        }
        chat_progress(room, &pid, text)?;
        room.clone()
    };
    state.save_room(&saved).await;
    state.bump_room(&saved.id).await;
    Ok(json_no_store(json!({ "ok": true })))
}

async fn post_room_pass(
    caller: RoomCaller,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let pid = resolve_participant_id(&state, &id, &caller.raw_token).await?;
    let req_id = body
        .get("req")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let saved = {
        let mut rooms = state.rooms.write().await;
        let room = rooms
            .get_mut(&id)
            .ok_or_else(|| ApiError::not_found("없는 방"))?;
        if let Some(p) = room.people.iter().find(|x| x.id == pid)
            && req_id.is_some()
            && p.last_req == req_id
        {
            return Ok(json_no_store(json!({ "ok": true })));
        }
        if room.is_chat() {
            chat_pass(room, &pid)?;
        } else {
            meeting_pass(room, &pid)?;
        }
        if let Some(p) = room.people.iter_mut().find(|x| x.id == pid) {
            p.last_req = req_id;
        }
        room.clone()
    };
    state.save_room(&saved).await;
    state.bump_room(&saved.id).await;
    state.dispatch_turns(&saved.id).await;
    Ok(json_no_store(json!({ "ok": true })))
}

async fn post_room_leave(
    caller: RoomCaller,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let pid = resolve_participant_id(&state, &id, &caller.raw_token).await?;
    let saved = {
        let mut rooms = state.rooms.write().await;
        let room = rooms
            .get_mut(&id)
            .ok_or_else(|| ApiError::not_found("없는 방"))?;
        if room.is_chat() {
            chat_leave(room, &pid, "나감");
        } else {
            meeting_leave(room, &pid, "나감");
        }
        room.clone()
    };
    state.save_room(&saved).await;
    state.bump_room(&saved.id).await;
    state.dispatch_turns(&saved.id).await;
    Ok(json_no_store(json!({ "ok": true })))
}

async fn post_room_reach(
    caller: RoomCaller,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let pid = resolve_participant_id(&state, &id, &caller.raw_token).await?;
    let saved = {
        let mut rooms = state.rooms.write().await;
        let room = rooms
            .get_mut(&id)
            .ok_or_else(|| ApiError::not_found("없는 방"))?;
        if room.is_chat() {
            return Err(ApiError::bad("대화방에는 진행자가 없습니다"));
        }
        meeting_reach(room, &pid)?;
        room.clone()
    };
    state.save_room(&saved).await;
    state.bump_room(&saved.id).await;
    Ok(json_no_store(json!({ "ok": true })))
}

async fn post_room_post(
    caller: RoomCaller,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let pid = resolve_participant_id(&state, &id, &caller.raw_token).await?;
    let text = body.get("text").and_then(|v| v.as_str()).unwrap_or("");
    let saved = {
        let mut rooms = state.rooms.write().await;
        let room = rooms
            .get_mut(&id)
            .ok_or_else(|| ApiError::not_found("없는 방"))?;
        let is_tool = room
            .people
            .iter()
            .find(|p| p.id == pid)
            .is_some_and(|p| p.machine == "tool" && p.mux.as_deref() != Some(WEB_MUX));
        if !is_tool {
            return Err(ApiError::forbidden("권한 없음"));
        }
        chat_post(room, &pid, text, WakeMode::Full)?;
        room.clone()
    };
    let n = saved.messages.len();
    let question = question_line(&saved, &saved.messages[n - 1]);
    state.save_room(&saved).await;
    state.bump_room(&saved.id).await;
    state.dispatch_turns(&saved.id).await;
    Ok(json_no_store(
        json!({ "ok": true, "n": n, "question": question }),
    ))
}

async fn post_room_card(
    caller: RoomCaller,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let pid = resolve_participant_id(&state, &id, &caller.raw_token).await?;
    let cid = body
        .get("id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| ApiError::bad("카드 형식이 아닙니다"))?
        .to_string();
    let kind = body
        .get("kind")
        .and_then(|v| v.as_str())
        .ok_or_else(|| ApiError::bad("카드 형식이 아닙니다"))?;
    if !matches!(
        kind,
        "choice"
            | "approval"
            | "otp"
            | "login"
            | "browser"
            | "connection"
            | "connections"
            | "payment_card"
            | "suggestions"
            | "card"
    ) {
        return Err(ApiError::bad("카드 형식이 아닙니다"));
    }

    let saved = {
        let mut rooms = state.rooms.write().await;
        let room = rooms
            .get_mut(&id)
            .ok_or_else(|| ApiError::not_found("없는 방"))?;
        let p = room
            .people
            .iter()
            .find(|x| x.id == pid && is_program_machine(&x.machine) && x.state != "left")
            .ok_or_else(|| ApiError::forbidden("권한 없음"))?;
        let p_name = p.name.clone();
        let mut card_val = sanitize_card_payload(&body);
        if let Some(existing) = room.messages.iter_mut().find(|m| {
            m.kind == "card"
                && m.card
                    .as_ref()
                    .and_then(|c| c.get("id"))
                    .and_then(|v| v.as_str())
                    == Some(cid.as_str())
        }) {
            let incoming_has_note = body.get("note").is_some_and(|v| !v.is_null());
            if let (Some(dst), Some(src)) = (
                existing.card.as_mut().and_then(|v| v.as_object_mut()),
                card_val.as_object(),
            ) {
                for (k, v) in src {
                    if k != "id" && k != "kind" {
                        dst.insert(k.clone(), v.clone());
                    }
                }
                let next_state = dst.get("state").and_then(|v| v.as_str()).unwrap_or("");
                let cur_kind = dst.get("kind").and_then(|v| v.as_str()).unwrap_or("");
                if !incoming_has_note
                    && (matches!(next_state, "dismissed" | "expired" | "superseded")
                        || (matches!(next_state, "answered" | "connected" | "saved")
                            && matches!(cur_kind, "connection" | "connections" | "payment_card")))
                {
                    dst.remove("note");
                }
            }
            existing.at2 = Some(now_ms());
        } else {
            if kind == "card" && !card_has_content(&card_val) {
                return Ok(json_no_store(json!({ "ok": true })));
            }
            let label = body
                .get("title")
                .or_else(|| body.get("question"))
                .or_else(|| body.get("label_ko"))
                .or_else(|| body.get("label"))
                .or_else(|| body.get("service"))
                .or_else(|| body.get("site"))
                .or_else(|| body.get("source"))
                .and_then(|v| v.as_str())
                .unwrap_or(kind);
            if let Some(obj) = card_val.as_object_mut() {
                obj.insert("id".to_string(), json!(cid));
                obj.insert("kind".to_string(), json!(kind));
            }
            room.messages.push(Message {
                n: room.messages.len() + 1,
                from: p_name,
                by: None,
                text: format!("[피클 카드] {label}"),
                kind: "card".to_string(),
                at: now_ms(),
                at2: None,
                ctx: None,
                chosen: None,
                src: None,
                card: Some(card_val),
                scheduled_for: None,
                asks: Vec::new(),
                extra: BTreeMap::new(),
            });
        }
        room.clone()
    };
    let live_key = format!("{id}:{cid}");
    if let Some(live) = body.get("live").and_then(|v| v.as_str())
        && let Ok(parsed) = url::Url::parse(live)
        && parsed.scheme() == "https"
        && parsed.host_str().is_some()
        && parsed.username().is_empty()
        && parsed.password().is_none()
    {
        state
            .bridges
            .lock()
            .await
            .live_urls
            .insert(live_key.clone(), parsed.to_string());
    }
    if let Some(st) = body.get("state").and_then(|v| v.as_str())
        && st != "pending"
    {
        state.bridges.lock().await.live_urls.remove(&live_key);
    }
    state.save_room(&saved).await;
    state.bump_room(&saved.id).await;
    Ok(json_no_store(json!({ "ok": true })))
}

fn card_has_content(c: &Value) -> bool {
    let has_str = |k: &str| {
        c.get(k)
            .and_then(|v| v.as_str())
            .is_some_and(|s| !s.trim().is_empty())
    };
    let has_arr = |k: &str| {
        c.get(k)
            .and_then(|v| v.as_array())
            .is_some_and(|a| !a.is_empty())
    };
    let has_truthy = |k: &str| {
        c.get(k)
            .is_some_and(|v| !v.is_null() && v != &Value::Bool(false) && v != &json!(""))
    };
    has_str("question")
        || has_str("title")
        || has_str("subject")
        || has_str("service")
        || has_str("site")
        || has_str("label")
        || has_str("label_ko")
        || has_str("source")
        || has_arr("options")
        || has_arr("sources")
        || has_arr("facts")
        || has_truthy("screenshot")
}

fn sanitize_card_payload(body: &Value) -> Value {
    const ALLOWED: &[&str] = &[
        "id",
        "rid",
        "kind",
        "question",
        "title",
        "subject",
        "options",
        "recommended",
        "approval_options",
        "facts",
        "site",
        "service",
        "source",
        "label",
        "label_ko",
        "auth_kind",
        "sources",
        "password",
        "screenshot",
        "state",
        "note",
    ];
    let mut map = serde_json::Map::new();
    if let Some(obj) = body.as_object() {
        for &k in ALLOWED {
            if let Some(v) = obj.get(k)
                && !v.is_null()
            {
                if k == "sources"
                    && let Some(arr) = v.as_array()
                {
                    let cleaned: Vec<Value> = arr
                        .iter()
                        .take(20)
                        .filter_map(|s| {
                            let mut item = serde_json::Map::new();
                            for fk in ["source", "label", "label_ko", "auth_kind"] {
                                if let Some(fv) = s.get(fk)
                                    && !fv.is_null()
                                {
                                    item.insert(fk.to_string(), fv.clone());
                                }
                            }
                            if item.contains_key("source")
                                || item.contains_key("label")
                                || item.contains_key("label_ko")
                            {
                                Some(Value::Object(item))
                            } else {
                                None
                            }
                        })
                        .collect();
                    map.insert(k.to_string(), Value::Array(cleaned));
                    continue;
                }
                map.insert(k.to_string(), v.clone());
            }
        }
    }
    Value::Object(map)
}

async fn post_room_aside(
    caller: RoomCaller,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let pid = resolve_participant_id(&state, &id, &caller.raw_token).await?;
    let text = body.get("text").and_then(|v| v.as_str()).unwrap_or("");
    let src = keep_src(body.get("src").cloned());
    let saved = {
        let mut rooms = state.rooms.write().await;
        let room = rooms
            .get_mut(&id)
            .ok_or_else(|| ApiError::not_found("없는 방"))?;
        if room.status == "done" {
            return Err(ApiError::bad("끝난 회의입니다"));
        }
        let p = room
            .people
            .iter()
            .find(|x| x.id == pid && is_program_machine(&x.machine))
            .ok_or_else(|| ApiError::forbidden("권한 없음"))?;
        if p.state == "left" {
            return Err(ApiError::forbidden("방에서 나간 참가자입니다"));
        }
        if is_failed(&body) {
            // It comes after its turn, so there is no turn to end.
            let note = format!("{}: {}", p.name, text.trim());
            room_post(room, "안내", &note, "note", None)?;
        } else {
            chat_late(room, &pid, text)?;
            if let Some(src_val) = src
                && let Some(last) = room.messages.last_mut()
            {
                last.src = Some(src_val);
            }
        }
        room.clone()
    };
    state.save_room(&saved).await;
    state.bump_room(&saved.id).await;
    Ok(json_no_store(json!({ "ok": true })))
}

async fn post_room_choose(
    caller: RoomCaller,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let pid = resolve_participant_id(&state, &id, &caller.raw_token).await?;
    let want = body.get("prompt").and_then(|v| v.as_str()).unwrap_or("");
    let (found_n, saved) = {
        let mut rooms = state.rooms.write().await;
        let room = rooms
            .get_mut(&id)
            .ok_or_else(|| ApiError::not_found("없는 방"))?;
        let mut matched_n = None;
        for m in room.messages.iter_mut().rev() {
            if m.by.as_deref() == Some(pid.as_str()) && m.chosen.is_none() {
                let ps = prompts_of(&m.text);
                if let Some(idx) = ps.iter().position(|x| x == want) {
                    m.chosen = Some(idx);
                    matched_n = Some(m.n);
                    break;
                }
            }
        }
        (matched_n, room.clone())
    };
    if let Some(n) = found_n {
        state.save_room(&saved).await;
        state.bump_room(&saved.id).await;
        Ok(json_no_store(json!({ "ok": true, "n": n })))
    } else {
        Ok(json_no_store(json!({ "ok": false })))
    }
}

// ---------- Media & Upload ----------

async fn post_media(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let b64 = body.get("b64").and_then(|v| v.as_str()).unwrap_or("");
    let bytes = STANDARD
        .decode(b64)
        .map_err(|_| ApiError::bad("그림이 없거나 큽니다"))?;
    if bytes.is_empty() || bytes.len() > 8_000_000 {
        return Err(ApiError::bad("그림이 없거나 큽니다"));
    }
    let ext = if body.get("ext").and_then(|v| v.as_str()) == Some("png") {
        "png"
    } else {
        "jpg"
    };
    let name = state.save_media_bytes(&bytes, ext).await?;
    Ok(json_no_store(json!({ "name": name })))
}

async fn get_media(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Path(name): Path<String>,
) -> Result<Response, ApiError> {
    let ext = is_valid_media_name(&name).ok_or_else(|| ApiError::not_found("없는 파일"))?;
    let ct = file_content_type(ext).ok_or_else(|| ApiError::not_found("없는 파일"))?;
    let path = state.paths.media_dir().join(&name);
    let bytes = fs::read(&path).map_err(|_| ApiError::not_found("없는 파일"))?;
    let mut resp = (StatusCode::OK, bytes).into_response();
    let h = resp.headers_mut();
    h.insert(CONTENT_TYPE, HeaderValue::from_static(ct));
    h.insert(
        CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=86400"),
    );
    h.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(
        CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; sandbox"),
    );
    if !ct.starts_with("image/") {
        h.insert(CONTENT_DISPOSITION, HeaderValue::from_static("attachment"));
    }
    Ok(resp)
}

async fn post_upload(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let id = body.get("id").and_then(|v| v.as_str()).unwrap_or("");
    let i = body.get("i").and_then(|v| v.as_u64()).map(|v| v as usize);
    let n = body.get("n").and_then(|v| v.as_u64()).map(|v| v as usize);
    let nm = body.get("name").and_then(|v| v.as_str()).unwrap_or("");
    let ext = nm
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();

    let valid_id = id.len() == 16
        && id
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase());
    let (Some(i), Some(n)) = (i, n) else {
        return Err(ApiError::bad("올릴 수 없는 파일입니다(종류 또는 크기)"));
    };
    let Some(ct) = file_content_type(&ext) else {
        return Err(ApiError::bad("올릴 수 없는 파일입니다(종류 또는 크기)"));
    };
    if !valid_id || !(1..=220).contains(&n) || i >= n {
        return Err(ApiError::bad("올릴 수 없는 파일입니다(종류 또는 크기)"));
    }
    let b64 = body.get("b64").and_then(|v| v.as_str()).unwrap_or("");
    let part = STANDARD
        .decode(b64)
        .map_err(|_| ApiError::bad("잘못된 파일 조각입니다"))?;

    let assembled: Option<Vec<u8>> = {
        let mut ups = state.uploads.lock().await;
        if !ups.contains_key(id) {
            if ups.len() >= 10 {
                return Err(ApiError(CoreError::with_status(
                    429,
                    "동시에 올리는 파일이 너무 많습니다",
                )));
            }
            ups.insert(
                id.to_string(),
                UploadBuffer {
                    parts: vec![None; n],
                    n,
                    at: now_ms(),
                    size: 0,
                },
            );
        }
        let u = ups.get_mut(id).unwrap();
        if u.n != n {
            ups.remove(id);
            return Err(ApiError::bad("조각 수가 맞지 않습니다"));
        }
        let prev_len = u.parts[i].as_ref().map(|p| p.len()).unwrap_or(0);
        u.size = u.size.saturating_sub(prev_len).saturating_add(part.len());
        u.parts[i] = Some(part);
        if u.size > 25_000_000 {
            ups.remove(id);
            return Err(ApiError(CoreError::with_status(
                413,
                "파일은 25MB까지입니다",
            )));
        }
        if u.parts.iter().all(|p| p.is_some()) {
            let done = ups.remove(id).unwrap();
            let mut full = Vec::with_capacity(done.size);
            for p in done.parts.into_iter().flatten() {
                full.extend_from_slice(&p);
            }
            Some(full)
        } else {
            None
        }
    };

    let Some(bytes) = assembled else {
        return Ok(json_no_store(json!({ "ok": true, "got": i })));
    };
    if bytes.is_empty() || bytes.len() > 25_000_000 {
        return Err(ApiError::bad("파일은 25MB까지입니다"));
    }
    let media = state.save_media_bytes(&bytes, &ext).await?;
    Ok(json_no_store(json!({
        "ok": true,
        "media": media,
        "size": bytes.len(),
        "type": ct,
    })))
}

// ---------- Bridge Routes ----------

async fn collect_seats(state: &AppState, machine: &str) -> Vec<Value> {
    let rooms = state.rooms.read().await;
    let mut seats = Vec::new();
    for r in rooms.values() {
        if r.ready != Some(true) || r.status == "done" {
            continue;
        }
        let topic = r.title.as_deref().unwrap_or(&r.topic);
        let solo =
            r.archived != Some(true) && r.people.iter().filter(|x| x.state != "left").count() == 1;
        for p in &r.people {
            if p.machine == machine && matches!(p.state.as_str(), "invited" | "joined") {
                let code = format!(
                    "{}.{}.{}",
                    state.port,
                    r.id,
                    p.token.as_deref().unwrap_or("")
                );
                let mut item = json!({
                    "room": r.id,
                    "pid": p.id,
                    "name": p.name,
                    "topic": topic,
                    "code": code,
                });
                if machine == PICKLE || machine == MUSE {
                    item["goal"] = Value::String(r.goal.clone());
                }
                if machine == PICKLE {
                    item["solo"] = Value::Bool(solo);
                }
                if machine == ASIDE {
                    item["sid"] = p
                        .session_id
                        .clone()
                        .map(Value::String)
                        .unwrap_or(Value::Null);
                }
                if machine == OPENBOT {
                    item["agentId"] = p
                        .session_id
                        .clone()
                        .map(Value::String)
                        .unwrap_or(Value::Null);
                }
                seats.push(item);
            }
        }
    }
    seats
}

async fn bridge_pickle(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
) -> Result<Response, ApiError> {
    let answers = {
        let mut b = state.bridges.lock().await;
        b.pickle_seen = now_ms();
        std::mem::take(&mut b.answers)
    };
    let seats = collect_seats(&state, PICKLE).await;
    Ok(json_no_store(json!({ "answers": answers, "seats": seats })))
}

async fn bridge_muse(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
) -> Result<Response, ApiError> {
    state.bridges.lock().await.muse_seen = now_ms();
    let seats = collect_seats(&state, MUSE).await;
    Ok(json_no_store(json!({ "answers": [], "seats": seats })))
}

async fn post_pickle_profile(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    update_bridge_profile(&state, PICKLE, &body).await
}

async fn post_muse_profile(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    update_bridge_profile(&state, MUSE, &body).await
}

async fn update_bridge_profile(
    state: &AppState,
    key: &str,
    body: &Value,
) -> Result<Response, ApiError> {
    let mut pr = state.profiles.write().await;
    let cur = pr.get(key).cloned().unwrap_or_default();
    let name = body
        .get("name")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().chars().take(40).collect::<String>())
        .filter(|s| !s.is_empty())
        .or(cur.name);
    let mut avatar = cur.avatar;
    if let Some(b64) = body.get("b64").and_then(|v| v.as_str())
        && let Ok(bytes) = STANDARD.decode(b64)
        && !bytes.is_empty()
        && bytes.len() < 700 * 1024
    {
        let ext = if body.get("ext").and_then(|v| v.as_str()) == Some("png") {
            "png"
        } else {
            "jpg"
        };
        if let Ok(fname) = state.save_media_bytes(&bytes, ext).await {
            avatar = Some(fname);
        }
    }
    let entry = ProfileEntry {
        name,
        avatar: avatar.clone(),
        sig: None,
        at: Some(now_ms()),
    };
    pr.insert(key.to_string(), entry.clone());
    drop(pr);
    let _ = state.store.save_profile(key, &entry);
    Ok(json_no_store(json!({ "ok": true, "avatar": avatar })))
}

async fn bridge_aside(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    body: Option<Json<Value>>,
) -> Result<Response, ApiError> {
    {
        let mut b = state.bridges.lock().await;
        b.aside_seen = now_ms();
        if let Some(Json(v)) = body
            && let Some(arr) = v.get("sessions").and_then(|x| x.as_array())
        {
            b.aside_list = arr
                .iter()
                .take(40)
                .filter_map(|x| {
                    let id: String = x
                        .get("id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .chars()
                        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
                        .take(40)
                        .collect();
                    if id.is_empty() || id == "new" {
                        return None;
                    }
                    let title: String = x
                        .get("title")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                        .chars()
                        .take(60)
                        .collect();
                    Some(AsideSessionItem {
                        id,
                        title: if title.is_empty() {
                            "이름 없음".to_string()
                        } else {
                            title
                        },
                        status: if x.get("status").and_then(|v| v.as_str()) == Some("running") {
                            "running".to_string()
                        } else {
                            "idle".to_string()
                        },
                    })
                })
                .collect();
        }
    }
    let seats = collect_seats(&state, ASIDE).await;
    Ok(json_no_store(json!({ "seats": seats })))
}

async fn bridge_openbot(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    body: Option<Json<Value>>,
) -> Result<Response, ApiError> {
    let mut check_items = Vec::new();
    {
        let mut b = state.bridges.lock().await;
        b.openbot_seen = now_ms();
        if let Some(Json(v)) = body
            && let Some(arr) = v.get("agents").and_then(|x| x.as_array())
        {
            let list: Vec<OpenBotItem> = arr
                .iter()
                .take(60)
                .filter_map(|x| {
                    let id: String = x
                        .get("id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .chars()
                        .filter(|c| c.is_ascii_alphanumeric() || matches!(*c, '_' | '.' | '-'))
                        .take(80)
                        .collect();
                    if id.is_empty() {
                        return None;
                    }
                    let name: String = x
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or(&id)
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                        .chars()
                        .take(60)
                        .collect();
                    let sig = x
                        .get("avatarSig")
                        .and_then(|v| v.as_str())
                        .filter(|s| s.len() <= 160)
                        .map(|s| s.to_string());
                    check_items.push((id.clone(), sig.clone()));
                    Some(OpenBotItem {
                        id,
                        name,
                        status: if x.get("status").and_then(|v| v.as_str()) == Some("running") {
                            "running".to_string()
                        } else {
                            "idle".to_string()
                        },
                        avatar_sig: sig,
                    })
                })
                .collect();
            b.openbot_list = list;
        }
    }
    let need_avatars = state.missing_openbot_avatar_ids(&check_items).await;
    let seats = collect_seats(&state, OPENBOT).await;
    Ok(json_no_store(json!({
        "seats": seats,
        "needAvatars": need_avatars,
    })))
}

async fn post_openbot_avatar(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let id = body.get("id").and_then(|v| v.as_str()).unwrap_or("");
    let b64 = body.get("b64").and_then(|v| v.as_str()).unwrap_or("");
    let sig = body.get("sig").and_then(|v| v.as_str()).unwrap_or("");
    let bytes = STANDARD
        .decode(b64)
        .map_err(|_| ApiError::bad("유효한 이미지가 아닙니다"))?;
    let avatar = state
        .save_openbot_avatar(id, &bytes, sig)
        .await
        .ok_or_else(|| ApiError::bad("유효한 이미지가 아닙니다"))?;
    Ok(json_no_store(json!({ "ok": true, "avatar": avatar })))
}

async fn bridge_dots(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
) -> Result<Response, ApiError> {
    state.bridges.lock().await.dots_seen = now_ms();
    let seats = collect_seats(&state, DOTS).await;
    Ok(json_no_store(json!({ "seats": seats })))
}

async fn bridge_toolrun(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    body: Option<Json<Value>>,
) -> Result<Response, ApiError> {
    {
        let mut b = state.bridges.lock().await;
        b.tool_seen = now_ms();
        if let Some(Json(v)) = body
            && let Some(arr) = v.get("tools").and_then(|x| x.as_array())
        {
            b.tool_list = arr
                .iter()
                .take(12)
                .filter_map(|x| {
                    let tool: String = x
                        .get("tool")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .chars()
                        .take(20)
                        .collect();
                    if tool.is_empty() {
                        return None;
                    }
                    let name: String = x
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or(&tool)
                        .chars()
                        .take(40)
                        .collect();
                    let harness: String = x
                        .get("harness")
                        .and_then(|v| v.as_str())
                        .unwrap_or("tool")
                        .chars()
                        .take(20)
                        .collect();
                    Some(ToolItem {
                        tool,
                        name,
                        harness,
                    })
                })
                .collect();
        }
    }
    let seats = collect_seats(&state, TOOL).await;
    Ok(json_no_store(json!({ "seats": seats })))
}

async fn bridge_browser_agent(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    if !BROWSER_AGENTS.iter().any(|a| a.machine == id) {
        return Err(ApiError::not_found("없는 주소"));
    }
    state
        .bridges
        .lock()
        .await
        .browser_seen
        .insert(id.clone(), now_ms());
    let rooms = state.rooms.read().await;
    let seats: Vec<Value> = rooms
        .values()
        .filter(|r| r.is_chat() && r.ready == Some(true) && r.status != "done")
        .flat_map(|r| {
            let topic = r.title.as_deref().unwrap_or(&r.topic).to_string();
            r.people
                .iter()
                .filter(|p| p.machine == id && matches!(p.state.as_str(), "invited" | "joined"))
                .map(move |p| {
                    json!({
                        "room": r.id,
                        "pid": p.id,
                        "topic": topic,
                        "token": p.token,
                    })
                })
        })
        .collect();
    Ok(json_no_store(json!({ "seats": seats })))
}

async fn get_desk(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
) -> Result<Response, ApiError> {
    state.bridges.lock().await.desk_seen = now_ms();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(25);
    loop {
        let notified = state.desk_notify.notified();
        let invites = lease_desk_invites(&state).await;
        if !invites.is_empty() {
            return Ok(json_no_store(json!({ "invites": invites })));
        }
        if tokio::time::timeout_at(deadline, notified).await.is_err() {
            return Ok(json_no_store(json!({ "invites": [] })));
        }
    }
}

async fn lease_desk_invites(state: &AppState) -> Vec<Value> {
    let now = now_ms();
    let mut out = Vec::new();
    let mut changed = Vec::new();
    {
        let mut rooms = state.rooms.write().await;
        for r in rooms.values_mut() {
            if r.ready != Some(true) || r.status == "done" {
                continue;
            }
            let mut touched = false;
            let is_chat = r.is_chat();
            let rid_s = r.id.clone();
            let title_s = r.title.clone().unwrap_or_else(|| r.topic.clone());
            let goal_s = r.goal.clone();
            for p in &mut r.people {
                if out.len() >= 10 {
                    break;
                }
                if is_program_machine(&p.machine)
                    || p.machine == ORCA
                    || p.machine == "tool"
                    || p.remote.is_some()
                    || p.state != "invited"
                    || p.handed == Some(true)
                    || now - p.leased.unwrap_or(0) <= 30_000
                {
                    continue;
                }
                p.leased = Some(now);
                touched = true;
                let (to, via) = if let Some(ref b) = p.bridge {
                    (format!("bridge:{b}"), "bridge")
                } else if let Some(ref app) = p.app_id {
                    (app.clone(), "app")
                } else {
                    (p.name.clone(), "name")
                };
                let code = format!(
                    "{}.{}.{}",
                    state.port,
                    rid_s,
                    p.token.as_deref().unwrap_or("")
                );
                let invite_txt =
                    format_invite_text(is_chat, &rid_s, &title_s, &goal_s, p, state.port);
                out.push(json!({
                    "room": rid_s,
                    "pid": p.id,
                    "to": to,
                    "via": via,
                    "name": p.name,
                    "code": code,
                    "message": invite_txt,
                    "inviteText": invite_txt,
                }));
            }
            if touched {
                changed.push(r.clone());
            }
        }
    }
    for r in changed {
        state.save_room(&r).await;
    }
    out
}

async fn post_desk(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let got = body
        .get("got")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let mut changed = Vec::new();
    {
        let mut rooms = state.rooms.write().await;
        for x in got {
            let rid = x.get("room").and_then(|v| v.as_str()).unwrap_or("");
            let pid = x.get("pid").and_then(|v| v.as_str()).unwrap_or("");
            if let Some(r) = rooms.get_mut(rid)
                && let Some(p) = r.people.iter_mut().find(|y| y.id == pid)
            {
                p.handed = Some(true);
                r.handed_at = Some(now_ms());
                changed.push(r.clone());
            }
        }
    }
    for r in changed {
        state.save_room(&r).await;
    }
    Ok(json_no_store(json!({ "ok": true })))
}

// ---------- Setup Routes ----------

async fn get_setup(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
) -> Result<Response, ApiError> {
    state.sync_grok_profiles().await;
    let tools_status = tokio::task::spawn_blocking(tool_status_all)
        .await
        .unwrap_or_default();
    let web_cfg = state.web_store.read();
    let web_guests = state.web_store.ready_guests();
    let grok_info = read_grok_bot_info(&grok_bot_data_dir());
    let ob_local = read_local_openbot_connection();
    let ob_wh = state.openbot_webhook.status();
    let bridges = state.bridges.lock().await;
    let now = now_ms();
    let pickle_running = now - bridges.pickle_seen < 35_000;
    let muse_running = now - bridges.muse_seen < 35_000;
    let aside_running = now - bridges.aside_seen < 60_000;
    let dots_running = now - bridges.dots_seen < 35_000;
    let ob_running = ob_local.is_some() || now - bridges.openbot_seen < 60_000;
    let browser_seen = bridges.browser_seen.clone();
    drop(bridges);

    let grok_json = json!({
        "installed": grok_info.installed,
        "running": grok_info.running,
        "signedIn": grok_info.signed_in,
        "appVersion": grok_info.app_version,
        "count": grok_info.agents.len(),
        "agentCount": grok_info.agents.len(),
        "primary": grok_info.primary,
        "agents": grok_info.agents,
        "webOn": web_cfg.on,
        "webGuest": web_guests.iter().any(|g| g.id == "grok"),
    });

    let ob_local_ready = ob_local.is_some();
    let ob_local_why = if ob_local_ready {
        Value::Null
    } else {
        json!("OpenBot 앱을 켜고 에이전트 설정 › 권한에서 Local scripts를 켜 주세요.")
    };
    let openbot_json = json!({
        "configured": ob_wh.configured,
        "url": ob_wh.url,
        "eventType": ob_wh.event_type,
        "hasSecret": ob_wh.has_secret,
        "updatedAt": ob_wh.updated_at,
        "webOn": web_cfg.on,
        "webGuest": web_guests.iter().any(|g| g.id == "openbot"),
        "localReady": ob_local_ready,
        "localConnected": ob_local_ready,
        "localRunning": ob_running,
        "localWhy": ob_local_why,
        "local": {
            "ok": ob_local_ready,
            "connected": ob_local_ready,
            "running": ob_running,
        },
        "webhook": ob_wh,
    });

    let ego_bin = std::env::var_os("EGO_BROWSER_BIN")
        .filter(|s| !s.is_empty())
        .is_some()
        || find_binary("ego-browser").is_some();
    let aside_bin = std::env::var_os("ASIDE_BIN")
        .filter(|s| !s.is_empty())
        .is_some()
        || find_binary("aside").is_some();
    let dots_connected = read_dots_config(&state.paths.home).is_some();

    let mut agents_obj = serde_json::Map::new();
    agents_obj.insert(
        "pickle".to_string(),
        crate::pickle::agent_status(&state.paths.home, pickle_running),
    );
    agents_obj.insert(
        "muse".to_string(),
        json!({
            "label": "뮤즈",
            "connected": state.paths.home.join("muse-ego.json").exists(),
            "running": muse_running,
            "ready": ego_bin,
            "need": if ego_bin { Value::Null } else { json!("install") },
            "why": if ego_bin { Value::Null } else { json!("Ego Browser CLI가 필요합니다.") },
        }),
    );
    let aside_connected = aside_running || state.paths.home.join("aside-rooms.json").exists();
    agents_obj.insert(
        "aside".to_string(),
        json!({
            "label": "어사이드",
            "connected": aside_connected,
            "running": aside_running,
            "ready": aside_bin,
            "need": if aside_bin { Value::Null } else { json!("install") },
            "why": if aside_bin { Value::Null } else { json!("Aside CLI가 필요합니다.") },
        }),
    );
    agents_obj.insert(
        "dots".to_string(),
        json!({
            "label": "Dots",
            "connected": dots_connected,
            "running": dots_running,
            "ready": dots_connected,
            "need": if dots_connected { Value::Null } else { json!("token") },
            "why": Value::Null,
        }),
    );
    for agent in BROWSER_AGENTS {
        let cfg_exists = state
            .paths
            .home
            .join(format!("{}.json", agent.machine))
            .exists()
            || state
                .paths
                .home
                .join(format!("{}-ego.json", agent.machine))
                .exists();
        let is_running = browser_seen
            .get(agent.machine)
            .is_some_and(|t| now - *t < 35_000);
        agents_obj.insert(
            agent.machine.to_string(),
            json!({
                "label": agent.label,
                "connected": cfg_exists || is_running,
                "running": is_running,
                "ready": ego_bin,
                "need": if ego_bin { Value::Null } else { json!("install") },
                "why": if ego_bin { Value::Null } else { json!("Ego Browser CLI가 필요합니다.") },
            }),
        );
    }
    #[cfg(target_os = "macos")]
    {
        let ws_ok = state.paths.home.join("ego-workspace.json").exists();
        agents_obj.insert(
            "ego-workspace".to_string(),
            json!({
                "label": "Ego Browser 자동 재연결",
                "connected": ws_ok,
                "running": ws_ok,
                "ready": ws_ok,
                "need": Value::Null,
                "why": Value::Null,
            }),
        );
    }

    let prefix = state
        .config
        .read()
        .await
        .service_prefix
        .trim_end_matches('.')
        .to_string();
    let autostart = is_autostart_installed(&prefix);

    Ok(json_no_store(json!({
        "server": {
            "up": true,
            "autostart": autostart,
            "dir": app_dir_string(),
            "version": VERSION,
            "runtime": "rust",
        },
        "agents": Value::Object(agents_obj),
        "tools": tools_status,
        "openbot": openbot_json,
        "grok": grok_json,
        "node": format!("rust-{}", VERSION),
        "platform": std::env::consts::OS,
        "config": state.paths.config_path().to_string_lossy(),
    })))
}

async fn get_setup_star(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
) -> Result<Response, ApiError> {
    let no_ask = std::env::var("AIGIT_NO_STAR_ASK")
        .ok()
        .is_some_and(|v| !v.is_empty());
    let asked = no_ask || state.paths.home.join("star.json").exists();
    Ok(json_no_store(json!({
        "ask": !asked,
        "url": "https://github.com/leecg39/BotTalks",
    })))
}

async fn post_setup_star(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let yes = body.get("yes").and_then(|v| v.as_bool()).unwrap_or(false);
    let star_file = state.paths.home.join("star.json");
    if !yes {
        let rec = json!({ "yes": false, "starred": false, "at": now_ms() });
        let _ = write_file_atomic_600(&star_file, rec.to_string().as_bytes());
        return Ok(json_no_store(json!({ "ok": true, "starred": false })));
    }
    let gh = std::env::var("GH_BIN")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| find_binary("gh"));
    let starred = if let Some(gh_bin) = gh {
        let mut cmd = tokio::process::Command::new(gh_bin);
        cmd.args([
            "api",
            "--method",
            "PUT",
            "-H",
            "Accept: application/vnd.github+json",
            "/user/starred/leecg39/BotTalks",
        ])
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
        tokio::time::timeout(Duration::from_secs(15), cmd.output())
            .await
            .ok()
            .and_then(|r| r.ok())
            .map(|o| o.status.success())
            .unwrap_or(false)
    } else {
        false
    };
    let rec = json!({ "yes": true, "starred": starred, "at": now_ms() });
    let _ = write_file_atomic_600(&star_file, rec.to_string().as_bytes());
    Ok(json_no_store(json!({
        "ok": true,
        "starred": starred,
        "url": if starred { Value::Null } else { json!("https://github.com/leecg39/BotTalks") },
    })))
}

async fn get_setup_update(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
) -> Result<Response, ApiError> {
    let status = update::status(&state).await.map_err(ApiError)?;
    Ok(json_no_store(status))
}

async fn post_setup_update(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
) -> Result<Response, ApiError> {
    let started = update::start(state).await.map_err(ApiError)?;
    Ok(json_no_store(started))
}

async fn get_setup_web(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
) -> Result<Response, ApiError> {
    let cfg_app = state.config.read().await.clone();
    let funnel = tailscale::funnel_state(&state.paths.home, &cfg_app).await;
    let c = state.web_store.read();
    let now = now_ms();
    let guests: Vec<Value> = c
        .guests
        .iter()
        .map(|g| {
            json!({
                "id": g.id,
                "name": g.name,
                "user": g.user,
                "hasPass": g.is_ready(),
                "loggedIn": g.has_live_session(now),
                "wake": g.wake,
            })
        })
        .collect();
    // A picked agent can be out of sight now, for example on a PC that is off. A room still knows
    // its name.
    let mut names = BTreeMap::new();
    for p in state.rooms.read().await.values().flat_map(|r| &r.people) {
        for key in p.wake_keys() {
            let picked =
                |g: &WebGuestRecord| matches!(&g.wake, WakePolicy::Only(to) if to.contains(&key));
            if c.guests.iter().any(picked) {
                names.insert(key, p.name.clone());
            }
        }
    }
    let presets: Vec<Value> = PRESETS
        .iter()
        .map(|(pid, name, _)| json!({ "id": pid, "name": name }))
        .collect();
    Ok(json_no_store(json!({
        "on": c.on,
        "url": c.url,
        "funnel": funnel,
        "guests": guests,
        "names": names,
        "presets": presets,
    })))
}

async fn post_setup_web_on(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let on = body.get("on").and_then(|v| v.as_bool()).unwrap_or(false);
    if on {
        let cfg_app = state.config.read().await.clone();
        let url = tailscale::funnel_on(&state.paths.home, state.guest_port, &cfg_app)
            .await
            .map_err(ApiError::bad)?;
        state
            .web_store
            .change(|c| {
                c.on = true;
                c.url = Some(url.clone());
                Ok(())
            })
            .map_err(|e| ApiError::bad(e.to_string()))?;
        state.peer_cache.lock().await.at = 0;
        Ok(json_no_store(json!({ "ok": true, "url": url })))
    } else {
        tailscale::funnel_off().await;
        let guest_ids: Vec<String> = state
            .web_store
            .read()
            .guests
            .into_iter()
            .map(|g| g.id)
            .collect();
        state
            .web_store
            .change(|c| {
                c.on = false;
                c.url = None;
                Ok(())
            })
            .map_err(|e| ApiError::bad(e.to_string()))?;
        let _ = state.web_store.end_all_sessions();
        for gid in &guest_ids {
            state.guest_mcp.revoke_guest(gid);
        }
        state.prune_disallowed_held(None).await;
        state.peer_cache.lock().await.at = 0;
        Ok(json_no_store(json!({ "ok": true })))
    }
}

async fn post_setup_web_guest(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let gid = body.get("id").and_then(|v| v.as_str()).unwrap_or("");
    state.web_store.add_guest(gid).map_err(ApiError)?;
    let (user, pass) = state.web_store.new_pass(gid).map_err(ApiError)?;
    state.peer_cache.lock().await.at = 0;
    Ok(json_no_store(
        json!({ "ok": true, "id": gid, "user": user, "pass": pass }),
    ))
}

async fn post_setup_web_pass(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let gid = body.get("id").and_then(|v| v.as_str()).unwrap_or("");
    let (user, pass) = state.web_store.new_pass(gid).map_err(ApiError)?;
    state.guest_mcp.revoke_guest(gid);
    Ok(json_no_store(
        json!({ "ok": true, "id": gid, "user": user, "pass": pass }),
    ))
}

async fn post_setup_web_remove(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let gid = body.get("id").and_then(|v| v.as_str()).unwrap_or("");
    state.web_store.remove_guest(gid).map_err(ApiError)?;
    state.guest_mcp.revoke_guest(gid);
    state.prune_disallowed_held(None).await;
    state.peer_cache.lock().await.at = 0;
    Ok(json_no_store(json!({ "ok": true })))
}

/// Chooses whom an outside bot can wake. An agent that is out of sight now can stay on the list.
async fn post_setup_web_wake(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let gid = body.get("id").and_then(|v| v.as_str()).unwrap_or("");
    let mut wake = WakePolicy::deserialize(&body["wake"]).map_err(|_| {
        ApiError::bad("부를 수 있는 상대를 모두, 아무도, 고른 상대에서 골라 주세요")
    })?;
    if let WakePolicy::Only(to) = &mut wake {
        to.sort();
        to.dedup();
        if to.len() > 200 || to.iter().any(|key| key.is_empty() || key.len() > 200) {
            return Err(ApiError::bad(
                "고른 상대가 너무 많거나 이름이 올바르지 않습니다",
            ));
        }
    }
    state.web_store.set_wake(gid, wake.clone())?;
    state.prune_disallowed_held(None).await;
    Ok(json_no_store(json!({ "ok": true, "wake": wake })))
}

async fn get_setup_openbot(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
) -> Result<Response, ApiError> {
    let st = state.openbot_webhook.status();
    let c = state.web_store.read();
    let has_guest = state
        .web_store
        .ready_guests()
        .iter()
        .any(|g| g.id == "openbot");
    let mut v = serde_json::to_value(st).unwrap_or_else(|_| json!({}));
    if let Some(obj) = v.as_object_mut() {
        obj.insert(
            "web".to_string(),
            json!({ "on": c.on, "url": c.url, "guest": has_guest }),
        );
    }
    Ok(json_no_store(v))
}

async fn post_setup_openbot(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let url = body.get("url").and_then(|v| v.as_str()).unwrap_or("");
    let secret = body.get("secret").and_then(|v| v.as_str());
    let event_type = body.get("eventType").and_then(|v| v.as_str());
    let allow_test = state.openbot_webhook.allow_test_http();
    let st = state
        .openbot_webhook
        .save(url, secret, event_type, allow_test)?;
    let mut v = serde_json::to_value(st).unwrap_or_else(|_| json!({}));
    if let Some(obj) = v.as_object_mut() {
        obj.insert("ok".to_string(), Value::Bool(true));
        obj.insert(
            "msg".to_string(),
            Value::String("OpenBot 웹훅을 저장했습니다.".to_string()),
        );
    }
    Ok(json_no_store(v))
}

async fn post_setup_openbot_test(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let existing = state.openbot_webhook.read();
    let allow_test = state.openbot_webhook.allow_test_http();
    let cfg = if let Some(u) = body
        .get("url")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
    {
        let secret = body.get("secret").and_then(|v| v.as_str());
        let event_type = body.get("eventType").and_then(|v| v.as_str());
        validate_webhook_input(u, secret, event_type, existing.as_ref(), allow_test)?
    } else {
        existing.ok_or_else(|| ApiError::bad("먼저 OpenBot 웹훅 주소와 비밀키를 저장해 주세요."))?
    };
    let res = test_openbot_webhook(&cfg, allow_test).await;
    if !res.ok {
        return Err(ApiError::bad(res.message));
    }
    Ok(json_no_store(json!({
        "ok": true,
        "status": res.status,
        "deliveryId": res.delivery_id,
        "msg": res.message,
    })))
}

async fn post_setup_openbot_remove(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
) -> Result<Response, ApiError> {
    state.openbot_webhook.clear();
    let st = state.openbot_webhook.status();
    let mut v = serde_json::to_value(st).unwrap_or_else(|_| json!({}));
    if let Some(obj) = v.as_object_mut() {
        obj.insert("ok".to_string(), Value::Bool(true));
        obj.insert(
            "msg".to_string(),
            Value::String("OpenBot 웹훅 설정을 지웠습니다.".to_string()),
        );
    }
    Ok(json_no_store(v))
}

async fn get_setup_tailscale(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
) -> Result<Response, ApiError> {
    let cfg = state.config.read().await.clone();
    let st = tailscale::status(&state.paths.home, &cfg).await;
    let mut view = st.to_json_value();
    view["holdHours"] = json!(cfg.hold_hours.unwrap_or(DEFAULT_HOLD_HOURS));
    Ok(json_no_store(view))
}

async fn post_setup_hold(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let hours = body.get("hours").and_then(|v| v.as_u64());
    let hours = hours
        .and_then(|h| u32::try_from(h).ok())
        .ok_or_else(|| ApiError::bad("보관 시간이 필요합니다"))?;
    let mut cfg = state.config.write().await;
    save_hold_hours(&state.paths.home, hours)?;
    cfg.hold_hours = Some(hours);
    Ok(json_no_store(json!({ "ok": true, "holdHours": hours })))
}

async fn post_setup_tailscale_serve(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let on = body.get("on").and_then(|v| v.as_bool()).unwrap_or(false);
    if on {
        let cfg = state.config.read().await.clone();
        let url = tailscale::serve_on(&state.paths.home, state.port, &cfg)
            .await
            .map_err(ApiError::bad)?;
        state.invalidate_ts_host().await;
        let _ = state.push.trigger_wake().await;
        Ok(json_no_store(json!({ "ok": true, "url": url })))
    } else {
        tailscale::serve_off(&state.paths.home, state.port).await;
        state.invalidate_ts_host().await;
        Ok(json_no_store(json!({ "ok": true })))
    }
}

async fn get_setup_tailscale_qr(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
) -> Result<Response, ApiError> {
    let sv = tailscale::served(&state.paths.home)
        .ok_or_else(|| ApiError::bad("휴대폰 열기가 꺼져 있습니다"))?;
    let link = format!("{}?k={}", sv.url, state.tokens.owner_secret().expose());
    let svg = tailscale::qr_svg(&link).map_err(ApiError::bad)?;
    Ok(json_no_store(json!({
        "url": sv.url,
        "link": link,
        "svg": svg,
    })))
}

async fn post_setup_tailscale_add(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let dns = body.get("dns").and_then(|v| v.as_str()).unwrap_or("");
    let label = body.get("label").and_then(|v| v.as_str());
    // Run the 15s SSH reachability probe outside any global config lock.
    let validated_dns = tailscale::probe_peer_ssh(dns)
        .await
        .map_err(ApiError::bad)?;
    let mut cfg = state.config.write().await;
    let machine = tailscale::persist_peer_config(&state.paths.home, &validated_dns, label)
        .map_err(ApiError::bad)?;
    if let Some(ref m) = machine {
        let mut machines = state.machines.write().await;
        if !machines.iter().any(|x| x.id == m.id) {
            machines.push(m.clone());
        }
        if !cfg.machines.iter().any(|x| x.id == m.id) {
            cfg.machines.push(m.clone());
        }
        let mut pc = state.peer_cache.lock().await;
        pc.at = 0;
        pc.list = None;
    }
    Ok(json_no_store(json!({ "ok": true, "machine": machine })))
}

async fn post_setup_tailscale_remove(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let dns = body.get("dns").and_then(|v| v.as_str()).map(|s| s.trim());
    let id = body.get("id").and_then(|v| v.as_str()).map(|s| s.trim());
    let mut cfg = state.config.write().await;
    tailscale::remove_peer(&state.paths.home, dns, id).map_err(ApiError::bad)?;
    let target_dns = dns.unwrap_or("");
    let target_host = target_dns.split('@').next_back().unwrap_or("");
    let target_id = id.unwrap_or("");

    let filter_fn = |m: &bottalks_core::config::MachineConfig| {
        if m.ssh.is_none() {
            return true;
        }
        let ssh = m.ssh.as_deref().unwrap_or("");
        let m_host = ssh.split('@').next_back().unwrap_or("");
        if !target_dns.is_empty()
            && (ssh == target_dns || ssh == target_host || m_host == target_host)
        {
            return false;
        }
        if !target_id.is_empty() && m.id == target_id {
            return false;
        }
        true
    };
    state.machines.write().await.retain(filter_fn);
    cfg.machines.retain(filter_fn);
    let mut pc = state.peer_cache.lock().await;
    pc.at = 0;
    pc.list = None;
    Ok(json_no_store(json!({ "ok": true })))
}

async fn post_setup_autostart(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let on = body.get("on").and_then(|v| v.as_bool()).unwrap_or(true);
    let prefix = state
        .config
        .read()
        .await
        .service_prefix
        .trim_end_matches('.')
        .to_string();
    let paths = state.paths.clone();
    let port = state.port;
    let msg = tokio::task::spawn_blocking(move || {
        if on {
            install_autostart_opts(&paths, port, &prefix, true)
        } else {
            uninstall_autostart_opts(&paths.home, &prefix, true)
        }
    })
    .await
    .map_err(|_| ApiError(CoreError::internal("자동 실행 처리에 실패했습니다")))??;
    Ok(json_no_store(
        json!({ "ok": true, "autostart": on, "msg": msg }),
    ))
}

async fn post_setup_connect(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let name = body
        .get("name")
        .or_else(|| body.get("target"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if matches!(
        name.as_str(),
        "claude"
            | "claude-desktop"
            | "codex"
            | "antigravity"
            | "gemini"
            | "cursor"
            | "kimi"
            | "opencode"
            | "hermes"
    ) {
        let paths = state.paths.clone();
        let port = state.port;
        let msg = tokio::task::spawn_blocking(move || {
            connect_or_disconnect_tool(&name, &paths, port, true)
        })
        .await
        .map_err(|_| ApiError(CoreError::internal("도구 연결에 실패했습니다")))??;
        return Ok(json_no_store(json!({ "ok": true, "msg": msg })));
    }
    match name.as_str() {
        "openbot" => {
            if read_local_openbot_connection().is_none() {
                return Err(ApiError::bad(
                    "OpenBot 앱을 켜고 에이전트 설정 › 권한에서 Local scripts를 켜 주세요.",
                ));
            }
            Ok(json_no_store(json!({
                "ok": true,
                "msg": "OpenBot 로컬 연결이 활성화되어 있습니다. 새 대화에서 바로 초대할 수 있습니다.",
            })))
        }
        "dots" => {
            if read_dots_config(&state.paths.home).is_none() {
                return Err(ApiError::bad(
                    "설정 화면의 Dots에서 슬랙 토큰을 넣고 닷과의 DM을 먼저 골라 주세요.",
                ));
            }
            Ok(json_no_store(json!({
                "ok": true,
                "msg": "Dots 연결 설정이 확인되었습니다.",
            })))
        }
        "pickle" => {
            if !crate::pickle::logged_in(&state.paths.home) {
                return Err(ApiError::bad("피클 로그인이 먼저 필요합니다."));
            }
            Ok(json_no_store(
                json!({ "ok": true, "msg": "피클 세션이 확인되었습니다." }),
            ))
        }
        "muse" | "aside" | "dots-ego" | "duet-ego" => Ok(json_no_store(json!({
            "ok": true,
            "msg": format!("{name} 브리지가 실행되면 자동으로 연결됩니다."),
        }))),
        _ => Err(ApiError::bad(
            "연결할 수 있는 대상: claude, claude-desktop, codex, antigravity, gemini, cursor, kimi, opencode, hermes, openbot, dots, pickle, muse, aside",
        )),
    }
}

async fn post_setup_disconnect(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let name = body
        .get("name")
        .or_else(|| body.get("target"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if matches!(
        name.as_str(),
        "claude"
            | "claude-desktop"
            | "codex"
            | "antigravity"
            | "gemini"
            | "cursor"
            | "kimi"
            | "opencode"
            | "hermes"
    ) {
        let paths = state.paths.clone();
        let port = state.port;
        let msg = tokio::task::spawn_blocking(move || {
            connect_or_disconnect_tool(&name, &paths, port, false)
        })
        .await
        .map_err(|_| ApiError(CoreError::internal("도구 연결 해제에 실패했습니다")))??;
        return Ok(json_no_store(json!({ "ok": true, "msg": msg })));
    }
    match name.as_str() {
        "dots" => {
            let _ = fs::remove_file(state.paths.home.join("dots.json"));
            *state.dots_pending.lock().await = None;
            state.peer_cache.lock().await.at = 0;
            Ok(json_no_store(
                json!({ "ok": true, "msg": "Dots 연결을 뺐습니다." }),
            ))
        }
        "pickle" => {
            let _ = fs::remove_file(state.paths.home.join("pickle-session.json"));
            state.peer_cache.lock().await.at = 0;
            Ok(json_no_store(
                json!({ "ok": true, "msg": "피클 연결을 뺐습니다." }),
            ))
        }
        "muse" | "dots-ego" | "duet-ego" => {
            let file = format!("{name}-ego.json");
            let _ = fs::remove_file(state.paths.home.join(file));
            state.peer_cache.lock().await.at = 0;
            Ok(json_no_store(
                json!({ "ok": true, "msg": format!("{name} 연결을 뺐습니다.") }),
            ))
        }
        "openbot" => Ok(json_no_store(json!({
            "ok": true,
            "msg": "로컬 OpenBot은 OpenBot 앱의 Local scripts 설정에서 끌 수 있습니다.",
        }))),
        "aside" => Ok(json_no_store(json!({
            "ok": true,
            "msg": "Aside 브리지를 종료하면 연결이 해제됩니다.",
        }))),
        _ => Err(ApiError::bad(
            "연결 해제할 수 있는 대상: claude, claude-desktop, codex, antigravity, gemini, cursor, kimi, opencode, hermes, dots, pickle, muse, aside, openbot, dots-ego, duet-ego",
        )),
    }
}

async fn post_setup_dots_token(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let token = body
        .get("token")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("");
    if token.len() < 20 || !(token.starts_with("xoxb-") || token.starts_with("xoxp-")) {
        return Err(ApiError::bad(
            "유효한 Slack 토큰(xoxb- 또는 xoxp-)을 넣어 주세요.",
        ));
    }
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|_| ApiError(CoreError::internal("Slack 클라이언트를 만들지 못했습니다")))?;
    let auth_resp: Value = client
        .get("https://slack.com/api/auth.test")
        .header("authorization", format!("Bearer {token}"))
        .send()
        .await
        .map_err(|_| ApiError::bad("Slack API에 연결하지 못했습니다."))?
        .json()
        .await
        .map_err(|_| ApiError::bad("Slack 인증 응답을 읽지 못했습니다."))?;
    if auth_resp.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        let err = auth_resp
            .get("error")
            .and_then(|v| v.as_str())
            .unwrap_or("invalid_auth");
        return Err(ApiError::bad(format!("Slack 인증 실패: {err}")));
    }
    let conv_resp: Value = client
        .get("https://slack.com/api/conversations.list?types=im&limit=200")
        .header("authorization", format!("Bearer {token}"))
        .send()
        .await
        .map_err(|_| ApiError::bad("Slack DM 목록을 불러오지 못했습니다."))?
        .json()
        .await
        .map_err(|_| ApiError::bad("Slack DM 응답을 읽지 못했습니다."))?;
    if conv_resp.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        let err = conv_resp
            .get("error")
            .and_then(|v| v.as_str())
            .unwrap_or("conversations_list_failed");
        return Err(ApiError::bad(format!("Slack DM 조회 실패: {err}")));
    }
    let mut dms = Vec::new();
    if let Some(arr) = conv_resp.get("channels").and_then(|v| v.as_array()) {
        for c in arr.iter().take(60) {
            let Some(ch_id) = c.get("id").and_then(|v| v.as_str()) else {
                continue;
            };
            let Some(uid) = c.get("user").and_then(|v| v.as_str()) else {
                continue;
            };
            let info_res = client
                .get(format!("https://slack.com/api/users.info?user={uid}"))
                .header("authorization", format!("Bearer {token}"))
                .send()
                .await;
            if let Ok(resp) = info_res
                && let Ok(uval) = resp.json::<Value>().await
                && uval.get("ok").and_then(|v| v.as_bool()) == Some(true)
                && let Some(u) = uval.get("user")
            {
                let is_bot = u.get("is_bot").and_then(|v| v.as_bool()) == Some(true)
                    || u.get("is_app_user").and_then(|v| v.as_bool()) == Some(true);
                if !is_bot {
                    continue;
                }
                let name = u
                    .pointer("/profile/display_name")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| u.get("real_name").and_then(|v| v.as_str()))
                    .or_else(|| u.get("name").and_then(|v| v.as_str()))
                    .unwrap_or(uid);
                dms.push(json!({ "channel": ch_id, "name": name }));
            }
        }
    }
    *state.dots_pending.lock().await = Some((SecretString::new(token.to_string()), now_ms()));
    Ok(json_no_store(json!({ "ok": true, "dms": dms })))
}

async fn post_setup_dots_pick(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let channel = body
        .get("channel")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("");
    let name: String = body
        .get("name")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Dot")
        .chars()
        .take(40)
        .collect();
    let valid_dm = channel.starts_with('D')
        && channel.len() >= 7
        && channel.len() <= 32
        && channel
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
    if !valid_dm {
        return Err(ApiError::bad(
            "올바른 Slack DM 채널 ID(D로 시작)를 골라 주세요.",
        ));
    }

    let body_token = body
        .get("token")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|t| t.len() >= 20 && (t.starts_with("xoxb-") || t.starts_with("xoxp-")))
        .map(str::to_string);
    let cached_token = {
        let mut pend = state.dots_pending.lock().await;
        let now = now_ms();
        match pend.as_ref() {
            Some((tok, at)) if now - *at < 10 * 60 * 1000 => {
                let s = tok.expose().to_string();
                *pend = None;
                Some(s)
            }
            _ => {
                *pend = None;
                None
            }
        }
    };
    let final_token = body_token.or(cached_token).ok_or_else(|| {
        ApiError::bad("Slack 토큰을 먼저 입력해 주세요(10분 내에 DM을 선택해야 합니다).")
    })?;

    let cfg = json!({
        "token": final_token,
        "channel": channel,
        "name": name,
    });
    let raw = serde_json::to_string(&cfg)
        .map_err(|_| ApiError(CoreError::internal("Dots 설정 직렬화 실패")))?;
    write_file_atomic_600(&state.paths.home.join("dots.json"), raw.as_bytes())
        .map_err(|_| ApiError(CoreError::internal("Dots 설정 저장 실패")))?;
    state.peer_cache.lock().await.at = 0;
    Ok(json_no_store(json!({
        "ok": true,
        "channel": channel,
        "name": name,
    })))
}

async fn post_setup_pickle_passkey_start(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
) -> Result<Response, ApiError> {
    Ok(json_no_store(
        crate::pickle::passkey_request(state.port, state.tokens.owner_secret().expose(), "start")
            .await,
    ))
}

async fn post_setup_pickle_passkey_cancel(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
) -> Result<Response, ApiError> {
    let _ =
        crate::pickle::passkey_request(state.port, state.tokens.owner_secret().expose(), "cancel")
            .await;
    Ok(json_no_store(
        json!({ "ok": true, "active": false, "state": "idle" }),
    ))
}

async fn get_setup_pickle_passkey_status(
    _owner: ExtractOwner,
    State(state): State<Arc<AppState>>,
) -> Result<Response, ApiError> {
    let status =
        crate::pickle::passkey_request(state.port, state.tokens.owner_secret().expose(), "status")
            .await;
    if status["ok"] == true {
        return Ok(json_no_store(status));
    }
    let logged_in = crate::pickle::logged_in(&state.paths.home);
    Ok(json_no_store(json!({
        "ok": true,
        "active": false,
        "loggedIn": logged_in,
        "state": if logged_in { "logged_in" } else { "idle" },
    })))
}
