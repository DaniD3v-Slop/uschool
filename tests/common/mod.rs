//! Test helpers (AI-written): a server on a temporary DATA_DIR and a database of its own in the Postgres at
//! `TEST_DATABASE_URL`, driven in-process.

#![allow(dead_code)]

pub mod ms;

use axum::{
    Router,
    body::Body,
    http::{Request, Response},
};
use clap::Parser;
use deadpool_postgres::tokio_postgres::{
    self, NoTls,
    types::{FromSqlOwned, ToSql},
};
use http_body_util::BodyExt;
use tempfile::TempDir;
use tower::ServiceExt;
use uschool::{config::Config, db::UserId};

pub struct Server {
    pub router: Router,
    pub app: uschool::App,
    pub dir: TempDir,
    pub db: Database,
}

/// A server with the given extra settings, e.g. `["--canonical-host", "school.example"]`; `APP_AUTH=none` unless set.
pub async fn server(args: &[&str]) -> Server {
    server_with(args, |_| {}).await
}

pub async fn server_with(args: &[&str], tweak: impl FnOnce(&mut Config)) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data").to_string_lossy().into_owned();
    let web = dir.path().join("web").to_string_lossy().into_owned();
    let db = database().await;
    let mut argv = vec!["uschool", "--data-dir", &data, "--web-dir", &web, "--database-url", &db.url];
    if !args.contains(&"--app-auth") {
        argv.extend(["--app-auth", "none"]);
    }
    argv.extend_from_slice(args);
    let mut config = Config::try_parse_from(argv).unwrap();
    tweak(&mut config);
    let app = uschool::App::new(config).await.unwrap();
    Server { router: uschool::router(app.clone()), app, dir, db }
}

/// A test's own database; it goes when the test ends.
pub struct Database {
    pub url: String,
    name: String,
}

/// A new empty database, so tests don't see each other's rows.
pub async fn database() -> Database {
    let name = format!("t{}", rand::random::<u64>());
    admin(format!("CREATE DATABASE {name}")).await;
    Database { url: format!("{} dbname={name}", base()), name }
}

fn base() -> String {
    std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL names a Postgres with pgvector")
}

async fn admin(sql: String) {
    let (pg, conn) = tokio_postgres::connect(&base(), NoTls).await.unwrap();
    tokio::spawn(conn);
    pg.batch_execute(&sql).await.unwrap();
}

impl Drop for Database {
    /// On a thread of its own: the test's runtime may be the one ending.
    fn drop(&mut self) {
        let sql = format!("DROP DATABASE {} WITH (FORCE)", self.name);
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        std::thread::spawn(move || rt.block_on(admin(sql))).join().unwrap();
    }
}

/// The first column of the one row `sql` answers.
pub async fn one<T: FromSqlOwned>(s: &Server, sql: &str, params: &[&(dyn ToSql + Sync)]) -> T {
    s.app.db.conn().await.unwrap().query_one(sql, params).await.unwrap().get(0)
}

/// Runs statements on the server's database.
pub async fn sql(s: &Server, sql: &str) {
    s.app.db.conn().await.unwrap().batch_execute(sql).await.unwrap();
}

impl Server {
    pub async fn send(&self, req: Request<Body>) -> Response<Body> {
        self.router.clone().oneshot(req).await.unwrap()
    }

    pub async fn get(&self, path: &str) -> Response<Body> {
        self.send(Request::get(path).body(Body::empty()).unwrap()).await
    }
}

pub fn json(method: &str, path: &str, body: serde_json::Value) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

/// Uploads a file and returns its id for a later change or mail.
pub async fn upload(s: &Server, name: &str, kind: &str, data: Vec<u8>) -> String {
    let req = Request::post(format!("/api/v1/uploads?name={name}")).header("content-type", kind);
    body_json(s.send(req.body(Body::from(data)).unwrap()).await).await["id"].as_str().unwrap().to_owned()
}

/// A GET that asks for a fresh answer.
pub fn fresh(path: &str) -> Request<Body> {
    Request::get(path).header("cache-control", "no-cache").body(Body::empty()).unwrap()
}

pub async fn body(res: Response<Body>) -> Vec<u8> {
    res.into_body().collect().await.unwrap().to_bytes().to_vec()
}

pub async fn body_json(res: Response<Body>) -> serde_json::Value {
    serde_json::from_slice(&body(res).await).unwrap()
}

