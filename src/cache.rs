//! One cache for what the school services answer (AI-written). A read returns the stored answer at once, and the
//! response says its age (`Age`) and how long its kind counts as fresh (`max-age`), with an `ETag`. A client that got
//! a stale answer asks again with `Cache-Control: no-cache`, which waits for a new answer, and `If-None-Match`, which
//! turns an unchanged one into `304 Not Modified`. With nothing stored a read waits for the fetch.

use std::{
    collections::HashMap,
    future::Future,
    sync::{Arc, Mutex, Weak},
    time::Duration,
};

use axum::{
    body::Body,
    extract::Request,
    http::{HeaderValue, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use base64::Engine;
use serde::{Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};

use crate::{
    db::{Db, UserId},
    error::Result,
    extract,
};

/// A kind of data and how long an answer of it counts as fresh.
pub struct Kind {
    pub service: &'static str,
    pub name: &'static str,
    pub fresh: Duration,
}

const fn kind(service: &'static str, name: &'static str, secs: u64) -> Kind {
    Kind { service, name, fresh: Duration::from_secs(secs) }
}

const MINUTE: u64 = 60;
const HOUR: u64 = 60 * MINUTE;
const DAY: u64 = 24 * HOUR;

pub const ME: Kind = kind("microsoft", "me", 30 * DAY);
pub const NAMES: Kind = kind("microsoft", "names", 30 * DAY);
pub const CHAT_MEMBERS: Kind = kind("microsoft", "chat-members", DAY);
pub const TEAMS: Kind = kind("microsoft", "teams", DAY);
pub const MAIL: Kind = kind("microsoft", "mail", MINUTE);
pub const ASSIGNMENTS: Kind = kind("microsoft", "assignments", 5 * MINUTE);
pub const MOODLE_COURSES: Kind = kind("moodle", "courses", HOUR);
pub const MOODLE_COURSE: Kind = kind("moodle", "course", 5 * MINUTE);
pub const MOODLE_GRADES: Kind = kind("moodle", "grades", 5 * MINUTE);
pub const MOODLE_TASKS: Kind = kind("moodle", "tasks", 5 * MINUTE);
pub const UNTIS_WEEK: Kind = kind("untis", "week", MINUTE);
pub const UNTIS_ELEMENTS: Kind = kind("untis", "elements", DAY);

/// The age and freshness of a stored answer a response holds.
#[derive(Clone, Copy)]
struct Read {
    age: Duration,
    fresh: Duration,
}

impl Read {
    fn overdue(self) -> f64 {
        self.age.as_secs_f64() - self.fresh.as_secs_f64()
    }
}

struct Scope {
    reload: bool,
    /// The stalest answer read so far, which the response's `Age` and `max-age` describe.
    stalest: Mutex<Option<Read>>,
}

tokio::task_local! {
    static SCOPE: Arc<Scope>;
}

/// Lets the handlers of a request sent with `Cache-Control: no-cache` wait for new answers, and gives a JSON response
/// made from cached answers its `Age`, `Cache-Control` and `ETag`, or `304 Not Modified` when it matches
/// `If-None-Match`.
pub async fn scope(req: Request, next: Next) -> Response {
    let scope = Arc::new(Scope { reload: extract::fresh(req.headers()), stalest: Mutex::default() });
    let known = req.headers().get(header::IF_NONE_MATCH).cloned();
    let res = SCOPE.scope(scope.clone(), next.run(req)).await;

    let Some(read) = *scope.stalest.lock().expect("lock") else { return res };
    let json = res.headers().get(header::CONTENT_TYPE).is_some_and(|t| t.as_bytes().starts_with(b"application/json"));
    if res.status() != StatusCode::OK || !json {
        return res;
    }
    let (mut parts, body) = res.into_parts();
    let Ok(bytes) = axum::body::to_bytes(body, usize::MAX).await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };

    let tag = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&Sha256::digest(&bytes)[..16]);
    let tag = format!("W/\"{tag}\"");
    let control = format!("private, no-cache, max-age={}", read.fresh.as_secs());
    let headers = &mut parts.headers;
    headers.insert(header::AGE, read.age.as_secs().into());
    headers.insert(header::CACHE_CONTROL, HeaderValue::try_from(control).expect("ascii"));
    headers.insert(header::ETAG, HeaderValue::try_from(&tag).expect("ascii"));

    if known.is_some_and(|known| matches(&known, &tag)) {
        parts.status = StatusCode::NOT_MODIFIED;
        parts.headers.remove(header::CONTENT_TYPE);
        parts.headers.remove(header::CONTENT_LENGTH);
        return Response::from_parts(parts, Body::empty());
    }
    Response::from_parts(parts, Body::from(bytes))
}

/// Weak comparison, as `If-None-Match` asks for.
fn matches(known: &HeaderValue, tag: &str) -> bool {
    let bare = |t: &str| t.trim().trim_start_matches("W/").to_owned();
    known.to_str().is_ok_and(|known| known.split(',').any(|k| k.trim() == "*" || bare(k) == bare(tag)))
}

fn full(kind: &Kind, key: &str) -> String {
    format!("{}:{}:{key}", kind.service, kind.name)
}

fn reloading() -> bool {
    SCOPE.try_with(|s| s.reload).unwrap_or(false)
}

fn note(read: Read) {
    let _ = SCOPE.try_with(|s| {
        let mut stalest = s.stalest.lock().expect("lock");
        if stalest.is_none_or(|before| read.overdue() > before.overdue()) {
            *stalest = Some(read);
        }
    });
}

