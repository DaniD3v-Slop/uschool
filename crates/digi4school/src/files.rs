//! Parsers for the viewer's files: the index page, the bookmarks and `assets/content.xml`.

use std::{collections::BTreeMap, sync::LazyLock};

use regex::Regex;
use reqwest::Method;
use scraper::{Html, Selector};
use serde::Deserialize;

fn selector(s: &str) -> Selector {
    Selector::parse(s).expect("static selector")
}

pub(crate) struct Form {
    pub action: String,
    pub method: Method,
    pub fields: Vec<(String, String)>,
}

/// The first form with an action, as the LTI pages submit it by script.
pub(crate) fn form(page: &str) -> Option<Form> {
    let doc = Html::parse_document(page);
    let form = doc.select(&selector("form[action]")).find(|f| !f.attr("action").unwrap_or("").is_empty())?;
    let method = match form.attr("method").map(str::to_ascii_uppercase).as_deref() {
        Some("GET") => Method::GET,
        _ => Method::POST,
    };
    let fields = form
        .select(&selector("input[name]"))
        .map(|i| (i.attr("name").unwrap_or("").to_owned(), i.attr("value").unwrap_or("").to_owned()))
        .collect();
    Some(Form { action: form.attr("action").unwrap_or("").to_owned(), method, fields })
}

/// What a viewer folder's index page says about the book.
#[derive(Debug, Default)]
pub struct Index {
    /// A book in volumes lists them (`1/`, `2/`) instead of showing the viewer; each is its own folder.
    pub volumes: Vec<String>,
    labels: Vec<String>,
    first_page: Option<i64>,
    count: usize,
}

impl Index {
    pub fn parse(page: &str) -> Self {
        static VOLUME: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"^(?:\./)?([0-9]+)/(?:index\.html)?$").expect("static regex"));
        static NAV: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"IDRViewer\.makeNavBar\((\d+)").expect("static regex"));

        let doc = Html::parse_document(page);
        let meta = |name: &str| {
            doc.select(&selector(&format!("meta[name={name}]"))).find_map(|m| m.attr("content")).map(str::trim)
        };
        let labels: Vec<String> =
            meta("pageLabels").map_or(vec![], |l| l.split(',').map(|s| s.trim().into()).collect());
        let nav = NAV.captures(page).and_then(|c| c[1].parse().ok()).unwrap_or(0);
        let meta_count = meta("pageCount").and_then(|c| c.parse().ok()).unwrap_or(0);

        let mut volumes = vec![];
        if !page.contains("IDRViewer") && meta("pageLabels").is_none() {
            for a in doc.select(&selector("a[href]")) {
                if let Some(c) = VOLUME.captures(a.attr("href").unwrap_or("").trim()) {
                    let v = format!("{}/", &c[1]);
                    if !volumes.contains(&v) {
                        volumes.push(v);
                    }
                }
            }
        }
        Self {
            volumes,
            count: labels.iter().filter(|l| !l.is_empty()).count().max(nav).max(meta_count),
            labels,
            first_page: meta("firstPage").and_then(|f| f.parse().ok()),
        }
    }

    /// Pages per the index, or `content_pages` (the last page `content.xml` has) when that is more.
    pub fn page_count(&self, content_pages: usize) -> usize {
        self.count.max(content_pages)
    }

    /// Printed page names: `pageLabels` when there are enough, else counted from `firstPage` (the pages before
    /// it are the cover, `U1`, `U2`, ...), else the page number.
    pub fn labels(&self, count: usize) -> Vec<String> {
        if self.labels.iter().filter(|l| !l.is_empty()).count() >= count {
            return self.labels[..count].to_vec();
        }
        let first = self.first_page.unwrap_or(1);
        (1..=count as i64).map(|n| if n >= first { (n - first + 1).to_string() } else { format!("U{n}") }).collect()
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Bookmark {
    pub title: String,
    pub page: usize,
}

/// `bookmarks/bookmarks.js`: `var bookmarks = [{"title": ..., "page": ...}];`.
pub fn bookmarks(js: &str) -> Vec<Bookmark> {
    #[derive(Deserialize)]
    struct Raw {
        #[serde(default)]
        title: serde_json::Value,
        #[serde(default)]
        page: serde_json::Value,
    }

    let js = js.trim().trim_end_matches(';');
    let Some(list) = js.find('=').map(|i| js[i + 1..].trim()) else { return vec![] };
    let raw: Vec<Raw> = serde_json::from_str(list).unwrap_or_default();
    raw.into_iter()
        .filter_map(|r| {
            let page = match &r.page {
                serde_json::Value::Number(n) => n.as_u64()?,
                serde_json::Value::String(s) => s.parse().ok()?,
                _ => return None,
            };
            let title = match r.title {
                serde_json::Value::String(s) => s.trim().to_owned(),
                serde_json::Value::Null => String::new(),
                other => other.to_string(),
            };
            Some(Bookmark { title, page: usize::try_from(page).ok()? })
        })
        .collect()
}

/// A line of text as pdftohtml placed it, in its page's coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct TextRun {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ContentPage {
    pub width: f64,
    pub height: f64,
    pub runs: Vec<TextRun>,
}

