//! Own names, hidden flags and own order for the website's lists (table `item_prefs`, AI-written). The school
//! services never see them.

use std::{collections::HashMap, sync::LazyLock};

use axum::{extract::State, http::StatusCode};
use regex::Regex;
use rusqlite::{
    Connection, ToSql,
    types::{FromSql, FromSqlError, FromSqlResult, ToSqlOutput, ValueRef},
};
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

impl ToSql for Kind {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(KINDS.iter().find(|(k, _)| k == self).map(|(_, s)| *s).expect("every kind is listed").into())
    }
}

impl FromSql for Kind {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        let s = value.as_str()?;
        KINDS.iter().find(|(_, n)| *n == s).map(|(k, _)| *k).ok_or(FromSqlError::InvalidType)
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
    pub fn load(db: &Db, user: UserId) -> Result<Self> {
        db.read(|c| {
            let mut prefs = Self::default();
            let mut rows =
                c.prepare_cached("SELECT kind, item, name, hidden, position FROM item_prefs WHERE user_id = ?1")?;
            for row in rows.query_map([user], |r| {
                Ok((r.get(0)?, r.get(1)?, Pref { name: r.get(2)?, hidden: r.get(3)?, position: r.get(4)? }))
            })? {
                let (kind, item, pref): (Kind, String, Pref) = row?;
                prefs.0.entry(kind).or_default().insert(item, pref);
            }
            Ok(prefs)
        })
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
    let fits = app.db.write(|c| {
        let tx = c.unchecked_transaction()?;
        tx.execute(
            "INSERT INTO item_prefs (user_id, kind, item, name, hidden) VALUES (?1, ?2, ?3, ?4, coalesce(?5, 0))
             ON CONFLICT DO UPDATE SET name = iif(?6, excluded.name, name), hidden = coalesce(?5, hidden)",
            (user, kind, &item, name, change.hidden, rename),
        )?;
        forget_empty(&tx, user)?;
        commit_if_fits(tx, user, kind)
    })?;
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
    let fits = app.db.write(|c| {
        let tx = c.unchecked_transaction()?;
        let mut set = tx.prepare(
            "INSERT INTO item_prefs (user_id, kind, item, position) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT DO UPDATE SET position = excluded.position",
        )?;
        for (i, item) in order.iter().enumerate() {
            set.execute((user, kind, item, i as i64))?;
        }
        drop(set);
        commit_if_fits(tx, user, kind)
    })?;
    if fits { Ok(StatusCode::NO_CONTENT) } else { Err(too_many()) }
}

/// Commits unless the list now has more than MAX_ROWS rows; then nothing of the change stays.
fn commit_if_fits(tx: rusqlite::Transaction, user: UserId, kind: Kind) -> rusqlite::Result<bool> {
    let rows: i64 =
        tx.query_row("SELECT count(*) FROM item_prefs WHERE user_id = ?1 AND kind = ?2", (user, kind), |r| r.get(0))?;
    let fits = rows <= MAX_ROWS;
    if fits {
        tx.commit()?;
    }
    Ok(fits)
}

fn too_many() -> Error {
    Error::bad(format!("More than {MAX_ROWS} saved names, hidden items or positions in this list"))
}

fn forget_empty(c: &Connection, user: UserId) -> rusqlite::Result<usize> {
    c.execute("DELETE FROM item_prefs WHERE user_id = ?1 AND name IS NULL AND hidden = 0 AND position IS NULL", [user])
}
