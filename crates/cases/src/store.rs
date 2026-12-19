use chrono::Utc;
use dx_contracts::{StageError, StageResult};
use serde::{Deserialize, Serialize};
use sqlx::any::{AnyPoolOptions, install_default_drivers};
use sqlx::{AnyPool, Row};

/// SQL dialect, from the database URL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    Sqlite,
    Postgres,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    Queued,
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

impl JobStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            JobStatus::Queued => "queued",
            JobStatus::Running => "running",
            JobStatus::Succeeded => "succeeded",
            JobStatus::Failed => "failed",
            JobStatus::Cancelled => "cancelled",
        }
    }
    pub fn parse(s: &str) -> Self {
        match s {
            "running" => JobStatus::Running,
            "succeeded" => JobStatus::Succeeded,
            "failed" => JobStatus::Failed,
            "cancelled" => JobStatus::Cancelled,
            _ => JobStatus::Queued,
        }
    }
    pub fn is_final(self) -> bool {
        matches!(
            self,
            JobStatus::Succeeded | JobStatus::Failed | JobStatus::Cancelled
        )
    }
}

/// A persisted job.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobRecord {
    pub id: String,
    pub tenant: String,
    pub kind: String,
    pub status: JobStatus,
    pub idempotency_key: Option<String>,
    /// Request as JSON (file content is stored separately, by hash).
    pub request: serde_json::Value,
    pub result: Option<serde_json::Value>,
    pub error: Option<String>,
    pub attempts: i64,
    pub created_at: String,
    pub updated_at: String,
}

const MIGRATIONS: &[&str] = &[
    "CREATE TABLE IF NOT EXISTS jobs (
        id TEXT PRIMARY KEY, tenant TEXT NOT NULL, kind TEXT NOT NULL, status TEXT NOT NULL,
        idempotency_key TEXT, request TEXT NOT NULL, result TEXT, error TEXT,
        attempts BIGINT NOT NULL DEFAULT 0, locked_by TEXT,
        created_at TEXT NOT NULL, updated_at TEXT NOT NULL)",
    "CREATE UNIQUE INDEX IF NOT EXISTS jobs_idem ON jobs (tenant, idempotency_key)",
    "CREATE INDEX IF NOT EXISTS jobs_queue ON jobs (status, created_at)",
    "CREATE TABLE IF NOT EXISTS blobs (hash TEXT PRIMARY KEY, data TEXT NOT NULL, created_at TEXT NOT NULL)",
    "CREATE TABLE IF NOT EXISTS cases (
        id TEXT PRIMARY KEY, tenant TEXT NOT NULL, workflow TEXT NOT NULL, result TEXT,
        created_at TEXT NOT NULL, updated_at TEXT NOT NULL)",
    "CREATE TABLE IF NOT EXISTS feedback (
        id TEXT PRIMARY KEY, tenant TEXT NOT NULL, document_id TEXT NOT NULL, kind TEXT NOT NULL,
        payload TEXT NOT NULL, created_at TEXT NOT NULL)",
];

/// Persistent storage over SQLite or PostgreSQL.
#[derive(Clone)]
pub struct Store {
    pool: AnyPool,
    dialect: Dialect,
}

fn db(e: sqlx::Error) -> StageError {
    StageError::Internal(format!("database: {e}"))
}

