//! The MCP's OAuth 2.1 authorization server (AI-written, after the MCP authorization spec of 2025-11-25). The issuer
//! is `PUBLIC_URL` and the one protected resource its `/api/mcp`. A user signs in with the app login and picks scopes
//! on the website's consent page; the client gets an access token for an hour and a refresh token that rotates on
//! every use. Codes and consent requests live in memory for ten minutes; grants live in `oauth_grants`, tokens only
//! as hashes.

mod client;

use std::{sync::Arc, time::Duration};

use axum::{
    Form, Router,
    extract::{
        State,
        rejection::{FormRejection, JsonRejection},
    },
    http::{HeaderValue, StatusCode, Uri, header},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use axum_extra::extract::CookieJar;
use base64::Engine;
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use url::Url;
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{
    App,
    config::Config,
    db::{Db, UserId, now},
    error::{Code, Error, Result},
    extract::{Json, Path, Query},
    store,
};

const ACCESS_TTL: i64 = 3600;
const REFRESH_TTL: i64 = 30 * 24 * 3600;
const PENDING_TTL: Duration = Duration::from_secs(600);
/// Per user; connecting one more app ends the least recently used grant.
const MAX_GRANTS: i64 = 50;

/// What a token may do: read one kind, or change things in an area of the school accounts (send, edit and delete alike).
#[derive(Serialize, Deserialize, ToSchema, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
#[schema(as = oauth::Scope)]
pub enum Scope {
    Tasks,
    Courses,
    Chats,
    Messages,
    Files,
    Mail,
    People,
    Absences,
    Choices,
    Books,
    ClassworkWrite,
    ChatsWrite,
    MailWrite,
    AbsencesWrite,
    /// Everything the website does, on `/api/v1`: the Android app.
    App,
}

impl Scope {
    const ALL: [Self; 15] = [
        Self::Tasks,
        Self::Courses,
        Self::Chats,
        Self::Messages,
        Self::Files,
        Self::Mail,
        Self::People,
        Self::Absences,
        Self::Choices,
        Self::Books,
        Self::ClassworkWrite,
        Self::ChatsWrite,
        Self::MailWrite,
        Self::AbsencesWrite,
        Self::App,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Tasks => "tasks",
            Self::Courses => "courses",
            Self::Chats => "chats",
            Self::Messages => "messages",
            Self::Files => "files",
            Self::Mail => "mail",
            Self::People => "people",
            Self::Absences => "absences",
            Self::Choices => "choices",
            Self::Books => "books",
            Self::ClassworkWrite => "classwork_write",
            Self::ChatsWrite => "chats_write",
            Self::MailWrite => "mail_write",
            Self::AbsencesWrite => "absences_write",
            Self::App => "app",
        }
    }

    /// The write scope a write tool needs.
    pub fn of_tool(tool: &str) -> Option<Self> {
        match tool {
            "upload" | "remove_file" | "toggle_turn_in" | "vote" => Some(Self::ClassworkWrite),
            "send" | "edit" | "delete" => Some(Self::ChatsWrite),
            "mail_send" => Some(Self::MailWrite),
            "excuse" => Some(Self::AbsencesWrite),
            _ => None,
        }
    }

    /// Write scopes act on the school account; the consent page leaves them unticked.
    pub fn writes(self) -> bool {
        matches!(self, Self::ClassworkWrite | Self::ChatsWrite | Self::MailWrite | Self::AbsencesWrite | Self::App)
    }
}

/// The known scopes of a scope string, in their own order and once each.
fn parse_scopes(s: &str) -> Vec<Scope> {
    let names: Vec<&str> = s.split_ascii_whitespace().collect();
    Scope::ALL.into_iter().filter(|x| names.contains(&x.name())).collect()
}

fn scope_string(scopes: impl IntoIterator<Item = Scope>) -> String {
    scopes.into_iter().map(Scope::name).collect::<Vec<_>>().join(" ")
}

/// What an access token may do, handed to the MCP as a request extension.
#[derive(Clone, Debug)]
pub struct Access {
    pub user: UserId,
    pub scopes: Vec<Scope>,
}

pub struct Oauth {
    issuer: String,
    resource: String,
    clients: client::Clients,
    pending: moka::sync::Cache<String, Arc<Pending>>,
    /// By the code's hash.
    codes: moka::sync::Cache<Vec<u8>, Arc<Issued>>,
}

