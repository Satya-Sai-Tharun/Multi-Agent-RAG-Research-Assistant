//! Claims jobs one at a time. Run more `rag worker` processes for more throughput.

use std::{path::PathBuf, time::Duration};

use anyhow::{Context, Result};
use uuid::Uuid;

use super::{Failure, chunk, extract, extract::Kind, fetch};
use crate::{
    config::WorkerConfig,
    db::{Db, Job, NewChunk, SystemDb},
    error::AppError,
    providers::{
        files::Files,
        models::{ModelError, Models},
    },
};

const MAX_ATTEMPTS: i32 = 5;
const IDLE_WAIT: Duration = Duration::from_secs(1);
/// A third of the lease, so that one failed renewal does not lose the job.
const RENEW_EVERY: Duration = Duration::from_secs(20);

struct Worker {
    db: Db,
    system: SystemDb,
    files: Files,
    models: Models,
    allowed_hosts: Vec<String>,
    program: PathBuf,
}

pub async fn run(config: WorkerConfig) -> Result<()> {
    let worker = Worker {
        db: Db::connect(config.app_db).await?,
        system: SystemDb::connect(config.system_db).await?,
        files: Files::open(config.data_dir).await?,
        models: Models::new(config.models)?,
        allowed_hosts: config.allowed_hosts,
        program: std::env::current_exe().context("cannot find the rag program itself")?,
    };
    tracing::info!("worker started");
    tokio::select! {
        () = worker.work() => Ok(()),
        // An unfinished job is claimed again once its lease runs out.
        stopped = tokio::signal::ctrl_c() => stopped.context("cannot listen for ctrl-c"),
    }
}

impl Worker {
    async fn work(&self) {
        loop {
            match self.system.claim_job().await {
                Ok(Some(job)) => self.handle(job).await,
                Ok(None) => tokio::time::sleep(IDLE_WAIT).await,
                Err(error) => {
                    tracing::error!(?error, "cannot claim a job");
                    tokio::time::sleep(IDLE_WAIT * 5).await;
                }
            }
        }
    }

    async fn handle(&self, job: Job) {
        let document = job.document_id;
        let started = std::time::Instant::now();
        let result = tokio::select! {
            result = self.ingest(&job) => result,
            () = self.keep_lease(&job) => {
                tracing::warn!(%document, "job lost to another worker or deleted");
                return;
            }
        };
        let duration_ms = started.elapsed().as_millis() as u64;
        let recorded = match result {
            Ok(chunks) => {
                tracing::info!(%document, chunks, duration_ms, "document ready");
                self.system.finish_job(&job).await
            }
            Err(Failure::Transient(code, error)) if job.attempts < MAX_ATTEMPTS => {
                let error = format!("{error:#}");
                tracing::warn!(%document, code, error, attempt = job.attempts, "will retry");
                self.system
                    .postpone_job(&job, 5.0 * 2_f64.powi(job.attempts))
                    .await
            }
            Err(Failure::Transient(code, error)) => {
                let error = format!("{error:#}");
                tracing::error!(%document, code, error, "giving up");
                self.fail(&job, code).await
            }
            Err(Failure::Permanent(code)) => {
                tracing::warn!(%document, code, duration_ms, "document cannot be ingested");
                self.fail(&job, code).await
            }
        };
        if let Err(error) = recorded {
            // The lease runs out and the job is claimed again.
            tracing::error!(%document, ?error, "cannot record the outcome");
        }
    }

    /// Returns only when the job no longer belongs to this worker.
    async fn keep_lease(&self, job: &Job) {
        loop {
            tokio::time::sleep(RENEW_EVERY).await;
            match self.system.renew_job(job).await {
                Ok(true) => {}
                Ok(false) => return,
                Err(error) => tracing::warn!(?error, "cannot renew a lease"),
            }
        }
    }

    async fn fail(&self, job: &Job, code: &str) -> Result<(), AppError> {
        let mut tx = self.db.tenant(&job.tenant).await?;
        tx.fail_ingestion(job.document_id, code).await?;
        tx.commit().await?;
        self.system.finish_job(job).await
    }

    /// Returns the number of chunks. No transaction is open while a file is parsed or
    /// a model runs.
    async fn ingest(&self, job: &Job) -> Result<usize, Failure> {
        let id = job.document_id;
        if job.attempts > MAX_ATTEMPTS {
            // Every earlier attempt ended without a result, so the worker itself died.
            return Err(Failure::Permanent("worker_crashed"));
        }
        let mut tx = self.db.tenant(&job.tenant).await?;
        let source = tx.start_ingestion(id).await?;
        tx.commit().await?;
        let Some(source) = source else { return Ok(0) };

        let kind = match &source.url {
            Some(url) => self.download(job, id, url).await?,
            None => Kind::of_upload(&source.name),
        };
        let file = self.files.path(&job.tenant, id);
        let pages = extract::run(&self.program, kind, &file).await?;
        let chunks = chunk::split(&pages);
        if chunks.is_empty() {
            return Err(Failure::Permanent("no_text_found"));
        }

        // The name and heading tell apart passages that read the same in two documents.
        let texts: Vec<String> = chunks
            .iter()
            .map(|chunk| {
                let heading = chunk.heading.as_deref().unwrap_or_default();
                format!("{}\n{heading}\n{}", source.name, chunk.text)
            })
            .collect();
        let vectors = self.models.embed_documents(&texts).await.map_err(|error| match error {
            ModelError::Unavailable(error) => Failure::Transient("model_unavailable", error),
            ModelError::Rejected(error) => {
                tracing::error!(document = %id, error = %format!("{error:#}"), "embedding refused");
                Failure::Permanent("model_rejected")
            }
        })?;

        let page_count = pages.iter().filter_map(|page| page.number).max();
        let chunks: Vec<NewChunk> = chunks
            .into_iter()
            .zip(vectors)
            .map(|(chunk, embedding)| NewChunk {
                page: chunk.page,
                heading: chunk.heading,
                text: chunk.text,
                tokens: i32::try_from(chunk.tokens).unwrap_or(i32::MAX),
                embedding,
            })
            .collect();
        let count = chunks.len();
        let model = self.models.embedding_model();
        let mut tx = self.db.tenant(&job.tenant).await?;
        let kept = tx
            .finish_ingestion(&job.tenant, id, page_count, model, chunks)
            .await?;
        tx.commit().await?;
        if !kept {
            // A download may have recreated the file after the document was deleted.
            self.files.discard(&job.tenant, id).await;
        }
        Ok(count)
    }

    async fn download(&self, job: &Job, id: Uuid, url: &str) -> Result<Kind, Failure> {
        let download = fetch::fetch(url, &self.allowed_hosts, fetch::system_dns).await?;
        self.files
            .write(&job.tenant, id, &download.bytes)
            .await
            .map_err(|error| Failure::Transient("internal", error))?;
        Ok(download.kind)
    }
}
