//! HTTP routes of the Microsoft part (AI-written); shapes in docs/API.md.

use axum::{
    Json,
    body::Body,
    extract::{FromRequestParts, State},
    http::{HeaderMap, StatusCode, header, request::Parts},
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::{router::OpenApiRouter, routes};

use std::sync::Arc;

use super::{
    Microsoft,
    assignments::{Detail, Resource},
    chats::{self, Chat},
    mail::{self, Mail, Thread},
    people::{self, Person},
    teams::{ChannelFolder, Team},
};
use crate::{
    App,
    db::UserId,
    error::{Error, Result},
    extract::{Json as Payload, Path, Query},
    file,
    uploads::{Uploads, file_name},
};

/// The largest file the own work takes through the server.
const MAX_UPLOAD: u64 = 250 * 1024 * 1024;

const MAIL_CACHE: &str = "private, max-age=86400";

/// The signed-in user's Microsoft account.
pub struct Ms(pub Arc<Microsoft>);

impl FromRequestParts<App> for Ms {
    type Rejection = Error;

    async fn from_request_parts(parts: &mut Parts, app: &App) -> Result<Self> {
        let user = UserId::from_request_parts(parts, app).await?;
        Ok(Self(app.ms.get(user).await?))
    }
}

pub fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(me))
        .routes(routes!(chats, open_chat))
        .routes(routes!(people))
        .routes(routes!(messages, send))
        .routes(routes!(edit, delete_message))
        .routes(routes!(mark_read))
        .routes(routes!(media))
        .routes(routes!(teams))
        .routes(routes!(channel_files))
        .routes(routes!(assignment))
        .routes(routes!(upload))
        .routes(routes!(remove_file))
        .routes(routes!(turn_in))
        .routes(routes!(undo_turn_in))
        .routes(routes!(mails))
        .routes(routes!(unread))
        // Attachments come base64-encoded in the JSON body.
        .routes(routes!(compose))
        .routes(routes!(mail, change_mail))
        .routes(routes!(thread))
        .routes(routes!(mail_attachment))
        .routes(routes!(signed_part))
}

fn mail_ids(ids: &[&str]) -> Result<()> {
    if ids.iter().all(|i| mail::ID.is_match(i)) { Ok(()) } else { Err(Error::bad_id()) }
}

#[utoipa::path(get, path = "/api/v1/microsoft/me", responses((status = 200, body = chats::Me)))]
async fn me(Ms(ms): Ms) -> Result<Json<chats::Me>> {
    Ok(Json(ms.me().await?))
}

#[utoipa::path(get, path = "/api/v1/microsoft/chats", responses((status = 200, body = Vec<Chat>)))]
async fn chats(Ms(ms): Ms) -> Result<Json<Vec<Chat>>> {
    Ok(Json(ms.chats().await?))
}

#[utoipa::path(get, path = "/api/v1/microsoft/teams", responses((status = 200, body = Vec<Team>)))]
async fn teams(Ms(ms): Ms) -> Result<Json<Vec<Team>>> {
    Ok(Json(ms.teams().await?))
}

#[derive(Serialize, ToSchema)]
#[schema(as = microsoft::Unread)]
struct Unread {
    count: u64,
}

/// Unread mails in the inbox.
#[utoipa::path(get, path = "/api/v1/microsoft/mail/unread", responses((status = 200, body = Unread)))]
async fn unread(Ms(ms): Ms) -> Result<Json<Unread>> {
    Ok(Json(Unread { count: ms.unread_mails().await? }))
}

/// One mail with its files; opening it marks it read.
#[utoipa::path(
    get,
    path = "/api/v1/microsoft/mail/{mid}",
    params(("mid" = String, Path)),
    responses((status = 200, body = Mail))
)]
async fn mail(Ms(ms): Ms, Path(mid): Path<String>) -> Result<Json<Mail>> {
    mail_ids(&[&mid])?;
    Ok(Json(ms.mail(&mid).await?))
}

#[derive(Deserialize, ToSchema)]
#[schema(as = microsoft::MailChange)]
struct MailChange {
    read: Option<bool>,
    /// inbox, archive or deleted; deleted mails stay in Outlook's deleted items.
    folder: Option<String>,
}