/// An authorization request waiting for the user's answer on the consent page.
struct Pending {
    user: UserId,
    client: Arc<client::Client>,
    redirect_uri: String,
    state: Option<String>,
    challenge: String,
    asked: Vec<Scope>,
}

/// What a code stands for until the client exchanges it.
struct Issued {
    user: UserId,
    client_id: String,
    client_name: String,
    redirect_uri: String,
    challenge: String,
    scopes: Vec<Scope>,
}

impl Oauth {
    /// None without `PUBLIC_URL`: tokens name their issuer and resource.
    pub fn new(config: &Config, db: Arc<Db>) -> reqwest::Result<Option<Self>> {
        let Some(public) = &config.public_url else { return Ok(None) };
        let issuer = public.as_str().trim_end_matches('/').to_owned();
        Ok(Some(Self {
            resource: format!("{issuer}/api/mcp"),
            issuer,
            clients: client::Clients::new(db, config.upstreams.local_client_documents)?,
            pending: moka::sync::Cache::builder().max_capacity(10_000).time_to_live(PENDING_TTL).build(),
            codes: moka::sync::Cache::builder().max_capacity(10_000).time_to_live(PENDING_TTL).build(),
        }))
    }

    /// The grant of a live access token.
    pub async fn access(&self, db: &Db, token: &str) -> Result<Option<Access>> {
        let sql = "SELECT user_id, scopes FROM oauth_grants WHERE access_hash = $1 AND access_expires > $2";
        let row = db.conn().await?.query_opt(sql, &[&store::hash(token), &now()]).await?;
        Ok(row.map(|r| Access { user: r.get(0), scopes: parse_scopes(r.get(1)) }))
    }

    /// The answer without a usable token: where to get one, and which scopes (RFC 9728 5.1).
    pub fn challenge(&self, invalid: bool) -> Response {
        let error = if invalid { r#"error="invalid_token", "# } else { "" };
        let reads = scope_string(Scope::ALL.into_iter().filter(|s| !s.writes()));
        let value = format!(
            r#"Bearer {error}resource_metadata="{}/.well-known/oauth-protected-resource/api/mcp", scope="{reads}""#,
            self.issuer
        );
        let mut res =
            Error::new(StatusCode::UNAUTHORIZED, Code::LoginRequired, "Sign in through OAuth").into_response();
        res.headers_mut().insert(header::WWW_AUTHENTICATE, HeaderValue::try_from(value).expect("URL and scope names"));
        res
    }

    /// The client's redirect URI with the answer (RFC 9207 adds the issuer).
    fn back(&self, redirect_uri: &str, params: &[(&str, &str)], state: Option<&str>) -> String {
        let mut url = Url::parse(redirect_uri).expect("checked when the client was resolved");
        {
            let mut q = url.query_pairs_mut();
            for (k, v) in params {
                q.append_pair(k, v);
            }
            if let Some(state) = state {
                q.append_pair("state", state);
            }
            q.append_pair("iss", &self.issuer);
        }
        url.into()
    }

    async fn create(&self, db: &Db, code: &Issued) -> Result<Option<Tokens>> {
        let tokens = Tokens::new(&code.scopes);
        // A code issued before its account was deleted grants nothing.
        let mut c = db.conn().await?;
        let tx = c.transaction().await?;
        tx.execute("DELETE FROM oauth_grants WHERE refresh_expires <= $1", &[&now()]).await?;
        let granted = tx
            .execute(
                "INSERT INTO oauth_grants (user_id, client_id, client_name, scopes, created_at, used_at, access_hash,
                 access_expires, refresh_hash, refresh_expires) SELECT $1, $2, $3, $4, $5, $5, $6, $7, $8, $9
                 WHERE EXISTS (SELECT 1 FROM users WHERE id = $1 AND issuer != 'deleted')",
                &[
                    &code.user,
                    &code.client_id,
                    &code.client_name,
                    &tokens.scope,
                    &now(),
                    &store::hash(&tokens.access_token),
                    &(now() + ACCESS_TTL),
                    &store::hash(&tokens.refresh_token),
                    &(now() + REFRESH_TTL),
                ],
            )
            .await?;
        tx.execute(
            "DELETE FROM oauth_grants WHERE user_id = $1 AND id NOT IN
             (SELECT id FROM oauth_grants WHERE user_id = $1 ORDER BY used_at DESC, id DESC LIMIT $2)",
            &[&code.user, &MAX_GRANTS],
        )
        .await?;
        tx.commit().await?;
        if granted != 1 {
            return Ok(None);
        }
        self.clients.used(&code.client_id).await?;
        Ok(Some(tokens))
    }

