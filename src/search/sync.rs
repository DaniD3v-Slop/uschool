//! Keeps a user's index in step with their classes and courses (AI-written). Teams libraries come as Graph delta
//! pages, so a sync after the first fetches only what changed; Moodle lists each course whole. Only new versions of
//! files with text are downloaded, one at a time. Assignments come with their instructions, so they're stored whole.

use std::{collections::HashSet, time::Duration};

use axum::http::StatusCode;
use rusqlite::{Connection, OptionalExtension};
use sha2::{Digest, Sha256};

use super::{
    Status,
    extract::{self, Format, Read},
};
use crate::{
    App,
    db::{Db, UserId, now},
    error::{Code, Error, Result},
    file::{self, FileId, Text},
    mcp::text::plain,
    microsoft::Microsoft,
    moodle::views::FileLink,
    tasks::TaskText,
};

/// On-demand syncs of one user at most this often, in seconds.
const AGAIN: i64 = 600;
/// Characters per chunk, about.
const CHUNK: usize = 2000;
/// The wait before a file that failed to download or extract is tried again, doubled after each failure, in seconds.
const RETRY: i64 = 600;
/// Users who used the app within this many seconds are synced every night.
const ACTIVE: i64 = 14 * 86_400;

/// A file or an assignment as the index holds it.
struct Entry<'a> {
    kind: &'a str,
    id: &'a str,
    title: &'a str,
    mime: &'a str,
    course: &'a str,
    place: &'a str,
    modified: Option<&'a str>,
    version: &'a str,
    size: Option<u64>,
}

/// Starts a sync in the background unless one runs, or one began within [`AGAIN`] (`first`: ever).
pub fn start(app: &App, user: UserId, first: bool) -> Result<bool> {
    let sql = "SELECT synced_at FROM cursors WHERE user_id = ?1 AND source = 'sync'";
    let last: Option<i64> = app.db.read(|c| c.query_row(sql, [user], |r| r.get(0)).optional())?;
    if last.is_some_and(|at| first || now() - at < AGAIN) {
        return Ok(false);
    }
    Ok(launch(app, user, true))
}

/// Runs a sync, or with `full` false only the reading of waiting files, in the background unless one runs.
fn launch(app: &App, user: UserId, full: bool) -> bool {
    if !app.search.running.lock().expect("lock").insert(user) {
        return false;
    }
    let app = app.clone();
    tokio::spawn(async move {
        let done = if full {
            sync(&app, user).await
        } else {
            let _turn = app.search.syncs.acquire().await.expect("never closed");
            index(&app, user).await
        };
        if let Err(e) = done {
            tracing::warn!("search sync of user {}: {e}", user.0);
        }
        app.search.running.lock().expect("lock").remove(&user);
    });
    true
}

/// Every [`RETRY`] seconds from the start, reads the files that wait: those of a sync a restart cut short, and those
/// whose wait after a failure is over.
pub async fn retry(app: App) {
    let mut tick = tokio::time::interval(Duration::from_secs(RETRY as u64));
    loop {
        tick.tick().await;
        let sql = "SELECT DISTINCT user_id FROM items WHERE kind = 'file' AND doc_id IS NULL AND NOT refused
                   AND (retry_at IS NULL OR retry_at <= ?1)";
        let users = app.db.read(|c| c.prepare(sql)?.query_map([now()], |r| r.get(0))?.collect());
        let users: Vec<UserId> = users.unwrap_or_else(|e| {
            tracing::warn!("search retry: {e}");
            vec![]
        });
        for user in users {
            launch(&app, user, false);
        }
    }
}

/// Syncs every recently active user each night at 03:00 UTC.
pub async fn nightly(app: App) {
    loop {
        let wait = (3 * 3600 - now()).rem_euclid(86_400).max(1);
        tokio::time::sleep(Duration::from_secs(wait as u64)).await;
        let sql =
            "SELECT user_id FROM sessions WHERE used_at > ?1 UNION SELECT user_id FROM oauth_grants WHERE used_at > ?1";
        let users = app.db.read(|c| c.prepare(sql)?.query_map([now() - ACTIVE], |r| r.get(0))?.collect());
        let users: Vec<UserId> = users.unwrap_or_else(|e| {
            tracing::warn!("search nightly: {e}");
            vec![]
        });
        for user in users {
            if let Err(e) = start(&app, user, false) {
                tracing::warn!("search nightly: {e}");
            }
        }
    }
}

