//! Keeps a user's index in step with their classes and courses (AI-written). Teams libraries come as Graph delta
//! pages, so a sync after the first fetches only what changed; Moodle lists each course whole. Only new versions of
//! files with text are downloaded, one at a time. Assignments come with their instructions, so they're stored whole.

use std::{
    collections::HashSet,
    sync::{Arc, Mutex},
    task::Poll,
    time::Duration,
};

use axum::http::StatusCode;
use deadpool_postgres::{GenericClient, Transaction};
use futures_util::StreamExt;
use postgres_types::ToSql;
use sha2::{Digest, Sha256};

use super::{
    Status,
    extract::{self, Format, Read},
};
use crate::{
    App, courses,
    db::{Db, UserId, now},
    error::{Code, Error, Result},
    file::{self, FileId, Text},
    mcp::text::plain,
    microsoft::Microsoft,
    moodle::views::FileLink,
    tasks::{self, TaskText},
    untis,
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
    author: Option<&'a str>,
    version: &'a str,
    size: Option<u64>,
}

/// Starts a sync in the background unless one runs, or one began within [`AGAIN`] (`first`: ever).
pub async fn start(app: &App, user: UserId, first: bool) -> Result<bool> {
    let sql = "SELECT synced_at FROM cursors WHERE user_id = $1 AND source = 'sync'";
    let last: Option<i64> = app.db.conn().await?.query_opt(sql, &[&user]).await?.map(|r| r.get(0));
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
    app.search.progressed();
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
        app.search.progressed();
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
                   AND (retry_at IS NULL OR retry_at <= $1)";
        let users: Result<Vec<UserId>> =
            async { Ok(app.db.conn().await?.query(sql, &[&now()]).await?.iter().map(|r| r.get(0)).collect()) }.await;
        let users = users.unwrap_or_else(|e| {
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
            "SELECT user_id FROM sessions WHERE used_at > $1 UNION SELECT user_id FROM oauth_grants WHERE used_at > $1";
        let users: Result<Vec<UserId>> = async {
            Ok(app.db.conn().await?.query(sql, &[&(now() - ACTIVE)]).await?.iter().map(|r| r.get(0)).collect())
        }
        .await;
        let users = users.unwrap_or_else(|e| {
            tracing::warn!("search nightly: {e}");
            vec![]
        });
        for user in users {
            if let Err(e) = start(&app, user, false).await {
                tracing::warn!("search nightly: {e}");
            }
        }
    }
}

async fn sync(app: &App, user: UserId) -> Result<()> {
    let _turn = app.search.syncs.acquire().await.expect("never closed");
    stamp(&app.db.conn().await?, user, "sync", None).await?;
    warm(app, user).await;

    let teams = match app.ms.get(user).await {
        Ok(ms) => {
            let files = teams(&app.db, user, &ms).await;
            let tasks = async {
                let tasks = ms.task_texts().await?;
                // One that fails is read again next time; the others are read now.
                let mut failed = Ok(());
                for t in assignments(&app.db, user, "teams:", &tasks).await? {
                    match ms.instructions(&t.id).await {
                        Ok(text) => {
                            let doc = instructions(&text);
                            store(&app.db, user, &t.id, t.modified.as_deref().unwrap_or_default(), &doc).await?;
                        }
                        Err(e) => failed = failed.and(Err(e)),
                    }
                }
                failed
            };
            files.and(tasks.await)
        }
        Err(e) if e.is(Code::NotConnected) => forget(&app.db, user, "teams:").await,
        Err(e) => Err(e),
    };
    let moodle = match app.moodle.course_files(user).await {
        Ok(courses) => {
            let files = moodle(&app.db, user, courses).await;
            let tasks = match app.moodle.task_texts(user).await {
                Ok(t) => assignments(&app.db, user, "moodle:", &t).await.map(drop),
                Err(e) => Err(e),
            };
            files.and(tasks)
        }
        Err(e) if e.is(Code::NotConnected) => forget(&app.db, user, "moodle:").await,
        Err(e) => Err(e),
    };
    let index = index(app, user).await;
    if let Some(v) = &app.search.vectors {
        v.changed();
    }
    teams.and(moodle).and(index)
}

/// Stores the page of assignment `id`, as in [`tasks::Task::id`].
async fn open_assignment(app: &App, user: UserId, id: &str) -> Result<()> {
    match id.split(':').collect::<Vec<_>>()[..] {
        ["teams", class, id] => app.ms.get(user).await?.assignment(class, id).await.map(drop),
        ["moodle", course, cmid] => {
            let (course, cmid) = (course.parse().unwrap_or(0), cmid.parse().unwrap_or(0));
            app.moodle.assignment(user, cmid, course).await.map(drop)
        }
        _ => Ok(()),
    }
}

/// Fills the cache with what the pages show first, so they open without waiting on the school's services.
async fn warm(app: &App, user: UserId) {
    let ms = async {
        let ms = app.ms.get(user).await?;
        tokio::try_join!(ms.me(), ms.chats(), ms.mails("inbox", None, false, "", 50)).map(drop)
    };
    let week = app.untis.week(user, untis::week::Kind::Me, 0, untis::today());
    let timetable = async { tokio::try_join!(app.untis.elements(user), week).map(drop) };
    // Moodle takes seconds for a course with many assignments, so every course page is stored before it is opened.
    let courses = async {
        let page = courses::list(app, user).await?;
        for id in page.items.iter().filter_map(|c| c.id.strip_prefix("moodle:")?.parse().ok()) {
            app.moodle.course(user, id).await?;
        }
        Ok(())
    };
    // Opening an assignment asks Moodle twice for seconds each, so the open ones are stored too.
    let tasks = async {
        let page = tasks::list(app, user).await?;
        let open: Vec<String> =
            page.items.into_iter().filter(|t| matches!(t.state, tasks::TaskState::Open)).map(|t| t.id).collect();
        for ids in open.chunks(4) {
            let opened = futures_util::future::join_all(ids.iter().map(|id| open_assignment(app, user, id))).await;
            opened.into_iter().collect::<Result<()>>()?;
        }
        Ok(())
    };
    let (ms, timetable, courses, tasks) = tokio::join!(ms, timetable, courses, tasks);
    for r in [ms, timetable, courses, tasks] {
        if let Err(e) = r
            && !e.is(Code::NotConnected)
        {
            tracing::warn!("cache warm: {e}");
        }
    }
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
    drop_others(db, user, "teams:", &kept).await
}

/// Follows the library's delta from the stored link; a full run (the first, or after Graph drops the link) ends by
/// removing the files it didn't see.
async fn team(db: &Db, user: UserId, ms: &Microsoft, team: &str, course: &str, name: &str) -> Result<()> {
    let drive = ms.team_drive(team).await?;
    let sql = "SELECT cursor FROM cursors WHERE user_id = $1 AND source = $2";
    let mut link: Option<String> = db.conn().await?.query_opt(sql, &[&user, &course]).await?.and_then(|r| r.get(0));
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
        let mut conn = db.conn().await?;
        let tx = conn.transaction().await?;
        for f in &page.items {
            if f.gone {
                tx.execute("DELETE FROM items WHERE user_id = $1 AND ref = $2", &[&user, &f.id]).await?;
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
                    author: f.author.as_deref(),
                    version: &f.version,
                    size: f.size,
                },
            )
            .await?;
            seen.insert(f.id.clone());
        }
        // A full run starts over when cut off: it must see every file to know which are gone.
        match (&page.done, &page.next) {
            (Some(done), _) => {
                if full {
                    keep_only(&tx, user, course, &seen).await?;
                }
                stamp(&tx, user, course, Some(done)).await?;
            }
            (None, Some(next)) if !full => stamp(&tx, user, course, Some(next)).await?,
            _ => {}
        }
        tx.commit().await?;
        match (page.done, page.next) {
            (None, Some(next)) => link = Some(next),
            _ => return Ok(()),
        }
    }
}