/// Marks a mail read or unread, or moves it.
#[utoipa::path(
    patch,
    path = "/api/v1/microsoft/mail/{mid}",
    params(("mid" = String, Path)),
    request_body = MailChange,
    responses((status = 204, description = "Changed"))
)]
async fn change_mail(Ms(ms): Ms, Path(mid): Path<String>, Payload(p): Payload<MailChange>) -> Result<StatusCode> {
    mail_ids(&[&mid])?;
    if let Some(read) = p.read {
        ms.set_read(&mid, read).await?;
    }
    match p.folder.as_deref() {
        None => {}
        Some(to @ ("inbox" | "archive" | "deleted")) => ms.move_mail(&mid, to).await?,
        Some(_) => return Err(Error::bad("folder is inbox, archive or deleted")),
    }
    Ok(StatusCode::NO_CONTENT)
}

/// The mail's conversation, oldest first.
#[utoipa::path(
    get,
    path = "/api/v1/microsoft/mail/{mid}/thread",
    params(("mid" = String, Path)),
    responses((status = 200, body = Thread))
)]
async fn thread(Ms(ms): Ms, Path(mid): Path<String>) -> Result<Json<Thread>> {
    mail_ids(&[&mid])?;
    Ok(Json(ms.thread(&mid).await?))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct Cursor {
    /// The `cursor` of the previous page.
    cursor: Option<String>,
}

/// The newest messages, or older ones with the cursor.
#[utoipa::path(
    get,
    path = "/api/v1/microsoft/chats/{conv}/messages",
    params(("conv" = String, Path), Cursor),
    responses((status = 200, body = chats::Page))
)]
async fn messages(Ms(ms): Ms, Path(conv): Path<String>, Query(q): Query<Cursor>) -> Result<Json<chats::Page>> {
    Ok(Json(ms.messages(&conv, q.cursor.as_deref()).await?))
}

#[derive(Deserialize, ToSchema)]
#[schema(as = microsoft::Text)]
struct Text {
    #[serde(default)]
    text: String,
}

#[utoipa::path(
    post,
    path = "/api/v1/microsoft/chats/{conv}/messages",
    params(("conv" = String, Path)),
    request_body = Text,
    responses((status = 200, body = chats::Sent))
)]
async fn send(Ms(ms): Ms, Path(conv): Path<String>, Payload(p): Payload<Text>) -> Result<Json<chats::Sent>> {
    Ok(Json(ms.send(&conv, &p.text).await?))
}

/// Edits an own message.
#[utoipa::path(
    put,
    path = "/api/v1/microsoft/chats/{conv}/messages/{id}",
    params(("conv" = String, Path), ("id" = String, Path)),
    request_body = Text,
    responses((status = 204, description = "Edited"))
)]
async fn edit(Ms(ms): Ms, Path((conv, id)): Path<(String, String)>, Payload(p): Payload<Text>) -> Result<StatusCode> {
    ms.edit(&conv, &id, &p.text).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Deletes an own message.
#[utoipa::path(
    delete,
    path = "/api/v1/microsoft/chats/{conv}/messages/{id}",
    params(("conv" = String, Path), ("id" = String, Path)),
    responses((status = 204, description = "Deleted"))
)]
async fn delete_message(Ms(ms): Ms, Path((conv, id)): Path<(String, String)>) -> Result<StatusCode> {
    ms.delete(&conv, &id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = microsoft::Read)]
struct Read {
    /// The newest message seen.
    message_id: String,
}

#[utoipa::path(
    post,
    path = "/api/v1/microsoft/chats/{conv}/read",
    params(("conv" = String, Path)),
    request_body = Read,
    responses((status = 204, description = "Marked read"))
)]
async fn mark_read(Ms(ms): Ms, Path(conv): Path<String>, Payload(p): Payload<Read>) -> Result<StatusCode> {
    ms.mark_read(&conv, &p.message_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct UrlQuery {
    /// An image URL of a Teams message.
    url: String,
}

/// An image of a Teams message, fetched with the user's login.
#[utoipa::path(
    get,
    path = "/api/v1/microsoft/media",
    params(UrlQuery),
    responses((status = 200, description = "The image", content_type = "image/*"))
)]
async fn media(Ms(ms): Ms, Query(q): Query<UrlQuery>) -> Result<Response> {
    if !chats::media_allowed(&q.url) {
        return Err(Error::bad("Not a Teams media URL"));
    }
    let (res, ctype) = ms.media(&q.url).await?;
    let headers = [
        (header::CONTENT_TYPE, ctype),
        (header::CACHE_CONTROL, "private, max-age=86400".to_owned()),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_owned()),
        (header::CONTENT_SECURITY_POLICY, file::CSP.to_owned()),
    ];
    Ok((headers, Body::from_stream(res.bytes_stream())).into_response())
}

