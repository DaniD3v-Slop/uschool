//! The `publication` module (student files folders) through its website pages (AI-written): the web service
//! has no functions for it. Files there are visible to everyone in the course.

use std::sync::LazyLock;

use regex::Regex;
use reqwest::header::CONTENT_DISPOSITION;
use scraper::{CaseSensitivity, ElementRef, Html, Selector};
use serde::Serialize;

use crate::{Error, File, Result, files::mime, read, read_text, web::WebSession};

const MAX_PAGES: u32 = 20;

#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct OwnFile {
    pub id: i64,
    pub name: String,
    /// Moodle's approval note, "" when none.
    pub state: String,
}

#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct Published {
    pub id: i64,
    pub name: String,
    pub modified: String,
    pub by: String,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Publication {
    pub own: Vec<OwnFile>,
    pub files: Vec<Published>,
    pub can_upload: bool,
}

/// The own Edit/upload form, opened: send `fields` back to save it.
#[derive(Debug, PartialEq, Eq)]
pub struct UploadForm {
    pub fields: Vec<(String, String)>,
    pub item_id: i64,
    /// Limits; 0 or less means none.
    pub max_files: i64,
    pub max_bytes: i64,
    /// The names already in the draft area.
    pub files: Vec<String>,
}

fn selector(s: &str) -> Selector {
    Selector::parse(s).expect("selector")
}

static DOWNLOAD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[?&]download=(\d+)").expect("regex"));

/// Text of an element with whitespace collapsed.
fn text(e: ElementRef) -> String {
    e.text().collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A file link: (download id, name without the screen reader suffix).
fn file_link(a: ElementRef) -> Option<(i64, String)> {
    let id = DOWNLOAD.captures(a.attr("href")?)?[1].parse().ok()?;
    let hidden = |e: ElementRef| e.value().has_class("visually-hidden", CaseSensitivity::CaseSensitive);
    let shown = a
        .descendants()
        .filter(|n| !n.ancestors().take_while(|p| p.id() != a.id()).filter_map(ElementRef::wrap).any(hidden));
    let name: String = shown.filter_map(|n| n.value().as_text().map(|t| &**t)).collect();
    Some((id, name.split_whitespace().collect::<Vec<_>>().join(" ")))
}

/// One page of `view.php`, and whether a next page follows.
pub fn parse_page(html: &str, page: u32, out: &mut Publication) -> bool {
    let doc = Html::parse_document(html);
    let links = selector("a[href*='download=']");
    if page == 0 {
        out.can_upload = html.contains("Edit/upload");
        for a in doc.select(&selector("#id_myfilescontainer")).flat_map(|c| c.select(&links)) {
            let Some((id, name)) = file_link(a) else { continue };
            let row = a.ancestors().filter_map(ElementRef::wrap).find(|e| e.value().name() == "tr");
            let state = row.and_then(|r| r.select(&selector("[role=img][title]")).next()).and_then(|i| i.attr("title"));
            out.own.push(OwnFile { id, name, state: state.unwrap_or_default().trim().to_owned() });
        }
    }
    static INITIALS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Z]{2} ").expect("regex"));
    let td = selector("td");
    for row in doc.select(&selector("table.publications tr")) {
        let cells: Vec<_> = row.select(&td).collect();
        let Some((id, name)) = row.select(&links).find_map(file_link) else { continue };
        if cells.len() < 4 {
            continue;
        }
        let by = INITIALS.replace(&text(cells[3]), "").into_owned();
        out.files.push(Published { id, name, modified: text(cells[2]), by });
    }
    let next = format!("page={}", page + 1);
    doc.select(&selector("a[href]")).any(|a| a.attr("href").is_some_and(|h| h.split(['?', '&']).any(|p| p == next)))
}

fn hidden_fields(form: ElementRef) -> Vec<(String, String)> {
    let hidden = selector("input[type=hidden][name]");
    form.select(&hidden)
        .map(|i| (i.attr("name").unwrap_or_default().to_owned(), i.attr("value").unwrap_or_default().to_owned()))
        .collect()
}

fn form_of(e: ElementRef) -> Option<ElementRef> {
    e.ancestors().filter_map(ElementRef::wrap).find(|e| e.value().name() == "form")
}

/// The fields that open the upload form from `view.php`; `None` when uploading is closed.
pub fn upload_button(html: &str) -> Option<Vec<(String, String)>> {
    let doc = Html::parse_document(html);
    let button = doc.select(&selector("[name=gotoupload]")).next()?;
    let mut fields = hidden_fields(form_of(button)?);
    fields.push(("gotoupload".into(), button.attr("value").unwrap_or("Edit/upload files").to_owned()));
    Some(fields)
}

