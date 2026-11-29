//! The client of Xberg's server (AI-written), which reads PDF and Office files in its own container.

use std::time::Duration;

use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::json;
use tokio::sync::{Semaphore, SemaphorePermit};
use url::Url;

use crate::{
    error::{Code, Error, Result},
    file::essence,
};

/// The largest answer: it holds the text twice, whole and by page, and Xberg stops at less.
const ANSWER_LIMIT: usize = 64 << 20;

/// Text past this many bytes is left out: an index needs no more, and a small file can unpack to far more.
const TEXT_LIMIT: usize = 8 << 20;

pub struct Extractor {
    http: reqwest::Client,
    url: Url,
    token: Option<String>,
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
pub struct Part {
    pub page: Option<u32>,
    pub text: String,
}

/// Xberg's answer: a result per file read, an error per file it couldn't read, left out when there are none.
#[derive(Deserialize)]
struct Answer {
    results: Vec<Doc>,
    #[serde(default)]
    errors: Vec<serde_json::Value>,
}

#[derive(Deserialize)]
struct Doc {
    content: String,
    #[serde(default)]
    pages: Vec<Page>,
}

#[derive(Deserialize)]
struct Page {
    page_number: u32,
    content: String,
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
    pub fn new(url: Url, token: Option<String>) -> reqwest::Result<Self> {
        // Xberg stops after two minutes on one file.
        let http = reqwest::Client::builder().connect_timeout(Duration::from_secs(5)).timeout(Duration::from_secs(150));
        Ok(Self { http: http.build()?, url, token, turn: Semaphore::new(1) })
    }

    /// Waits for the extractor; taken before the download, which streams to it.
    pub async fn turn(&self) -> SemaphorePermit<'_> {
        self.turn.acquire().await.expect("never closed")
    }

    /// The file's text. An error when the extractor can't be reached, so the files wait for the next sync.
    pub async fn read(&self, body: reqwest::Body) -> Result<Read> {
        // An unknown type makes Xberg go by the bytes: names and listed types can be wrong. No OCR, and a few MiB of
        // zipped text can unpack to more than its memory limit holds.
        let config = json!({
            "pages": {"extract_pages": true},
            "disable_ocr": true,
            "use_cache": false,
            "extraction_timeout_secs": 120,
            "security_limits": {"max_pages": 2000, "max_content_size": 16 << 20, "max_archive_size": 32 << 20},
        });
        let file = reqwest::multipart::Part::stream(body).file_name("file").mime_str("application/octet-stream");
        let form =
            reqwest::multipart::Form::new().part("files", file.expect("valid type")).text("config", config.to_string());
        let mut req = self.http.post(self.url.join("extract").expect("valid path")).multipart(form);
        if let Some(token) = &self.token {
            req = req.bearer_auth(token);
        }
        let sent = req.send().await;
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
        let Ok(answer) = serde_json::from_slice::<Answer>(&body) else { return Ok(Read::Unreadable) };
        let Some(doc) = answer.results.into_iter().next() else {
            tracing::debug!("extractor: {:?}", answer.errors.first().map(|e| &e["error_type"]));
            return Ok(Read::Unreadable);
        };
        let parts = if doc.pages.is_empty() {
            vec![Part { page: None, text: doc.content }]
        } else {
            doc.pages.into_iter().map(|p| Part { page: Some(p.page_number), text: p.content }).collect()
        };
        Ok(Read::Parts(cut(parts)))
    }
}

/// The parts up to `TEXT_LIMIT` bytes of text.
fn cut(parts: Vec<Part>) -> Vec<Part> {
    let mut left = TEXT_LIMIT;
    parts
        .into_iter()
        .map_while(|mut p| {
            (left > 0).then(|| {
                p.text.truncate(p.text.floor_char_boundary(left));
                left -= p.text.len();
                p
            })
        })
        .collect()
}
