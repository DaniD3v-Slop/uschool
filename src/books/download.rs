//! Downloading a book, written by an AI: one task per book fetches its pages a few at a time, places the text
//! of `content.xml` on them and stores both. The first pages of every volume come first, since they fix where the
//! text goes; once the text is stored the book is searchable while the rest loads.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::Path,
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
};

use base64::Engine;
use digi4school::{
    Viewer,
    files::{self, ContentPage},
};
use futures_util::{FutureExt, StreamExt, TryStreamExt, stream};
use regex::Regex;
use tokio::task::{AbortHandle, spawn_blocking};

use super::{
    Books, Page, Stored, TocEntry,
    place::{self, Glyphs, Run, Sample},
};
use crate::{
    db::UserId,
    error::{Code, Error, Result, Service, truncate},
};

/// The text placement version: books placed by an older one are downloaded again.
pub const PLACE: i64 = 3;
const PARALLEL: usize = 4;
/// Pages per volume loaded before the text, to place it with.
const FIRST_PAGES: usize = 12;
const MAX_IMAGE: usize = 20 << 20;
/// A page with its images inlined; images past it are left out.
const MAX_PAGE: usize = 48 << 20;
const FALLBACK_SIZE: (f64, f64) = (900.0, 1270.0);

#[derive(Default)]
struct Progress {
    done: AtomicUsize,
    total: AtomicUsize,
}

struct Job {
    progress: Arc<Progress>,
    abort: AbortHandle,
}

/// The running downloads by (user, book).
#[derive(Clone, Default)]
pub struct Jobs(Arc<Mutex<HashMap<(UserId, i64), Job>>>);

impl Jobs {
    pub fn progress(&self, user: UserId, id: i64) -> Option<(usize, usize)> {
        let jobs = self.0.lock().expect("lock");
        let p = &jobs.get(&(user, id))?.progress;
        Some((p.done.load(Ordering::Relaxed), p.total.load(Ordering::Relaxed)))
    }

    pub fn stop(&self, user: UserId, id: i64) {
        if let Some(job) = self.0.lock().expect("lock").remove(&(user, id)) {
            job.abort.abort();
        }
    }

    /// Forgets the job unless a newer one replaced it.
    fn finish(&self, key: (UserId, i64), progress: &Arc<Progress>) {
        let mut jobs = self.0.lock().expect("lock");
        if jobs.get(&key).is_some_and(|j| Arc::ptr_eq(&j.progress, progress)) {
            jobs.remove(&key);
        }
    }
}

/// One volume of a book: its folder in the viewer (empty when the book has none) and what it holds.
struct Volume {
    prefix: String,
    nested: bool,
    count: usize,
    content: BTreeMap<usize, ContentPage>,
}

impl Volume {
    fn svg(&self, i: usize) -> String {
        if self.nested { format!("{}{i}/{i}.svg", self.prefix) } else { format!("{}{i}.svg", self.prefix) }
    }
}

/// A page of the whole book: its number, its volume and its number in there.
struct Slot {
    n: usize,
    volume: usize,
    i: usize,
    label: String,
    size: Option<(f64, f64)>,
}

impl Books {
    /// Stores the book as loading and starts its download, unless one runs already.
    pub(super) async fn start(
        &self,
        user: UserId,
        client: digi4school::Client,
        book: digi4school::Book,
        old: Option<Stored>,
    ) -> Result<()> {
        let key = (user, book.id);
        if self.jobs.0.lock().expect("lock").contains_key(&key) {
            return Ok(());
        }
        let sql =
            "INSERT INTO books (user_id, id, code, title, publisher, state) VALUES ($1, $2, $3, $4, $5, 'loading')
                   ON CONFLICT (user_id, id) DO UPDATE SET code = $3, title = $4, publisher = $5, state = 'loading',
                   error = NULL";
        let c = self.db.conn().await?;
        c.execute(sql, &[&user, &book.id, &book.code, &book.title, &book.publisher]).await?;
        drop(c);
        let mut jobs = self.jobs.0.lock().expect("lock");
        if jobs.contains_key(&key) {
            return Ok(());
        }
        let old_pages = old.map(|s| s.pages).unwrap_or_default();
        let progress = Arc::new(Progress { done: 0.into(), total: old_pages.len().into() });
        let (this, p) = (self.clone(), progress.clone());
        let task = tokio::spawn(async move {
            let _permit = this.downloads.clone().acquire_owned().await.expect("never closed");
            // A panic ends this book as an error instead of leaving it loading.
            let done = std::panic::AssertUnwindSafe(this.download(user, &client, &book, old_pages, &p)).catch_unwind();
            let done = done.await.unwrap_or_else(|_| Err(Error::Internal(std::io::Error::other("download panicked"))));
            if let Err(e) = done {
                let e = match e {
                    Error::Api { detail, .. } => detail,
                    e => e.to_string(),
                };
                tracing::warn!("book {} of user {}: {e}", book.id, user.0);
                let error = truncate(e, 300);
                let set = "UPDATE books SET state = 'error', error = $3 WHERE user_id = $1 AND id = $2";
                let set =
                    async { Ok::<_, Error>(this.db.conn().await?.execute(set, &[&user, &book.id, &error]).await?) };
                if let Err(e) = set.await {
                    tracing::error!("book {}: {e}", book.id);
                }
            }
            this.jobs.finish(key, &p);
        });
        jobs.insert(key, Job { progress, abort: task.abort_handle() });
        Ok(())
    }

