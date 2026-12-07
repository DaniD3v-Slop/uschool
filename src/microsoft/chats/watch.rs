//! Tells listening browsers which chats changed (AI-written). Teams pushes new messages and reads over Trouter, the
//! notification socket its own web app holds; while that is down, the chat list is polled instead.

use std::{
    collections::{HashMap, HashSet},
    fmt::Display,
    sync::{Weak, atomic::Ordering},
    time::Duration,
};

use axum::response::sse::Event;
use futures_util::{SinkExt, Stream, StreamExt, stream};
use reqwest::header::{CONTENT_LENGTH, USER_AGENT};
use serde_json::{Value, json};
use tokio::{
    sync::broadcast,
    time::{Instant, interval_at, sleep, sleep_until},
};
use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest, http::HeaderValue};
use url::Url;

use super::super::{Capped, Microsoft, capped, check, join, session::SPACES, show, text};
use crate::error::{Error, Result, Service};

/// Ids of the conversations that got a message or were read elsewhere.
pub type Changes = broadcast::Sender<Vec<String>>;

/// One call to the chat service, which allows 20 in 10 seconds.
const POLL: Duration = Duration::from_secs(15);
/// How long the chats are polled after Trouter failed before it is tried again.
const FALLBACK: Duration = Duration::from_secs(300);
const PING: Duration = Duration::from_secs(30);
/// The registrar forgets a registration well before the day it is asked to keep it.
const REGISTER: Duration = Duration::from_secs(300);
/// One message brings several events; they go out together.
const GATHER: Duration = Duration::from_millis(500);

const AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) \
    Chrome/126.0.0.0 Safari/537.36 Edg/126.0.0.0 Teams/24165.1410.2974.6689/49";
const VERSION: &str = "49/25113001312";

impl Microsoft {
    /// The first listener starts watching the chats; the watch ends after the last one left.
    fn chat_changes(&self) -> broadcast::Receiver<Vec<String>> {
        let changes = self.chat_changes.subscribe();
        if !self.chat_watching.swap(true, Ordering::AcqRel) {
            tokio::spawn(watch(self.this.clone()));
        }
        changes
    }

    async fn versions(&self) -> Result<HashMap<String, String>> {
        let d = self.conversations().await?;
        let version =
            |c: &Value| format!("{}|{}", show(&c["lastMessage"]["id"]), show(&c["properties"]["consumptionhorizon"]));
        Ok(d["conversations"].as_array().into_iter().flatten().map(|c| (show(&c["id"]), version(c))).collect())
    }

    /// Asks the registrar to send this endpoint's chat events to the Trouter connection at `surl`.
    async fn register(&self, surl: &str) -> Result<()> {
        let (skype, _) = self.skype().await?;
        let bearer = self.token(SPACES).await?;
        let body = json!({
            "clientDescription": {"appId": "TeamsCDLWebWorker", "aesKey": "", "languageId": "en-US", "platform": "edge",
                "templateKey": "TeamsCDLWebWorker_2.1", "platformUIVersion": VERSION},
            "registrationId": self.endpoint, "nodeId": "",
            "transports": {"TROUTER": [{"context": "", "path": surl, "ttl": 86400}]},
        });
        let req = self.http.post(self.up.teams_registrar.clone()).bearer_auth(bearer).json(&body);
        check(req.header("X-Skypetoken", skype).header("x-ms-migration", "True").send().await?).await?;
        Ok(())
    }
}

/// Whether anyone still listens. When not, the watch stops, unless a listener came meanwhile and found it running.
fn listened(ms: &Microsoft) -> bool {
    if ms.chat_changes.receiver_count() > 0 {
        return true;
    }
    ms.chat_watching.store(false, Ordering::Release);
    ms.chat_changes.receiver_count() > 0 && !ms.chat_watching.swap(true, Ordering::AcqRel)
}

async fn watch(this: Weak<Microsoft>) {
    loop {
        let started = Instant::now();
        match trouter(&this).await {
            Ok(()) => return,
            Err(e) => tracing::warn!("trouter failed, polling the chats: {e}"),
        }
        // A connection that ran for a while ended normally, such as when its token expired.
        if started.elapsed() < FALLBACK && !poll(&this, FALLBACK).await {
            return;
        }
    }
}

