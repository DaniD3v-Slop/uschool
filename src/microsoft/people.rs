//! People of the school directory and recent contacts, and new chats with them (AI-written).

use std::sync::LazyLock;

use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use regex::Regex;
use reqwest::Method;
use serde::Serialize;
use serde_json::{Value, json};

use super::{Microsoft, check, show, text};
use crate::{
    error::{Error, Result, Service, truncate},
    prefs::{Kind, Prefs},
};

/// A user object id of the school directory.
static USER_ID: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$").expect("static regex")
});

/// The most members a new chat takes besides oneself.
const MAX_MEMBERS: usize = 20;

#[derive(Serialize)]
pub struct Person {
    pub id: String,
    /// The own name, else the directory's.
    pub name: String,
    pub original: String,
    pub hidden: bool,
    pub address: Option<String>,
    /// A school account: chats can be opened with it.
    pub user: bool,
}

impl Microsoft {
    /// People matching `q`, best first.
    pub async fn people(&self, q: &str) -> Result<Vec<Person>> {
        // One quoted phrase: Graph reads hyphens and quotes as search syntax otherwise.
        let phrase = truncate(q.replace(['"', '\\'], " ").split_whitespace().collect::<Vec<_>>().join(" "), 60);
        let q = utf8_percent_encode(&format!("\"{phrase}\""), NON_ALPHANUMERIC).to_string();
        let query = format!("$search={q}&$top=10&$select=id,displayName,scoredEmailAddresses,personType");
        let d: Value = self.graph(self.graph_url(&["me", "people"], Some(&query))).await?;
        let prefs = Prefs::load(&self.db, self.user)?;
        Ok(d["value"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| {
                let address = p["scoredEmailAddresses"].as_array()?.iter().find_map(|e| text(&e["address"]));
                let user = p["personType"]["subclass"] == "OrganizationUser";
                let id = show(&p["id"]);
                let original = text(&p["displayName"]).or(address)?.to_owned();
                (user || address.is_some()).then(|| Person {
                    name: prefs.name(Kind::Person, &id, &original),
                    hidden: prefs.hidden(Kind::Person, &id),
                    original,
                    address: address.map(str::to_owned),
                    user,
                    id,
                })
            })
            .collect())
    }

    /// The chat with `members` (user ids): the existing one-to-one chat with one person, else a new group chat.
    pub async fn open_chat(&self, members: &[String]) -> Result<String> {
        if members.is_empty() || members.len() > MAX_MEMBERS || !members.iter().all(|m| USER_ID.is_match(m)) {
            return Err(Error::bad("Pick 1 to 20 people of the school"));
        }

        let me = self.me().await?.id;
        let member = |id: &str| {
            json!({
                "@odata.type": "#microsoft.graph.aadUserConversationMember",
                "roles": ["owner"],
                "user@odata.bind": format!("{}users('{id}')", self.up.graph),
            })
        };
        let kind = if members.len() == 1 { "oneOnOne" } else { "group" };
        let all: Vec<Value> =
            std::iter::once(me.as_str()).chain(members.iter().map(String::as_str)).map(member).collect();
        let req = self.bearer(Method::POST, self.graph_url(&["chats"], None)).await?;
        let chat: Value =
            check(req.json(&json!({"chatType": kind, "members": all})).send().await?).await?.json().await?;
        text(&chat["id"]).map(str::to_owned).ok_or_else(|| Error::upstream(Service::Microsoft, 502, "No chat id"))
    }
}
