use crate::error::ApiError;
use crate::state::{AppState, Job, JobKind};
use axum::extract::{DefaultBodyLimit, Multipart, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine as _;
use dx_contracts::*;
use dx_orchestrator::{ExtractRequest, ProcessResult, PushError};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::sync::oneshot;

type S = State<Arc<AppState>>;

pub fn router(state: Arc<AppState>) -> Router {
    let limit = state.engine.cfg.max_bytes + 1024 * 1024;
    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/readyz", get(readyz))
        .route("/metrics", get(metrics))
        .route("/v1/info", get(info))
        .route("/v1/catalog", get(catalog))
        .route("/v1/workflows", get(workflows))
        .route("/v1/extract", post(extract))
        .route("/v1/classify", post(classify))
        .route("/v1/process", post(process))
        .route("/v1/jobs/{id}", get(job).delete(cancel_job))
        .route("/v1/cases", post(create_case))
        .route("/v1/cases/{id}", get(get_case))
        .route("/v1/cases/{id}/documents", post(add_case_document))
        .route("/v1/feedback", post(feedback))
        .layer(DefaultBodyLimit::max(limit))
        .with_state(state)
}

async fn readyz(State(s): S) -> Response {
    let db = s.store.ping().await;
    let llm = s.engine.models.extractor.model_name().to_string();
    let ok = db;
    let body = json!({"database": db, "llm": llm, "queued_pages": s.queue.queued_pages()});
    (
        if ok {
            StatusCode::OK
        } else {
            StatusCode::SERVICE_UNAVAILABLE
        },
        Json(body),
    )
        .into_response()
}

async fn metrics(State(s): S) -> Response {
    match &s.metrics {
        Some(h) => h.render().into_response(),
        None => (StatusCode::NOT_FOUND, "metrics disabled").into_response(),
    }
}

async fn info(State(s): S, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    s.auth.tenant(&headers)?;
    Ok(Json(
        json!({"version": s.engine.version(), "models": s.report, "mode": s.engine.cfg.mode, "workers": s.cfg.workers}),
    ))
}

async fn catalog(State(s): S, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    s.auth.tenant(&headers)?;
    let types: Vec<Value> = s
        .engine
        .models
        .classifier
        .as_ref()
        .map(|c| c.catalog().types.iter().map(|t| json!({"id": t.id, "name": t.name, "family": t.family, "description": t.description})).collect())
        .unwrap_or_default();
    Ok(Json(json!({"types": types})))
}

async fn workflows(State(s): S, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    s.auth.tenant(&headers)?;
    let w: Vec<Value> = s
        .workflows
        .values()
        .map(|w| json!({"id": w.id, "name": w.name, "slots": w.documents}))
        .collect();
    Ok(Json(json!({"workflows": w})))
}

/// Fields of a multipart upload.
#[derive(Default)]
struct Upload {
    bytes: Vec<u8>,
    file_name: Option<String>,
    type_id: Option<String>,
    schema: Option<Value>,
    mode: Option<Mode>,
    pages: Vec<u32>,
    is_async: bool,
    slot: Option<String>,
}

async fn read_upload(mut mp: Multipart) -> Result<Upload, ApiError> {
    let mut u = Upload::default();
    while let Some(f) = mp
        .next_field()
        .await
        .map_err(|e| ApiError::bad_request(format!("multipart: {e}")))?
    {
        let name = f.name().unwrap_or_default().to_string();
        match name.as_str() {
            "file" => {
                u.file_name = f.file_name().map(str::to_string);
                u.bytes = f
                    .bytes()
                    .await
                    .map_err(|e| ApiError::bad_request(format!("file: {e}")))?
                    .to_vec();
            }
            other => {
                let t = f
                    .text()
                    .await
                    .map_err(|e| ApiError::bad_request(format!("{other}: {e}")))?;
                match other {
                    "type" | "type_id" => {
                        u.type_id = Some(t.trim().to_string()).filter(|s| !s.is_empty())
                    }
                    "schema" => {
                        u.schema = Some(serde_json::from_str(&t).map_err(|e| {
                            ApiError::bad_request(format!("schema is not JSON: {e}"))
                        })?)
                    }
                    "mode" => u.mode = Some(parse_mode(&t)?),
                    "pages" => {
                        u.pages = t
                            .split(',')
                            .filter(|x| !x.trim().is_empty())
                            .map(|x| {
                                x.trim()
                                    .parse()
                                    .map_err(|_| ApiError::bad_request("pages: use 1,2,3"))
                            })
                            .collect::<Result<_, _>>()?
                    }
                    "async" => u.is_async = matches!(t.trim(), "true" | "1" | "yes"),
                    "slot" => u.slot = Some(t.trim().to_string()).filter(|s| !s.is_empty()),
                    _ => {}
                }
            }
        }
    }
    if u.bytes.is_empty() {
        return Err(ApiError::bad_request("send the document in a `file` field"));
    }
    Ok(u)
}

fn parse_mode(t: &str) -> Result<Mode, ApiError> {
    match t.trim() {
        "accurate" | "" => Ok(Mode::Accurate),
        "quick" => Ok(Mode::Quick),
        other => Err(ApiError::bad_request(format!(
            "mode must be accurate or quick, not {other}"
        ))),
    }
}

/// Counts pages cheaply so the queue can bound work in pages.
fn page_count(s: &AppState, bytes: &[u8], name: Option<&str>) -> Result<u32, ApiError> {
    let (_, src) = s.engine.open(bytes.to_vec(), name)?;
    Ok(src.page_count())
}

/// Runs a job: synchronously (wait for the answer) or asynchronously (202 + job id).
async fn submit(
    s: &Arc<AppState>,
    headers: &HeaderMap,
    kind: JobKind,
    u: Upload,
) -> Result<Response, ApiError> {
    let tenant = s.auth.tenant(headers)?;
    let pages = page_count(s, &u.bytes, u.file_name.as_deref())?;
    let idem = headers
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    if u.is_async {
        let hash = content_hash(&u.bytes);
        s.store
            .put_blob(
                &hash,
                &base64::engine::general_purpose::STANDARD.encode(&u.bytes),
            )
            .await?;
        let req = json!({"job": kind, "file_hash": hash, "file_name": u.file_name, "pages": pages});
        let (rec, created) = s
            .store
            .create_job(&tenant, kind.name(), idem.as_deref(), &req)
            .await?;
        let code = if created {
            StatusCode::ACCEPTED
        } else {
            StatusCode::OK
        };
        return Ok((code, Json(json!({"job_id": rec.id, "status": rec.status}))).into_response());
    }
    let (tx, rx) = oneshot::channel();
    let id = uuid::Uuid::new_v4().to_string();
    let cancel = tokio_util::sync::CancellationToken::new();
    let job = Job {
        id: id.clone(),
        tenant: tenant.clone(),
        kind,
        bytes: u.bytes,
        file_name: u.file_name,
        cancel: cancel.clone(),
        reply: Some(tx),
        persisted: false,
    };
    match s.queue.push(&tenant, job, pages) {
        Ok(()) => {}
        Err(PushError::Full { queued_pages }) => return Err(ApiError::busy(queued_pages)),
        Err(PushError::Closed) => {
            return Err(ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "shutting_down",
                "the server is shutting down",
            ));
        }
    }
    // If the client goes away, the guard cancels the job.
    let _guard = cancel.drop_guard();
    match rx.await {
        Ok(Ok(v)) => {
            let mut r = Json(v).into_response();
            r.headers_mut()
                .insert("x-request-id", id.parse().expect("uuid header"));
            Ok(r)
        }
        Ok(Err((status, code, message))) => Err(ApiError {
            status: StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            code: static_code(&code),
            message,
            retry_after: None,
        }),
        Err(_) => Err(ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "the worker stopped",
        )),
    }
}