    /// New tokens for a refresh token, which then stops working; presenting it again ends the grant, since one of
    /// the two who hold it isn't the client.
    async fn refresh(&self, db: &Db, token: &str, client_id: &str) -> Result<Option<Tokens>> {
        let hash = store::hash(token);
        let mut c = db.conn().await?;
        let tx = c.transaction().await?;
        // The lock makes a second use of the same token wait, so it finds the token rotated.
        let sql = "SELECT id, client_id, scopes FROM oauth_grants WHERE refresh_hash = $1 AND refresh_expires > $2
                   FOR UPDATE";
        let grant = tx.query_opt(sql, &[&hash, &now()]).await?;
        let grant = grant.map(|r| (r.get::<_, i64>(0), r.get::<_, String>(1), r.get::<_, String>(2)));
        let Some((id, _, scopes)) = grant.filter(|(_, client, _)| client == client_id) else {
            if tx.execute("DELETE FROM oauth_grants WHERE previous_hash = $1", &[&hash]).await? > 0 {
                tracing::warn!("a refresh token came back after its rotation; its grant ended");
            }
            tx.commit().await?;
            return Ok(None);
        };

        let tokens = Tokens::new(&parse_scopes(&scopes));
        tx.execute(
            "UPDATE oauth_grants SET previous_hash = refresh_hash, refresh_hash = $2, access_hash = $3,
             access_expires = $4, refresh_expires = $5, used_at = $6 WHERE id = $1",
            &[
                &id,
                &store::hash(&tokens.refresh_token),
                &store::hash(&tokens.access_token),
                &(now() + ACCESS_TTL),
                &(now() + REFRESH_TTL),
                &now(),
            ],
        )
        .await?;
        tx.commit().await?;
        Ok(Some(tokens))
    }
}

#[derive(Serialize)]
struct Tokens {
    access_token: String,
    token_type: &'static str,
    expires_in: i64,
    refresh_token: String,
    scope: String,
}

impl Tokens {
    fn new(scopes: &[Scope]) -> Self {
        Self {
            access_token: store::token(32),
            token_type: "Bearer",
            expires_in: ACCESS_TTL,
            refresh_token: store::token(32),
            scope: scope_string(scopes.iter().copied()),
        }
    }
}

/// An OAuth error response (RFC 6749 5.2), for the token and registration endpoints.
pub struct Refusal {
    status: StatusCode,
    error: &'static str,
    description: String,
}

impl Refusal {
    fn bad(error: &'static str, description: impl Into<String>) -> Self {
        Self { status: StatusCode::BAD_REQUEST, error, description: description.into() }
    }
}

impl From<Error> for Refusal {
    fn from(e: Error) -> Self {
        let (status, body) = e.reply();
        let error = if status.is_server_error() { "server_error" } else { "invalid_request" };
        Self { status, error, description: body.detail }
    }
}

impl IntoResponse for Refusal {
    fn into_response(self) -> Response {
        let body = json!({"error": self.error, "error_description": self.description});
        (self.status, [(header::CACHE_CONTROL, "no-store")], axum::Json(body)).into_response()
    }
}

fn oauth(app: &App) -> Result<&Oauth> {
    app.oauth.as_ref().ok_or_else(|| Error::not_found("OAuth needs PUBLIC_URL"))
}

/// The protocol endpoints; MCP clients find them through the metadata.
pub fn routes() -> Router<App> {
    Router::new()
        .route("/.well-known/oauth-protected-resource", get(resource_metadata))
        .route("/.well-known/oauth-protected-resource/api/mcp", get(resource_metadata))
        .route("/.well-known/oauth-authorization-server", get(server_metadata))
        .route("/oauth/authorize", get(authorize))
        .route("/oauth/token", post(token))
        .route("/oauth/register", post(register))
}

/// RFC 9728.
async fn resource_metadata(State(app): State<App>) -> Result<Response> {
    let o = oauth(&app)?;
    Ok(axum::Json(json!({
        "resource": o.resource,
        "authorization_servers": [o.issuer],
        "scopes_supported": Scope::ALL.map(Scope::name),
        "bearer_methods_supported": ["header"],
        "resource_name": "uschool",
    }))
    .into_response())
}

