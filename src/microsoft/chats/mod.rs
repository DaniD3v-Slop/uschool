//! Chats, meetings and channels on the Teams chat service, and the people in them (AI-written).

use std::collections::HashMap;

use futures_util::{StreamExt, stream};
use reqwest::Method;
use rmcp::schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use url::Url;
use utoipa::ToSchema;

mod read;
mod watch;

use super::{Capped, Microsoft, check, join, show, text};
use crate::{
    cache,
    error::{Error, Result, Service},
    prefs::{Kind, Prefs},
};
pub use read::{media_allowed, text_of};
use read::{message, oid, preview};
pub use watch::{Versions, chat_events};

#[derive(Clone, Serialize, Deserialize, ToSchema)]
#[schema(as = microsoft::Me)]
pub struct Me {
    pub id: String,
    pub name: String,
    pub mail: Option<String>,
}

#[derive(Serialize, ToSchema)]
#[schema(as = microsoft::Chat)]
pub struct Chat {
    pub id: String,
    pub kind: ChatKind,
    /// The own name, else the chat service's title.
    pub name: String,
    pub original: String,
    pub hidden: bool,
    pub last: Option<Last>,
    pub unread: bool,
}

#[derive(Serialize, Deserialize, ToSchema, JsonSchema, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
#[schema(as = microsoft::ChatKind)]
pub enum ChatKind {
    Chat,
    Meeting,
    Channel,
}

/// A chat as the chat service lists it, with the other members of an untitled one.
struct Listed {
    chat: Chat,
    members: Vec<String>,
}

impl std::fmt::Display for ChatKind {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(match self {
            Self::Chat => "chat",
            Self::Meeting => "meeting",
            Self::Channel => "channel",
        })
    }
}

/// How a message's `html` is meant: sanitized HTML or plain text.
#[derive(Serialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
#[schema(as = microsoft::Format)]
pub enum Format {
    Html,
    Text,
}

#[derive(Serialize, ToSchema)]
#[schema(as = microsoft::Last)]
pub struct Last {
    pub text: String,
    pub from: String,
    pub time: Option<String>,
    pub mine: bool,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = microsoft::Message)]
pub struct Message {
    pub id: String,
    pub from_id: String,
    pub from: String,
    pub mine: bool,
    pub time: Option<String>,
    pub html: String,
    pub format: Format,
    pub cards: Vec<Card>,
    pub files: Vec<File>,
    pub edited: bool,
    pub deleted: bool,
    pub subject: Option<String>,
}

#[derive(Serialize, ToSchema)]
#[schema(as = microsoft::Messages)]
pub struct Page {
    pub messages: Vec<Message>,
    pub cursor: Option<String>,
}

#[derive(Serialize, Default, ToSchema)]
#[schema(as = microsoft::Card)]
pub struct Card {
    pub blocks: Vec<Block>,
    pub images: Vec<String>,
    pub actions: Vec<Action>,
}

#[derive(Serialize, ToSchema)]
#[schema(as = microsoft::Block)]
pub struct Block {
    pub text: String,
    pub size: String,
    pub bold: bool,
    pub subtle: bool,
}

#[derive(Serialize, ToSchema)]
#[schema(as = microsoft::Action)]
pub struct Action {
    pub title: String,
    pub url: String,
    pub assignment: Option<AssignmentLink>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = microsoft::AssignmentLink)]
pub struct AssignmentLink {
    pub class_id: String,
    pub id: String,
}

#[derive(Serialize, ToSchema)]
#[schema(as = microsoft::ChatFile)]
pub struct File {
    pub name: String,
    pub url: Option<String>,
    #[serde(rename = "type")]
    pub kind: String,
    pub size: Option<u64>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = microsoft::Sent)]
pub struct Sent {
    pub id: String,
    pub client_id: String,
}

pub(super) fn escape(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    for c in line.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#x27;"),
            c => out.push(c),
        }
    }
    out
}

/// The most characters a message takes.
const MAX_TEXT: usize = 28000;

