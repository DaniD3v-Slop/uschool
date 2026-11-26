//! Files passed on from a school service, all at `/api/v1/files/{id}` (AI-written). Whoever uploaded a file chose
//! its type, so only types that can't run script open in the browser, and a sandbox CSP covers a type the browser
//! reads differently.

use std::sync::LazyLock;

use axum::{
    Json,
    body::Body,
    extract::State,
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use regex::Regex;
use serde::Deserialize;
use utoipa::IntoParams;
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{
    App,
    db::UserId,
    error::{Error, Result},
    extract::{Path, Query},
    microsoft::teams::{DRIVE_ID, Folder},
};

/// A file id names its source: `drive:{drive}:{item}` (Teams and OneDrive through Graph), `moodle:file:{path}` (a
/// file of the Moodle site, the part after `pluginfile.php/`) or `moodle:pub:{cmid}:{id}` (a publication's file).
#[derive(Deserialize, Debug, PartialEq, Eq)]
#[serde(try_from = "String")]
pub enum FileId {
    Drive(String, String),
    Moodle(String),
    Published(i64, i64),
}

impl TryFrom<String> for FileId {
    type Error = &'static str;

    fn try_from(id: String) -> Result<Self, Self::Error> {
        let parsed = if let Some(rest) = id.strip_prefix("drive:") {
            rest.split_once(':')
                .filter(|(d, i)| DRIVE_ID.is_match(d) && DRIVE_ID.is_match(i))
                .map(|(d, i)| Self::Drive(d.to_owned(), i.to_owned()))
        } else if let Some(path) = id.strip_prefix("moodle:file:") {
            (!path.is_empty()).then(|| Self::Moodle(path.to_owned()))
        } else {
            id.strip_prefix("moodle:pub:")
                .and_then(|rest| rest.split_once(':'))
                .and_then(|(cmid, f)| Some(Self::Published(cmid.parse().ok()?, f.parse().ok()?)))
        };
        parsed.ok_or("unknown file id")
    }
}

impl FileId {
    pub fn drive(drive: &str, item: &str) -> String {
        format!("drive:{drive}:{item}")
    }

    /// The website's address of the file.
    pub fn href(id: &str) -> String {
        format!("/api/v1/files/{}", utf8_percent_encode(id, NON_ALPHANUMERIC))
    }
}

pub fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new().routes(routes!(open)).routes(routes!(children))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct Open {
    /// As a download even when the browser could show it.
    #[serde(default)]
    download: bool,
    /// A redirect to the file's own web page (Office on the web); Graph files only.
    #[serde(default)]
    web: bool,
}

/// The file, shown in the browser when its type is safe there.
#[utoipa::path(
    get,
    path = "/api/v1/files/{id}",
    params(("id" = String, Path), Open),
    responses(
        (status = 200, description = "The file", content_type = "application/octet-stream"),
        (status = 302, description = "The file's web page, with `web`")
    )
)]
async fn open(State(app): State<App>, user: UserId, Path(id): Path<FileId>, Query(q): Query<Open>) -> Result<Response> {
    if q.web {
        let FileId::Drive(drive, item) = id else { return Err(Error::bad("Only Teams files have a web page")) };
        let target = app.ms.get(user).await?.web_url(&drive, &item).await?;
        return Ok((StatusCode::FOUND, [(header::LOCATION, target.to_string())]).into_response());
    }
    Ok(open_file(&app, user, id).await?.response(q.download))
}

/// An open file of any source.
pub struct Opened {
    pub name: String,
    pub mime: String,
    /// Whether the source lets it show in the browser.
    pub inline: bool,
    pub size: Option<u64>,
    pub body: reqwest::Response,
}

impl Opened {
    pub fn response(self, download: bool) -> Response {
        let body = Body::from_stream(self.body.bytes_stream());
        response(&self.mime, &self.name, self.inline && !download, self.size, "private, max-age=300", body)
    }
}

/// Moodle drops the charset, and its text files are UTF-8.
impl From<moodle::File> for Opened {
    fn from(f: moodle::File) -> Self {
        let mime = if f.mime.starts_with("text/") { format!("{}; charset=utf-8", f.mime) } else { f.mime };
        Self { name: f.name, mime, inline: true, size: f.size, body: f.response }
    }
}

/// Opens one of the user's files; Teams sends Office files as PDF.
pub async fn open_file(app: &App, user: UserId, id: FileId) -> Result<Opened> {
    Ok(match id {
        FileId::Drive(drive, item) => {
            let d = app.ms.get(user).await?.download(&drive, &item).await?;
            Opened { size: d.body.content_length(), name: d.name, mime: d.mime, inline: d.inline, body: d.body }
        }
        FileId::Moodle(path) => app.moodle.open_file(user, &format!("pluginfile.php/{path}")).await?.into(),
        FileId::Published(cmid, f) => app.moodle.publication_file(user, cmid, f).await?.into(),
    })
}

/// A Graph folder's files, folders first.
#[utoipa::path(
    get,
    path = "/api/v1/files/{id}/children",
    params(("id" = String, Path)),
    responses((status = 200, body = Folder))
)]
async fn children(State(app): State<App>, user: UserId, Path(id): Path<FileId>) -> Result<Json<Folder>> {
    let FileId::Drive(drive, item) = id else {
        return Err(Error::bad("Only Teams folders have children"));
    };
    Ok(Json(app.ms.get(user).await?.folder(&drive, &item).await?))
}

