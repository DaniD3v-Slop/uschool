//! Puts the text of `content.xml` onto the page SVGs, written by an AI. pdftohtml measures from the PDF's media
//! box, the SVG from its crop box, so the two differ by an offset per book (often 25 to 40 px), sometimes by a
//! scale, and pages are cropped a little differently. Glyphs in the SVG are `<use>` elements whose translate
//! is the baseline, which is what the runs are matched against. docs/BOOKS.md has the measurements.

use std::{
    collections::{BTreeMap, HashMap},
    sync::LazyLock,
};

use regex::Regex;
use serde::{Deserialize, Serialize};

/// The reader draws a run's text at `top + BASELINE * height`.
pub const BASELINE: f64 = 0.8;
/// Media box against crop box: bleed and crop marks, never half a page.
const MAX_OFFSET: i64 = 150;

/// `[x, top, width, height, text]` in the page's SVG coordinates, the shape the website reads.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Run(pub f64, pub f64, pub f64, pub f64, pub String);

impl Run {
    fn letters(&self) -> usize {
        self.4.chars().filter(|c| !c.is_whitespace()).count()
    }

    fn leading_space(&self) -> bool {
        self.4.starts_with(char::is_whitespace)
    }

    fn moved(&self, dx: f64, dy: f64) -> Self {
        Self(self.0 + dx, self.1 + dy, self.2, self.3, self.4.clone())
    }
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

/// Baselines of the glyph rows at 0.1 px, each with its glyphs' x sorted.
pub struct Glyphs {
    rows: BTreeMap<i64, Vec<f64>>,
}

impl Glyphs {
    pub fn parse(svg: &str) -> Self {
        static USE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r##"<use\s+xlink:href\s*=\s*"#[^"]+"\s+transform="matrix\(([^)]+)\)""##).expect("static regex")
        });
        let points = USE.captures_iter(svg).filter_map(|c| {
            let m: Vec<f64> = c[1].split(',').map(|v| v.trim().parse()).collect::<Result<_, _>>().ok()?;
            // Only upright, unrotated glyphs.
            (m.len() == 6 && m[1].abs() < 1e-6 && m[2].abs() < 1e-6 && m[0] > 0.0).then(|| (m[4], m[5]))
        });
        Self::new(points)
    }

    fn new(points: impl IntoIterator<Item = (f64, f64)>) -> Self {
        let mut rows: BTreeMap<i64, Vec<f64>> = BTreeMap::new();
        for (x, y) in points {
            rows.entry((y * 10.0).round() as i64).or_default().push(x);
        }
        for xs in rows.values_mut() {
            xs.sort_by(f64::total_cmp);
        }
        Self { rows }
    }

    fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    fn row(&self, y: f64) -> &[f64] {
        self.rows.get(&((y * 10.0).round() as i64)).map_or(&[], Vec::as_slice)
    }

    fn rows(&self) -> impl Iterator<Item = (f64, &[f64])> {
        self.rows.iter().map(|(k, xs)| (*k as f64 / 10.0, xs.as_slice()))
    }
}

/// Glyphs of a sorted row within `[from, to]`.
fn count(xs: &[f64], from: f64, to: f64) -> usize {
    xs.partition_point(|&x| x <= to) - xs.partition_point(|&x| x < from)
}

fn any_in(xs: &[f64], from: f64, to: f64) -> bool {
    count(xs, from, to) > 0
}

/// A run is on its row when the glyphs under it match its letters, give or take a tenth.
fn fits(glyphs: usize, letters: usize) -> bool {
    glyphs.abs_diff(letters) <= (letters / 10).max(1)
}

