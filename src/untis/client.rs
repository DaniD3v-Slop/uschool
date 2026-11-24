//! Minimal WebUntis client (AI-written): JSON-RPC for login and master data, the web UI's REST endpoints for
//! absences. Schools lock accounts after failed logins, so nothing here retries a login. One session is one login,
//! the calls, one logout; callers always end it with [`Session::logout`].

use axum_extra::extract::cookie::Cookie;
use base64::{Engine, engine::general_purpose::STANDARD};
use jiff::{ToSpan, civil::Date};
use reqwest::{RequestBuilder, Response};
use serde_json::{Value, json};
use url::Url;

use super::model::untis_date;

const USER_AGENT: &str =
    "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0 Safari/537.36";

#[derive(Debug, thiserror::Error)]
pub enum UntisError {
    /// Wrong user name or password: never retried automatically.
    #[error("{0}: user name or password rejected")]
    Rejected(&'static str),

    /// The server has no school of that login name (before any password check).
    #[error("{0}: school not found")]
    UnknownSchool(&'static str),

    #[error("{0}")]
    Failed(String),
}

fn failed(what: &'static str, e: reqwest::Error) -> UntisError {
    UntisError::Failed(format!("{what}: {}", e.without_url()))
}

pub struct Session<'a> {
    http: &'a reqwest::Client,
    /// `https://{server}/WebUntis/`.
    base: Url,
    school: String,
    cookies: Vec<(String, String)>,
    rpc_id: u32,
    pub person_id: i64,
    pub person_type: i64,
    pub klasse_id: i64,
}

impl<'a> Session<'a> {
    pub async fn login(
        http: &'a reqwest::Client,
        base: Url,
        school: &str,
        user: &str,
        password: &str,
    ) -> Result<Self, UntisError> {
        let mut s = Self {
            http,
            base,
            school: school.to_owned(),
            cookies: vec![("schoolname".into(), format!("_{}", STANDARD.encode(school)))],
            rpc_id: 0,
            person_id: 0,
            person_type: 0,
            klasse_id: 0,
        };
        let r = s.rpc("authenticate", json!({"user": user, "password": password, "client": "school"})).await?;
        let session = r["sessionId"].as_str().ok_or_else(|| UntisError::Failed("authenticate: no session".into()))?;
        s.set_cookie("JSESSIONID", session);
        s.person_id = r["personId"].as_i64().unwrap_or(0);
        s.person_type = r["personType"].as_i64().unwrap_or(0);
        s.klasse_id = r["klasseId"].as_i64().unwrap_or(0);
        Ok(s)
    }

    fn set_cookie(&mut self, name: &str, value: &str) {
        match self.cookies.iter_mut().find(|c| c.0 == name) {
            Some(c) => c.1 = value.to_owned(),
            None => self.cookies.push((name.to_owned(), value.to_owned())),
        }
    }

    /// The session's own cookie jar: the shared client keeps none.
    fn keep_cookies(&mut self, res: &Response) {
        for header in res.headers().get_all(reqwest::header::SET_COOKIE) {
            if let Some(c) = header.to_str().ok().and_then(|h| Cookie::parse(h).ok()) {
                self.set_cookie(c.name(), c.value());
            }
        }
    }

    fn request(&self, req: RequestBuilder) -> RequestBuilder {
        let cookies: Vec<String> = self.cookies.iter().map(|(k, v)| format!("{k}={v}")).collect();
        req.header("User-Agent", USER_AGENT)
            .header("X-Requested-With", "XMLHttpRequest")
            .header("Accept", "application/json")
            .header("Cookie", cookies.join("; "))
    }

    fn url(&self, path: &str) -> Url {
        self.base.join(path).expect("static WebUntis path")
    }

