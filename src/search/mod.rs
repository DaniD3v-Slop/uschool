//! One search over the user's course files, assignments and books (AI-written). A sync keeps an index of the files
//! and assignments of their Teams classes and Moodle courses with the text of text files, of PDF and Office files
//! through the extractor, and of the instructions; books are searched in their own pages.

mod extract;
mod routes;
mod sync;

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
};

use serde::{Deserialize, Serialize};
use tokio::sync::Semaphore;
use utoipa::ToSchema;

pub use extract::Extractor;
pub use routes::routes;
pub use sync::{nightly, retry, start};

use crate::{
    books::{Books, MARK_OFF, MARK_ON, fts_query},
    db::{Db, UserId},
    error::Result,
    prefs::{Kind as PrefKind, Prefs},
};

/// Ranks past this offset aren't fused; nobody pages that deep.
const DEPTH: usize = 200;

/// Book pages rank as if this many files came before them: course files are what a search is mostly for.
const BOOKS_AFTER: usize = 10;

pub struct Search {
    db: Arc<Db>,
    /// Syncs at once, over all users.
    syncs: Semaphore,
    queries: Semaphore,
    running: Mutex<HashSet<UserId>>,
    extractor: Option<Extractor>,
}

#[derive(Serialize, Deserialize, ToSchema, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
#[schema(as = search::Kind)]
pub enum Kind {
    File,
    Task,
    Book,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::File, Kind::Task, Kind::Book];
}

/// What to look for and where; `course` and `book` narrow to one.
pub struct Query<'a> {
    pub q: &'a str,
    pub kinds: &'a [Kind],
    pub course: Option<&'a str>,
    pub book: Option<i64>,
    pub limit: usize,
    pub offset: usize,
}

#[derive(Serialize, ToSchema)]
#[schema(as = search::Hit)]
pub struct Hit {
    pub kind: Kind,
    /// A file id for `/api/v1/files/{id}`, a task id as in `/api/v1/tasks`, or a book id.
    pub id: String,
    /// The own name of a task when one is set.
    pub title: String,
    /// The course id of a file or task.
    pub course: Option<String>,
    /// The course's name as the user named it.
    pub place: String,
    /// Where in the file or book: `line 12`, `p. 3`, `slide 2`, `sheet 1`, the book's page label, or empty.
    pub at: String,
    /// The book page or PDF page, from 1.
    pub page: Option<i64>,
    /// Text around the match, marked with U+0002 and U+0003; empty when only the title matched.
    pub snippet: String,
    pub modified: Option<String>,
}

/// How far the index of the user's files is.
#[derive(Serialize, ToSchema)]
#[schema(as = search::Status)]
pub struct Status {
    /// Files whose text is in the index.
    pub read: u32,
    /// Files read without text: scans, broken files.
    pub empty: u32,
    /// Files a later sync reads, also those that failed and wait to be tried again.
    pub waiting: u32,
    /// Files found by name only: a type the index doesn't read, too large, or refused by their source.
    pub names: u32,
    /// A sync runs.
    pub syncing: bool,
    /// When the last sync began, in Unix seconds; null before the first.
    pub synced_at: Option<i64>,
}

#[derive(Serialize, ToSchema)]
#[schema(as = search::Found)]
pub struct Found {
    pub hits: Vec<Hit>,
    /// The `cursor` of the next page.
    pub next: Option<usize>,
    /// A sync of the user's files is running; hits may follow.
    pub syncing: bool,
}

/// A file or task row: ref, title, course, place, modified, at, page, snippet, kind.
type Row = (String, String, String, String, Option<String>, String, Option<i64>, String, String);

impl Search {
    pub fn new(db: Arc<Db>, extractor: Option<Extractor>) -> Self {
        Self { db, syncs: Semaphore::new(2), queries: Semaphore::new(2), running: Mutex::default(), extractor }
    }

    pub fn syncing(&self, user: UserId) -> bool {
        self.running.lock().expect("lock").contains(&user)
    }