async fn sync(app: &App, user: UserId) -> Result<()> {
    let _turn = app.search.syncs.acquire().await.expect("never closed");
    app.db.write(|c| stamp(c, user, "sync", None))?;

    let teams = match app.ms.get(user) {
        Ok(ms) => {
            let files = teams(&app.db, user, &ms).await;
            let tasks = async {
                let tasks = ms.task_texts().await?;
                // One that fails is read again next time; the others are read now.
                let mut failed = Ok(());
                for t in assignments(&app.db, user, "teams:", &tasks)? {
                    match ms.instructions(&t.id).await {
                        Ok(text) => {
                            let doc = instructions(&text);
                            app.db.write(|c| store(c, user, &t.id, t.modified.as_deref().unwrap_or_default(), &doc))?;
                        }
                        Err(e) => failed = failed.and(Err(e)),
                    }
                }
                failed
            };
            files.and(tasks.await)
        }
        Err(e) if e.is(Code::NotConnected) => forget(&app.db, user, "teams:"),
        Err(e) => Err(e),
    };
    let moodle = match app.moodle.course_files(user).await {
        Ok(courses) => {
            let files = moodle(&app.db, user, courses);
            let tasks = app.moodle.task_texts(user).await;
            files.and(tasks.and_then(|t| assignments(&app.db, user, "moodle:", &t).map(drop)))
        }
        Err(e) if e.is(Code::NotConnected) => forget(&app.db, user, "moodle:"),
        Err(e) => Err(e),
    };
    let index = index(app, user).await;
    if let Some(v) = &app.search.vectors {
        v.changed();
    }
    teams.and(moodle).and(index)
}

async fn teams(db: &Db, user: UserId, ms: &Microsoft) -> Result<()> {
    let mut kept = vec![];
    for t in ms.teams().await? {
        let course = format!("teams:{}", t.id);
        match team(db, user, ms, &t.id, &course, &t.original).await {
            // A class without a library, or one closed to the user.
            Err(Error::Upstream { status: 403 | 404, .. }) => {}
            r => r?,
        }
        kept.push(course);
    }
    drop_others(db, user, "teams:", &kept)
}

/// Follows the library's delta from the stored link; a full run (the first, or after Graph drops the link) ends by
/// removing the files it didn't see.
async fn team(db: &Db, user: UserId, ms: &Microsoft, team: &str, course: &str, name: &str) -> Result<()> {
    let drive = ms.team_drive(team).await?;
    let sql = "SELECT cursor FROM cursors WHERE user_id = ?1 AND source = ?2";
    let mut link: Option<String> = db.read(|c| c.query_row(sql, (user, course), |r| r.get(0)).optional())?.flatten();
    let mut full = link.is_none();
    let mut seen = HashSet::new();
    loop {
        let page = match ms.changes(&drive, link.as_deref()).await {
            Err(Error::Upstream { status: 410, .. }) if !full => {
                (full, link) = (true, None);
                continue;
            }
            r => r?,
        };
        db.write(|c| {
            let tx = c.unchecked_transaction()?;
            for f in &page.items {
                if f.gone {
                    tx.execute("DELETE FROM items WHERE user_id = ?1 AND ref = ?2", (user, &f.id))?;
                    continue;
                }
                let modified = f.modified.as_deref();
                put(
                    &tx,
                    user,
                    &Entry {
                        kind: "file",
                        id: &f.id,
                        title: &f.name,
                        mime: &f.mime,
                        course,
                        place: name,
                        modified,
                        version: &f.version,
                        size: f.size,
                    },
                )?;
                seen.insert(f.id.clone());
            }
            // A full run starts over when cut off: it must see every file to know which are gone.
            match (&page.done, &page.next) {
                (Some(done), _) => {
                    if full {
                        keep_only(&tx, user, course, &seen)?;
                    }
                    stamp(&tx, user, course, Some(done))?;
                }
                (None, Some(next)) if !full => stamp(&tx, user, course, Some(next))?,
                _ => {}
            }
            tx.commit()
        })?;
        match (page.done, page.next) {
            (None, Some(next)) => link = Some(next),
            _ => return Ok(()),
        }
    }
}

