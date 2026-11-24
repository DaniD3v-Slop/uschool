//! App login (AI-written): the OIDC authorization code flow with PKCE and nonce against `OIDC_ISSUER`, then a
//! server-side session. The pending login lives only in its browser's cookie, so unfinished logins cost the server
//! nothing; the IdP's one-time code and the PKCE verifier keep it single-use. A user is the pair (issuer, `sub`); who
//! may sign in is the IdP's decision. With `APP_AUTH=none` every request is the one local user (development and
//! tests).

use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

use axum::{
    Router,
    extract::{FromRequestParts, Query, Request, State},
    http::{StatusCode, request::Parts},
    middleware::Next,
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use axum_extra::extract::{
    CookieJar,
    cookie::{Cookie, SameSite},
};
use openidconnect::{
    AuthorizationCode, ClientId, ClientSecret, CsrfToken, EndpointMaybeSet, EndpointNotSet, EndpointSet, IssuerUrl,
    Nonce, PkceCodeChallenge, PkceCodeVerifier, RedirectUrl, TokenResponse,
    core::{CoreAuthenticationFlow, CoreClient, CoreProviderMetadata},
};
use percent_encoding::{NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use rusqlite::OptionalExtension;
use serde::Deserialize;
use serde_json::json;
use subtle::ConstantTimeEq;

use crate::{
    App,
    config::{AppAuth, Config},
    db::{Db, UserId, now},
    error::{Error, Result, truncate},
    store,
};

const MAX_AGE: Duration = Duration::from_secs(90 * 24 * 3600);
const LOGIN_TTL: Duration = Duration::from_secs(600);
/// Provider metadata and keys are fetched again after this, so a key rotation needs no restart.
const DISCOVERY_TTL: Duration = Duration::from_secs(600);

type Client =
    CoreClient<EndpointSet, EndpointNotSet, EndpointNotSet, EndpointNotSet, EndpointMaybeSet, EndpointMaybeSet>;

pub struct Auth {
    mode: Mode,
    secure: bool,
    /// Cookie names, `__Host-` over HTTPS so no other host can set them.
    session: &'static str,
    state: &'static str,
}

enum Mode {
    None(UserId),
    Oidc(Box<Oidc>),
}

struct Oidc {
    issuer: IssuerUrl,
    client_id: ClientId,
    secret: Option<ClientSecret>,
    redirect: RedirectUrl,
    /// Never follows redirects, as the openidconnect crate asks of its HTTP client.
    http: reqwest::Client,
    client: Mutex<Option<(Instant, Client)>>,
}

impl Auth {
    pub fn new(config: &Config, db: &Db) -> Result<Self, Box<dyn std::error::Error>> {
        let mode = match config.app_auth {
            AppAuth::None => Mode::None(user(db, "local", "local")?),
            AppAuth::Oidc => {
                let (Some(issuer), Some(client_id), Some(public)) =
                    (&config.oidc_issuer, &config.oidc_client_id, &config.public_url)
                else {
                    return Err("APP_AUTH=oidc needs OIDC_ISSUER, OIDC_CLIENT_ID and PUBLIC_URL".into());
                };
                Mode::Oidc(Box::new(Oidc {
                    issuer: IssuerUrl::new(issuer.clone())?,
                    client_id: ClientId::new(client_id.clone()),
                    secret: config.oidc_client_secret.clone().filter(|s| !s.is_empty()).map(ClientSecret::new),
                    redirect: RedirectUrl::from_url(public.join("/api/auth/callback")?),
                    http: reqwest::Client::builder()
                        .redirect(reqwest::redirect::Policy::none())
                        .timeout(Duration::from_secs(15))
                        .build()?,
                    client: Mutex::default(),
                }))
            }
        };
        let (session, state) =
            if config.secure_cookies { ("__Host-tm_session", "__Host-tm_oidc") } else { ("tm_session", "tm_oidc") };
        Ok(Self { mode, secure: config.secure_cookies, session, state })
    }

    /// The signed-in user of a request, if any.
    pub fn user(&self, db: &Db, jar: &CookieJar) -> Result<Option<UserId>> {
        match &self.mode {
            Mode::None(user) => Ok(Some(*user)),
            Mode::Oidc(_) => {
                let Some(cookie) = jar.get(self.session) else { return Ok(None) };
                db.read(|c| {
                    c.query_row(
                        "SELECT user_id FROM sessions WHERE token_hash = ?1 AND expires_at > ?2",
                        (store::hash(cookie.value()), now()),
                        |r| r.get(0),
                    )
                    .optional()
                })
            }
        }
    }

    fn cookie(&self, name: &'static str, value: String, same_site: SameSite, max_age: Duration) -> Cookie<'static> {
        Cookie::build((name, value))
            .max_age(max_age.try_into().expect("fits"))
            .http_only(true)
            .secure(self.secure)
            .same_site(same_site)
            .path("/")
            .build()
    }
}

impl Oidc {
    async fn client(&self) -> Result<Client> {
        if let Some((at, client)) = &*self.client.lock().expect("lock")
            && at.elapsed() < DISCOVERY_TTL
        {
            return Ok(client.clone());
        }

        let meta = CoreProviderMetadata::discover_async(self.issuer.clone(), &|r| send(self.http.clone(), r))
            .await
            .map_err(failed)?;
        let client = CoreClient::from_provider_metadata(meta, self.client_id.clone(), self.secret.clone())
            .set_redirect_uri(self.redirect.clone());
        *self.client.lock().expect("lock") = Some((Instant::now(), client.clone()));
        Ok(client)
    }
}

/// The openidconnect crate's HTTP calls, through reqwest.
async fn send(
    http: reqwest::Client,
    req: openidconnect::HttpRequest,
) -> Result<openidconnect::HttpResponse, reqwest::Error> {
    let res = http.execute(req.try_into()?).await?;
    let mut out = axum::http::Response::builder().status(res.status());
    for (name, value) in res.headers() {
        out = out.header(name, value);
    }
    Ok(out.body(res.bytes().await?.to_vec()).expect("status and headers came from a response"))
}

fn failed(e: impl std::error::Error) -> Error {
    tracing::warn!("oidc: {e}");
    Error::new(StatusCode::BAD_GATEWAY, "login_failed", "The login service failed, try again")
}

/// The user row for an identity, created on first login.
fn user(db: &Db, issuer: &str, subject: &str) -> Result<UserId> {
    db.write(|c| {
        c.query_row(
            "INSERT INTO users (issuer, subject, created_at) VALUES (?1, ?2, ?3)
             ON CONFLICT DO UPDATE SET subject = excluded.subject RETURNING id",
            (issuer, subject, now()),
            |r| r.get(0),
        )
    })
}

/// A same-site path to go back to after the login; anything else (other hosts, `//host`, `/\thost`) becomes `/`.
/// Only visible ASCII: browsers drop tabs and newlines from URLs, and a header can't hold the rest.
fn back_to(redirect: Option<&str>) -> String {
    match redirect {
        Some(r)
            if r.starts_with('/') && !r.starts_with("//") && r.bytes().all(|b| b.is_ascii_graphic() && b != b'\\') =>
        {
            r.to_owned()
        }
        _ => "/".to_owned(),
    }
}

impl<S: Send + Sync> FromRequestParts<S> for UserId {
    type Rejection = Error;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self> {
        parts.extensions.get::<UserId>().copied().ok_or_else(login_required)
    }
}

fn login_required() -> Error {
    Error::new(StatusCode::UNAUTHORIZED, "login_required", "Login required")
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/auth/me", get(me))
        .route("/api/auth/login", get(login))
        .route("/api/auth/callback", get(callback))
        .route("/api/auth/logout", post(logout))
}

/// Guards every route that needs the app login and hands the user on as a request extension.
pub async fn require(State(app): State<App>, jar: CookieJar, mut req: Request, next: Next) -> Response {
    match app.auth.user(&app.db, &jar) {
        Ok(Some(user)) => {
            req.extensions_mut().insert(user);
            next.run(req).await
        }
        Ok(None) => login_required().into_response(),
        Err(e) => e.into_response(),
    }
}

async fn me(State(app): State<App>, jar: CookieJar) -> Result<impl IntoResponse> {
    Ok(axum::Json(json!({"authenticated": app.auth.user(&app.db, &jar)?.is_some()})))
}

#[derive(Deserialize)]
struct LoginQuery {
    redirect: Option<String>,
}

/// Starts a login: 303 to the IdP, with the state in a cookie so only this browser can finish it.
async fn login(State(app): State<App>, jar: CookieJar, Query(q): Query<LoginQuery>) -> Result<Response> {
    let to = back_to(q.redirect.as_deref());
    let Mode::Oidc(oidc) = &app.auth.mode else { return Ok(Redirect::to(&to).into_response()) };

    let client = oidc.client().await?;
    let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
    let (url, state, nonce) = client
        .authorize_url(CoreAuthenticationFlow::AuthorizationCode, CsrfToken::new_random, Nonce::new_random)
        .set_pkce_challenge(challenge)
        .url();
    let pending = format!(
        "{}.{}.{}.{}",
        state.secret(),
        nonce.secret(),
        verifier.secret(),
        utf8_percent_encode(&to, NON_ALPHANUMERIC)
    );
    // Lax: the IdP's redirect back is a cross-site navigation.
    let cookie = app.auth.cookie(app.auth.state, pending, SameSite::Lax, LOGIN_TTL);
    Ok((jar.add(cookie), Redirect::to(url.as_str())).into_response())
}

#[derive(Deserialize)]
struct Callback {
    state: String,
    code: Option<String>,
    error: Option<String>,
}

/// The IdP's answer: checks state, exchanges the code, verifies the ID token and opens a session.
async fn callback(State(app): State<App>, jar: CookieJar, Query(q): Query<Callback>) -> Result<Response> {
    let Mode::Oidc(oidc) = &app.auth.mode else {
        return Err(Error::new(StatusCode::NOT_FOUND, "not_found", "Not found"));
    };

    // State, nonce, verifier and the percent-encoded path back; the first three are base64url.
    let pending = jar.get(app.auth.state).map(|c| c.value().splitn(4, '.').map(str::to_owned).collect::<Vec<_>>());
    let Some([state, nonce, verifier, to]) = pending.and_then(|p| <[String; 4]>::try_from(p).ok()) else {
        return Err(Error::bad("bad_login", "This login expired or was started elsewhere, try again"));
    };
    if !bool::from(state.as_bytes().ct_eq(q.state.as_bytes())) {
        return Err(Error::bad("bad_login", "This login expired or was started elsewhere, try again"));
    }
    let to = back_to(Some(&percent_decode_str(&to).decode_utf8_lossy()));
    if let Some(e) = q.error {
        return Err(Error::new(StatusCode::FORBIDDEN, "login_refused", truncate(e, 100)));
    }
    let code = q.code.ok_or_else(|| Error::bad("bad_login", "No code"))?;

    let client = oidc.client().await?;
    let http = |r| send(oidc.http.clone(), r);
    let tokens = client
        .exchange_code(AuthorizationCode::new(code))
        .map_err(failed)?
        .set_pkce_verifier(PkceCodeVerifier::new(verifier))
        .request_async(&http)
        .await
        .map_err(failed)?;
    let id_token = tokens.id_token().ok_or_else(|| failed(std::io::Error::other("no ID token")))?;
    let claims = id_token.claims(&client.id_token_verifier(), &Nonce::new(nonce)).map_err(failed)?;
    let user = user(&app.db, claims.issuer().as_str(), claims.subject().as_str())?;

    let token = store::token(32);
    app.db.write(|c| {
        c.execute("DELETE FROM sessions WHERE expires_at <= ?1", [now()])?;
        c.execute(
            "INSERT INTO sessions (token_hash, user_id, expires_at) VALUES (?1, ?2, ?3)",
            (store::hash(&token), user, now() + MAX_AGE.as_secs() as i64),
        )
    })?;

    let session = app.auth.cookie(app.auth.session, token, SameSite::Strict, MAX_AGE);
    let jar = jar.remove(Cookie::build(app.auth.state).path("/")).add(session);
    Ok((jar, Redirect::to(&to)).into_response())
}

async fn logout(State(app): State<App>, jar: CookieJar) -> Result<impl IntoResponse> {
    if let Some(cookie) = jar.get(app.auth.session) {
        app.db.write(|c| c.execute("DELETE FROM sessions WHERE token_hash = ?1", [store::hash(cookie.value())]))?;
    }
    Ok((StatusCode::NO_CONTENT, jar.remove(Cookie::build(app.auth.session).path("/"))))
}