    async fn download(
        &self,
        user: UserId,
        client: &digi4school::Client,
        book: &digi4school::Book,
        old_pages: Vec<Page>,
        progress: &Progress,
    ) -> Result<()> {
        let id = book.id;
        tokio::fs::create_dir_all(self.book_dir(user, id).join("p")).await?;
        // Another of the user's books downloading at the same time isn't counted: the overshoot stays below a book.
        let user_dir = self.root.join(user.0.to_string());
        let used = AtomicU64::new(spawn_blocking(move || disk_use(&user_dir)).await.expect("walk panicked"));
        let viewer = client.open(&book.code).await?;

        let root = files::Index::parse(&viewer.index);
        let prefixes = if root.volumes.is_empty() { vec![String::new()] } else { root.volumes.clone() };
        let mut volumes = vec![];
        let mut slots: Vec<Slot> = vec![];
        let mut toc = vec![];
        for prefix in prefixes {
            let own;
            let index = if prefix.is_empty() {
                &root
            } else {
                own = files::Index::parse(&text(viewer.get(&prefix).await?).unwrap_or_default());
                &own
            };
            let content = text(viewer.get(&format!("{prefix}assets/content.xml")).await?)
                .map_or_else(BTreeMap::new, |x| files::content(&x));
            let count = index.page_count(content.keys().next_back().copied().unwrap_or(0));
            let nested = viewer.get(&format!("{prefix}1.svg")).await?.is_none();
            let bookmarks = text(viewer.get(&format!("{prefix}bookmarks/bookmarks.js")).await?)
                .map_or_else(Vec::new, |js| files::bookmarks(&js));
            toc.extend(
                bookmarks
                    .into_iter()
                    .filter(|b| (1..=count).contains(&b.page))
                    .map(|b| TocEntry { title: b.title, page: slots.len() + b.page }),
            );
            let cover = self.cover_file(user, id);
            if !cover.is_file()
                && let Some(thumb) = viewer.get(&format!("{prefix}thumbnails/1.jpg")).await?
            {
                write(&cover, &thumb.bytes).await?;
            }
            let labels = index.labels(count);
            let (volume, before) = (volumes.len(), slots.len());
            slots.extend(labels.into_iter().enumerate().map(|(i, label)| Slot {
                n: before + i + 1,
                volume,
                i: i + 1,
                label,
                size: None,
            }));
            volumes.push(Volume { prefix, nested, count, content });
        }
        if slots.is_empty() {
            return Err(Error::new(axum::http::StatusCode::BAD_GATEWAY, Code::Upstream, "The book has no pages")
                .of(Service::Digi4school));
        }
        progress.total.store(slots.len(), Ordering::Relaxed);
        // Sizes of the pages an earlier run left on disk.
        for (slot, page) in slots.iter_mut().zip(&old_pages) {
            if page.w > 0.0 && page.label == slot.label {
                slot.size = Some((page.w, page.h));
            }
        }

        // 1. The first pages of every volume, then the text.
        let mut first: Vec<usize> = vec![];
        let mut start = 0;
        for v in &volumes {
            first.extend(start..start + v.count.min(FIRST_PAGES));
            start += v.count;
        }
        let mut glyphs: HashMap<usize, Glyphs> = HashMap::new();
        let fetch = Fetch { books: self, user, id, viewer: &viewer, progress, used: &used };
        let fetched: Vec<_> = stream::iter(first.clone())
            .map(|n| {
                let (slot, volume) = (&slots[n], &volumes[slots[n].volume]);
                let fallback = volume.content.get(&slot.i).map_or(FALLBACK_SIZE, |c| (c.width, c.height));
                fetch.page(volume, slot, fallback, true)
            })
            .buffered(PARALLEL)
            .try_collect()
            .await?;
        for (&n, got) in first.iter().zip(fetched) {
            if let Some((size, g)) = got {
                slots[n].size = Some(size);
                glyphs.extend(g.map(|g| (n, g)));
            }
        }
        let default = slots.iter().find_map(|s| s.size);

        let (volumes, glyphs, placed) = spawn_blocking(move || {
            let placed = place_all(&volumes, &glyphs, default);
            (volumes, glyphs, placed)
        })
        .await
        .expect("placing text panicked");
        let has_text = placed.iter().any(|r| !r.is_empty());
        self.store_text(user, id, &slots, &placed).await?;
        let pages = |slots: &[Slot]| -> Vec<Page> {
            let d = default.unwrap_or(FALLBACK_SIZE);
            slots
                .iter()
                .map(|s| Page { label: s.label.clone(), w: s.size.unwrap_or(d).0, h: s.size.unwrap_or(d).1 })
                .collect()
        };
        let set = "UPDATE books SET state = 'text', pages = $3, toc = $4, has_text = $5 WHERE user_id = $1 AND id = $2";
        let c = self.db.conn().await?;
        c.execute(set, &[&user, &id, &json(&pages(&slots)), &json(&toc), &has_text]).await?;
        drop(c);

        // 2. Every other page.
        let first: HashSet<usize> = first.into_iter().collect();
        let rest: Vec<usize> = (0..slots.len()).filter(|n| !first.contains(n)).collect();
        let default_size = default.unwrap_or(FALLBACK_SIZE);
        let sizes: Vec<_> = stream::iter(rest.clone())
            .map(|n| fetch.page(&volumes[slots[n].volume], &slots[n], default_size, false))
            .buffered(PARALLEL)
            .try_collect()
            .await?;
        for (&n, got) in rest.iter().zip(sizes) {
            if let Some((size, _)) = got {
                slots[n].size = Some(size);
            }
        }
        let missing = (1..=slots.len()).filter(|&n| !self.page_file(user, id, n).is_file()).count();

        // 3. Every run onto its glyph row, from the pages on disk.
        if has_text {
            let files: Vec<_> = (0..slots.len()).map(|n| self.page_file(user, id, n + 1)).collect();
            let placed = spawn_blocking(move || {
                placed
                    .into_iter()
                    .enumerate()
                    .map(|(n, runs)| match std::fs::read_to_string(&files[n]) {
                        Ok(svg) if !glyphs.contains_key(&n) && !runs.is_empty() => {
                            place::place_page(&Glyphs::parse(&svg), runs)
                        }
                        _ => runs,
                    })
                    .collect::<Vec<_>>()
            })
            .await
            .expect("placing text panicked");
            self.store_text(user, id, &slots, &placed).await?;
        }
        let (state, error) =
            if missing == 0 { ("ready", None) } else { ("error", Some(format!("{missing} pages missing"))) };
        let set = "UPDATE books SET pages = $3, state = $4, error = $5, place = $6 WHERE user_id = $1 AND id = $2";
        if missing == 0 {
            write(&self.complete_file(user, id), b"").await?;
        }
        let c = self.db.conn().await?;
        c.execute(set, &[&user, &id, &json(&pages(&slots)), &state, &error, &PLACE]).await?;
        Ok(())
    }

