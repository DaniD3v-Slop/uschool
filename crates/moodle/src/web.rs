//! A logged-in session on the Moodle website for pages the web service lacks (AI-written). It has its own
//! cookies and follows redirects only on the site.

use std::sync::Arc;

use reqwest::{Method, Response, cookie::Jar, header, redirect};

use crate::{Client, Error, Result};

const MAX_REDIRECTS: usize = 10;

pub struct WebSession {
    client: Client,
    http: reqwest::Client,
}

impl WebSession {
    /// Logs in through the website form. [`Error::WebLogin`] when the site refuses: do not try again with it.
    /// `http` carries the caller's timeouts; the session adds its cookies and redirect rule.
    pub async fn login(client: &Client, http: reqwest::ClientBuilder, user: &str, password: &str) -> Result<Self> {
        let origin = client.base.origin();
        let policy = redirect::Policy::custom(move |a| {
            if a.previous().len() > MAX_REDIRECTS {
                a.error("Moodle website redirects too often")
            } else if a.url().origin() != origin {
                a.error("Moodle website redirects off the site")
            } else {
                a.follow()
            }
        });
        let http = http.cookie_provider(Arc::new(Jar::default())).redirect(policy).build();
        let s = Self { client: client.clone(), http: http.map_err(|e| Error::transport("Moodle website", e))? };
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

    async fn send(&self, method: Method, path: &str, form: Option<&[(String, String)]>) -> Result<Response> {
        let mut req = self.http.request(method, self.client.url(path)).header(header::USER_AGENT, "school-hub");
        if let Some(form) = form {
            req = req.form(form);
        }
        req.send().await.map_err(|e| Error::transport("Moodle website", e))
    }
}

fn on_login_page(res: &Response) -> bool {
    res.url().path().contains("/login/")
}