async fn moodle(db: &Db, user: UserId, courses: Vec<(i64, String, Result<Vec<FileLink>>)>) -> Result<()> {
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
        let mut conn = db.conn().await?;
        let tx = conn.transaction().await?;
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
                author: f.author.as_deref(),
                version: &version,
                size: Some(f.size),
            };
            put(&tx, user, &entry).await?;
            seen.insert(f.id.clone());
        }
        keep_only(&tx, user, &course, &seen).await?;
        stamp(&tx, user, &course, None).await?;
        tx.commit().await?;
    }
    drop_others(db, user, "moodle:", &kept).await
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
async fn assignments<'a>(db: &Db, user: UserId, prefix: &str, tasks: &'a [TaskText]) -> Result<Vec<&'a TaskText>> {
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
    let mut conn = db.conn().await?;
    let tx = conn.transaction().await?;
    for (t, version, _) in &docs {
        let entry = Entry {
            kind: "task",
            id: &t.id,
            title: &t.title,
            mime: "text/plain",
            course: &t.course,
            place: &t.course_name,
            modified: t.modified.as_deref(),
            author: None,
            version,
            size: t.text.as_ref().map(|x| x.len() as u64),
        };
        put(&tx, user, &entry).await?;
    }
    let ids: Vec<&str> = docs.iter().map(|(t, ..)| t.id.as_str()).collect();
    let sql = "DELETE FROM items WHERE user_id = $1 AND kind = 'task' AND starts_with(ref, $2) AND ref <> ALL($3)";
    tx.execute(sql, &[&user, &prefix, &ids]).await?;
    tx.commit().await?;
    drop(conn);
    let sql = "SELECT 1 FROM items WHERE user_id = $1 AND ref = $2 AND doc_id IS NULL";
    let mut unread = vec![];
    for (t, version, doc) in &docs {
        let unlinked = db.conn().await?.query_opt(sql, &[&user, &t.id]).await?.is_some();
        match doc {
            Some(doc) if unlinked => store(db, user, &t.id, version, doc).await?,
            _ if unlinked => unread.push(*t),
            _ => {}
        }
    }
    Ok(unread)
}

