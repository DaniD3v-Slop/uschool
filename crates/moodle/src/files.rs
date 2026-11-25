//! Files of the site: downloads with the token, uploads into draft areas (AI-written).

use reqwest::{
    Body, Response,
    header::{CONTENT_DISPOSITION, CONTENT_TYPE, HeaderMap},
    multipart::{Form, Part},
};
use serde::Deserialize;
use url::Url;

use crate::{Client, Error, Result, exception};

/// An open download: stream `response` for the body.
pub struct File {
    pub name: String,
    pub mime: String,
    /// The length as passed on; unknown when the body comes compressed.
    pub size: Option<u64>,
    pub response: Response,
}

impl File {
    pub(crate) fn new(response: Response, fallback: &str) -> Self {
        let name = disposition_name(response.headers()).unwrap_or_else(|| fallback.to_owned());
        Self { name, mime: mime(response.headers()), size: response.content_length(), response }
    }
}

pub(crate) fn mime(headers: &HeaderMap) -> String {
    let value = headers.get(CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("application/octet-stream");
    value.split(';').next().unwrap_or_default().trim().to_ascii_lowercase()
}

fn disposition_name(headers: &HeaderMap) -> Option<String> {
    let value = headers.get(CONTENT_DISPOSITION)?.to_str().ok()?;
    let name = value.split(';').map(str::trim).find_map(|part| {
        if let Some(encoded) = part.strip_prefix("filename*=UTF-8''") {
            return Some(percent_decode(encoded));
        }
        part.strip_prefix("filename=").map(|n| n.trim_matches('"').to_owned())
    })?;
    Some(name).filter(|n| !n.is_empty())
}

fn percent_decode(s: &str) -> String {
    url::form_urlencoded::parse(format!("x={}", s.replace('+', "%2B")).as_bytes())
        .next()
        .map(|(_, v)| v.into_owned())
        .unwrap_or_default()
}

#[derive(Deserialize)]
struct Uploaded {
    itemid: i64,
}

/// The part of a file address of this site after `pluginfile.php/`, with its query but without token and
/// `forcedownload`. Errors when `raw` is no file of this site, so the token never leaves it.
pub fn file_path(base: &Url, raw: &str) -> Result<String> {
    let url = base.join(raw).map_err(|_| Error::BadUrl("Not a Moodle file address"))?;
    if url.origin() != base.origin() {
        return Err(Error::BadUrl("Not a file on this Moodle"));
    }
    let rest = url.path().strip_prefix(base.path()).unwrap_or_default();
    let path = rest
        .strip_prefix("pluginfile.php/")
        .or_else(|| rest.strip_prefix("webservice/pluginfile.php/"))
        .or_else(|| rest.strip_prefix("tokenpluginfile.php/").and_then(|r| Some(r.split_once('/')?.1)))
        .filter(|p| !p.is_empty())
        .ok_or(Error::BadUrl("Not a Moodle file (pluginfile.php)"))?;
    let mut query = url::form_urlencoded::Serializer::new(String::new());
    query.extend_pairs(url.query_pairs().filter(|(k, _)| k != "token" && k != "forcedownload"));
    let query = query.finish();
    Ok(if query.is_empty() { path.to_owned() } else { format!("{path}?{query}") })
}

impl Client {
    /// The web service address of a file of this site (see `file_path`), with the token.
    pub fn file_url(&self, raw: &str, token: &str) -> Result<Url> {
        let path = file_path(&self.base, raw)?;
        let mut url = self.url(&format!("webservice/pluginfile.php/{path}"));
        url.query_pairs_mut().append_pair("token", token);
        Ok(url)
    }

    /// Opens a file of the site; Moodle answers file errors with a JSON exception and HTTP 200 or 404.
    pub async fn open_file(&self, raw: &str, token: &str) -> Result<File> {
        let url = self.file_url(raw, token)?;
        let fallback = url.path_segments().and_then(|mut s| s.next_back()).map(percent_decode).unwrap_or_default();
        let res = self.http.get(url).send().await.map_err(|e| Error::transport("File", e))?;
        let status = res.status().as_u16();
        if status == 200 && mime(res.headers()) != "application/json" {
            return Ok(File::new(res, &fallback));
        }
        let body = res.bytes().await.unwrap_or_default();
        if let Some(e) = exception(&body) {
            return Err(e);
        }
        Err(match status {
            200 => Error::Http("File: unexpected answer".into()),
            404 => Error::NotFound(format!("File: HTTP {status}")),
            _ => Error::Http(format!("File: HTTP {status}")),
        })
    }

    /// Puts a file into a draft area and returns the area's item id; item id 0 makes a new area.
    pub async fn upload(&self, token: &str, item_id: i64, name: &str, body: Body, len: u64) -> Result<i64> {
        let part = Part::stream_with_length(body, len).file_name(name.to_owned()).mime_str("application/octet-stream");
        let form = Form::new()
            .text("token", token.to_owned())
            .text("filearea", "draft")
            .text("itemid", item_id.to_string())
            .part("file_1", part.expect("valid media type"));
        let res = self.http.post(self.url("webservice/upload.php")).multipart(form).send().await;
        let res = res.map_err(|e| Error::transport("Upload", e))?;
        let body = res.bytes().await.map_err(|e| Error::transport("Upload", e))?;
        if let Some(e) = exception(&body) {
            return Err(e);
        }
        let out: Vec<Uploaded> =
            serde_json::from_slice(&body).map_err(|_| Error::Http("Upload: unexpected answer".into()))?;
        out.first().map(|u| u.itemid).ok_or_else(|| Error::Http("Upload: unexpected answer".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client(base: &str) -> Client {
        Client::new(reqwest::Client::new(), base.parse().unwrap())
    }

    #[test]
    fn file_urls_stay_on_the_site() {
        let c = client("https://moodle.test/sub");
        let url = c.file_url("/sub/pluginfile.php/5/a.pdf?forcedownload=1&token=old", "TK").unwrap();
        assert_eq!(url.as_str(), "https://moodle.test/sub/webservice/pluginfile.php/5/a.pdf?token=TK");
        let key = "https://moodle.test/sub/tokenpluginfile.php/key/5/a%20b.pdf?forcedownload=1&v=2";
        assert_eq!(file_path(&c.base, key).unwrap(), "5/a%20b.pdf?v=2");
        assert_eq!(file_path(&c.base, "pluginfile.php/5/a%20b.pdf?v=2").unwrap(), "5/a%20b.pdf?v=2");
        for bad in [
            "https://evil.test/sub/pluginfile.php/5/a",
            "http://moodle.test/sub/pluginfile.php/5/a",
            "https://moodle.test:444/sub/pluginfile.php/5/a",
            "/sub/login/index.php",
            "/pluginfile.php/5/a",
            "/sub/x/../pluginfile.php/5/a/../../../../login",
        ] {
            assert!(c.file_url(bad, "TK").is_err(), "{bad}");
        }
    }

    #[test]
    fn disposition_names_are_decoded() {
        let mut h = HeaderMap::new();
        h.insert(CONTENT_DISPOSITION, "attachment; filename*=UTF-8''%C3%9Cbung%201.pdf".parse().unwrap());
        assert_eq!(disposition_name(&h).as_deref(), Some("Übung 1.pdf"));
        h.insert(CONTENT_DISPOSITION, "inline; filename=\"a b.txt\"".parse().unwrap());
        assert_eq!(disposition_name(&h).as_deref(), Some("a b.txt"));
    }
}
