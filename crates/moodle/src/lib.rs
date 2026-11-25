//! Moodle client through the mobile app web service `moodle_mobile_app` (AI-written), plus the website pages that
//! have no app API ([`web`], [`publication`]). Stateless: callers keep the token and decide about retries. A
//! rejected password is [`Error::InvalidLogin`]; schools lock accounts, so never log in again with it.

mod files;
pub mod publication;
pub mod web;
pub mod ws;

use bytes::Bytes;
use serde::{Deserialize, Serialize, de::IgnoredAny};
use url::Url;

pub use files::{File, file_path};
pub use ws::Function;

const SERVICE: &str = "moodle_mobile_app";
/// The largest answer or page read into memory; files stream instead.
const MAX_ANSWER: usize = 32 << 20;

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, Clone, thiserror::Error)]
pub enum Error {
    /// Wrong user name or password: never log in with it again.
    #[error("{0}")]
    InvalidLogin(String),

    /// The token expired or was revoked: get a new one.
    #[error("Moodle no longer accepts the token")]
    InvalidToken,

    /// An exception Moodle answered, with its error code.
    #[error("{message}")]
    Moodle { code: String, message: String },

    /// An address that is not a file of this Moodle; the token never goes there.
    #[error("{0}")]
    BadUrl(&'static str),

    #[error("{0}")]
    NotFound(String),

    /// What the user asks for is not possible (closed, too many files, too big).
    #[error("{0}")]
    Refused(String),

    /// The website refuses the password the web service accepts.
    #[error("Moodle refuses the website login")]
    WebLogin,

    /// The website session ended: log in again.
    #[error("Moodle website session lost")]
    LoggedOut,

    /// Transport errors, HTTP errors and unexpected answers.
    #[error("{0}")]
    Http(String),
}

impl Error {
    fn transport(what: &str, e: reqwest::Error) -> Self {
        Self::Http(format!("{what}: {}", reason(&e.without_url())))
    }
}

/// A whole answer, at most [`MAX_ANSWER`] bytes after decompression.
async fn read(what: &str, mut res: reqwest::Response) -> Result<Bytes> {
    let too_large = || Error::Http(format!("{what}: the answer is larger than {} MB", MAX_ANSWER >> 20));
    if res.content_length().is_some_and(|n| n > MAX_ANSWER as u64) {
        return Err(too_large());
    }
    let mut out = Vec::new();
    while let Some(chunk) = res.chunk().await.map_err(|e| Error::transport(what, e))? {
        if out.len() + chunk.len() > MAX_ANSWER {
            return Err(too_large());
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out.into())
}

async fn read_text(what: &str, res: reqwest::Response) -> Result<String> {
    Ok(String::from_utf8_lossy(&read(what, res).await?).into_owned())
}

/// What went wrong on the way, in words a user can act on; reqwest's own text is "error sending request".
fn reason(e: &reqwest::Error) -> String {
    if e.is_timeout() {
        "no answer in time".into()
    } else if e.is_connect() {
        "can't connect".into()
    } else {
        e.to_string()
    }
}

/// One Moodle site. `http` must not follow redirects: file addresses carry the token.
#[derive(Clone)]
pub struct Client {
    http: reqwest::Client,
    base: Url,
}

#[derive(Deserialize)]
struct TokenAnswer {
    token: Option<String>,
    error: Option<String>,
    errorcode: Option<String>,
}

/// An error answer: Moodle sends exceptions with HTTP 200.
#[derive(Deserialize)]
struct Exception {
    exception: Option<IgnoredAny>,
    errorcode: Option<String>,
    message: Option<String>,
    error: Option<String>,
}

fn exception(body: &[u8]) -> Option<Error> {
    if body.first() != Some(&b'{') {
        return None;
    }
    let e: Exception = serde_json::from_slice(body).ok()?;
    if e.exception.is_none() && e.errorcode.is_none() {
        return None;
    }
    let code = e.errorcode.unwrap_or_default();
    if code == "invalidtoken" {
        return Some(Error::InvalidToken);
    }
    let message = e.message.or(e.error).unwrap_or_else(|| "Moodle error".into());
    Some(Error::Moodle { code, message })
}

impl Client {
    pub fn new(http: reqwest::Client, mut base: Url) -> Self {
        if !base.path().ends_with('/') {
            base.set_path(&format!("{}/", base.path()));
        }
        Self { http, base }
    }

    /// The site root, with a trailing slash.
    pub fn base(&self) -> &Url {
        &self.base
    }

    fn url(&self, path: &str) -> Url {
        self.base.join(path).expect("relative Moodle path")
    }

    /// One password login at `login/token.php`.
    pub async fn login(&self, user: &str, password: &str) -> Result<String> {
        let form = [("username", user), ("password", password), ("service", SERVICE)];
        let res = self.http.post(self.url("login/token.php")).form(&form).send().await;
        let res = res.map_err(|e| Error::transport("Moodle login", e))?;
        let body = read("Moodle login", res).await?;
        let out: TokenAnswer =
            serde_json::from_slice(&body).map_err(|_| Error::Http("Moodle login: no JSON answer".into()))?;
        if let Some(token) = out.token.filter(|t| !t.is_empty()) {
            return Ok(token);
        }
        let message = out.error.unwrap_or_else(|| "Moodle login failed".into());
        Err(match out.errorcode.as_deref() {
            Some("invalidlogin") => Error::InvalidLogin(message),
            code => Error::Moodle { code: code.unwrap_or_default().into(), message },
        })
    }

    /// The raw JSON answer of a web service function, after the error check.
    pub async fn call_raw(&self, token: &str, function: &str, params: &impl Serialize) -> Result<Bytes> {
        let mut form = ws::flatten(params);
        form.extend([
            ("wstoken".into(), token.into()),
            ("wsfunction".into(), function.into()),
            ("moodlewsrestformat".into(), "json".into()),
        ]);
        let res = self.http.post(self.url("webservice/rest/server.php")).form(&form).send().await;
        let res = res.map_err(|e| Error::transport(function, e))?;
        if res.status() != 200 {
            return Err(Error::Http(format!("{function}: HTTP {}", res.status().as_u16())));
        }
        let body = read(function, res).await?;
        match exception(&body) {
            Some(e) => Err(e),
            None => Ok(body),
        }
    }

    pub async fn call<F: Function>(&self, token: &str, f: &F) -> Result<F::Output> {
        ws::parse::<F>(&self.call_raw(token, F::NAME, f).await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exceptions_are_found_in_error_answers_only() {
        assert!(exception(br#"[{"id": 1}]"#).is_none());
        assert!(exception(br#"{"userid": 7}"#).is_none());
        assert!(matches!(exception(br#"{"exception": "x", "errorcode": "invalidtoken"}"#), Some(Error::InvalidToken)));
        let e = exception(br#"{"exception": "x", "errorcode": "nopermission", "message": "No"}"#);
        assert!(matches!(e, Some(Error::Moodle { code, message }) if code == "nopermission" && message == "No"));
    }
}
