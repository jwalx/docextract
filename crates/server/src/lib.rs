//! The DocExtract HTTP API.
//!
//! Handlers only validate and enqueue: documents run on a fixed pool of
//! workers that take jobs from a bounded, per-tenant round-robin queue, so
//! many concurrent requests share the CPU and model slots fairly and an
//! overloaded server answers 429 instead of slowing everyone down.
//! Asynchronous jobs are stored (SQLite or PostgreSQL) and survive restarts;
//! with PostgreSQL several nodes share one queue.

pub mod auth;
pub mod error;
pub mod routes;
pub mod state;
pub mod worker;

pub use state::{AppState, ServerConfig};

use dx_cases::Store;
use dx_crossdoc::Workflow;
use dx_orchestrator::{BuildReport, Engine, FairQueue};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Loads every `*.yaml` workflow in a directory.
pub fn load_workflows(dir: &std::path::Path) -> Result<BTreeMap<String, Workflow>, String> {
    let mut out = BTreeMap::new();
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Ok(out);
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.extension()
            .and_then(|x| x.to_str())
            .is_some_and(|x| x == "yaml" || x == "yml")
        {
            let w = Workflow::load(&p).map_err(|e| e.to_string())?;
            out.insert(w.id.clone(), w);
        }
    }
    Ok(out)
}

/// Builds the shared state and starts workers, the store poller and the janitor.
pub async fn start(
    engine: Engine,
    report: BuildReport,
    cfg: ServerConfig,
    metrics: Option<metrics_exporter_prometheus::PrometheusHandle>,
) -> Result<Arc<AppState>, String> {
    let store = Store::connect(&cfg.database_url, 8)
        .await
        .map_err(|e| e.to_string())?;
    let workflows = load_workflows(&engine.cfg.workflows_dir)?;
    let auth = auth::Auth::from_spec(&cfg.api_keys, cfg.requests_per_minute);
    if !auth.enabled() {
        tracing::warn!("no API keys configured: authentication is OFF (set DX_API_KEYS)");
    }
    let state = Arc::new(AppState {
        engine: Arc::new(engine),
        report,
        store,
        auth,
        queue: FairQueue::new(cfg.queue_pages),
        running: Default::default(),
        workflows,
        case_locks: Default::default(),
        metrics,
        cfg: cfg.clone(),
    });
    for n in 0..cfg.workers.max(1) {
        tokio::spawn(worker::worker_loop(state.clone(), n));
    }
    tokio::spawn(worker::store_poller(state.clone()));
    tokio::spawn(worker::janitor(state.clone()));
    Ok(state)
}

/// Serves until Ctrl-C or SIGTERM, then stops taking work and lets running
/// jobs finish.
pub async fn serve(state: Arc<AppState>) -> std::io::Result<()> {
    use tower_http::trace::TraceLayer;
    let app = routes::router(state.clone()).layer(TraceLayer::new_for_http());
    let listener = tokio::net::TcpListener::bind(&state.cfg.bind).await?;
    tracing::info!(addr = %state.cfg.bind, "listening");
    let q = state.queue.clone();
    axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            let ctrl_c = tokio::signal::ctrl_c();
            #[cfg(unix)]
            let term = async {
                if let Ok(mut s) =
                    tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                {
                    s.recv().await;
                }
            };
            #[cfg(not(unix))]
            let term = std::future::pending::<()>();
            tokio::select! { _ = ctrl_c => {}, _ = term => {} }
            tracing::info!("shutting down");
            q.close();
        })
        .await
}

#[cfg(test)]
mod tests;
