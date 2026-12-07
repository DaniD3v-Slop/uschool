//! Microsoft (AI-written): device login and tokens, the Teams chat service, Graph and the Assignments backend. Every
//! function returns the app's own API shapes (docs/API.md), never raw upstream JSON.

pub mod assignments;
pub mod chats;
pub mod mail;
pub mod people;
pub mod routes;
mod session;
pub mod teams;

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, Weak},
    time::SystemTime,
};

use futures_util::StreamExt;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC};
use reqwest::{Method, Response};
use serde::de::DeserializeOwned;
use serde_json::Value;
use url::Url;

use crate::{
    cache::Cache,
    config::Upstreams,
    db::{Db, UserId},
    error::{Error, Result, Service},
};

pub use session::Device;

/// Every user's Microsoft account. An account object lives as long as the process: two objects for one user would
/// race on the rotating refresh token.
pub struct Accounts {
    http: reqwest::Client,
    /// For the chat service: it follows no redirects.
    chat_http: reqwest::Client,
    up: Upstreams,
    db: Arc<Db>,
    cache: Cache,
    signed: mail::SignedCache,
    map: Mutex<HashMap<UserId, Arc<Microsoft>>>,
}

impl Accounts {
    pub fn new(http: reqwest::Client, chat_http: reqwest::Client, up: Upstreams, db: Arc<Db>, cache: Cache) -> Self {
        Self { http, chat_http, up, db, cache, signed: mail::signed_cache(), map: Mutex::default() }
    }

    pub async fn get(&self, user: UserId) -> Result<Arc<Microsoft>> {
        if let Some(account) = self.map.lock().expect("lock").get(&user) {
            return Ok(account.clone());
        }

        let refresh = self.db.login::<session::Stored>(user, session::SERVICE).await?.map(|s| s.refresh_token);
        // A request that loaded the account meanwhile wins.
        let mut map = self.map.lock().expect("lock");
        Ok(map
            .entry(user)
            .or_insert_with(|| Arc::new_cyclic(|this| Microsoft::new(self, user, refresh, this.clone())))
            .clone())
    }
}

/// One user's Microsoft account.
pub struct Microsoft {
    http: reqwest::Client,
    chat_http: reqwest::Client,
    up: Upstreams,
    db: Arc<Db>,
    cache: Cache,
    /// The account itself, for fetches that go on in the background.
    this: Weak<Microsoft>,
    user: UserId,
    refresh: Mutex<Option<String>>,
    /// Access tokens per scope with their expiry.
    access: Mutex<HashMap<&'static str, (String, SystemTime)>>,
    /// Serializes refresh-token exchanges and changes of the stored login, so a rotated refresh token is never used
    /// twice and a logout can't come between a device login's check and its save.
    refreshing: tokio::sync::Mutex<()>,
    skype: Mutex<Option<session::Skype>>,
    device: Mutex<Option<Device>>,
    /// Ids of the mail folders a conversation view leaves out.
    mail_skip: Mutex<Vec<String>>,
    signed: mail::SignedCache,
    chat_changes: chats::Changes,
    chat_watching: std::sync::atomic::AtomicBool,
    /// This server's endpoint at the chat service, which Trouter pushes to.
    endpoint: String,
}

/// Python's `quote(s, safe="")`: everything but letters, digits and `_.-~`.
/// Without it, Graph reports a submission returned for revision ("reassigned") as plain "returned".
const NEW_ENUMS: &str = "include-unknown-enum-members";

pub(crate) const COMPONENT: &AsciiSet = &NON_ALPHANUMERIC.remove(b'_').remove(b'.').remove(b'-').remove(b'~');

/// A random UUID in its usual text form.
fn uuid() -> String {
    let b: [u8; 16] = rand::random();
    let hex: String = b.iter().map(|b| format!("{b:02x}")).collect();
    format!("{}-{}-4{}-a{}-{}", &hex[..8], &hex[8..12], &hex[13..16], &hex[17..20], &hex[20..32])
}

/// `base` with the path segments appended (each percent-encoded, so ids can't add path or query) and `query`.
pub fn join(base: &Url, segments: &[&str], query: Option<&str>) -> Url {
    let mut url = base.clone();
    url.path_segments_mut().expect("upstream base URLs have a path").pop_if_empty().extend(segments);
    url.set_query(query);
    url
}

/// A non-empty string field; Python's `x.get(k) or ...`.
pub(crate) fn text(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| !s.is_empty())
}

