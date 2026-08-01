//! The unified backend binary — the only binary target in the workspace.
//!
//! `main` does three things and nothing else: assemble state **once**, build the
//! **one** router from it, and serve. That ordering is the whole of Requirement
//! 1.15 — there is no code path that reassembles state, and no handler is given
//! the means to (the Legacy lazy-rebuild fallback is accepted deviation D8).

use std::{error::Error, net::SocketAddr, sync::Arc};

use finops_db::{PersistenceError, build_registry};
use finops_ledger::InProcessLedger;
use finops_server::{
    app::{AppState, build_router},
    realtime::RealtimeHub,
    vault::select_object_store,
};
use tokio::net::TcpListener;

/// Variable naming the socket address to bind.
const BIND_ADDRESS_ENV: &str = "FINOPS_SERVER_BIND_ADDRESS";

/// Address bound when [`BIND_ADDRESS_ENV`] is absent.
const DEFAULT_BIND_ADDRESS: &str = "0.0.0.0:8000";

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    // Assembled exactly once, before the listener exists, so no request can
    // observe a half-built state.
    let state = assemble_state().await?;
    let router = build_router(state);

    let address: SocketAddr = std::env::var(BIND_ADDRESS_ENV)
        .unwrap_or_else(|_| DEFAULT_BIND_ADDRESS.to_string())
        .parse()?;
    let listener = TcpListener::bind(address).await?;

    eprintln!("finops-server listening on {}", listener.local_addr()?);
    axum::serve(listener, router).await?;

    Ok(())
}

/// Assembles application state, resolving each component exactly once.
///
/// The two configuration failure modes are treated differently, deliberately:
///
/// - **Absent database configuration degrades.** `PersistenceError::Config`
///   means a `{prefix}_HOST|PORT|DB|USER|PASSWORD` variable was missing or
///   empty, and Requirement 1.13 obliges the process to start anyway with an
///   absent registry so that operations touching no database stay serviceable.
///   Any *other* persistence error — a rejected credential, an unreachable host
///   — is a configured database that does not work, which is a different
///   situation from an unconfigured one and is reported as a startup failure
///   rather than silently degraded into one.
/// - **A bad vault provider aborts.** Requirement 10.15: an unrecognised
///   `DOCUMENT_STORE_PROVIDER` is a fail-fast configuration error with no
///   fallback to the stub or to any other provider.
async fn assemble_state() -> Result<AppState, Box<dyn Error>> {
    let registry = match build_registry().await {
        Ok(registry) => Some(Arc::new(registry)),
        Err(PersistenceError::Config(variable)) => {
            eprintln!(
                "finops-server: {variable} is missing or empty; \
                 starting without a database registry"
            );
            None
        }
        Err(error) => return Err(error.into()),
    };

    let vault = select_object_store()?;
    eprintln!(
        "finops-server: document vault provider {}",
        vault.provider()
    );

    // The copilot engine is left absent here: its flows, record store, and
    // command gate land in phase 5, and wiring an engine that cannot answer
    // anything would only hide that.
    Ok(AppState::new(
        Arc::new(InProcessLedger::new()),
        Arc::new(RealtimeHub::new()),
        vault,
    )
    .with_registry(registry)
    .with_copilot(None))
}
