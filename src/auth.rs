//! App login (AI-written): the OIDC authorization code flow with PKCE and nonce against `OIDC_ISSUER`, then a
//! server-side session. The pending login lives only in its browser's cookie, so unfinished logins cost the server
//! nothing; the IdP's one-time code and the PKCE verifier keep it single-use. A user is the pair (issuer, `sub`); who
//! may sign in is the IdP's decision. A session ends 90 days after the login, after 30 days unused, or on sign-out,
//! which also signs out at the IdP when it offers that. With `APP_AUTH=none` every request is the one local user
//! (development and tests).

use std::{
    str::FromStr,
    sync::Mutex,
    time::{Duration, SystemTime},
};

use axum::{
    Router,
    extract::{FromRequestParts, Query, Request, State},
    http::{HeaderMap, StatusCode, header, request::Parts},
    middleware::Next,
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use axum_extra::extract::{
    CookieJar,
    cookie::{Cookie, SameSite},
};
use openidconnect::{
    AuthorizationCode, ClientId, ClientSecret, CsrfToken, EndSessionUrl, EndpointMaybeSet, EndpointNotSet, EndpointSet,
    IssuerUrl, LogoutRequest, Nonce, PkceCodeChallenge, PkceCodeVerifier, ProviderMetadataWithLogout, RedirectUrl,
    TokenResponse,
    core::{CoreAuthenticationFlow, CoreClient, CoreIdToken},
};
use percent_encoding::{NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use serde::{Deserialize, Serialize};
use subtle::ConstantTimeEq;

use crate::{
    App,
    config::{AppAuth, Config},
    db::{Db, UserId, now},
    error::{Code, Error, Result, truncate},
    oauth::Scope,
    store,
};

const MAX_AGE: Duration = Duration::from_secs(90 * 24 * 3600);
pub(crate) const IDLE: Duration = Duration::from_secs(30 * 24 * 3600);
/// How stale a session's last use may get before a request writes it again.
const TOUCH: Duration = Duration::from_secs(3600);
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
    client: Mutex<Option<(SystemTime, Provider)>>,
}

#[derive(Clone)]
struct Provider {
    client: Client,
    end_session: Option<EndSessionUrl>,
}

/// The signed-in user of a request; `id` is the session's, none with `APP_AUTH=none`.
#[derive(Clone, Copy)]
pub struct Session {
    pub user: UserId,
    pub id: Option<i64>,
}

impl Auth {
    pub async fn new(config: &Config, db: &Db) -> Result<Self, Box<dyn std::error::Error>> {
        let mode = match config.app_auth {
            AppAuth::None => Mode::None(user(db, "local", "local", "", "").await?),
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
                    redirect: RedirectUrl::from_url(public.join("/auth/callback")?),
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
    pub async fn session(&self, db: &Db, jar: &CookieJar) -> Result<Option<Session>> {
        let Mode::Oidc(_) = &self.mode else { return Ok(self.local().map(|user| Session { user, id: None })) };
        let Some(cookie) = jar.get(self.session) else { return Ok(None) };
        let at = now();
        let c = db.conn().await?;
        let found = c
            .query_opt(
                "SELECT id, user_id, used_at FROM sessions WHERE token_hash = $1 AND expires_at > $2 AND used_at > $3",
                &[&store::hash(cookie.value()), &at, &(at - IDLE.as_secs() as i64)],
            )
            .await?;
        let Some((id, user, used)) = found.map(|r| (r.get(0), r.get(1), r.get::<_, i64>(2))) else { return Ok(None) };
        if at - used > TOUCH.as_secs() as i64 {
            c.execute("UPDATE sessions SET used_at = $2 WHERE id = $1", &[&id, &at]).await?;
        }
        Ok(Some(Session { user, id: Some(id) }))
    }

    /// The one user of `APP_AUTH=none`.
    pub fn local(&self) -> Option<UserId> {
        match self.mode {
            Mode::None(user) => Some(user),
            Mode::Oidc(_) => None,
        }
    }

    /// Takes the session cookie off a response.
    pub fn sign_out(&self, jar: CookieJar) -> CookieJar {
        jar.remove(Cookie::build(self.session).path("/").secure(self.secure))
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
    async fn provider(&self) -> Result<Provider> {
        if let Some((at, provider)) = &*self.client.lock().expect("lock")
            && at.elapsed().is_ok_and(|e| e < DISCOVERY_TTL)
        {
            return Ok(provider.clone());
        }

        let meta = ProviderMetadataWithLogout::discover_async(self.issuer.clone(), &|r| send(self.http.clone(), r))
            .await
            .map_err(failed)?;
        let end_session = meta.additional_metadata().end_session_endpoint.clone();
        let client = CoreClient::from_provider_metadata(meta, self.client_id.clone(), self.secret.clone())
            .set_redirect_uri(self.redirect.clone());
        let provider = Provider { client, end_session };
        *self.client.lock().expect("lock") = Some((SystemTime::now(), provider.clone()));
        Ok(provider)
    }

    /// The IdP's sign-out page for the login that gave `id_token`, if the IdP has one.
    async fn end_session(&self, id_token: &str) -> Option<String> {
        let end = self.provider().await.ok()?.end_session?;
        let hint = CoreIdToken::from_str(id_token).ok()?;
        Some(
            LogoutRequest::from(end)
                .set_id_token_hint(&hint)
                .set_client_id(self.client_id.clone())
                .http_get_url()
                .into(),
        )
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
    Error::new(StatusCode::BAD_GATEWAY, Code::Upstream, "The login service failed, try again")
}

/// The user row for an identity, created on first login; the name and email follow the IdP's.
async fn user(db: &Db, issuer: &str, subject: &str, name: &str, email: &str) -> Result<UserId> {
    let sql = "INSERT INTO users (issuer, subject, created_at, name, email) VALUES ($1, $2, $3, $4, $5)
               ON CONFLICT (issuer, subject) DO UPDATE SET name = excluded.name, email = excluded.email RETURNING id";
    Ok(db.conn().await?.query_one(sql, &[&issuer, &subject, &now(), &name, &email]).await?.get(0))
}

/// A short label such as "Firefox on Linux"; the User-Agent itself isn't kept.
fn device(user_agent: &str) -> String {
    let find = |names: &[(&str, &'static str)]| names.iter().find(|(k, _)| user_agent.contains(k)).map(|(_, n)| *n);
    let browser = find(&[
        ("Edg/", "Edge"),
        ("OPR/", "Opera"),
        ("Firefox/", "Firefox"),
        ("Chrome/", "Chrome"),
        ("Safari/", "Safari"),
    ]);
    let os = find(&[
        ("Android", "Android"),
        ("iPhone", "iPhone"),
        ("iPad", "iPad"),
        ("Windows", "Windows"),
        ("CrOS", "ChromeOS"),
        ("Mac OS", "macOS"),
        ("Linux", "Linux"),
    ]);
    match (browser, os) {
        (Some(b), Some(o)) => format!("{b} on {o}"),
        (b, o) => b.or(o).unwrap_or("Unknown device").to_owned(),
    }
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

impl<S: Send + Sync> FromRequestParts<S> for Session {
    type Rejection = Error;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self> {
        parts.extensions.get::<Session>().copied().ok_or_else(login_required)
    }
}

fn login_required() -> Error {
    Error::new(StatusCode::UNAUTHORIZED, Code::LoginRequired, "Login required")
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/auth/login", get(login))
        .route("/auth/callback", get(callback))
        .route("/auth/logout", post(logout))
}

/// Guards every route that needs the app login and hands the user on as a request extension.
pub async fn require(State(app): State<App>, jar: CookieJar, mut req: Request, next: Next) -> Response {
    match signed_in(&app, &jar, req.headers()).await {
        Ok(Some(session)) => {
            req.extensions_mut().insert(session);
            req.extensions_mut().insert(session.user);
            next.run(req).await
        }
        Ok(None) => login_required().into_response(),
        Err(e) => e.into_response(),
    }
}

/// The session cookie's user, or an OAuth access token's with the `app` scope (the Android app). A token has no
/// session id: it ends when its grant does.
async fn signed_in(app: &App, jar: &CookieJar, headers: &HeaderMap) -> Result<Option<Session>> {
    let token = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()?.strip_prefix("Bearer "));
    let (Some(token), Some(oauth)) = (token, &app.oauth) else { return app.auth.session(&app.db, jar).await };
    let access = oauth.access(&app.db, token).await?;
    Ok(access.filter(|a| a.scopes.contains(&Scope::App)).map(|a| Session { user: a.user, id: None }))
}

#[derive(Deserialize)]
struct LoginQuery {
    redirect: Option<String>,
}

/// Starts a login: 303 to the IdP, with the state in a cookie so only this browser can finish it.
async fn login(State(app): State<App>, jar: CookieJar, Query(q): Query<LoginQuery>) -> Result<Response> {
    let to = back_to(q.redirect.as_deref());
    let Mode::Oidc(oidc) = &app.auth.mode else { return Ok(Redirect::to(&to).into_response()) };

    let client = oidc.provider().await?.client;
    let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
    let (url, state, nonce) = client
        .authorize_url(CoreAuthenticationFlow::AuthorizationCode, CsrfToken::new_random, Nonce::new_random)
        .add_scope(openidconnect::Scope::new("profile".into()))
        .add_scope(openidconnect::Scope::new("email".into()))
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
async fn callback(
    State(app): State<App>,
    jar: CookieJar,
    headers: HeaderMap,
    Query(q): Query<Callback>,
) -> Result<Response> {
    let Mode::Oidc(oidc) = &app.auth.mode else {
        return Err(Error::not_found("Not found"));
    };

    // State, nonce, verifier and the percent-encoded path back; the first three are base64url.
    let pending = jar.get(app.auth.state).map(|c| c.value().splitn(4, '.').map(str::to_owned).collect::<Vec<_>>());
    let Some([state, nonce, verifier, to]) = pending.and_then(|p| <[String; 4]>::try_from(p).ok()) else {
        return Err(Error::bad("This login expired or was started elsewhere, try again"));
    };
    if !bool::from(state.as_bytes().ct_eq(q.state.as_bytes())) {
        return Err(Error::bad("This login expired or was started elsewhere, try again"));
    }
    let to = back_to(Some(&percent_decode_str(&to).decode_utf8_lossy()));
    if let Some(e) = q.error {
        return Err(Error::new(StatusCode::FORBIDDEN, Code::LoginRefused, truncate(e, 100)));
    }
    let code = q.code.ok_or_else(|| Error::bad("No code"))?;

    let client = oidc.provider().await?.client;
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
    let name = claims.name().and_then(|n| n.get(None)).map(|n| n.as_str());
    let name = name.or(claims.preferred_username().map(|u| u.as_str())).unwrap_or_default();
    let email = claims.email().map_or("", |e| e.as_str());
    let (name, email) = (truncate(name.to_owned(), 200), truncate(email.to_owned(), 200));
    let user = user(&app.db, claims.issuer().as_str(), claims.subject().as_str(), &name, &email).await?;

    let agent = headers.get(header::USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or_default();
    let token = store::token(32);
    let at = now();
    let c = app.db.conn().await?;
    let sql = "DELETE FROM sessions WHERE expires_at <= $1 OR used_at <= $2";
    c.execute(sql, &[&at, &(at - IDLE.as_secs() as i64)]).await?;
    c.execute(
        "INSERT INTO sessions (token_hash, user_id, created_at, used_at, expires_at, device, id_token)
         VALUES ($1, $2, $3, $3, $4, $5, $6)",
        &[&store::hash(&token), &user, &at, &(at + MAX_AGE.as_secs() as i64), &device(agent), &id_token.to_string()],
    )
    .await?;

    let session = app.auth.cookie(app.auth.session, token, SameSite::Strict, MAX_AGE);
    let jar = jar.remove(Cookie::build(app.auth.state).path("/")).add(session);
    Ok((jar, Redirect::to(&to)).into_response())
}

#[derive(Serialize)]
struct SignedOut {
    /// Where the browser goes next: the IdP's sign-out page when it has one, else `/`.
    to: String,
}

async fn logout(State(app): State<App>, jar: CookieJar) -> Result<impl IntoResponse> {
    let mut to = None;
    if let Some(cookie) = jar.get(app.auth.session) {
        let sql = "DELETE FROM sessions WHERE token_hash = $1 RETURNING id_token";
        let found = app.db.conn().await?.query_opt(sql, &[&store::hash(cookie.value())]).await?;
        let id_token: Option<Option<String>> = found.map(|r| r.get(0));
        if let (Mode::Oidc(oidc), Some(Some(token))) = (&app.auth.mode, id_token) {
            to = oidc.end_session(&token).await;
        }
    }
    Ok((app.auth.sign_out(jar), axum::Json(SignedOut { to: to.unwrap_or_else(|| "/".into()) })))
}