    pub async fn rpc(&mut self, method: &'static str, params: Value) -> Result<Value, UntisError> {
        self.rpc_id += 1;
        let body = json!({"id": self.rpc_id.to_string(), "method": method, "params": params, "jsonrpc": "2.0"});
        let req = self.http.post(self.url("jsonrpc.do")).query(&[("school", &self.school)]).json(&body);
        let res = self.request(req).send().await.map_err(|e| failed(method, e))?;
        self.keep_cookies(&res);
        match res.status().as_u16() {
            200 => {}
            404 => return Err(UntisError::UnknownSchool(method)),
            status => return Err(UntisError::Failed(format!("{method}: HTTP {status}"))),
        }

        let mut body: Value =
            res.json().await.map_err(|_| UntisError::Failed(format!("{method}: no JSON answer (session expired?)")))?;
        let error = &body["error"];
        if error.is_object() {
            if error["code"] == -8504 {
                return Err(UntisError::Rejected(method));
            }
            let message = error["message"].as_str().unwrap_or("error");
            return Err(UntisError::Failed(format!("{method}: {message}")));
        }
        Ok(body["result"].take())
    }

    /// GET on the web UI's REST API (cookie session, optional bearer `(token, tenant id)`).
    pub async fn rest(
        &mut self,
        what: &'static str,
        path: &str,
        query: &[(&str, String)],
        bearer: Option<&(String, Option<String>)>,
    ) -> Result<Value, UntisError> {
        let mut req = self.request(self.http.get(self.url(path)).query(query));
        if let Some((token, tenant)) = bearer {
            req = req.bearer_auth(token);
            if let Some(tenant) = tenant {
                req = req.header("Tenant-Id", tenant);
            }
        }
        let res = req.send().await.map_err(|e| failed(what, e))?;
        self.keep_cookies(&res);
        if res.status() != 200 {
            return Err(UntisError::Failed(format!("{what}: HTTP {}", res.status().as_u16())));
        }
        res.json().await.map_err(|_| UntisError::Failed(format!("{what}: no JSON answer")))
    }

    /// A short-lived JWT for `api/rest/view/v1/*` and its tenant id (optional).
    pub async fn token(&mut self) -> Result<(String, Option<String>), UntisError> {
        let req = self.request(self.http.get(self.url("api/token/new")));
        let res = req.send().await.map_err(|e| failed("token/new", e))?;
        self.keep_cookies(&res);
        if res.status() != 200 {
            return Err(UntisError::Failed(format!("token/new: HTTP {}", res.status().as_u16())));
        }
        let token = res.text().await.map_err(|e| failed("token/new", e))?.trim().to_owned();
        let tenant = token
            .split('.')
            .nth(1)
            .and_then(|p| base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(p.trim_end_matches('=')).ok())
            .and_then(|p| serde_json::from_slice::<Value>(&p).ok())
            .and_then(|p| match &p["tenant_id"] {
                Value::Null => None,
                Value::String(s) => Some(s.clone()),
                other => Some(other.to_string()),
            });
        Ok((token, tenant))
    }

