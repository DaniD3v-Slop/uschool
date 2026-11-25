//! The books tab's HTTP API, written by an AI. docs/API.md has the shapes.

use std::path::PathBuf;

use axum::{
    Json, Router,
    extract::{Request, State},
    http::{HeaderValue, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use tower::ServiceExt;
use tower_http::services::ServeFile;

use super::{Book, Hit, LoginInput, Shelf, Status, not_found};
use crate::{
    App,
    db::UserId,
    error::Result,
    extract::{Json as Payload, Path, Query},
};

/// Page SVGs come from digi4school: one opened directly must never run script on this origin.
const SVG_CSP: &str = "default-src 'none'; img-src data:; style-src 'unsafe-inline'; sandbox";

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/v1/books", get(shelf))
        .route("/api/v1/books/login", get(login).post(set_login))
        .route("/api/v1/books/search", get(search))
        .route("/api/v1/books/{id}", get(book).delete(remove))
        .route("/api/v1/books/{id}/open", post(open))
        .route("/api/v1/books/{id}/pages/{file}", get(page))
        .route("/api/v1/books/{id}/text/{n}", get(text))
        .route("/api/v1/books/{id}/cover.jpg", get(cover))
}

#[derive(Deserialize)]
struct ShelfQuery {
    #[serde(default)]
    refresh: bool,
}

async fn shelf(State(app): State<App>, user: UserId, Query(q): Query<ShelfQuery>) -> Result<Json<Shelf>> {
    Ok(Json(app.books.shelf(user, q.refresh).await?))
}

async fn login(State(app): State<App>, user: UserId) -> Result<Json<Status>> {
    Ok(Json(app.books.status(user)?))
}

async fn set_login(State(app): State<App>, user: UserId, Payload(input): Payload<LoginInput>) -> Result<Json<Value>> {
    app.books.set_login(user, input).await?;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct SearchQuery {
    q: String,
    #[serde(default)]
    book: i64,
}

async fn search(State(app): State<App>, user: UserId, Query(q): Query<SearchQuery>) -> Result<Json<Vec<Hit>>> {
    let book = (q.book != 0).then_some(q.book);
    Ok(Json(app.books.search(user, &q.q, book, 200).await?))
}

async fn book(State(app): State<App>, user: UserId, Path(id): Path<i64>) -> Result<Json<Book>> {
    Ok(Json(app.books.book(user, id)?))
}

async fn open(State(app): State<App>, user: UserId, Path(id): Path<i64>) -> Result<Json<Book>> {
    Ok(Json(app.books.open(user, id).await?))
}

async fn remove(State(app): State<App>, user: UserId, Path(id): Path<i64>) -> Result<Json<Value>> {
    app.books.remove(user, id).await?;
    Ok(Json(json!({"ok": true})))
}

async fn page(
    State(app): State<App>,
    user: UserId,
    Path((id, file)): Path<(i64, String)>,
    req: Request,
) -> Result<Response> {
    let n = file.strip_suffix(".svg").and_then(|n| n.parse().ok()).ok_or_else(|| not_found("No such page"))?;
    let file = ServeFile::new(app.books.page(user, id, n).await?).precompressed_br();
    let mut res = file.oneshot(req).await.expect("ServeFile is infallible").into_response();
    let headers = res.headers_mut();
    headers.insert(header::VARY, HeaderValue::from_static("accept-encoding"));
    headers.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(SVG_CSP));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, max-age=31536000, immutable"));
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    Ok(res)
}

/// The page's text runs, `[[x, top, width, height, text]]` in SVG coordinates.
async fn text(State(app): State<App>, user: UserId, Path((id, n)): Path<(i64, usize)>) -> Result<Response> {
    let runs = app.books.runs(user, id, n)?;
    Ok(([(header::CONTENT_TYPE, "application/json")], runs).into_response())
}

async fn cover(State(app): State<App>, user: UserId, Path(id): Path<i64>, req: Request) -> Result<Response> {
    let mut res = serve(app.books.cover(user, id)?, req).await;
    let headers = res.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, max-age=86400"));
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    Ok(res)
}

async fn serve(file: PathBuf, req: Request) -> Response {
    ServeFile::new(file).oneshot(req).await.expect("ServeFile is infallible").into_response()
}
