//! Own names, hidden flags and own order for the website's lists (table `item_prefs`, AI-written). The school
//! services never see them.

use std::{collections::HashMap, sync::LazyLock};

use axum::{extract::State, http::StatusCode};
use deadpool_postgres::Transaction;
use regex::Regex;
use serde::Deserialize;
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{
    App,
    db::{Db, UserId},
    error::{Error, Result, truncate},
    extract::{Json, Path},
};

/// Per user and list; far more than a school's chats, courses or books.
const MAX_ROWS: i64 = 5000;

static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9:@._\-]{1,200}$").expect("static regex"));

/// The lists that take prefs.
#[derive(Deserialize, ToSchema, Clone, Copy, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Channel,
    Chat,
    /// Teams teams and Moodle courses in one list: `teams:{team}` or `moodle:{course}`.
    Course,
    Book,
    /// A user of the school directory by object id; the own name shows in chat titles and as sender.
    Person,
    /// A Teams or Moodle assignment by task id.
    Task,
}

const KINDS: [(Kind, &str); 6] = [
    (Kind::Channel, "channel"),
    (Kind::Chat, "chat"),
    (Kind::Course, "course"),
    (Kind::Book, "book"),
    (Kind::Person, "person"),
    (Kind::Task, "task"),
];

impl Kind {
    /// The `item_prefs.kind` value.
    fn name(self) -> &'static str {
        KINDS.iter().find(|(k, _)| *k == self).map(|(_, s)| *s).expect("every kind is listed")
    }
}

struct Pref {
    name: Option<String>,
    hidden: bool,
    position: Option<i64>,
}

/// One user's prefs, read once per listing.
#[derive(Default)]
pub struct Prefs(HashMap<Kind, HashMap<String, Pref>>);

/// `name`: the own name, empty or null puts the service's back. `hidden`: true or false. Absent fields stay.
#[derive(Deserialize, ToSchema)]
pub struct Change {
    #[serde(default, deserialize_with = "present")]
    name: Option<Option<String>>,
    hidden: Option<bool>,
}

fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

/// One list in its new order: a team's channels, or all items of the other kinds.
#[derive(Deserialize, ToSchema)]
pub struct Order {
    order: Vec<String>,
}

impl Prefs {
    pub async fn load(db: &Db, user: UserId) -> Result<Self> {
        let sql = "SELECT kind, item, name, hidden, position FROM item_prefs WHERE user_id = $1";
        let mut prefs = Self::default();
        for r in db.conn().await?.query(sql, &[&user]).await? {
            let Some(&(kind, _)) = KINDS.iter().find(|(_, n)| *n == r.get::<_, &str>(0)) else { continue };
            let pref = Pref { name: r.get(2), hidden: r.get(3), position: r.get(4) };
            prefs.0.entry(kind).or_default().insert(r.get(1), pref);
        }
        Ok(prefs)
    }

    pub fn has(&self, kind: Kind) -> bool {
        self.0.contains_key(&kind)
    }

    fn get(&self, kind: Kind, item: &str) -> Option<&Pref> {
        self.0.get(&kind)?.get(item)
    }

    pub fn name(&self, kind: Kind, item: &str, default: &str) -> String {
        self.get(kind, item).and_then(|p| p.name.as_deref()).unwrap_or(default).to_owned()
    }

    pub fn hidden(&self, kind: Kind, item: &str) -> bool {
        self.get(kind, item).is_some_and(|p| p.hidden)
    }

    /// Ordered items first in their order; the rest keep theirs (the sort is stable).
    pub fn sort<T, K: AsRef<str>>(&self, kind: Kind, items: &mut [T], id: impl Fn(&T) -> K) {
        items
            .sort_by_cached_key(|t| self.get(kind, id(t).as_ref()).and_then(|p| p.position).map_or((1, 0), |p| (0, p)));
    }
}

pub fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new().routes(routes!(set_order)).routes(routes!(set_pref))
}

/// Sets or clears an item's own name and hidden flag.
#[utoipa::path(
    put,
    path = "/api/v1/prefs/{kind}/{item}",
    params(("kind" = inline(Kind), Path), ("item" = String, Path)),
    request_body = Change,
    responses((status = 204, description = "Saved"))
)]
async fn set_pref(
    State(app): State<App>,
    user: UserId,
    Path((kind, item)): Path<(Kind, String)>,
    Json(change): Json<Change>,
) -> Result<StatusCode> {
    if !ID.is_match(&item) {
        return Err(Error::bad_id());
    }
    let rename = change.name.is_some();
    let name = change.name.flatten().map(|n| truncate(n.trim().to_owned(), 80)).filter(|n| !n.is_empty());
    let mut c = app.db.conn().await?;
    let tx = c.transaction().await?;
    tx.execute(
        "INSERT INTO item_prefs AS p (user_id, kind, item, name, hidden) VALUES ($1, $2, $3, $4, coalesce($5, false))
         ON CONFLICT (user_id, kind, item) DO UPDATE
         SET name = CASE WHEN $6 THEN excluded.name ELSE p.name END, hidden = coalesce($5, p.hidden)",
        &[&user, &kind.name(), &item, &name, &change.hidden, &rename],
    )
    .await?;
    forget_empty(&tx, user).await?;
    let fits = commit_if_fits(tx, user, kind).await?;
    if fits { Ok(StatusCode::NO_CONTENT) } else { Err(too_many()) }
}

/// The given items get positions in the given order; items left out keep theirs.
#[utoipa::path(
    put,
    path = "/api/v1/prefs/{kind}",
    params(("kind" = inline(Kind), Path)),
    request_body = Order,
    responses((status = 204, description = "Saved"))
)]
async fn set_order(
    State(app): State<App>,
    user: UserId,
    Path(kind): Path<Kind>,
    Json(Order { order }): Json<Order>,
) -> Result<StatusCode> {
    if order.len() > 1000 || !order.iter().all(|i| ID.is_match(i)) {
        return Err(Error::bad_id());
    }
    let mut c = app.db.conn().await?;
    let tx = c.transaction().await?;
    let set = tx
        .prepare(
            "INSERT INTO item_prefs (user_id, kind, item, position) VALUES ($1, $2, $3, $4)
             ON CONFLICT (user_id, kind, item) DO UPDATE SET position = excluded.position",
        )
        .await?;
    for (i, item) in order.iter().enumerate() {
        tx.execute(&set, &[&user, &kind.name(), item, &(i as i64)]).await?;
    }
    let fits = commit_if_fits(tx, user, kind).await?;
    if fits { Ok(StatusCode::NO_CONTENT) } else { Err(too_many()) }
}

/// Commits unless the list now has more than MAX_ROWS rows; then nothing of the change stays.
async fn commit_if_fits(tx: Transaction<'_>, user: UserId, kind: Kind) -> Result<bool> {
    let sql = "SELECT count(*) FROM item_prefs WHERE user_id = $1 AND kind = $2";
    let rows: i64 = tx.query_one(sql, &[&user, &kind.name()]).await?.get(0);
    let fits = rows <= MAX_ROWS;
    if fits {
        tx.commit().await?;
    }
    Ok(fits)
}

fn too_many() -> Error {
    Error::bad(format!("More than {MAX_ROWS} saved names, hidden items or positions in this list"))
}

async fn forget_empty(tx: &Transaction<'_>, user: UserId) -> Result<u64> {
    let sql = "DELETE FROM item_prefs WHERE user_id = $1 AND name IS NULL AND NOT hidden AND position IS NULL";
    Ok(tx.execute(sql, &[&user]).await?)
}
