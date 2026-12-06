//! Minimal WebUntis client (AI-written): JSON-RPC for login and master data, the web UI's REST endpoints for
//! absences. Schools lock accounts after failed logins, so nothing here retries a login. One session is one login,
//! the calls, one logout; callers always end it with [`Session::logout`]. Answers stay WebUntis' own JSON.

use base64::{Engine, engine::general_purpose::STANDARD};
use cookie::Cookie;
use jiff::{ToSpan, civil::Date};
use reqwest::{RequestBuilder, Response};
use serde_json::{Value, json};
use url::Url;

const USER_AGENT: &str =
    "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0 Safari/537.36";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Wrong user name or password: never retried automatically.
    #[error("{0}: user name or password rejected")]
    Rejected(&'static str),

    /// Any other refusal of the login (a locked account, say): not retried automatically either.
    #[error("{0}: login refused: {1}")]
    Refused(&'static str, String),

    /// The server has no school of that login name (before any password check).
    #[error("{0}: school not found")]
    UnknownSchool(&'static str),

    #[error("{0}")]
    Failed(String),
}

fn failed(what: &'static str, e: reqwest::Error) -> Error {
    Error::Failed(format!("{what}: {}", reason(&e.without_url())))
}

/// What went wrong on the way, in words a user can act on; reqwest's own text is "error sending request".
fn reason(e: &reqwest::Error) -> String {
    if e.is_timeout() {
        "no answer in time".into()
    } else if e.is_connect() {
        "can't connect".into()
    } else {
        e.to_string()
    }
}

/// A WebUntis date as the API spells it: 20261006.
pub fn date_number(d: Date) -> i32 {
    i32::from(d.year()) * 10000 + i32::from(d.month()) * 100 + i32::from(d.day())
}

fn data(mut v: Value, field: &str) -> Value {
    v["data"][field].take()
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
    ) -> Result<Self, Error> {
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
        let session = r["sessionId"].as_str().ok_or_else(|| Error::Failed("authenticate: no session".into()))?;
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

    pub async fn rpc(&mut self, method: &'static str, params: Value) -> Result<Value, Error> {
        self.rpc_id += 1;
        let body = json!({"id": self.rpc_id.to_string(), "method": method, "params": params, "jsonrpc": "2.0"});
        let req = self.http.post(self.url("jsonrpc.do")).query(&[("school", &self.school)]).json(&body);
        let res = self.request(req).send().await.map_err(|e| failed(method, e))?;
        self.keep_cookies(&res);
        match res.status().as_u16() {
            200 => {}
            404 => return Err(Error::UnknownSchool(method)),
            status => return Err(Error::Failed(format!("{method}: HTTP {status}"))),
        }

        // Inside a session, an HTML page instead of JSON means WebUntis ended it.
        let hint = if method == "authenticate" { "" } else { " (session expired?)" };
        let mut body: Value = res.json().await.map_err(|_| Error::Failed(format!("{method}: no JSON answer{hint}")))?;
        let error = &body["error"];
        if error.is_object() {
            if error["code"] == -8504 {
                return Err(Error::Rejected(method));
            }
            let message = error["message"].as_str().unwrap_or("error");
            // JSON-RPC's own codes (-32768 to -32000) are the server's trouble, not the login's.
            let protocol = error["code"].as_i64().is_some_and(|c| (-32768..=-32000).contains(&c));
            if method == "authenticate" && !protocol {
                return Err(Error::Refused(method, message.to_owned()));
            }
            return Err(Error::Failed(format!("{method}: {message}")));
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
    ) -> Result<Value, Error> {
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
            return Err(Error::Failed(format!("{what}: HTTP {}", res.status().as_u16())));
        }
        res.json().await.map_err(|_| Error::Failed(format!("{what}: no JSON answer")))
    }

    /// A short-lived JWT for `api/rest/view/v1/*` and its tenant id (optional).
    pub async fn token(&mut self) -> Result<(String, Option<String>), Error> {
        let req = self.request(self.http.get(self.url("api/token/new")));
        let res = req.send().await.map_err(|e| failed("token/new", e))?;
        self.keep_cookies(&res);
        if res.status() != 200 {
            return Err(Error::Failed(format!("token/new: HTTP {}", res.status().as_u16())));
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

    /// The timetable of one element (5 = student) in 4-week pieces, one after another: Spengergasse resets bursts
    /// of requests.
    pub async fn timetable(&mut self, id: i64, kind: i64, start: Date, end: Date) -> Result<Vec<Value>, Error> {
        let mut lessons = vec![];
        for (a, b) in chunks(start, end, 28) {
            let options = json!({"options": {
                "element": {"id": id, "type": kind},
                "startDate": date_number(a),
                "endDate": date_number(b),
                "showInfo": true,
                "showSubstText": true,
                "showLsText": true,
                "klasseFields": ["id", "name", "longname"],
                "subjectFields": ["id", "name", "longname"],
                "teacherFields": ["id", "name", "longname"],
                "roomFields": ["id", "name", "longname"],
            }});
            if let Value::Array(part) = self.rpc("getTimetable", options).await? {
                lessons.extend(part);
            }
        }
        Ok(lessons)
    }

    fn span(student: i64, start: Date, end: Date) -> Vec<(&'static str, String)> {
        vec![
            ("startDate", date_number(start).to_string()),
            ("endDate", date_number(end).to_string()),
            ("studentId", student.to_string()),
            ("excuseStatusId", "-1".to_owned()),
        ]
    }

    /// The class register's absences of a student, with their excuse state.
    pub async fn absences(&mut self, student: i64, start: Date, end: Date) -> Result<Value, Error> {
        let span = Self::span(student, start, end);
        Ok(data(self.rest("absences", "api/classreg/absences/students", &span, None).await?, "absences"))
    }

    /// The per-lesson view of absences, or of lateness only. Not every school lets students call it.
    pub async fn absence_times(
        &mut self,
        student: i64,
        start: Date,
        end: Date,
        lateness: bool,
    ) -> Result<Value, Error> {
        let mut q = Self::span(student, start, end);
        q.push(("excludeAbsences", lateness.to_string()));
        q.push(("excludeLateness", (!lateness).to_string()));
        Ok(data(self.rest("absencetimes", "api/classreg/absencetimes/student", &q, None).await?, "absenceTimes"))
    }

    /// The homework of the signed-in student's lessons given between two dates, with those lessons and teachers.
    pub async fn homework(&mut self, start: Date, end: Date) -> Result<Value, Error> {
        let span = [("startDate", date_number(start).to_string()), ("endDate", date_number(end).to_string())];
        Ok(self.rest("homeworks", "api/homeworks/lessons", &span, None).await?["data"].take())
    }

    /// The exams of a class (-1: the signed-in student's) between two dates.
    pub async fn exams(&mut self, klasse: i64, start: Date, end: Date) -> Result<Value, Error> {
        let q = [
            ("startDate", date_number(start).to_string()),
            ("endDate", date_number(end).to_string()),
            ("klasseId", klasse.to_string()),
            ("withGrades", "false".to_owned()),
        ];
        Ok(data(self.rest("exams", "api/exams", &q, None).await?, "exams"))
    }

    /// The classes (1), teachers (2) or rooms (4) whose timetables the user may see, as the week view lists them.
    pub async fn elements(&mut self, kind: i64, date: Date) -> Result<Value, Error> {
        let q = [("type", kind.to_string()), ("date", date.to_string())];
        Ok(self.rest("pageconfig", "api/public/timetable/weekly/pageconfig", &q, None).await?["data"]["elements"]
            .take())
    }

    /// The week of one element (1 class, 2 teacher, 4 room, 5 student) that holds `date`, as the week view shows it:
    /// `elements` names everyone in it, `elementPeriods` holds the lessons by element id.
    pub async fn week(&mut self, kind: i64, id: i64, date: Date) -> Result<Value, Error> {
        let q = [
            ("elementType", kind.to_string()),
            ("elementId", id.to_string()),
            ("date", date.to_string()),
            ("formatId", "1".to_owned()),
        ];
        Ok(self.rest("weekly/data", "api/public/timetable/weekly/data", &q, None).await?["data"]["result"]["data"]
            .take())
    }

    /// The signed-in person's display name from the web UI's app data.
    pub async fn display_name(&mut self) -> Result<Value, Error> {
        let token = self.token().await?;
        let mut app = self.rest("app/data", "api/rest/view/v1/app/data", &[], Some(&token)).await?;
        Ok(app["user"]["person"]["displayName"].take())
    }

    /// Ends the session; it may already be gone.
    pub async fn logout(mut self) {
        let _ = self.rpc("logout", json!({})).await;
    }
}

/// `[start, end]` in pieces of at most `days` days.
fn chunks(mut start: Date, end: Date, days: i64) -> Vec<(Date, Date)> {
    let mut out = vec![];
    while start <= end {
        let last = start.checked_add((days - 1).days()).expect("dates stay in range");
        out.push((start, last.min(end)));
        start = last.tomorrow().expect("dates stay in range");
    }
    out
}

/// A school of the public WebUntis school search.
#[derive(Debug, Clone)]
pub struct School {
    pub name: String,
    pub address: String,
    /// Its WebUntis host, such as `spengergasse.webuntis.com`.
    pub server: String,
    /// The `?school=` value of its logins.
    pub login_name: String,
}

/// What the school search found.
#[derive(Debug, Clone)]
pub enum Found {
    Schools(Vec<School>),
    /// More schools match than WebUntis lists.
    TooMany,
}

/// Schools whose name or place matches `query`; `None` when the search failed.
pub async fn search_schools(http: &reqwest::Client, search: &Url, query: &str) -> Option<Found> {
    let body = json!({"id": "1", "method": "searchSchool", "params": [{"search": query}], "jsonrpc": "2.0"});
    let res: Value = http.post(search.clone()).json(&body).send().await.ok()?.json().await.ok()?;
    if res["error"]["code"] == -6003 {
        return Some(Found::TooMany);
    }
    let text = |s: &Value, key: &str| s[key].as_str().unwrap_or_default().to_owned();
    let schools = res["result"]["schools"].as_array()?.iter().map(|s| School {
        name: text(s, "displayName"),
        address: text(s, "address"),
        server: text(s, "server"),
        login_name: text(s, "loginName"),
    });
    Some(Found::Schools(schools.filter(|s| !s.server.is_empty() && !s.login_name.is_empty()).collect()))
}

/// The login name of the one school on this WebUntis host (the `?school=` value), from the public school search.
pub async fn find_school(http: &reqwest::Client, search: &Url, server: &str) -> Option<String> {
    let name = server.split('.').next().unwrap_or(server);
    let Found::Schools(schools) = search_schools(http, search, name).await? else { return None };
    let mut names = schools.into_iter().filter(|s| s.server.eq_ignore_ascii_case(server)).map(|s| s.login_name);
    match (names.next(), names.next()) {
        (Some(one), None) => Some(one),
        _ => None,
    }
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
