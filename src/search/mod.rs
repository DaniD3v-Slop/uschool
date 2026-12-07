//! One search over the user's course files, assignments and books (AI-written). A sync keeps an index of the files
//! and assignments of their Teams classes and Moodle courses with the text of text files, of PDF and Office files
//! through the extractor, and of the instructions; books are searched in their own pages.

mod extract;
pub mod routes;
mod sync;
mod tags;
mod vectors;

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
};

use postgres_types::ToSql;
use serde::{Deserialize, Serialize};
use tokio::sync::{Semaphore, watch};
use utoipa::ToSchema;

pub use extract::Extractor;
pub use routes::routes;
pub use sync::{nightly, retry, start};
pub use vectors::Vectors;
pub(crate) use vectors::drop_gone;

use crate::{
    App,
    books::{Books, HEADLINE, fts_query},
    db::{Db, UserId},
    error::Result,
    prefs::{Kind as PrefKind, Prefs},
    subjects,
};

/// Hits per ranking, and so in all: every page comes from the same ranking, so pages neither repeat nor skip hits.
const DEPTH: usize = 200;

/// Book pages rank as if this many files came before them: course files are what a search is mostly for.
const BOOKS_AFTER: usize = 10;

/// Hidden courses, tasks and books rank as if this many more hits came before them.
const HIDDEN_AFTER: usize = 10;

pub struct Search {
    db: Arc<Db>,
    /// Syncs at once, over all users.
    syncs: Semaphore,
    queries: Semaphore,
    running: Mutex<HashSet<UserId>>,
    extractor: Option<Extractor>,
    vectors: Option<Vectors>,
    /// Bumped whenever a user's [`Status`] may have changed.
    pub(super) progress: watch::Sender<()>,
}

/// Keeps the vectors up to date, when there are any.
pub async fn embed(app: App) {
    if let Some(v) = &app.search.vectors {
        v.run(&app.db, &app.search.progress).await;
    }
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

/// What to look for and where; `course`, `subject` and `book` narrow to one. The words may carry tags, such as `subject:Bio`
/// (see [`tags`]); with tags alone, the newest files and tasks that have them come first.
pub struct Query<'a> {
    pub q: &'a str,
    pub kinds: &'a [Kind],
    pub course: Option<&'a str>,
    /// A subject id; its courses and books, as with the tag.
    pub subject: Option<i64>,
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
    /// The user hid the task, its course or the book.
    pub hidden: bool,
    /// The user's subject that has the course or the book.
    pub subject: Option<HitSubject>,
    /// Who put the file up, where Teams or Moodle say.
    pub author: Option<String>,
}

#[derive(Serialize, ToSchema)]
#[schema(as = search::Subject)]
pub struct HitSubject {
    /// As in `/api/v1/subjects`.
    pub id: i64,
    pub name: String,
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
    /// The texts of the user's files, tasks and books for the search by meaning; null without an embedder.
    pub texts: Option<u32>,
    /// Those with a vector already.
    pub embedded: Option<u32>,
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

/// A file or task row: ref, title, course, place, modified, at, page, snippet, kind, author.
type Row = (String, String, String, String, Option<String>, String, Option<i64>, String, String, Option<String>);

/// Which files and tasks a query reaches besides its words.
struct Within<'a> {
    course: Option<&'a str>,
    /// The courses of the subjects asked for.
    courses: Option<Vec<String>>,
    tags: &'a tags::Tags,
    files: bool,
    tasks: bool,
}

impl Search {
    pub fn new(db: Arc<Db>, extractor: Option<Extractor>, vectors: Option<Vectors>) -> Self {
        let (syncs, queries) = (Semaphore::new(2), Semaphore::new(2));
        let progress = watch::Sender::new(());
        Self { db, syncs, queries, running: Mutex::default(), extractor, vectors, progress }
    }

    /// Tells the status streams that a status may have changed.
    pub(super) fn progressed(&self) {
        self.progress.send_replace(());
    }