/// A message's HTML from plain text, one paragraph per line.
fn content(text: &str) -> Result<String> {
    let text = text.trim();
    if text.is_empty() || text.chars().count() > MAX_TEXT {
        return Err(Error::bad("Empty or too long"));
    }
    Ok(text
        .split('\n')
        .map(|line| {
            let line = escape(line);
            format!("<p>{}</p>", if line.is_empty() { "&nbsp;" } else { &line })
        })
        .collect())
}

/// Chat service message ids are numbers (the arrival time).
fn message_id_of(id: &str) -> Result<&str> {
    (!id.is_empty() && id.len() <= 20 && id.bytes().all(|b| b.is_ascii_digit()))
        .then_some(id)
        .ok_or_else(|| Error::bad("Bad message id"))
}

fn conversation(base: &Url, conv: &str, tail: &[&str], query: Option<&str>) -> Url {
    let mut segments = vec!["v1", "users", "ME", "conversations", conv];
    segments.extend_from_slice(tail);
    join(base, &segments, query)
}

impl Microsoft {
    pub async fn me(&self) -> Result<Me> {
        let this = self.arc();
        self.cache.get(self.user, &cache::ME, "", async move { this.fetch_me().await }).await
    }

    async fn fetch_me(&self) -> Result<Me> {
        let d: Value =
            self.graph(self.graph_url(&["me"], Some("$select=id,displayName,mail,userPrincipalName"))).await?;
        let me = Me {
            id: show(&d["id"]),
            name: show(&d["displayName"]),
            mail: text(&d["mail"]).or_else(|| text(&d["userPrincipalName"])).map(str::to_owned),
        };
        Ok(me)
    }

    /// Display names for user object ids. Unknown ids give "".
    async fn names(&self, ids: &[String]) -> Result<HashMap<String, String>> {
        // a reload asks for every name again, but keeps the old one when the lookup fails
        let (mut known, fresh): (HashMap<String, String>, bool) =
            self.cache.stored(self.user, &cache::NAMES, "").await?.unwrap_or_default();
        let mut missing: Vec<&String> =
            ids.iter().filter(|i| !i.is_empty() && (!fresh || !known.contains_key(*i))).collect();
        missing.sort();
        missing.dedup();

        for chunk in missing.chunks(20) {
            let requests: Vec<Value> = chunk
                .iter()
                .enumerate()
                .map(|(n, oid)| json!({"id": n.to_string(), "method": "GET", "url": format!("/users/{oid}?$select=id,displayName")}))
                .collect();
            let res = self.bearer(Method::POST, self.graph_url(&["$batch"], None)).await?;
            let body: Value = res.json(&json!({"requests": requests})).send().await?.json_capped().await?;
            for r in body["responses"].as_array().into_iter().flatten() {
                // a failed lookup, e.g. when Graph throttles, is asked again next time
                if r["status"] != 200 {
                    tracing::warn!(status = %r["status"], code = %r["body"]["error"]["code"], "name lookup failed");
                    continue;
                }
                if let Some(oid) = r["id"].as_str().and_then(|i| i.parse::<usize>().ok()).and_then(|i| chunk.get(i)) {
                    known.insert((*oid).clone(), show(&r["body"]["displayName"]));
                }
            }
        }

        if !missing.is_empty() {
            self.cache.put(self.user, &cache::NAMES, "", &known).await?;
        }
        Ok(ids.iter().map(|i| (i.clone(), known.get(i).cloned().unwrap_or_default())).collect())
    }

    pub async fn chats(&self) -> Result<Vec<Chat>> {
        let (mut out, members): (Vec<Chat>, Vec<Vec<String>>) =
            self.list_chats().await?.into_iter().map(|l| (l.chat, l.members)).unzip();

        let prefs = Prefs::load(&self.db, self.user).await?;
        self.title_from_members(&mut out, members, &prefs).await?;
        self.apply_prefs(&prefs, &mut out).await?;
        out.sort_by(|a, b| {
            let time = |c: &Chat| c.last.as_ref().and_then(|l| l.time.clone()).unwrap_or_default();
            time(b).cmp(&time(a))
        });
        prefs.sort(Kind::Chat, &mut out, |c| c.id.clone());
        Ok(out)
    }

