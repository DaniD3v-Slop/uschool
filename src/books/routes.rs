//! The books tab's HTTP API, written by an AI. docs/API.md has the shapes.

use std::path::PathBuf;

use axum::{
    Json,
    extract::{Request, State},
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use tower::ServiceExt;
use tower_http::services::ServeFile;
use utoipa::IntoParams;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::{Book, Hit, Shelf, not_found};
use crate::{
    App,
    db::UserId,
    error::Result,
    extract::{Fresh, Path, Query},
};

/// Page SVGs come from digi4school: one opened directly must never run script on this origin.
const SVG_CSP: &str = "default-src 'none'; img-src data:; style-src 'unsafe-inline'; sandbox";

pub fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(shelf))
        .routes(routes!(search))
        .routes(routes!(book, remove))
        .routes(routes!(open))
        .routes(routes!(page))
        .routes(routes!(text))
        .routes(routes!(cover))
}

/// The account's shelf joined with the downloaded books; `Cache-Control: no-cache` reads digi4school again.
#[utoipa::path(get, path = "/api/v1/books", responses((status = 200, body = Shelf)))]
async fn shelf(State(app): State<App>, user: UserId, Fresh(fresh): Fresh) -> Result<Json<Shelf>> {
    Ok(Json(app.books.shelf(user, fresh).await?))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct SearchQuery {
    q: String,
    /// Only this book; 0 searches all.
    #[serde(default)]
    book: i64,
}

/// Full-text search over the downloaded books' text, at most 200 hits.
#[utoipa::path(get, path = "/api/v1/books/search", params(SearchQuery), responses((status = 200, body = Vec<Hit>)))]
async fn search(State(app): State<App>, user: UserId, Query(q): Query<SearchQuery>) -> Result<Json<Vec<Hit>>> {
    let book = [q.book];
    let within = (q.book != 0).then_some(&book[..]);
    Ok(Json(app.books.search(user, &q.q, within, within.is_some(), 200).await?))
}

#[utoipa::path(
    get,
    path = "/api/v1/books/{id}",
    params(("id" = i64, Path)),
    responses((status = 200, body = Book))
)]
async fn book(State(app): State<App>, user: UserId, Path(id): Path<i64>) -> Result<Json<Book>> {
    Ok(Json(app.books.book(user, id).await?))
}

/// Starts or resumes the download; the book's `state` shows how it goes.
#[utoipa::path(
    post,
    path = "/api/v1/books/{id}/open",
    params(("id" = i64, Path)),
    responses((status = 200, body = Book))
)]
async fn open(State(app): State<App>, user: UserId, Path(id): Path<i64>) -> Result<Json<Book>> {
    Ok(Json(app.books.open(user, id).await?))
}

/// Deletes the downloaded copy; the book stays on the shelf.
#[utoipa::path(
    delete,
    path = "/api/v1/books/{id}",
    params(("id" = i64, Path)),
    responses((status = 204, description = "Deleted"))
)]
async fn remove(State(app): State<App>, user: UserId, Path(id): Path<i64>) -> Result<StatusCode> {
    app.books.remove(user, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// A page as SVG; `file` is `{n}.svg`, counted from 1.
#[utoipa::path(
    get,
    path = "/api/v1/books/{id}/pages/{file}",
    params(("id" = i64, Path), ("file" = String, Path)),
    responses((status = 200, description = "The page", content_type = "image/svg+xml"))
)]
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
#[utoipa::path(
    get,
    path = "/api/v1/books/{id}/text/{n}",
    params(("id" = i64, Path), ("n" = usize, Path)),
    responses((status = 200, description = "The runs", content_type = "application/json"))
)]
async fn text(State(app): State<App>, user: UserId, Path((id, n)): Path<(i64, usize)>) -> Result<Response> {
    let runs = app.books.runs(user, id, n).await?;
    Ok(([(header::CONTENT_TYPE, "application/json")], runs).into_response())
}

#[utoipa::path(
    get,
    path = "/api/v1/books/{id}/cover.jpg",
    params(("id" = i64, Path)),
    responses((status = 200, description = "The cover", content_type = "image/jpeg"))
)]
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
