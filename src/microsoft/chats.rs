//! Chats, meetings and channels on the Teams chat service, and the people in them (AI-written).

use std::{collections::HashMap, sync::LazyLock};

use base64::Engine;
use futures_util::{StreamExt, stream};
use regex::Regex;
use reqwest::Method;
use rmcp::schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use url::Url;
use utoipa::ToSchema;

use super::{Capped, Microsoft, check, join, show, text};
use crate::{
    cache,
    error::{Error, Result, Service},
    prefs::{Kind, Prefs},
};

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

fn regex(re: &str) -> Regex {
    Regex::new(re).expect("static regex")
}

static TAG: LazyLock<Regex> = LazyLock::new(|| regex(r"<[^>]+>"));
static SWIFT: LazyLock<Regex> = LazyLock::new(|| regex(r#"<Swift b64="([^"]+)""#));
static REC_TITLE: LazyLock<Regex> = LazyLock::new(|| regex(r"(?s)<Title>(.*?)</Title>"));
static REC_HREF: LazyLock<Regex> = LazyLock::new(|| regex(r#"<a href="([^"]+)">"#));
static REC_DURATION: LazyLock<Regex> = LazyLock::new(|| regex(r#"duration="(\d+):(\d+):(\d+)"#));

/// Assignments app id in Teams deep links.
const ASSIGNMENT_APP: &str = "66aeee93-507d-479a-a3ef-8f494af43945";

/// `8:orgid:<uuid>` or a contact URL ending in it gives `<uuid>`.
fn oid(mri: &str) -> &str {
    mri.rsplit_once("8:orgid:").map_or("", |(_, id)| id)
}

fn unescape(s: &str) -> String {
    html_escape::decode_html_entities(s).into_owned()
}

fn chars(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

/// The first line of a message's text, for previews.
pub fn text_of(content: &str) -> String {
    let plain = unescape(&TAG.replace_all(content, " "));
    chars(plain.split('\n').next().unwrap_or_default().trim(), 200)
}

/// Only Teams' own media hosts (pasted images, stickers) go through the proxy.
pub fn media_allowed(url: &str) -> bool {
    Url::parse(url).is_ok_and(|u| {
        let host = u.host_str().unwrap_or_default();
        u.scheme() == "https" && (host.ends_with(".asyncgw.teams.microsoft.com") || host.ends_with(".asm.skype.com"))
    })
}

/// Teams deep link of the Assignments app to our own page.
fn assignment_target(url: &str) -> Option<AssignmentLink> {
    if !url.contains(ASSIGNMENT_APP) {
        return None;
    }
    let url = Url::parse(url).ok()?;
    let (_, context) = url.query_pairs().find(|(k, _)| k == "context")?;
    let context: Value = serde_json::from_str(&context).ok()?;
    let sub: Value = serde_json::from_str(context["subEntityId"].as_str()?).ok()?;
    let class = &sub["config"]["classes"][0];
    Some(AssignmentLink {
        class_id: class["id"].as_str()?.to_owned(),
        id: class["assignmentIds"][0].as_str()?.to_owned(),
    })
}

fn action(a: &Value) -> Option<Action> {
    let url = text(&a["url"]).or_else(|| text(&a["value"]))?;
    if !matches!(a["type"].as_str(), Some("Action.OpenUrl" | "openUrl")) || !url.starts_with("https://") {
        return None;
    }
    Some(Action {
        title: text(&a["title"]).unwrap_or("Open").to_owned(),
        url: url.to_owned(),
        assignment: assignment_target(url),
    })
}

fn block(text: String, size: &str, bold: bool, subtle: bool) -> Block {
    Block { text, size: size.to_owned(), bold, subtle }
}

/// Collects what can be shown from an Adaptive Card body: text, facts, images, buttons.
fn walk(node: &Value, out: &mut Card) {
    if let Value::Array(nodes) = node {
        return nodes.iter().for_each(|n| walk(n, out));
    }
    let Value::Object(map) = node else { return };

    let kind = node["type"].as_str().unwrap_or_default();
    let text = show(&node["text"]);
    match kind {
        "TextBlock" if !text.trim().is_empty() => {
            let size = node["size"].as_str().unwrap_or("default").to_lowercase();
            let bold = node["weight"].as_str().is_some_and(|w| w.eq_ignore_ascii_case("bolder"));
            let subtle = node["isSubtle"].as_bool().unwrap_or(false);
            out.blocks.push(block(text.trim().to_owned(), &size, bold, subtle));
        }
        "RichTextBlock" => {
            let inlines = node["inlines"].as_array().map(Vec::as_slice).unwrap_or_default();
            let text: String = inlines.iter().map(|i| if i.is_object() { show(&i["text"]) } else { show(i) }).collect();
            if !text.trim().is_empty() {
                out.blocks.push(block(text.trim().to_owned(), "default", false, false));
            }
        }
        "FactSet" => {
            for f in node["facts"].as_array().into_iter().flatten() {
                out.blocks.push(block(format!("{}: {}", show(&f["title"]), show(&f["value"])), "small", false, false));
            }
        }
        "Image" if node["url"].as_str().is_some_and(|u| u.starts_with("https://")) => {
            out.images.push(node["url"].as_str().unwrap_or_default().to_owned());
        }
        k if k.starts_with("Action.") => out.actions.extend(action(node)),
        _ => {}
    }

    for key in ["body", "items", "columns", "actions", "card"] {
        if let Some(child) = map.get(key) {
            walk(child, out);
        }
    }
    if map.get("selectAction").is_some_and(|a| !a.is_null()) {
        walk(&node["selectAction"], out);
    }
}

/// Cards carried base64-encoded in a `<Swift>` element.
fn cards(content: &str) -> Vec<Card> {
    let Some(b64) = SWIFT.captures(content).map(|c| c[1].to_owned()) else {
        return vec![];
    };
    let engine = base64::engine::GeneralPurpose::new(
        &base64::alphabet::STANDARD,
        base64::engine::GeneralPurposeConfig::new()
            .with_decode_padding_mode(base64::engine::DecodePaddingMode::Indifferent),
    );
    let Some(swift) = engine.decode(b64).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) else {
        return vec![];
    };

    let mut out = vec![];
    for att in swift["attachments"].as_array().into_iter().flatten() {
        let c = &att["content"];
        let mut card = Card::default();
        if att["contentType"].as_str().unwrap_or_default().ends_with("card.adaptive") {
            walk(&c["body"], &mut card);
            walk(&c["actions"], &mut card);
        } else {
            // Hero, thumbnail and O365 connector cards.
            for (key, size, bold) in
                [("title", "large", true), ("subtitle", "default", false), ("text", "default", false)]
            {
                if !c[key].is_null() && c[key] != "" {
                    let text = TAG.replace_all(&show(&c[key]), " ").trim().to_owned();
                    card.blocks.push(block(text, size, bold, key == "subtitle"));
                }
            }
            for img in c["images"].as_array().into_iter().flatten() {
                if let Some(url) = img["url"].as_str().filter(|u| u.starts_with("https://")) {
                    card.images.push(url.to_owned());
                }
            }
            card.actions.extend(c["buttons"].as_array().into_iter().flatten().filter_map(action));
        }
        if !card.blocks.is_empty() || !card.actions.is_empty() {
            out.push(card);
        }
    }
    out
}

fn files(props: &Value) -> Vec<File> {
    let parsed;
    let list = match &props["files"] {
        Value::String(s) => {
            parsed = serde_json::from_str::<Value>(s).unwrap_or_default();
            &parsed
        }
        v => v,
    };
    list.as_array()
        .into_iter()
        .flatten()
        .filter(|f| f.is_object())
        .map(|f| File {
            name: text(&f["fileName"]).or_else(|| text(&f["title"])).unwrap_or("File").to_owned(),
            url: text(&f["objectUrl"]).or_else(|| text(&f["fileInfo"]["fileUrl"])).map(str::to_owned),
            kind: f["fileType"].as_str().unwrap_or_default().to_lowercase(),
            size: f["fileSize"].as_u64().or_else(|| f["fileSize"].as_str()?.parse().ok()),
        })
        .collect()
}

/// A finished meeting recording as a file entry. Teams also posts interim chunks (empty link): those give None.
fn recording(content: &str) -> Option<File> {
    let href = REC_HREF.captures(content)?;
    let mut name = REC_TITLE.captures(content).map_or("Recording".to_owned(), |t| unescape(&t[1]).trim().to_owned());
    if let Some(d) = REC_DURATION.captures(content) {
        let n = |i: usize| d[i].parse::<u64>().unwrap_or(0);
        let (h, m, s) = (n(1), n(2), n(3));
        if h > 0 {
            name += &format!(" ({h}:{m:02}:{s:02})");
        } else if m > 0 || s > 0 {
            name += &format!(" ({m}:{s:02})");
        }
    }
    Some(File { name, url: Some(unescape(&href[1])), kind: "recording".to_owned(), size: None })
}

fn preview(m: &Value) -> String {
    let content = m["content"].as_str().unwrap_or_default();
    match m["messagetype"].as_str() {
        Some("RichText/Media_CallRecording") => "Recording".to_owned(),
        Some("RichText/Media_Card") => {
            cards(content).first().and_then(|c| c.blocks.first()).map_or("Card".to_owned(), |b| chars(&b.text, 200))
        }
        _ => {
            let text = text_of(content);
            if !text.is_empty() {
                return text;
            }
            files(&m["properties"]).into_iter().next().map(|f| f.name).unwrap_or_default()
        }
    }
}

fn message(m: &Value, my: &str) -> Option<Message> {
    let kind = m["messagetype"].as_str().unwrap_or_default();
    if !(kind.starts_with("RichText") || kind == "Text") || kind == "RichText/Media_CallTranscript" {
        return None;
    }

    let props = &m["properties"];
    let deleted = !props["deletetime"].is_null() && props["deletetime"] != "" && props["deletetime"] != 0;
    let content = m["content"].as_str().unwrap_or_default();
    let is_recording = kind == "RichText/Media_CallRecording";
    let is_card = kind == "RichText/Media_Card";
    let rich = kind.starts_with("RichText");
    let files = if is_recording {
        let rec = recording(content)?;
        if deleted {
            return None;
        }
        vec![rec]
    } else {
        files(props)
    };

    let from = m["from"].as_str().unwrap_or_default();
    Some(Message {
        id: show(&m["id"]),
        from_id: oid(from).to_owned(),
        from: m["imdisplayname"].as_str().unwrap_or_default().to_owned(),
        mine: oid(from) == my,
        time: m["composetime"].as_str().map(str::to_owned),
        html: if deleted || is_card || is_recording {
            String::new()
        } else if rich {
            ammonia::clean(content)
        } else {
            content.to_owned()
        },
        format: if rich { Format::Html } else { Format::Text },
        cards: if is_card { cards(content) } else { vec![] },
        files,
        edited: !props["edittime"].is_null() && props["edittime"] != "",
        deleted,
        subject: text(&props["subject"]).map(str::to_owned),
    })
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
        let mut known: HashMap<String, String> =
            self.cache.fresh(self.user, &cache::NAMES, "").await?.unwrap_or_default();
        let mut missing: Vec<&String> = ids.iter().filter(|i| !i.is_empty() && !known.contains_key(*i)).collect();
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
        let query = Some("view=msnp24Equivalent&pageSize=200");
        let d: Value = self
            .chat(Method::GET, |b| Ok(join(b, &["v1", "users", "ME", "conversations"], query)), None)
            .await?
            .json_capped()
            .await?;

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

        Ok(stream::iter(out)
            .map(|chat| async {
                if !chat.name.is_empty() {
                    return Listed { chat, members: vec![] };
                }
                let id = chat.id.clone();
                let url = |b: &Url| Ok(join(b, &["v1", "threads", &id], Some("view=msnp24Equivalent")));
                let thread: Value = match self.chat(Method::GET, url, None).await {
                    Ok(res) => res.json_capped().await.unwrap_or_default(),
                    Err(_) => Value::Null,
                };
                let ids = thread["members"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|m| oid(m["id"].as_str().unwrap_or_default()))
                    .filter(|o| !o.is_empty() && *o != my)
                    .map(str::to_owned)
                    .collect();
                Listed { chat, members: ids }
            })
            .buffered(8)
            .collect()
            .await)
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
    fn cards_from_adaptive_and_hero_attachments() {
        let link = format!(
            "https://teams.microsoft.com/l/entity/{ASSIGNMENT_APP}/classroom?context={}",
            percent_encoding::utf8_percent_encode(
                &json!({"subEntityId": json!({"config": {"classes": [{"id": "c1", "assignmentIds": ["a1"]}]}}).to_string()})
                    .to_string(),
                percent_encoding::NON_ALPHANUMERIC
            )
        );
        let swift = json!({"attachments": [
            {"contentType": "application/vnd.microsoft.card.adaptive", "content": {
                "body": [
                    {"type": "TextBlock", "text": " Hi ", "size": "Large", "weight": "Bolder"},
                    {"type": "TextBlock", "text": "  "},
                    {"type": "Container", "items": [{"type": "FactSet", "facts": [{"title": "Due", "value": 3}]}]},
                    {"type": "Image", "url": "http://insecure.example/x.png"},
                ],
                "actions": [{"type": "Action.OpenUrl", "title": "View", "url": link}],
            }},
            {"contentType": "application/vnd.microsoft.card.hero", "content": {
                "title": "<b>Title</b>", "subtitle": "Sub", "images": [{"url": "https://img.example/a.png"}],
                "buttons": [{"type": "openUrl", "value": "https://example.com"}, {"type": "imBack", "value": "x"}],
            }},
            {"contentType": "application/vnd.microsoft.card.adaptive", "content": {"body": []}},
        ]});
        let b64 = base64::engine::general_purpose::STANDARD.encode(swift.to_string());
        let out = serde_json::to_value(cards(&format!(r#"<URIObject><Swift b64="{b64}"/></URIObject>"#))).unwrap();
        assert_eq!(
            out,
            json!([
                {"blocks": [
                    {"text": "Hi", "size": "large", "bold": true, "subtle": false},
                    {"text": "Due: 3", "size": "small", "bold": false, "subtle": false},
                ], "images": [], "actions": [{"title": "View", "url": link, "assignment": {"classId": "c1", "id": "a1"}}]},
                {"blocks": [
                    {"text": "Title", "size": "large", "bold": true, "subtle": false},
                    {"text": "Sub", "size": "default", "bold": false, "subtle": true},
                ], "images": ["https://img.example/a.png"], "actions": [{"title": "Open", "url": "https://example.com", "assignment": null}]},
            ])
        );
    }

    #[test]
    fn message_html_is_sanitized() {
        let html = r#"<p onclick="x()">hi <a href="https://x.example/">link</a></p><script>bad()</script>"#;
        let m = message(&json!({"id": "1", "messagetype": "RichText/Html", "content": html}), "me").unwrap();
        assert_eq!(m.html, r#"<p>hi <a href="https://x.example/" rel="noopener noreferrer">link</a></p>"#);
    }

    #[test]
    fn recordings_files_and_previews() {
        let rec = r#"<URIObject><Title>Mathe &amp; Co</Title><a href="https://x.sharepoint.com/r?a=1&amp;b=2">link</a><OriginalName duration="0:05:07"/></URIObject>"#;
        let m = message(
            &json!({"id": "1", "messagetype": "RichText/Media_CallRecording", "content": rec, "from": "8:orgid:me"}),
            "me",
        )
        .unwrap();
        assert_eq!(
            serde_json::to_value(&m.files).unwrap(),
            json!([{"name": "Mathe & Co (5:07)", "url": "https://x.sharepoint.com/r?a=1&b=2", "type": "recording", "size": null}])
        );
        assert!(m.mine && m.html.is_empty());

        let interim = json!({"id": "2", "messagetype": "RichText/Media_CallRecording", "content": "<URIObject/>"});
        assert!(message(&interim, "me").is_none());
        assert!(message(&json!({"messagetype": "Control/Typing"}), "me").is_none());

        let with_file = json!({"messagetype": "RichText/Html", "content": "<p></p>", "properties": {"files": r#"[{"fileName": "A.PDF", "fileType": "PDF", "objectUrl": "https://x/a.pdf", "fileSize": 3}]"#}});
        assert_eq!(preview(&with_file), "A.PDF");
        assert_eq!(
            serde_json::to_value(files(&with_file["properties"])).unwrap(),
            json!([{"name": "A.PDF", "url": "https://x/a.pdf", "type": "pdf", "size": 3}])
        );
        assert_eq!(text_of("<p>Hallo&nbsp;&amp; tsch\u{fc}ss</p>\n<p>zweite</p>"), "Hallo\u{a0}& tsch\u{fc}ss");
    }

    #[test]
    fn sent_text_is_escaped_per_line() {
        assert_eq!(escape(r#"<b>"x" & 'y'</b>"#), "&lt;b&gt;&quot;x&quot; &amp; &#x27;y&#x27;&lt;/b&gt;");
    }

    #[test]
    fn media_only_from_teams_hosts() {
        assert!(media_allowed("https://eu-api.asm.skype.com/v1/objects/0-weu-d1/views/imgo"));
        assert!(media_allowed("https://eu-prod.asyncgw.teams.microsoft.com/v1/objects/x"));
        for url in [
            "http://eu-api.asm.skype.com/x",
            "https://evil.example/.asm.skype.com",
            "https://asm.skype.com.evil.example/x",
            "https://a.asm.skype.com@evil.example/",
        ] {
            assert!(!media_allowed(url), "{url}");
        }
    }
}
