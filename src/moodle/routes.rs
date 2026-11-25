//! The Moodle tab's HTTP API, written by an AI. docs/API.md has the shapes.

use axum::{
    Json,
    body::Body,
    extract::{Request, State},
    http::{HeaderMap, header},
    middleware::{self, Next},
    response::Response,
};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::{router::OpenApiRouter, routes};

use super::{
    uploads::Uploads,
    views::{Assignment, Choice, CourseDetail, GradeRow, Home, Publication},
};
use crate::{
    App,
    db::UserId,
    error::{Error, Result},
    extract::{self, Json as Payload, Path, Query},
    file::{self, FileId},
};

pub fn routes(app: &App) -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(home))
        .routes(routes!(course))
        .routes(routes!(grades))
        .routes(routes!(assignment))
        .routes(routes!(change_submission))
        .routes(routes!(submit))
        .routes(routes!(choice, answer_choice))
        .routes(routes!(publication, change_publication))
        .routes(routes!(publication_zip))
        .routes(routes!(upload))
        .routes(routes!(page))
        .route_layer(middleware::from_fn_with_state(app.clone(), fresh))
}

/// `Cache-Control: no-cache` drops the user's cached Moodle answers, so this and later reads ask Moodle again.
async fn fresh(State(app): State<App>, req: Request, next: Next) -> Response {
    if let Some(&user) = req.extensions().get::<UserId>()
        && extract::fresh(req.headers())
    {
        app.moodle.refresh(user);
    }
    next.run(req).await
}

/// Upcoming deadlines over all courses.
#[utoipa::path(get, path = "/api/v1/moodle", responses((status = 200, body = Home)))]
async fn home(State(app): State<App>, user: UserId) -> Result<Json<Home>> {
    Ok(Json(app.moodle.home(user).await?))
}

#[utoipa::path(
    get,
    path = "/api/v1/moodle/courses/{id}",
    params(("id" = i64, Path)),
    responses((status = 200, body = CourseDetail))
)]
async fn course(State(app): State<App>, user: UserId, Path(id): Path<i64>) -> Result<Json<CourseDetail>> {
    Ok(Json(app.moodle.course(user, id).await?))
}

#[utoipa::path(
    get,
    path = "/api/v1/moodle/courses/{id}/grades",
    params(("id" = i64, Path)),
    responses((status = 200, body = Vec<GradeRow>))
)]
async fn grades(State(app): State<App>, user: UserId, Path(id): Path<i64>) -> Result<Json<Vec<GradeRow>>> {
    Ok(Json(app.moodle.grade_items(user, id).await?))
}

/// The website passes the course when it knows it, which narrows Moodle's search.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct CourseQuery {
    #[serde(default)]
    course: i64,
}

#[utoipa::path(
    get,
    path = "/api/v1/moodle/assignments/{cmid}",
    params(("cmid" = i64, Path), CourseQuery),
    responses((status = 200, body = Assignment))
)]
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
#[derive(Deserialize, ToSchema)]
#[schema(as = moodle::Change)]
struct Change {
    #[serde(default)]
    add: Vec<String>,
    #[serde(default)]
    remove: Vec<String>,
    text: Option<String>,
}

/// Changes the draft; files already there are kept.
#[utoipa::path(
    post,
    path = "/api/v1/moodle/assignments/{cmid}/submission",
    params(("cmid" = i64, Path), CourseQuery),
    request_body = Change,
    responses((status = 200, body = Assignment))
)]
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

/// Hands the draft in for grading.
#[utoipa::path(
    post,
    path = "/api/v1/moodle/assignments/{cmid}/submit",
    params(("cmid" = i64, Path), CourseQuery),
    responses((status = 200, body = Assignment))
)]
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

#[utoipa::path(
    get,
    path = "/api/v1/moodle/choices/{cmid}",
    params(("cmid" = i64, Path), CourseQuery),
    responses((status = 200, body = Choice))
)]
async fn choice(
    State(app): State<App>,
    user: UserId,
    Path(cmid): Path<i64>,
    Query(q): Query<CourseQuery>,
) -> Result<Json<Choice>> {
    Ok(Json(app.moodle.choice(user, cmid, q.course).await?))
}

#[derive(Deserialize, ToSchema)]
#[schema(as = moodle::Answer)]
struct Answer {
    /// Option ids; one unless the choice allows several.
    #[serde(default)]
    options: Vec<i64>,
}

#[utoipa::path(
    post,
    path = "/api/v1/moodle/choices/{cmid}",
    params(("cmid" = i64, Path), CourseQuery),
    request_body = Answer,
    responses((status = 200, body = Choice))
)]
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

#[utoipa::path(
    get,
    path = "/api/v1/moodle/publications/{cmid}",
    params(("cmid" = i64, Path)),
    responses((status = 200, body = Publication))
)]
async fn publication(State(app): State<App>, user: UserId, Path(cmid): Path<i64>) -> Result<Json<Publication>> {
    Ok(Json(app.moodle.publication(user, cmid).await?))
}

/// Adds and removes own files; `text` is ignored.
#[utoipa::path(
    post,
    path = "/api/v1/moodle/publications/{cmid}",
    params(("cmid" = i64, Path)),
    request_body = Change,
    responses((status = 200, body = Publication))
)]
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

/// Every file of the publication as one ZIP.
#[utoipa::path(
    get,
    path = "/api/v1/moodle/publications/{cmid}/zip",
    params(("cmid" = i64, Path)),
    responses((status = 200, description = "The ZIP", content_type = "application/zip"))
)]
async fn publication_zip(State(app): State<App>, user: UserId, Path(cmid): Path<i64>) -> Result<Response> {
    let f = app.moodle.web(user, |w| async move { w.publication_zip(cmid).await }).await?;
    Ok(file::moodle(f, true))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct Name {
    name: String,
}

#[derive(Serialize, ToSchema)]
#[schema(as = moodle::Upload)]
struct Upload {
    /// For `add` of a submission or publication change.
    id: String,
    size: u64,
}

/// Takes the raw file as the body and its name in the query. Uploads not used within an hour are deleted.
#[utoipa::path(
    post,
    path = "/api/v1/moodle/uploads",
    params(Name),
    request_body(content = Vec<u8>, content_type = "application/octet-stream"),
    responses((status = 200, body = Upload))
)]
async fn upload(
    State(app): State<App>,
    user: UserId,
    Query(q): Query<Name>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<Upload>> {
    let declared = headers.get(header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()?.parse().ok());
    let (id, size) = app.moodle.uploads.store(user, &q.name, declared, body.into_data_stream()).await?;
    Ok(Json(Upload { id, size }))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct PageQuery {
    /// A `moodle:file:` id.
    #[param(value_type = String)]
    file: FileId,
}

#[derive(Serialize, ToSchema)]
#[schema(as = moodle::Page)]
struct Page {
    html: String,
}

/// An HTML file of a Moodle course; the website sanitizes the HTML again before showing it.
#[utoipa::path(get, path = "/api/v1/moodle/page", params(PageQuery), responses((status = 200, body = Page)))]
async fn page(State(app): State<App>, user: UserId, Query(q): Query<PageQuery>) -> Result<Json<Page>> {
    let FileId::Moodle(path) = q.file else {
        return Err(Error::bad("Not a Moodle file"));
    };
    Ok(Json(Page { html: app.moodle.page_html(user, &format!("pluginfile.php/{path}")).await? }))
}
