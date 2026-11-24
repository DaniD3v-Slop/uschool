//! App login (AI-written): one password and a signed long-lived session cookie, or nothing when a gate in front
//! (Pocket ID) does the login.

use std::{
    collections::VecDeque,
    sync::Mutex,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use axum::{
    Router,
    extract::{Request, State},
    http::StatusCode,
    middleware::Next,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use axum_extra::extract::{
    CookieJar,
    cookie::{Cookie, SameSite},
};
use hmac::{Hmac, KeyInit, Mac};
use serde::Deserialize;
use serde_json::json;
use sha2::Sha256;
use subtle::ConstantTimeEq;

use crate::{App, config::AppAuth, error::Error, extract::Json};

const COOKIE: &str = "tm_session";
const MAX_AGE: Duration = Duration::from_secs(90 * 24 * 3600);
const FAILURE_WINDOW: Duration = Duration::from_secs(600);
const MAX_FAILURES: usize = 10;

pub struct Auth {
    mode: AppAuth,
    /// The hex string from DATA_DIR/session-secret, used as bytes so cookies from the Python server stay valid.
    secret: String,
    password: String,
    secure: bool,
    failures: Mutex<VecDeque<Instant>>,
}

impl Auth {
    pub fn new(mode: AppAuth, secret: String, password: String, secure: bool) -> Self {
        Self { mode, secret, password, secure, failures: Mutex::default() }
    }

    fn mac(&self, issued: &str) -> Hmac<Sha256> {
        let mut mac = Hmac::<Sha256>::new_from_slice(self.secret.as_bytes()).expect("HMAC takes any key");
        mac.update(issued.as_bytes());
        mac
    }

    fn cookie(&self) -> Cookie<'static> {
        let issued = now().as_secs().to_string();
        let sig = hex::encode(self.mac(&issued).finalize().into_bytes());
        Cookie::build((COOKIE, format!("{issued}.{sig}")))
            .max_age(MAX_AGE.try_into().expect("fits"))
            .http_only(true)
            .secure(self.secure)
            .same_site(SameSite::Strict)
            .path("/")
            .build()
    }

    pub fn is_authenticated(&self, jar: &CookieJar) -> bool {
        if self.mode == AppAuth::None {
            return true;
        }

        let Some((issued, sig)) = jar.get(COOKIE).and_then(|c| c.value().split_once('.')) else {
            return false;
        };
        let (Ok(at), Ok(sig)) = (issued.parse::<u64>(), hex::decode(sig)) else {
            return false;
        };
        self.mac(issued).verify_slice(&sig).is_ok() && now().saturating_sub(Duration::from_secs(at)) < MAX_AGE
    }
}

fn now() -> Duration {
    SystemTime::now().duration_since(UNIX_EPOCH).expect("clock after 1970")
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/auth/me", get(me))
        .route("/api/auth/login", post(login))
        .route("/api/auth/logout", post(logout))
}

/// Guards every route that needs the app login.
pub async fn require(State(app): State<App>, jar: CookieJar, req: Request, next: Next) -> Response {
    if !app.auth.is_authenticated(&jar) {
        return Error::new(StatusCode::UNAUTHORIZED, "login_required", "Login required").into_response();
    }
    next.run(req).await
}

async fn me(State(app): State<App>, jar: CookieJar) -> impl IntoResponse {
    axum::Json(json!({"authenticated": app.auth.is_authenticated(&jar)}))
}

#[derive(Deserialize)]
struct Login {
    #[serde(default)]
    password: String,
}

async fn login(State(app): State<App>, jar: CookieJar, Json(body): Json<Login>) -> Result<impl IntoResponse, Error> {
    let auth = &app.auth;
    {
        let mut failures = auth.failures.lock().expect("failures lock");
        while failures.front().is_some_and(|t| t.elapsed() >= FAILURE_WINDOW) {
            failures.pop_front();
        }
        if failures.len() >= MAX_FAILURES {
            return Err(Error::new(StatusCode::TOO_MANY_REQUESTS, "too_many_attempts", "Try again later"));
        }
    }

    // An empty configured password (APP_AUTH=none) never matches.
    let ok = !auth.password.is_empty() && bool::from(body.password.as_bytes().ct_eq(auth.password.as_bytes()));
    if !ok {
        auth.failures.lock().expect("failures lock").push_back(Instant::now());
        tokio::time::sleep(Duration::from_secs(1)).await;
        return Err(Error::new(StatusCode::UNAUTHORIZED, "bad_password", "Wrong password"));
    }
    Ok((StatusCode::NO_CONTENT, jar.add(auth.cookie())))
}

async fn logout(jar: CookieJar) -> impl IntoResponse {
    (StatusCode::NO_CONTENT, jar.remove(Cookie::build(COOKIE).path("/")))
}