/// The channel's files folder.
#[utoipa::path(
    get,
    path = "/api/v1/microsoft/teams/{team}/channels/{channel}/files",
    params(("team" = String, Path), ("channel" = String, Path)),
    responses((status = 200, body = ChannelFolder))
)]
async fn channel_files(Ms(ms): Ms, Path((team, channel)): Path<(String, String)>) -> Result<Json<ChannelFolder>> {
    Ok(Json(ms.channel_folder(&team, &channel).await?))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct Download {
    /// As a download even when the browser could show it.
    #[serde(default)]
    download: bool,
}

#[utoipa::path(
    get,
    path = "/api/v1/microsoft/assignments/{class}/{id}",
    params(("class" = String, Path), ("id" = String, Path)),
    responses((status = 200, body = Detail))
)]
async fn assignment(Ms(ms): Ms, Path((class, id)): Path<(String, String)>) -> Result<Json<Detail>> {
    Ok(Json(ms.assignment(&class, &id).await?))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct Name {
    name: String,
}

/// Adds the raw body as a file to My work; it needs a Content-Length.
#[utoipa::path(
    post,
    path = "/api/v1/microsoft/assignments/{class}/{id}/files",
    params(("class" = String, Path), ("id" = String, Path), Name),
    request_body(content = Vec<u8>, content_type = "application/octet-stream"),
    responses((status = 200, body = Resource))
)]
async fn upload(
    Ms(ms): Ms,
    Path((class, id)): Path<(String, String)>,
    Query(q): Query<Name>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<Resource>> {
    let size = headers.get(header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()?.parse::<u64>().ok()).unwrap_or(0);
    let name = file_name(&q.name)?;
    if !(1..=MAX_UPLOAD).contains(&size) {
        return Err(Error::bad("Empty or too big"));
    }
    Ok(Json(ms.upload(&class, &id, &name, size, body.into_data_stream()).await?))
}

/// Removes a file from My work.
#[utoipa::path(
    delete,
    path = "/api/v1/microsoft/assignments/{class}/{id}/files/{resource}",
    params(("class" = String, Path), ("id" = String, Path), ("resource" = String, Path)),
    responses((status = 204, description = "Removed"))
)]
async fn remove_file(Ms(ms): Ms, Path((class, id, resource)): Path<(String, String, String)>) -> Result<StatusCode> {
    ms.remove_file(&class, &id, &resource).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    post,
    path = "/api/v1/microsoft/assignments/{class}/{id}/turn-in",
    params(("class" = String, Path), ("id" = String, Path)),
    responses((status = 204, description = "Turned in"))
)]
async fn turn_in(Ms(ms): Ms, Path((class, id)): Path<(String, String)>) -> Result<StatusCode> {
    ms.turn_in(&class, &id, false).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    post,
    path = "/api/v1/microsoft/assignments/{class}/{id}/undo-turn-in",
    params(("class" = String, Path), ("id" = String, Path)),
    responses((status = 204, description = "Taken back"))
)]
async fn undo_turn_in(Ms(ms): Ms, Path((class, id)): Path<(String, String)>) -> Result<StatusCode> {
    ms.turn_in(&class, &id, true).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct MailQuery {
    /// inbox (the default), sent, archive or deleted.
    #[serde(default)]
    folder: String,
    cursor: Option<String>,
    #[serde(default)]
    unread: bool,
    /// A search over the folder.
    #[serde(default)]
    q: String,
}

#[utoipa::path(get, path = "/api/v1/microsoft/mail", params(MailQuery), responses((status = 200, body = mail::Page)))]
async fn mails(Ms(ms): Ms, Query(q): Query<MailQuery>) -> Result<Json<mail::Page>> {
    Ok(Json(ms.mails(&q.folder, q.cursor.as_deref(), q.unread, q.q.trim(), 50).await?))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct Search {
    q: String,
}

/// People matching `q`, best first; none for less than two characters.
#[utoipa::path(get, path = "/api/v1/microsoft/people", params(Search), responses((status = 200, body = Vec<Person>)))]
async fn people(Ms(ms): Ms, Query(q): Query<Search>) -> Result<Json<Vec<people::Person>>> {
    Ok(Json(ms.people(&q.q).await?))
}

#[derive(Deserialize, ToSchema)]
#[schema(as = microsoft::NewChat)]
struct NewChat {
    /// Person ids.
    members: Vec<String>,
}

#[derive(Serialize, ToSchema)]
#[schema(as = microsoft::Opened)]
struct Opened {
    id: String,
}

/// The one-to-one chat with one person, else a new group chat.
#[utoipa::path(post, path = "/api/v1/microsoft/chats", request_body = NewChat, responses((status = 200, body = Opened)))]
async fn open_chat(Ms(ms): Ms, Payload(c): Payload<NewChat>) -> Result<Json<Opened>> {
    Ok(Json(Opened { id: ms.open_chat(&c.members).await? }))
}

/// `id` is the mail replied to or forwarded.
#[derive(Deserialize, ToSchema)]
#[schema(as = microsoft::Compose)]
struct Compose {
    #[serde(default)]
    mode: mail::Mode,
    id: Option<String>,
    #[serde(default)]
    to: Vec<String>,
    #[serde(default)]
    cc: Vec<String>,
    #[serde(default)]
    subject: String,
    #[serde(default)]
    html: String,
    /// Ids from `POST /api/v1/uploads`; they are gone once the mail is sent.
    #[serde(default)]
    files: Vec<String>,
}

/// Sends a new mail, reply or forward.
#[utoipa::path(
    post,
    path = "/api/v1/microsoft/mail/compose",
    request_body = Compose,
    responses((status = 204, description = "Sent"))
)]
async fn compose(State(app): State<App>, user: UserId, Ms(ms): Ms, Payload(p): Payload<Compose>) -> Result<StatusCode> {
    if let Some(id) = &p.id {
        mail_ids(&[id])?;
    }
    let html = p.html.trim().to_owned();
    if p.to.is_empty() || (html.is_empty() && p.files.is_empty() && p.mode != mail::Mode::Forward) {
        return Err(Error::bad("Recipient and text needed"));
    }

    let files = app.uploads.take(user, &p.files).await?;
    let subject: String = p.subject.chars().take(300).collect();
    ms.compose(mail::Draft { mode: p.mode, id: p.id, to: p.to, cc: p.cc, subject, html, files: &files }).await?;
    Uploads::remove(&files).await;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    get,
    path = "/api/v1/microsoft/mail/{mid}/attachments/{aid}",
    params(("mid" = String, Path), ("aid" = String, Path), Download),
    responses((status = 200, description = "The file", content_type = "application/octet-stream"))
)]
async fn mail_attachment(
    Ms(ms): Ms,
    Path((mid, aid)): Path<(String, String)>,
    Query(q): Query<Download>,
) -> Result<Response> {
    mail_ids(&[&mid, &aid])?;
    let (res, ctype, name) = ms.mail_attachment(&mid, &aid).await?;
    let len = res.content_length();
    let inline = !q.download && from_anyone_shown(&ctype);
    Ok(file::response(&ctype, &name, inline, len, MAIL_CACHE, Body::from_stream(res.bytes_stream())))
}

