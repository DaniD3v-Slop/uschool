//! HTTP routes of the Microsoft part (AI-written); shapes in docs/API.md.

use axum::{
    Json, Router,
    body::Body,
    extract::{Path, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{chats, teams::DRIVE_ID};
use crate::{
    App,
    error::{Error, Result},
    extract::{Json as Payload, Query},
};

/// The largest file the own work takes through the server.
const MAX_UPLOAD: u64 = 250 * 1024 * 1024;

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/ms/status", get(status))
        .route("/api/ms/device", get(device).post(start_device))
        .route("/api/ms/logout", post(logout))
        .route("/api/chats", get(async |State(app): State<App>| Ok::<_, Error>(Json(app.ms.chats().await?))))
        .route("/api/chats/{conv}/messages", get(messages).post(send))
        .route("/api/chats/{conv}/read", post(mark_read))
        .route("/api/media", get(media))
        .route("/api/teams", get(async |State(app): State<App>| Ok::<_, Error>(Json(app.ms.teams().await?))))
        .route("/api/teams/{team}/channels/{channel}/files", get(channel_files))
        .route("/api/drives/{drive}/items/{item}/children", get(folder))
        .route("/api/drives/{drive}/items/{item}/view", get(view))
        .route(
            "/api/assignments",
            get(async |State(app): State<App>| Ok::<_, Error>(Json(app.ms.assignments().await?))),
        )
        .route("/api/assignments/{class}/{id}", get(assignment))
        .route("/api/assignments/{class}/{id}/files", post(upload))
        .route("/api/assignments/{class}/{id}/files/{resource}", delete(remove_file))
        .route("/api/assignments/{class}/{id}/turn-in", post(turn_in))
        .route("/api/assignments/{class}/{id}/undo-turn-in", post(undo_turn_in))
        .route("/api/files/open", get(open_file))
}

fn ids(ids: &[&str]) -> Result<()> {
    if ids.iter().all(|i| DRIVE_ID.is_match(i)) { Ok(()) } else { Err(Error::bad_id()) }
}

/// `Content-Disposition` with the name RFC 5987-encoded.
pub fn disposition(inline: bool, name: &str) -> HeaderValue {
    let kind = if inline { "inline" } else { "attachment" };
    let value = format!("{kind}; filename*=UTF-8''{}", utf8_percent_encode(name, NON_ALPHANUMERIC));
    HeaderValue::try_from(value).expect("percent-encoded header value")
}

async fn status(State(app): State<App>) -> Result<Json<Value>> {
    if !app.ms.connected() {
        return Ok(Json(json!({"connected": false, "device": app.ms.device()})));
    }
    Ok(Json(json!({"connected": true, "me": app.ms.me().await?})))
}

async fn device(State(app): State<App>) -> Json<Value> {
    Json(app.ms.device().map_or_else(|| json!({"state": "none"}), |d| json!(d)))
}

async fn start_device(State(app): State<App>) -> Result<Json<super::Device>> {
    Ok(Json(app.ms.start_device_login().await?))
}

async fn logout(State(app): State<App>) -> Result<StatusCode> {
    app.ms.logout()?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct Cursor {
    cursor: Option<String>,
}

async fn messages(
    State(app): State<App>,
    Path(conv): Path<String>,
    Query(q): Query<Cursor>,
) -> Result<Json<chats::Page>> {
    Ok(Json(app.ms.messages(&conv, q.cursor.as_deref()).await?))
}

#[derive(Deserialize)]
struct Text {
    #[serde(default)]
    text: String,
}

async fn send(
    State(app): State<App>,
    Path(conv): Path<String>,
    Payload(p): Payload<Text>,
) -> Result<Json<chats::Sent>> {
    let text = p.text.trim();
    if text.is_empty() || text.chars().count() > 28000 {
        return Err(Error::bad("bad_text", "Empty or too long"));
    }
    Ok(Json(app.ms.send(&conv, text).await?))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Read {
    #[serde(default)]
    message_id: Value,
}

async fn mark_read(State(app): State<App>, Path(conv): Path<String>, Payload(p): Payload<Read>) -> Result<StatusCode> {
    let id = super::show(&p.message_id);
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Error::bad("bad_id", "messageId"));
    }
    app.ms.mark_read(&conv, &id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct UrlQuery {
    url: String,
}

async fn media(State(app): State<App>, Query(q): Query<UrlQuery>) -> Result<Response> {
    if !chats::media_allowed(&q.url) {
        return Err(Error::bad("bad_url", "Not a Teams media URL"));
    }
    let (res, ctype) = app.ms.media(&q.url).await?;
    let headers = [
        (header::CONTENT_TYPE, ctype),
        (header::CACHE_CONTROL, "private, max-age=86400".to_owned()),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_owned()),
    ];
    Ok((headers, Body::from_stream(res.bytes_stream())).into_response())
}

async fn channel_files(
    State(app): State<App>,
    Path((team, channel)): Path<(String, String)>,
) -> Result<Json<super::teams::ChannelFolder>> {
    Ok(Json(app.ms.channel_folder(&team, &channel).await?))
}

async fn folder(
    State(app): State<App>,
    Path((drive, item)): Path<(String, String)>,
) -> Result<Json<super::teams::Folder>> {
    ids(&[&drive, &item])?;
    Ok(Json(app.ms.folder(&drive, &item).await?))
}

#[derive(Deserialize)]
struct Download {
    #[serde(default)]
    download: bool,
}

async fn view(
    State(app): State<App>,
    Path((drive, item)): Path<(String, String)>,
    Query(q): Query<Download>,
) -> Result<Response> {
    ids(&[&drive, &item])?;
    let d = app.ms.download(&drive, &item).await?;
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::try_from(d.mime).unwrap_or(HeaderValue::from_static("application/octet-stream")),
    );
    headers.insert(header::CONTENT_DISPOSITION, disposition(d.inline && !q.download, &d.name));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, max-age=300"));
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    if let Some(len) = d.body.content_length() {
        headers.insert(header::CONTENT_LENGTH, len.into());
    }
    Ok((headers, Body::from_stream(d.body.bytes_stream())).into_response())
}

async fn assignment(
    State(app): State<App>,
    Path((class, id)): Path<(String, String)>,
) -> Result<Json<super::assignments::Detail>> {
    Ok(Json(app.ms.assignment(&class, &id).await?))
}

#[derive(Deserialize)]
struct Name {
    name: String,
}

async fn upload(
    State(app): State<App>,
    Path((class, id)): Path<(String, String)>,
    Query(q): Query<Name>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<super::assignments::Resource>> {
    let size = headers.get(header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()?.parse::<u64>().ok()).unwrap_or(0);
    let name: String = q.name.trim().replace(['/', '\\'], "_").chars().take(200).collect();
    if name.is_empty() || !(1..=MAX_UPLOAD).contains(&size) {
        return Err(Error::bad("bad_file", "Empty, too big or no name"));
    }
    Ok(Json(app.ms.upload(&class, &id, &name, size, body.into_data_stream()).await?))
}

async fn remove_file(
    State(app): State<App>,
    Path((class, id, resource)): Path<(String, String, String)>,
) -> Result<StatusCode> {
    app.ms.remove_file(&class, &id, &resource).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn turn_in(State(app): State<App>, Path((class, id)): Path<(String, String)>) -> Result<StatusCode> {
    app.ms.turn_in(&class, &id, false).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn undo_turn_in(State(app): State<App>, Path((class, id)): Path<(String, String)>) -> Result<StatusCode> {
    app.ms.turn_in(&class, &id, true).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Assignment files are Graph drive item URLs; the browser goes to their SharePoint page.
async fn open_file(State(app): State<App>, Query(q): Query<UrlQuery>) -> Result<Response> {
    let (drive, item) = app.ms.drive_item(&q.url).ok_or_else(|| Error::bad("bad_url", "Not a drive item"))?;
    let target = app.ms.web_url(&drive, &item).await?;
    Ok((StatusCode::FOUND, [(header::LOCATION, target.to_string())]).into_response())
}