    /// The chats as the chat service lists them, untitled ones with their other members.
    async fn list_chats(&self) -> Result<Vec<Listed>> {
        let my = self.me().await?.id;
        let d = self.conversations().await?;

        let mut out = vec![];
        for c in d["conversations"].as_array().into_iter().flatten() {
            let tp = &c["threadProperties"];
            let kind = match tp["threadType"].as_str() {
                Some("chat") => ChatKind::Chat,
                Some("meeting") => ChatKind::Meeting,
                Some("topic") => ChatKind::Channel,
                _ => continue,
            };
            if c["properties"]["isemptyconversation"] == "True" {
                continue;
            }

            let last = &c["lastMessage"];
            let horizon = text(&c["properties"]["consumptionhorizon"]).unwrap_or("0");
            let horizon = horizon.split(';').next().unwrap_or_default();
            let last_id = text(&last["id"]).unwrap_or("0");
            let mine = oid(last["from"].as_str().unwrap_or_default()) == my;
            let newer = match (last_id.parse::<u128>(), horizon.parse::<u128>()) {
                (Ok(id), Ok(h)) => id > h,
                _ => false,
            };
            out.push(Chat {
                id: show(&c["id"]),
                kind,
                name: text(&tp["topic"]).or_else(|| text(&tp["spaceThreadTopic"])).unwrap_or_default().to_owned(),
                original: String::new(),
                hidden: false,
                last: last.as_object().filter(|o| !o.is_empty()).map(|_| Last {
                    text: preview(last),
                    from: last["imdisplayname"].as_str().unwrap_or_default().to_owned(),
                    time: last["composetime"].as_str().map(str::to_owned),
                    mine,
                }),
                unread: !mine && newer,
            });
        }

        // The chat service allows 20 calls in 10 seconds, so members are kept and a failed fetch falls back to them.
        let (known, fresh): (HashMap<String, Vec<String>>, bool) =
            self.cache.stored(self.user, &cache::CHAT_MEMBERS, "").await?.unwrap_or_default();
        let listed: Vec<Listed> = stream::iter(out)
            .map(|chat| async {
                let stored = known.get(&chat.id);
                if !chat.name.is_empty() {
                    return Listed { chat, members: vec![] };
                }
                if fresh && let Some(members) = stored {
                    return Listed { members: members.clone(), chat };
                }
                let members = match self.members(&chat.id, &my).await {
                    Ok(m) if !m.is_empty() => m,
                    Ok(_) => stored.cloned().unwrap_or_default(),
                    Err(e) => {
                        tracing::warn!("chat members failed: {e}");
                        stored.cloned().unwrap_or_default()
                    }
                };
                Listed { chat, members }
            })
            .buffered(8)
            .collect()
            .await;

        let members: HashMap<String, Vec<String>> =
            listed.iter().filter(|l| !l.members.is_empty()).map(|l| (l.chat.id.clone(), l.members.clone())).collect();
        if members != known {
            self.cache.put(self.user, &cache::CHAT_MEMBERS, "", &members).await?;
        }
        Ok(listed)
    }

    /// The other members of a chat.
    async fn members(&self, id: &str, my: &str) -> Result<Vec<String>> {
        let url = |b: &Url| Ok(join(b, &["v1", "threads", id], Some("view=msnp24Equivalent")));
        let thread: Value = self.chat(Method::GET, url, None).await?.json_capped().await?;
        Ok(thread["members"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|m| oid(m["id"].as_str().unwrap_or_default()))
            .filter(|o| !o.is_empty() && *o != my)
            .map(str::to_owned)
            .collect())
    }

