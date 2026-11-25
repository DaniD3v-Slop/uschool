//! The Moodle tab's HTTP API, written by an AI. docs/API.md has the shapes.

use axum::{
    Json, Router,
    body::Body,
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::Response,
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    LoginInput,
    uploads::Uploads,
    views::{Assignment, Choice, CourseDetail, GradeRow, Home, Publication},
};
use crate::{
    App,
    db::UserId,
    error::Result,
    extract::{Json as Payload, Path, Query},
    file,
};

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/v1/moodle", get(home))
        .route("/api/v1/moodle/refresh", post(refresh))
        .route("/api/v1/moodle/courses/{id}", get(course))
        .route("/api/v1/moodle/courses/{id}/grades", get(grades))
        .route("/api/v1/moodle/assignments/{cmid}", get(assignment))
        .route("/api/v1/moodle/assignments/{cmid}/submission", post(change_submission))
        .route("/api/v1/moodle/assignments/{cmid}/submit", post(submit))
        .route("/api/v1/moodle/choices/{cmid}", get(choice).post(answer_choice))
        .route("/api/v1/moodle/publications/{cmid}", get(publication).post(change_publication))
        .route("/api/v1/moodle/publications/{cmid}/zip", get(publication_zip))
        .route("/api/v1/moodle/publications/{cmid}/files/{id}", get(publication_file))
        .route("/api/v1/moodle/uploads", post(upload))
        .route("/api/v1/moodle/file", get(file))
        .route("/api/v1/moodle/page", get(page))
        .route("/api/v1/moodle/login", get(login).post(set_login))
}

async fn home(State(app): State<App>, user: UserId) -> Result<Json<Home>> {
    Ok(Json(app.moodle.home(user).await?))
}

async fn refresh(State(app): State<App>, user: UserId) -> StatusCode {
    app.moodle.refresh(user);
    StatusCode::NO_CONTENT
}

async fn course(State(app): State<App>, user: UserId, Path(id): Path<i64>) -> Result<Json<CourseDetail>> {
    Ok(Json(app.moodle.course(user, id).await?))
}

async fn grades(State(app): State<App>, user: UserId, Path(id): Path<i64>) -> Result<Json<Vec<GradeRow>>> {
    Ok(Json(app.moodle.grade_items(user, id).await?))
}

/// The website passes the course when it knows it, which narrows Moodle's search.
#[derive(Deserialize)]
struct CourseQuery {
    #[serde(default)]
    course: i64,
}

async fn assignment(
    State(app): State<App>,
    user: UserId,
    Path(cmid): Path<i64>,
    Query(q): Query<CourseQuery>,
) -> Result<Json<Assignment>> {
    let (a, course) = app.moodle.find_assignment(user, cmid, q.course).await?;
    Ok(Json(app.moodle.describe_assignment(user, &a, &course).await?))
}

/// Files to add are ids from the upload route; files to remove are names. Without `text`, the online text
/// stays as it is.
#[derive(Deserialize)]
struct Change {
    #[serde(default)]
    add: Vec<String>,
    #[serde(default)]
    remove: Vec<String>,
    text: Option<String>,
}

async fn change_submission(
    State(app): State<App>,
    user: UserId,
    Path(cmid): Path<i64>,
    Query(q): Query<CourseQuery>,
    Payload(change): Payload<Change>,
) -> Result<Json<Assignment>> {
    let m = &app.moodle;
    let (a, course) = m.find_assignment(user, cmid, q.course).await?;
    let taken = m.uploads.take(user, &change.add).await?;
    m.save_submission(user, &a, &taken, &change.remove, change.text).await?;
    Uploads::remove(&taken).await;
    Ok(Json(m.describe_assignment(user, &a, &course).await?))
}

async fn submit(
    State(app): State<App>,
    user: UserId,
    Path(cmid): Path<i64>,
    Query(q): Query<CourseQuery>,
) -> Result<Json<Assignment>> {
    let (a, course) = app.moodle.find_assignment(user, cmid, q.course).await?;
    app.moodle.submit_for_grading(user, &a).await?;
    Ok(Json(app.moodle.describe_assignment(user, &a, &course).await?))
}

