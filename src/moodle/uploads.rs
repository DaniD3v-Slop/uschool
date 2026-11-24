//! Uploaded files waiting for a submission or publication, written by an AI. The website uploads each file
//! first and then names it in the change, so a change never holds large files in memory. Each user has their
//! own folder under DATA_DIR/moodle-uploads, and ids are random.

use std::{
    fmt::Display,
    path::PathBuf,
    sync::LazyLock,
    time::{Duration, SystemTime},
};

use bytes::Bytes;
use futures_util::{Stream, StreamExt};
use regex::Regex;
use tokio::{fs, io::AsyncWriteExt};

use crate::{
    db::UserId,
    error::{Error, Result},
    store,
};

pub const MAX_UPLOAD: u64 = 100 << 20;
const KEEP: Duration = Duration::from_secs(60 * 60);

static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_-]{16,40}$").expect("static regex"));

#[derive(Clone)]
pub struct Uploads {
    dir: PathBuf,
}

/// The file stays on disk until [`Uploads::remove`].
pub struct Taken {
    pub name: String,
    pub path: PathBuf,
    pub size: u64,
}

fn too_big() -> Error {
    Error::bad("bad_file", format!("Larger than {} MB", MAX_UPLOAD >> 20))
}

impl Uploads {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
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
        declared: Option<u64>,
        body: impl Stream<Item = Result<Bytes, E>>,
    ) -> Result<(String, u64)> {
        let name: String = name.trim().replace(['/', '\\'], "_").chars().take(200).collect();
        if name.is_empty() {
            return Err(Error::bad("bad_file", "A file name is needed"));
        }
        if declared.is_some_and(|n| n > MAX_UPLOAD) {
            return Err(too_big());
        }
        self.purge().await;
        let id = store::token(18);
        let dir = self.user_dir(user).await?;
        let size = write(&dir.join(format!("{id}.data")), body).await?;
        if size == 0 {
            fs::remove_file(dir.join(format!("{id}.data"))).await?;
            return Err(Error::bad("bad_file", "Empty file"));
        }
        fs::write(dir.join(format!("{id}.name")), name).await?;
        Ok((id, size))
    }

    /// Keeps a download on disk instead of in memory until it's uploaded again.
    pub async fn spool<E: Display>(
        &self,
        user: UserId,
        name: &str,
        body: impl Stream<Item = Result<Bytes, E>>,
    ) -> Result<Taken> {
        let path = self.user_dir(user).await?.join(format!("{}.data", store::token(18)));
        let size = write(&path, body).await?;
        Ok(Taken { name: name.to_owned(), path, size })
    }

    /// Fails on the first id that's unknown or belongs to another user.
    pub async fn take(&self, user: UserId, ids: &[String]) -> Result<Vec<Taken>> {
        let dir = self.dir.join(user.0.to_string());
        let mut out = vec![];
        for id in ids {
            let unknown = || Error::bad("bad_request", format!("Upload {id} is unknown, expired or has no file yet"));
            if !ID.is_match(id) {
                return Err(unknown());
            }
            let path = dir.join(format!("{id}.data"));
            let (Ok(name), Ok(meta)) =
                (fs::read_to_string(dir.join(format!("{id}.name"))).await, fs::metadata(&path).await)
            else {
                return Err(unknown());
            };
            out.push(Taken { name, path, size: meta.len() });
        }
        Ok(out)
    }

    pub async fn remove(taken: &[Taken]) {
        for t in taken {
            let _ = fs::remove_file(&t.path).await;
            let _ = fs::remove_file(t.path.with_extension("name")).await;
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

/// Stops at MAX_UPLOAD bytes; a body that's too large or breaks off leaves no file behind.
async fn write<E: Display>(path: &PathBuf, body: impl Stream<Item = Result<Bytes, E>>) -> Result<u64> {
    let mut file = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path).await?;
    let mut body = std::pin::pin!(body);
    let mut size = 0;
    let failed = loop {
        match body.next().await {
            None => break None,
            Some(Err(e)) => break Some(Error::bad("bad_file", format!("Upload broke off: {e}"))),
            Some(Ok(chunk)) => {
                size += chunk.len() as u64;
                if size > MAX_UPLOAD {
                    break Some(too_big());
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