    pub fn syncing(&self, user: UserId) -> bool {
        self.running.lock().expect("lock").contains(&user)
    }

    /// Hits by reciprocal rank fusion of file and task text, their titles and book pages, each ranked by BM25, books a
    /// bit lower, hidden courses, tasks and books lower still.
    pub async fn find(&self, books: &Books, user: UserId, q: Query<'_>) -> Result<Found> {
        let (words, tags) = tags::split(q.q);
        let query = fts_query(&words);
        let kinds: Vec<Kind> = q.kinds.iter().copied().filter(|k| tags.kind.is_none_or(|t| t == *k)).collect();
        // Read first: a sync that ends during the query must not look finished with hits from before it.
        let syncing = self.syncing(user);

        let subjects = subjects::load(&self.db, user).await?;
        let tag = tags.subject.as_deref().map(str::to_lowercase);
        let asked: Option<Vec<&subjects::Subject>> = (tag.is_some() || q.subject.is_some()).then(|| {
            subjects
                .iter()
                .filter(|s| q.subject.is_none_or(|id| s.id == id))
                .filter(|s| {
                    tag.as_ref()
                        .is_none_or(|t| s.name.to_lowercase() == *t || s.untis.iter().any(|c| c.to_lowercase() == *t))
                })
                .collect()
        });
        let courses = asked.as_ref().map(|a| a.iter().flat_map(|s| s.courses.iter().cloned()).collect());
        let mut in_subjects: Option<Vec<i64>> =
            asked.as_ref().map(|a| a.iter().flat_map(|s| &s.books).filter_map(|b| b.parse().ok()).collect());
        if let Some(b) = q.book {
            in_subjects = Some(in_subjects.map_or(vec![b], |l| l.into_iter().filter(|x| *x == b).collect()));
        }

        let within = Within {
            course: q.course,
            courses,
            tags: &tags,
            files: kinds.contains(&Kind::File),
            tasks: kinds.contains(&Kind::Task),
        };
        let items = (within.files || within.tasks) && q.book.is_none() && (!query.is_empty() || tags.any());
        let in_books = kinds.contains(&Kind::Book)
            && q.course.is_none()
            && !tags.of_items()
            && in_subjects.as_ref().is_none_or(|l| !l.is_empty());

        // The hashes of the nearest texts; without vectors, or when the embedder fails, none.
        let near = match &self.vectors {
            Some(v) if !query.is_empty() => v.nearest(&self.db, user, &words).await.unwrap_or_else(|e| {
                tracing::warn!("search vectors: {e}");
                vec![]
            }),
            _ => vec![],
        };

        let (text, titles, close) =
            if items { self.items(user, query, &near, &within).await? } else { (vec![], vec![], vec![]) };
        let (pages, close_pages) = if in_books {
            let books_in = in_subjects.as_deref();
            (
                books.search(user, &words, books_in, q.book.is_some(), DEPTH).await?,
                books.near(user, &near, books_in, DEPTH).await?,
            )
        } else {
            (vec![], vec![])
        };

        // The subject of each course and book.
        let tag = |s: &subjects::Subject| HitSubject { id: s.id, name: s.name.clone() };
        let of_course: HashMap<&str, &subjects::Subject> =
            subjects.iter().flat_map(|s| s.courses.iter().map(move |c| (c.as_str(), s))).collect();
        let of_book: HashMap<&str, &subjects::Subject> =
            subjects.iter().flat_map(|s| s.books.iter().map(move |b| (b.as_str(), s))).collect();

        let prefs = Prefs::load(&self.db, user).await?;
        let mut fused: HashMap<String, (f64, Hit)> = HashMap::new();
        let rank = |r: usize| 1.0 / (60.0 + r as f64);
        // A text match shows its words; a close text shows only when nothing matched by words.
        let file_lists = [(text, Some(true)), (titles, None), (close, Some(false))];
        for (rows, with_text) in file_lists {
            for (r, (id, title, course, place, modified, at, page, snippet, kind, author)) in
                rows.into_iter().enumerate()
            {
                let e = fused.entry(id.clone()).or_insert_with(|| {
                    let place = prefs.name(PrefKind::Course, &course, &place);
                    let (kind, title) = match &*kind {
                        "task" => (Kind::Task, prefs.name(PrefKind::Task, &id, &title)),
                        _ => (Kind::File, title),
                    };
                    let hidden = prefs.hidden(PrefKind::Course, &course)
                        || kind == Kind::Task && prefs.hidden(PrefKind::Task, &id);
                    let hit = Hit {
                        kind,
                        id,
                        title,
                        subject: of_course.get(course.as_str()).map(|s| tag(s)),
                        course: Some(course),
                        place,
                        at: String::new(),
                        page: None,
                        snippet: String::new(),
                        modified,
                        hidden,
                        author,
                    };
                    (0.0, hit)
                });
                e.0 += rank(if e.1.hidden { r + HIDDEN_AFTER } else { r });
                if with_text == Some(true) || with_text == Some(false) && e.1.snippet.is_empty() {
                    e.1.at = at;
                    e.1.page = page;
                    e.1.snippet = snippet;
                }
            }
        }
        for (r, p) in pages.into_iter().enumerate().chain(close_pages.into_iter().enumerate()) {
            let hidden = prefs.hidden(PrefKind::Book, &p.book.to_string());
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
                hidden,
                subject: of_book.get(p.book.to_string().as_str()).map(|s| tag(s)),
                author: None,
            };
            let after = if hidden { BOOKS_AFTER + HIDDEN_AFTER } else { BOOKS_AFTER };
            // Its words' snippet came first.
            fused.entry(format!("book:{}:{}", p.book, p.page)).or_insert((0.0, hit)).0 += rank(r + after);
        }