/// RFC 8414, with client ID metadata documents.
async fn server_metadata(State(app): State<App>) -> Result<Response> {
    let o = oauth(&app)?;
    Ok(axum::Json(json!({
        "issuer": o.issuer,
        "authorization_endpoint": format!("{}/oauth/authorize", o.issuer),
        "token_endpoint": format!("{}/oauth/token", o.issuer),
        "registration_endpoint": format!("{}/oauth/register", o.issuer),
        "scopes_supported": Scope::ALL.map(Scope::name),
        "response_types_supported": ["code"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "token_endpoint_auth_methods_supported": ["none"],
        "code_challenge_methods_supported": ["S256"],
        "client_id_metadata_document_supported": true,
        "authorization_response_iss_parameter_supported": true,
    }))
    .into_response())
}

#[derive(Deserialize)]
struct Authorize {
    response_type: Option<String>,
    client_id: Option<String>,
    redirect_uri: Option<String>,
    scope: Option<String>,
    state: Option<String>,
    code_challenge: Option<String>,
    code_challenge_method: Option<String>,
    resource: Option<String>,
}

/// Checks the request, signs the user in when needed and hands over to the consent page. Errors stay here: anyone can
/// register a client, so sending a bad request on to its redirect URI would make this an open redirect.
async fn authorize(State(app): State<App>, jar: CookieJar, uri: Uri, Query(q): Query<Authorize>) -> Result<Response> {
    let o = oauth(&app)?;
    let client = o.clients.get(q.client_id.as_deref().unwrap_or_default()).await.map_err(Error::bad)?;
    let redirect_uri = q
        .redirect_uri
        .filter(|r| client.redirects_to(r))
        .ok_or_else(|| Error::bad("This redirect URI isn't one of the client's"))?;
    let state = q.state;
    if state.as_ref().is_some_and(|s| s.len() > 1024) {
        return Err(Error::bad("The state is longer than 1024 bytes"));
    }
    if q.response_type.as_deref() != Some("code") {
        return Err(Error::bad("Only the code flow (response_type=code)"));
    }
    let Some(challenge) = q.code_challenge.filter(|c| q.code_challenge_method.as_deref() == Some("S256") && pkce(c))
    else {
        return Err(Error::bad("PKCE with S256 is required"));
    };
    if q.resource.as_ref().is_some_and(|r| *r != o.resource) {
        return Err(Error::bad("The only resource here is its MCP server"));
    }

    let Some(user) = app.auth.session(&app.db, &jar).await?.map(|s| s.user) else {
        let here = uri.path_and_query().map_or("/", |p| p.as_str());
        let login = format!("/auth/login?redirect={}", utf8_percent_encode(here, NON_ALPHANUMERIC));
        return Ok(Redirect::to(&login).into_response());
    };
    let id = store::token(24);
    let asked = q.scope.as_deref().map(parse_scopes).unwrap_or_default();
    o.pending.insert(id.clone(), Arc::new(Pending { user, client, redirect_uri, state, challenge, asked }));
    Ok(Redirect::to(&format!("/consent?request={id}")).into_response())
}

/// A code challenge or verifier (RFC 7636 4.1): 43 to 128 unreserved characters. A S256 challenge is 43.
fn pkce(s: &str) -> bool {
    (43..=128).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
}

/// The consent page's view of a request.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = oauth::Request)]
struct ConsentRequest {
    /// The client's own name; nothing vouches for it.
    name: String,
    /// The host of the client's metadata document, which does vouch for the client; none for a registered client.
    site: Option<String>,
    /// Where the answer goes: the redirect's host, or an app's scheme.
    redirect_host: String,
    scopes: Vec<Choice>,
}

#[derive(Serialize, ToSchema)]
#[schema(as = oauth::Choice)]
struct Choice {
    scope: Scope,
    /// Acts on the school account.
    write: bool,
    /// Ticked at first: what the client asked for, or every read scope when it asked for none.
    ticked: bool,
}

#[derive(Deserialize, ToSchema)]
#[schema(as = oauth::Consent)]
struct Consent {
    scopes: Vec<Scope>,
}

/// Where the browser goes with the answer.
#[derive(Serialize, ToSchema)]
#[schema(as = oauth::Answer)]
struct Answer {
    redirect: String,
}

pub fn api_routes() -> OpenApiRouter<App> {
    OpenApiRouter::new().routes(routes!(request, allow, deny)).routes(routes!(grants)).routes(routes!(change, revoke))
}

fn gone() -> Error {
    Error::not_found("This sign-in request expired; start it again in the app")
}

/// A sign-in request of an MCP client, for the consent page.
#[utoipa::path(
    get,
    path = "/api/v1/oauth/requests/{id}",
    params(("id" = String, Path)),
    responses((status = 200, body = ConsentRequest))
)]
async fn request(State(app): State<App>, user: UserId, Path(id): Path<String>) -> Result<axum::Json<ConsentRequest>> {
    let p = oauth(&app)?.pending.get(&id).filter(|p| p.user == user).ok_or_else(gone)?;
    let host = |u: &str| Url::parse(u).ok().and_then(|u| u.host_str().map(str::to_owned));
    let scheme = || Url::parse(&p.redirect_uri).map(|u| u.scheme().to_owned()).unwrap_or_default();
    // An app asking for `app` gets that or nothing; the MCP scopes would only confuse its consent.
    let offered = if p.asked.contains(&Scope::App) { vec![Scope::App] } else { Scope::ALL.to_vec() };
    Ok(axum::Json(ConsentRequest {
        name: p.client.name.clone(),
        site: host(&p.client.id),
        redirect_host: host(&p.redirect_uri).unwrap_or_else(scheme),
        scopes: offered
            .into_iter()
            .map(|scope| {
                let ticked = if p.asked.is_empty() { !scope.writes() } else { p.asked.contains(&scope) };
                Choice { scope, write: scope.writes(), ticked }
            })
            .collect(),
    }))
}

