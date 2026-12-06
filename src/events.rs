//! The one stream of server-sent events for a signed-in user (AI-written).

use std::convert::Infallible;

use axum::{
    extract::State,
    response::sse::{Event, KeepAlive, Sse},
};
use futures_util::{Stream, StreamExt, stream};
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{App, cache, db::UserId, search};

pub fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new().routes(routes!(events))
}

/// `changed` events with a cache kind such as `microsoft:mail` when a background fetch brought a new answer, and
/// `search` events with the search.Status: one at once, then after each change. The stream ends when it falls
/// behind; the browser connects again.
#[utoipa::path(
    get,
    path = "/api/v1/events",
    responses((status = 200, description = "`changed` and `search` events", content_type = "text/event-stream"))
)]
async fn events(State(app): State<App>, user: UserId) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    // Either source ending ends the stream, so the browser reconnects to both.
    let end = || stream::once(async { None });
    let changed = cache::changed_events(&app.cache, user).map(Some).chain(end());
    let search = search::routes::status_events(app, user).map(Some).chain(end());
    let events =
        stream::select(changed, search).take_while(|e| std::future::ready(e.is_some())).filter_map(|e| async { e });
    Sse::new(events.map(Ok)).keep_alive(KeepAlive::default())
}