fn moodle(db: &Db, user: UserId, courses: Vec<(i64, String, Result<Vec<FileLink>>)>) -> Result<()> {
    let mut kept = vec![];
    for (id, name, files) in courses {
        let course = format!("moodle:{id}");
        kept.push(course.clone());
        let files = match files {
            Ok(files) => files,
            Err(e) => {
                tracing::warn!("search sync of user {}: {course}: {e}", user.0);
                continue;
            }
        };
        db.write(|c| {
            let tx = c.unchecked_transaction()?;
            let mut seen = HashSet::new();
            for f in &files {
                let version = format!("{}:{}", f.modified.as_deref().unwrap_or(""), f.size);
                let entry = Entry {
                    kind: "file",
                    id: &f.id,
                    title: &f.name,
                    mime: &f.mime,
                    course: &course,
                    place: &name,
                    modified: f.modified.as_deref(),
                    version: &version,
                    size: Some(f.size),
                };
                put(&tx, user, &entry)?;
                seen.insert(f.id.clone());
            }
            keep_only(&tx, user, &course, &seen)?;
            stamp(&tx, user, &course, None)?;
            tx.commit()
        })?;
    }
    drop_others(db, user, "moodle:", &kept)
}

/// An assignment's text.
fn instructions(text: &str) -> Doc {
    let mut doc = Doc::new(text.as_bytes().to_vec(), Text::Plain);
    // Instructions are short: lines tell nothing.
    doc.chunks.iter_mut().for_each(|c| c.at.clear());
    doc
}

/// Replaces the user's assignments with ids of `prefix`; their text is the instructions. Answers the ones without
/// instructions whose text is to be read, by their `modified` version.
fn assignments<'a>(db: &Db, user: UserId, prefix: &str, tasks: &'a [TaskText]) -> Result<Vec<&'a TaskText>> {
    let docs: Vec<(&TaskText, String, Option<Doc>)> = tasks
        .iter()
        .map(|t| match &t.text {
            Some(text) => {
                let doc = instructions(text);
                (t, doc.hash.iter().map(|b| format!("{b:02x}")).collect(), Some(doc))
            }
            None => (t, t.modified.clone().unwrap_or_default(), None),
        })
        .collect();
    db.write(|c| {
        let tx = c.unchecked_transaction()?;
        for (t, version, _) in &docs {
            let entry = Entry {
                kind: "task",
                id: &t.id,
                title: &t.title,
                mime: "text/plain",
                course: &t.course,
                place: &t.course_name,
                modified: t.modified.as_deref(),
                version,
                size: t.text.as_ref().map(|x| x.len() as u64),
            };
            put(&tx, user, &entry)?;
        }
        let sql = "SELECT ref FROM items WHERE user_id = ?1 AND kind = 'task' AND substr(ref, 1, length(?2)) = ?2";
        let all: Vec<String> =
            tx.prepare(sql)?.query_map((user, prefix), |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        for id in all.iter().filter(|id| !docs.iter().any(|(t, ..)| &t.id == *id)) {
            tx.execute("DELETE FROM items WHERE user_id = ?1 AND ref = ?2", (user, id))?;
        }
        tx.commit()
    })?;
    let sql = "SELECT 1 FROM items WHERE user_id = ?1 AND ref = ?2 AND doc_id IS NULL";
    let mut unread = vec![];
    for (t, version, doc) in &docs {
        let unlinked = db.write(|c| match (c.query_row(sql, (user, &t.id), |_| Ok(())).optional()?, doc) {
            (Some(()), Some(doc)) => store(c, user, &t.id, version, doc).map(|()| false),
            (unlinked, _) => Ok(unlinked.is_some()),
        })?;
        if unlinked {
            unread.push(*t);
        }
    }
    Ok(unread)
}

