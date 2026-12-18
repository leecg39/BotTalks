use axum::Json;
use axum::extract::FromRequestParts;
use axum::http::header::{CACHE_CONTROL, HOST};
use axum::http::request::Parts;
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use bottalks_core::auth::{OwnerOrPlugin, OwnerSession, PluginSession};
use bottalks_core::error::CoreError;
use serde_json::{Value, json};
use std::sync::Arc;

use crate::state::AppState;

/// Unified API error type returning exact JSON contract `{ error, code? }` with `no-store`.
pub struct ApiError(pub CoreError);

impl From<CoreError> for ApiError {
    fn from(e: CoreError) -> Self {
        Self(e)
    }
}

impl ApiError {
    pub fn bad(msg: impl Into<String>) -> Self {
        Self(CoreError::bad(msg))
    }

    pub fn forbidden(msg: impl Into<String>) -> Self {
        Self(CoreError::forbidden(msg))
    }

    pub fn not_found(msg: impl Into<String>) -> Self {
        Self(CoreError::not_found(msg))
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = StatusCode::from_u16(self.0.status).unwrap_or(StatusCode::BAD_REQUEST);
        let body = if let Some(code) = self.0.code {
            json!({ "error": self.0.message, "code": code })
        } else {
            json!({ "error": self.0.message })
        };
        let mut resp = (status, Json(body)).into_response();
        resp.headers_mut()
            .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
        resp
    }
}

pub fn json_no_store(value: Value) -> Response {
    let mut resp = (StatusCode::OK, Json(value)).into_response();
    resp.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

pub fn header_token(parts: &Parts) -> &str {
    parts
        .headers
        .get("x-agenttalk")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
}

/// Validates Host header against allowed local & active Tailscale Serve hosts.
pub async fn check_allowed_host(state: &AppState, parts: &Parts) -> Result<String, ApiError> {
    let host = parts
        .headers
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

/// Compile-time Owner-only extractor. Rejects Plugin tokens, Agent tokens, and Guest sessions.
pub struct ExtractOwner(pub OwnerSession);

impl FromRequestParts<Arc<AppState>> for ExtractOwner {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &Arc<AppState>,
    ) -> Result<Self, Self::Rejection> {
        let host = check_allowed_host(state, parts).await?;
        let tok = header_token(parts);
        let sess = state.tokens.verify_owner(Some(tok)).map_err(ApiError)?;
        if let Some(ts) = state.ts_host().await
            && host == ts
        {
            let ua = parts
                .headers
                .get("user-agent")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("");
            let uri = parts.uri.to_string();
            state
                .mobile_presence
                .lock()
                .await
                .note(true, true, ua, &uri);
        }
        Ok(ExtractOwner(sess))
    }
}

/// Compile-time Owner-or-Plugin extractor for endpoints explicitly permitting MCP plugins.
pub struct ExtractOwnerOrPlugin(pub OwnerOrPlugin);

impl FromRequestParts<Arc<AppState>> for ExtractOwnerOrPlugin {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &Arc<AppState>,
    ) -> Result<Self, Self::Rejection> {
        let host = check_allowed_host(state, parts).await?;
        let tok = header_token(parts);
        let auth = state
            .tokens
            .verify_owner_or_plugin(Some(tok))
            .map_err(ApiError)?;
        if auth.is_owner()
            && let Some(ts) = state.ts_host().await
            && host == ts
        {
            let ua = parts
                .headers
                .get("user-agent")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("");
            let uri = parts.uri.to_string();
            state
                .mobile_presence
                .lock()
                .await
                .note(true, true, ua, &uri);
        }
        Ok(ExtractOwnerOrPlugin(auth))
    }
}

/// Extracts raw caller identity on room-scoped endpoints (Owner, Plugin, or Participant AgentToken).
pub struct RoomCaller {
    pub owner: Option<OwnerSession>,
    pub plugin: Option<PluginSession>,
    pub raw_token: String,
}

impl FromRequestParts<Arc<AppState>> for RoomCaller {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &Arc<AppState>,
    ) -> Result<Self, Self::Rejection> {
        let host = check_allowed_host(state, parts).await?;
        let tok = header_token(parts).to_string();
        let owner = state.tokens.verify_owner(Some(&tok)).ok();
        let plugin = if owner.is_none() {
            state.tokens.verify_plugin(Some(&tok)).ok()
        } else {
            None
        };
        if owner.is_some()
            && let Some(ts) = state.ts_host().await
            && host == ts
        {
            let ua = parts
                .headers
                .get("user-agent")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("");
            let uri = parts.uri.to_string();
            state
                .mobile_presence
                .lock()
                .await
                .note(true, true, ua, &uri);
        }
        Ok(RoomCaller {
            owner,
            plugin,
            raw_token: tok,
        })
    }
}