/// Grants the request these scopes; the client gets a code.
#[utoipa::path(
    post,
    path = "/api/v1/oauth/requests/{id}",
    params(("id" = String, Path)),
    request_body = Consent,
    responses((status = 200, body = Answer))
)]
async fn allow(
    State(app): State<App>,
    user: UserId,
    Path(id): Path<String>,
    Json(c): Json<Consent>,
) -> Result<axum::Json<Answer>> {
    let o = oauth(&app)?;
    let scopes: Vec<Scope> = Scope::ALL.into_iter().filter(|s| c.scopes.contains(s)).collect();
    if scopes.is_empty() {
        return Err(Error::bad("Pick at least one scope"));
    }
    let p = o.pending.remove(&id).filter(|p| p.user == user).ok_or_else(gone)?;

    let code = store::token(32);
    o.codes.insert(
        store::hash(&code),
        Arc::new(Issued {
            user,
            client_id: p.client.id.clone(),
            client_name: p.client.name.clone(),
            redirect_uri: p.redirect_uri.clone(),
            challenge: p.challenge.clone(),
            scopes,
        }),
    );
    Ok(axum::Json(Answer { redirect: o.back(&p.redirect_uri, &[("code", &code)], p.state.as_deref()) }))
}

/// Refuses the request.
#[utoipa::path(
    delete,
    path = "/api/v1/oauth/requests/{id}",
    params(("id" = String, Path)),
    responses((status = 200, body = Answer))
)]
async fn deny(State(app): State<App>, user: UserId, Path(id): Path<String>) -> Result<axum::Json<Answer>> {
    let o = oauth(&app)?;
    let p = o.pending.remove(&id).filter(|p| p.user == user).ok_or_else(gone)?;
    let params = [("error", "access_denied"), ("error_description", "The user said no")];
    Ok(axum::Json(Answer { redirect: o.back(&p.redirect_uri, &params, p.state.as_deref()) }))
}

#[derive(Deserialize)]
struct TokenRequest {
    grant_type: String,
    code: Option<String>,
    redirect_uri: Option<String>,
    client_id: Option<String>,
    code_verifier: Option<String>,
    refresh_token: Option<String>,
    resource: Option<String>,
}

/// The token endpoint: a code with its PKCE verifier, or a refresh token.
async fn token(State(app): State<App>, form: Result<Form<TokenRequest>, FormRejection>) -> Result<Response, Refusal> {
    let o = oauth(&app)?;
    let Form(f) = form.map_err(|e| Refusal::bad("invalid_request", e.body_text()))?;
    let client_id = f.client_id.as_deref().ok_or_else(|| Refusal::bad("invalid_request", "client_id is missing"))?;
    let invalid = || Refusal::bad("invalid_grant", "The code or refresh token is unknown, used or expired");
    if f.resource.as_ref().is_some_and(|r| *r != o.resource) {
        return Err(Refusal::bad("invalid_target", "The only resource here is its MCP server"));
    }

    let tokens = match f.grant_type.as_str() {
        "authorization_code" => {
            let code = o.codes.remove(&store::hash(f.code.as_deref().unwrap_or_default())).ok_or_else(invalid)?;
            let verified = f.code_verifier.as_deref().is_some_and(|v| {
                let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(v));
                pkce(v) && bool::from(challenge.as_bytes().ct_eq(code.challenge.as_bytes()))
            });
            // OAuth 2.1 drops redirect_uri here; when a client still sends it, it must match.
            let redirect = f.redirect_uri.as_ref().is_none_or(|r| *r == code.redirect_uri);
            if code.client_id != client_id || !redirect || !verified {
                return Err(invalid());
            }
            o.create(&app.db, &code).await?.ok_or_else(invalid)?
        }
        "refresh_token" => {
            let token = f.refresh_token.as_deref().unwrap_or_default();
            o.refresh(&app.db, token, client_id).await?.ok_or_else(invalid)?
        }
        _ => return Err(Refusal::bad("unsupported_grant_type", "authorization_code or refresh_token")),
    };
    Ok(([(header::CACHE_CONTROL, "no-store")], axum::Json(tokens)).into_response())
}

