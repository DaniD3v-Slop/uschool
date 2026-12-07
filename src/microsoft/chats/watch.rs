//! Watches the chat list while a browser listens, so browsers are told about new messages instead of polling
//! (AI-written).

use std::{
    collections::HashMap,
    sync::{Arc, atomic::Ordering},
    time::Duration,
};

use axum::response::sse::Event;
use futures_util::{Stream, stream};
use tokio::sync::watch;

use super::super::{Microsoft, show};
use crate::error::Result;

/// The newest message and the read state of each conversation.
pub type Versions = Arc<HashMap<String, String>>;

/// One call to the chat service, which allows 20 in 10 seconds.
const EVERY: Duration = Duration::from_secs(15);

impl Microsoft {
    /// Changes of the chat list. The first listener starts a poll of the chat service, the last one leaving stops it.
    fn chat_changes(&self) -> watch::Receiver<Versions> {
        let changes = self.chat_versions.subscribe();
        if !self.chat_watching.swap(true, Ordering::AcqRel) {
            tokio::spawn(watch(self.this.clone()));
        }
        changes
    }

    async fn versions(&self) -> Result<HashMap<String, String>> {
        let d = self.conversations().await?;
        Ok(d["conversations"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|c| {
                let version =
                    format!("{}|{}", show(&c["lastMessage"]["id"]), show(&c["properties"]["consumptionhorizon"]));
                (show(&c["id"]), version)
            })
            .collect())
    }
}

async fn watch(this: std::sync::Weak<Microsoft>) {
    loop {
        let Some(ms) = this.upgrade() else { return };
        if ms.chat_versions.receiver_count() == 0 {
            ms.chat_watching.store(false, Ordering::Release);
            // a listener that came meanwhile saw the poll running
            if ms.chat_versions.receiver_count() == 0 || ms.chat_watching.swap(true, Ordering::AcqRel) {
                return;
            }
        }
        match ms.versions().await {
            Ok(now) => {
                ms.chat_versions.send_if_modified(|v| {
                    let changed = **v != now;
                    if changed {
                        *v = Arc::new(now);
                    }
                    changed
                });
            }
            Err(e) => tracing::debug!("watching the chats failed: {e}"),
        }
        drop(ms);
        tokio::time::sleep(EVERY).await;
    }
}

/// `chats` events with the ids of the conversations that got a message or were read elsewhere.
pub fn chat_events(ms: &Microsoft) -> impl Stream<Item = Event> + use<> {
    let changes = ms.chat_changes();
    let seen = changes.borrow().clone();
    stream::unfold((changes, seen), |(mut changes, mut seen)| async move {
        loop {
            changes.changed().await.ok()?;
            let now = changes.borrow_and_update().clone();
            let ids: Vec<&String> = now.iter().filter(|(id, v)| seen.get(*id) != Some(*v)).map(|(id, _)| id).collect();
            // the first poll only sets what is known
            if seen.is_empty() || ids.is_empty() {
                seen = now;
                continue;
            }
            let event = Event::default().event("chats").json_data(&ids).ok()?;
            return Some((event, (changes, now)));
        }
    })
}
