//! The API error shape `{"error": code, "detail": text, "service": name}` (AI-written).

use axum::{
    Json,
    extract::rejection::{JsonRejection, PathRejection, QueryRejection},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use utoipa::{ToResponse, ToSchema};

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// What went wrong, for clients to act on; `detail` says the rest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Code {
    BadRequest,
    /// No app session.
    LoginRequired,
    /// The app's login provider or a school service refused the login.
    LoginRefused,
    Forbidden,
    NotFound,
    /// The school service has no stored login for this user.
    NotConnected,
    /// The school service failed.
    Upstream,
    Unavailable,
    Internal,
}

/// The school service an error is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Service {
    Microsoft,
    Untis,
    Moodle,
    Digi4school,
}

impl Service {
    /// The name people know the service by.
    pub fn name(self) -> &'static str {
        match self {
            Self::Microsoft => "Microsoft",
            Self::Untis => "WebUntis",
            Self::Moodle => "Moodle",
            Self::Digi4school => "digi4school",
        }
    }
}

/// The body of every error response.
#[derive(Serialize, ToSchema, ToResponse)]
#[response(description = "An error; `detail` is for people")]
pub struct ErrorBody {
    pub error: Code,
    pub detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service: Option<Service>,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{detail}")]
    Api { status: StatusCode, code: Code, service: Option<Service>, detail: String },

    /// A school service answered with an error; `status` is theirs.
    #[error("{detail}")]
    Upstream { service: Option<Service>, status: u16, detail: String },

    #[error("internal error")]
    Internal(#[from] std::io::Error),

    #[error("internal error")]
    Db(#[from] deadpool_postgres::tokio_postgres::Error),
}

impl Error {
    pub fn new(status: StatusCode, code: Code, detail: impl Into<String>) -> Self {
        Self::Api { status, code, service: None, detail: detail.into() }
    }

    pub fn bad(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, Code::BadRequest, detail)
    }

    pub fn bad_id() -> Self {
        Self::bad("Bad id")
    }

    pub fn not_found(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, Code::NotFound, detail)
    }

    pub fn not_connected(service: Service, detail: impl Into<String>) -> Self {
        Self::new(StatusCode::CONFLICT, Code::NotConnected, detail).of(service)
    }

    pub fn ms_not_connected() -> Self {
        Self::not_connected(Service::Microsoft, "Sign in to Microsoft first")
    }

    /// A school service refused the login the user typed.
    pub fn login_refused(service: Service, detail: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, Code::LoginRefused, detail).of(service)
    }

    pub fn upstream(service: Service, status: u16, detail: impl Into<String>) -> Self {
        Self::Upstream { service: Some(service), status, detail: truncate(detail.into(), 300) }
    }

    /// The same error, about `service`.
    pub fn of(mut self, to: Service) -> Self {
        if let Self::Api { service, .. } | Self::Upstream { service, .. } = &mut self {
            *service = Some(to);
        }
        self
    }

    pub fn is(&self, code: Code) -> bool {
        matches!(self, Self::Api { code: c, .. } if *c == code)
    }

    pub fn service(&self) -> Option<Service> {
        match self {
            Self::Api { service, .. } | Self::Upstream { service, .. } => *service,
            _ => None,
        }
    }
}

/// Upstream transport errors never carry the URL: Moodle file URLs hold the token.
impl From<reqwest::Error> for Error {
    fn from(e: reqwest::Error) -> Self {
        let status = e.status().map_or(502, |s| s.as_u16());
        Self::Upstream { service: None, status, detail: truncate(e.without_url().to_string(), 300) }
    }
}

/// No connection to the database: the app is unavailable until it's back.
impl From<deadpool_postgres::PoolError> for Error {
    fn from(e: deadpool_postgres::PoolError) -> Self {
        Self::new(StatusCode::SERVICE_UNAVAILABLE, Code::Unavailable, e.to_string())
    }
}

impl From<JsonRejection> for Error {
    fn from(e: JsonRejection) -> Self {
        Self::bad(e.body_text())
    }
}

impl From<PathRejection> for Error {
    fn from(e: PathRejection) -> Self {
        Self::bad(e.body_text())
    }
}

impl From<QueryRejection> for Error {
    fn from(e: QueryRejection) -> Self {
        Self::bad(e.body_text())
    }
}

impl Error {
    /// The status and the JSON body a client gets; what it doesn't get is logged.
    pub fn reply(&self) -> (StatusCode, ErrorBody) {
        let (status, code) = match self {
            Self::Api { status, code, .. } => (*status, *code),
            Self::Upstream { status, service, .. } => {
                tracing::warn!(status, ?service, "upstream: {self}");
                let status = if matches!(status, 400 | 404) { *status } else { 502 };
                (StatusCode::from_u16(status).expect("valid status"), Code::Upstream)
            }
            Self::Internal(e) => {
                tracing::error!("internal: {e}");
                (StatusCode::INTERNAL_SERVER_ERROR, Code::Internal)
            }
            Self::Db(e) => {
                tracing::error!("database: {e}");
                (StatusCode::INTERNAL_SERVER_ERROR, Code::Internal)
            }
        };
        (status, ErrorBody { error: code, detail: self.to_string(), service: self.service() })
    }
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let (status, body) = self.reply();
        (status, Json(body)).into_response()
    }
}

/// The first `max` characters, like Python's `s[:max]`.
pub fn truncate(mut s: String, max: usize) -> String {
    if let Some((i, _)) = s.char_indices().nth(max) {
        s.truncate(i);
    }
    s
}