pub fn parse_upload_form(html: &str) -> Option<UploadForm> {
    static MAX_FILES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"maxfiles=(-?\d+)").expect("regex"));
    static MAX_BYTES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"maxbytes=(-?\d+)").expect("regex"));
    static NAME: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#""filename":"((?:[^"\\]|\\.)*)","filepath":"\\/""#).expect("regex"));

    let doc = Html::parse_document(html);
    let marker = doc.select(&selector("input[name=_qf__mod_publication_upload_form]")).next()?;
    let form = form_of(marker)?;
    let item_id = form.select(&selector("input[name=attachment_filemanager]")).next()?.attr("value")?.parse().ok()?;
    let limit = |re: &Regex| re.captures(html).and_then(|c| c[1].parse().ok()).unwrap_or(-1);
    let init = html.find("M.form_filemanager.init").map_or("", |at| {
        let rest = &html[at..];
        &rest[..rest.find("});").unwrap_or(rest.len())]
    });
    let files = NAME.captures_iter(init).filter_map(|c| serde_json::from_str(&format!("\"{}\"", &c[1])).ok()).collect();
    Some(UploadForm {
        fields: hidden_fields(form),
        item_id,
        max_files: limit(&MAX_FILES),
        max_bytes: limit(&MAX_BYTES),
        files,
    })
}

impl UploadForm {
    /// Checks the limits for adding files `(name, size)` and removing names; a new file with a taken name
    /// replaces the old one. Returns the names to delete from the draft first.
    pub fn plan(&self, add: &[(&str, u64)], remove: &[String]) -> Result<Vec<String>> {
        let gone: Vec<String> =
            self.files.iter().filter(|f| remove.contains(f) || add.iter().any(|(n, _)| n == f)).cloned().collect();
        let left = (self.files.len() - gone.len() + add.len()) as i64;
        if self.max_files > 0 && left > self.max_files {
            return Err(Error::Refused(format!("At most {} files", self.max_files)));
        }
        if let Some((name, _)) = add.iter().find(|(_, size)| self.max_bytes > 0 && *size > self.max_bytes as u64) {
            return Err(Error::Refused(format!("{name} is larger than {} MB", self.max_bytes >> 20)));
        }
        Ok(gone)
    }
}

impl WebSession {
    /// A publication: own files and everybody's published files, all pages.
    pub async fn publication(&self, cmid: i64) -> Result<Publication> {
        let mut out = Publication::default();
        for page in 0..MAX_PAGES {
            let html = self.page(&format!("mod/publication/view.php?id={cmid}&page={page}")).await?;
            if !parse_page(&html, page, &mut out) {
                break;
            }
        }
        Ok(out)
    }

    async fn page(&self, path: &str) -> Result<String> {
        read_text("Moodle website", self.get(path).await?).await
    }

    /// Opens the own Edit/upload form of a publication.
    pub async fn upload_form(&self, cmid: i64) -> Result<UploadForm> {
        let view = self.page(&format!("mod/publication/view.php?id={cmid}")).await?;
        let fields = upload_button(&view)
            .ok_or_else(|| Error::Refused("You cannot upload here (closed or not allowed)".into()))?;
        let res = self.post("mod/publication/view.php", &fields).await?;
        let html = read_text("Moodle website", res).await?;
        parse_upload_form(&html).ok_or_else(|| Error::Http("Moodle did not open the upload form".into()))
    }

    pub async fn delete_draft_file(&self, form: &UploadForm, name: &str) -> Result<()> {
        let sesskey = form.fields.iter().find(|(k, _)| k == "sesskey").map(|(_, v)| v.clone()).unwrap_or_default();
        let data = [
            ("sesskey", sesskey),
            ("itemid", form.item_id.to_string()),
            ("filepath", "/".into()),
            ("filename", name.into()),
        ];
        let res =
            self.post("repository/draftfiles_ajax.php?action=delete", &data.map(|(k, v)| (k.to_owned(), v))).await?;
        let ok: serde_json::Value =
            read("Moodle website", res).await.ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let failed = ok.is_null() || ok == false || ok.get("error").is_some_and(|e| !e.is_null() && *e != false);
        if failed { Err(Error::Http(format!("Could not remove {name}"))) } else { Ok(()) }
    }

    /// Saves the form with the draft area as it is now.
    pub async fn save(&self, form: &UploadForm) -> Result<()> {
        let mut fields = form.fields.clone();
        fields.push(("submitbutton".into(), "Save changes".into()));
        let res = self.post("mod/publication/upload.php", &fields).await?;
        if !res.url().path().ends_with("/mod/publication/upload.php") {
            return Ok(());
        }
        let html = read_text("Moodle website", res).await.unwrap_or_default();
        let doc = Html::parse_document(&html);
        let message =
            doc.select(&selector(".invalid-feedback, .alert-danger, .error")).map(text).find(|t| !t.is_empty());
        Err(Error::Refused(message.unwrap_or_else(|| "Moodle did not save the files".into())))
    }

