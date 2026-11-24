//! digi4school.at client, written by an AI. There is no API: it makes the calls the website makes. A login
//! with `indefinite=1` gives a long-lived `digi4s` cookie, which [`Client::session`] hands out so callers can
//! keep it instead of the password. Opening a book runs the LTI hops to the viewer host, after which every
//! file of the book is a plain GET under the viewer address ([`Viewer`]).
//!
//! Redirects and LTI form actions are followed only to the trusted domains, so digi4school's answers can't
//! send the client anywhere else.

pub mod files;
mod viewer;

use std::sync::Arc;

use bytes::Bytes;
use reqwest::{
    Method, Response, StatusCode,
    cookie::{CookieStore, Jar},
    header, redirect,
};
use serde::Deserialize;
use url::Url;

pub use viewer::{File, Viewer};

const SESSION: &str = "digi4s";
const MAX_REDIRECTS: usize = 10;
const MAX_HOPS: usize = 4;
/// The largest file read into memory.
pub const MAX_FILE: usize = 64 << 20;
const UA: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36";

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, Clone, thiserror::Error)]
pub enum Error {
    /// Wrong email or password. Accounts get locked, so never send this login again.
    #[error("digi4school rejects the login")]
    InvalidLogin,

    /// The session cookie no longer works: the user has to log in again.
    #[error("digi4school ended the session")]
    SessionExpired,

    #[error("digi4school did not open the book")]
    OpenFailed,

    /// A path that leaves the book's viewer folder.
    #[error("{0} is outside the book")]
    BadPath(String),

    /// Transport errors, HTTP errors and unexpected answers.
    #[error("{0}")]
    Http(String),
}

impl Error {
    fn transport(e: reqwest::Error) -> Self {
        Self::Http(format!("digi4school: {}", reason(&e.without_url())))
    }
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

/// The sites a client talks to. Redirects, LTI forms and viewer hosts must lie in `domains`.
#[derive(Debug, Clone)]
pub struct Sites {
    pub base: Url,
    pub domains: Vec<String>,
}

impl Default for Sites {
    fn default() -> Self {
        Self {
            base: Url::parse("https://digi4school.at/").expect("static URL"),
            domains: vec!["digi4school.at".into(), "hpthek.at".into()],
        }
    }
}

/// HTTPS only; plain HTTP only to an IP address, which digi4school never redirects to (tests).
fn trusted(domains: &[String], url: &Url) -> bool {
    let Some(host) = url.host_str() else { return false };
    (url.scheme() == "https" || url.scheme() == "http" && host.parse::<std::net::IpAddr>().is_ok())
        && domains.iter().any(|d| host == d || host.strip_suffix(d.as_str()).is_some_and(|s| s.ends_with('.')))
}

/// One account's connection. Clones share the cookies.
#[derive(Clone)]
pub struct Client {
    http: reqwest::Client,
    sites: Arc<Sites>,
    jar: Arc<Jar>,
}

/// A book on the shelf.
#[derive(Debug, Clone, PartialEq)]
pub struct Book {
    pub id: i64,
    /// What the website opens the book by; it differs per school year.
    pub code: String,
    pub title: String,
    pub publisher: String,
}

impl Client {
    /// `http` carries the caller's timeouts; the client adds its cookies and redirect rules. `session` is a
    /// value [`Client::session`] gave out before.
    pub fn new(http: reqwest::ClientBuilder, sites: Sites, session: Option<&str>) -> reqwest::Result<Self> {
        let jar = Arc::new(Jar::default());
        if let (Some(value), Some(host)) = (session, sites.base.host_str()) {
            // A domain cookie reaches the subdomains as well; IP addresses (tests) can only hold host cookies.
            let domain =
                if host.parse::<std::net::IpAddr>().is_err() { format!("; Domain={host}") } else { String::new() };
            let secure = if sites.base.scheme() == "https" { "; Secure" } else { "" };
            jar.add_cookie_str(&format!("{SESSION}={value}{domain}; Path=/{secure}"), &sites.base);
        }
        let domains = sites.domains.clone();
        let policy = redirect::Policy::custom(move |a| {
            if a.previous().len() > MAX_REDIRECTS {
                a.error("digi4school redirects too often")
            } else if trusted(&domains, a.url()) {
                a.follow()
            } else {
                a.stop()
            }
        });
        let http = http.cookie_provider(jar.clone()).redirect(policy).build()?;
        Ok(Self { http, sites: Arc::new(sites), jar })
    }

    /// The session cookie, if there is one.
    pub fn session(&self) -> Option<String> {
        let header = self.jar.cookies(&self.sites.base)?;
        header.to_str().ok()?.split("; ").find_map(|c| c.strip_prefix(SESSION)?.strip_prefix('=').map(str::to_owned))
    }

    /// Logs in once. [`Error::InvalidLogin`] when digi4school refuses the login.
    pub async fn login(&self, email: &str, password: &str) -> Result<()> {
        let form = [("email", email), ("password", password), ("indefinite", "1")].map(|(k, v)| (k.into(), v.into()));
        let res = self.send(Method::POST, self.url("br/xhr/login"), Some(&form)).await?;
        if res.status() != StatusCode::OK {
            return Err(Error::Http(format!("digi4school login failed: HTTP {}", res.status())));
        }
        if text(res).await?.trim() != "OK" {
            return Err(Error::InvalidLogin);
        }
        Ok(())
    }

