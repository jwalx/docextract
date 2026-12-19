use crate::auth::Auth;
use dx_cases::Store;
use dx_crossdoc::Workflow;
use dx_orchestrator::{BuildReport, Engine, ExtractRequest, FairQueue};
use metrics_exporter_prometheus::PrometheusHandle;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

/// What a job does.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum JobKind {
    Extract { request: ExtractRequest },
    Classify { mode: Option<dx_contracts::Mode> },
    Process { mode: Option<dx_contracts::Mode> },
}

impl JobKind {
    pub fn name(&self) -> &'static str {
        match self {
            JobKind::Extract { .. } => "extract",
            JobKind::Classify { .. } => "classify",
            JobKind::Process { .. } => "process",
        }
    }
}

pub type JobReply = Result<serde_json::Value, (u16, String, String)>;

/// A unit of work in the queue.
pub struct Job {
    pub id: String,
    pub tenant: String,
    pub kind: JobKind,
    pub bytes: Vec<u8>,
    pub file_name: Option<String>,
    pub cancel: CancellationToken,
    /// Set for requests waiting on the answer.
    pub reply: Option<oneshot::Sender<JobReply>>,
    /// Set for jobs recorded in the store (asynchronous).
    pub persisted: bool,
}

/// Server settings beyond the engine's.
#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub bind: String,
    pub database_url: String,
    pub api_keys: String,
    pub requests_per_minute: u32,
    /// Concurrent documents in flight. Pages within a document run in order.
    pub workers: usize,
    /// Pages allowed to wait before new work gets 429.
    pub queue_pages: u32,
    pub node_id: String,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            bind: "0.0.0.0:8000".into(),
            database_url: "sqlite://docextract.db?mode=rwc".into(),
            api_keys: String::new(),
            requests_per_minute: 600,
            workers: 4,
            queue_pages: 1000,
            node_id: format!("node-{}", uuid::Uuid::new_v4().simple()),
        }
    }
}

pub struct AppState {
    pub engine: Arc<Engine>,
    pub report: BuildReport,
    pub store: Store,
    pub auth: Auth,
    pub queue: Arc<FairQueue<Job>>,
    pub running: Mutex<HashMap<String, CancellationToken>>,
    pub workflows: BTreeMap<String, Workflow>,
    pub case_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    pub metrics: Option<PrometheusHandle>,
    pub cfg: ServerConfig,
}

impl AppState {
    pub fn case_lock(&self, id: &str) -> Arc<tokio::sync::Mutex<()>> {
        self.case_locks
            .lock()
            .entry(id.to_string())
            .or_default()
            .clone()
    }
}
