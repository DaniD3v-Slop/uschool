//! Files passed on from a school service (AI-written). Whoever uploaded a file chose its type, so only types that
//! can't run script open in the browser, and a sandbox CSP covers a type the browser reads differently.

use axum::{
    body::Body,
    http::{HeaderMap, HeaderValue, header},
    response::{IntoResponse, Response},
};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};

/// Images any `<img>` may show; the Teams media proxy serves only these.
pub const RASTER: [&str; 4] = ["image/png", "image/jpeg", "image/gif", "image/webp"];

/// Browsers show PDFs in a plugin that a sandboxed document can't load; PDF script never reaches the page.
pub const CSP: &str = "sandbox; default-src 'none'; img-src 'self'; media-src 'self'; style-src 'unsafe-inline'";

/// The `type/subtype` of a Content-Type, lowercased: browsers compare types case-insensitively.
pub fn essence(mime: &str) -> String {
    mime.split(';').next().unwrap_or_default().trim().to_ascii_lowercase()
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
    let inline = inline && shown(mime);
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::try_from(mime).unwrap_or(HeaderValue::from_static("application/octet-stream")),
    );
    headers.insert(header::CONTENT_DISPOSITION, disposition(inline, name));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    if essence(mime) != "application/pdf" {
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
