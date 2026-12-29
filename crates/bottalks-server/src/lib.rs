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

use bottalks_core::config::AppPaths;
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
    let _bg_handles = state.spawn_background_tasks();
    let owner_router = build_owner_router(state.clone());

    tracing::info!(
        port = opts.port,
        guest_port = state.guest_port,
        "BotTalkS Rust server listening on 127.0.0.1"
    );

    if opts.start_guest_server {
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