    /// The chat service's list of conversations, newest first.
    async fn conversations(&self) -> Result<Value> {
        let query = Some("view=msnp24Equivalent&pageSize=200");
        self.chat(Method::GET, |b| Ok(join(b, &["v1", "users", "ME", "conversations"], query)), None)
            .await?
            .json_capped()
            .await
    }

    /// Untitled chats are named after up to four other members.
    async fn title_from_members(&self, chats: &mut [Chat], members: Vec<Vec<String>>, prefs: &Prefs) -> Result<()> {
        let all: Vec<String> = members.iter().flatten().cloned().collect();
        let names = self.names(&all).await?;
        for (c, ids) in chats.iter_mut().zip(members).filter(|(c, _)| c.name.is_empty()) {
            let shown: Vec<String> = ids
                .iter()
                .take(4)
                .filter(|i| !names[*i].is_empty())
                .map(|i| prefs.name(Kind::Person, i, &names[i]))
                .collect();
            c.name = if shown.is_empty() { "Chat".to_owned() } else { shown.join(", ") };
        }
        Ok(())
    }

    /// Own names and hidden flags. Channel conversations take their channel's or team's; a hidden chat or channel
    /// (or one of a hidden team) is muted: never unread.
    async fn apply_prefs(&self, prefs: &Prefs, chats: &mut [Chat]) -> Result<()> {
        for chat in chats.iter_mut() {
            chat.original = chat.name.clone();
            if chat.kind != ChatKind::Channel {
                chat.name = prefs.name(Kind::Chat, &chat.id, &chat.name);
                chat.hidden = prefs.hidden(Kind::Chat, &chat.id);
                chat.unread &= !chat.hidden;
            }
        }
        // The teams lookup costs Graph calls on a cold cache: only when channel names or flags can change.
        if !(prefs.has(Kind::Course) || prefs.has(Kind::Channel)) || !chats.iter().any(|c| c.kind == ChatKind::Channel)
        {
            return Ok(());
        }
        let teams = match self.teams().await {
            Err(Error::Upstream { .. }) => return Ok(()),
            other => other?,
        };

        let by: HashMap<&str, (&super::teams::Team, &super::teams::Team)> =
            teams.iter().flat_map(|t| t.channels().iter().map(move |c| (c.id.as_str(), (t, c)))).collect();
        for chat in chats.iter_mut().filter(|c| c.kind == ChatKind::Channel) {
            let Some((t, c)) = by.get(chat.id.as_str()) else { continue };
            if chat.name == c.original {
                chat.name = c.name.clone();
            } else if chat.name == t.original {
                chat.name = t.name.clone();
            }
            chat.hidden = t.hidden || c.hidden;
            chat.unread &= !chat.hidden;
        }
        Ok(())
    }

    /// The newest page of a conversation, or the older page behind `cursor` (oldest first).
    pub async fn messages(&self, conv: &str, cursor: Option<&str>) -> Result<Page> {
        let my = self.me().await?.id;
        let url = |base: &Url| match cursor {
            // The cursor is the chat service's own backward link: it has to stay on that service, or the skype token
            // would go wherever the client points it.
            Some(c) => Url::parse(c)
                .ok()
                .filter(|u| u.origin() == base.origin() && u.path().starts_with("/v1/"))
                .ok_or_else(|| Error::bad("Bad cursor")),
            None => Ok(conversation(
                base,
                conv,
                &["messages"],
                Some("view=msnp24Equivalent|supportsMessageProperties&pageSize=50&startTime=1"),
            )),
        };
        let d: Value = self.chat(Method::GET, url, None).await?.json_capped().await?;

        let mut messages: Vec<Message> =
            d["messages"].as_array().into_iter().flatten().filter_map(|m| message(m, &my)).collect();
        messages.reverse();
        let prefs = Prefs::load(&self.db, self.user).await?;
        if prefs.has(Kind::Person) {
            for m in &mut messages {
                m.from = prefs.name(Kind::Person, &m.from_id, &m.from);
            }
        }
        Ok(Page { messages, cursor: text(&d["_metadata"]["backwardLink"]).map(str::to_owned) })
    }

