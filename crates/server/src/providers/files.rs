//! Stored source files, on local disk.

use std::{io::ErrorKind, path::PathBuf};

use anyhow::{Context, Result};
use axum::body::Body;
use http_body_util::BodyExt;
use sha2::{Digest, Sha256};
use tokio::{fs, io::AsyncWriteExt};
use uuid::Uuid;

use crate::{db::TenantContext, error::AppError};

pub const MAX_FILE_SIZE: usize = 50 * 1024 * 1024;
const WRONG_KIND: AppError =
    AppError::Invalid("Only PDF, Word (.docx), text and Markdown files can be uploaded.");

#[derive(Clone)]
pub struct Files {
    root: PathBuf,
}

impl Files {
    pub async fn open(root: PathBuf) -> Result<Self> {
        fs::create_dir_all(&root)
            .await
            .with_context(|| format!("cannot create the data directory {}", root.display()))?;
        Ok(Self { root })
    }

    /// Built only from IDs, so a file name can never point outside the directory.
    pub fn path(&self, tenant: &TenantContext, document: Uuid) -> PathBuf {
        self.root
            .join(tenant.id().to_string())
            .join(document.to_string())
    }

    /// Streams an upload to disk and returns its SHA-256. The file must start with
    /// `signature`; without one it must be text. Leaves no file behind on failure.
    pub async fn receive(
        &self,
        tenant: &TenantContext,
        document: Uuid,
        body: Body,
        signature: &[u8],
    ) -> Result<[u8; 32], AppError> {
        let result = self.store(tenant, document, body, signature).await;
        if result.is_err() {
            self.discard(tenant, document).await;
        }
        result
    }

    async fn store(
        &self,
        tenant: &TenantContext,
        document: Uuid,
        mut body: Body,
        signature: &[u8],
    ) -> Result<[u8; 32], AppError> {
        let mut file = self.create(tenant, document).await?;
        let mut hash = Sha256::new();
        let mut size = 0;
        let mut start = Vec::new();
        while let Some(frame) = body.frame().await {
            let frame = frame.map_err(|_| AppError::Invalid("The upload was interrupted."))?;
            let Ok(data) = frame.into_data() else {
                continue;
            };
            size += data.len();
            if size > MAX_FILE_SIZE {
                return Err(AppError::TooLarge);
            }
            let missing = signature.len().saturating_sub(start.len()).min(data.len());
            start.extend_from_slice(&data[..missing]);
            // No text holds a zero byte, and nearly every other kind of file does.
            if !signature.starts_with(&start) || (signature.is_empty() && data.contains(&0)) {
                return Err(WRONG_KIND);
            }
            hash.update(&data);
            file.write_all(&data)
                .await
                .context("cannot store the upload")?;
        }
        if size == 0 || start.len() < signature.len() {
            return Err(WRONG_KIND);
        }
        file.sync_all().await.context("cannot store the upload")?;
        Ok(hash.finalize().into())
    }

    pub async fn write(&self, tenant: &TenantContext, document: Uuid, bytes: &[u8]) -> Result<()> {
        let mut file = self.create(tenant, document).await?;
        file.write_all(bytes).await?;
        file.sync_all().await?;
        Ok(())
    }

    async fn create(&self, tenant: &TenantContext, document: Uuid) -> Result<fs::File> {
        let path = self.path(tenant, document);
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder)
                .await
                .context("cannot create the tenant folder")?;
        }
        fs::File::create(path)
            .await
            .context("cannot create the file")
    }

    /// None if there is no such file, as for a web page that is not downloaded yet.
    pub async fn read(&self, tenant: &TenantContext, document: Uuid) -> Result<Option<Vec<u8>>> {
        match fs::read(self.path(tenant, document)).await {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error).context("cannot read the stored file"),
        }
    }

    pub async fn remove(&self, tenant: &TenantContext, document: Uuid) -> Result<()> {
        match fs::remove_file(self.path(tenant, document)).await {
            Err(error) if error.kind() != ErrorKind::NotFound => {
                Err(error).context("cannot delete the stored file")
            }
            _ => Ok(()),
        }
    }

    /// For cleanup after another error, which is the one worth reporting.
    pub async fn discard(&self, tenant: &TenantContext, document: Uuid) {
        if let Err(error) = self.remove(tenant, document).await {
            tracing::warn!(%document, error = %format!("{error:#}"), "a stored file was left behind");
        }
    }
}
