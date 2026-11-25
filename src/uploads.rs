//! Uploaded files waiting for a Moodle submission or publication or a mail, written by an AI. The website uploads
//! each file first and then names it in the change, so a change never holds large files in memory. Each user has
//! their own folder under DATA_DIR/uploads, and ids are random.

use std::{
    collections::HashMap,
    fmt::Display,
    path::PathBuf,
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, SystemTime},
};

use axum::{
    Json,
    body::Body,
    extract::State,
    http::{HeaderMap, header},
};
use bytes::Bytes;
use futures_util::{Stream, StreamExt};
use regex::Regex;
use serde::{Deserialize, Serialize};
use tokio::{fs, io::AsyncWriteExt};
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{
    App,
    db::UserId,
    error::{Error, Result},
    extract::Query,
    file, store,
};

pub const MAX_UPLOAD: u64 = 100 << 20;
const KEEP: Duration = Duration::from_secs(60 * 60);
/// A few full-size files: an upload is kept for an hour even when nothing names it.
const QUOTA: u64 = 3 * MAX_UPLOAD;

static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_-]{16,40}$").expect("static regex"));

#[derive(Clone)]
pub struct Uploads {
    dir: PathBuf,
    /// The most bytes one user keeps waiting at once.
    quota: u64,
    /// One upload per user at a time, so the files on disk are all that counts against the quota.
    busy: Arc<Mutex<HashMap<UserId, Arc<tokio::sync::Mutex<()>>>>>,
}

/// The file stays on disk until [`Uploads::remove`].
pub struct Taken {
    pub name: String,
    /// The Content-Type the file was uploaded with.
    pub kind: String,
    pub path: PathBuf,
    pub size: u64,
}

fn too_big(limit: u64) -> Error {
    if limit < MAX_UPLOAD {
        Error::bad(format!("Over {} MB of uploads are waiting; unused ones go after an hour", QUOTA >> 20))
    } else {
        Error::bad(format!("Larger than {} MB", MAX_UPLOAD >> 20))
    }
}

/// A name safe to save and to send on: no path separators, at most 200 characters.
pub fn file_name(name: &str) -> Result<String> {
    let name: String = name.trim().replace(['/', '\\'], "_").chars().take(200).collect();
    if name.is_empty() {
        return Err(Error::bad("A file name is needed"));
    }
    Ok(name)
}

impl Uploads {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir, quota: QUOTA, busy: Arc::default() }
    }

    async fn user_dir(&self, user: UserId) -> Result<PathBuf> {
        let dir = self.dir.join(user.0.to_string());
        fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir).await?;
        Ok(dir)
    }

    /// `declared` is the request's Content-Length, which lets a too-large upload fail before it's read.
    pub async fn store<E: Display>(
        &self,
        user: UserId,
        name: &str,
        kind: &str,
        declared: Option<u64>,
        body: impl Stream<Item = Result<Bytes, E>>,
    ) -> Result<(String, u64)> {
        let name = file_name(name)?;
        if declared.is_some_and(|n| n > MAX_UPLOAD) {
            return Err(too_big(MAX_UPLOAD));
        }
        self.purge().await;
        let busy = self.busy.lock().expect("lock").entry(user).or_default().clone();
        let _one = busy.lock().await;
        let dir = self.user_dir(user).await?;
        let limit = MAX_UPLOAD.min(self.quota.saturating_sub(used(&dir).await));
        if declared.is_some_and(|n| n > limit) {
            return Err(too_big(limit));
        }
        let id = store::token(18);
        let size = write(&dir.join(format!("{id}.data")), body, limit).await?;
        if size == 0 {
            fs::remove_file(dir.join(format!("{id}.data"))).await?;
            return Err(Error::bad("Empty file"));
        }
        fs::write(dir.join(format!("{id}.name")), name).await?;
        fs::write(dir.join(format!("{id}.type")), file::content_type(kind)).await?;
        Ok((id, size))
    }

    /// Keeps a download on disk instead of in memory until it's uploaded again.
    pub async fn spool<E: Display>(
        &self,
        user: UserId,
        name: &str,
        body: impl Stream<Item = Result<Bytes, E>>,
    ) -> Result<Taken> {
        let busy = self.busy.lock().expect("lock").entry(user).or_default().clone();
        let _one = busy.lock().await;
        let dir = self.user_dir(user).await?;
        let limit = MAX_UPLOAD.min(self.quota.saturating_sub(used(&dir).await));
        let path = dir.join(format!("{}.data", store::token(18)));
        let size = write(&path, body, limit).await?;
        Ok(Taken { name: name.to_owned(), kind: OCTET.to_owned(), path, size })
    }

    /// Fails on the first id that's unknown or belongs to another user.
    pub async fn take(&self, user: UserId, ids: &[String]) -> Result<Vec<Taken>> {
        let dir = self.dir.join(user.0.to_string());
        let mut out = vec![];
        for id in ids {
            let unknown = || Error::bad(format!("Upload {id} is unknown, expired or has no file yet"));
            if !ID.is_match(id) {
                return Err(unknown());
            }
            let path = dir.join(format!("{id}.data"));
            let (Ok(name), Ok(kind), Ok(meta)) = (
                fs::read_to_string(dir.join(format!("{id}.name"))).await,
                fs::read_to_string(dir.join(format!("{id}.type"))).await,
                fs::metadata(&path).await,
            ) else {
                return Err(unknown());
            };
            out.push(Taken { name, kind, path, size: meta.len() });
        }
        Ok(out)
    }

    pub async fn remove(taken: &[Taken]) {
        for t in taken {
            let _ = fs::remove_file(&t.path).await;
            let _ = fs::remove_file(t.path.with_extension("name")).await;
            let _ = fs::remove_file(t.path.with_extension("type")).await;
        }
    }

    /// Runs on every upload, which keeps abandoned files from piling up without a background task.
    async fn purge(&self) {
        let Ok(mut users) = fs::read_dir(&self.dir).await else { return };
        while let Ok(Some(user)) = users.next_entry().await {
            let Ok(mut files) = fs::read_dir(user.path()).await else { continue };
            while let Ok(Some(file)) = files.next_entry().await {
                let modified = file.metadata().await.and_then(|m| m.modified());
                let old = modified.is_ok_and(|t| SystemTime::now().duration_since(t).unwrap_or_default() > KEEP);
                if old {
                    let _ = fs::remove_file(file.path()).await;
                }
            }
        }
    }
}