    /// Hits by reciprocal rank fusion of file and task text, their titles and book pages, each ranked by BM25, books a
    /// bit lower. Hidden courses and tasks are left out unless their course is asked for.
    pub async fn find(&self, books: &Books, user: UserId, q: Query<'_>) -> Result<Found> {
        let query = fts_query(q.q);
        // Nobody pages past the fused ranks.
        let q = Query { offset: q.offset.min(DEPTH), ..q };
        let depth = (q.offset + q.limit + 1).min(DEPTH);
        let kinds = (q.kinds.contains(&Kind::File), q.kinds.contains(&Kind::Task));
        let items = (kinds.0 || kinds.1) && q.book.is_none() && !query.is_empty();
        let in_books = q.kinds.contains(&Kind::Book) && q.course.is_none();
        // Read first: a sync that ends during the query must not look finished with hits from before it.
        let syncing = self.syncing(user);

        let (text, titles) =
            if items { self.items(user, query, q.course, kinds, depth).await? } else { (vec![], vec![]) };
        let pages = if in_books { books.search(user, q.q, q.book, depth).await? } else { vec![] };

        let prefs = Prefs::load(&self.db, user)?;
        let mut fused: HashMap<String, (f64, Hit)> = HashMap::new();
        let rank = |r: usize| 1.0 / (60.0 + r as f64);
        let file_lists = [(text, true), (titles, false)];
        for (rows, with_text) in file_lists {
            for (r, (id, title, course, place, modified, at, page, snippet, kind)) in rows.into_iter().enumerate() {
                let e = fused.entry(id.clone()).or_insert_with(|| {
                    let place = prefs.name(PrefKind::Course, &course, &place);
                    let (kind, title) = match &*kind {
                        "task" => (Kind::Task, prefs.name(PrefKind::Task, &id, &title)),
                        _ => (Kind::File, title),
                    };
                    let hit = Hit {
                        kind,
                        id,
                        title,
                        course: Some(course),
                        place,
                        at: String::new(),
                        page: None,
                        snippet: String::new(),
                        modified,
                    };
                    (0.0, hit)
                });
                e.0 += rank(r);
                if with_text {
                    e.1.at = at;
                    e.1.page = page;
                    e.1.snippet = snippet;
                }
            }
        }
        for (r, p) in pages.into_iter().enumerate() {
            let hit = Hit {
                kind: Kind::Book,
                id: p.book.to_string(),
                title: p.title,
                course: None,
                place: String::new(),
                at: p.label,
                page: Some(p.page),
                snippet: p.snippet,
                modified: None,
            };
            fused.insert(format!("book:{}:{}", p.book, p.page), (rank(r + BOOKS_AFTER), hit));
        }

        let mut hits: Vec<(f64, Hit)> = fused.into_values().collect();
        hits.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.title.cmp(&b.1.title)));
        let more = hits.len() > q.offset + q.limit && q.offset + q.limit < DEPTH;
        let hits = hits.into_iter().skip(q.offset).take(q.limit).map(|(_, h)| h).collect();
        Ok(Found { hits, next: more.then_some(q.offset + q.limit), syncing })
    }

    /// The files and tasks (`kinds`) whose text matches, best chunk each, and those whose title matches; hidden
    /// courses and tasks only when their course is asked for.
    async fn items(
        &self,
        user: UserId,
        query: String,
        course: Option<&str>,
        kinds: (bool, bool),
        depth: usize,
    ) -> Result<(Vec<Row>, Vec<Row>)> {
        let within =
            "i.user_id = ?2 AND (?3 IS NULL OR i.parent = ?3) AND (i.kind = 'file' AND ?5 OR i.kind = 'task' AND ?6)
             AND (?3 IS NOT NULL OR NOT EXISTS (SELECT 1 FROM item_prefs p WHERE p.user_id = ?2 AND p.hidden
                  AND (p.kind = 'course' AND p.item = i.parent OR p.kind = i.kind AND p.item = i.ref)))";
        // Ranked whole, then each file's best chunk, so one file's many chunks don't push the others out; the snippet
        // only for the hits.
        let text_sql = format!(
            "WITH ranked AS MATERIALIZED (
                 SELECT c.rowid AS chunk, i.ref, i.title, i.parent, i.place, i.modified, c.at, c.page, i.kind,
                     bm25(chunks_fts) AS score
                 FROM chunks_fts JOIN chunks c ON c.rowid = chunks_fts.rowid JOIN items i ON i.doc_id = c.doc_id
                 WHERE chunks_fts MATCH ?1 AND {within}),
             best AS (
                 SELECT * FROM (SELECT *, row_number() OVER (PARTITION BY ref ORDER BY score) AS n FROM ranked)
                 WHERE n = 1 ORDER BY score LIMIT ?4)
             SELECT b.ref, b.title, b.parent, b.place, b.modified, b.at, b.page,
                 snippet(chunks_fts, 0, '{MARK_ON}', '{MARK_OFF}', '…', 14), b.kind
             FROM best b JOIN chunks_fts ON chunks_fts.rowid = b.chunk
             WHERE chunks_fts MATCH ?1 ORDER BY b.score"
        );
        let title_sql = format!(
            "SELECT i.ref, i.title, i.parent, i.place, i.modified, '', NULL, '', i.kind
             FROM items_fts JOIN items i ON i.rowid = items_fts.rowid
             WHERE items_fts MATCH ?1 AND {within}
             ORDER BY bm25(items_fts) LIMIT ?4"
        );
        let db = self.db.clone();
        let course = course.map(str::to_owned);
        // A common word matches many chunks: too long for an async worker.
        let _turn = self.queries.acquire().await.expect("never closed");
        tokio::task::spawn_blocking(move || {
            db.read(|c| {
                let run = |sql: &str, limit: usize| -> rusqlite::Result<Vec<Row>> {
                    c.prepare_cached(sql)?
                        .query_map((&query, user, &course, limit as i64, kinds.0, kinds.1), |r| {
                            let (a, b, c, d, e) = (r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?);
                            Ok((a, b, c, d, e, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?))
                        })?
                        .collect()
                };
                let mut text = run(&text_sql, depth)?;
                for r in &mut text {
                    r.7 = r.7.split_whitespace().collect::<Vec<_>>().join(" ");
                }
                Ok((text, run(&title_sql, depth)?))
            })
        })
        .await
        .expect("search panicked")
    }
}
