//! digi4school books for each user, written by an AI. Only the session cookie of a login is stored, never the
//! password: when digi4school ends the session, the user logs in again. A login digi4school rejected is never
//! sent again while the server runs, and the next one waits a minute, because digi4school locks accounts.
//!
//! A downloaded book is a row in `books`, its pages' text in `book_pages` (searched through FTS5), and its page
//! SVGs and cover under DATA_DIR/books/<user>/<book>/. The files are only a copy of digi4school: a book counts as
//! downloaded when its row says so and its folder has the `complete` mark the download writes last, so a book whose
//! files are gone downloads them again, and files without a row go at the start.

mod download;
pub mod place;
pub mod routes;

use std::{
    collections::{HashMap, HashSet},
    ffi::OsString,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use axum::http::StatusCode;
use deadpool_postgres::tokio_postgres::Row;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use utoipa::ToSchema;

use crate::{
    config::Config,
    db::{Db, UserId},
    error::{Code, Error, Result, Service, truncate},
    prefs::{Kind, Prefs},
};

const SERVICE: &str = "digi4school";
const SHELF_TTL: Duration = Duration::from_secs(300);
const COOLDOWN: Duration = Duration::from_secs(60);
/// Search snippets mark hits with these, since brackets occur in book text.
pub(crate) const MARK_ON: char = '\u{2}';
pub(crate) const MARK_OFF: char = '\u{3}';
/// `ts_headline` options: about 14 words around the matches, marked with [`MARK_ON`] and [`MARK_OFF`].
pub(crate) const HEADLINE: &str = "StartSel=\"\u{2}\", StopSel=\"\u{3}\", MaxWords=14, MinWords=5, MaxFragments=1";

#[derive(Serialize, Deserialize)]
struct Login {
    user: String,
    /// `None` once digi4school ended the session.
    session: Option<String>,
}

#[derive(Deserialize, ToSchema)]
#[schema(as = books::LoginInput)]
pub struct LoginInput {
    #[serde(default)]
    user: String,
    #[serde(default)]
    password: String,
}

#[derive(Default)]
struct UserState {
    /// Serializes logins, so a login and a request with the old session don't cross.
    busy: tokio::sync::Mutex<()>,
    client: Mutex<Option<digi4school::Client>>,
    shelf: Mutex<Option<(Instant, Arc<Vec<digi4school::Book>>)>>,
    /// Hashes of the logins digi4school rejected.
    rejected: Mutex<HashSet<[u8; 32]>>,
    cooldown: Mutex<Option<Instant>>,
}

#[derive(Clone)]
pub struct Books {
    sites: digi4school::Sites,
    db: Arc<Db>,
    root: PathBuf,
    users: Arc<Mutex<HashMap<UserId, Arc<UserState>>>>,
    jobs: download::Jobs,
    /// Books downloading at once over all users; each holds a few pages in memory.
    downloads: Arc<tokio::sync::Semaphore>,
    /// Searches running at once, so they leave database readers free for the short lookups.
    searches: Arc<tokio::sync::Semaphore>,
    /// Bytes each user's books may take on disk.
    quota: u64,
}

/// Where `ServeFile::precompressed_br` looks for the compressed copy of `file`.
fn brotli_copy(file: &Path) -> PathBuf {
    let mut name = OsString::from(file);
    name.push(".br");
    name.into()
}

/// Writes through a temporary file of its own, so a request at the same time never sends a half-written copy.
fn compress(file: &Path, to: &Path) -> std::io::Result<()> {
    let svg = std::fs::read(file)?;
    let mut tmp = OsString::from(to);
    tmp.push(format!(".{}.tmp", rand::random::<u64>()));
    let params = brotli::enc::BrotliEncoderParams { quality: 5, ..Default::default() };
    brotli::BrotliCompress(&mut &svg[..], &mut std::fs::File::create(&tmp)?, &params)?;
    std::fs::rename(tmp, to)
}

fn not_connected(detail: &str) -> Error {
    Error::not_connected(Service::Digi4school, detail)
}

fn not_found(detail: &str) -> Error {
    Error::not_found(detail)
}

impl From<digi4school::Error> for Error {
    fn from(e: digi4school::Error) -> Self {
        use digi4school::Error as E;
        match e {
            E::InvalidLogin | E::SessionExpired => not_connected("digi4school ended the session, log in again"),
            E::OpenFailed | E::BadPath(_) | E::Http(_) => {
                tracing::warn!("digi4school: {e}");
                Error::new(StatusCode::BAD_GATEWAY, Code::Upstream, truncate(e.to_string(), 300))
                    .of(Service::Digi4school)
            }
        }
    }
}

#[derive(Serialize, Deserialize, Clone, ToSchema)]
#[schema(as = books::Page)]
pub struct Page {
    pub label: String,
    w: f64,
    h: f64,
}

#[derive(Serialize, Deserialize, Clone, ToSchema)]
#[schema(as = books::TocEntry)]
pub struct TocEntry {
    pub title: String,
    pub page: usize,
}

/// A `books` row without the page sizes and contents, which the shelf does not need.
struct Summary {
    code: String,
    title: String,
    publisher: String,
    state: String,
    error: Option<String>,
    place: i64,
    pages: u32,
    has_text: bool,
}

impl Summary {
    const COLUMNS: &str = "code, title, publisher, state, error, place, page_count, has_text";

    fn from_row(r: &Row, at: usize) -> Self {
        Self {
            code: r.get(at),
            title: r.get(at + 1),
            publisher: r.get(at + 2),
            state: r.get(at + 3),
            error: r.get(at + 4),
            place: r.get(at + 5),
            pages: r.get::<_, i64>(at + 6) as u32,
            has_text: r.get(at + 7),
        }
    }
}

/// A whole `books` row.
struct Stored {
    summary: Summary,
    pages: Vec<Page>,
    toc: Vec<TocEntry>,
}

impl Stored {
    fn from_row(r: &Row) -> Self {
        Self {
            summary: Summary::from_row(r, 0),
            pages: serde_json::from_str(r.get(8)).unwrap_or_default(),
            toc: serde_json::from_str(r.get(9)).unwrap_or_default(),
        }
    }
}

/// Where a book's download stands, as the website reads it.
#[derive(Serialize, ToSchema)]
#[schema(as = books::State)]
pub struct State {
    state: Progress,
    pages: usize,
    done: usize,
    error: Option<String>,
    text: bool,
}

#[derive(Serialize, Clone, Copy, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "lowercase")]
#[schema(as = books::Progress)]
pub enum Progress {
    /// Never opened.
    None,
    /// No text yet.
    Loading,
    /// The text is there, the pages are loading.
    Text,
    /// The text is there, the download stopped.
    Partial,
    Ready,
    Error,
}

#[derive(Serialize, ToSchema)]
#[schema(as = books::ShelfBook)]
pub struct ShelfBook {
    pub id: i64,
    pub code: String,
    /// The own name, else digi4school's title.
    pub name: String,
    pub original: String,
    pub hidden: bool,
    publisher: String,
    cover: bool,
    #[serde(flatten)]
    state: State,
}

#[derive(Serialize, ToSchema)]
#[schema(as = books::Shelf)]
pub struct Shelf {
    #[serde(flatten)]
    status: Status,
    pub books: Vec<ShelfBook>,
}

#[derive(Serialize, ToSchema)]
#[schema(as = books::Status)]
pub struct Status {
    connected: bool,
    user: String,
    /// A login is stored but digi4school ended its session.
    blocked: bool,
}

#[derive(Serialize, ToSchema)]
#[schema(as = books::Book)]
pub struct Book {
    pub id: i64,
    pub title: String,
    pub publisher: String,
    pub pages: Vec<Page>,
    pub toc: Vec<TocEntry>,
    pub state: Progress,
    pub done: usize,
    pub error: Option<String>,
    pub text: bool,
}

#[derive(Serialize, ToSchema)]
#[schema(as = books::Hit)]
pub struct Hit {
    pub book: i64,
    pub page: i64,
    pub label: String,
    pub snippet: String,
    pub title: String,
}

impl Books {
    pub fn new(config: &Config, db: Arc<Db>) -> Self {
        Self {
            sites: config.upstreams.books.clone(),
            root: config.data_dir.join("books"),
            db,
            users: Arc::default(),
            jobs: download::Jobs::default(),
            downloads: Arc::new(tokio::sync::Semaphore::new(2)),
            searches: Arc::new(tokio::sync::Semaphore::new(2)),
            quota: config.book_quota_gb << 30,
        }
    }

    fn state(&self, user: UserId) -> Arc<UserState> {
        self.users.lock().expect("lock").entry(user).or_default().clone()
    }

    fn new_client(&self, session: Option<&str>) -> Result<digi4school::Client> {
        let http =
            reqwest::Client::builder().connect_timeout(Duration::from_secs(15)).read_timeout(Duration::from_secs(60));
        Ok(digi4school::Client::new(http, self.sites.clone(), session)?)
    }

    async fn login(&self, user: UserId) -> Result<Option<Login>> {
        self.db.login(user, SERVICE).await
    }

    pub async fn status(&self, user: UserId) -> Result<Status> {
        let login = self.login(user).await?;
        Ok(Status {
            connected: login.is_some(),
            blocked: login.as_ref().is_some_and(|l| l.session.is_none()),
            user: login.map(|l| l.user).unwrap_or_default(),
        })
    }

    /// Logs in once and stores the session only when digi4school accepts the login.
    pub async fn set_login(&self, user: UserId, input: LoginInput) -> Result<()> {
        let fail = |m: &str| Error::login_refused(Service::Digi4school, m);
        let email = input.user.trim();
        if email.is_empty() || input.password.is_empty() {
            return Err(fail("Email and password are needed"));
        }
        let state = self.state(user);
        let _busy = state.busy.lock().await;
        let key: [u8; 32] = Sha256::digest([email, &input.password].join("\0")).into();
        if state.rejected.lock().expect("lock").contains(&key) {
            return Err(fail("digi4school already rejected this login"));
        }
        if state.cooldown.lock().expect("lock").is_some_and(|until| Instant::now() < until) {
            return Err(fail("digi4school just rejected a login, try again in a minute"));
        }

        let client = self.new_client(None)?;
        match client.login(email, &input.password).await {
            Ok(()) => {}
            Err(digi4school::Error::InvalidLogin) => {
                state.rejected.lock().expect("lock").insert(key);
                *state.cooldown.lock().expect("lock") = Some(Instant::now() + COOLDOWN);
                return Err(fail("Wrong email or password"));
            }
            Err(e) => return Err(fail(&truncate(format!("Couldn't check the login at digi4school ({e})"), 300))),
        }
        self.db.set_login(user, SERVICE, &Login { user: email.to_owned(), session: client.session() }).await?;
        *state.client.lock().expect("lock") = Some(client);
        *state.shelf.lock().expect("lock") = None;
        Ok(())
    }

    /// Drops the stored login and session; downloaded books stay.
    pub async fn forget(&self, user: UserId) -> Result<()> {
        let state = self.state(user);
        let _busy = state.busy.lock().await;
        self.db.delete_login(user, SERVICE).await?;
        *state.client.lock().expect("lock") = None;
        *state.shelf.lock().expect("lock") = None;
        Ok(())
    }

    async fn client(&self, user: UserId, state: &UserState) -> Result<digi4school::Client> {
        if let Some(c) = &*state.client.lock().expect("lock") {
            return Ok(c.clone());
        }
        let session = self.login(user).await?.and_then(|l| l.session);
        let session = session.ok_or_else(|| not_connected("digi4school is not connected"))?;
        let client = self.new_client(Some(&session))?;
        *state.client.lock().expect("lock") = Some(client.clone());
        Ok(client)
    }

    /// Keeps the session digi4school renewed, or forgets it when digi4school ended it.
    async fn settle<T>(
        &self,
        user: UserId,
        state: &UserState,
        client: &digi4school::Client,
        out: &digi4school::Result<T>,
    ) -> Result<()> {
        let Some(mut login) = self.login(user).await? else { return Ok(()) };
        let session = match out {
            Err(digi4school::Error::SessionExpired) => {
                *state.client.lock().expect("lock") = None;
                None
            }
            _ => client.session(),
        };
        if session != login.session {
            login.session = session;
            self.db.set_login(user, SERVICE, &login).await?;
        }
        Ok(())
    }

    async fn remote_shelf(&self, user: UserId, refresh: bool) -> Result<Arc<Vec<digi4school::Book>>> {
        let state = self.state(user);
        let asked = Instant::now();
        // A request that waited for the lock takes the shelf fetched meanwhile instead of fetching it again.
        let cached = || match &*state.shelf.lock().expect("lock") {
            Some((at, books)) if (!refresh && at.elapsed() < SHELF_TTL) || *at > asked => Some(books.clone()),
            _ => None,
        };
        if let Some(books) = cached() {
            return Ok(books);
        }
        let _busy = state.busy.lock().await;
        if let Some(books) = cached() {
            return Ok(books);
        }
        let client = self.client(user, &state).await?;
        let out = client.shelf().await;
        self.settle(user, &state, &client, &out).await?;
        let books = Arc::new(out?);
        *state.shelf.lock().expect("lock") = Some((Instant::now(), books.clone()));
        Ok(books)
    }

    async fn stored(&self, user: UserId, id: i64) -> Result<Option<Stored>> {
        let sql = format!("SELECT {}, pages, toc FROM books WHERE user_id = $1 AND id = $2", Summary::COLUMNS);
        Ok(self.db.conn().await?.query_opt(&sql, &[&user, &id]).await?.as_ref().map(Stored::from_row))
    }

    fn book_dir(&self, user: UserId, id: i64) -> PathBuf {
        self.root.join(user.0.to_string()).join(id.to_string())
    }

    fn page_file(&self, user: UserId, id: i64, n: usize) -> PathBuf {
        self.book_dir(user, id).join("p").join(format!("{n}.svg"))
    }

    fn cover_file(&self, user: UserId, id: i64) -> PathBuf {
        self.book_dir(user, id).join("cover.jpg")
    }

    fn complete_file(&self, user: UserId, id: i64) -> PathBuf {
        self.book_dir(user, id).join("complete")
    }

    /// Drops the folders of books without a row. Only at the start, before a download can make a folder for a row
    /// this has not read.
    pub async fn sweep(&self) -> Result<()> {
        let sql = "SELECT user_id, id FROM books";
        let rows = self.db.conn().await?.query(sql, &[]).await?;
        let kept: HashSet<(i64, i64)> = rows.iter().map(|r| (r.get::<_, UserId>(0).0, r.get(1))).collect();
        let Ok(users) = std::fs::read_dir(&self.root) else { return Ok(()) };
        for user in users {
            let user = user?;
            let Some(uid) = user.file_name().to_str().and_then(|n| n.parse::<i64>().ok()) else { continue };
            let mut left = false;
            for book in std::fs::read_dir(user.path())? {
                let book = book?;
                match book.file_name().to_str().and_then(|n| n.parse::<i64>().ok()) {
                    Some(id) if !kept.contains(&(uid, id)) => tokio::fs::remove_dir_all(book.path()).await?,
                    _ => left = true,
                }
            }
            if !left {
                tokio::fs::remove_dir(user.path()).await?;
            }
        }
        Ok(())
    }

    fn local_state(&self, user: UserId, id: i64, stored: Option<&Summary>) -> State {
        let gone = stored.is_some_and(|s| s.state == "ready") && !self.complete_file(user, id).is_file();
        let pages = stored.map_or(0, |s| s.pages as usize);
        let mut out = State {
            state: match stored.map(|s| s.state.as_str()) {
                Some("loading") => Progress::Loading,
                Some("text") => Progress::Text,
                Some("ready") => Progress::Ready,
                Some(_) => Progress::Error,
                None => Progress::None,
            },
            pages,
            done: 0,
            error: stored.and_then(|s| s.error.clone()),
            text: stored.is_some_and(|s| s.has_text),
        };
        if gone {
            out.state = if out.text { Progress::Partial } else { Progress::Error };
            out.error.get_or_insert_with(|| "The pages are gone".into());
        } else if out.state == Progress::Ready {
            out.done = pages;
        }
        match self.jobs.progress(user, id) {
            Some((done, total)) => (out.done, out.pages) = (done, if total > 0 { total } else { pages }),
            // A download a restart stopped.
            None if out.state == Progress::Loading => {
                out.state = Progress::Error;
                out.error.get_or_insert_with(|| "The download stopped".into());
            }
            None if out.state == Progress::Text => out.state = Progress::Partial,
            None => {}
        }
        out
    }

    /// The account's shelf joined with what is downloaded; without a login only the downloaded books.
    pub async fn shelf(&self, user: UserId, refresh: bool) -> Result<Shelf> {
        let remote = match self.remote_shelf(user, refresh).await {
            Ok(books) => books.to_vec(),
            Err(e) if e.is(Code::NotConnected) => vec![],
            Err(e) => return Err(e),
        };
        let sql = format!("SELECT id, {} FROM books WHERE user_id = $1 ORDER BY id", Summary::COLUMNS);
        let rows = self.db.conn().await?.query(&sql, &[&user]).await?;
        let mut local: Vec<(i64, Summary)> = rows.iter().map(|r| (r.get(0), Summary::from_row(r, 1))).collect();

        let mut books: Vec<ShelfBook> = vec![];
        for b in remote {
            let stored = local.iter().position(|(id, _)| *id == b.id).map(|i| local.remove(i).1);
            books.push(self.shelf_book(user, b.id, b.code, b.title, b.publisher, stored.as_ref()));
        }
        for (id, s) in local {
            let (code, title, publisher) = (s.code.clone(), s.title.clone(), s.publisher.clone());
            books.push(self.shelf_book(user, id, code, title, publisher, Some(&s)));
        }
        let prefs = Prefs::load(&self.db, user).await?;
        for b in &mut books {
            let id = b.id.to_string();
            b.hidden = prefs.hidden(Kind::Book, &id);
            b.name = prefs.name(Kind::Book, &id, &b.original);
        }
        prefs.sort(Kind::Book, &mut books, |b| b.id.to_string());
        Ok(Shelf { status: self.status(user).await?, books })
    }

    fn shelf_book(
        &self,
        user: UserId,
        id: i64,
        code: String,
        title: String,
        publisher: String,
        s: Option<&Summary>,
    ) -> ShelfBook {
        ShelfBook {
            cover: self.cover_file(user, id).is_file(),
            state: self.local_state(user, id, s),
            id,
            code,
            original: title.clone(),
            name: title,
            hidden: false,
            publisher,
        }
    }

    fn shape(&self, user: UserId, id: i64, s: Stored) -> Book {
        let State { state, done, error, text, .. } = self.local_state(user, id, Some(&s.summary));
        let Summary { title, publisher, .. } = s.summary;
        Book { id, title, publisher, pages: s.pages, toc: s.toc, state, done, error, text }
    }

    /// The downloaded book; 404 when it never was.
    pub async fn book(&self, user: UserId, id: i64) -> Result<Book> {
        let s = self.stored(user, id).await?.ok_or_else(|| not_found("Book not downloaded"))?;
        Ok(self.shape(user, id, s))
    }

    /// Starts the download unless the book is there or loading, and answers the book as far as it is known. A
    /// download needs the account's shelf, so without a session it is 409.
    pub async fn open(&self, user: UserId, id: i64) -> Result<Book> {
        let stored = self.stored(user, id).await?;
        let current = stored.as_ref().is_some_and(|s| s.summary.state == "ready" && s.summary.place == download::PLACE)
            && self.complete_file(user, id).is_file();
        if !current {
            let shelf = self.remote_shelf(user, false).await?;
            let book = shelf.iter().find(|b| b.id == id).ok_or_else(|| not_found("No such book on the shelf"))?;
            let client = self.client(user, &self.state(user)).await?;
            self.start(user, client, book.clone(), stored).await?;
        }
        self.book(user, id).await
    }

    /// Drops a downloaded book: its files, then its rows and its text. A stop between the two leaves a row without
    /// files, which downloads again.
    pub async fn remove(&self, user: UserId, id: i64) -> Result<()> {
        self.jobs.stop(user, id);
        match tokio::fs::remove_dir_all(self.book_dir(user, id)).await {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
        let sql = "DELETE FROM books WHERE user_id = $1 AND id = $2";
        self.db.conn().await?.execute(sql, &[&user, &id]).await?;
        Ok(())
    }

    /// The page's text runs, `[x, top, width, height, text]` in SVG coordinates.
    pub async fn runs(&self, user: UserId, id: i64, n: usize) -> Result<String> {
        self.known(user, id, n).await?;
        let sql = "SELECT runs FROM book_pages WHERE user_id = $1 AND book_id = $2 AND n = $3";
        let row = self.db.conn().await?.query_opt(sql, &[&user, &id, &(n as i64)]).await?;
        Ok(row.map_or_else(|| "[]".into(), |r| r.get(0)))
    }

    /// The page's text in reading order; empty for a page without text.
    pub async fn page_text(&self, user: UserId, id: i64, n: usize) -> Result<String> {
        self.known(user, id, n).await?;
        let sql = "SELECT text FROM book_pages WHERE user_id = $1 AND book_id = $2 AND n = $3";
        let row = self.db.conn().await?.query_opt(sql, &[&user, &id, &(n as i64)]).await?;
        Ok(row.map(|r| r.get(0)).unwrap_or_default())
    }

    /// The page's SVG file, once it is downloaded.
    /// The page's SVG. Pages are a few hundred KB and never change, so the first request writes the brotli copy
    /// that the later ones send.
    pub async fn page(&self, user: UserId, id: i64, n: usize) -> Result<PathBuf> {
        self.known(user, id, n).await?;
        let file = self.page_file(user, id, n);
        if !file.is_file() {
            return Err(not_found("Page not downloaded yet"));
        }

        let br = brotli_copy(&file);
        if !br.is_file() {
            let svg = file.clone();
            tokio::task::spawn_blocking(move || compress(&svg, &br)).await.expect("compressing panicked")?;
        }
        Ok(file)
    }

    pub fn cover(&self, user: UserId, id: i64) -> Result<PathBuf> {
        let file = self.cover_file(user, id);
        if !file.is_file() {
            return Err(not_found("No cover"));
        }
        Ok(file)
    }

    async fn known(&self, user: UserId, id: i64, n: usize) -> Result<()> {
        let sql = "SELECT page_count FROM books WHERE user_id = $1 AND id = $2";
        let pages: Option<i64> = self.db.conn().await?.query_opt(sql, &[&user, &id]).await?.map(|r| r.get(0));
        let pages = pages.ok_or_else(|| not_found("Book not downloaded"))?;
        if !(1..=pages).contains(&(n as i64)) {
            return Err(not_found("No such page"));
        }
        Ok(())
    }

    /// Pages whose text has a hash in `near`, nearest first; the snippet is the page's start.
    pub async fn near(&self, user: UserId, near: &[Vec<u8>], book: Option<i64>, limit: usize) -> Result<Vec<Hit>> {
        let sql = "SELECT p.book_id, p.n, p.label, substr(p.text, 1, 200), b.title
                   FROM unnest($1::bytea[]) WITH ORDINALITY x(hash, i) JOIN book_pages p ON p.hash = x.hash
                   JOIN books b ON b.user_id = p.user_id AND b.id = p.book_id
                   WHERE p.user_id = $2 AND ($3::bigint IS NULL OR p.book_id = $3) ORDER BY x.i LIMIT $4";
        let rows = self.db.conn().await?.query(sql, &[&near, &user, &book, &(limit as i64)]).await?;
        Ok(rows
            .iter()
            .map(|r| Hit {
                book: r.get(0),
                page: r.get(1),
                label: r.get(2),
                snippet: r.get::<_, &str>(3).split_whitespace().collect::<Vec<_>>().join(" ") + "…",
                title: r.get(4),
            })
            .collect())
    }

    /// Hits with the snippet marked by [`MARK_ON`] and [`MARK_OFF`] and the book's title: in one book by page, else by
    /// relevance.
    pub async fn search(&self, user: UserId, q: &str, book: Option<i64>, limit: usize) -> Result<Vec<Hit>> {
        let query = fts_query(q);
        if query.is_empty() {
            return Ok(vec![]);
        }
        let order = if book.is_some() { "n" } else { "score DESC" };
        // Ranked first, so only the hits get a headline.
        let sql = format!(
            "WITH q AS (SELECT to_tsquery('words', $1) AS q),
             hits AS (
                 SELECT p.id, p.n, ts_rank_cd(p.words, q.q) AS score FROM q, book_pages p
                 WHERE p.words @@ q.q AND p.user_id = $2 AND ($3::bigint IS NULL OR p.book_id = $3)
                 ORDER BY {order} LIMIT $4)
             SELECT p.book_id, p.n, p.label, ts_headline('words', p.text, q.q, '{HEADLINE}'), b.title
             FROM q, hits h JOIN book_pages p ON p.id = h.id JOIN books b ON b.user_id = p.user_id AND b.id = p.book_id
             ORDER BY h.{order}"
        );
        let _turn = self.searches.acquire().await.expect("never closed");
        let rows = self.db.conn().await?.query(&sql, &[&query, &user, &book, &(limit as i64)]).await?;
        Ok(rows
            .iter()
            .map(|r| Hit {
                book: r.get(0),
                page: r.get(1),
                label: r.get(2),
                snippet: r.get::<_, &str>(3).split_whitespace().collect::<Vec<_>>().join(" "),
                title: r.get(4),
            })
            .collect())
    }
}

/// A `tsquery` of the first 12 different words, each a prefix except single characters (a prefix of one letter matches
/// nearly everything, slowly). The `words` configuration drops accents and makes ß ss on both sides; ae, oe and ue
/// find ä, ö and ü here (gruen, grün). Every word is quoted, so nothing in it is an operator.
pub(crate) fn fts_query(q: &str) -> String {
    static WORD: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"\w+").expect("static regex"));
    // Lowercase first, so STRASSE finds Straße too.
    let mut words: Vec<String> = vec![];
    for w in WORD.find_iter(q).map(|w| w.as_str().to_lowercase()) {
        if words.len() == 12 {
            break;
        }
        if !words.contains(&w) {
            words.push(w);
        }
    }
    words
        .into_iter()
        .map(|w| {
            let star = if w.chars().nth(1).is_some() { ":*" } else { "" };
            let mut variants = vec![w.clone(), w.replace("ae", "a").replace("oe", "o").replace("ue", "u")];
            variants.dedup();
            let alt = variants.iter().map(|v| format!("'{v}'{star}")).collect::<Vec<_>>().join(" | ");
            if variants.len() > 1 { format!("({alt})") } else { alt }
        })
        .collect::<Vec<_>>()
        .join(" & ")
}

#[cfg(test)]
mod tests {
    use super::fts_query;

    #[test]
    fn queries_are_prefixes_with_both_spellings() {
        assert_eq!(fts_query("Straße and"), "'straße':* & 'and':*");
        assert_eq!(fts_query("  \"*)' "), "");
        assert_eq!(fts_query("Gruen gruen C"), "('gruen':* | 'grun':*) & 'c'");
    }
}