    /// Replaces the book's page text and runs; `placed` holds every page's runs in book order.
    async fn store_text(&self, user: UserId, id: i64, slots: &[Slot], placed: &[Vec<Run>]) -> Result<()> {
        let rows: Vec<(i64, String, String, String)> = slots
            .iter()
            .zip(placed)
            .map(|(s, runs)| (s.n as i64, s.label.clone(), json(runs), place::page_text(runs)))
            .collect();
        let mut c = self.db.conn().await?;
        let tx = c.transaction().await?;
        tx.execute("DELETE FROM book_pages WHERE user_id = $1 AND book_id = $2", &[&user, &id]).await?;
        let insert = tx
            .prepare("INSERT INTO book_pages (user_id, book_id, n, label, runs, text) VALUES ($1, $2, $3, $4, $5, $6)")
            .await?;
        for (n, label, runs, text) in &rows {
            tx.execute(&insert, &[&user, &id, n, label, runs, text]).await?;
        }
        Ok(tx.commit().await?)
    }
}

/// What every page of one download needs.
struct Fetch<'a> {
    books: &'a Books,
    user: UserId,
    id: i64,
    viewer: &'a Viewer,
    progress: &'a Progress,
    /// Bytes the user's books take on disk.
    used: &'a AtomicU64,
}

