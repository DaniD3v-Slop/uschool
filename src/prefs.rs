//! Own display names and hidden flags for teams and channels (table `team_prefs`, AI-written). Microsoft never sees
//! them. Keys are team ids (GUID) and channel ids (19:...@thread.tacv2); the two never collide.

use std::{
    collections::{HashMap, HashSet},
    sync::LazyLock,
};

use regex::Regex;
use serde::Deserialize;

use crate::{
    db::{Db, UserId},
    error::{Result, truncate},
};

pub static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9:@._\-]{10,200}$").expect("static regex"));

/// One user's prefs, read once per listing.
#[derive(Default)]
pub struct Prefs {
    names: HashMap<String, String>,
    hidden: HashSet<String>,
}

/// `name`: the own name, empty or null puts Microsoft's back. `hidden`: true or false. Absent fields stay.
#[derive(Deserialize)]
pub struct Change {
    #[serde(default, deserialize_with = "present")]
    name: Option<Option<String>>,
    hidden: Option<bool>,
}

fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

impl Prefs {
    pub fn load(db: &Db, user: UserId) -> Result<Self> {
        db.with(|c| {
            let mut prefs = Self::default();
            let mut rows = c.prepare_cached("SELECT item, name, hidden FROM team_prefs WHERE user_id = ?1")?;
            for row in rows.query_map([user], |r| Ok((r.get::<_, String>(0)?, r.get(1)?, r.get(2)?)))? {
                let (item, name, hidden): (String, Option<String>, bool) = row?;
                if let Some(name) = name {
                    prefs.names.insert(item.clone(), name);
                }
                if hidden {
                    prefs.hidden.insert(item);
                }
            }
            Ok(prefs)
        })
    }

    pub fn any_set(&self) -> bool {
        !self.names.is_empty() || !self.hidden.is_empty()
    }

    pub fn name(&self, item: &str, default: &str) -> String {
        self.names.get(item).map_or(default, String::as_str).to_owned()
    }

    pub fn hidden(&self, item: &str) -> bool {
        self.hidden.contains(item)
    }
}

pub fn update(db: &Db, user: UserId, item: &str, change: Change) -> Result<()> {
    let rename = change.name.is_some();
    let name = change.name.flatten().map(|n| truncate(n.trim().to_owned(), 80)).filter(|n| !n.is_empty());
    db.with(|c| {
        c.execute(
            "INSERT INTO team_prefs (user_id, item, name, hidden) VALUES (?1, ?2, ?3, coalesce(?4, 0))
             ON CONFLICT DO UPDATE SET name = iif(?5, excluded.name, name), hidden = coalesce(?4, hidden)",
            (user, item, name, change.hidden, rename),
        )?;
        c.execute(
            "DELETE FROM team_prefs WHERE user_id = ?1 AND item = ?2 AND name IS NULL AND hidden = 0",
            (user, item),
        )
    })?;
    Ok(())
}
