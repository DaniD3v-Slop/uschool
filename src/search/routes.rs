//! The search API (AI-written). docs/API.md has the shapes.

use std::{convert::Infallible, time::Duration};

use axum::{
    Json,
    extract::State,
    http::StatusCode,
    response::sse::{Event, KeepAlive, Sse},
};
use futures_util::{Stream, stream};
use serde::Deserialize;
use utoipa::IntoParams;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::{Found, Kind, Query as Find, Status, sync};
use crate::{App, db::UserId, error::Result, extract::Query};

pub fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(search))
        .routes(routes!(resync))
        .routes(routes!(status))
        .routes(routes!(status_events))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct SearchQuery {
    q: String,
    /// Default all.
    kind: Option<Kind>,
    /// Only this course's files and tasks (`teams:{team}` or `moodle:{course}`), hidden or not.
    course: Option<String>,
    /// Only this book's pages.
    book: Option<i64>,
    /// At most 50.
    limit: Option<usize>,
    /// A `next` of the page before.
    cursor: Option<usize>,
}

/// Files and tasks of the user's classes and courses by title and text, and book pages, best first. The first search
/// starts the first sync.
#[utoipa::path(get, path = "/api/v1/search", params(SearchQuery), responses((status = 200, body = Found)))]
async fn search(State(app): State<App>, user: UserId, Query(q): Query<SearchQuery>) -> Result<Json<Found>> {
    sync::start(&app, user, true).await?;
    let kinds = q.kind.map_or(Kind::ALL.to_vec(), |k| vec![k]);
    let find = Find {
        q: &q.q,
        kinds: &kinds,
        course: q.course.as_deref(),
        book: q.book,
        limit: q.limit.unwrap_or(20).clamp(1, 50),
        offset: q.cursor.unwrap_or(0),
    };
    Ok(Json(app.search.find(&app.books, user, find).await?))
}

/// Syncs the user's files now, unless a sync ran in the last 10 minutes.
#[utoipa::path(post, path = "/api/v1/search/sync", responses((status = 202, description = "Syncing")))]
async fn resync(State(app): State<App>, user: UserId) -> Result<StatusCode> {
    sync::start(&app, user, false).await?;
    Ok(StatusCode::ACCEPTED)
}

/// How far the index of the user's files is.
#[utoipa::path(get, path = "/api/v1/search/status", responses((status = 200, body = Status)))]
async fn status(State(app): State<App>, user: UserId) -> Result<Json<Status>> {
    Ok(Json(sync::status(&app, user).await?))
}

/// The status as server-sent `status` events: one at once, then one after each change, at most one a second. The
/// stream ends when the status can't be read; the browser connects again.
#[utoipa::path(
    get,
    path = "/api/v1/search/status/events",
    responses((status = 200, description = "`status` events, each a search.Status", content_type = "text/event-stream"))
)]
async fn status_events(State(app): State<App>, user: UserId) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let changes = app.search.progress.subscribe();
    let events = stream::unfold((app, changes, true), move |(app, mut changes, first)| async move {
        if !first {
            tokio::time::sleep(Duration::from_secs(1)).await;
            changes.changed().await.ok()?;
        }
        changes.mark_unchanged();
        let event = Event::default().event("status").json_data(sync::status(&app, user).await.ok()?).ok()?;
        Some((Ok(event), (app, changes, false)))
    });
    Sse::new(events).keep_alive(KeepAlive::default())
}