/// Puts each run on the glyph row it belongs to. Of the rows within 0.75 run heights that have a glyph where
/// the run starts, it takes the one with as many glyphs under the run as the run has letters, then the
/// nearest. With `fix_x`, a run without leading spaces also starts at its first glyph and keeps its right end.
/// Runs without such a row stay where they are.
fn snap(glyphs: &Glyphs, runs: &[Run], fix_x: bool) -> Vec<Run> {
    runs.iter()
        .map(|r| {
            let Run(x, top, w, h, ref t) = *r;
            let base = top + BASELINE * h;
            let n = r.letters();
            let limit = (0.75 * h).max(6.0);
            let best = glyphs.rows().filter(|(y, xs)| (y - base).abs() <= limit && any_in(xs, x - 3.0, x + h)).min_by(
                |(ya, xa), (yb, xb)| {
                    let key = |y: f64, xs: &[f64]| (!fits(count(xs, x - 4.0, x + w + 2.0), n), (y - base).abs());
                    let (a, b) = (key(*ya, xa), key(*yb, xb));
                    a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))
                },
            );
            let Some((y, xs)) = best else { return r.clone() };
            let (mut x, mut w) = (x, w);
            if fix_x && !r.leading_space() {
                let near = xs.iter().filter(|g| (*g - x).abs() <= 0.6 * h);
                if let Some(&gx) = near.min_by(|a, b| (*a - x).abs().total_cmp(&(*b - x).abs())) {
                    (x, w) = (gx, w + x - gx);
                }
            }
            Run(round1(x), round1(y - BASELINE * h), round1(w), h, t.clone())
        })
        .collect()
}

/// Runs of 4 and more letters that, once snapped, sit on a row with their letter count under them.
fn quality(glyphs: &Glyphs, runs: &[Run]) -> usize {
    snap(glyphs, runs, true)
        .iter()
        .filter(|r| {
            let n = r.letters();
            let xs = glyphs.row(r.1 + BASELINE * r.3);
            n >= 4 && !xs.is_empty() && fits(count(xs, r.0 - 4.0, r.0 + r.2 + 2.0), n)
        })
        .count()
}

/// Runs without leading spaces that, moved by (dx, dy) and snapped to their row, start at a glyph with no
/// glyph just before it: how well x fits.
fn starts(glyphs: &Glyphs, runs: &[Run], dx: f64, dy: f64) -> usize {
    let moved: Vec<Run> =
        runs.iter().filter(|r| !r.leading_space() && r.4.trim().chars().count() > 1).map(|r| r.moved(dx, dy)).collect();
    snap(glyphs, &moved, false)
        .iter()
        .filter(|r| {
            let (x, h) = (r.0, r.3);
            let xs = glyphs.row(r.1 + BASELINE * h);
            any_in(xs, x - 1.5, x + 1.5) && count(xs, x - 0.5 * h, x - 1.5 - 1e-9) == 0
        })
        .count()
}

/// The argument in `range` with the highest score; ties go to the smallest shift, then the first.
fn best_shift(range: impl Iterator<Item = i64>, score: impl Fn(f64) -> usize) -> i64 {
    let mut best = (0, 0, i64::MAX);
    for d in range {
        let s = score(d as f64);
        if (s, -d.abs()) > (best.1, -best.2.abs()) || best.2 == i64::MAX {
            best = (d, s, d);
        }
    }
    best.0
}

/// A sample page: its glyphs and its runs from `content.xml`.
pub struct Sample<'a> {
    pub glyphs: &'a Glyphs,
    pub runs: &'a [Run],
}

fn scaled(runs: &[Run], scale: f64, ox: f64, oy: f64) -> Vec<Run> {
    runs.iter().map(|r| Run(r.0 * scale - ox, r.1 * scale - oy, r.2 * scale, r.3 * scale, r.4.clone())).collect()
}