async fn choice(
    State(app): State<App>,
    user: UserId,
    Path(cmid): Path<i64>,
    Query(q): Query<CourseQuery>,
) -> Result<Json<Choice>> {
    Ok(Json(app.moodle.choice(user, cmid, q.course).await?))
}

#[derive(Deserialize)]
struct Answer {
    #[serde(default)]
    options: Vec<i64>,
}

async fn answer_choice(
    State(app): State<App>,
    user: UserId,
    Path(cmid): Path<i64>,
    Query(q): Query<CourseQuery>,
    Payload(answer): Payload<Answer>,
) -> Result<Json<Choice>> {
    app.moodle.answer_choice(user, cmid, q.course, answer.options).await?;
    Ok(Json(app.moodle.choice(user, cmid, q.course).await?))
}

async fn publication(State(app): State<App>, user: UserId, Path(cmid): Path<i64>) -> Result<Json<Publication>> {
    Ok(Json(app.moodle.publication(user, cmid).await?))
}

async fn change_publication(
    State(app): State<App>,
    user: UserId,
    Path(cmid): Path<i64>,
    Payload(change): Payload<Change>,
) -> Result<Json<Publication>> {
    let m = &app.moodle;
    let taken = m.uploads.take(user, &change.add).await?;
    m.change_publication(user, cmid, &taken, &change.remove).await?;
    Uploads::remove(&taken).await;
    Ok(Json(m.publication(user, cmid).await?))
}

#[derive(Deserialize)]
struct Download {
    #[serde(default)]
    download: bool,
}

async fn publication_zip(State(app): State<App>, user: UserId, Path(cmid): Path<i64>) -> Result<Response> {
    let f = app.moodle.web(user, |w| async move { w.publication_zip(cmid).await }).await?;
    Ok(stream(f, true))
}

async fn publication_file(
    State(app): State<App>,
    user: UserId,
    Path((cmid, id)): Path<(i64, i64)>,
    Query(q): Query<Download>,
) -> Result<Response> {
    let f = app.moodle.web(user, |w| async move { w.publication_file(cmid, id).await }).await?;
    Ok(stream(f, q.download))
}

#[derive(Deserialize)]
struct Name {
    name: String,
}

/// Takes the raw file as the body and its name in the query. Uploads not used within an hour are deleted.
async fn upload(
    State(app): State<App>,
    user: UserId,
    Query(q): Query<Name>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<Value>> {
    let declared = headers.get(header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()?.parse().ok());
    let (id, size) = app.moodle.uploads.store(user, &q.name, declared, body.into_data_stream()).await?;
    Ok(Json(json!({"id": id, "size": size})))
}

#[derive(Deserialize)]
struct FileQuery {
    url: String,
    #[serde(default)]
    download: bool,
}

/// Moodle drops the charset; its text files are UTF-8.
fn stream(f: moodle::File, download: bool) -> Response {
    let mime = if f.mime.starts_with("text/") { format!("{}; charset=utf-8", f.mime) } else { f.mime };
    file::response(
        &mime,
        &f.name,
        !download,
        f.size,
        "private, max-age=300",
        Body::from_stream(f.response.bytes_stream()),
    )
}

async fn file(State(app): State<App>, user: UserId, Query(q): Query<FileQuery>) -> Result<Response> {
    Ok(stream(app.moodle.open_file(user, &q.url).await?, q.download))
}

#[derive(Deserialize)]
struct PageQuery {
    url: String,
}

/// The website sanitizes the HTML again before showing it.
async fn page(State(app): State<App>, user: UserId, Query(q): Query<PageQuery>) -> Result<Json<Value>> {
    Ok(Json(json!({"html": app.moodle.page_html(user, &q.url).await?})))
}

async fn login(State(app): State<App>, user: UserId) -> Result<Json<Value>> {
    Ok(Json(app.moodle.status(user)?))
}

async fn set_login(State(app): State<App>, user: UserId, Payload(input): Payload<LoginInput>) -> Result<Json<Value>> {
    app.moodle.set_login(user, input).await?;
    Ok(Json(json!({"ok": true})))
}
