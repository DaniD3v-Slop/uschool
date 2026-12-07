//! School Outlook mail through Graph with the same login: the Teams client's token carries Mail.ReadWrite and
//! Mail.Send (AI-written).

use std::{
    sync::{Arc, LazyLock},
    time::Duration,
};

use base64::{Engine, prelude::BASE64_STANDARD};
use bytes::Bytes;
use futures_util::{StreamExt, TryStreamExt, stream};
use mail_parser::{MessageParser, PartKind};
use percent_encoding::utf8_percent_encode;
use regex::Regex;
use reqwest::{Method, Response, header};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::AsyncReadExt;
use url::Url;
use utoipa::ToSchema;

use super::{COMPONENT, Capped, Microsoft, chats::escape, check, show, text};
use crate::{
    cache,
    db::UserId,
    error::{Error, Result, Service, truncate},
    uploads::Taken,
};

/// All attachments of one mail together; Outlook's limit for school accounts is about this.
pub const MAX_FILES: usize = 25 << 20;
/// The largest signed mail read into memory; its parts are cached up to 64 MB.
const MAX_SIGNED: usize = 48 << 20;
/// Larger attachments go through an upload session.
const SMALL: u64 = 3 << 20;
/// Upload session chunks have to be multiples of 320 KiB.
const CHUNK: usize = 12 * 320 * 1024;
const LIST_FIELDS: &str =
    "id,subject,from,toRecipients,receivedDateTime,sentDateTime,isRead,bodyPreview,hasAttachments,flag";
const ATTACHMENT_FIELDS: &str = "$select=id,name,size,contentType,isInline,microsoft.graph.fileAttachment/contentId";

pub static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9=_\-+/]{10,300}$").expect("static regex"));
static ADDRESS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[^@\s<>]+@[^@\s<>]+\.[^@\s<>]+$").expect("static regex"));
static BODY_TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<body[^>]*>").expect("static regex"));
/// A quote or backslash in the search phrase is a Graph syntax error.
static QUOTES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"["\\]+"#).expect("static regex"));

/// Files inside S/MIME signed mails of every user, kept 10 minutes and 64 MiB at most: the browser fetches each part
/// right after opening the mail. Each read holds a whole mail in memory, so only two run at once, for all users.
#[derive(Clone)]
pub struct SignedCache {
    parts: moka::future::Cache<(UserId, String, String), Arc<Vec<Part>>>,
    reads: Arc<tokio::sync::Semaphore>,
}

pub fn signed_cache() -> SignedCache {
    SignedCache {
        parts: moka::future::Cache::builder()
            .max_capacity(64 << 20)
            .weigher(|_, parts: &Arc<Vec<Part>>| {
                u32::try_from(parts.iter().map(|p| p.data.len() + 100).sum::<usize>()).unwrap_or(u32::MAX)
            })
            .time_to_live(Duration::from_secs(600))
            .build(),
        reads: Arc::new(tokio::sync::Semaphore::new(2)),
    }
}

#[derive(Serialize, Deserialize, ToSchema)]
#[schema(as = microsoft::Address)]
pub struct Address {
    pub name: String,
    pub address: String,
}

#[derive(Serialize, Deserialize, ToSchema)]
#[schema(as = microsoft::MailSummary)]
pub struct Summary {
    pub id: String,
    pub subject: String,
    pub from: Address,
    pub to: Vec<Address>,
    pub time: Option<String>,
    pub read: bool,
    pub preview: String,
    pub attachments: bool,
    pub flagged: bool,
}

#[derive(Serialize, ToSchema)]
#[schema(as = microsoft::Mail)]
pub struct Mail {
    #[serde(flatten)]
    pub summary: Summary,
    pub cc: Vec<Address>,
    pub html: String,
    pub files: Vec<File>,
}

#[derive(Serialize, ToSchema)]
#[schema(as = microsoft::MailFile)]
pub struct File {
    pub id: String,
    pub name: String,
    pub size: Option<u64>,
    #[serde(rename = "type")]
    pub kind: String,
    pub url: String,
}