/// Adds or updates a file or an assignment; a new version drops the old text.
fn put(c: &Connection, user: UserId, e: &Entry) -> rusqlite::Result<()> {
    c.prepare_cached(
        "INSERT INTO items (user_id, ref, kind, parent, place, title, mime, modified, version, size)
         VALUES (?1, ?2, ?10, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT (user_id, ref) DO UPDATE SET parent = excluded.parent, place = excluded.place,
             title = excluded.title, mime = excluded.mime, modified = excluded.modified, size = excluded.size,
             doc_id = CASE WHEN version = excluded.version THEN doc_id END,
             tries = CASE WHEN version = excluded.version THEN tries ELSE 0 END,
             retry_at = CASE WHEN version = excluded.version THEN retry_at END,
             refused = version = excluded.version AND refused, version = excluded.version",
    )?
    .execute((
        user,
        e.id,
        e.course,
        e.place,
        e.title,
        e.mime,
        e.modified,
        e.version,
        e.size.map(|s| s as i64),
        e.kind,
    ))?;
    Ok(())
}

fn stamp(c: &Connection, user: UserId, source: &str, cursor: Option<&str>) -> rusqlite::Result<()> {
    c.execute(
        "INSERT INTO cursors (user_id, source, cursor, synced_at) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (user_id, source) DO UPDATE SET cursor = excluded.cursor, synced_at = excluded.synced_at",
        (user, source, cursor, now()),
    )?;
    Ok(())
}

/// Removes the course's files that aren't in `seen`.
fn keep_only(c: &Connection, user: UserId, course: &str, seen: &HashSet<String>) -> rusqlite::Result<()> {
    let sql = "SELECT ref FROM items WHERE user_id = ?1 AND parent = ?2 AND kind = 'file'";
    let all: Vec<String> = c.prepare(sql)?.query_map((user, course), |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    for id in all.iter().filter(|id| !seen.contains(*id)) {
        c.execute("DELETE FROM items WHERE user_id = ?1 AND ref = ?2", (user, id))?;
    }
    Ok(())
}

/// Removes the files of the courses of a service the user left: of `prefix` and not in `kept`. Assignments stay: one
/// can be of a class that has no files any more.
fn drop_others(db: &Db, user: UserId, prefix: &str, kept: &[String]) -> Result<()> {
    db.write(|c| {
        let tx = c.unchecked_transaction()?;
        let sql = "SELECT source FROM cursors WHERE user_id = ?1 AND substr(source, 1, length(?2)) = ?2
                   UNION SELECT parent FROM items WHERE user_id = ?1 AND substr(parent, 1, length(?2)) = ?2";
        let all: Vec<String> =
            tx.prepare(sql)?.query_map((user, prefix), |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        for course in all.iter().filter(|c| !kept.contains(c)) {
            tx.execute("DELETE FROM items WHERE user_id = ?1 AND parent = ?2 AND kind = 'file'", (user, course))?;
            tx.execute("DELETE FROM cursors WHERE user_id = ?1 AND source = ?2", (user, course))?;
        }
        tx.commit()
    })
}

/// Removes everything of a service the user isn't connected to.
fn forget(db: &Db, user: UserId, prefix: &str) -> Result<()> {
    drop_others(db, user, prefix, &[])?;
    assignments(db, user, prefix, &[]).map(drop)
}

/// How a file's text is read.
enum How {
    Text(Text),
    Extract(&'static Format),
}

/// How the index reads a file of this type, or None when it keeps only the name.
fn how(app: &App, mime: &str, title: &str) -> Option<How> {
    match (file::text(mime, title), &app.search.extractor) {
        (Some(kind), _) => Some(How::Text(kind)),
        (None, Some(_)) => extract::format(mime, title).map(How::Extract),
        (None, None) => None,
    }
}

/// How far the index of the user's files is.
pub fn status(app: &App, user: UserId) -> Result<Status> {
    let sql = "SELECT i.title, i.mime, i.size, i.doc_id IS NOT NULL, i.refused,
                      EXISTS (SELECT 1 FROM chunks c WHERE c.doc_id = i.doc_id)
               FROM items i WHERE i.user_id = ?1 AND i.kind = 'file'";
    let files: Vec<(String, String, Option<i64>, bool, bool, bool)> = app.db.read(|c| {
        c.prepare(sql)?
            .query_map([user], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?
            .collect()
    })?;
    let limit = (app.config.rag_file_limit << 20) as i64;
    let sql = "SELECT synced_at FROM cursors WHERE user_id = ?1 AND source = 'sync'";
    let mut status = Status {
        read: 0,
        empty: 0,
        waiting: 0,
        names: 0,
        syncing: app.search.syncing(user),
        synced_at: app.db.read(|c| c.query_row(sql, [user], |r| r.get(0)).optional())?,
    };
    for (title, mime, size, stored, refused, text) in files {
        let n = match (stored, text) {
            (true, true) => &mut status.read,
            (true, false) => &mut status.empty,
            _ if !refused && size.is_none_or(|s| s <= limit) && how(app, &mime, &title).is_some() => {
                &mut status.waiting
            }
            _ => &mut status.names,
        };
        *n += 1;
    }
    Ok(status)
}

/// Reads the text of new file versions: text files here, PDF and Office files through the extractor. Another user's
/// copy of the same file version is reused; the same content under another name is stored once.
async fn index(app: &App, user: UserId) -> Result<()> {
    let sql = "SELECT ref, version, title, mime FROM items WHERE user_id = ?1 AND doc_id IS NULL AND kind = 'file'
               AND (size IS NULL OR size <= ?2) AND NOT refused AND (retry_at IS NULL OR retry_at <= ?3)";
    let limit = app.config.rag_file_limit << 20;
    let todo: Vec<(String, String, String, String)> = app.db.read(|c| {
        c.prepare(sql)?
            .query_map((user, limit as i64, now()), |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect()
    })?;
    for (id, version, title, mime) in todo {
        let Some(listed) = how(app, &mime, &title) else { continue };
        let link = "UPDATE items SET doc_id = (SELECT doc_id FROM items WHERE ref = ?2 AND version = ?3 AND doc_id IS NOT NULL LIMIT 1)
                    WHERE user_id = ?1 AND ref = ?2 AND version = ?3
                    AND EXISTS (SELECT 1 FROM items WHERE ref = ?2 AND version = ?3 AND doc_id IS NOT NULL)";
        if app.db.write(|c| c.execute(link, (user, &id, &version)))? > 0 {
            continue;
        }
        // At most about a week apart.
        let failed = "UPDATE items SET retry_at = ?4 + (?5 << min(tries, 10)), tries = tries + 1
                      WHERE user_id = ?1 AND ref = ?2 AND version = ?3";
        let refused = "UPDATE items SET refused = 1 WHERE user_id = ?1 AND ref = ?2 AND version = ?3";
        let extractor = app.search.extractor.as_ref();
        let early = match listed {
            How::Extract(_) => Some(extractor.expect("checked by how()").turn().await),
            How::Text(_) => None,
        };
        let (data, got) = match read(app, user, &id, limit).await {
            Ok(read) => read,
            // Graph asks to slow down: the rest waits for the next sync.
            Err(e @ Error::Upstream { status: 429, .. }) => return Err(e),
            Err(e) if temporary(&e) => {
                tracing::debug!("search index of user {}: {e}", user.0);
                app.db.write(|c| c.execute(failed, (user, &id, &version, now(), RETRY)))?;
                continue;
            }
            // Until the file changes, it's found by name only.
            Err(e) => {
                tracing::debug!("search index of user {}: {e}", user.0);
                app.db.write(|c| c.execute(refused, (user, &id, &version)))?;
                continue;
            }
        };
        // Teams gives Office files as PDF, also those of a text type like RTF.
        let downloaded = match how(app, &got.0, &got.1) {
            Some(h) => h,
            // Without the extractor, a PDF can't be read as text either.
            None if extract::format(&got.0, &got.1).is_some() => {
                app.db.write(|c| c.execute(refused, (user, &id, &version)))?;
                continue;
            }
            None => listed,
        };
        let doc = match downloaded {
            How::Text(kind) => {
                tokio::task::spawn_blocking(move || Doc::new(data, kind)).await.expect("chunking panicked")
            }
            How::Extract(f) => {
                let extractor = extractor.expect("checked by how()");
                let _turn = match early {
                    Some(_) => None,
                    None => Some(extractor.turn().await),
                };
                let hash = key(f.mime, &data);
                // The same content under another name. A doc gone since stays gone: the file waits for the next sync.
                let known = "UPDATE items SET doc_id = (SELECT id FROM docs WHERE hash = ?4)
                             WHERE user_id = ?1 AND ref = ?2 AND version = ?3 AND EXISTS (SELECT 1 FROM docs WHERE hash = ?4)";
                if app.db.write(|c| c.execute(known, (user, &id, &version, &hash)))? > 0 {
                    continue;
                }
                // An unreadable file is stored without text, so it isn't sent again until it changes.
                match extractor.read(data, f).await? {
                    Read::Parts(parts) => Doc::parts(hash, parts, f),
                    Read::Unreadable => Doc::parts(hash, vec![], f),
                    Read::Failed => {
                        app.db.write(|c| c.execute(failed, (user, &id, &version, now(), RETRY)))?;
                        continue;
                    }
                }
            }
        };
        app.db.write(|c| store(c, user, &id, &version, &doc))?;
    }
    Ok(())
}

/// Whether a failed download may work later; a source that refuses the file, or its size, doesn't change.
fn temporary(e: &Error) -> bool {
    match e {
        Error::Upstream { status, .. } => matches!(status, 401 | 408) || *status >= 500,
        Error::Api { status, .. } => !matches!(*status, StatusCode::BAD_REQUEST | StatusCode::NOT_FOUND),
        Error::Internal(_) | Error::Db(_) => true,
    }
}

/// The file's content with the type and name it came as.
async fn read(app: &App, user: UserId, id: &str, limit: usize) -> Result<(Vec<u8>, (String, String))> {
    let id = FileId::try_from(id.to_owned()).map_err(|_| Error::bad_id())?;
    let mut f = file::open_file(app, user, id).await?;
    let mut data = vec![];
    while let Some(chunk) = f.body.chunk().await? {
        data.extend_from_slice(&chunk);
        if data.len() > limit {
            return Err(Error::bad("Too large to index"));
        }
    }
    Ok((data, (f.mime, f.name)))
}

/// A file's content as the index stores it.
struct Doc {
    hash: Vec<u8>,
    chunks: Vec<Chunk>,
}

struct Chunk {
    /// Where it starts, as the reader sees it: `line 12`, `p. 3`, or empty.
    at: String,
    /// The PDF page.
    page: Option<u32>,
    text: String,
}

impl Doc {
    /// Text that isn't UTF-8 gets no chunks.
    fn new(data: Vec<u8>, kind: Text) -> Self {
        let hash = key(if kind == Text::Html { "html" } else { "plain" }, &data);
        let text = String::from_utf8(data).ok().map(|t| if kind == Text::Html { plain(&t) } else { t });
        let chunks = chunks(text.as_deref().unwrap_or_default());
        let chunks = chunks.into_iter().map(|(line, text)| Chunk { at: format!("line {line}"), page: None, text });
        Self { hash, chunks: chunks.collect() }
    }

    /// The extractor's parts, each cut into chunks named after the part.
    fn parts(hash: Vec<u8>, parts: Vec<extract::Part>, f: &Format) -> Self {
        let mut out = vec![];
        for p in parts {
            // Pages count from 1.
            let n = p.page.filter(|&n| n > 0);
            let at = match (f.part, n) {
                (Some(name), Some(n)) => format!("{name} {n}"),
                _ => String::new(),
            };
            let page = n.filter(|_| f.mime == "application/pdf");
            out.extend(chunks(&p.text).into_iter().map(|(_, text)| Chunk { at: at.clone(), page, text }));
        }
        Self { hash, chunks: out }
    }
}

/// A doc's key: the same bytes read another way are another text.
fn key(reader: &str, data: &[u8]) -> Vec<u8> {
    Sha256::new().chain_update(reader).chain_update([0]).chain_update(data).finalize().to_vec()
}

/// Links the item to the doc of this content, storing it first when new.
fn store(c: &Connection, user: UserId, id: &str, version: &str, new: &Doc) -> rusqlite::Result<()> {
    let tx = c.unchecked_transaction()?;
    let sql = "SELECT id FROM docs WHERE hash = ?1";
    let known: Option<i64> = tx.query_row(sql, [&new.hash], |r| r.get(0)).optional()?;
    let doc = match known {
        Some(doc) => doc,
        None => {
            tx.execute("INSERT INTO docs (hash) VALUES (?1)", [&new.hash])?;
            let doc = tx.last_insert_rowid();
            let sql = "INSERT INTO chunks (doc_id, n, at, page, text) VALUES (?1, ?2, ?3, ?4, ?5)";
            let mut insert = tx.prepare_cached(sql)?;
            for (n, c) in new.chunks.iter().enumerate() {
                insert.execute((doc, n as i64, &c.at, c.page, &c.text))?;
            }
            doc
        }
    };
    // The version check skips a file that changed while it downloaded.
    let sql = "UPDATE items SET doc_id = ?1 WHERE user_id = ?2 AND ref = ?3 AND version = ?4";
    tx.execute(sql, (doc, user, id, version))?;
    tx.commit()
}

/// Pieces of about [`CHUNK`] characters with their first line, cut at a blank line when one comes soon enough.
fn chunks(text: &str) -> Vec<(usize, String)> {
    let mut out = vec![];
    let mut piece = String::new();
    // The piece's characters.
    let mut size = 0;
    let mut first = 1;
    let mut flush = |piece: &mut String, size: &mut usize, first: usize| {
        if !piece.trim().is_empty() {
            out.push((first, std::mem::take(piece)));
        }
        piece.clear();
        *size = 0;
    };
    for (n, line) in text.lines().enumerate() {
        if size >= CHUNK || (size >= CHUNK / 2 && line.trim().is_empty()) {
            flush(&mut piece, &mut size, first);
            first = n + 1;
        }
        if piece.trim().is_empty() {
            piece.clear();
            size = 0;
            first = n + 1;
        }
        // A line longer than a chunk (minified code, data) is cut by characters.
        let mut rest = line;
        while let Some((cut, _)) = rest.char_indices().nth(CHUNK) {
            piece.push_str(&rest[..cut]);
            flush(&mut piece, &mut size, first);
            first = n + 1;
            rest = &rest[cut..];
        }
        piece.push_str(rest);
        piece.push('\n');
        size += rest.chars().count() + 1;
    }
    flush(&mut piece, &mut size, first);
    out
}

#[cfg(test)]
mod tests {
    use super::{CHUNK, chunks};

    #[test]
    fn chunks_end_at_blank_lines_and_split_long_lines() {
        let para = "word ".repeat(CHUNK / 5 / 2 + 10);
        let text = format!("{para}\n\n{para}\n\nlast");
        let parts = chunks(&text);
        assert_eq!(parts.iter().map(|p| p.0).collect::<Vec<_>>(), [1, 3, 5]);

        let long = "x".repeat(CHUNK * 2 + 5);
        let parts = chunks(&long);
        assert_eq!(parts.iter().map(|p| p.1.trim().len()).collect::<Vec<_>>(), [CHUNK, CHUNK, 5]);
    }
}