    /// The books of the account, newest school year first, once per book.
    pub async fn shelf(&self) -> Result<Vec<Book>> {
        #[derive(Deserialize)]
        struct Synch {
            #[serde(default)]
            books: Vec<Entry>,
        }
        #[derive(Deserialize)]
        struct Entry {
            id: Option<i64>,
            code: Option<serde_json::Value>,
            title: Option<String>,
            publisher: Option<String>,
        }

        let res = self.send(Method::GET, self.url("br/xhr/v2/synch"), None).await?;
        // 260 means the session ran out; a login page instead of JSON means the same.
        if res.status() != StatusCode::OK {
            return Err(if res.status().as_u16() == 260 {
                Error::SessionExpired
            } else {
                Error::Http(format!("digi4school shelf: HTTP {}", res.status()))
            });
        }
        let synch: Synch = serde_json::from_slice(&bytes(res).await?).map_err(|_| Error::SessionExpired)?;

        let mut books: Vec<Book> = vec![];
        for e in synch.books {
            let code = match e.code {
                Some(serde_json::Value::String(s)) => s,
                Some(serde_json::Value::Number(n)) => n.to_string(),
                _ => continue,
            };
            let Some(id) = e.id else { continue };
            if code.is_empty() || books.iter().any(|b| b.id == id) {
                continue;
            }
            let trim = |s: Option<String>| s.unwrap_or_default().trim().to_owned();
            books.push(Book { id, code, title: trim(e.title), publisher: trim(e.publisher) });
        }
        Ok(books)
    }

    /// Runs the LTI hops of book `code` and returns its viewer.
    pub async fn open(&self, code: &str) -> Result<Viewer> {
        let (base, index) = self.launch(code).await?;
        Ok(Viewer::new(self.clone(), code.to_owned(), base, index))
    }

    /// `GET /ebook/<code>` answers an auto-submit form; each form's answer is the next form, until the viewer
    /// host redirects to the book. Returns the viewer folder and its index page.
    async fn launch(&self, code: &str) -> Result<(Url, String)> {
        if code.is_empty() || !code.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            return Err(Error::OpenFailed);
        }
        let mut res = self.send(Method::GET, self.url(&format!("ebook/{code}")), None).await?;
        for _ in 0..MAX_HOPS {
            let (url, status) = (res.url().clone(), res.status());
            let page = text(res).await?;
            let Some(form) = files::form(&page) else {
                return self.viewer_or_why(url, status, page).await;
            };
            let action = url.join(&form.action).map_err(|_| Error::OpenFailed)?;
            if !trusted(&self.sites.domains, &action) {
                return Err(Error::Http("digi4school sends the book to an unknown host".into()));
            }
            res = self.send(form.method, action, Some(&form.fields)).await?;
        }
        let (url, status) = (res.url().clone(), res.status());
        self.viewer_or_why(url, status, text(res).await?).await
    }

    async fn viewer_or_why(&self, url: Url, status: StatusCode, page: String) -> Result<(Url, String)> {
        if status == StatusCode::OK && url.origin() != self.sites.base.origin() && url.path().contains("/ebook/") {
            let mut base = url;
            if !base.path().ends_with('/') {
                let dir = base.path().rsplit_once('/').map_or("/", |(d, _)| d).to_owned() + "/";
                base.set_path(&dir);
            }
            base.set_query(None);
            return Ok((base, page));
        }
        // A book the account has no licence for and a lost session both end here; the shelf tells them apart.
        let res = self.send(Method::GET, self.url("br/xhr/v2/synch"), None).await?;
        Err(if res.status().as_u16() == 260 { Error::SessionExpired } else { Error::OpenFailed })
    }

    fn url(&self, path: &str) -> Url {
        self.sites.base.join(path).expect("relative path")
    }

    async fn send(&self, method: Method, url: Url, form: Option<&[(String, String)]>) -> Result<Response> {
        let mut req = self
            .http
            .request(method, url)
            .header(header::USER_AGENT, UA)
            .header(header::ACCEPT_LANGUAGE, "de-AT,de;q=0.9");
        if let Some(form) = form {
            req = req.form(form);
        }
        req.send().await.map_err(Error::transport)
    }
}

/// The body, refused past [`MAX_FILE`] without reading it all.
async fn bytes(mut res: Response) -> Result<Bytes> {
    if res.content_length().is_some_and(|n| n > MAX_FILE as u64) {
        return Err(Error::Http("digi4school file too large".into()));
    }
    let mut out = Vec::new();
    while let Some(chunk) = res.chunk().await.map_err(Error::transport)? {
        if out.len() + chunk.len() > MAX_FILE {
            return Err(Error::Http("digi4school file too large".into()));
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out.into())
}

async fn text(res: Response) -> Result<String> {
    Ok(String::from_utf8_lossy(&bytes(res).await?).into_owned())
}
