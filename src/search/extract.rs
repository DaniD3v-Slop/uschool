//! The client of `uschool-extract` (AI-written), which reads PDF and Office files in its own container.

use std::time::Duration;

use axum::http::StatusCode;
use serde::Deserialize;
use tokio::sync::{Semaphore, SemaphorePermit};
use url::Url;

use crate::{
    error::{Code, Error, Result},
    file::essence,
};

/// The largest answer: the extractor stops at less text.
const ANSWER_LIMIT: usize = 32 << 20;

pub struct Extractor {
    http: reqwest::Client,
    url: Url,
    /// It reads one file at a time: a waiting request would run out of time or die with the file before it.
    turn: Semaphore,
}

/// What the extractor made of a file.
pub enum Read {
    Parts(Vec<Part>),
    /// It can't read the file, also when it stopped on it.
    Unreadable,
    /// The request failed on the way, maybe because of this file.
    Failed,
}

/// A page, slide or sheet, or the whole file when the format has none.
#[derive(Deserialize)]
pub struct Part {
    pub page: Option<u32>,
    pub text: String,
}

/// A format the extractor reads: its type, and what a part is called (`p. 3`) when it has parts.
pub struct Format {
    pub mime: &'static str,
    pub part: Option<&'static str>,
}

const FORMATS: [(&str, Format); 10] = [
    ("pdf", Format { mime: "application/pdf", part: Some("p.") }),
    ("docx", Format { mime: "application/vnd.openxmlformats-officedocument.wordprocessingml.document", part: None }),
    ("doc", Format { mime: "application/msword", part: None }),
    ("odt", Format { mime: "application/vnd.oasis.opendocument.text", part: None }),
    (
        "pptx",
        Format {
            mime: "application/vnd.openxmlformats-officedocument.presentationml.presentation",
            part: Some("slide"),
        },
    ),
    ("ppt", Format { mime: "application/vnd.ms-powerpoint", part: Some("slide") }),
    ("odp", Format { mime: "application/vnd.oasis.opendocument.presentation", part: Some("slide") }),
    ("xlsx", Format { mime: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet", part: Some("sheet") }),
    ("xls", Format { mime: "application/vnd.ms-excel", part: Some("sheet") }),
    ("ods", Format { mime: "application/vnd.oasis.opendocument.spreadsheet", part: Some("sheet") }),
];

/// The format of a file the extractor reads, by its type or else its name.
pub fn format(mime: &str, name: &str) -> Option<&'static Format> {
    let e = essence(mime);
    let ext = name.rsplit_once('.').map(|(_, x)| x.to_lowercase());
    FORMATS.iter().find(|(x, f)| f.mime == e || ext.as_deref() == Some(x)).map(|(_, f)| f)
}

impl Extractor {
    pub fn new(url: Url) -> reqwest::Result<Self> {
        // The extractor stops itself after two minutes on one file.
        let http = reqwest::Client::builder().connect_timeout(Duration::from_secs(5)).timeout(Duration::from_secs(150));
        Ok(Self { http: http.build()?, url, turn: Semaphore::new(1) })
    }

    /// Waits for the extractor; taken before the download, so files don't wait in memory.
    pub async fn turn(&self) -> SemaphorePermit<'_> {
        self.turn.acquire().await.expect("never closed")
    }

    /// The file's text. An error when the extractor can't be reached, so the files wait for the next sync.
    pub async fn read(&self, data: Vec<u8>, f: &Format) -> Result<Read> {
        let sent = self.http.post(self.url.clone()).header("content-type", f.mime).body(data).send().await;
        let mut res = match sent {
            Ok(res) if res.status().is_success() => res,
            Ok(res) if [StatusCode::UNPROCESSABLE_ENTITY, StatusCode::PAYLOAD_TOO_LARGE].contains(&res.status()) => {
                return Ok(Read::Unreadable);
            }
            Ok(res) => {
                tracing::debug!("extractor: {}", res.status());
                return Ok(Read::Failed);
            }
            Err(e) if e.is_connect() => {
                return Err(Error::new(StatusCode::SERVICE_UNAVAILABLE, Code::Unavailable, e.to_string()));
            }
            Err(e) => {
                tracing::debug!("extractor: {e}");
                return Ok(Read::Failed);
            }
        };
        let mut body = vec![];
        loop {
            match res.chunk().await {
                Ok(Some(chunk)) if body.len() + chunk.len() <= ANSWER_LIMIT => body.extend_from_slice(&chunk),
                Ok(Some(_)) => return Ok(Read::Unreadable),
                Ok(None) => break,
                Err(e) => {
                    tracing::debug!("extractor: {e}");
                    return Ok(Read::Failed);
                }
            }
        }
        Ok(serde_json::from_slice(&body).map_or(Read::Unreadable, Read::Parts))
    }
}