/// Candidate offsets (ox, oy) for runs scaled by `scale`, strongest first. Rows of glyphs whose count equals a
/// run's letter count and whose extent fits the run's width vote for (run left - row x, run bottom - row
/// baseline). Lines of a paragraph often have the same count, so the lines above and below win votes too.
fn candidates(pages: &[Sample], scale: f64) -> Vec<(f64, f64)> {
    let mut votes: BTreeMap<(i64, i64), u32> = BTreeMap::new();
    // Runs with leading spaces start before their first letter; they only count when there are no others.
    let mut lead_votes: BTreeMap<(i64, i64), u32> = BTreeMap::new();
    for p in pages {
        let mut rows: BTreeMap<i64, (f64, f64, usize)> = BTreeMap::new();
        for (y, xs) in p.glyphs.rows() {
            let e = rows.entry(y.round() as i64).or_insert((f64::INFINITY, f64::NEG_INFINITY, 0));
            e.0 = e.0.min(xs[0]);
            e.1 = e.1.max(xs[xs.len() - 1]);
            e.2 += xs.len();
        }
        let mut by_count: HashMap<usize, Vec<(f64, f64, i64)>> = HashMap::new();
        for (y, (min, max, n)) in rows {
            by_count.entry(n).or_default().push((min, max - min, y));
        }
        for r in p.runs {
            let n = r.letters();
            if n < 6 {
                continue;
            }
            let (l, t, w, h) = (r.0 * scale, r.1 * scale, r.2 * scale, r.3 * scale);
            let into = if r.leading_space() { &mut lead_votes } else { &mut votes };
            for &(x, span, y) in by_count.get(&n).into_iter().flatten() {
                if !(0.7 * w - 3.0..=w + 3.0).contains(&span) {
                    continue;
                }
                let (dx, dy) = ((l - x).round() as i64, (t + h - y as f64).round() as i64);
                if dx.abs() <= MAX_OFFSET && dy.abs() <= MAX_OFFSET {
                    *into.entry((dx, dy)).or_default() += 1;
                }
            }
        }
    }
    if votes.is_empty() {
        votes = lead_votes;
    }

    let get = |k: (i64, i64)| votes.get(&k).copied().unwrap_or(0);
    let score = |(x, y): (i64, i64)| -> u32 {
        (-1..=1).flat_map(|i| (-4..=4).map(move |j| (i, j))).map(|(i, j)| get((x + i, y + j))).sum()
    };
    let mut order: Vec<(i64, i64)> = votes.keys().copied().collect();
    order.sort_by_key(|&v| std::cmp::Reverse((score(v), get(v))));

    // The strongest windows, each a few px from the ones before.
    let mut out: Vec<(f64, f64)> = vec![];
    for v in order {
        if out.len() >= 6 {
            break;
        }
        let close = out.iter().any(|&(x, y)| (v.0 as f64 - x).abs() <= 2.0 && (v.1 as f64 - y).abs() <= 8.0);
        if score(v) < 3 || close {
            continue;
        }
        // y: the weighted votes within 4 px (fonts with and without descenders); snapping finishes each run.
        let near: Vec<((i64, i64), u32)> =
            votes.iter().filter(|(u, _)| u.0 == v.0 && (u.1 - v.1).abs() <= 4).map(|(u, c)| (*u, *c)).collect();
        let total: u32 = near.iter().map(|(_, c)| c).sum();
        let y = near.iter().map(|(u, c)| u.1 as f64 * *c as f64).sum::<f64>() / total as f64;
        out.push((v.0 as f64, y.round()));
    }
    out
}

/// (scale, ox, oy), so that `svg = content * scale - offset`.
pub type Fit = (f64, f64, f64);

/// The book's (scale, ox, oy), so that `svg = content * scale - offset`, from a few sample pages. The
/// candidates of every scale are placed for real, and the one that puts most runs onto rows with their letter
/// count wins. `None` when nothing fits well enough.
pub fn fit_offset(pages: &[Sample], scales: &[f64]) -> Option<Fit> {
    let eligible = pages.iter().flat_map(|p| p.runs).filter(|r| r.letters() >= 4).count();
    let mut tried: Vec<f64> = vec![];
    let mut best: Option<(Fit, (usize, usize))> = None;
    for &s in scales {
        let scale = (s * 10_000.0).round() / 10_000.0;
        if !(0.5 < scale && scale < 2.0) || tried.contains(&scale) {
            continue;
        }
        tried.push(scale);
        for (ox, oy) in candidates(pages, scale) {
            let placed: Vec<Vec<Run>> = pages.iter().map(|p| scaled(p.runs, scale, ox, oy)).collect();
            // Ties (a wrong scale still lands most runs on their rows) go to the one whose runs start at a glyph.
            let q = (
                pages.iter().zip(&placed).map(|(p, r)| quality(p.glyphs, r)).sum(),
                pages.iter().zip(&placed).map(|(p, r)| starts(p.glyphs, r, 0.0, 0.0)).sum(),
            );
            if q > best.map_or((0, 0), |b| b.1) {
                best = Some(((scale, ox, oy), q));
            }
        }
    }
    let ((scale, ox, oy), q) = best?;
    if (q.0 as f64) < (0.2 * eligible as f64).max(5.0) {
        return None;
    }
    // y needs nothing more: pdftohtml's top is the font's ascent above the baseline, which differs per font,
    // and snapping settles every run. x is the left of the first letter, the same for every run of a page.
    let placed: Vec<Vec<Run>> = pages.iter().map(|p| scaled(p.runs, scale, ox, oy)).collect();
    let dx = best_shift(-12..=12, |d| pages.iter().zip(&placed).map(|(p, r)| starts(p.glyphs, r, d, 0.0)).sum());
    Some((scale, ox - dx as f64, oy))
}

