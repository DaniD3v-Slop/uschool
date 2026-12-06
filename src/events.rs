//! The one stream of server-sent events for a signed-in user (AI-written).

use std::convert::Infallible;

use axum::{
    extract::State,
    response::sse::{Event, KeepAlive, Sse},
};
use futures_util::{Stream, StreamExt};
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{App, db::UserId, search};

pub fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new().routes(routes!(events))
}

/// `search` events with the search.Status: one at once, then after each change. The stream ends when it falls
/// behind; the browser connects again. New kinds of events, such as new mail, join this stream.
#[utoipa::path(
    get,
    path = "/api/v1/events",
    responses((status = 200, description = "`search` events", content_type = "text/event-stream"))
)]
async fn events(State(app): State<App>, user: UserId) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    Sse::new(search::routes::status_events(app, user).map(Ok)).keep_alive(KeepAlive::default())
}