fn now() -> String {
    Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

impl Store {
    /// Connects and runs migrations. `sqlite://path?mode=rwc` or `postgres://...`.
    pub async fn connect(url: &str, max_connections: u32) -> StageResult<Self> {
        install_default_drivers();
        let dialect = if url.starts_with("postgres") {
            Dialect::Postgres
        } else {
            Dialect::Sqlite
        };
        let pool = AnyPoolOptions::new()
            .max_connections(if dialect == Dialect::Sqlite {
                1.max(max_connections.min(4))
            } else {
                max_connections
            })
            .connect(url)
            .await
            .map_err(db)?;
        if dialect == Dialect::Sqlite {
            sqlx::query("PRAGMA journal_mode=WAL")
                .execute(&pool)
                .await
                .map_err(db)?;
            sqlx::query("PRAGMA busy_timeout=5000")
                .execute(&pool)
                .await
                .map_err(db)?;
        }
        for m in MIGRATIONS {
            sqlx::query(m).execute(&pool).await.map_err(db)?;
        }
        Ok(Self { pool, dialect })
    }

    pub fn dialect(&self) -> Dialect {
        self.dialect
    }

    pub async fn ping(&self) -> bool {
        sqlx::query("SELECT 1").execute(&self.pool).await.is_ok()
    }

    /// Inserts a job, or returns the existing one with the same idempotency key.
    pub async fn create_job(
        &self,
        tenant: &str,
        kind: &str,
        idem: Option<&str>,
        request: &serde_json::Value,
    ) -> StageResult<(JobRecord, bool)> {
        if let Some(k) = idem {
            if let Some(j) = self.job_by_key(tenant, k).await? {
                return Ok((j, false));
            }
        }
        let id = uuid::Uuid::new_v4().to_string();
        let t = now();
        let r = sqlx::query(
            "INSERT INTO jobs (id, tenant, kind, status, idempotency_key, request, attempts, created_at, updated_at) VALUES ($1, $2, $3, 'queued', $4, $5, 0, $6, $6)",
        )
        .bind(&id)
        .bind(tenant)
        .bind(kind)
        .bind(idem)
        .bind(request.to_string())
        .bind(&t)
        .execute(&self.pool)
        .await;
        match r {
            Ok(_) => Ok((
                self.job(tenant, &id)
                    .await?
                    .ok_or_else(|| StageError::Internal("job vanished".into()))?,
                true,
            )),
            // A concurrent insert with the same key won the race.
            Err(_) if idem.is_some() => Ok((
                self.job_by_key(tenant, idem.unwrap_or_default())
                    .await?
                    .ok_or_else(|| StageError::Internal("job insert failed".into()))?,
                false,
            )),
            Err(e) => Err(db(e)),
        }
    }

    fn row(r: &sqlx::any::AnyRow) -> StageResult<JobRecord> {
        let get = |c: &str| -> StageResult<Option<String>> {
            r.try_get::<Option<String>, _>(c).map_err(db)
        };
        Ok(JobRecord {
            id: get("id")?.unwrap_or_default(),
            tenant: get("tenant")?.unwrap_or_default(),
            kind: get("kind")?.unwrap_or_default(),
            status: JobStatus::parse(&get("status")?.unwrap_or_default()),
            idempotency_key: get("idempotency_key")?,
            request: serde_json::from_str(&get("request")?.unwrap_or_default()).unwrap_or_default(),
            result: get("result")?.and_then(|s| serde_json::from_str(&s).ok()),
            error: get("error")?,
            attempts: r.try_get::<i64, _>("attempts").map_err(db)?,
            created_at: get("created_at")?.unwrap_or_default(),
            updated_at: get("updated_at")?.unwrap_or_default(),
        })
    }

    pub async fn job(&self, tenant: &str, id: &str) -> StageResult<Option<JobRecord>> {
        let r = sqlx::query("SELECT * FROM jobs WHERE id = $1 AND tenant = $2")
            .bind(id)
            .bind(tenant)
            .fetch_optional(&self.pool)
            .await
            .map_err(db)?;
        r.as_ref().map(Self::row).transpose()
    }

    async fn job_by_key(&self, tenant: &str, key: &str) -> StageResult<Option<JobRecord>> {
        let r = sqlx::query("SELECT * FROM jobs WHERE tenant = $1 AND idempotency_key = $2")
            .bind(tenant)
            .bind(key)
            .fetch_optional(&self.pool)
            .await
            .map_err(db)?;
        r.as_ref().map(Self::row).transpose()
    }

    /// Claims the oldest queued job for this worker. On PostgreSQL several
    /// nodes can claim concurrently (`FOR UPDATE SKIP LOCKED`).
    pub async fn claim(&self, worker: &str) -> StageResult<Option<JobRecord>> {
        let t = now();
        let sql = match self.dialect {
            Dialect::Postgres => {
                "UPDATE jobs SET status = 'running', locked_by = $1, attempts = attempts + 1, updated_at = $2
                 WHERE id = (SELECT id FROM jobs WHERE status = 'queued' ORDER BY created_at LIMIT 1 FOR UPDATE SKIP LOCKED)
                 RETURNING *"
            }
            Dialect::Sqlite => {
                "UPDATE jobs SET status = 'running', locked_by = $1, attempts = attempts + 1, updated_at = $2
                 WHERE id = (SELECT id FROM jobs WHERE status = 'queued' ORDER BY created_at LIMIT 1)
                 RETURNING *"
            }
        };
        let r = sqlx::query(sql)
            .bind(worker)
            .bind(&t)
            .fetch_optional(&self.pool)
            .await
            .map_err(db)?;
        r.as_ref().map(Self::row).transpose()
    }

    pub async fn finish(
        &self,
        id: &str,
        status: JobStatus,
        result: Option<&serde_json::Value>,
        error: Option<&str>,
    ) -> StageResult<()> {
        sqlx::query("UPDATE jobs SET status = $1, result = $2, error = $3, locked_by = NULL, updated_at = $4 WHERE id = $5")
            .bind(status.as_str())
            .bind(result.map(|r| r.to_string()))
            .bind(error)
            .bind(now())
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(db)?;
        Ok(())
    }

    /// Marks a queued or running job cancelled. Returns false if it had ended.
    pub async fn cancel(&self, tenant: &str, id: &str) -> StageResult<bool> {
        let r = sqlx::query("UPDATE jobs SET status = 'cancelled', updated_at = $1 WHERE id = $2 AND tenant = $3 AND status IN ('queued', 'running')")
            .bind(now())
            .bind(id)
            .bind(tenant)
            .execute(&self.pool)
            .await
            .map_err(db)?;
        Ok(r.rows_affected() > 0)
    }

    /// Puts jobs left running by a crashed node back in the queue.
    pub async fn requeue_stale(
        &self,
        older_than_rfc3339: &str,
        max_attempts: i64,
    ) -> StageResult<u64> {
        let r = sqlx::query("UPDATE jobs SET status = CASE WHEN attempts >= $1 THEN 'failed' ELSE 'queued' END, locked_by = NULL WHERE status = 'running' AND updated_at < $2")
            .bind(max_attempts)
            .bind(older_than_rfc3339)
            .execute(&self.pool)
            .await
            .map_err(db)?;
        Ok(r.rows_affected())
    }

    pub async fn queue_depth(&self) -> StageResult<i64> {
        let r = sqlx::query("SELECT COUNT(*) AS n FROM jobs WHERE status = 'queued'")
            .fetch_one(&self.pool)
            .await
            .map_err(db)?;
        r.try_get::<i64, _>("n").map_err(db)
    }

    /// Stores uploaded bytes (base64) by content hash, for queued jobs.
    pub async fn put_blob(&self, hash: &str, data_b64: &str) -> StageResult<()> {
        let sql = match self.dialect {
            Dialect::Postgres => {
                "INSERT INTO blobs (hash, data, created_at) VALUES ($1, $2, $3) ON CONFLICT (hash) DO NOTHING"
            }
            Dialect::Sqlite => {
                "INSERT OR IGNORE INTO blobs (hash, data, created_at) VALUES ($1, $2, $3)"
            }
        };
        sqlx::query(sql)
            .bind(hash)
            .bind(data_b64)
            .bind(now())
            .execute(&self.pool)
            .await
            .map_err(db)?;
        Ok(())
    }

    pub async fn blob(&self, hash: &str) -> StageResult<Option<String>> {
        let r = sqlx::query("SELECT data FROM blobs WHERE hash = $1")
            .bind(hash)
            .fetch_optional(&self.pool)
            .await
            .map_err(db)?;
        r.map(|r| r.try_get::<String, _>("data").map_err(db))
            .transpose()
    }

    pub async fn save_case(
        &self,
        tenant: &str,
        id: &str,
        workflow: &str,
        result: Option<&serde_json::Value>,
    ) -> StageResult<()> {
        let t = now();
        let sql = match self.dialect {
            Dialect::Postgres => {
                "INSERT INTO cases (id, tenant, workflow, result, created_at, updated_at) VALUES ($1, $2, $3, $4, $5, $5)
                 ON CONFLICT (id) DO UPDATE SET result = EXCLUDED.result, updated_at = EXCLUDED.updated_at"
            }
            Dialect::Sqlite => {
                "INSERT INTO cases (id, tenant, workflow, result, created_at, updated_at) VALUES ($1, $2, $3, $4, $5, $5)
                 ON CONFLICT (id) DO UPDATE SET result = excluded.result, updated_at = excluded.updated_at"
            }
        };
        sqlx::query(sql)
            .bind(id)
            .bind(tenant)
            .bind(workflow)
            .bind(result.map(|r| r.to_string()))
            .bind(&t)
            .execute(&self.pool)
            .await
            .map_err(db)?;
        Ok(())
    }

    pub async fn case(
        &self,
        tenant: &str,
        id: &str,
    ) -> StageResult<Option<(String, Option<serde_json::Value>)>> {
        let r = sqlx::query("SELECT workflow, result FROM cases WHERE id = $1 AND tenant = $2")
            .bind(id)
            .bind(tenant)
            .fetch_optional(&self.pool)
            .await
            .map_err(db)?;
        r.map(|r| {
            let wf: String = r.try_get("workflow").map_err(db)?;
            let res: Option<String> = r.try_get("result").map_err(db)?;
            Ok((wf, res.and_then(|s| serde_json::from_str(&s).ok())))
        })
        .transpose()
    }

    pub async fn add_feedback(
        &self,
        tenant: &str,
        document_id: &str,
        kind: &str,
        payload: &serde_json::Value,
    ) -> StageResult<String> {
        let id = uuid::Uuid::new_v4().to_string();
        sqlx::query("INSERT INTO feedback (id, tenant, document_id, kind, payload, created_at) VALUES ($1, $2, $3, $4, $5, $6)")
            .bind(&id)
            .bind(tenant)
            .bind(document_id)
            .bind(kind)
            .bind(payload.to_string())
            .bind(now())
            .execute(&self.pool)
            .await
            .map_err(db)?;
        Ok(id)
    }
}