/// Moves a page's runs, already placed with the book's offset, onto its own glyphs: pages are cropped a few px
/// differently, so the page's shift is searched near the book's before every run is snapped.
pub fn place_page(glyphs: &Glyphs, runs: Vec<Run>) -> Vec<Run> {
    if glyphs.is_empty() || runs.is_empty() {
        return runs;
    }
    let dy = best_shift((-14..=14).step_by(2), |d| {
        let moved: Vec<Run> = runs.iter().map(|r| r.moved(0.0, d)).collect();
        quality(glyphs, &moved)
    }) as f64;
    let mut dx = best_shift(-14..=14, |d| starts(glyphs, &runs, d, dy)) as f64;
    if starts(glyphs, &runs, dx, dy) < 3 {
        dx = 0.0;
    }
    let moved: Vec<Run> = runs.iter().map(|r| Run(round1(r.0 + dx), round1(r.1 + dy), r.2, r.3, r.4.clone())).collect();
    snap(glyphs, &moved, true)
}

/// The plain text of a page for search and the MCP: runs in file order, which pdftohtml writes in reading
/// order. Runs on one line join with a space unless they touch (`CO` + `2`), a word broken by a hyphen at the
/// line end joins the next line, and soft hyphens go.
pub fn page_text(runs: &[Run]) -> String {
    let mut lines: Vec<String> = vec![];
    let mut last: Option<(f64, f64)> = None;
    for Run(x, y, w, h, t) in runs {
        let t = t.replace('\u{ad}', "");
        let same_line = last.is_some_and(|(ly, lx)| (y - ly).abs() < (h * 0.5).max(2.0) && *x >= lx - 2.0);
        if let (true, Some((_, lx)), Some(line)) = (same_line, last, lines.last_mut()) {
            let touching = x - lx < (0.12 * h).max(1.0);
            if !touching && !line.ends_with(' ') && !t.starts_with(' ') {
                line.push(' ');
            }
            line.push_str(&t);
        } else if let Some(line) = lines.last_mut().filter(|l| broken_word(l) && starts_lowercase(&t)) {
            line.truncate(line.trim_end().len() - 1);
            line.push_str(t.trim_start());
        } else {
            lines.push(t);
        }
        last = Some((*y, x + w));
    }
    lines.iter().map(|l| l.trim_end()).collect::<Vec<_>>().join("\n")
}

/// Ends in a letter and a hyphen.
fn broken_word(line: &str) -> bool {
    let mut end = line.trim_end().chars().rev();
    end.next() == Some('-') && end.next().is_some_and(|c| c.is_alphanumeric() || c == '_')
}