fn static_code(c: &str) -> &'static str {
    match c {
        "invalid_input" => "invalid_input",
        "model_unavailable" => "model_unavailable",
        "timeout" => "timeout",
        "invalid_output" => "invalid_output",
        "cancelled" => "cancelled",
        "unsupported" => "unsupported",
        _ => "internal",
    }
}

async fn extract(State(s): S, headers: HeaderMap, mp: Multipart) -> Result<Response, ApiError> {
    let u = read_upload(mp).await?;
    if u.type_id.is_none() && u.schema.is_none() {
        return Err(ApiError::bad_request(
            "give `type` (a catalog type id) or `schema` (a JSON Schema)",
        ));
    }
    let request = ExtractRequest {
        type_id: u.type_id.clone(),
        schema: u.schema.clone(),
        mode: u.mode,
        pages: u.pages.clone(),
    };
    submit(&s, &headers, JobKind::Extract { request }, u).await
}

async fn classify(State(s): S, headers: HeaderMap, mp: Multipart) -> Result<Response, ApiError> {
    let u = read_upload(mp).await?;
    let mode = u.mode;
    submit(&s, &headers, JobKind::Classify { mode }, u).await
}

async fn process(State(s): S, headers: HeaderMap, mp: Multipart) -> Result<Response, ApiError> {
    let u = read_upload(mp).await?;
    let mode = u.mode;
    submit(&s, &headers, JobKind::Process { mode }, u).await
}

async fn job(
    State(s): S,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let tenant = s.auth.tenant(&headers)?;
    let j = s
        .store
        .job(&tenant, &id)
        .await?
        .ok_or_else(|| ApiError::not_found("no such job"))?;
    Ok(Json(
        json!({"job_id": j.id, "kind": j.kind, "status": j.status, "result": j.result, "error": j.error, "created_at": j.created_at, "updated_at": j.updated_at}),
    ))
}

async fn cancel_job(
    State(s): S,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let tenant = s.auth.tenant(&headers)?;
    let changed = s.store.cancel(&tenant, &id).await?;
    if let Some(t) = s.running.lock().get(&id) {
        t.cancel();
    }
    Ok(Json(json!({"job_id": id, "cancelled": changed})))
}