type Fetching = tokio::sync::Mutex<()>;
type Locks = HashMap<(UserId, String), Weak<Fetching>>;

#[derive(Clone)]
pub struct Cache {
    db: Arc<Db>,
    /// One lock per entry being fetched, so reads at the same time wait for one fetch instead of each sending one.
    fetching: Arc<Mutex<Locks>>,
}

impl Cache {
    pub fn new(db: Arc<Db>) -> Self {
        Self { db, fetching: Arc::default() }
    }

    /// The answer stored under `key` of `kind`, from `fetch` when there is none or the request asks for a new one.
    pub async fn get<T, F>(&self, user: UserId, kind: &Kind, key: &str, fetch: F) -> Result<T>
    where
        T: Serialize + DeserializeOwned,
        F: Future<Output = Result<T>>,
    {
        let key = full(kind, key);
        let reload = reloading();
        if !reload && let Some((value, age)) = self.load::<T>(user, &key).await? {
            note(Read { age, fresh: kind.fresh });
            return Ok(value);
        }

        let lock = self.lock(user, &key);
        let _fetching = lock.lock().await;
        // A read that held the lock before may have stored it meanwhile.
        if !reload && let Some((value, age)) = self.load::<T>(user, &key).await? {
            note(Read { age, fresh: kind.fresh });
            return Ok(value);
        }
        let value = fetch.await?;
        self.store(user, &key, &value).await?;
        note(Read { age: Duration::ZERO, fresh: kind.fresh });
        Ok(value)
    }

    fn lock(&self, user: UserId, key: &str) -> Arc<Fetching> {
        let mut fetching = self.fetching.lock().expect("lock");
        fetching.retain(|_, l| l.strong_count() > 0);
        let entry = fetching.entry((user, key.to_owned())).or_default();
        entry.upgrade().unwrap_or_else(|| {
            let lock = Arc::default();
            *entry = Arc::downgrade(&lock);
            lock
        })
    }

    /// The answer stored under `key` while it is fresh, for data a caller merges itself, such as names it adds to.
    pub async fn fresh<T: DeserializeOwned>(&self, user: UserId, kind: &Kind, key: &str) -> Result<Option<T>> {
        if reloading() {
            return Ok(None);
        }
        Ok(self.load(user, &full(kind, key)).await?.filter(|(_, age)| *age <= kind.fresh).map(|(v, _)| v))
    }

    /// The answer stored under `key` of any age, also during a reload: what a caller falls back to when asking anew
    /// fails, and whether it is still fresh.
    pub async fn stored<T: DeserializeOwned>(&self, user: UserId, kind: &Kind, key: &str) -> Result<Option<(T, bool)>> {
        let fresh = |age| !reloading() && age <= kind.fresh;
        Ok(self.load(user, &full(kind, key)).await?.map(|(v, age)| (v, fresh(age))))
    }

    pub async fn put<T: Serialize>(&self, user: UserId, kind: &Kind, key: &str, value: &T) -> Result<()> {
        self.store(user, &full(kind, key), value).await
    }

    /// The stored answer and its age; an answer of an older shape counts as none.
    async fn load<T: DeserializeOwned>(&self, user: UserId, key: &str) -> Result<Option<(T, Duration)>> {
        let sql = "SELECT value::text, extract(epoch FROM now() - fetched)::float8 FROM cache WHERE user_id = $1 AND key = $2";
        let row = self.db.conn().await?.query_opt(sql, &[&user, &key]).await?;
        Ok(row.and_then(|r| {
            let value = serde_json::from_str(r.get::<_, &str>(0)).ok()?;
            Some((value, Duration::from_secs_f64(r.get::<_, f64>(1).max(0.0))))
        }))
    }

    async fn store<T: Serialize>(&self, user: UserId, key: &str, value: &T) -> Result<()> {
        let value = serde_json::to_string(value).map_err(std::io::Error::other)?;
        let sql = "INSERT INTO cache (user_id, key, value) VALUES ($1, $2, $3::text::jsonb)
                   ON CONFLICT (user_id, key) DO UPDATE SET value = excluded.value, fetched = now()";
        self.db.conn().await?.execute(sql, &[&user, &key, &value]).await?;
        Ok(())
    }

    /// Drops what is stored for `key` of `kind`, e.g. after the user changed it.
    pub async fn drop_key(&self, user: UserId, kind: &Kind, key: &str) -> Result<()> {
        let key = full(kind, key);
        self.db.conn().await?.execute("DELETE FROM cache WHERE user_id = $1 AND key = $2", &[&user, &key]).await?;
        Ok(())
    }

    /// Marks everything stored under a prefix stale, so it is still shown but asked anew.
    pub async fn outdate(&self, user: UserId, prefix: &str) -> Result<()> {
        let prefix = format!("{prefix}:%");
        let sql = "UPDATE cache SET fetched = 'epoch' WHERE user_id = $1 AND key LIKE $2";
        self.db.conn().await?.execute(sql, &[&user, &prefix]).await?;
        Ok(())
    }

    /// Drops everything stored under a prefix such as `microsoft` or `microsoft:mail`, e.g. when the user
    /// disconnects a service.
    pub async fn forget(&self, user: UserId, prefix: &str) -> Result<()> {
        let prefix = format!("{prefix}:%");
        self.db
            .conn()
            .await?
            .execute("DELETE FROM cache WHERE user_id = $1 AND key LIKE $2", &[&user, &prefix])
            .await?;
        Ok(())
    }
}