const OCTET: &str = "application/octet-stream";

pub fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new().routes(routes!(upload))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct Name {
    name: String,
}

#[derive(Serialize, ToSchema)]
#[schema(as = uploads::Upload)]
struct Upload {
    /// For `add` of a Moodle submission or publication change, or `files` of a mail.
    id: String,
    size: u64,
}

/// Takes the raw file as the body, its type as the Content-Type and its name in the query. Uploads not used within
/// an hour are deleted.
#[utoipa::path(
    post,
    path = "/api/v1/uploads",
    params(Name),
    request_body(content = Vec<u8>, content_type = "application/octet-stream"),
    responses((status = 200, body = Upload))
)]
async fn upload(
    State(app): State<App>,
    user: UserId,
    Query(q): Query<Name>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<Upload>> {
    let declared = headers.get(header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()?.parse().ok());
    let kind = headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or(OCTET);
    let (id, size) = app.uploads.store(user, &q.name, kind, declared, body.into_data_stream()).await?;
    Ok(Json(Upload { id, size }))
}

/// The bytes of a user's files on disk.
async fn used(dir: &PathBuf) -> u64 {
    let mut used = 0;
    let Ok(mut files) = fs::read_dir(dir).await else { return 0 };
    while let Ok(Some(file)) = files.next_entry().await {
        used += file.metadata().await.map_or(0, |m| m.len());
    }
    used
}

/// Stops at `limit` bytes; a body that's too large or breaks off leaves no file behind.
async fn write<E: Display>(path: &PathBuf, body: impl Stream<Item = Result<Bytes, E>>, limit: u64) -> Result<u64> {
    let mut file = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path).await?;
    let mut body = std::pin::pin!(body);
    let mut size = 0;
    let failed = loop {
        match body.next().await {
            None => break None,
            Some(Err(e)) => break Some(Error::bad(format!("Upload broke off: {e}"))),
            Some(Ok(chunk)) => {
                size += chunk.len() as u64;
                if size > limit {
                    break Some(too_big(limit));
                }
                if let Err(e) = file.write_all(&chunk).await {
                    break Some(e.into());
                }
            }
        }
    };
    if let Some(e) = failed {
        drop(file);
        let _ = fs::remove_file(path).await;
        return Err(e);
    }
    file.flush().await?;
    Ok(size)
}

#[cfg(test)]
mod tests {
    use bytes::Bytes;

    use super::Uploads;
    use crate::db::UserId;

    #[tokio::test]
    async fn a_user_keeps_only_so_much_waiting() {
        let tmp = tempfile::tempdir().unwrap();
        let up = Uploads { quota: 10, ..Uploads::new(tmp.path().into()) };
        let body = |n| futures_util::stream::iter([Ok::<_, std::io::Error>(Bytes::from(vec![b'a'; n]))]);
        let (a, b) = (UserId(1), UserId(2));

        let (first, _) = up.store(a, "1", "", None, body(6)).await.unwrap();
        assert!(up.store(a, "2", "", None, body(6)).await.is_err());
        assert!(up.store(a, "3", "", Some(6), body(1)).await.is_err());
        assert!(up.store(b, "4", "", None, body(6)).await.is_ok());

        Uploads::remove(&up.take(a, &[first]).await.unwrap()).await;
        assert!(up.store(a, "5", "", None, body(6)).await.is_ok());
    }
}