impl Fetch<'_> {
    /// One page into its file: its size, and its glyphs when `glyphs` asks for them. A page an earlier run
    /// stored is only read back when its glyphs are needed. `None` when the viewer has no such page.
    async fn page(
        &self,
        volume: &Volume,
        slot: &Slot,
        fallback: (f64, f64),
        glyphs: bool,
    ) -> Result<Option<((f64, f64), Option<Glyphs>)>> {
        let out = self.load(volume, slot, fallback, glyphs).await;
        self.progress.done.fetch_add(1, Ordering::Relaxed);
        out
    }

    async fn load(
        &self,
        volume: &Volume,
        slot: &Slot,
        fallback: (f64, f64),
        glyphs: bool,
    ) -> Result<Option<((f64, f64), Option<Glyphs>)>> {
        let target = self.books.page_file(self.user, self.id, slot.n);
        if let Some(size) = slot.size
            && target.is_file()
        {
            if !glyphs {
                return Ok(Some((size, None)));
            }
            let svg = tokio::fs::read_to_string(&target).await?;
            return Ok(Some((size, Some(spawn_blocking(move || Glyphs::parse(&svg)).await.expect("parse panicked")))));
        }

        let path = volume.svg(slot.i);
        let Some(svg) = text(self.viewer.get(&path).await?) else { return Ok(None) };
        let size = match view_box(&svg) {
            Some(size) => size,
            None => {
                let html = text(self.viewer.get(&format!("{}.html", path.trim_end_matches(".svg"))).await?);
                html.as_deref().and_then(size_from_html).unwrap_or(fallback)
            }
        };
        let svg = with_size(&inline_images(self.viewer, &svg, &path).await?, size);
        self.claim(&target, svg.len()).await?;
        write(&target, svg.as_bytes()).await?;
        // After the new page is in place, so no request compresses the old one again.
        match tokio::fs::remove_file(super::brotli_copy(&target)).await {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
        let glyphs = if glyphs {
            Some(spawn_blocking(move || Glyphs::parse(&svg)).await.expect("parse panicked"))
        } else {
            None
        };
        Ok(Some((size, glyphs)))
    }

    /// Counts a page about to replace `target` against the user's quota.
    async fn claim(&self, target: &Path, len: usize) -> Result<()> {
        let old = tokio::fs::metadata(target).await.map_or(0, |m| m.len());
        let grow = (len as u64).saturating_sub(old);
        let quota = self.books.quota;
        if self.used.fetch_add(grow, Ordering::Relaxed) + grow > quota {
            self.used.fetch_sub(grow, Ordering::Relaxed);
            let gb = quota >> 30;
            return Err(Error::bad(format!(
                "Your books take up the {gb} GB this server allows; remove one to download more"
            )));
        }
        Ok(())
    }
}

/// Bytes the files below `dir` take.
fn disk_use(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else { return 0 };
    entries
        .flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => disk_use(&e.path()),
            _ => e.metadata().map_or(0, |m| m.len()),
        })
        .sum()
}

fn json(v: &impl serde::Serialize) -> String {
    serde_json::to_string(v).expect("JSON serializes")
}

/// Every volume's text placed on its pages: the book's offset from the first pages, then each sampled page's own
/// shift. Pages without a sample stay at the book's offset until step 3.
fn place_all(volumes: &[Volume], glyphs: &HashMap<usize, Glyphs>, default: Option<(f64, f64)>) -> Vec<Vec<Run>> {
    let mut out = vec![];
    for v in volumes {
        let start = out.len();
        let runs = |i: usize| -> Vec<Run> {
            v.content.get(&i).map_or_else(Vec::new, |c| {
                c.runs.iter().map(|r| Run(r.left, r.top, r.width, r.height, r.text.clone())).collect()
            })
        };
        let sampled: Vec<(usize, Vec<Run>)> = (1..=v.count.min(FIRST_PAGES))
            .filter(|i| glyphs.contains_key(&(start + i - 1)))
            .map(|i| (i, runs(i)))
            .collect();
        let samples: Vec<Sample> =
            sampled.iter().map(|(i, r)| Sample { glyphs: &glyphs[&(start + i - 1)], runs: r }).collect();
        let page = v.content.values().next();
        let mut scales = vec![1.0];
        if let (Some(cp), Some((w, h))) = (page, default)
            && cp.width > 0.0
            && cp.height > 0.0
        {
            scales.extend([w / cp.width, h / cp.height]);
        }
        // Without agreement the media box is centred on the page.
        let (scale, ox, oy) = place::fit_offset(&samples, &scales).unwrap_or_else(|| match (page, default) {
            (Some(cp), Some((w, h))) => (1.0, (cp.width - w) / 2.0, (cp.height - h) / 2.0),
            _ => (1.0, 0.0, 0.0),
        });
        let r1 = |v: f64| (v * 10.0).round() / 10.0;
        for i in 1..=v.count {
            let placed: Vec<Run> = runs(i)
                .into_iter()
                .map(|Run(x, y, w, h, t)| Run(r1(x * scale - ox), r1(y * scale - oy), r1(w * scale), r1(h * scale), t))
                .collect();
            out.push(match glyphs.get(&(start + i - 1)) {
                Some(g) => place::place_page(g, placed),
                None => placed,
            });
        }
    }
    out
}

