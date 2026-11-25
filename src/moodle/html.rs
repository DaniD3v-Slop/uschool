//! Turning Moodle's text and HTML into what the website shows. Written by an AI.

use std::borrow::Cow;

use jiff::Timestamp;
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use url::Url;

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

/// Moodle files need the token, so the browser fetches them through the hub.
pub fn view_url(file_url: &str) -> String {
    format!("/api/v1/moodle/file?url={}", utf8_percent_encode(file_url, NON_ALPHANUMERIC))
}

/// Sanitizes Moodle HTML and points images and links to the site's files at the hub. The website sanitizes
/// again before showing it.
pub struct Html(ammonia::Builder<'static>);

impl Html {
    pub fn new(base: &Url) -> Self {
        let origin = base.origin();
        let mut b = ammonia::Builder::default();
        b.attribute_filter(move |_, attr, value| {
            if !matches!(attr, "src" | "href") {
                return Some(Cow::Borrowed(value));
            }
            let site_file =
                Url::parse(value).is_ok_and(|u| u.origin() == origin && u.path().contains("/pluginfile.php/"));
            Some(if site_file { Cow::Owned(view_url(value)) } else { Cow::Borrowed(value) })
        });
        Self(b)
    }

    pub fn local(&self, s: &str) -> String {
        if s.is_empty() { String::new() } else { self.0.clean(s).to_string() }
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
        assert!(out.contains(r#"src="/api/v1/moodle/file?url=https%3A%2F%2Fmoodle%2Etest%2Fpluginfile%2Ephp%2F5%2Fa%2520b%2Epng%3Fx%3D1%26y%3D2""#), "{out}");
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
