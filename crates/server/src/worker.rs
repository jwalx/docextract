use crate::state::{AppState, Job, JobKind, JobReply};
use base64::Engine as _;
use dx_cases::JobStatus;
use dx_contracts::{StageCtx, StageError};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn to_reply(r: Result<serde_json::Value, StageError>) -> JobReply {
    r.map_err(|e| {
        let api: crate::error::ApiError = e.into();
        (api.status.as_u16(), api.code.to_string(), api.message)
    })
}

/// Runs one job on the engine.
pub async fn run_job(state: &AppState, job: &Job) -> JobReply {
    let ctx = StageCtx {
        request_id: job.id.clone(),
        cancel: job.cancel.clone(),
        deadline: None,
    };
    let e = &state.engine;
    let bytes = job.bytes.clone();
    let name = job.file_name.as_deref();
    let r = match &job.kind {
        JobKind::Extract { request } => e
            .extract(bytes, name, request, &ctx)
            .await
            .map(|x| serde_json::to_value(x).unwrap_or_default()),
        JobKind::Classify { mode } => e
            .classify(bytes, name, mode.unwrap_or(e.cfg.mode), &ctx)
            .await
            .map(|(c, _, _)| serde_json::to_value(c).unwrap_or_default()),
        JobKind::Process { mode } => e
            .process(bytes, name, *mode, &ctx)
            .await
            .map(|x| serde_json::to_value(x).unwrap_or_default()),
    };
    to_reply(r)
}

/// A worker: takes jobs from the fair queue until it closes.
pub async fn worker_loop(state: Arc<AppState>, n: usize) {
    while let Some(mut job) = state.queue.pop().await {
        metrics::gauge!("dx_queue_pages").set(state.queue.queued_pages() as f64);
        if job.cancel.is_cancelled() {
            if let Some(tx) = job.reply.take() {
                let _ = tx.send(Err((409, "cancelled".into(), "cancelled".into())));
            }
            continue;
        }
        state
            .running
            .lock()
            .insert(job.id.clone(), job.cancel.clone());
        let started = Instant::now();
        tracing::info!(worker = n, job = %job.id, kind = job.kind.name(), tenant = %job.tenant, "job started");
        let reply = run_job(&state, &job).await;
        let secs = started.elapsed().as_secs_f64();
        state.running.lock().remove(&job.id);
        let status = if reply.is_ok() { "ok" } else { "error" };
        metrics::counter!("dx_jobs_total", "kind" => job.kind.name(), "status" => status)
            .increment(1);
        metrics::histogram!("dx_job_seconds", "kind" => job.kind.name()).record(secs);
        tracing::info!(worker = n, job = %job.id, status, seconds = secs, "job finished");
        if job.persisted {
            let (st, res, err) = match &reply {
                Ok(v) => (JobStatus::Succeeded, Some(v.clone()), None),
                Err((409, _, _)) => (JobStatus::Cancelled, None, Some("cancelled".to_string())),
                Err((_, code, msg)) => (JobStatus::Failed, None, Some(format!("{code}: {msg}"))),
            };
            if let Err(e) = state
                .store
                .finish(&job.id, st, res.as_ref(), err.as_deref())
                .await
            {
                tracing::error!(job = %job.id, "could not record result: {e}");
            }
        }
        if let Some(tx) = job.reply.take() {
            let _ = tx.send(reply);
        }
    }
}

/// Moves queued asynchronous jobs from the shared store into this node's
/// fair queue. With PostgreSQL several nodes share one store and each claims
/// jobs with `FOR UPDATE SKIP LOCKED`.
pub async fn store_poller(state: Arc<AppState>) {
    loop {
        tokio::time::sleep(Duration::from_millis(500)).await;
        if state.queue.queued_pages() >= state.cfg.queue_pages / 2 {
            continue;
        }
        match state.store.claim(&state.cfg.node_id).await {
            Ok(Some(rec)) => {
                let hash = rec.request["file_hash"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
                let bytes = match state.store.blob(&hash).await {
                    Ok(Some(b64)) => base64::engine::general_purpose::STANDARD
                        .decode(b64)
                        .unwrap_or_default(),
                    _ => Vec::new(),
                };
                let kind: Option<JobKind> = serde_json::from_value(rec.request["job"].clone()).ok();
                let (Some(kind), false) = (kind, bytes.is_empty()) else {
                    let _ = state
                        .store
                        .finish(&rec.id, JobStatus::Failed, None, Some("job input missing"))
                        .await;
                    continue;
                };
                let pages = rec.request["pages"].as_u64().unwrap_or(1) as u32;
                let job = Job {
                    id: rec.id.clone(),
                    tenant: rec.tenant.clone(),
                    kind,
                    bytes,
                    file_name: rec.request["file_name"].as_str().map(str::to_string),
                    cancel: Default::default(),
                    reply: None,
                    persisted: true,
                };
                if state.queue.push(&rec.tenant, job, pages).is_err() {
                    // Put it back for another node or a later turn.
                    let _ = state
                        .store
                        .finish(&rec.id, JobStatus::Queued, None, None)
                        .await;
                }
            }
            Ok(None) => {}
            Err(e) => tracing::warn!("job store poll failed: {e}"),
        }
    }
}

/// Re-queues jobs left running by a node that stopped.
pub async fn janitor(state: Arc<AppState>) {
    loop {
        let cutoff = (chrono::Utc::now()
            - chrono::Duration::seconds(state.engine.cfg.document_timeout_secs as i64 + 300))
        .to_rfc3339();
        match state.store.requeue_stale(&cutoff, 3).await {
            Ok(n) if n > 0 => tracing::warn!(jobs = n, "re-queued stale jobs"),
            Err(e) => tracing::warn!("janitor failed: {e}"),
            _ => {}
        }
        tokio::time::sleep(Duration::from_secs(60)).await;
    }
}