#[derive(Deserialize)]
struct NewCase {
    workflow: String,
    #[serde(default)]
    case_date: Option<String>,
    #[serde(default)]
    case_id: Option<String>,
}

async fn create_case(
    State(s): S,
    headers: HeaderMap,
    Json(b): Json<NewCase>,
) -> Result<Response, ApiError> {
    let tenant = s.auth.tenant(&headers)?;
    if !s.workflows.contains_key(&b.workflow) {
        return Err(ApiError::bad_request(format!(
            "unknown workflow {}; see GET /v1/workflows",
            b.workflow
        )));
    }
    let id = b
        .case_id
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let state = json!({"case_date": b.case_date, "documents": []});
    s.store
        .save_case(&tenant, &id, &b.workflow, Some(&state))
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(json!({"case_id": id, "workflow": b.workflow})),
    )
        .into_response())
}

async fn load_case(
    s: &AppState,
    tenant: &str,
    id: &str,
) -> Result<(String, Option<String>, Vec<CaseDocument>), ApiError> {
    let (wf, st) = s
        .store
        .case(tenant, id)
        .await?
        .ok_or_else(|| ApiError::not_found("no such case"))?;
    let st = st.unwrap_or_default();
    let docs: Vec<CaseDocument> =
        serde_json::from_value(st["documents"].clone()).unwrap_or_default();
    Ok((wf, st["case_date"].as_str().map(str::to_string), docs))
}

fn assemble(
    s: &AppState,
    id: &str,
    wf: &str,
    date: Option<&str>,
    docs: Vec<CaseDocument>,
) -> Result<CaseResult, ApiError> {
    let w = s.workflows.get(wf).ok_or_else(|| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            format!("workflow {wf} is no longer loaded"),
        )
    })?;
    Ok(dx_cases::assemble(id, w, date, docs))
}

async fn get_case(
    State(s): S,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<CaseResult>, ApiError> {
    let tenant = s.auth.tenant(&headers)?;
    let (wf, date, docs) = load_case(&s, &tenant, &id).await?;
    Ok(Json(assemble(&s, &id, &wf, date.as_deref(), docs)?))
}

#[derive(Deserialize)]
struct CaseQuery {
    #[serde(default)]
    full: bool,
}

/// Adds a file to a case: it is split, classified and extracted (each
/// document found becomes a case document), then the case is re-checked.
async fn add_case_document(
    State(s): S,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(q): Query<CaseQuery>,
    mp: Multipart,
) -> Result<Json<Value>, ApiError> {
    let tenant = s.auth.tenant(&headers)?;
    let mut u = read_upload(mp).await?;
    u.is_async = false;
    load_case(&s, &tenant, &id).await?;
    let slot = u.slot.clone();
    let name = u.file_name.clone().unwrap_or_else(|| "document".into());
    let hash = content_hash(&u.bytes);
    let mode = u.mode;
    let resp = submit(&s, &headers, JobKind::Process { mode }, u).await?;
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal", e.to_string()))?;
    let pr: ProcessResult = serde_json::from_slice(&body)
        .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal", e.to_string()))?;
    let stem = name
        .rsplit_once('.')
        .map(|(a, _)| a.to_string())
        .unwrap_or(name.clone());
    let lock = s.case_lock(&id);
    let _g = lock.lock().await;
    let (wf, date, mut docs) = load_case(&s, &tenant, &id).await?;
    let n = pr.segments.len();
    for (i, seg) in pr.segments.into_iter().enumerate() {
        let doc_id = if n == 1 {
            stem.clone()
        } else {
            format!("{stem}#{}", i + 1)
        };
        docs.retain(|d| d.id != doc_id);
        docs.push(CaseDocument {
            id: doc_id,
            file_name: name.clone(),
            file_hash: hash.clone(),
            segment: Segment {
                pages: seg.pages.clone(),
                classification: Some(seg.classification.clone()),
            },
            slot: if n == 1 { slot.clone() } else { None },
            result: Some(seg.result),
        });
    }
    let state = json!({"case_date": date, "documents": docs});
    s.store.save_case(&tenant, &id, &wf, Some(&state)).await?;
    let result = assemble(&s, &id, &wf, date.as_deref(), docs)?;
    let mut out = serde_json::to_value(&result).unwrap_or_default();
    if !q.full {
        out.as_object_mut().map(|o| o.remove("documents"));
    }
    Ok(Json(out))
}

#[derive(Deserialize)]
struct Feedback {
    document_id: String,
    kind: String,
    #[serde(default)]
    payload: Value,
}

/// Records a correction (a wrong type or value). Corrections are kept for
/// review, calibration and new catalog examples.
async fn feedback(
    State(s): S,
    headers: HeaderMap,
    Json(f): Json<Feedback>,
) -> Result<Response, ApiError> {
    let tenant = s.auth.tenant(&headers)?;
    let id = s
        .store
        .add_feedback(&tenant, &f.document_id, &f.kind, &f.payload)
        .await?;
    Ok((StatusCode::CREATED, Json(json!({"feedback_id": id}))).into_response())
}