/// Polls the chat list for `span`; false once nobody listens.
async fn poll(this: &Weak<Microsoft>, span: Duration) -> bool {
    let end = Instant::now() + span;
    let mut known: Option<HashMap<String, String>> = None;
    while Instant::now() < end {
        let Some(ms) = this.upgrade() else { return false };
        if !listened(&ms) {
            return false;
        }

        match ms.versions().await {
            Ok(now) => {
                if let Some(before) = &known {
                    let ids: Vec<String> =
                        now.iter().filter(|(id, v)| before.get(*id) != Some(*v)).map(|(id, _)| id.clone()).collect();
                    if !ids.is_empty() {
                        let _ = ms.chat_changes.send(ids);
                    }
                }
                known = Some(now);
            }
            Err(e) => tracing::debug!("polling the chats failed: {e}"),
        }
        drop(ms);
        sleep(POLL).await;
    }
    true
}

fn lost(e: impl Display) -> Error {
    Error::upstream(Service::Microsoft, 502, format!("trouter: {e}"))
}

/// Holds a Trouter connection until nobody listens (`Ok`) or it fails.
async fn trouter(this: &Weak<Microsoft>) -> Result<()> {
    let Some(ms) = this.upgrade() else { return Ok(()) };
    let (skype, _) = ms.skype().await?;
    let bearer = ms.token(SPACES).await?;

    let req = ms.http.post(ms.up.trouter.clone()).query(&[("epid", &ms.endpoint)]);
    let res = req.header("x-skypetoken", &skype).header(CONTENT_LENGTH, 0).header(USER_AGENT, AGENT).send().await?;
    let info: Value = check(res).await?.json_capped().await?;
    let (Some(socketio), Some(surl)) = (text(&info["socketio"]), text(&info["surl"])) else {
        return Err(lost("no socket in the answer"));
    };
    let connect = info["connectparams"].as_object().cloned().unwrap_or_default();
    let tc = json!({"cv": "2024.23.01.2", "ua": "TeamsCDL", "hr": "", "v": VERSION}).to_string();
    let url = |segments: &[&str]| -> Result<Url> {
        let mut url = join(&Url::parse(socketio).map_err(lost)?, segments, Some("v=v4"));
        let mut q = url.query_pairs_mut();
        q.extend_pairs(connect.iter().map(|(k, v)| (k.as_str(), show(v))));
        q.extend_pairs([("tc", tc.as_str()), ("con_num", "1234567890123_1"), ("epid", &ms.endpoint)]);
        if let Some(ccid) = text(&info["ccid"]) {
            q.append_pair("ccid", ccid);
        }
        q.extend_pairs([("auth", "true"), ("timeout", "40")]);
        drop(q);
        Ok(url)
    };

    let res = ms.http.get(url(&["socket.io", "1", ""])?).header("X-Skypetoken", &skype).header(USER_AGENT, AGENT);
    let handshake =
        String::from_utf8_lossy(&capped(check(res.send().await?).await?, 4096, "Trouter").await?).into_owned();
    let session = handshake.split(':').next().unwrap_or_default();
    let mut socket = url(&["socket.io", "1", "websocket", session])?;
    socket.set_scheme(if socket.scheme() == "http" { "ws" } else { "wss" }).map_err(|()| lost("bad socket URL"))?;
    let mut req = socket.as_str().into_client_request().map_err(lost)?;
    req.headers_mut().insert("X-Skypetoken", HeaderValue::from_str(&skype).map_err(lost)?);
    req.headers_mut().insert(USER_AGENT, HeaderValue::from_static(AGENT));
    let (mut ws, _) = tokio_tungstenite::connect_async(req).await.map_err(lost)?;
    let surl = surl.to_owned();
    drop(ms);

    let mut sent = 0;
    let mut numbered = |msg: Value| {
        sent += 1;
        Message::text(format!("5:{sent}+::{msg}"))
    };
    let mut ping = interval_at(Instant::now() + PING, PING);
    let mut renew = interval_at(Instant::now() + REGISTER, REGISTER);
    let mut pending = HashSet::new();
    let mut due = Instant::now();
    loop {
        tokio::select! {
            frame = ws.next() => {
                let frame = match frame {
                    Some(Ok(Message::Text(t))) => t,
                    Some(Ok(Message::Close(_))) | None => return Err(lost("closed")),
                    Some(Ok(_)) => continue,
                    Some(Err(e)) => return Err(lost(e)),
                };
                if frame.starts_with("1::") {
                    let Some(ms) = this.upgrade() else { return Ok(()) };
                    let auth = json!({"name": "user.authenticate", "args": [{"headers": {"X-Ms-Test-User": "False",
                        "Authorization": format!("Bearer {bearer}"), "X-MS-Migration": "True"}, "connectparams": connect}]});
                    ws.send(Message::text(format!("5:::{auth}"))).await.map_err(lost)?;
                    let active = json!({"name": "user.activity", "args": [{"state": "active", "cv": "uschooluschooluschool1.0.1"}]});
                    ws.send(numbered(active)).await.map_err(lost)?;
                    ms.register(&surl).await?;
                    tracing::info!("trouter connected");
                } else if let Some(req) = frame.strip_prefix("3:::") {
                    let Ok(req) = serde_json::from_str::<Value>(req) else { continue };
                    let reply = json!({"id": req["id"], "status": 200, "body": "", "headers": {"MS-CV": "uschool.0",
                        "trouter-request": req["headers"]["trouter-request"], "trouter-client": "{\"cd\":0}"}});
                    ws.send(Message::text(format!("3:::{reply}"))).await.map_err(lost)?;
                    let event: Option<Value> = serde_json::from_str(&show(&req["body"])).ok();
                    tracing::debug!("trouter {}: {}", show(&req["url"]).rsplit('/').next().unwrap_or_default(),
                        event.as_ref().map(|e| show(&e["resourceType"])).unwrap_or_default());
                    if show(&req["url"]).ends_with("/messaging")
                        && let Some(id) = event.as_ref().and_then(changed_chat)
                    {
                        if pending.is_empty() {
                            due = Instant::now() + GATHER;
                        }
                        pending.insert(id);
                    }
                }
            }
            () = sleep_until(due), if !pending.is_empty() => {
                let Some(ms) = this.upgrade() else { return Ok(()) };
                let _ = ms.chat_changes.send(pending.drain().collect());
            }
            _ = ping.tick() => {
                let Some(ms) = this.upgrade() else { return Ok(()) };
                if !listened(&ms) {
                    let _ = ws.close(None).await;
                    return Ok(());
                }
                ws.send(numbered(json!({"name": "ping"}))).await.map_err(lost)?;
            }
            _ = renew.tick() => {
                let Some(ms) = this.upgrade() else { return Ok(()) };
                ms.register(&surl).await?;
            }
        }
    }
}

/// The conversation a Trouter event is about, for new or changed messages and changed conversations.
fn changed_chat(event: &Value) -> Option<String> {
    if event["type"] != "EventMessage" {
        return None;
    }
    let resource = &event["resource"];
    let id = match event["resourceType"].as_str()? {
        "NewMessage" | "MessageUpdate" => text(&resource["conversationLink"])?.rsplit('/').next()?,
        "ConversationUpdate" | "ThreadUpdate" => text(&resource["id"])?,
        _ => return None,
    };
    Some(id.to_owned())
}

/// `chats` events with the ids of the conversations that changed.
pub fn chat_events(ms: &Microsoft) -> impl Stream<Item = Event> + use<> {
    stream::unfold(ms.chat_changes(), |mut changes| async move {
        // A listener that fell behind gets an empty list: everything may have changed.
        let ids = match changes.recv().await {
            Ok(ids) => ids,
            Err(broadcast::error::RecvError::Lagged(_)) => vec![],
            Err(broadcast::error::RecvError::Closed) => return None,
        };
        Some((Event::default().event("chats").json_data(&ids).ok()?, changes))
    })
}
