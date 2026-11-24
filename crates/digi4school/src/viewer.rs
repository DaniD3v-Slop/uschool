//! An opened book. Its files are plain GETs under the viewer folder. When the viewer host stops accepting the
//! cookie (the website opened the same book elsewhere), the book is opened again once.

use bytes::Bytes;
use reqwest::{Method, StatusCode, header};
use tokio::sync::Mutex;
use url::Url;

use crate::{Client, Error, Result, bytes};

pub struct Viewer {
    client: Client,
    code: String,
    /// The viewer folder and how often it was opened, so concurrent misses reopen it only once.
    at: Mutex<(Url, u64)>,
    /// The index page of the viewer folder.
    pub index: String,
}

pub struct File {
    pub bytes: Bytes,
    pub mime: String,
}

impl Viewer {
    pub(crate) fn new(client: Client, code: String, base: Url, index: String) -> Self {
        Self { client, code, at: Mutex::new((base, 0)), index }
    }

    /// A file by path relative to the viewer folder; `None` when it isn't there. The path may not leave the
    /// folder.
    pub async fn get(&self, path: &str) -> Result<Option<File>> {
        for attempt in 0..2 {
            let (base, opened) = self.at.lock().await.clone();
            let url = inside(&base, path)?;
            let res = self.client.send(Method::GET, url, None).await?;
            let moved = res.url().origin() != base.origin();
            if !moved && res.status() == StatusCode::NOT_FOUND {
                return Ok(None);
            }
            if !moved && res.status() == StatusCode::OK {
                let mime = res.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok());
                let mime = mime.unwrap_or("").split(';').next().unwrap_or("").trim().to_ascii_lowercase();
                return Ok(Some(File { bytes: bytes(res).await?, mime }));
            }
            if attempt == 0 {
                self.reopen(opened).await?;
            } else {
                return Err(Error::Http(format!("digi4school refuses {path} (HTTP {})", res.status())));
            }
        }
        unreachable!("the second attempt returns")
    }

    /// The book is opened again unless another request already did that since `seen`.
    async fn reopen(&self, seen: u64) -> Result<()> {
        let mut at = self.at.lock().await;
        if at.1 == seen {
            let (base, _) = self.client.launch(&self.code).await?;
            *at = (base, seen + 1);
        }
        Ok(())
    }
}

/// `path` resolved against the folder, refused when it lands anywhere else.
fn inside(base: &Url, path: &str) -> Result<Url> {
    let url = base.join(path).map_err(|_| Error::BadPath(path.to_owned()))?;
    if url.origin() != base.origin() || !url.path().starts_with(base.path()) {
        return Err(Error::BadPath(path.to_owned()));
    }
    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_stay_in_the_book() {
        let base = Url::parse("https://a.digi4school.at/ebook/500/").unwrap();
        assert_eq!(inside(&base, "1/2.svg").unwrap().as_str(), "https://a.digi4school.at/ebook/500/1/2.svg");
        for bad in ["../501/1.svg", "/ebook/501/", "https://evil.example/x", "//evil.example/x"] {
            assert!(inside(&base, bad).is_err(), "{bad}");
        }
    }
}
