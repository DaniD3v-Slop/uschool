//! One cache for what the school services answer (AI-written). A read returns the stored answer at once and fetches
//! a new one in the background once the stored one is older than its kind allows; when that one differs, the user's
//! pages hear of it at `/api/v1/cache/events`. With nothing stored a read waits for the fetch, and a request sent
//! with `Cache-Control: no-cache` waits for a new answer.

use std::{
    collections::HashMap,
    convert::Infallible,
    future::Future,
    sync::{Arc, Mutex, Weak},
    time::Duration,
};

use axum::{
    extract::{Request, State},
    http::header,
    middleware::Next,
    response::{
        Response,
        sse::{Event, KeepAlive, Sse},
    },
};
use futures_util::{Stream, stream};
use serde::{Serialize, de::DeserializeOwned};
use tokio::sync::broadcast;

use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{
    App,
    db::{Db, UserId},
    error::Result,
};

pub fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new().routes(routes!(changes))
}

/// A `changed` event with the kind, such as `microsoft:mail`, whenever a background fetch brought the user a new
/// answer. The stream ends when it falls behind; the browser connects again.
#[utoipa::path(
    get,
    path = "/api/v1/cache/events",
    responses((status = 200, description = "`changed` events, each a kind", content_type = "text/event-stream"))
)]
async fn changes(
    State(app): State<App>,
    user: UserId,
) -> Sse<impl Stream<Item = std::result::Result<Event, Infallible>>> {
    let events = stream::unfold(app.cache.changes(), move |mut changes| async move {
        loop {
            let (owner, kind) = changes.recv().await.ok()?;
            if owner == user {
                return Some((Ok(Event::default().event("changed").data(kind)), changes));
            }
        }
    });
    Sse::new(events).keep_alive(KeepAlive::default())
}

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
const DAY: u64 = 24 * 60 * MINUTE;

pub const ME: Kind = kind("microsoft", "me", 30 * DAY);
pub const NAMES: Kind = kind("microsoft", "names", 30 * DAY);
pub const TEAMS: Kind = kind("microsoft", "teams", DAY);
pub const MAIL: Kind = kind("microsoft", "mail", 0);
pub const ASSIGNMENTS: Kind = kind("microsoft", "assignments", 0);
pub const MOODLE_COURSES: Kind = kind("moodle", "courses", 0);
pub const MOODLE_TASKS: Kind = kind("moodle", "tasks", 0);
pub const UNTIS_WEEK: Kind = kind("untis", "week", MINUTE);
pub const UNTIS_ELEMENTS: Kind = kind("untis", "elements", DAY);

tokio::task_local! {
    static RELOAD: bool;
}

/// Lets the handlers of a request sent with `Cache-Control: no-cache` wait for new answers.
pub async fn reload(req: Request, next: Next) -> Response {
    let reload =
        req.headers().get_all(header::CACHE_CONTROL).iter().any(|v| v.to_str().is_ok_and(|v| v.contains("no-cache")));
    RELOAD.scope(reload, next.run(req)).await
}

fn full(kind: &Kind, key: &str) -> String {
    format!("{}:{}:{key}", kind.service, kind.name)
}

fn reloading() -> bool {
    RELOAD.try_with(|r| *r).unwrap_or(false)
}

type Fetching = tokio::sync::Mutex<()>;
type Locks = HashMap<(UserId, String), Weak<Fetching>>;

#[derive(Clone)]
pub struct Cache {
    db: Arc<Db>,
    /// One lock per entry being fetched, so reads at the same time wait for one fetch instead of each sending one.
    fetching: Arc<Mutex<Locks>>,
    /// The user and kind, such as `microsoft:mail`, of each answer a background fetch changed.
    changed: broadcast::Sender<(UserId, String)>,
}

impl Cache {
    pub fn new(db: Arc<Db>) -> Self {
        Self { db, fetching: Arc::default(), changed: broadcast::Sender::new(64) }
    }

    pub fn changes(&self) -> broadcast::Receiver<(UserId, String)> {
        self.changed.subscribe()
    }

    /// The answer stored under `key` of `kind`, from `fetch` when there is none or the request asks for a new one.
    pub async fn get<T, F>(&self, user: UserId, kind: &Kind, key: &str, fetch: F) -> Result<T>
    where
        T: Serialize + DeserializeOwned + Send + Sync + 'static,
        F: Future<Output = Result<T>> + Send + 'static,
    {
        let key = full(kind, key);
        let reload = reloading();
        let stored = if reload { None } else { self.load::<T>(user, &key).await? };
        let Some((value, age)) = stored else {
            let lock = self.lock(user, &key);
            let _fetching = lock.lock().await;
            // A read that held the lock before may have stored it meanwhile.
            if !reload && let Some((value, _)) = self.load::<T>(user, &key).await? {
                return Ok(value);
            }
            let value = fetch.await?;
            self.store(user, &key, &value).await?;
            return Ok(value);
        };

        let lock = self.lock(user, &key);
        if age > kind.fresh
            && let Ok(fetching) = lock.try_lock_owned()
        {
            let this = self.clone();
            let name = format!("{}:{}", kind.service, kind.name);
            tokio::spawn(async move {
                let _fetching = fetching;
                let stored = match fetch.await {
                    Ok(value) => this.store(user, &key, &value).await,
                    Err(e) => Err(e),
                };
                match stored {
                    Ok(true) => drop(this.changed.send((user, name))),
                    Ok(false) => {}
                    Err(e) => tracing::warn!(key, "cache: {e}"),
                }
            });
        }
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

    pub async fn put<T: Serialize>(&self, user: UserId, kind: &Kind, key: &str, value: &T) -> Result<()> {
        self.store(user, &full(kind, key), value).await.map(drop)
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

    /// Stores `value` and tells whether it differs from the answer stored before.
    async fn store<T: Serialize>(&self, user: UserId, key: &str, value: &T) -> Result<bool> {
        let value = serde_json::to_string(value).map_err(std::io::Error::other)?;
        let sql = "WITH old AS (SELECT value FROM cache WHERE user_id = $1 AND key = $2)
                   INSERT INTO cache (user_id, key, value) VALUES ($1, $2, $3::text::jsonb)
                   ON CONFLICT (user_id, key) DO UPDATE SET value = excluded.value, fetched = now()
                   RETURNING (SELECT value FROM old) IS DISTINCT FROM $3::text::jsonb";
        Ok(self.db.conn().await?.query_one(sql, &[&user, &key, &value]).await?.get(0))
    }

    /// Drops what is stored for `key` of `kind`, e.g. after the user changed it.
    pub async fn drop_key(&self, user: UserId, kind: &Kind, key: &str) -> Result<()> {
        let key = full(kind, key);
        self.db.conn().await?.execute("DELETE FROM cache WHERE user_id = $1 AND key = $2", &[&user, &key]).await?;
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