/// Python's `str()` of a JSON value, for fields that aren't always strings; null gives "".
pub(crate) fn show(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// Turns an error status into `Error::Upstream`, with Graph's error message when there is one.
async fn check(res: Response) -> Result<Response> {
    let status = res.status();
    if !status.is_client_error() && !status.is_server_error() {
        return Ok(res);
    }

    let body =
        capped(res, 64 << 10, "Error").await.map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let detail = serde_json::from_str::<Value>(&body)
        .ok()
        .and_then(|v| match &v["error"]["message"] {
            Value::Null => None,
            Value::String(s) => Some(s.clone()),
            other => Some(other.to_string()),
        })
        .unwrap_or(body);
    Err(Error::upstream(Service::Microsoft, status.as_u16(), detail))
}

/// The whole body, refused past `max` bytes whatever the upstream announced.
async fn capped(res: Response, max: usize, what: &str) -> Result<Vec<u8>> {
    let too_large = || Error::upstream(Service::Microsoft, 502, format!("{what} larger than {} MB", max >> 20));
    if res.content_length().is_some_and(|n| n > max as u64) {
        return Err(too_large());
    }

    let mut data = Vec::new();
    let mut body = res.bytes_stream();
    while let Some(chunk) = body.next().await {
        let chunk = chunk?;
        if data.len() + chunk.len() > max {
            return Err(too_large());
        }
        data.extend_from_slice(&chunk);
    }
    Ok(data)
}

/// Graph, Teams and login answers are JSON far below this; a larger one is refused instead of held in memory.
const MAX_ANSWER: usize = 32 << 20;

trait Capped {
    async fn json_capped<T: DeserializeOwned>(self) -> Result<T>;
}

impl Capped for Response {
    async fn json_capped<T: DeserializeOwned>(self) -> Result<T> {
        let body = capped(self, MAX_ANSWER, "Answer").await?;
        serde_json::from_slice(&body)
            .map_err(|e| Error::upstream(Service::Microsoft, 502, format!("Unreadable answer: {e}")))
    }
}

impl Microsoft {
    fn new(accounts: &Accounts, user: UserId, refresh: Option<String>, this: Weak<Microsoft>) -> Self {
        Self {
            http: accounts.http.clone(),
            chat_http: accounts.chat_http.clone(),
            up: accounts.up.clone(),
            db: accounts.db.clone(),
            cache: accounts.cache.clone(),
            this,
            user,
            refresh: Mutex::new(refresh),
            access: Mutex::default(),
            refreshing: tokio::sync::Mutex::default(),
            skype: Mutex::default(),
            device: Mutex::default(),
            mail_skip: Mutex::default(),
            signed: accounts.signed.clone(),
            chat_changes: tokio::sync::broadcast::channel(16).0,
            chat_watching: Default::default(),
            endpoint: uuid(),
        }
    }

    fn arc(&self) -> Arc<Self> {
        self.this.upgrade().expect("an account's methods run while it is held")
    }

    pub fn graph_url(&self, segments: &[&str], query: Option<&str>) -> Url {
        join(&self.up.graph, segments, query)
    }

    /// Graph drive item URLs (how assignment files are stored) start with this.
    pub fn drives_prefix(&self) -> String {
        format!("{}drives/", self.up.graph)
    }

    async fn bearer(&self, method: Method, url: Url) -> Result<reqwest::RequestBuilder> {
        let token = self.token(session::GRAPH).await?;
        Ok(self.http.request(method, url).bearer_auth(token))
    }

    async fn graph<T: DeserializeOwned>(&self, url: Url) -> Result<T> {
        check(self.bearer(Method::GET, url).await?.send().await?).await?.json_capped().await
    }

    /// A call to the Assignments backend; `body` goes as JSON.
    async fn edu(&self, method: Method, segments: &[&str], body: Option<Value>) -> Result<Response> {
        let mut req =
            self.bearer(method, join(&self.up.assignments, segments, None)).await?.header("prefer", NEW_ENUMS);
        if let Some(body) = body {
            req = req.json(&body);
        }
        check(req.send().await?).await
    }

    /// A call to the regional chat service; `url` builds the address from its base.
    async fn chat(
        &self,
        method: Method,
        url: impl FnOnce(&Url) -> Result<Url>,
        body: Option<Value>,
    ) -> Result<Response> {
        let (token, base) = self.skype().await?;
        let mut req =
            self.chat_http.request(method, url(&base)?).header("Authentication", format!("skypetoken={token}"));
        if let Some(body) = body {
            req = req.json(&body);
        }
        check(req.send().await?).await
    }
}
