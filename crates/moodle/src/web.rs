//! A logged-in session on the Moodle website for pages the web service lacks (AI-written). It keeps its own
//! cookies and follows redirects itself, only on the site.

use std::{collections::BTreeMap, sync::Mutex};

use cookie::Cookie;
use reqwest::{Method, Response, StatusCode, header};
use url::Url;

use crate::{Client, Error, Result};

const MAX_REDIRECTS: usize = 10;

pub struct WebSession {
    client: Client,
    cookies: Mutex<BTreeMap<String, String>>,
}

impl WebSession {
    /// Logs in through the website form. [`Error::WebLogin`] when the site refuses: do not try again with it.
    pub async fn login(client: &Client, user: &str, password: &str) -> Result<Self> {
        let s = Self { client: client.clone(), cookies: Mutex::default() };
        let page = s.send(Method::GET, "login/index.php", None).await?.text().await;
        let page = page.map_err(|e| Error::transport("Moodle website", e))?;
        let token = scraper::Html::parse_document(&page)
            .select(&scraper::Selector::parse("input[name=logintoken]").expect("selector"))
            .find_map(|i| i.attr("value").map(str::to_owned))
            .unwrap_or_default();
        let form = [("username", user), ("password", password), ("logintoken", &token)]
            .map(|(k, v)| (k.to_owned(), v.to_owned()));
        let res = s.send(Method::POST, "login/index.php", Some(&form)).await?;
        if on_login_page(&res) {
            return Err(Error::WebLogin);
        }
        Ok(s)
    }

    /// A page of the site, by path relative to the site root. [`Error::LoggedOut`] when the session ended.
    pub async fn get(&self, path: &str) -> Result<Response> {
        self.checked(Method::GET, path, None).await
    }

    pub async fn post(&self, path: &str, form: &[(String, String)]) -> Result<Response> {
        self.checked(Method::POST, path, Some(form)).await
    }

    async fn checked(&self, method: Method, path: &str, form: Option<&[(String, String)]>) -> Result<Response> {
        let res = self.send(method, path, form).await?;
        if on_login_page(&res) {
            return Err(Error::LoggedOut);
        }
        Ok(res)
    }

    async fn send(&self, mut method: Method, path: &str, mut form: Option<&[(String, String)]>) -> Result<Response> {
        let mut url = self.client.url(path);
        for _ in 0..=MAX_REDIRECTS {
            let mut req =
                self.client.http.request(method.clone(), url.clone()).header(header::USER_AGENT, "school-hub");
            if let Some(cookies) = self.cookie_header() {
                req = req.header(header::COOKIE, cookies);
            }
            if let Some(form) = form {
                req = req.form(form);
            }
            let res = req.send().await.map_err(|e| Error::transport("Moodle website", e))?;
            self.keep_cookies(&res);
            let Some(next) = redirect(&res) else {
                return Ok(res);
            };
            if next.origin() != self.client.base.origin() {
                return Err(Error::Http("Moodle website redirects off the site".into()));
            }
            if !matches!(res.status(), StatusCode::TEMPORARY_REDIRECT | StatusCode::PERMANENT_REDIRECT) {
                method = Method::GET;
                form = None;
            }
            url = next;
        }
        Err(Error::Http("Moodle website redirects too often".into()))
    }

    fn cookie_header(&self) -> Option<String> {
        let jar = self.cookies.lock().expect("cookie jar");
        (!jar.is_empty()).then(|| jar.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("; "))
    }

    fn keep_cookies(&self, res: &Response) {
        let mut jar = self.cookies.lock().expect("cookie jar");
        for value in res.headers().get_all(header::SET_COOKIE) {
            let Some(c) = value.to_str().ok().and_then(|v| Cookie::parse(v).ok()) else { continue };
            if c.value().is_empty()
                || c.max_age().is_some_and(|age| age.is_zero() || age.is_negative())
                || c.value() == "deleted"
            {
                jar.remove(c.name());
            } else {
                jar.insert(c.name().to_owned(), c.value().to_owned());
            }
        }
    }
}

fn redirect(res: &Response) -> Option<Url> {
    if !res.status().is_redirection() {
        return None;
    }
    let location = res.headers().get(header::LOCATION)?.to_str().ok()?;
    res.url().join(location).ok()
}

fn on_login_page(res: &Response) -> bool {
    res.url().path().contains("/login/")
}