/// A Moodle file as a response.
pub fn moodle(f: moodle::File, download: bool) -> Response {
    Opened::from(f).response(download)
}

/// Images any `<img>` may show; the Teams media proxy serves only these.
pub const RASTER: [&str; 4] = ["image/png", "image/jpeg", "image/gif", "image/webp"];

/// Browsers show PDFs in a plugin that a sandboxed document can't load; PDF script never reaches the page.
pub const CSP: &str = "sandbox; default-src 'none'; img-src 'self'; media-src 'self'; style-src 'unsafe-inline'";

/// The `type/subtype` of a Content-Type, lowercased: browsers compare types case-insensitively.
pub fn essence(mime: &str) -> String {
    mime.split(';').next().unwrap_or_default().trim().to_ascii_lowercase()
}

/// The Content-Type to send for an upstream one: its essence when that is a plain `type/subtype`, with a plain charset
/// kept, else bytes. Browsers then read the very type the decisions here were made on (`a/b;,text/html` is a PDF to
/// `essence` but HTML to a browser that takes the last of a comma list).
pub fn content_type(mime: &str) -> String {
    static TYPE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[a-z0-9!#$&^_.+-]+/[a-z0-9!#$&^_.+-]+$").expect("static regex"));
    static CHARSET: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^\s*charset=([a-z0-9_.:-]{1,40})\s*$").expect("static regex"));

    let e = essence(mime);
    if !TYPE.is_match(&e) {
        return "application/octet-stream".to_owned();
    }
    match mime.split(';').skip(1).find_map(|p| CHARSET.captures(p)) {
        Some(c) => format!("{e}; charset={}", &c[1]),
        None => e,
    }
}

/// How a file reads as text.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Text {
    Plain,
    Html,
}

/// Source and data files that often come typed as bytes.
const TEXT_NAMES: [&str; 22] = [
    "c", "cpp", "cs", "css", "csv", "go", "h", "java", "js", "json", "kt", "md", "php", "py", "rs", "sh", "sql", "ts",
    "tsv", "txt", "xml", "yml",
];

/// How the file reads as text, by its type or else its name.
pub fn text(mime: &str, name: &str) -> Option<Text> {
    let e = essence(mime);
    let by_name = || name.rsplit_once('.').is_some_and(|(_, x)| TEXT_NAMES.contains(&x.to_lowercase().as_str()));
    if matches!(&*e, "text/html" | "application/xhtml+xml") {
        Some(Text::Html)
    } else if e.starts_with("text/") || matches!(&*e, "application/json" | "application/xml") || by_name() {
        Some(Text::Plain)
    } else {
        None
    }
}

/// Whether a file of this type may open in the browser instead of downloading.
pub fn shown(mime: &str) -> bool {
    let e = essence(mime);
    RASTER.contains(&e.as_str())
        || ["application/pdf", "text/plain"].contains(&e.as_str())
        || e.starts_with("audio/")
        || e.starts_with("video/")
}

/// The file as a response: shown when `inline` and its type allows it, otherwise a download.
pub fn response(mime: &str, name: &str, inline: bool, len: Option<u64>, cache: &'static str, body: Body) -> Response {
    let mime = content_type(mime);
    let inline = inline && shown(&mime);
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, HeaderValue::try_from(&mime).expect("checked type"));
    headers.insert(header::CONTENT_DISPOSITION, disposition(inline, name));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    if essence(&mime) != "application/pdf" {
        headers.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(CSP));
    }
    if let Some(len) = len {
        headers.insert(header::CONTENT_LENGTH, len.into());
    }
    (headers, body).into_response()
}

/// `Content-Disposition` with the name RFC 5987-encoded.
pub fn disposition(inline: bool, name: &str) -> HeaderValue {
    let kind = if inline { "inline" } else { "attachment" };
    let value = format!("{kind}; filename*=UTF-8''{}", utf8_percent_encode(name, NON_ALPHANUMERIC));
    HeaderValue::try_from(value).expect("percent-encoded header value")
}

#[cfg(test)]
mod tests {
    use super::{FileId, content_type};

    #[test]
    fn the_sent_type_is_the_one_checked() {
        for (upstream, sent) in [
            ("application/pdf;,text/html", "application/pdf"),
            ("Image/PNG", "image/png"),
            ("text/plain; charset=ISO-8859-1", "text/plain; charset=ISO-8859-1"),
            ("text/plain; charset=\"a,text/html\"", "text/plain"),
            ("text/html, image/png", "application/octet-stream"),
            ("", "application/octet-stream"),
        ] {
            assert_eq!(content_type(upstream), sent, "{upstream}");
        }
    }

    #[test]
    fn file_ids_name_their_source() {
        let parse = |s: &str| FileId::try_from(s.to_owned()).ok();
        assert_eq!(parse("drive:b!x-1:01AB"), Some(FileId::Drive("b!x-1".into(), "01AB".into())));
        assert_eq!(parse("moodle:file:5/a%20b.pdf?v=2"), Some(FileId::Moodle("5/a%20b.pdf?v=2".into())));
        assert_eq!(parse("moodle:pub:9:3"), Some(FileId::Published(9, 3)));
        for bad in ["drive:a/b:c", "drive:a", "moodle:file:", "moodle:pub:9", "moodle:pub:x:3", "teams:1", ""] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }
}
