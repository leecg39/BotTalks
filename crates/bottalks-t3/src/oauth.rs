//! Local T3 MCP public OAuth client. No credentials survive a process restart.
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use rand::{RngCore, rngs::OsRng};
use reqwest::Client;
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;
use url::Url;

const REGISTER: &str = "T3에 봇톡스를 등록하지 못했습니다.";
const INVALID: &str = "연결 요청이 유효하지 않거나 만료되었습니다. T3 승인 화면은 10분 동안만 쓸 수 있습니다. 다시 연결하세요.";
const EXCHANGE: &str = "T3 인증에 실패했습니다. 다시 연결하세요.";
// T3 lets the user pick an access level on its approval page, whatever BotTalks asks for.
const NARROW: &str = "T3에서 고른 권한이 부족해 연결하지 않았습니다. 다시 연결하면서 T3 화면의 「허용할 작업」에서 「감독」(Supervised)을 고르세요.";
const WIDE: &str = "T3에서 고른 권한이 필요한 것보다 넓어 연결하지 않았습니다. 다시 연결하면서 T3 화면의 「허용할 작업」에서 「감독」(Supervised)을 고르세요.";
const WIDE_READ: &str = "T3에서 고른 권한이 필요한 것보다 넓어 연결하지 않았습니다. 다시 연결하면서 T3 화면의 「허용할 작업」에서 「읽기 전용」(Read only)을 고르세요.";
const READ: &str = "orchestration:read";
const WRITE: &str = "orchestration:operate";
// T3's "Full access" adds these two. BotTalks never uses them, so the owner has to allow such a grant.
const FULL: [&str; 2] = ["settings:write", "source-control:write"];
const MAX_OAUTH_BODY: usize = 64 * 1024;
const MAX_CLIENT_ID: usize = 512;
const MAX_TOKEN_LEN: usize = 4096;

async fn read_bounded_json<T: serde::de::DeserializeOwned>(
    mut resp: reqwest::Response,
    err: &'static str,
) -> Result<T, String> {
    let mut buf = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|_| err)? {
        if buf.len().saturating_add(chunk.len()) > MAX_OAUTH_BODY {
            return Err(err.into());
        }
        buf.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&buf).map_err(|_| err.into())
}

#[derive(Default)]
pub struct OAuth(Mutex<Session>);

#[derive(Default)]
struct Session {
    pending: Option<Challenge>,
    grant: Option<Arc<Access>>,
    generation: u64,
}

// A new authorization always starts with a fresh MCP transport, even if
// the server issues the same bearer token twice.
pub(super) struct Access {
    pub token: String,
    until: Instant,
    pub transport: Mutex<Option<Arc<super::McpSession>>>,
}

struct Challenge {
    origin: String,
    redirect: String,
    client_id: String,
    verifier: String,
    state: String,
    created: Instant,
    write: bool,
    full: bool,
}

#[derive(Deserialize)]
struct Registration {
    client_id: String,
    redirect_uris: Vec<String>,
    token_endpoint_auth_method: String,
}

#[derive(Deserialize)]
struct Grant {
    access_token: String,
    token_type: String,
    scope: Option<String>,
    expires_in: Option<u64>,
}