    /// Sends `text` (plain, line breaks kept) as the user.
    pub async fn send(&self, conv: &str, text: &str) -> Result<Sent> {
        let content = content(text)?;
        let me = self.me().await?;
        let client_id = rand::random_range(10u64.pow(18)..2 * 10u64.pow(18)).to_string();
        let payload = json!({
            "content": content,
            "messagetype": "RichText/Html",
            "contenttype": "text",
            "clientmessageid": client_id,
            "imdisplayname": me.name,
            "properties": {"importance": "", "subject": ""},
        });
        let res = self.chat(Method::POST, |b| Ok(conversation(b, conv, &["messages"], None)), Some(payload)).await?;
        let d: Value = res.json_capped().await.unwrap_or_default();
        Ok(Sent { id: show(&d["OriginalArrivalTime"]), client_id })
    }

    /// Replaces the text of one of the user's own messages; the chat service refuses other people's.
    pub async fn edit(&self, conv: &str, message_id: &str, text: &str) -> Result<()> {
        let content = content(text)?;
        let id = message_id_of(message_id)?;
        let payload = json!({
            "content": content,
            "messagetype": "RichText/Html",
            "contenttype": "text",
            "skypeeditedid": id,
        });
        self.chat(Method::PUT, |b| Ok(conversation(b, conv, &["messages", id], None)), Some(payload)).await?;
        Ok(())
    }

    /// Deletes one of the user's own messages; the chat service refuses other people's.
    pub async fn delete(&self, conv: &str, message_id: &str) -> Result<()> {
        let id = message_id_of(message_id)?;
        self.chat(Method::DELETE, |b| Ok(conversation(b, conv, &["messages", id], None)), None).await?;
        Ok(())
    }

    pub async fn mark_read(&self, conv: &str, message_id: &str) -> Result<()> {
        let message_id = message_id_of(message_id)?;
        let now =
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).expect("clock after 1970").as_millis();
        let body = json!({"consumptionhorizon": format!("{message_id};{now};{message_id}")});
        let url = |b: &Url| Ok(conversation(b, conv, &["properties"], Some("name=consumptionhorizon")));
        self.chat(Method::PUT, url, Some(body)).await?;
        Ok(())
    }

    /// An image from Teams' media hosts (check `media_allowed` first), as a streaming response. Redirects are
    /// followed by hand: only to https host names, and the token only to the media hosts.
    pub async fn media(&self, url: &str) -> Result<(reqwest::Response, String)> {
        let (token, _) = self.skype().await?;
        let mut url = Url::parse(url).map_err(|_| Error::bad("Not a media URL"))?;
        let mut hops = 0;
        let res = loop {
            let mut req = self.chat_http.get(url.clone());
            if media_allowed(url.as_str()) {
                req = req.header("Authorization", format!("skype_token {token}"));
            }
            let res = req.send().await?;
            let next = res.headers().get("location").and_then(|l| l.to_str().ok()).and_then(|l| url.join(l).ok());
            match next {
                Some(next) if res.status().is_redirection() && hops < 3 => {
                    if next.scheme() != "https" || !matches!(next.host(), Some(url::Host::Domain(_))) {
                        return Err(Error::upstream(Service::Microsoft, 502, "the image moved somewhere unsafe"));
                    }
                    url = next;
                    hops += 1;
                }
                _ => break res,
            }
        };
        let res = check(res).await?;
        let ctype =
            res.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("application/octet-stream");
        if !crate::file::RASTER.contains(&crate::file::essence(ctype).as_str()) {
            return Err(Error::upstream(Service::Microsoft, 415, "not an image"));
        }
        let ctype = crate::file::content_type(ctype);
        Ok((res, ctype))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sent_text_is_escaped_per_line() {
        assert_eq!(escape(r#"<b>"x" & 'y'</b>"#), "&lt;b&gt;&quot;x&quot; &amp; &#x27;y&#x27;&lt;/b&gt;");
    }
}