        let mut hits: Vec<(f64, Hit)> = fused.into_values().collect();
        hits.sort_by(|a, b| {
            b.0.total_cmp(&a.0).then_with(|| a.1.title.cmp(&b.1.title)).then_with(|| a.1.id.cmp(&b.1.id))
        });
        hits.truncate(DEPTH);
        let end = q.offset.saturating_add(q.limit);
        let more = hits.len() > end;
        let hits = hits.into_iter().skip(q.offset).take(q.limit).map(|(_, h)| h).collect();
        Ok(Found { hits, next: more.then_some(end), syncing })
    }

    /// The files and tasks whose text matches, best chunk each, those whose title matches, and those with a close
    /// text. Without words, the newest that are `within` come as the title matches.
    async fn items(
        &self,
        user: UserId,
        query: String,
        near: &[Vec<u8>],
        within: &Within<'_>,
    ) -> Result<(Vec<Row>, Vec<Row>, Vec<Row>)> {
        let filter = "i.user_id = $2 AND ($3::text IS NULL OR i.parent = $3) AND (i.kind = 'file' AND $5 OR i.kind = 'task' AND $6)
            AND ($7::text[] IS NULL OR i.parent = ANY($7)) AND ($8::text IS NULL OR i.author ILIKE '%' || $8 || '%')
            AND ($9::text IS NULL OR left(i.modified, 10) >= $9) AND ($10::text IS NULL OR left(i.modified, 10) <= $10)";
        // Ranked whole, then each file's best chunk, so one file's many chunks don't push the others out; the snippet
        // only for the hits.
        let text_sql = format!(
            "WITH q AS (SELECT to_tsquery('words', $1) AS q),
             ranked AS MATERIALIZED (
                 SELECT c.id AS chunk, i.ref, i.title, i.parent, i.place, i.modified, c.at, c.page, i.kind, i.author,
                     ts_rank_cd(c.words, q.q) AS score
                 FROM q, chunks c JOIN items i ON i.doc_id = c.doc_id
                 WHERE c.words @@ q.q AND {filter}),
             best AS (
                 SELECT * FROM (SELECT *, row_number() OVER (PARTITION BY ref ORDER BY score DESC) AS n FROM ranked) r
                 WHERE n = 1 ORDER BY score DESC LIMIT $4)
             SELECT b.ref, b.title, b.parent, b.place, b.modified, b.at, b.page,
                 ts_headline('words', c.text, q.q, '{HEADLINE}'), b.kind, b.author
             FROM q, best b JOIN chunks c ON c.id = b.chunk ORDER BY b.score DESC"
        );
        let title_sql = if query.is_empty() {
            format!(
                "SELECT i.ref, i.title, i.parent, i.place, i.modified, '', NULL::bigint, '', i.kind, i.author
                 FROM items i WHERE $1 = '' AND {filter}
                 ORDER BY i.modified DESC NULLS LAST, i.title LIMIT $4"
            )
        } else {
            format!(
                "SELECT i.ref, i.title, i.parent, i.place, i.modified, '', NULL::bigint, '', i.kind, i.author
                 FROM to_tsquery('words', $1) q, items i
                 WHERE i.words @@ q AND {filter}
                 ORDER BY ts_rank_cd(i.words, q) DESC LIMIT $4"
            )
        };
        // The same for the close texts, nearest first, with the chunk's start.
        let near_sql = format!(
            "WITH ranked AS MATERIALIZED (
                 SELECT c.id AS chunk, i.ref, i.title, i.parent, i.place, i.modified, c.at, c.page, i.kind, i.author,
                     x.score
                 FROM unnest($1::bytea[]) WITH ORDINALITY x(hash, score)
                 JOIN chunks c ON c.hash = x.hash JOIN items i ON i.doc_id = c.doc_id
                 WHERE {filter}),
             best AS (
                 SELECT * FROM (SELECT *, row_number() OVER (PARTITION BY ref ORDER BY score) AS n FROM ranked) r
                 WHERE n = 1 ORDER BY score LIMIT $4)
             SELECT b.ref, b.title, b.parent, b.place, b.modified, b.at, b.page, substr(c.text, 1, 200) || '…', b.kind,
                 b.author
             FROM best b JOIN chunks c ON c.id = b.chunk ORDER BY b.score"
        );
        let c = self.db.conn().await?;
        let depth = DEPTH as i64;
        let _turn = self.queries.acquire().await.expect("never closed");
        let t = within.tags;
        let rest: [&(dyn ToSql + Sync); 9] = [
            &user,
            &within.course,
            &depth,
            &within.files,
            &within.tasks,
            &within.courses,
            &t.from,
            &t.after,
            &t.before,
        ];
        let by_words: Vec<&(dyn ToSql + Sync)> = std::iter::once(&query as _).chain(rest).collect();
        let by_vector: Vec<&(dyn ToSql + Sync)> = std::iter::once(&near as _).chain(rest).collect();
        // One connection runs the three queries in a pipeline; without words only the titles' one.
        let (text, titles, close) = if query.is_empty() {
            (vec![], c.query(&title_sql, &by_words).await?, vec![])
        } else {
            tokio::try_join!(
                c.query(&text_sql, &by_words),
                c.query(&title_sql, &by_words),
                c.query(&near_sql, &by_vector),
            )?
        };
        let row = |r: &deadpool_postgres::tokio_postgres::Row| -> Row {
            let (a, b, c, d, e) = (r.get(0), r.get(1), r.get(2), r.get(3), r.get(4));
            (
                a,
                b,
                c,
                d,
                e,
                r.get(5),
                r.get(6),
                r.get::<_, &str>(7).split_whitespace().collect::<Vec<_>>().join(" "),
                r.get(8),
                r.get(9),
            )
        };
        Ok((text.iter().map(row).collect(), titles.iter().map(row).collect(), close.iter().map(row).collect()))
    }
}