fn nonce() -> String {
    let mut bytes = [0; 32];
    OsRng.fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

fn loopback(origin: &str) -> bool {
    origin
        .strip_prefix("http://127.0.0.1:")
        .and_then(|port| port.parse::<u16>().ok())
        .is_some_and(|port| port > 0 && origin == format!("http://127.0.0.1:{port}"))
}

impl Grant {
    fn validate(self, write: bool, full: bool) -> Result<(String, Instant), String> {
        let scopes = self.scope.as_deref().unwrap_or(if write {
            "orchestration:read orchestration:operate"
        } else {
            READ
        });
        let has = |scope| scopes.split_ascii_whitespace().any(|s| s == scope);
        if !self.token_type.eq_ignore_ascii_case("bearer")
            || self.access_token.is_empty()
            || self.access_token.len() > MAX_TOKEN_LEN
            || !self.access_token.bytes().all(|b| b.is_ascii_graphic())
            || !has(READ)
            || self.expires_in == Some(0)
        {
            return Err(EXCHANGE.into());
        }
        let allowed = |s| s == READ || (write && (s == WRITE || (full && FULL.contains(&s))));
        if !scopes.split_ascii_whitespace().all(allowed) {
            return Err(if write { WIDE } else { WIDE_READ }.into());
        }
        if write && !has(WRITE) {
            return Err(NARROW.into());
        }
        let ttl = self.expires_in.unwrap_or(86400).min(30 * 86400);
        Ok((self.access_token, Instant::now() + Duration::from_secs(ttl)))
    }
}

fn same_secret(a: &str, b: &str) -> bool {
    let ha = Sha256::digest(a.as_bytes());
    let hb = Sha256::digest(b.as_bytes());
    a.len() == b.len()
        && ha
            .iter()
            .zip(hb.iter())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

impl OAuth {
    pub async fn begin(
        &self,
        client: &Client,
        origin: &str,
        redirect: &str,
        write: bool,
        full: bool,
    ) -> Result<String, String> {
        if !loopback(origin)
            || !redirect
                .strip_suffix("/api/t3/callback")
                .is_some_and(loopback)
        {
            return Err(INVALID.into());
        }
        let scope = if write {
            "orchestration:read orchestration:operate"
        } else {
            READ
        };
        let start_gen = self.0.lock().await.generation;
        let resp = client
            .post(format!("{origin}/oauth/mcp/register"))
            .json(&json!({
                "client_name":"BotTalks", "redirect_uris":[redirect],
                "token_endpoint_auth_method":"none", "grant_types":["authorization_code"],
                "response_types":["code"], "scope": scope
            }))
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|_| REGISTER)?;
        let registration: Registration = read_bounded_json(resp, REGISTER).await?;
        if registration.client_id.is_empty()
            || registration.client_id.len() > MAX_CLIENT_ID
            || registration.redirect_uris != [redirect]
            || registration.token_endpoint_auth_method != "none"
        {
            return Err(REGISTER.into());
        }
        let pending = Challenge {
            origin: origin.into(),
            redirect: redirect.into(),
            client_id: registration.client_id,
            state: nonce(),
            verifier: nonce(),
            created: Instant::now(),
            write,
            full,
        };
        let mut url = Url::parse(&format!("{origin}/oauth/mcp/authorize")).map_err(|_| REGISTER)?;
        url.query_pairs_mut()
            .append_pair("response_type", "code")
            .append_pair("client_id", &pending.client_id)
            .append_pair("redirect_uri", redirect)
            .append_pair("resource", &format!("{origin}/mcp"))
            .append_pair("scope", scope)
            .append_pair("state", &pending.state)
            .append_pair("code_challenge_method", "S256")
            .append_pair(
                "code_challenge",
                &URL_SAFE_NO_PAD.encode(Sha256::digest(pending.verifier.as_bytes())),
            );
        let mut session = self.0.lock().await;
        if session.generation != start_gen {
            return Err(INVALID.into());
        }
        session.pending = Some(pending);
        Ok(url.into())
    }

    pub async fn finish(
        &self,
        client: &Client,
        origin: &str,
        state: &str,
        code: &str,
        issuer: Option<&str>,
    ) -> Result<(), String> {
        let (pending, start_gen) = {
            let mut session = self.0.lock().await;
            let pending = session.pending.as_ref().ok_or(INVALID)?;
            if origin != pending.origin
                || !same_secret(state, &pending.state)
                || issuer.is_some_and(|i| i != origin && i.strip_suffix('/') != Some(origin))
                || pending.created.elapsed() >= Duration::from_secs(600)
                || code.is_empty()
                || code.len() > 4096
            {
                return Err(INVALID.into());
            }
            // Consume before releasing the lock so concurrent callbacks cannot replay a code.
            let pending = session.pending.take().ok_or(INVALID)?;
            (pending, session.generation)
        };
        let resp = client
            .post(format!("{origin}/oauth/mcp/token"))
            .form(&[
                ("grant_type", "authorization_code"),
                ("code", code),
                ("client_id", &pending.client_id),
                ("redirect_uri", &pending.redirect),
                ("code_verifier", &pending.verifier),
                ("resource", &format!("{origin}/mcp")),
            ])
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|_| EXCHANGE)?;
        let grant: Grant = read_bounded_json(resp, EXCHANGE).await?;
        let (token, until) = grant.validate(pending.write, pending.full)?;
        let mut session = self.0.lock().await;
        if session.generation != start_gen {
            return Err(INVALID.into());
        }
        session.grant = Some(Arc::new(Access {
            token,
            until,
            transport: Mutex::default(),
        }));
        Ok(())
    }

    pub async fn cancel_pending(&self, state: &str) {
        if state.is_empty() {
            return;
        }
        let mut session = self.0.lock().await;
        if session
            .pending
            .as_ref()
            .is_some_and(|p| same_secret(state, &p.state))
        {
            session.pending = None;
        }
    }

    pub async fn access(&self) -> Option<Arc<Access>> {
        let mut session = self.0.lock().await;
        if session
            .grant
            .as_ref()
            .is_some_and(|access| Instant::now() >= access.until)
        {
            session.grant = None;
        }
        session.grant.clone()
    }

    pub async fn current(&self, access: &Arc<Access>) -> bool {
        self.access().await.is_some_and(|a| Arc::ptr_eq(&a, access))
    }

    pub async fn revoke(&self, access: &Arc<Access>) {
        let mut session = self.0.lock().await;
        if session
            .grant
            .as_ref()
            .is_some_and(|a| Arc::ptr_eq(a, access))
        {
            session.grant = None;
        }
    }

    pub async fn clear(&self) {
        let mut session = self.0.lock().await;
        let next_gen = session.generation.wrapping_add(1);
        *session = Session {
            pending: None,
            grant: None,
            generation: next_gen,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_numeric_local_origin() {
        assert!(loopback("http://127.0.0.1:29476"));
        for value in [
            "http://127.0.0.1:0",
            "http://127.0.0.1:77/",
            "http://127.0.0.1:77@elsewhere",
            "http://192.168.0.1:77",
        ] {
            assert!(!loopback(value));
        }
    }

    #[test]
    fn reject_scope_changes() {
        let grant = || Grant {
            access_token: nonce(),
            token_type: "Bearer".into(),
            scope: Some(READ.into()),
            expires_in: Some(60),
        };
        let answer = |scope: &str, write, full| {
            Grant {
                scope: Some(scope.into()),
                ..grant()
            }
            .validate(write, full)
            .err()
        };
        let refused = |scope: &str, write| answer(scope, write, false);
        let both = format!("{READ} {WRITE}");
        assert!(grant().validate(false, false).is_ok());
        assert_eq!(refused(&both, true), None);
        assert_eq!(refused(READ, true).as_deref(), Some(NARROW));
        assert_eq!(refused(&both, false).as_deref(), Some(WIDE_READ));
        // "Full access" in T3 also hands out its settings and source control.
        let full = format!("{both} settings:write source-control:write");
        assert_eq!(refused(&full, true).as_deref(), Some(WIDE));
        assert_eq!(refused(&full, false).as_deref(), Some(WIDE_READ));
        // The owner can allow exactly that level, and only on a server that may start work.
        assert_eq!(answer(&full, true, true), None);
        assert_eq!(answer(&both, true, true), None);
        assert_eq!(answer(READ, true, true).as_deref(), Some(NARROW));
        assert_eq!(answer(&full, false, true).as_deref(), Some(WIDE_READ));
        for extra in ["terminal:operate", "access:write", "settings:writer"] {
            let more = format!("{full} {extra}");
            assert_eq!(answer(&more, true, true).as_deref(), Some(WIDE));
        }
        for scope in ["", WRITE, "orchestration:readonly"] {
            assert_eq!(refused(scope, true).as_deref(), Some(EXCHANGE));
        }
    }

    #[tokio::test]
    async fn delayed_unauthorized_response_does_not_revoke_a_new_grant() {
        let auth = OAuth::default();
        let new_grant = || {
            Arc::new(Access {
                token: "fixture".into(),
                until: Instant::now() + Duration::from_secs(60),
                transport: Mutex::default(),
            })
        };
        auth.0.lock().await.grant = Some(new_grant());
        let old = auth.access().await.unwrap();
        auth.clear().await;
        auth.0.lock().await.grant = Some(new_grant());
        auth.revoke(&old).await;
        assert!(!auth.current(&old).await);
        assert!(auth.access().await.is_some());
    }

    #[tokio::test]
    async fn wrong_state_and_issuer_leave_challenge_intact() {
        let auth = OAuth::default();
        let origin = "http://127.0.0.1:29476";
        let client = Client::new();
        auth.0.lock().await.pending = Some(Challenge {
            origin: origin.into(),
            redirect: String::new(),
            client_id: nonce(),
            verifier: nonce(),
            state: "correct".into(),
            created: Instant::now(),
            write: false,
            full: false,
        });
        assert!(
            auth.finish(&client, origin, "wrong", "code", None)
                .await
                .is_err()
        );
        assert!(
            auth.finish(&client, origin, "correct", "code", Some("invalid"))
                .await
                .is_err()
        );
        assert!(auth.0.lock().await.pending.is_some());
        auth.cancel_pending("wrong").await;
        assert!(auth.0.lock().await.pending.is_some());
        auth.cancel_pending("correct").await;
        assert!(auth.0.lock().await.pending.is_none());
        auth.clear().await;
        assert!(auth.0.lock().await.pending.is_none());
        assert!(auth.access().await.is_none());
    }
}