/// A service's entry in `GET /api/v1/me`.
pub async fn connection(s: &Server, service: &str) -> serde_json::Value {
    body_json(s.get("/api/v1/me").await).await["connections"][service].take()
}

/// The one user of `APP_AUTH=none`.
pub async fn local_user(s: &Server) -> UserId {
    let c = s.app.db.conn().await.unwrap();
    c.query_one("SELECT id FROM users WHERE issuer = 'local'", &[]).await.unwrap().get(0)
}

pub fn header<'a>(res: &'a Response<Body>, name: &str) -> &'a str {
    res.headers().get(name).map_or("", |v| v.to_str().unwrap())
}

/// The `Set-Cookie` header that sets `name`, with its attributes.
pub fn set_cookie(res: &Response<Body>, name: &str) -> String {
    let prefix = format!("{name}=");
    res.headers()
        .get_all("set-cookie")
        .iter()
        .map(|v| v.to_str().unwrap().to_owned())
        .find(|v| v.starts_with(&prefix))
        .unwrap_or_else(|| panic!("no {name} cookie"))
}

/// A form POST, as OAuth clients send to the token endpoint.
pub fn form(path: &str, pairs: &[(&str, &str)]) -> Request<Body> {
    let body = url::form_urlencoded::Serializer::new(String::new()).extend_pairs(pairs).finish();
    Request::post(path).header("content-type", "application/x-www-form-urlencoded").body(Body::from(body)).unwrap()
}

/// The PKCE verifier of the test clients and its S256 challenge.
pub const VERIFIER: &str = "a-test-verifier-that-is-long-enough-for-pkce-43";

pub fn challenge(verifier: &str) -> String {
    use base64::Engine;
    use sha2::Digest;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(sha2::Sha256::digest(verifier))
}

/// Starts an authorization for `client` and returns the consent request id (the local user is signed in).
pub async fn authorize(s: &Server, client: &str, redirect: &str, scope: &str) -> String {
    let query = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs([
            ("response_type", "code"),
            ("client_id", client),
            ("redirect_uri", redirect),
            ("code_challenge", &challenge(VERIFIER)),
            ("code_challenge_method", "S256"),
            ("state", "st"),
            ("scope", scope),
            ("resource", "https://school.example/api/mcp"),
        ])
        .finish();
    let res = s.get(&format!("/oauth/authorize?{query}")).await;
    assert_eq!(res.status(), 303, "{:?}", body_json(res).await);
    header(&res, "location").strip_prefix("/consent?request=").unwrap().to_owned()
}

/// Grants a consent request and returns the code from the redirect back to the client.
pub async fn consent(s: &Server, request: &str, scopes: &[&str]) -> String {
    let res = s.send(json("POST", &format!("/api/v1/oauth/requests/{request}"), serde_json::json!({"scopes": scopes})));
    let answer = body_json(res.await).await;
    let to = url::Url::parse(answer["redirect"].as_str().unwrap()).unwrap();
    to.query_pairs().find(|(k, _)| k == "code").unwrap().1.into_owned()
}

/// Tokens for a newly registered client with these scopes: registration, consent and the code exchange.
pub async fn mcp_tokens(s: &Server, scopes: &[&str]) -> serde_json::Value {
    let redirect = "http://127.0.0.1:4000/cb";
    let reg = json("POST", "/oauth/register", serde_json::json!({"client_name": "Test", "redirect_uris": [redirect]}));
    let client = body_json(s.send(reg).await).await["client_id"].as_str().unwrap().to_owned();
    let code = consent(s, &authorize(s, &client, redirect, "").await, scopes).await;
    let res = s
        .send(form(
            "/oauth/token",
            &[
                ("grant_type", "authorization_code"),
                ("code", &code),
                ("client_id", &client),
                ("code_verifier", VERIFIER),
            ],
        ))
        .await;
    let mut tokens = body_json(res).await;
    tokens["client_id"] = client.into();
    tokens
}

/// A JSON-RPC call to the MCP server with this access token.
pub fn mcp(token: &str, body: serde_json::Value) -> Request<Body> {
    Request::post("/api/mcp")
        .header("host", "school.example")
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .header("mcp-protocol-version", "2025-06-18")
        .body(Body::from(body.to_string()))
        .unwrap()
}

/// The tool names a token sees.
pub async fn tool_names(s: &Server, token: &str) -> Vec<String> {
    let list =
        body_json(s.send(mcp(token, serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}))).await)
            .await;
    list["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_owned()).collect()
}