#[derive(Deserialize)]
struct Registration {
    #[serde(default)]
    redirect_uris: Vec<String>,
    client_name: Option<String>,
}

/// Dynamic client registration (RFC 7591), for clients without a metadata document. Every client is public, whatever
/// it asks for.
async fn register(
    State(app): State<App>,
    body: Result<axum::Json<Registration>, JsonRejection>,
) -> Result<Response, Refusal> {
    let o = oauth(&app)?;
    let axum::Json(r) = body.map_err(|e| Refusal::bad("invalid_client_metadata", e.body_text()))?;
    let c = o.clients.register(r.client_name, r.redirect_uris).await?;
    let body = json!({
        "client_id": c.id,
        "client_id_issued_at": now(),
        "client_name": c.name,
        "redirect_uris": c.redirect_uris,
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": "none",
    });
    Ok((StatusCode::CREATED, [(header::CACHE_CONTROL, "no-store")], axum::Json(body)).into_response())
}

/// An app the user let in.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = oauth::Grant)]
struct Grant {
    id: i64,
    /// The client's own name.
    name: String,
    client_id: String,
    scopes: Vec<Scope>,
    /// Unix seconds.
    created_at: i64,
    /// Unix seconds of the last token refresh, within an hour of the last use.
    used_at: i64,
}

/// The apps the user let in, last used first.
#[utoipa::path(get, path = "/api/v1/oauth/grants", responses((status = 200, body = Vec<Grant>)))]
async fn grants(State(app): State<App>, user: UserId) -> Result<axum::Json<Vec<Grant>>> {
    let sql = "SELECT id, client_name, client_id, scopes, created_at, used_at FROM oauth_grants
               WHERE user_id = $1 AND refresh_expires > $2 ORDER BY used_at DESC";
    let rows = app.db.conn().await?.query(sql, &[&user, &now()]).await?;
    let grants = rows.iter().map(|r| Grant {
        id: r.get(0),
        name: r.get(1),
        client_id: r.get(2),
        scopes: parse_scopes(r.get(3)),
        created_at: r.get(4),
        used_at: r.get(5),
    });
    Ok(axum::Json(grants.collect()))
}

/// Gives a grant these scopes: its tokens get them at once.
#[utoipa::path(
    put,
    path = "/api/v1/oauth/grants/{id}",
    params(("id" = i64, Path)),
    request_body = Consent,
    responses((status = 204, description = "Changed"))
)]
async fn change(
    State(app): State<App>,
    user: UserId,
    Path(id): Path<i64>,
    Json(c): Json<Consent>,
) -> Result<StatusCode> {
    let scopes: Vec<Scope> = Scope::ALL.into_iter().filter(|s| c.scopes.contains(s)).collect();
    if scopes.is_empty() {
        return Err(Error::bad("Pick at least one scope"));
    }
    let sql = "UPDATE oauth_grants SET scopes = $1 WHERE id = $2 AND user_id = $3";
    if app.db.conn().await?.execute(sql, &[&scope_string(scopes), &id, &user]).await? == 0 {
        return Err(Error::not_found("No such app"));
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Ends a grant: its tokens stop working at once.
#[utoipa::path(
    delete,
    path = "/api/v1/oauth/grants/{id}",
    params(("id" = i64, Path)),
    responses((status = 204, description = "Ended"))
)]
async fn revoke(State(app): State<App>, user: UserId, Path(id): Path<i64>) -> Result<StatusCode> {
    let sql = "DELETE FROM oauth_grants WHERE id = $1 AND user_id = $2";
    app.db.conn().await?.execute(sql, &[&id, &user]).await?;
    Ok(StatusCode::NO_CONTENT)
}