#[derive(Serialize, Deserialize, ToSchema)]
#[schema(as = microsoft::Mails)]
pub struct Page {
    pub messages: Vec<Summary>,
    pub cursor: Option<String>,
}

#[derive(Serialize, ToSchema)]
#[schema(as = microsoft::Thread)]
pub struct Thread {
    pub subject: String,
    pub messages: Vec<Mail>,
}

/// A leaf part of a signed mail.
pub struct Part {
    pub name: String,
    pub kind: String,
    cid: String,
    pub data: Bytes,
}

/// A mail to send; `id` is the mail a reply or forward answers.
pub struct Draft<'a> {
    pub mode: Mode,
    pub id: Option<String>,
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub subject: String,
    pub html: String,
    pub files: &'a [Taken],
}

#[derive(Deserialize, Default, Clone, Copy, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = microsoft::Mode)]
pub enum Mode {
    #[default]
    New,
    Reply,
    ReplyAll,
    Forward,
}

impl Mode {
    /// The Graph action that makes the draft, with the quote Outlook adds.
    fn action(self) -> Option<&'static str> {
        match self {
            Self::New => None,
            Self::Reply => Some("createReply"),
            Self::ReplyAll => Some("createReplyAll"),
            Self::Forward => Some("createForward"),
        }
    }
}

fn folder(name: &str) -> &'static str {
    match name {
        "sent" => "sentitems",
        "archive" => "archive",
        "deleted" => "deleteditems",
        _ => "inbox",
    }
}

fn enc(s: &str) -> String {
    utf8_percent_encode(s, COMPONENT).to_string()
}

fn address(r: &Value) -> Address {
    let e = &r["emailAddress"];
    let address = text(&e["address"]).unwrap_or("");
    Address { name: text(&e["name"]).unwrap_or(address).to_owned(), address: address.to_owned() }
}

fn addresses(list: &Value) -> Vec<Address> {
    list.as_array().map_or_else(Vec::new, |l| l.iter().map(address).collect())
}

fn time(m: &Value) -> Option<&str> {
    text(&m["receivedDateTime"]).or_else(|| text(&m["sentDateTime"]))
}

fn summary(m: &Value) -> Summary {
    Summary {
        id: show(&m["id"]),
        subject: show(&m["subject"]),
        from: address(&m["from"]),
        to: addresses(&m["toRecipients"]),
        time: time(m).map(str::to_owned),
        read: m["isRead"] == true,
        preview: truncate(show(&m["bodyPreview"]), 200),
        attachments: m["hasAttachments"] == true,
        flagged: m["flag"]["flagStatus"] == "flagged",
    }
}

/// Plain text as HTML paragraphs.
pub fn paragraphs(text: &str) -> String {
    text.split('\n')
        .map(|line| if line.is_empty() { "<p>&nbsp;</p>".to_owned() } else { format!("<p>{}</p>", escape(line)) })
        .collect()
}

/// The own text in front of the quote Outlook put into a reply or forward draft.
fn prepend(own: &str, draft: &str) -> String {
    match BODY_TAG.find(draft) {
        Some(tag) => format!("{}{own}{}", &draft[..tag.end()], &draft[tag.end()..]),
        None => format!("{own}{draft}"),
    }
}

fn recipients(addrs: &[String]) -> Result<Vec<Value>> {
    addrs
        .iter()
        .map(|a| {
            let a = a.trim();
            if !ADDRESS.is_match(a) {
                return Err(Error::bad(format!("Bad address: {a}")));
            }
            Ok(json!({"emailAddress": {"address": a}}))
        })
        .collect()
}

