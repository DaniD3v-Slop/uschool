//! The SQLite database DATA_DIR/school.db (AI-written). One writer behind a mutex and a few read-only connections,
//! which WAL lets read while the writer writes. Queries are short indexed lookups and run inline on the async workers;
//! the book search runs on a blocking thread. The schema lives in `migrations/`, applied on start.

use std::{
    fs::OpenOptions,
    os::unix::fs::OpenOptionsExt,
    path::Path,
    sync::{Condvar, LazyLock, Mutex},
    time::Duration,
};

use rusqlite::{
    Connection, OpenFlags, OptionalExtension, ToSql,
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
        M::up(include_str!("../migrations/0008_one_course_list.sql")),
        M::up(include_str!("../migrations/0009_person_prefs.sql")),
        M::up(include_str!("../migrations/0010_oauth.sql")),
        M::up(include_str!("../migrations/0011_accounts.sql")),
        M::up(include_str!("../migrations/0012_moodle_web_refused.sql")),
        M::up(include_str!("../migrations/0013_search.sql")),
        M::up(include_str!("../migrations/0014_task_prefs.sql")),
        M::up(include_str!("../migrations/0015_chunk_page.sql")),
        M::up(include_str!("../migrations/0016_reread_empty_docs.sql")),
        M::up(include_str!("../migrations/0017_index_retry.sql")),
        M::up(include_str!("../migrations/0018_text_hash.sql")),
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

pub struct Db {
    writer: Mutex<Connection>,
    readers: Mutex<Vec<Connection>>,
    returned: Condvar,
}

const READERS: usize = 4;

/// Puts a reader back, also when the query panicked.
struct Reader<'a> {
    db: &'a Db,
    conn: Option<Connection>,
}

impl Drop for Reader<'_> {
    fn drop(&mut self) {
        if let Some(c) = self.conn.take() {
            self.db.readers.lock().expect("db lock").push(c);
            self.db.returned.notify_one();
        }
    }
}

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

        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let readers = (0..READERS).map(|_| Connection::open_with_flags(path, flags)).collect::<Result<_, _>>()?;
        Ok(Self { writer: Mutex::new(conn), readers: Mutex::new(readers), returned: Condvar::new() })
    }

    pub fn write<T>(&self, f: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Result<T> {
        Ok(f(&self.writer.lock().expect("db lock"))?)
    }

    /// Runs `f` on a read-only connection; writes there fail. Sees every write that returned before.
    pub fn read<T>(&self, f: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Result<T> {
        let mut idle = self.readers.lock().expect("db lock");
        let conn = loop {
            match idle.pop() {
                Some(c) => break c,
                None => idle = self.returned.wait(idle).expect("db lock"),
            }
        };
        drop(idle);
        let reader = Reader { db: self, conn: Some(conn) };
        Ok(f(reader.conn.as_ref().expect("taken on drop"))?)
    }

    /// The stored login of `service` (a `logins.service` value).
    pub fn login<T: DeserializeOwned>(&self, user: UserId, service: &str) -> Result<Option<T>> {
        let data: Option<String> = self.read(|c| {
            c.query_row("SELECT data FROM logins WHERE user_id = ?1 AND service = ?2", (user, service), |r| r.get(0))
                .optional()
        })?;
        data.map(|d| serde_json::from_str(&d).map_err(|e| Error::Internal(std::io::Error::other(e)))).transpose()
    }

    pub fn set_login(&self, user: UserId, service: &str, data: &impl Serialize) -> Result<()> {
        let data = serde_json::to_string(data).expect("logins serialize");
        self.write(|c| {
            c.execute(
                "INSERT INTO logins (user_id, service, data) VALUES (?1, ?2, ?3)
                 ON CONFLICT DO UPDATE SET data = excluded.data",
                (user, service, data),
            )
        })?;
        Ok(())
    }

    pub fn delete_login(&self, user: UserId, service: &str) -> Result<()> {
        self.write(|c| c.execute("DELETE FROM logins WHERE user_id = ?1 AND service = ?2", (user, service)))?;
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
            "INSERT INTO users (id, issuer, subject, created_at) VALUES (1, 'i', 's', 0);
             INSERT INTO team_prefs VALUES (1, '0f3c-team', 'Mathe', 0), (1, '19:c@thread.tacv2', NULL, 1);",
        )
        .unwrap();

        MIGRATIONS.to_version(&mut c, 6).unwrap();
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
    fn teams_join_the_courses_after_them_in_the_own_order() {
        let mut c = Connection::open_in_memory().unwrap();
        MIGRATIONS.to_version(&mut c, 7).unwrap();
        c.execute_batch(
            "INSERT INTO users (id, issuer, subject, created_at) VALUES (1, 'i', 's', 0), (2, 'j', 's', 0);
             INSERT INTO item_prefs VALUES (1, 'course', '7', 'Mathe', 0, 0), (1, 'course', '8', NULL, 0, 1),
                 (1, 'team', 't1', NULL, 1, 0), (2, 'team', 't2', 'Info', 0, NULL), (1, 'book', '7', 'B', 0, NULL);",
        )
        .unwrap();

        MIGRATIONS.to_latest(&mut c).unwrap();
        type Row = (i64, String, String, Option<String>, bool, Option<i64>);
        let rows: Vec<Row> = c
            .prepare("SELECT * FROM item_prefs ORDER BY user_id, kind, position")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(
            rows,
            [
                (1, "book".into(), "7".into(), Some("B".into()), false, None),
                (1, "course".into(), "moodle:7".into(), Some("Mathe".into()), false, Some(0)),
                (1, "course".into(), "moodle:8".into(), None, false, Some(1)),
                (1, "course".into(), "teams:t1".into(), None, true, Some(2)),
                (2, "course".into(), "teams:t2".into(), Some("Info".into()), false, None),
            ]
        );
        assert!(c.execute("INSERT INTO item_prefs (user_id, kind, item) VALUES (1, 'team', 'x')", []).is_err());
    }

    #[test]
    fn readers_see_returned_writes_and_cannot_write() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("school.db")).unwrap();
        db.write(|c| c.execute("INSERT INTO users (id, issuer, subject, created_at) VALUES (1, 'i', 's', 0)", []))
            .unwrap();

        let count = db.read(|c| c.query_row("SELECT count(*) FROM users", [], |r| r.get::<_, i64>(0))).unwrap();
        assert_eq!(count, 1);
        assert!(db.read(|c| c.execute("DELETE FROM users", [])).is_err());
    }

    #[test]
    fn page_count_follows_the_pages() {
        let mut c = Connection::open_in_memory().unwrap();
        MIGRATIONS.to_version(&mut c, 6).unwrap();
        c.execute_batch(
            r#"INSERT INTO users (id, issuer, subject, created_at) VALUES (1, 'i', 's', 0);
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
