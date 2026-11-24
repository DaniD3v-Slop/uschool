//! The API error shape `{"error": code, "detail": text}` (AI-written).

use axum::{
    Json,
    extract::rejection::{JsonRejection, PathRejection, QueryRejection},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde_json::json;

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{detail}")]
    Api { status: StatusCode, code: &'static str, detail: String },

    #[error("Sign in to Microsoft first")]
    MsNotConnected,

    /// A Microsoft service answered with an error; `status` is theirs.
    #[error("{detail}")]
    Upstream { status: u16, detail: String },

    #[error("internal error")]
    Internal(#[from] std::io::Error),

    #[error("internal error")]
    Db(#[from] rusqlite::Error),
}

impl Error {
    pub fn new(status: StatusCode, code: &'static str, detail: impl Into<String>) -> Self {
        Self::Api { status, code, detail: detail.into() }
    }

    pub fn bad(code: &'static str, detail: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, code, detail)
    }

    pub fn bad_id() -> Self {
        Self::bad("bad_id", "Bad id")
    }

    pub fn upstream(status: u16, detail: impl Into<String>) -> Self {
        Self::Upstream { status, detail: truncate(detail.into(), 300) }
    }
}

/// Upstream transport errors never carry the URL: Moodle file URLs hold the token.
impl From<reqwest::Error> for Error {
    fn from(e: reqwest::Error) -> Self {
        let status = e.status().map_or(502, |s| s.as_u16());
        Self::upstream(status, e.without_url().to_string())
    }
}

impl From<JsonRejection> for Error {
    fn from(e: JsonRejection) -> Self {
        Self::bad("bad_request", e.body_text())
    }
}

impl From<PathRejection> for Error {
    fn from(e: PathRejection) -> Self {
        Self::bad("bad_request", e.body_text())
    }
}

impl From<QueryRejection> for Error {
    fn from(e: QueryRejection) -> Self {
        Self::bad("bad_request", e.body_text())
    }
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let (status, code) = match &self {
            Self::Api { status, code, .. } => (*status, *code),
            Self::MsNotConnected => (StatusCode::CONFLICT, "ms_not_connected"),
            Self::Upstream { status, .. } => {
                tracing::warn!(status, "upstream: {self}");
                let status = if matches!(status, 400 | 404) { *status } else { 502 };
                (StatusCode::from_u16(status).expect("valid status"), "upstream")
            }
            Self::Internal(e) => {
                tracing::error!("internal: {e}");
                (StatusCode::INTERNAL_SERVER_ERROR, "internal")
            }
            Self::Db(e) => {
                tracing::error!("database: {e}");
                (StatusCode::INTERNAL_SERVER_ERROR, "internal")
            }
        };
        (status, Json(json!({"error": code, "detail": self.to_string()}))).into_response()
    }
}

/// The first `max` characters, like Python's `s[:max]`.
pub fn truncate(mut s: String, max: usize) -> String {
    if let Some((i, _)) = s.char_indices().nth(max) {
        s.truncate(i);
    }
    s
}
