//! The one stream of server-sent events for a signed-in user (AI-written).

use std::convert::Infallible;

use axum::{
    extract::State,
    response::sse::{Event, KeepAlive, Sse},
};
use futures_util::{Stream, StreamExt, stream};
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{App, db::UserId, microsoft, search};

pub fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new().routes(routes!(events))
}

/// `search` events with the search.Status: one at once, then after each change. `chats` events with the ids of the
/// conversations that changed, checked every 15 seconds while a browser listens. The stream ends when it falls
/// behind; the browser connects again.
#[utoipa::path(
    get,
    path = "/api/v1/events",
    responses((status = 200, description = "`search` and `chats` events", content_type = "text/event-stream"))
)]
async fn events(State(app): State<App>, user: UserId) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let chats = match app.ms.get(user).await {
        Ok(ms) => microsoft::chats::chat_events(&ms).left_stream(),
        Err(_) => stream::empty().right_stream(),
    };
    Sse::new(stream::select(search::routes::status_events(app, user), chats).map(Ok)).keep_alive(KeepAlive::default())
}
