//! People of the school directory and recent contacts, and new chats with them (AI-written).

use std::sync::LazyLock;

use percent_encoding::{NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use regex::Regex;
use reqwest::{Method, header};
use serde::Serialize;
use serde_json::{Value, json};
use utoipa::ToSchema;

use super::{Capped, Microsoft, join, show, text};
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

#[derive(Serialize, ToSchema)]
#[schema(as = microsoft::Person)]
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
    /// People matching `q`, best first; none for less than two characters.
    pub async fn people(&self, q: &str) -> Result<Vec<Person>> {
        if q.trim().chars().count() < 2 {
            return Ok(Vec::new());
        }

        // One quoted phrase: Graph reads hyphens and quotes as search syntax otherwise.
        let phrase = truncate(q.replace(['"', '\\'], " ").split_whitespace().collect::<Vec<_>>().join(" "), 60);
        let q = utf8_percent_encode(&format!("\"{phrase}\""), NON_ALPHANUMERIC).to_string();
        let query = format!("$search={q}&$top=10&$select=id,displayName,scoredEmailAddresses,personType");
        let d: Value = self.graph(self.graph_url(&["me", "people"], Some(&query))).await?;
        let prefs = Prefs::load(&self.db, self.user).await?;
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
    /// Graph's `POST /chats` needs a scope the Teams token lacks, so this goes through the chat service as Teams does.
    pub async fn open_chat(&self, members: &[String]) -> Result<String> {
        if members.is_empty() || members.len() > MAX_MEMBERS || !members.iter().all(|m| USER_ID.is_match(m)) {
            return Err(Error::bad("Pick 1 to 20 people of the school"));
        }

        let me = self.me().await?.id;
        let member = |id: &str, role| json!({"id": format!("8:orgid:{id}"), "role": role});
        let all: Vec<Value> =
            std::iter::once(member(&me, "Admin")).chain(members.iter().map(|m| member(m, "User"))).collect();
        let mut properties = json!({"threadType": "chat", "chatFilesIndexId": "2"});
        if members.len() == 1 {
            properties["fixedRoster"] = "true".into();
            properties["uniquerosterthread"] = "true".into();
        }

        // A new thread answers with its address; an existing one redirects to itself, which names it.
        let body = json!({"members": all, "properties": properties});
        let res = self.chat(Method::POST, |b| Ok(join(b, &["v1", "threads"], None)), Some(body)).await?;
        let location = res.headers().get(header::LOCATION).and_then(|l| l.to_str().ok()).map(str::to_owned);
        let id = match location {
            Some(l) => l.rsplit('/').next().map(|id| percent_decode_str(id).decode_utf8_lossy().into_owned()),
            None => res.json_capped::<Value>().await.ok().and_then(|d| text(&d["id"]).map(str::to_owned)),
        };
        id.filter(|id| id.starts_with("19:")).ok_or_else(|| Error::upstream(Service::Microsoft, 502, "No chat id"))
    }
}

/// The school account with exactly a given name.
#[derive(Clone)]
pub struct Named {
    pub id: String,
    pub address: String,
}

impl Microsoft {
    /// For each full name the one account on the own school's mail domain with exactly that name, forename or surname
    /// first, else none.
    pub async fn named(&self, names: &[String]) -> Result<Vec<Option<Named>>> {
        let Some(domain) = self.me().await?.mail.and_then(|m| m.rsplit_once('@').map(|(_, d)| d.to_lowercase())) else {
            return Ok(vec![None; names.len()]);
        };

        let mut out = Vec::with_capacity(names.len());
        for chunk in names.chunks(20) {
            let requests: Vec<Value> = chunk
                .iter()
                .enumerate()
                .map(|(n, name)| {
                    let rev = name.rsplit_once(' ').map(|(f, l)| format!("{l} {f}")).unwrap_or_default();
                    let filter = format!("displayName eq '{}' or displayName eq '{}'", name.replace('\'', "''"), rev.replace('\'', "''"));
                    let filter = utf8_percent_encode(&filter, NON_ALPHANUMERIC);
                    json!({"id": n.to_string(), "method": "GET", "url": format!("/users?$filter={filter}&$select=id,mail&$top=10")})
                })
                .collect();
            let res = self.bearer(Method::POST, self.graph_url(&["$batch"], None)).await?;
            let body: Value = res.json(&json!({"requests": requests})).send().await?.json_capped().await?;

            let mut found = vec![None; chunk.len()];
            for r in body["responses"].as_array().into_iter().flatten() {
                let Some(slot) = r["id"].as_str().and_then(|i| i.parse::<usize>().ok()).and_then(|i| found.get_mut(i))
                else {
                    continue;
                };
                if r["status"] != 200 {
                    tracing::warn!(status = %r["status"], code = %r["body"]["error"]["code"], "directory lookup failed");
                    continue;
                }
                let hits: Vec<Named> = r["body"]["value"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|u| {
                        Some(Named { id: u["id"].as_str()?.to_owned(), address: u["mail"].as_str()?.to_owned() })
                    })
                    .filter(|u| u.address.rsplit_once('@').is_some_and(|(_, d)| d.eq_ignore_ascii_case(&domain)))
                    .collect();
                if let [one] = &hits[..] {
                    *slot = Some(one.clone());
                }
            }
            out.extend(found);
        }
        Ok(out)
    }
}
