//! Turning Moodle's text and HTML into what the website shows. Written by an AI.

use std::borrow::Cow;

use jiff::Timestamp;
use url::Url;

use crate::file::FileId;

/// Moodle sends names with HTML entities such as `&amp;`.
pub fn plain(s: &str) -> String {
    html_escape::decode_html_entities(s).trim().to_owned()
}

/// Used for restrictions and feedback, which the website shows as plain text.
pub fn text(s: &str) -> String {
    if !s.contains(['<', '&']) {
        return s.trim().to_owned();
    }
    let out = html2text::config::plain_no_decorate()
        .allow_width_overflow()
        .no_table_borders()
        .string_from_read(s.as_bytes(), 10_000);
    let out = out.unwrap_or_default().replace('\u{a0}', " ");
    let lines: Vec<&str> = out.lines().map(str::trim).collect();
    let mut joined = lines.join("\n");
    while joined.contains("\n\n\n") {
        joined = joined.replace("\n\n\n", "\n\n");
    }
    joined.trim().to_owned()
}

/// Moodle uses 0 for a date that isn't set.
pub fn iso(unix: Option<i64>) -> Option<String> {
    let t = Timestamp::from_second(unix.filter(|&t| t > 0)?).ok()?;
    Some(t.strftime("%Y-%m-%dT%H:%M:%SZ").to_string())
}

/// The file id of a file of the site; Moodle files need the token, so the browser fetches them through the hub.
pub fn file_id(base: &Url, raw: &str) -> Option<String> {
    moodle::file_path(base, raw).ok().map(|path| format!("moodle:file:{path}"))
}

/// Sanitizes Moodle HTML and points images and links to the site's files at the hub. The website sanitizes
/// again before showing it.
pub struct Html {
    clean: ammonia::Builder<'static>,
    base: Url,
}

impl Html {
    pub fn new(base: &Url) -> Self {
        let site = base.clone();
        let mut clean = ammonia::Builder::default();
        clean.attribute_filter(move |_, attr, value| {
            if !matches!(attr, "src" | "href") || Url::parse(value).is_err() {
                return Some(Cow::Borrowed(value));
            }
            Some(file_id(&site, value).map_or(Cow::Borrowed(value), |id| Cow::Owned(FileId::href(&id))))
        });
        Self { clean, base: base.clone() }
    }

    pub fn local(&self, s: &str) -> String {
        if s.is_empty() { String::new() } else { self.clean.clean(s).to_string() }
    }

    pub fn file_id(&self, raw: &str) -> Option<String> {
        file_id(&self.base, raw)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn site_files_point_at_the_hub_and_scripts_go() {
        let h = Html::new(&"https://moodle.test/".parse().unwrap());
        let out = h.local(
            r#"<p onclick="x()">Hi<script>alert(1)</script><img src="https://moodle.test/pluginfile.php/5/a%20b.png?x=1&amp;y=2"><a href="https://other.test/pluginfile.php/1/f">f</a></p>"#,
        );
        assert!(out.contains(r#"src="/api/v1/files/moodle%3Afile%3A5%2Fa%2520b%2Epng%3Fx%3D1%26y%3D2""#), "{out}");
        assert!(out.contains(r#"href="https://other.test/pluginfile.php/1/f""#), "{out}");
        assert!(!out.contains("script") && !out.contains("onclick"), "{out}");
    }

    #[test]
    fn text_reads_html_as_lines() {
        assert_eq!(text("<p>Not before <b>Monday</b></p><p>and&nbsp;only</p>"), "Not before Monday\n\nand only");
        assert_eq!(text("  plain  "), "plain");
        assert_eq!(plain(" Infos &amp; Files "), "Infos & Files");
        assert_eq!(iso(Some(1_790_000_000)).as_deref(), Some("2026-09-21T14:13:20Z"));
        assert_eq!(iso(Some(0)), None);
    }
}