/// A file from inside an S/MIME signed mail.
#[utoipa::path(
    get,
    path = "/api/v1/microsoft/mail/{mid}/attachments/{aid}/parts/{n}",
    params(("mid" = String, Path), ("aid" = String, Path), ("n" = usize, Path), Download),
    responses((status = 200, description = "The file", content_type = "application/octet-stream"))
)]
async fn signed_part(
    Ms(ms): Ms,
    Path((mid, aid, n)): Path<(String, String, usize)>,
    Query(q): Query<Download>,
) -> Result<Response> {
    mail_ids(&[&mid, &aid])?;
    let parts = ms.signed_parts(&mid, &aid).await?;
    let p = parts.get(n).ok_or_else(|| Error::not_found("No such part"))?;
    let name = if p.name.is_empty() { "file" } else { &p.name };
    let len = Some(p.data.len() as u64);
    let inline = !q.download && from_anyone_shown(&p.kind);
    Ok(file::response(&p.kind, name, inline, len, MAIL_CACHE, Body::from(p.data.clone())))
}

/// Anyone can mail a file. A PDF opens in the browser's viewer on this origin, without the sandbox the other types
/// get, so a mailed one downloads instead.
fn from_anyone_shown(mime: &str) -> bool {
    file::essence(mime) != "application/pdf"
}