/// `assets/content.xml`, pdftohtml's `-xml` output, by page number. Read with patterns rather than an XML
/// parser, since the file is often not well-formed.
pub fn content(xml: &str) -> BTreeMap<usize, ContentPage> {
    static PAGE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?s)<page number="(\d+)"[^>]*?height="([\d.]+)" width="([\d.]+)">(.*?)</page>"#)
            .expect("static regex")
    });
    static TEXT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"(?s)<text top="(-?[\d.]+)" left="(-?[\d.]+)" width="(-?[\d.]+)" height="(-?[\d.]+)"[^>]*>(.*?)</text>"#,
        )
        .expect("static regex")
    });
    static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").expect("static regex"));

    let num = |s: &str| s.parse::<f64>().unwrap_or(0.0);
    let mut pages = BTreeMap::new();
    for p in PAGE.captures_iter(xml) {
        let Ok(n) = p[1].parse() else { continue };
        let runs = TEXT
            .captures_iter(&p[4])
            .filter_map(|t| {
                let text = html_escape::decode_html_entities(&TAG.replace_all(&t[5], "")).into_owned();
                (!text.trim().is_empty()).then(|| TextRun {
                    top: num(&t[1]),
                    left: num(&t[2]),
                    width: num(&t[3]),
                    height: num(&t[4]),
                    text,
                })
            })
            .collect();
        pages.insert(n, ContentPage { width: num(&p[3]), height: num(&p[2]), runs });
    }
    pages
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_from_first_page_or_numbers() {
        let index = Index::parse(r#"<html><head><meta name="firstPage" content="3"></head></html>"#);
        assert_eq!(index.labels(4), ["U1", "U2", "1", "2"]);
        assert_eq!(Index::parse("<html></html>").labels(2), ["1", "2"]);
        let given =
            Index::parse(r#"<meta name="pageLabels" content="U1,1,2"><script>IDRViewer.makeNavBar(3)</script>"#);
        assert_eq!(
            (given.labels(3), given.page_count(0), given.volumes.len()),
            (vec!["U1".into(), "1".into(), "2".into()], 3, 0)
        );
    }

    #[test]
    fn volumes_are_listed_once() {
        let index = Index::parse(r#"<a href="1/index.html">Band 1</a><a href="./2/">Band 2</a><a href="1/">again</a>"#);
        assert_eq!(index.volumes, ["1/", "2/"]);
    }

    #[test]
    fn bookmarks_and_broken_content() {
        let js = r#"var bookmarks = [{"title":" 1 Kosten ","page":2},{"title":"x","page":"3"},{"page":"a"}];"#;
        assert_eq!(
            bookmarks(js),
            [Bookmark { title: "1 Kosten".into(), page: 2 }, Bookmark { title: "x".into(), page: 3 }]
        );
        let broken = r#"<page number="1" position="absolute" top="0" left="0" height="10" width="10"><text top="1" left="2" width="3" height="4" font="0"><b>a<i>b</b></i> &amp;</text></page>"#;
        let runs = &content(broken)[&1].runs;
        assert_eq!(runs[0], TextRun { left: 2.0, top: 1.0, width: 3.0, height: 4.0, text: "ab &".into() });
    }
}