/// Adds or updates a file or an assignment; a new version drops the old text.
async fn put(tx: &Transaction<'_>, user: UserId, e: &Entry<'_>) -> Result<()> {
    let sql = "INSERT INTO items AS i (user_id, ref, kind, parent, place, title, mime, modified, version, size, author)
               VALUES ($1, $2, $10, $3, $4, $5, $6, $7, $8, $9, $11)
               ON CONFLICT (user_id, ref) DO UPDATE SET parent = excluded.parent, place = excluded.place,
                   title = excluded.title, mime = excluded.mime, modified = excluded.modified, size = excluded.size,
                   author = excluded.author,
                   doc_id = CASE WHEN i.version = excluded.version THEN i.doc_id END,
                   tries = CASE WHEN i.version = excluded.version THEN i.tries ELSE 0 END,
                   retry_at = CASE WHEN i.version = excluded.version THEN i.retry_at END,
                   refused = i.version = excluded.version AND i.refused, version = excluded.version";
    let size = e.size.map(|s| s as i64);
    let params: [&(dyn ToSql + Sync); 11] =
        [&user, &e.id, &e.course, &e.place, &e.title, &e.mime, &e.modified, &e.version, &size, &e.kind, &e.author];
    tx.execute(&tx.prepare_cached(sql).await?, &params).await?;
    Ok(())
}

async fn stamp(c: &impl GenericClient, user: UserId, source: &str, cursor: Option<&str>) -> Result<()> {
    let sql = "INSERT INTO cursors (user_id, source, cursor, synced_at) VALUES ($1, $2, $3, $4)
               ON CONFLICT (user_id, source) DO UPDATE SET cursor = excluded.cursor, synced_at = excluded.synced_at";
    c.execute(sql, &[&user, &source, &cursor, &now()]).await?;
    Ok(())
}

/// Removes the course's files that aren't in `seen`.
async fn keep_only(tx: &Transaction<'_>, user: UserId, course: &str, seen: &HashSet<String>) -> Result<()> {
    let seen: Vec<&str> = seen.iter().map(String::as_str).collect();
    let sql = "DELETE FROM items WHERE user_id = $1 AND parent = $2 AND kind = 'file' AND ref <> ALL($3)";
    tx.execute(sql, &[&user, &course, &seen]).await?;
    Ok(())
}

