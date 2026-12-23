//! Adding, retrying and deleting documents.

use axum::body::Body;
use sha2::{Digest, Sha256};
use url::Url;
use uuid::Uuid;

use crate::{
    db::{Db, Session, Source},
    error::AppError,
    ingest::extract::Kind,
    providers::files::Files,
};

fn require_editor(session: &Session) -> Result<(), AppError> {
    match session.role.as_str() {
        "owner" | "admin" | "member" => Ok(()),
        _ => Err(AppError::Forbidden),
    }
}

pub async fn upload(
    db: &Db,
    files: &Files,
    session: &Session,
    name: &str,
    body: Body,
) -> Result<Uuid, AppError> {
    require_editor(session)?;
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 255 || name.contains(char::is_control) {
        return Err(AppError::Invalid(
            "The document needs a name of at most 255 characters.",
        ));
    }
    let id = Uuid::new_v4();
    let hash = files
        .receive(&session.tenant, id, body, Kind::of_upload(name).signature())
        .await?;
    let source = Source {
        kind: "upload".into(),
        url: None,
        name: name.to_owned(),
    };
    // ponytail: a crash right here leaves a file without a document. Sweep the folder
    // against the table if that ever takes noticeable space.
    let added = add(db, session, id, &source, &hash).await;
    if added.is_err() {
        files.discard(&session.tenant, id).await;
    }
    added.map(|()| id)
}

pub async fn add_url(db: &Db, session: &Session, url: &str) -> Result<Uuid, AppError> {
    require_editor(session)?;
    const WRONG: AppError =
        AppError::Invalid("Enter a full web address, such as https://example.com/page.");
    let url = Url::parse(url.trim()).map_err(|_| WRONG)?;
    let usable = matches!(url.scheme(), "http" | "https")
        && url.has_host()
        && url.username().is_empty()
        && url.password().is_none()
        && url.as_str().len() <= 2000;
    if !usable {
        return Err(WRONG);
    }
    let id = Uuid::new_v4();
    // The worker downloads it later, so duplicates are found by address, not content.
    let hash = Sha256::digest(url.as_str());
    let source = Source {
        kind: "url".into(),
        name: url.to_string(),
        url: Some(url.into()),
    };
    add(db, session, id, &source, &hash).await?;
    Ok(id)
}

async fn add(
    db: &Db,
    session: &Session,
    id: Uuid,
    source: &Source,
    hash: &[u8],
) -> Result<(), AppError> {
    let mut tx = db.tenant(&session.tenant).await?;
    tx.add_document(&session.tenant, id, source, hash).await?;
    tx.commit().await
}

pub async fn pdf(db: &Db, files: &Files, session: &Session, id: Uuid) -> Result<Vec<u8>, AppError> {
    let mut tx = db.tenant(&session.tenant).await?;
    tx.document(id).await?;
    tx.commit().await?;
    // ponytail: the whole file, at most 50 MB, is held in memory. Stream it if many
    // people open large files at once.
    let bytes = files.read(&session.tenant, id).await?;
    match bytes {
        Some(bytes) if bytes.starts_with(b"%PDF-") => Ok(bytes),
        _ => Err(AppError::NotFound),
    }
}

pub async fn retry(db: &Db, session: &Session, id: Uuid) -> Result<(), AppError> {
    require_editor(session)?;
    let mut tx = db.tenant(&session.tenant).await?;
    tx.retry_document(&session.tenant, id).await?;
    tx.commit().await
}

pub async fn delete(db: &Db, files: &Files, session: &Session, id: Uuid) -> Result<(), AppError> {
    require_editor(session)?;
    let mut tx = db.tenant(&session.tenant).await?;
    tx.delete_document(id).await?;
    // Before the commit: if this fails the document stays, and deleting can be retried.
    files.remove(&session.tenant, id).await?;
    tx.commit().await
}