    /// Ends the session; it may already be gone.
    pub async fn logout(mut self) {
        let _ = self.rpc("logout", json!({})).await;
    }
}

/// `[start, end]` in pieces of at most `days` days.
pub fn chunks(mut start: Date, end: Date, days: i64) -> Vec<(Date, Date)> {
    let mut out = vec![];
    while start <= end {
        let last = start.checked_add((days - 1).days()).expect("dates stay in range");
        out.push((start, last.min(end)));
        start = last.tomorrow().expect("dates stay in range");
    }
    out
}

/// The login name of the one school on this WebUntis host (the `?school=` value), from the public school search.
pub async fn find_school(http: &reqwest::Client, search: &Url, server: &str) -> Option<String> {
    let name = server.split('.').next().unwrap_or(server);
    let body = json!({"id": "1", "method": "searchSchool", "params": [{"search": name}], "jsonrpc": "2.0"});
    let res: Value = http.post(search.clone()).json(&body).send().await.ok()?.json().await.ok()?;
    let names: Vec<&str> = res["result"]["schools"]
        .as_array()?
        .iter()
        .filter(|s| s["server"].as_str().is_some_and(|h| h.eq_ignore_ascii_case(server)))
        .filter_map(|s| s["loginName"].as_str().filter(|n| !n.is_empty()))
        .collect();
    match names[..] {
        [one] => Some(one.to_owned()),
        _ => None,
    }
}

fn data(mut v: Value, field: &str) -> Value {
    v["data"][field].take()
}

/// Everything the absence pages need, in WebUntis' own shapes (dates YYYYMMDD, times HHMM), up to `today`.
pub async fn pull(s: &mut Session<'_>, today: Date, fetched_at: String) -> Result<Value, UntisError> {
    let schoolyear = s.rpc("getCurrentSchoolyear", json!({})).await?;
    let holidays = s.rpc("getHolidays", json!({})).await?;
    let timegrid = s.rpc("getTimegridUnits", json!({})).await?;

    let year: super::model::SchoolYear = serde_json::from_value(schoolyear.clone())
        .map_err(|_| UntisError::Failed("getCurrentSchoolyear: no school year".into()))?;
    let (start, end) = (year.start_date.0, year.end_date.0.min(today));

    // The timetable in 4-week pieces, one after another (Spengergasse resets bursts of requests).
    let mut lessons = vec![];
    for (a, b) in chunks(start, end, 28) {
        let options = json!({"options": {
            "element": {"id": s.person_id, "type": if s.person_type == 0 { 5 } else { s.person_type }},
            "startDate": untis_date(a),
            "endDate": untis_date(b),
            "showInfo": true,
            "showSubstText": true,
            "showLsText": true,
            "klasseFields": ["id", "name", "longname"],
            "subjectFields": ["id", "name", "longname"],
        }});
        if let Value::Array(part) = s.rpc("getTimetable", options).await? {
            lessons.extend(part);
        }
    }

    let span = [
        ("startDate", untis_date(start).to_string()),
        ("endDate", untis_date(end).to_string()),
        ("studentId", s.person_id.to_string()),
        ("excuseStatusId", "-1".to_owned()),
    ];
    let absences = data(s.rest("absences", "api/classreg/absences/students", &span, None).await?, "absences");

    // The per-lesson view: once without lateness (real absences), once lateness only. Not every school lets
    // students call it; the model then falls back to its own overlap logic.
    let times = |absences: bool| {
        let mut q = span.to_vec();
        q.push(("excludeAbsences", (!absences).to_string()));
        q.push(("excludeLateness", absences.to_string()));
        q
    };
    let (mut absence_times, mut lateness_times) = (Value::Null, Value::Null);
    if let Ok(a) = s.rest("absencetimes", "api/classreg/absencetimes/student", &times(true), None).await
        && let Ok(l) = s.rest("absencetimes", "api/classreg/absencetimes/student", &times(false), None).await
    {
        (absence_times, lateness_times) = (data(a, "absenceTimes"), data(l, "absenceTimes"));
    }

    let mut display_name = Value::Null;
    if let Ok(token) = s.token().await
        && let Ok(mut app) = s.rest("app/data", "api/rest/view/v1/app/data", &[], Some(&token)).await
    {
        display_name = app["user"]["person"]["displayName"].take();
    }

    Ok(json!({
        "fetchedAt": fetched_at,
        "personId": s.person_id,
        "klasseId": s.klasse_id,
        "displayName": display_name,
        "schoolyear": schoolyear,
        "holidays": holidays,
        "timegrid": timegrid,
        "lessons": lessons,
        "absences": absences,
        "absenceTimes": absence_times,
        "latenessTimes": lateness_times,
    }))
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    #[test]
    fn chunks_cover_the_range() {
        let got = chunks(date(2026, 9, 7), date(2026, 10, 6), 28);
        assert_eq!(got, [(date(2026, 9, 7), date(2026, 10, 4)), (date(2026, 10, 5), date(2026, 10, 6))]);
    }
}