/// Removes the files of the courses of a service the user left: of `prefix` and not in `kept`. Assignments stay: one
/// can be of a class that has no files any more.
async fn drop_others(db: &Db, user: UserId, prefix: &str, kept: &[String]) -> Result<()> {
    let mut conn = db.conn().await?;
    let tx = conn.transaction().await?;
    let sql =
        "DELETE FROM items WHERE user_id = $1 AND kind = 'file' AND starts_with(parent, $2) AND parent <> ALL($3)";
    tx.execute(sql, &[&user, &prefix, &kept]).await?;
    let sql = "DELETE FROM cursors WHERE user_id = $1 AND starts_with(source, $2) AND source <> ALL($3)";
    tx.execute(sql, &[&user, &prefix, &kept]).await?;
    Ok(tx.commit().await?)
}

/// Removes everything of a service the user isn't connected to.
async fn forget(db: &Db, user: UserId, prefix: &str) -> Result<()> {
    drop_others(db, user, prefix, &[]).await?;
    assignments(db, user, prefix, &[]).await.map(drop)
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
pub async fn status(app: &App, user: UserId) -> Result<Status> {
    let sql = "SELECT i.title, i.mime, i.size, i.doc_id IS NOT NULL, i.refused,
                      EXISTS (SELECT 1 FROM chunks c WHERE c.doc_id = i.doc_id)
               FROM items i WHERE i.user_id = $1 AND i.kind = 'file'";
    let conn = app.db.conn().await?;
    let files = conn.query(sql, &[&user]).await?;
    let limit = (app.config.rag_file_limit << 20) as i64;
    let sql = "SELECT synced_at FROM cursors WHERE user_id = $1 AND source = 'sync'";
    let mut status = Status {
        read: 0,
        empty: 0,
        waiting: 0,
        names: 0,
        syncing: app.search.syncing(user),
        synced_at: conn.query_opt(sql, &[&user]).await?.map(|r| r.get(0)),
        texts: None,
        embedded: None,
    };
    if let Some(v) = &app.search.vectors {
        let sql = "WITH t AS (SELECT coalesce(c.hash, sha256(convert_to(c.text, 'UTF8'))) AS hash
                              FROM chunks c JOIN items i ON i.doc_id = c.doc_id WHERE i.user_id = $1 AND c.text <> ''
                              UNION SELECT coalesce(hash, sha256(convert_to(text, 'UTF8'))) FROM book_pages
                              WHERE user_id = $1 AND text <> '')
                   SELECT count(*), count(*) FILTER (WHERE hash IN (SELECT hash FROM embeddings WHERE model = $2)) FROM t";
        let r = conn.query_one(sql, &[&user, &v.model()]).await?;
        status.texts = Some(r.get::<_, i64>(0) as u32);
        status.embedded = Some(r.get::<_, i64>(1) as u32);
    }
    for r in files {
        let (title, mime, size, stored, refused, text): (String, String, Option<i64>, bool, bool, bool) =
            (r.get(0), r.get(1), r.get(2), r.get(3), r.get(4), r.get(5));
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
    let sql = "SELECT ref, version, title, mime FROM items WHERE user_id = $1 AND doc_id IS NULL AND kind = 'file'
               AND (size IS NULL OR size <= $2) AND NOT refused AND (retry_at IS NULL OR retry_at <= $3)";
    let limit = app.config.rag_file_limit << 20;
    let todo = app.db.conn().await?.query(sql, &[&user, &(limit as i64), &now()]).await?;
    for r in todo {
        // The file before this one is done.
        app.search.progressed();
        let (id, version, title, mime): (String, String, String, String) = (r.get(0), r.get(1), r.get(2), r.get(3));
        let Some(listed) = how(app, &mime, &title) else { continue };
        let link = "UPDATE items SET doc_id = (SELECT doc_id FROM items WHERE ref = $2 AND version = $3 AND doc_id IS NOT NULL LIMIT 1)
                    WHERE user_id = $1 AND ref = $2 AND version = $3
                    AND EXISTS (SELECT 1 FROM items WHERE ref = $2 AND version = $3 AND doc_id IS NOT NULL)";
        if execute(&app.db, link, &[&user, &id, &version]).await? > 0 {
            continue;
        }
        let extractor = app.search.extractor.as_ref();
        let early = match listed {
            How::Extract(_) => Some(extractor.expect("checked by how()").turn().await),
            How::Text(_) => None,
        };
        let opened = match open(app, user, &id).await {
            Ok(f) => f,
            Err(e) => {
                put_off(&app.db, user, &id, &version, e).await?;
                continue;
            }
        };
        // Teams gives Office files as PDF, also those of a text type like RTF.
        let downloaded = match how(app, &opened.mime, &opened.name) {
            Some(h) => h,
            // Without the extractor, a PDF can't be read as text either.
            None if extract::format(&opened.mime, &opened.name).is_some() => {
                execute(&app.db, REFUSED, &[&user, &id, &version]).await?;
                continue;
            }
            None => listed,
        };
        let doc = match downloaded {
            How::Text(kind) => {
                let data = match buffer(opened.body, limit).await {
                    Ok(data) => data,
                    Err(e) => {
                        put_off(&app.db, user, &id, &version, e).await?;
                        continue;
                    }
                };
                tokio::task::spawn_blocking(move || Doc::new(data, kind)).await.expect("chunking panicked")
            }
            How::Extract(f) => {
                let extractor = extractor.expect("checked by how()");
                let _turn = match early {
                    Some(_) => None,
                    None => Some(extractor.turn().await),
                };
                // The download goes to the extractor as it comes, so the file is never whole in memory here.
                let (body, tally) = Tally::stream(opened.body, f.mime, limit);
                let read = extractor.read(body).await?;
                let Tally { hash, len, whole } = std::mem::take(&mut *tally.lock().expect("lock"));
                if len > limit {
                    execute(&app.db, REFUSED, &[&user, &id, &version]).await?;
                    continue;
                }
                let (Some(hash), true) = (hash, whole) else {
                    execute(&app.db, FAILED, &[&user, &id, &version, &now(), &RETRY]).await?;
                    continue;
                };
                let hash = hash.finalize().to_vec();
                // The same content under another name. A doc gone since stays gone: the file waits for the next sync.
                let known = "UPDATE items SET doc_id = (SELECT id FROM docs WHERE hash = $4)
                             WHERE user_id = $1 AND ref = $2 AND version = $3 AND EXISTS (SELECT 1 FROM docs WHERE hash = $4)";
                if execute(&app.db, known, &[&user, &id, &version, &hash]).await? > 0 {
                    continue;
                }
                // An unreadable file is stored without text, so it isn't sent again until it changes.
                match read {
                    Read::Parts(parts) => Doc::parts(hash, parts, f),
                    Read::Unreadable => Doc::parts(hash, vec![], f),
                    Read::Failed => {
                        execute(&app.db, FAILED, &[&user, &id, &version, &now(), &RETRY]).await?;
                        continue;
                    }
                }
            }
        };
        store(&app.db, user, &id, &version, &doc).await?;
    }
    Ok(())
}

// At most about a week apart.
const FAILED: &str = "UPDATE items SET retry_at = $4 + ($5::bigint << least(tries, 10)::int), tries = tries + 1
                      WHERE user_id = $1 AND ref = $2 AND version = $3";
const REFUSED: &str = "UPDATE items SET refused = true WHERE user_id = $1 AND ref = $2 AND version = $3";

/// After a failed download, a file waits for the next sync if that may help, else until it changes; it's found by
/// name only meanwhile. Graph asking to slow down stops the sync: the rest waits for the next one.
async fn put_off(db: &Db, user: UserId, id: &str, version: &str, e: Error) -> Result<()> {
    if let Error::Upstream { status: 429, .. } = e {
        return Err(e);
    }
    tracing::debug!("search index of user {}: {e}", user.0);
    if temporary(&e) {
        execute(db, FAILED, &[&user, &id, &version, &now(), &RETRY]).await?;
    } else {
        execute(db, REFUSED, &[&user, &id, &version]).await?;
    }
    Ok(())
}

async fn execute(db: &Db, sql: &str, params: &[&(dyn ToSql + Sync)]) -> Result<u64> {
    Ok(db.conn().await?.execute(sql, params).await?)
}

/// Whether a failed download may work later; a source that refuses the file, or its size, doesn't change.
fn temporary(e: &Error) -> bool {
    match e {
        Error::Upstream { status, .. } => matches!(status, 401 | 408) || *status >= 500,
        Error::Api { status, .. } => !matches!(*status, StatusCode::BAD_REQUEST | StatusCode::NOT_FOUND),
        Error::Internal(_) | Error::Db(_) => true,
    }
}

async fn open(app: &App, user: UserId, id: &str) -> Result<file::Opened> {
    let id = FileId::try_from(id.to_owned()).map_err(|_| Error::bad_id())?;
    file::open_file(app, user, id).await
}

async fn buffer(mut body: reqwest::Response, limit: usize) -> Result<Vec<u8>> {
    let mut data = vec![];
    while let Some(chunk) = body.chunk().await? {
        data.extend_from_slice(&chunk);
        if data.len() > limit {
            return Err(Error::bad("Too large to index"));
        }
    }
    Ok(data)
}

/// A download on its way to the extractor: its size so far, and its key, final once it went out whole.
#[derive(Default)]
struct Tally {
    hash: Option<Sha256>,
    len: usize,
    whole: bool,
}

impl Tally {
    /// The body to send; a download past `limit` stops with an error.
    fn stream(res: reqwest::Response, reader: &str, limit: usize) -> (reqwest::Body, Arc<Mutex<Tally>>) {
        let hash = Sha256::new().chain_update(reader).chain_update([0]);
        let tally = Arc::new(Mutex::new(Tally { hash: Some(hash), ..Default::default() }));
        let (counted, ended) = (tally.clone(), tally.clone());
        let chunks = res.bytes_stream().map(move |chunk| {
            let chunk = chunk?;
            let mut t = counted.lock().expect("lock");
            t.len += chunk.len();
            if t.len > limit {
                return Err(BoxError::from("too large to index"));
            }
            t.hash.as_mut().expect("taken only after the upload").update(&chunk);
            Ok(chunk)
        });
        let end = futures_util::stream::poll_fn(move |_| {
            ended.lock().expect("lock").whole = true;
            Poll::Ready(None)
        });
        (reqwest::Body::wrap_stream(chunks.chain(end)), tally)
    }
}

type BoxError = Box<dyn std::error::Error + Send + Sync>;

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
async fn store(db: &Db, user: UserId, id: &str, version: &str, new: &Doc) -> Result<()> {
    let mut conn = db.conn().await?;
    let tx = conn.transaction().await?;
    // Another sync that stores the same content first makes this one wait, then find its doc.
    let sql = "INSERT INTO docs (hash) VALUES ($1) ON CONFLICT (hash) DO NOTHING RETURNING id";
    let doc: i64 = match tx.query_opt(sql, &[&new.hash]).await? {
        Some(r) => {
            let doc = r.get(0);
            let sql = "INSERT INTO chunks (doc_id, n, at, page, text) VALUES ($1, $2, $3, $4, $5)";
            let insert = tx.prepare(sql).await?;
            for (n, c) in new.chunks.iter().enumerate() {
                tx.execute(&insert, &[&doc, &(n as i64), &c.at, &c.page.map(i64::from), &c.text]).await?;
            }
            doc
        }
        None => tx.query_one("SELECT id FROM docs WHERE hash = $1", &[&new.hash]).await?.get(0),
    };
    // The version check skips a file that changed while it downloaded.
    let sql = "UPDATE items SET doc_id = $1 WHERE user_id = $2 AND ref = $3 AND version = $4";
    tx.execute(sql, &[&doc, &user, &id, &version]).await?;
    Ok(tx.commit().await?)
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