fn starts_lowercase(t: &str) -> bool {
    t.trim_start().chars().next().is_some_and(|c| c.is_ascii_lowercase() || "äöüß".contains(c))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page of lines (glyphs 5 apart, baselines 20 apart) and its pdftohtml runs: the media box 30 px left
    /// and 25 px up of the crop box, run tops 8 px above the baseline, height 10, content scaled by 1/`scale`.
    fn layout(counts: &[usize], shift: (f64, f64), scale: f64) -> (Glyphs, Vec<Run>) {
        let (mut points, mut runs) = (vec![], vec![]);
        for (i, &n) in counts.iter().enumerate() {
            let base = 100.0 + 20.0 * i as f64;
            let left = 100.0 + 60.0 * (i % 3) as f64;
            points.extend((0..n).map(|k| (left + shift.0 + 5.0 * k as f64, base + shift.1)));
            let text = "x".repeat(n / 2) + " " + &"y".repeat(n - n / 2);
            runs.push(Run(
                (left + 30.0) / scale,
                (base - 8.0 + 25.0) / scale,
                5.0 * n as f64 / scale,
                10.0 / scale,
                text,
            ));
        }
        (Glyphs::new(points), runs)
    }

    fn on_rows(glyphs: &Glyphs, placed: &[Run]) {
        for r in placed {
            let xs = glyphs.row(r.1 + BASELINE * r.3);
            assert!(xs.iter().any(|g| (g - r.0).abs() < 0.01), "{r:?}");
        }
    }

    #[test]
    fn the_right_line_wins_although_neighbours_vote_too() {
        let (glyphs, runs) = layout(&[12, 12, 13, 12, 12, 14, 12, 12], (0.0, 0.0), 1.0);
        let pages: Vec<Sample> = (0..4).map(|_| Sample { glyphs: &glyphs, runs: &runs }).collect();
        let (sc, ox, oy) = fit_offset(&pages, &[1.0]).unwrap();
        assert_eq!((sc, ox), (1.0, 30.0));
        on_rows(&glyphs, &place_page(&glyphs, scaled(&runs, sc, ox, oy)));
        assert!(fit_offset(&[], &[1.0]).is_none());
    }

    #[test]
    fn scale_and_a_page_cropped_differently() {
        let counts = [12, 15, 11, 13, 16, 12, 14, 9];
        let (glyphs, runs) = layout(&counts, (0.0, 0.0), 1.05);
        let pages: Vec<Sample> = (0..4).map(|_| Sample { glyphs: &glyphs, runs: &runs }).collect();
        let (sc, ox, oy) = fit_offset(&pages, &[1.0, 1.05]).unwrap();
        assert_eq!(sc, 1.05);
        let (shifted, runs) = layout(&counts, (6.0, 9.0), 1.05);
        on_rows(&shifted, &place_page(&shifted, scaled(&runs, sc, ox, oy)));
    }

    #[test]
    fn runs_snap_to_their_baseline() {
        let glyphs = Glyphs::new((0..5).map(|i| (10.0 + 5.0 * i as f64, 50.0)));
        let runs = [Run(10.5, 39.0, 30.0, 10.0, "Hallo".into()), Run(300.0, 39.0, 30.0, 10.0, "fern".into())];
        let snapped = snap(&glyphs, &runs, true);
        assert_eq!((snapped[0].0, snapped[0].1), (10.0, 42.0));
        assert_eq!(snapped[1], runs[1]);
    }

    #[test]
    fn text_joins_words_and_lines() {
        let run = |x, y, w, h, t: &str| Run(x, y, w, h, t.into());
        let runs = [
            run(0.0, 10.0, 40.0, 10.0, "Die Halb-"),
            run(0.0, 30.0, 40.0, 10.0, "wertszeit von CO"),
            run(40.5, 33.0, 4.0, 7.0, "2"),
            run(0.0, 50.0, 30.0, 10.0, "Arbeit\u{ad}nehmer"),
        ];
        assert_eq!(page_text(&runs), "Die Halbwertszeit von CO2\nArbeitnehmer");
        assert_eq!(page_text(&[run(0.0, 10.0, 20.0, 10.0, "Nord-"), run(0.0, 30.0, 20.0, 10.0, "Süd")]), "Nord-\nSüd");
        let line = [
            run(0.0, 10.0, 20.0, 10.0, "Erste"),
            run(25.0, 10.0, 20.0, 10.0, "Zeile"),
            run(0.0, 30.0, 20.0, 10.0, "Zweite"),
        ];
        assert_eq!(page_text(&line), "Erste Zeile\nZweite");
    }

    #[test]
    fn glyphs_from_use_elements() {
        let svg = r##"<use xlink:href="#f0_a" transform="matrix(9,0,0,9,10,21)"/><use xlink:href="#f0_b" transform="matrix(0,9,-9,0,5,5)"/>"##;
        assert_eq!(Glyphs::parse(svg).row(21.0), [10.0]);
        assert!(Glyphs::parse(svg).row(5.0).is_empty());
    }
}