fn text(file: Option<digi4school::File>) -> Option<String> {
    file.map(|f| String::from_utf8_lossy(&f.bytes).into_owned())
}

/// Writes through a temporary file, so a page is never seen half written.
async fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = path.with_extension("tmp");
    tokio::fs::write(&tmp, bytes).await?;
    Ok(tokio::fs::rename(&tmp, path).await?)
}

static SVG_TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<svg\b[^>]*>").expect("static regex"));

fn view_box(svg: &str) -> Option<(f64, f64)> {
    static VIEW_BOX: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"viewBox="\s*[-\d.]+[ ,]+[-\d.]+[ ,]+([\d.]+)[ ,]+([\d.]+)\s*""#).expect("static regex")
    });
    let c = VIEW_BOX.captures(SVG_TAG.find(svg)?.as_str())?;
    Some((c[1].parse().ok()?, c[2].parse().ok()?))
}

fn size_from_html(html: &str) -> Option<(f64, f64)> {
    static SIZE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"width:\s*([\d.]+)px;\s*height:\s*([\d.]+)px").expect("static regex"));
    let c = SIZE.captures(html)?;
    Some((c[1].parse().ok()?, c[2].parse().ok()?))
}

/// Old exports have no viewBox: the page gets its size so the browser scales it.
fn with_size(svg: &str, (w, h): (f64, f64)) -> String {
    let Some(tag) = SVG_TAG.find(svg).filter(|t| !t.as_str().contains("viewBox")) else { return svg.to_owned() };
    let open = tag.as_str()[..tag.len() - 1].trim_end_matches('/');
    format!("{}{open} viewBox=\"0 0 {w} {h}\" width=\"{w}\" height=\"{h}\">{}", &svg[..tag.start()], &svg[tag.end()..])
}

/// Images become data: addresses, since a page shown in an `<img>` loads nothing else. An image that is missing,
/// too large, outside the book or past [`MAX_PAGE`] is left out.
async fn inline_images(viewer: &Viewer, svg: &str, svg_path: &str) -> Result<String> {
    static IMAGE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(<image\b[^>]*?\b(?:xlink:)?href\s*=\s*")([^"]+)(")"#).expect("static regex"));
    let dir = svg_path.rsplit_once('/').map_or("", |(d, _)| d);
    let mut out = String::with_capacity(svg.len());
    let mut last = 0;
    for c in IMAGE.captures_iter(svg) {
        let href = html_escape::decode_html_entities(&c[2]);
        if href.starts_with("data:") {
            continue;
        }
        let path = if dir.is_empty() { href.into_owned() } else { format!("{dir}/{href}") };
        let image = match viewer.get(&path).await {
            Ok(Some(f)) if f.bytes.len() <= MAX_IMAGE && out.len() + f.bytes.len() / 3 * 4 <= MAX_PAGE => Some(f),
            Ok(_) | Err(digi4school::Error::BadPath(_)) => None,
            Err(e) => return Err(e.into()),
        };
        let all = c.get(0).expect("whole match");
        out.push_str(&svg[last..all.start()]);
        out.push_str(&c[1]);
        if let Some(f) = image {
            // the type comes from the book's server and goes into an attribute: only known types
            let mime = crate::file::essence(&f.mime);
            let mime = if crate::file::RASTER.contains(&mime.as_str()) { &mime } else { "image/png" };
            out.push_str(&format!("data:{mime};base64,"));
            base64::engine::general_purpose::STANDARD.encode_string(&f.bytes, &mut out);
        }
        out.push_str(&c[3]);
        last = all.end();
    }
    out.push_str(&svg[last..]);
    Ok(out)
}
