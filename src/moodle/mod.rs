//! Moodle access for each user, written by an AI. Reads go through the web service with a token from the stored
//! login; publications need a website session, since the web service can't change them. Once Moodle rejects a
//! login, it's never sent again until the user changes it, because the school locks accounts after a few wrong
//! passwords.

mod html;
pub mod routes;
mod submit;
pub mod views;

use std::{
    future::Future,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use axum::http::StatusCode;
use bytes::Bytes;
use moodle::{Client, Function, web::WebSession};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use utoipa::ToSchema;

use crate::{
    cache::{self, Cache},
    config::Config,
    db::{Db, UserId},
    error::{Code, Error, Result, Service, truncate},
    login::{Cooldown, PerUser},
    uploads::Uploads,
};

const SERVICE: &str = "moodle";
const CACHE_TTL: Duration = Duration::from_secs(60);
const CACHE_BYTES: u64 = 32 << 20;
/// A Moodle call slower than this is logged.
const SLOW: Duration = Duration::from_secs(2);

#[derive(Serialize, Deserialize, Clone)]
struct Login {
    user: String,
    password: String,
}

#[derive(Serialize, ToSchema)]
#[schema(as = moodle::Status)]
pub struct Status {
    connected: bool,
    /// The configured Moodle site.
    url: String,
    user: String,
    /// Moodle rejected the stored login; nothing is sent with it until it changes.
    blocked: bool,
}

#[derive(Deserialize, ToSchema)]
#[schema(as = moodle::LoginInput)]
pub struct LoginInput {
    /// The website still sends the site address; anything but the configured site is refused.
    #[serde(default)]
    url: String,
    #[serde(default)]
    user: String,
    /// Left empty, the stored password stays, provided the user name is unchanged.
    #[serde(default)]
    password: String,
}

#[derive(Default)]
struct UserState {
    /// Serializes logins, so parallel requests share one token instead of each logging in.
    busy: tokio::sync::Mutex<()>,
    /// Set when Moodle rejects a newly entered login, to slow down guessing.
    cooldown: Cooldown,
    /// Bumping it makes every cached answer of the user stale.
    generation: AtomicU64,
    web: tokio::sync::Mutex<Option<Arc<WebSession>>>,
}

/// User, generation, token and call. With the token in the key, a retry after a renewal never joins a request
/// still running with the refused token.
type CacheKey = (UserId, u64, String, String);

#[derive(Clone)]
pub struct Moodle {
    client: Client,
    db: Arc<Db>,
    users: PerUser<UserState>,
    /// Equal reads in flight share one request.
    cache: moka::future::Cache<CacheKey, Bytes>,
    html: Arc<html::Html>,
    uploads: Uploads,
    stored: Cache,
}

fn not_connected(detail: &str) -> Error {
    Error::not_connected(Service::Moodle, detail)
}

/// The detail never contains a file address, since those carry the token.
impl From<moodle::Error> for Error {
    fn from(e: moodle::Error) -> Self {
        use moodle::Error as E;
        let (status, code) = match &e {
            E::InvalidLogin(_) => return not_connected("Moodle rejects the stored login"),
            E::NotFound(_) => (StatusCode::NOT_FOUND, Code::NotFound),
            E::BadUrl(_) | E::Refused(_) => (StatusCode::BAD_REQUEST, Code::BadRequest),
            E::InvalidToken | E::Moodle { .. } | E::WebLogin | E::LoggedOut | E::Http(_) => {
                (StatusCode::BAD_GATEWAY, Code::Upstream)
            }
        };
        if status == StatusCode::BAD_GATEWAY {
            let code = if let E::Moodle { code, .. } = &e { code.as_str() } else { "" };
            tracing::warn!(code, "moodle: {e}");
        }
        Error::new(status, code, truncate(e.to_string(), 300)).of(Service::Moodle)
    }
}

fn http() -> reqwest::ClientBuilder {
    reqwest::Client::builder().connect_timeout(Duration::from_secs(10)).read_timeout(Duration::from_secs(60))
}

impl Moodle {
    pub fn new(config: &Config, db: Arc<Db>, uploads: Uploads, stored: Cache) -> reqwest::Result<Self> {
        // File addresses carry the token, so a redirect must not forward it to another host.
        let http = http().redirect(reqwest::redirect::Policy::none()).build()?;
        let client = Client::new(http, config.moodle_url.clone());
        let cache = moka::future::Cache::builder()
            .max_capacity(CACHE_BYTES)
            .weigher(|k: &CacheKey, v: &Bytes| u32::try_from(k.2.len() + k.3.len() + v.len()).unwrap_or(u32::MAX))
            .time_to_live(CACHE_TTL)
            .build();
        Ok(Self {
            html: Arc::new(html::Html::new(client.base())),
            uploads,
            client,
            db,
            users: PerUser::default(),
            cache,
            stored,
        })
    }

    /// The site address without the trailing slash, as users write it.
    fn site(&self) -> &str {
        self.client.base().as_str().trim_end_matches('/')
    }

    async fn login(&self, user: UserId) -> Result<Option<Login>> {
        self.db.login(user, SERVICE).await
    }

    /// Identifies a login without storing the password twice.
    fn key(&self, login: &Login) -> String {
        let digest = Sha256::digest([self.site(), &login.user, &login.password].join("\0"));
        digest.iter().take(8).map(|b| format!("{b:02x}")).collect()
    }

    /// Returns the key of the login the token belongs to, the token, and the key of a rejected login.
    async fn token_row(&self, user: UserId) -> Result<(Option<String>, Option<String>, Option<String>)> {
        let sql = "SELECT token_key, token, blocked_login FROM moodle_state WHERE user_id = $1";
        let row = self.db.conn().await?.query_opt(sql, &[&user]).await?;
        Ok(row.map(|r| (r.get(0), r.get(1), r.get(2))).unwrap_or_default())
    }

    async fn set_token_row(&self, user: UserId, key: &str, token: Option<&str>, blocked: Option<&str>) -> Result<()> {
        let sql = "INSERT INTO moodle_state (user_id, token_key, token, blocked_login) VALUES ($1, $2, $3, $4)
                   ON CONFLICT (user_id) DO UPDATE SET token_key = excluded.token_key, token = excluded.token,
                   blocked_login = excluded.blocked_login";
        self.db.conn().await?.execute(sql, &[&user, &key, &token, &blocked]).await?;
        Ok(())
    }

    /// Shows whether a login is stored and whether Moodle rejected it, without the password.
    pub async fn status(&self, user: UserId) -> Result<Status> {
        let login = self.login(user).await?;
        let blocked = match &login {
            Some(l) => self.token_row(user).await?.2 == Some(self.key(l)),
            None => false,
        };
        Ok(Status {
            connected: login.is_some(),
            url: self.site().to_owned(),
            user: login.map(|l| l.user).unwrap_or_default(),
            blocked,
        })
    }

    /// Stores the login only after Moodle accepted it once.
    pub async fn set_login(&self, user: UserId, input: LoginInput) -> Result<()> {
        let fail = |m: &str| Error::login_refused(Service::Moodle, m);
        let url = input.url.trim().trim_end_matches('/');
        if !url.is_empty() && url != self.site() {
            return Err(fail(&format!("This server connects to {} only", self.site())));
        }
        let state = self.users.get(user);
        let _busy = state.busy.lock().await;

        let name = input.user.trim().to_owned();
        let kept = self.login(user).await?.filter(|o| o.user == name).map(|o| o.password);
        let new =
            Login { password: Some(input.password).filter(|p| !p.is_empty()).or(kept).unwrap_or_default(), user: name };
        if new.user.is_empty() || new.password.is_empty() {
            return Err(fail("User and password are needed"));
        }
        let key = self.key(&new);
        if self.token_row(user).await?.2.as_deref() == Some(key.as_str()) {
            return Err(fail("Moodle already rejected this login"));
        }
        state.cooldown.check(Service::Moodle)?;
        let token = match self.client.login(&new.user, &new.password).await {
            Ok(token) => token,
            Err(moodle::Error::InvalidLogin(_)) => {
                state.cooldown.start();
                return Err(fail("Wrong user or password"));
            }
            Err(e @ moodle::Error::Moodle { .. }) => return Err(fail(&truncate(e.to_string(), 300))),
            Err(e) => return Err(fail(&truncate(format!("Couldn't check the login at Moodle ({e})"), 300))),
        };
        self.db.set_login(user, SERVICE, &new).await?;
        self.set_token_row(user, &key, Some(&token), None).await?;
        *state.web.lock().await = None;
        self.set_web_refused(user, None).await?;
        state.generation.fetch_add(1, Ordering::Relaxed);
        self.stored.forget(user, SERVICE).await
    }

    /// Drops the stored login and its token. A login Moodle rejected stays marked, so it isn't sent again.
    pub async fn forget(&self, user: UserId) -> Result<()> {
        let state = self.users.get(user);
        let _busy = state.busy.lock().await;
        self.db.delete_login(user, SERVICE).await?;
        let sql = "UPDATE moodle_state SET token_key = NULL, token = NULL WHERE user_id = $1";
        self.db.conn().await?.execute(sql, &[&user]).await?;
        *state.web.lock().await = None;
        state.generation.fetch_add(1, Ordering::Relaxed);
        self.stored.forget(user, SERVICE).await
    }

    /// Makes the next reads ask Moodle again.
    pub fn refresh(&self, user: UserId) {
        self.users.get(user).generation.fetch_add(1, Ordering::Relaxed);
    }

    /// Returns the stored token, or logs in once for a new one. `rejected` is a token Moodle just refused.
    async fn token(&self, user: UserId, rejected: Option<&str>) -> Result<String> {
        let login = self.login(user).await?.ok_or_else(|| not_connected("Moodle is not connected"))?;
        let key = self.key(&login);
        let state = self.users.get(user);
        let _busy = state.busy.lock().await;
        let (token_key, token, blocked) = self.token_row(user).await?;
        if blocked.as_deref() == Some(key.as_str()) {
            return Err(not_connected("Moodle rejects the stored login"));
        }
        if let Some(token) =
            token.filter(|t| token_key.as_deref() == Some(key.as_str()) && Some(t.as_str()) != rejected)
        {
            return Ok(token);
        }
        match self.client.login(&login.user, &login.password).await {
            Ok(token) => {
                self.set_token_row(user, &key, Some(&token), None).await?;
                Ok(token)
            }
            Err(e @ moodle::Error::InvalidLogin(_)) => {
                self.set_token_row(user, &key, None, Some(&key)).await?;
                Err(e.into())
            }
            Err(e) => Err(e.into()),
        }
    }

    /// Runs `run` with the token and retries once with a new token when Moodle refuses the old one.
    async fn with_token<T, Fut>(&self, user: UserId, run: impl Fn(String) -> Fut) -> Result<T>
    where
        Fut: Future<Output = moodle::Result<T>>,
    {
        let token = self.token(user, None).await?;
        match run(token.clone()).await {
            Err(moodle::Error::InvalidToken) => Ok(run(self.token(user, Some(&token)).await?).await?),
            other => Ok(other?),
        }
    }

    /// Reads are cached for a minute, so switching tabs doesn't hit Moodle again.
    async fn get<F: Function>(&self, user: UserId, f: &F) -> Result<F::Output> {
        let key = format!("{}{}", F::NAME, serde_json::to_string(f).expect("parameters serialize"));
        let generation = self.users.get(user).generation.load(Ordering::Relaxed);
        let body = self
            .with_token(user, |token| {
                let key = (user, generation, token.clone(), key.clone());
                async move {
                    let fetch = async {
                        let start = Instant::now();
                        let out = self.client.call_raw(&token, F::NAME, f).await;
                        if start.elapsed() > SLOW {
                            tracing::warn!("moodle: {} took {:.1} s", F::NAME, start.elapsed().as_secs_f32());
                        }
                        out
                    };
                    self.cache.try_get_with(key, fetch).await.map_err(|e| (*e).clone())
                }
            })
            .await?;
        Ok(moodle::ws::parse::<F>(&body)?)
    }

    /// Calls that change something of activity `cmid` in `course` skip the cache and drop the stored answers they
    /// make wrong.
    async fn run<F: Function>(&self, user: UserId, course: i64, cmid: i64, f: &F) -> Result<F::Output> {
        let out = self.with_token(user, |token| async move { self.client.call(&token, f).await }).await;
        self.refresh(user);
        let id = course.to_string();
        self.stored.drop_key(user, &cache::MOODLE_COURSE, &id).await?;
        self.stored.drop_key(user, &cache::MOODLE_GRADES, &id).await?;
        self.stored.drop_key(user, &cache::MOODLE_TASKS, "").await?;
        self.stored.drop_key(user, &cache::MOODLE_ASSIGNMENT, &cmid.to_string()).await?;
        self.stored.drop_key(user, &cache::MOODLE_CHOICE, &cmid.to_string()).await?;
        out
    }

    async fn userid(&self, user: UserId) -> Result<i64> {
        Ok(self.get(user, &moodle::ws::SiteInfo {}).await?.userid)
    }

    /// Runs `run` on the website session and logs in again once when the session expired.
    async fn web<T, Fut>(&self, user: UserId, run: impl Fn(Arc<WebSession>) -> Fut) -> Result<T>
    where
        Fut: Future<Output = moodle::Result<T>>,
    {
        let state = self.users.get(user);
        for _ in 0..2 {
            let session = self.web_session(user, &state).await?;
            match run(session.clone()).await {
                Err(moodle::Error::LoggedOut) => {
                    let mut web = state.web.lock().await;
                    if web.as_ref().is_some_and(|s| Arc::ptr_eq(s, &session)) {
                        *web = None;
                    }
                }
                other => return Ok(other?),
            }
        }
        Err(moodle::Error::LoggedOut.into())
    }

    async fn web_session(&self, user: UserId, state: &UserState) -> Result<Arc<WebSession>> {
        let mut web = state.web.lock().await;
        if let Some(session) = &*web {
            return Ok(session.clone());
        }
        let login = self.login(user).await?.ok_or_else(|| not_connected("Moodle is not connected"))?;
        let key = self.key(&login);
        // A login the web service rejected is wrong, so the website doesn't get to try it either.
        if self.token_row(user).await?.2.as_deref() == Some(key.as_str()) {
            return Err(not_connected("Moodle rejects the stored login"));
        }
        let sql = "SELECT web_refused FROM moodle_state WHERE user_id = $1";
        let row = self.db.conn().await?.query_opt(sql, &[&user]).await?;
        let refused: Option<String> = row.and_then(|r| r.get(0));
        if refused.as_deref() == Some(key.as_str()) {
            return Err(moodle::Error::WebLogin.into());
        }
        match WebSession::login(&self.client, http(), &login.user, &login.password).await {
            Ok(session) => Ok(web.insert(Arc::new(session)).clone()),
            Err(e) => {
                if matches!(e, moodle::Error::WebLogin) {
                    self.set_web_refused(user, Some(&key)).await?;
                }
                Err(e.into())
            }
        }
    }

    async fn set_web_refused(&self, user: UserId, key: Option<&str>) -> Result<()> {
        let sql = "INSERT INTO moodle_state (user_id, web_refused) VALUES ($1, $2)
                   ON CONFLICT (user_id) DO UPDATE SET web_refused = excluded.web_refused";
        self.db.conn().await?.execute(sql, &[&user, &key]).await?;
        Ok(())
    }
}

/// Moodle reports some refusals as warnings in an otherwise successful answer.
fn check(step: &str, warnings: &[moodle::ws::Warning]) -> Result<()> {
    if warnings.is_empty() {
        return Ok(());
    }

    let one = |w: &moodle::ws::Warning| {
        let text = [&*w.message, &*w.item].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" ");
        if w.warningcode.is_empty() { text } else { format!("{text} ({})", &*w.warningcode) }
    };
    Err(Error::bad(format!("{step}: {}", warnings.iter().map(one).collect::<Vec<_>>().join("; "))).of(Service::Moodle))
}