/// The leaf parts of a signed MIME message, without the signature and the body Graph already gave.
fn signed_leaves(data: &[u8]) -> Option<Vec<Part>> {
    let message = MessageParser::default().parse(data)?;
    let parts = message.parts().filter_map(|p| {
        if matches!(p.kind(), PartKind::Multipart | PartKind::Message(_)) {
            return None;
        }

        let kind = p
            .content_type()
            .map_or_else(
                || "text/plain".to_owned(),
                |c| c.subtype().map_or_else(|| c.ctype().to_owned(), |s| format!("{}/{s}", c.ctype())),
            )
            .to_ascii_lowercase();
        let name = p.attachment_name().unwrap_or_default().to_owned();
        if kind.contains("pkcs7-signature") || (matches!(kind.as_str(), "text/plain" | "text/html") && name.is_empty())
        {
            return None;
        }

        let cid = p.content_id().unwrap_or_default().trim().to_owned();
        Some(Part { name, kind, cid, data: Bytes::copy_from_slice(&p.decoded()) })
    });
    Some(parts.collect())
}

impl Microsoft {
    /// A Graph mail call; bodies come as HTML.
    async fn outlook(
        &self,
        method: Method,
        segments: &[&str],
        query: Option<&str>,
        body: Option<&Value>,
    ) -> Result<Response> {
        let req = self
            .bearer(method, self.graph_url(segments, query))
            .await?
            .header("Prefer", r#"outlook.body-content-type="html""#);
        let req = match body {
            Some(body) => req.json(body),
            None => req.header(header::CONTENT_LENGTH, 0),
        };
        check(req.send().await?).await
    }

    async fn outlook_json(&self, segments: &[&str], query: &str) -> Result<Value> {
        self.outlook(Method::GET, segments, Some(query), None).await?.json_capped().await
    }

    /// One page of `top` mails; the cursor keeps the page size. The first page of a folder comes from the cache.
    pub async fn mails(
        &self,
        folder_name: &str,
        cursor: Option<&str>,
        unread: bool,
        search: &str,
        top: u32,
    ) -> Result<Page> {
        if cursor.is_some() || !search.trim().is_empty() {
            return self.fetch_mails(folder_name, cursor, unread, search, top).await;
        }
        let (this, folder) = (self.arc(), folder_name.to_owned());
        let key = format!("{folder}:{unread}:{top}");
        let fetch = async move { this.fetch_mails(&folder, None, unread, "", top).await };
        self.cache.get(self.user, &cache::MAIL, &key, fetch).await
    }

    async fn fetch_mails(
        &self,
        folder_name: &str,
        cursor: Option<&str>,
        unread: bool,
        search: &str,
        top: u32,
    ) -> Result<Page> {
        let url = match cursor {
            Some(cursor) => {
                let own = format!("{}me/", self.up.graph);
                Url::parse(cursor)
                    .ok()
                    .filter(|u| u.as_str().starts_with(&own))
                    .ok_or_else(|| Error::bad("Bad cursor"))?
            }
            None => {
                let mut query = format!("$top={}&$select={LIST_FIELDS}", top.clamp(1, 100));
                let search = QUOTES.replace_all(&truncate(search.to_owned(), 100), " ").trim().to_owned();
                if !search.is_empty() {
                    // $search can't be combined with $orderby.
                    query += &format!("&$search={}", enc(&format!("\"{search}\"")));
                } else {
                    query += "&$orderby=receivedDateTime%20desc";
                    if unread {
                        query += "&$filter=isRead%20eq%20false";
                    }
                }
                self.graph_url(&["me", "mailFolders", folder(folder_name), "messages"], Some(&query))
            }
        };
        let d: Value = self.graph(url).await?;
        Ok(Page {
            messages: d["value"].as_array().map_or_else(Vec::new, |l| l.iter().map(summary).collect()),
            cursor: text(&d["@odata.nextLink"]).map(str::to_owned),
        })
    }

    pub async fn unread_mails(&self) -> Result<u64> {
        let d: Value =
            self.graph(self.graph_url(&["me", "mailFolders", "inbox"], Some("$select=unreadItemCount"))).await?;
        Ok(d["unreadItemCount"].as_u64().unwrap_or(0))
    }

    /// Graph hands a whole S/MIME signed mail over as one attachment (smime.p7m, multipart/signed): its inline images
    /// and real attachments are only in there.
    pub async fn signed_parts(&self, mid: &str, aid: &str) -> Result<Arc<Vec<Part>>> {
        let key = (self.user, mid.to_owned(), aid.to_owned());
        // The mail's images and files are asked for together: the first read fills the cache, the others wait for it.
        let read = async {
            let _read = self.signed.reads.acquire().await.expect("never closed");
            let res =
                self.outlook(Method::GET, &["me", "messages", mid, "attachments", aid, "$value"], None, None).await?;
            let data = super::capped(res, MAX_SIGNED, "Signed mail").await?;
            let parts = tokio::task::spawn_blocking(move || signed_leaves(&data))
                .await
                .map_err(|e| Error::Internal(std::io::Error::other(e)))?
                .ok_or_else(|| Error::upstream(Service::Microsoft, 502, "Unreadable signed mail"))?;
            Ok(Arc::new(parts))
        };
        // Those that waited for a failed read get its message.
        self.signed.parts.try_get_with(key, read).await.map_err(|e: Arc<Error>| {
            Arc::try_unwrap(e).unwrap_or_else(|e| Error::upstream(Service::Microsoft, 502, e.to_string()))
        })
    }

    /// Summary plus cc, HTML and files of a Graph message read with its body; inline images point at the own routes.
    async fn with_files(&self, m: Value) -> Result<Mail> {
        let mid = show(&m["id"]);
        let mut body = show(&m["body"]["content"]);
        if m["body"]["contentType"] == "text" {
            body = paragraphs(&body);
        }

        let atts = if m["hasAttachments"] == true || body.contains("cid:") {
            let d = self.outlook_json(&["me", "messages", &mid, "attachments"], ATTACHMENT_FIELDS).await?;
            d["value"].as_array().cloned().unwrap_or_default()
        } else {
            Vec::new()
        };

        let base = format!("/api/v1/microsoft/mail/{}/attachments/", enc(&mid));
        let mut files = Vec::new();
        for a in &atts {
            let aid = show(&a["id"]);
            let url = format!("{base}{}", enc(&aid));
            if let Some(cid) = text(&a["contentId"]) {
                body = body.replace(&format!("cid:{cid}"), &url);
            }

            // An unreadable signed mail stays a plain attachment.
            if show(&a["contentType"]).starts_with("multipart/signed")
                && let Ok(parts) = self.signed_parts(&mid, &aid).await
            {
                for (n, p) in parts.iter().enumerate() {
                    let part_url = format!("{url}/parts/{n}");
                    let cid = format!("cid:{}", p.cid);
                    if !p.cid.is_empty() && body.contains(&cid) {
                        body = body.replace(&cid, &part_url);
                    } else {
                        let name = if p.name.is_empty() { "file".to_owned() } else { p.name.clone() };
                        let id = format!("{aid}/parts/{n}");
                        files.push(File {
                            id,
                            name,
                            size: Some(p.data.len() as u64),
                            kind: p.kind.clone(),
                            url: part_url,
                        });
                    }
                }
                continue;
            }

            if a["isInline"] != true {
                let (name, kind) = (show(&a["name"]), show(&a["contentType"]));
                files.push(File { id: aid, name, size: a["size"].as_u64(), kind, url });
            }
        }

        if m["isRead"] != true {
            self.outlook(Method::PATCH, &["me", "messages", &mid], None, Some(&json!({"isRead": true}))).await?;
            self.cache.forget(self.user, "microsoft:mail").await?;
        }

        Ok(Mail { summary: summary(&m), cc: addresses(&m["ccRecipients"]), html: body, files })
    }

    /// Marks a mail read or unread.
    pub async fn set_read(&self, mid: &str, read: bool) -> Result<()> {
        self.outlook(Method::PATCH, &["me", "messages", mid], None, Some(&json!({"isRead": read}))).await?;
        self.cache.forget(self.user, "microsoft:mail").await
    }

    /// Moves a mail to the inbox, the archive or deleted items, where Outlook keeps it until the bin is emptied.
    pub async fn move_mail(&self, mid: &str, to: &str) -> Result<()> {
        let to = json!({"destinationId": folder(to)});
        self.outlook(Method::POST, &["me", "messages", mid, "move"], None, Some(&to)).await?;
        self.cache.forget(self.user, "microsoft:mail").await
    }

    async fn message(&self, mid: &str) -> Result<Value> {
        self.outlook_json(&["me", "messages", mid], &format!("$select={LIST_FIELDS},ccRecipients,body")).await
    }

    /// Opens a mail and marks it read.
    pub async fn mail(&self, mid: &str) -> Result<Mail> {
        let m = self.message(mid).await?;
        self.with_files(m).await
    }

    /// Ids of Deleted Items and Drafts: mails there are not part of a conversation view.
    async fn skipped_folders(&self) -> Vec<String> {
        let known = self.mail_skip.lock().expect("lock").clone();
        if !known.is_empty() {
            return known;
        }

        let mut ids = Vec::new();
        for f in ["deleteditems", "drafts"] {
            if let Ok(d) = self.graph::<Value>(self.graph_url(&["me", "mailFolders", f], Some("$select=id"))).await
                && let Some(id) = text(&d["id"])
            {
                ids.push(id.to_owned());
            }
        }
        self.mail_skip.lock().expect("lock").clone_from(&ids);
        ids
    }

    /// The last 30 mails of the conversation of `mid` in every folder, oldest first, all marked read. Drafts and
    /// deleted mails are left out; the opened mail is always in.
    pub async fn thread(&self, mid: &str) -> Result<Thread> {
        let first: Value =
            self.graph(self.graph_url(&["me", "messages", mid], Some("$select=conversationId,subject"))).await?;
        let conversation = show(&first["conversationId"]);
        let mut msgs = Vec::new();
        if !conversation.is_empty() {
            let filter = enc(&format!("conversationId eq '{}'", conversation.replace('\'', "''")));
            let query =
                format!("$filter={filter}&$top=40&$select={LIST_FIELDS},ccRecipients,body,parentFolderId,isDraft");
            let d = self.outlook_json(&["me", "messages"], &query).await?;
            let skip = self.skipped_folders().await;
            let kept = |m: &Value| {
                m["id"] == mid || (m["isDraft"] != true && !skip.iter().any(|s| m["parentFolderId"] == s.as_str()))
            };
            msgs = d["value"].as_array().map_or_else(Vec::new, |l| l.iter().filter(|m| kept(m)).cloned().collect());
        }
        if !msgs.iter().any(|m| m["id"] == mid) {
            msgs.push(self.message(mid).await?);
        }

        msgs.sort_by_cached_key(|m| time(m).unwrap_or_default().to_owned());
        let old = msgs.len().saturating_sub(30);
        msgs.drain(..old);
        // A few at a time: each mail with files is another Graph call.
        let messages = stream::iter(msgs).map(|m| self.with_files(m)).buffered(4).try_collect().await?;
        Ok(Thread { subject: show(&first["subject"]), messages })
    }

    /// An attachment's bytes, type and name.
    pub async fn mail_attachment(&self, mid: &str, aid: &str) -> Result<(Response, String, String)> {
        let path = ["me", "messages", mid, "attachments", aid];
        let meta = self.outlook_json(&path, "$select=name,contentType").await?;
        let res = self.outlook(Method::GET, &[&path[..], &["$value"]].concat(), None, None).await?;
        let kind = text(&meta["contentType"]).unwrap_or("application/octet-stream").to_owned();
        Ok((res, kind, text(&meta["name"]).unwrap_or("file").to_owned()))
    }

    /// New mail, reply, reply all or forward as HTML with attachments. Goes through a draft, so Outlook adds the quote
    /// and, for forwards, the original attachments; a draft that can't be sent is deleted. Recipients always come from
    /// the caller, also for replies: a reply to an own sent mail goes to its recipients.
    pub async fn compose(&self, d: Draft<'_>) -> Result<()> {
        let Draft { mode, id, to, cc, subject, html, files } = d;
        let (action, mid) = match (mode.action(), id.as_deref()) {
            (None, None) => (None, ""),
            (Some(action), Some(mid)) => (Some(action), mid),
            _ => return Err(Error::bad("Bad mode")),
        };
        if to.is_empty() {
            return Err(Error::bad("No recipient"));
        }
        if files.iter().map(|f| f.size).sum::<u64>() > MAX_FILES as u64 {
            return Err(Error::bad(format!("Attachments larger than {} MB", MAX_FILES >> 20)));
        }

        let rcpt = json!({"toRecipients": recipients(&to)?, "ccRecipients": recipients(&cc)?});
        let draft: Value = match action {
            None => {
                let mut new = rcpt.clone();
                new["subject"] = json!(subject);
                new["body"] = json!({"contentType": "HTML", "content": html});
                self.outlook(Method::POST, &["me", "messages"], None, Some(&new)).await?.json_capped().await?
            }
            Some(action) => {
                self.outlook(Method::POST, &["me", "messages", mid, action], None, Some(&json!({})))
                    .await?
                    .json_capped()
                    .await?
            }
        };
        let id = text(&draft["id"]).ok_or_else(|| Error::upstream(Service::Microsoft, 502, "No draft id"))?;

        let sent: Result<()> = async {
            if action.is_some() {
                let mut quoted = show(&draft["body"]["content"]);
                if draft["body"]["contentType"] == "text" {
                    quoted = paragraphs(&quoted);
                }
                let mut patch = rcpt;
                patch["body"] = json!({"contentType": "HTML", "content": prepend(&html, &quoted)});
                if !subject.is_empty() {
                    patch["subject"] = json!(subject);
                }
                self.outlook(Method::PATCH, &["me", "messages", id], None, Some(&patch)).await?;
            }
            for f in files {
                self.attach(id, f).await?;
            }
            self.outlook(Method::POST, &["me", "messages", id, "send"], None, None).await?;
            Ok(())
        }
        .await;
        if sent.is_err() {
            let _ = self.outlook(Method::DELETE, &["me", "messages", id], None, None).await;
        }
        sent?;
        self.cache.forget(self.user, "microsoft:mail").await
    }

    async fn attach(&self, draft: &str, f: &Taken) -> Result<()> {
        let size = f.size;
        if size <= SMALL {
            let a = json!({
                "@odata.type": "#microsoft.graph.fileAttachment",
                "name": f.name,
                "contentType": f.kind,
                "contentBytes": BASE64_STANDARD.encode(tokio::fs::read(&f.path).await?),
            });
            self.outlook(Method::POST, &["me", "messages", draft, "attachments"], None, Some(&a)).await?;
            return Ok(());
        }

        let item =
            json!({"AttachmentItem": {"attachmentType": "file", "name": f.name, "size": size, "contentType": f.kind}});
        let segments = ["me", "messages", draft, "attachments", "createUploadSession"];
        let session: Value = self.outlook(Method::POST, &segments, None, Some(&item)).await?.json_capped().await?;
        let Some(upload) = session["uploadUrl"].as_str().and_then(|u| Url::parse(u).ok()) else {
            return Err(Error::upstream(Service::Microsoft, 502, "No upload URL"));
        };

        let mut file = tokio::fs::File::open(&f.path).await?;
        for start in (0..size).step_by(CHUNK) {
            let mut part = vec![0; CHUNK.min(usize::try_from(size - start).unwrap_or(CHUNK))];
            file.read_exact(&mut part).await?;
            let range = format!("bytes {start}-{}/{size}", start + part.len() as u64 - 1);
            // The upload URL carries its own token: no bearer token goes there.
            let req = self.http.put(upload.clone()).header("Content-Range", range);
            check(req.header(header::CONTENT_TYPE, "application/octet-stream").body(part).send().await?).await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_text_goes_after_the_body_tag() {
        let draft = r#"<html><body dir="ltr"><hr>old</body></html>"#;
        assert_eq!(prepend("<p>hi</p>", draft), r#"<html><body dir="ltr"><p>hi</p><hr>old</body></html>"#);
        assert_eq!(prepend("<p>hi</p>", "old"), "<p>hi</p>old");
    }
}
