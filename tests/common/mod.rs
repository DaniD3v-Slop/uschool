//! Test helpers (AI-written): a server on a temporary DATA_DIR, driven in-process.

#![allow(dead_code)]

pub mod ms;

use axum::{
    Router,
    body::Body,
    http::{Request, Response},
};
use clap::Parser;
use http_body_util::BodyExt;
use school::{config::Config, db::UserId};
use tempfile::TempDir;
use tower::ServiceExt;

pub struct Server {
    pub router: Router,
    pub app: school::App,
    pub dir: TempDir,
}

/// A server with the given extra settings, e.g. `["--canonical-host", "school.example"]`; `APP_AUTH=none` unless set.
pub fn server(args: &[&str]) -> Server {
    server_with(args, |_| {})
}

pub fn server_with(args: &[&str], tweak: impl FnOnce(&mut Config)) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data").to_string_lossy().into_owned();
    let web = dir.path().join("web").to_string_lossy().into_owned();
    let mut argv = vec!["school", "--data-dir", &data, "--web-dir", &web];
    if !args.contains(&"--app-auth") {
        argv.extend(["--app-auth", "none"]);
    }
    argv.extend_from_slice(args);
    let mut config = Config::try_parse_from(argv).unwrap();
    tweak(&mut config);
    let app = school::App::new(config).unwrap();
    Server { router: school::router(app.clone()), app, dir }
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
pub fn local_user(s: &Server) -> UserId {
    s.app.db.write(|c| c.query_row("SELECT id FROM users WHERE issuer = 'local'", [], |r| r.get(0))).unwrap()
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
