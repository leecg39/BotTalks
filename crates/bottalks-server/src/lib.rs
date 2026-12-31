pub mod assets;
pub mod extractors;
pub mod guest_server;
pub mod link_preview;
pub mod owner_routes;
pub mod pickle;
pub mod push;
pub mod state;
mod t3_audit;
mod t3_history;
mod t3_routes;
pub mod update;

use axum::extract::Request;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use bottalks_core::config::AppPaths;
use bottalks_core::error::CoreError;
use extractors::ApiError;
use std::net::SocketAddr;
use tokio::net::TcpListener;

use crate::guest_server::build_guest_router;
use crate::owner_routes::build_owner_router;
use crate::state::AppState;

pub struct ServerOptions {
    pub paths: AppPaths,
    pub port: u16,
    pub start_guest_server: bool,
    pub enable_builtin_runners: bool,
    /// Only show that this version starts with this data: no schedules, no agents, no changes.
    pub trial: bool,
}

pub async fn run_server(opts: ServerOptions) -> anyhow::Result<()> {
    let owner_addr = SocketAddr::from(([127, 0, 0, 1], opts.port));
    let owner_listener = match TcpListener::bind(owner_addr).await {
        Ok(l) => l,
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
            tracing::info!(
                port = opts.port,
                "another BotTalkS server is already listening; exiting cleanly"
            );
            return Ok(());
        }
        Err(e) => return Err(e.into()),
    };
    let state = AppState::new(opts.paths, opts.port, opts.enable_builtin_runners)?;
    let _ = state
        .updater
        .start_guest_server
        .set(opts.start_guest_server);
    let mut owner_router = build_owner_router(state.clone());
    if opts.trial {
        owner_router = owner_router.layer(axum::middleware::from_fn(only_hello));
    } else {
        let _ = std::fs::remove_file(state.paths.home.join(crate::update::UPDATE_LOCK));
        state.fail_lost_turns().await;
        state.dispatch_pending_turns().await;
        state.spawn_background_tasks();
    }

    tracing::info!(
        port = opts.port,
        guest_port = state.guest_port,
        "BotTalkS Rust server listening on 127.0.0.1"
    );

    if opts.start_guest_server && !opts.trial {
        let guest_addr = SocketAddr::from(([127, 0, 0, 1], state.guest_port));
        match TcpListener::bind(guest_addr).await {
            Ok(guest_listener) => {
                let guest_router = build_guest_router(state.clone());
                tokio::spawn(async move {
                    if let Err(e) = axum::serve(guest_listener, guest_router).await {
                        tracing::error!(error = %e, "guest MCP server exited");
                    }
                });
            }
            Err(e) => {
                tracing::warn!(port = state.guest_port, error = %e, "guest server port unavailable");
            }
        }
    }

    axum::serve(owner_listener, owner_router)
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    Ok(())
}

async fn only_hello(request: Request, next: Next) -> Response {
    if request.uri().path() == "/api/hello" {
        return next.run(request).await;
    }
    ApiError(CoreError::with_status(
        503,
        "업데이트하는 중입니다. 잠시 후 다시 시도해 주세요.",
    ))
    .into_response()
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
    tracing::info!("shutting down BotTalkS Rust server");
}