    /// All published files as one zip that Moodle builds.
    pub async fn publication_zip(&self, cmid: i64) -> Result<File> {
        self.download(
            &format!("mod/publication/view.php?id={cmid}&action=zip&allfilespage=0"),
            "files.zip",
            "No files to download",
        )
        .await
    }

    pub async fn publication_file(&self, cmid: i64, file_id: i64) -> Result<File> {
        self.download(&format!("mod/publication/view.php?id={cmid}&download={file_id}"), "file", "File not available")
            .await
    }

    async fn download(&self, path: &str, fallback: &str, missing: &str) -> Result<File> {
        let res = self.get(path).await?;
        // Moodle's error and login pages are HTML too, but only a file comes with a name.
        let page = mime(res.headers()) == "text/html" && !res.headers().contains_key(CONTENT_DISPOSITION);
        if res.status() != 200 || page {
            return Err(Error::NotFound(missing.into()));
        }
        Ok(File::new(res, fallback))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PUB: &str = r#"<div role="main"><h2>Infos &amp; Files</h2>
<input type="submit" value="Edit/upload files">
<div id="id_myfilescontainer"><table class="table table-striped w-100"><tr><th>Own files</th><td>
<a href="https://moodle.test/mod/publication/view.php?id=9&amp;download=11">Mine.pdf<span class="visually-hidden"> PDF</span></a>
<span role="img" title=" Approved "></span></td></tr></table></div>
<table class="flexible table table-striped table-hover publications"><thead><tr><th>x</th></tr></thead><tbody>
<tr id="r0"><td class="c0"><input></td><td class="c1"><img> <a href="https://moodle.test/mod/publication/view.php?id=9&amp;download=12">Theirs &amp; co.zip<span class="visually-hidden"> ZIP</span></a></td>
<td class="c2"><span>Wednesday, 4 November 2026, 11:21 AM</span></td><td class="c3"><a>MM</a> <a>Max Muster</a></td></tr>
</tbody></table>{more}</div>"#;

    #[test]
    fn publication_pages_parse() {
        let mut p = Publication::default();
        let more = r#"<a href="view.php?id=9&amp;allfilespage=0&amp;page=1">2</a>"#;
        assert!(parse_page(&PUB.replace("{more}", more), 0, &mut p));
        assert!(!parse_page(&PUB.replace("{more}", ""), 1, &mut p));
        assert!(p.can_upload);
        assert_eq!(p.own, [OwnFile { id: 11, name: "Mine.pdf".into(), state: "Approved".into() }]);
        let theirs = Published {
            id: 12,
            name: "Theirs & co.zip".into(),
            modified: "Wednesday, 4 November 2026, 11:21 AM".into(),
            by: "Max Muster".into(),
        };
        assert_eq!(p.files, [theirs.clone(), theirs]);
    }

    const VIEW: &str = r#"<form action="x"><input name="id" type="hidden" value="9" /><input name="sesskey" type="hidden" value="SK" />
<input type="submit" class="btn" name="gotoupload" value="Edit/upload files"></form>"#;
    const UPLOAD: &str = r#"<form action="upload.php"><input name="id" type="hidden" value="7" /><input name="cmid" type="hidden" value="9" />
<input name="sesskey" type="hidden" value="SK" /><input name="_qf__mod_publication_upload_form" type="hidden" value="1" />
<input value="555" name="attachment_filemanager" type="hidden" id="id_attachment_filemanager" /></form>
<a href="x?maxbytes=1000&amp;maxfiles=2&amp;ctx=1">
<script>M.form_filemanager.init(Y, {"list":[{"filename":"old \"1\".pdf","filepath":"\/","size":"3"}]});</script>"#;

    #[test]
    fn upload_forms_parse_and_check_limits() {
        let open = upload_button(VIEW).unwrap();
        assert_eq!(
            open,
            [("id", "9"), ("sesskey", "SK"), ("gotoupload", "Edit/upload files")]
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
        );
        assert_eq!(upload_button("<p>closed</p>"), None);

        let form = parse_upload_form(UPLOAD).unwrap();
        assert_eq!((form.item_id, form.max_files, form.max_bytes), (555, 2, 1000));
        assert_eq!(form.files, ["old \"1\".pdf"]);
        assert!(
            form.fields.contains(&("cmid".into(), "9".into()))
                && form.fields.contains(&("attachment_filemanager".into(), "555".into()))
        );

        assert!(form.plan(&[("a", 1), ("b", 2)], &[]).is_err());
        assert!(form.plan(&[("big", 2000)], &[]).is_err());
        assert_eq!(form.plan(&[("old \"1\".pdf", 3), ("b", 2)], &[]).unwrap(), ["old \"1\".pdf"]);
        assert_eq!(form.plan(&[], &["old \"1\".pdf".into()]).unwrap(), ["old \"1\".pdf"]);
    }
}
