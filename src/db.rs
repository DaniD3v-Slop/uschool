//! The SQLite database DATA_DIR/school.db (AI-written). One connection behind a mutex: every query is a short indexed
//! lookup, so it runs inline on the async workers. The schema lives in `migrations/`, applied on start.

use std::{
    fs::OpenOptions,
    os::unix::fs::OpenOptionsExt,
    path::Path,
    sync::{LazyLock, Mutex},
    time::Duration,
};

use rusqlite::{
    Connection, OptionalExtension, ToSql,
    types::{FromSql, FromSqlResult, ToSqlOutput, ValueRef},
};
use rusqlite_migration::{M, Migrations};
use serde::{Serialize, de::DeserializeOwned};

use crate::error::{Error, Result};

static MIGRATIONS: LazyLock<Migrations> = LazyLock::new(|| {
    Migrations::new(vec![
        M::up(include_str!("../migrations/0001_users.sql")),
        M::up(include_str!("../migrations/0002_untis.sql")),
        M::up(include_str!("../migrations/0003_moodle.sql")),
        M::up(include_str!("../migrations/0004_books.sql")),
        M::up(include_str!("../migrations/0005_stateless_logins.sql")),
        M::up(include_str!("../migrations/0006_item_prefs.sql")),
        M::up(include_str!("../migrations/0007_book_page_count.sql")),
    ])
});

/// A row of `users`: whose data a request reads and writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct UserId(pub i64);

impl ToSql for UserId {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        self.0.to_sql()
    }
}

impl FromSql for UserId {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        i64::column_result(value).map(Self)
    }
}

pub struct Db(Mutex<Connection>);

/// Seconds since the epoch, the unit of every `*_at` column.
pub fn now() -> i64 {
    jiff::Timestamp::now().as_second()
}

impl Db {
    pub fn open(path: &Path) -> Result<Self, Box<dyn std::error::Error>> {
        // Created private before SQLite opens it; SQLite gives its -wal and -shm files the same mode.
        OpenOptions::new().create(true).append(true).mode(0o600).open(path)?;
        let mut conn = Connection::open(path)?;
        conn.pragma_update_and_check(None, "journal_mode", "WAL", |_| Ok(()))?;
        conn.pragma_update(None, "foreign_keys", true)?;
        // With WAL, NORMAL never corrupts; a power cut can only lose the last commits.
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.busy_timeout(Duration::from_secs(5))?;
        MIGRATIONS.to_latest(&mut conn)?;
        Ok(Self(Mutex::new(conn)))
    }

    pub fn with<T>(&self, f: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Result<T> {
        Ok(f(&self.0.lock().expect("db lock"))?)
    }

    /// The stored login of `service` (a `logins.service` value).
    pub fn login<T: DeserializeOwned>(&self, user: UserId, service: &str) -> Result<Option<T>> {
        let data: Option<String> = self.with(|c| {
            c.query_row("SELECT data FROM logins WHERE user_id = ?1 AND service = ?2", (user, service), |r| r.get(0))
                .optional()
        })?;
        data.map(|d| serde_json::from_str(&d).map_err(|e| Error::Internal(std::io::Error::other(e)))).transpose()
    }

    pub fn set_login(&self, user: UserId, service: &str, data: &impl Serialize) -> Result<()> {
        let data = serde_json::to_string(data).expect("logins serialize");
        self.with(|c| {
            c.execute(
                "INSERT INTO logins (user_id, service, data) VALUES (?1, ?2, ?3)
                 ON CONFLICT DO UPDATE SET data = excluded.data",
                (user, service, data),
            )
        })?;
        Ok(())
    }

    pub fn delete_login(&self, user: UserId, service: &str) -> Result<()> {
        self.with(|c| c.execute("DELETE FROM logins WHERE user_id = ?1 AND service = ?2", (user, service)))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn item_prefs_keep_the_team_and_channel_prefs() {
        let mut c = Connection::open_in_memory().unwrap();
        MIGRATIONS.to_version(&mut c, 5).unwrap();
        c.execute_batch(
            "INSERT INTO users VALUES (1, 'i', 's', 0);
             INSERT INTO team_prefs VALUES (1, '0f3c-team', 'Mathe', 0), (1, '19:c@thread.tacv2', NULL, 1);",
        )
        .unwrap();

        MIGRATIONS.to_latest(&mut c).unwrap();
        let rows: Vec<(String, String, Option<String>, bool)> = c
            .prepare("SELECT kind, item, name, hidden FROM item_prefs ORDER BY item")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(
            rows,
            [
                ("team".into(), "0f3c-team".into(), Some("Mathe".into()), false),
                ("channel".into(), "19:c@thread.tacv2".into(), None, true),
            ]
        );
    }

    #[test]
    fn page_count_follows_the_pages() {
        let mut c = Connection::open_in_memory().unwrap();
        MIGRATIONS.to_version(&mut c, 6).unwrap();
        c.execute_batch(
            r#"INSERT INTO users VALUES (1, 'i', 's', 0);
               INSERT INTO books (user_id, id, code, title, publisher, state, pages)
               VALUES (1, 7, 'B', 'T', 'P', 'ready', '[{"label":"1"},{"label":"2"}]');"#,
        )
        .unwrap();

        MIGRATIONS.to_latest(&mut c).unwrap();
        let count = |c: &Connection| c.query_row("SELECT page_count FROM books", [], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!(count(&c), 2);
        c.execute("UPDATE books SET pages = '[{}]'", []).unwrap();
        assert_eq!(count(&c), 1);
        c.execute(
            "INSERT INTO books (user_id, id, code, title, publisher, state) VALUES (1, 8, 'C', 'U', 'P', 'loading')",
            [],
        )
        .unwrap();
        assert_eq!(c.query_row("SELECT page_count FROM books WHERE id = 8", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    }
}
