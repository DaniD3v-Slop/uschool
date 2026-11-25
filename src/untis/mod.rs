//! WebUntis absences (AI-written): the stored login, the sync and the views the absence pages and the letter use.
//! The last raw pull is stored per user, not the model, so model fixes apply without a new pull. A refused login
//! is never retried on its own: its hash blocks the sync until the user saves the login again.

pub mod letter;
pub mod model;
mod pull;
pub mod routes;

use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, Instant},
};

use jiff::{Timestamp, civil::Date, tz::TimeZone};
use regex::Regex;
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::Url;
use utoipa::ToSchema;

use crate::{
    config::Upstreams,
    db::{Db, UserId, now},
    error::{Error, Result, Service, truncate},
};
use model::{Absence, Group, Snapshot, Stats};
use webuntis::{Error as UntisError, Session};

const SERVICE: &str = "untis";
const STALE_AFTER: Duration = Duration::from_secs(30 * 60);
const MIN_GAP: i64 = 60;
const COOLDOWN: Duration = Duration::from_secs(60);

static VIENNA: TimeZone = jiff::tz::get!("Europe/Vienna");

/// WebUntis cloud hosts only: the server talks to whatever host a user enters.
static HOST: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^([a-z0-9]([a-z0-9-]*[a-z0-9])?\.)+webuntis\.com$").expect("static regex"));

pub fn vienna_now() -> model::Now {
    let now = Timestamp::now().to_zoned_datetime(VIENNA.clone());
    model::Now { date: now.date(), minutes: i32::from(now.hour()) * 60 + i32::from(now.minute()) }
}

pub fn today() -> Date {
    vienna_now().date
}

/// Now in UTC as `2026-10-06T08:00:00.000Z`.
fn utc_iso() -> String {
    Timestamp::now().strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
}

/// The stored WebUntis login; `place` is the town printed on the letter.
#[derive(Serialize, Deserialize, Clone, PartialEq)]
pub struct Login {
    server: String,
    school: String,
    user: String,
    password: String,
    #[serde(default)]
    place: String,
}

impl Login {
    /// Changes whenever the login changes, which lifts a block.
    fn hash(&self) -> String {
        let joined = [&self.server, &self.school, &self.user, &self.password].map(String::as_str).join("\0");
        hex16(&Sha256::digest(joined))
    }

    fn same_account(&self, other: &Self) -> bool {
        (&self.server, &self.school, &self.user, &self.password)
            == (&other.server, &other.school, &other.user, &other.password)
    }
}

fn hex16(bytes: &[u8]) -> String {
    bytes.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

#[derive(Serialize, ToSchema, Default)]
#[schema(as = untis::LoginInfo)]
pub struct LoginInfo {
    connected: bool,
    server: String,
    school: String,
    user: String,
    place: String,
}

#[derive(Deserialize, ToSchema)]
#[schema(as = untis::LoginInput)]
pub struct LoginInput {
    #[serde(default)]
    server: String,
    #[serde(default)]
    school: String,
    #[serde(default)]
    user: String,
    /// Empty keeps the stored password, for the same server and user only.
    #[serde(default)]
    password: String,
    #[serde(default)]
    place: String,
}

/// A host or a pasted WebUntis URL: the host and the `school=` value if the URL had one.
pub fn parse_server(text: &str) -> (String, Option<String>) {
    let raw = text.trim();
    let with_scheme = if raw.get(..7).is_some_and(|s| s.eq_ignore_ascii_case("http://"))
        || raw.get(..8).is_some_and(|s| s.eq_ignore_ascii_case("https://"))
    {
        raw.to_owned()
    } else {
        format!("https://{raw}")
    };
    let Ok(url) = Url::parse(&with_scheme) else { return (String::new(), None) };
    let host = url.host_str().unwrap_or_default().to_lowercase();
    let school = |query: &str| {
        url::form_urlencoded::parse(query.as_bytes()).find(|(k, _)| k == "school").map(|(_, v)| v.into_owned())
    };
    let school = url.query().and_then(school).or_else(|| url.fragment()?.split_once('?').and_then(|(_, q)| school(q)));
    (host, school)
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = untis::SyncStatus)]
pub struct SyncStatus {
    connected: bool,
    last_sync: Option<String>,
    last_error: Option<String>,
    /// Not set up counts as blocked: there is nothing to log in with.
    blocked: bool,
    stale: bool,
}

/// A school of the public WebUntis school search, as the login form takes it.
#[derive(Serialize, ToSchema)]
#[schema(as = untis::School)]
pub struct School {
    name: String,
    address: String,
    server: String,
    /// The login name for `school`.
    school: String,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = untis::Schools)]
pub struct Schools {
    schools: Vec<School>,
    /// More schools match than WebUntis lists: the search needs more of the name.
    too_many: bool,
}

/// A day with absences as the pages show it.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = untis::Day)]
pub struct DayView<'a> {
    #[schema(value_type = String, format = Date)]
    pub date: Date,
    status: DayStatus,
    only_late: bool,
    /// The user's own reason: what goes into the letter.
    pub reason: String,
    exported_at: Option<String>,
    asked_at: Option<String>,
    pub absences: Vec<&'a Absence>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
#[schema(as = untis::DayStatus)]
enum DayStatus {
    /// Nothing excused yet.
    Open,
    Partial,
    Excused,
}

#[derive(Default)]
struct Note {
    reason: String,
    exported_at: Option<String>,
    asked_at: Option<String>,
}

#[derive(Serialize, ToSchema)]
#[schema(as = untis::Range)]
pub struct Range {
    key: &'static str,
    #[schema(value_type = String, format = Date)]
    start: Date,
    #[schema(value_type = String, format = Date)]
    end: Date,
    label: String,
    current: &'static str,
}

#[derive(Default)]
struct UserState {
    /// One WebUntis session per user at a time: sync and login checks.
    busy: Arc<tokio::sync::Mutex<()>>,
    /// After WebUntis rejected a new login, the next try waits: schools lock accounts after a few.
    cooldown: Mutex<Option<Instant>>,
}

#[derive(Clone)]
pub struct Untis {
    /// Never follows redirects: a redirect would take the login elsewhere.
    http: reqwest::Client,
    up: Upstreams,
    db: Arc<Db>,
    users: Arc<Mutex<HashMap<UserId, Arc<UserState>>>>,
    /// The model of each user's last pull.
    models: moka::sync::Cache<UserId, Arc<Snapshot>>,
    /// School searches by query: schools rarely change, and typing must not reach WebUntis on every letter.
    schools: moka::future::Cache<String, Arc<Schools>>,
}

impl Untis {
    pub fn new(up: Upstreams, db: Arc<Db>) -> reqwest::Result<Self> {
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(30))
            .build()?;
        Ok(Self {
            http,
            up,
            db,
            users: Arc::default(),
            models: moka::sync::Cache::builder().max_capacity(256).time_to_idle(Duration::from_secs(3600)).build(),
            schools: moka::future::Cache::builder().max_capacity(2000).time_to_live(Duration::from_secs(86400)).build(),
        })
    }

    fn state(&self, user: UserId) -> Arc<UserState> {
        self.users.lock().expect("lock").entry(user).or_default().clone()
    }

    fn base(&self, server: &str) -> Url {
        self.up
            .untis
            .clone()
            .unwrap_or_else(|| Url::parse(&format!("https://{server}/WebUntis/")).expect("stored hosts match HOST"))
    }

    async fn session(&self, login: &Login) -> Result<Session<'_>, UntisError> {
        Session::login(&self.http, self.base(&login.server), &login.school, &login.user, &login.password).await
    }

    /// One login and logout, to check a login before it is stored.
    async fn check(&self, login: &Login) -> Result<(), UntisError> {
        self.session(login).await?.logout().await;
        Ok(())
    }

    async fn find_school(&self, server: &str) -> Option<String> {
        webuntis::find_school(&self.http, &self.up.untis_schools, server).await
    }

    /// Schools whose name or place matches, from WebUntis' public school search.
    pub async fn search_schools(&self, query: &str) -> Result<Arc<Schools>> {
        let query = query.trim().to_lowercase();
        if !(3..=100).contains(&query.chars().count()) {
            return Err(Error::bad("Search with 3 to 100 letters"));
        }
        if let Some(hit) = self.schools.get(&query).await {
            return Ok(hit);
        }

        let found = webuntis::search_schools(&self.http, &self.up.untis_schools, &query)
            .await
            .ok_or_else(|| Error::upstream(Service::Untis, 502, "The school search did not answer"))?;
        let found = Arc::new(match found {
            webuntis::Found::TooMany => Schools { schools: vec![], too_many: true },
            webuntis::Found::Schools(list) => Schools {
                schools: list
                    .into_iter()
                    .map(|s| School { name: s.name, address: s.address, server: s.server, school: s.login_name })
                    .collect(),
                too_many: false,
            },
        });
        self.schools.insert(query, found.clone()).await;
        Ok(found)
    }

    fn login(&self, user: UserId) -> Result<Option<Login>> {
        self.db.login(user, SERVICE)
    }

    /// The stored login without the password.
    pub fn login_info(&self, user: UserId) -> Result<LoginInfo> {
        Ok(match self.login(user)? {
            Some(l) => LoginInfo { connected: true, server: l.server, school: l.school, user: l.user, place: l.place },
            None => LoginInfo::default(),
        })
    }

    /// Stores the login after one check at WebUntis (only when the account changed).
    pub async fn set_login(&self, user: UserId, input: LoginInput) -> Result<()> {
        let fail = |m: &str| Error::login_refused(Service::Untis, m);
        let state = self.state(user);
        let _busy = state.busy.lock().await;

        let old = self.login(user)?;
        let (server, url_school) = parse_server(&input.server);
        if !server.is_empty() && !HOST.is_match(&server) {
            return Err(fail("Use the school's WebUntis address (something.webuntis.com)"));
        }
        let user_name = input.user.trim().to_owned();
        let mut school =
            Some(input.school.trim().to_owned()).filter(|s| !s.is_empty()).or(url_school).unwrap_or_default();
        if !server.is_empty() && school.is_empty() {
            school = self.find_school(&server).await.unwrap_or_default();
        }
        // The stored password only goes back to the account it belongs to.
        let kept = old
            .as_ref()
            .filter(|o| o.server == server && o.school == school && o.user == user_name)
            .map(|o| o.password.clone());
        let mut new = Login {
            school,
            password: Some(input.password).filter(|p| !p.is_empty()).or(kept).unwrap_or_default(),
            place: input.place.trim().to_owned(),
            user: user_name,
            server,
        };
        if !new.server.is_empty() && new.school.is_empty() {
            return Err(fail(&format!(
                "No school found on {}: enter its WebUntis login name (school= in the login URL)",
                new.server
            )));
        }
        if [&new.server, &new.school, &new.user, &new.password].iter().any(|f| f.is_empty()) {
            return Err(fail("Fill in all fields"));
        }

        // Saving a blocked login again is the user's one new try.
        let blocked: Option<String> = self.db.read(|c| {
            c.query_row("SELECT blocked_login FROM untis_sync WHERE user_id = ?1", [user], |r| r.get(0))
                .optional()
                .map(Option::flatten)
        })?;
        let changed = !old.is_some_and(|o| o.same_account(&new) && blocked != Some(o.hash()));
        if changed {
            if state.cooldown.lock().expect("lock").is_some_and(|until| Instant::now() < until) {
                return Err(fail("WebUntis just rejected a login, try again in a minute"));
            }
            let mut checked = self.check(&new).await;
            // WebUntis wants the school's login name ("spengergasse"), people type its real name: look it up.
            // The first try ended before any password check, so this is not a second login attempt.
            if let Err(UntisError::UnknownSchool(_)) = checked
                && let Some(found) = self.find_school(&new.server).await
                && found != new.school
            {
                new.school = found;
                checked = self.check(&new).await;
            }
            match checked {
                Ok(()) => {}
                Err(UntisError::Rejected(_)) => {
                    *state.cooldown.lock().expect("lock") = Some(Instant::now() + COOLDOWN);
                    return Err(fail("WebUntis rejects the user name or password"));
                }
                Err(UntisError::Refused(_, message)) => {
                    *state.cooldown.lock().expect("lock") = Some(Instant::now() + COOLDOWN);
                    return Err(fail(&format!("WebUntis refuses the login: {}", truncate(message, 200))));
                }
                Err(UntisError::UnknownSchool(_)) => {
                    return Err(fail(
                        "School not found on this server: use its WebUntis login name (school= in the login URL)",
                    ));
                }
                Err(e) => {
                    return Err(fail(&format!("Couldn't check the login at WebUntis, is the server right? ({e})")));
                }
            }
        }

        self.db.set_login(user, SERVICE, &new)?;
        if changed {
            self.db.write(|c| {
                c.execute(
                    "UPDATE untis_sync SET last_sync = NULL, last_error = NULL, last_attempt = NULL,
                     blocked_login = NULL WHERE user_id = ?1",
                    [user],
                )
            })?;
        }
        Ok(())
    }

    /// Drops the stored login; the absences already pulled stay.
    pub async fn forget(&self, user: UserId) -> Result<()> {
        let state = self.state(user);
        let _busy = state.busy.lock().await;
        self.db.delete_login(user, SERVICE)?;
        self.models.invalidate(&user);
        Ok(())
    }

    pub fn status(&self, user: UserId) -> Result<SyncStatus> {
        let login = self.login(user)?;
        let row = self.db.read(|c| {
            c.query_row("SELECT last_sync, last_error, blocked_login FROM untis_sync WHERE user_id = ?1", [user], |r| {
                Ok((r.get::<_, Option<String>>(0)?, r.get(1)?, r.get::<_, Option<String>>(2)?))
            })
            .optional()
        })?;
        let (last_sync, last_error, blocked_login) = row.unwrap_or_default();
        let stale = last_sync
            .as_deref()
            .and_then(|t| t.parse::<Timestamp>().ok())
            .is_none_or(|t| Timestamp::now().duration_since(t).unsigned_abs() > STALE_AFTER);
        Ok(SyncStatus {
            connected: login.is_some(),
            blocked: login.is_none_or(|l| blocked_login == Some(l.hash())),
            last_sync,
            last_error,
            stale,
        })
    }

    /// Pulls WebUntis when the data is older than 30 minutes (`force`: now), at most once a minute.
    pub async fn sync(&self, user: UserId, force: bool) -> Result<SyncStatus> {
        let busy = self.state(user).busy.clone().lock_owned().await;
        let status = self.status(user)?;
        let last_attempt: Option<i64> = self.db.read(|c| {
            c.query_row("SELECT last_attempt FROM untis_sync WHERE user_id = ?1", [user], |r| r.get(0))
                .optional()
                .map(Option::flatten)
        })?;
        if status.blocked || (!force && !status.stale) || last_attempt.is_some_and(|t| now() - t < MIN_GAP) {
            return Ok(status);
        }

        // Runs to the end even when the request goes away, so the WebUntis session is always logged out.
        let this = self.clone();
        tokio::spawn(async move {
            let _busy = busy;
            this.pull(user).await
        })
        .await
        .map_err(|e| Error::Internal(std::io::Error::other(e)))?
    }

    async fn pull(&self, user: UserId) -> Result<SyncStatus> {
        self.update(user, "last_attempt = ?2", now())?;
        let Some(login) = self.login(user)? else { return self.status(user) };
        let pulled = match self.session(&login).await {
            Ok(mut s) => {
                let raw = pull::pull(&mut s, today(), utc_iso()).await;
                s.logout().await;
                raw
            }
            Err(e) => Err(e),
        };
        match pulled {
            Ok(raw) => {
                let fetched = raw["fetchedAt"].as_str().expect("set by pull").to_owned();
                self.db.write(|c| {
                    c.execute(
                        "UPDATE untis_sync SET raw = ?2, fetched_at = ?3, last_sync = ?3, last_error = NULL
                         WHERE user_id = ?1",
                        (user, raw.to_string(), fetched),
                    )
                })?;
            }
            Err(UntisError::Rejected(_)) => {
                self.update(user, "blocked_login = ?2", login.hash())?;
                self.update(user, "last_error = ?2", "WebUntis rejects the stored login")?;
            }
            Err(UntisError::Refused(_, message)) => {
                self.update(user, "blocked_login = ?2", login.hash())?;
                self.update(user, "last_error = ?2", format!("WebUntis refuses the stored login: {message}"))?;
            }
            Err(e) => self.update(user, "last_error = ?2", e.to_string())?,
        }
        self.status(user)
    }

    fn update(&self, user: UserId, set: &str, value: impl rusqlite::ToSql) -> Result<()> {
        self.db.write(|c| {
            c.execute("INSERT INTO untis_sync (user_id) VALUES (?1) ON CONFLICT DO NOTHING", [user])?;
            c.execute(&format!("UPDATE untis_sync SET {set} WHERE user_id = ?1"), (user, value))
        })?;
        Ok(())
    }

    /// The model of the user's last pull, None before the first one.
    pub async fn snapshot(&self, user: UserId) -> Result<Option<Arc<Snapshot>>> {
        let fetched: Option<String> = self.db.read(|c| {
            c.query_row("SELECT fetched_at FROM untis_sync WHERE user_id = ?1 AND raw IS NOT NULL", [user], |r| {
                r.get(0)
            })
            .optional()
        })?;
        let Some(fetched) = fetched else { return Ok(None) };
        if let Some(snap) = self.models.get(&user).filter(|s| s.fetched_at == fetched) {
            return Ok(Some(snap));
        }

        let raw: String =
            self.db.read(|c| c.query_row("SELECT raw FROM untis_sync WHERE user_id = ?1", [user], |r| r.get(0)))?;
        let snap =
            tokio::task::spawn_blocking(move || serde_json::from_str::<model::Raw>(&raw).map(|r| model::build(&r)))
                .await
                .map_err(|e| Error::Internal(std::io::Error::other(e)))?
                .map_err(|e| Error::Internal(std::io::Error::other(e)))?;
        let snap = Arc::new(snap);
        self.models.insert(user, snap.clone());
        Ok(Some(snap))
    }

    fn notes(&self, user: UserId) -> Result<HashMap<Date, Note>> {
        self.db.read(|c| {
            let mut rows =
                c.prepare_cached("SELECT date, reason, exported_at, asked_at FROM absence_notes WHERE user_id = ?1")?;
            let rows = rows.query_map([user], |r| {
                Ok((r.get::<_, String>(0)?, Note { reason: r.get(1)?, exported_at: r.get(2)?, asked_at: r.get(3)? }))
            })?;
            rows.filter_map(|row| row.map(|(d, n)| d.parse().ok().map(|d| (d, n))).transpose()).collect()
        })
    }

    pub fn day_views<'a>(&self, user: UserId, snap: &'a Snapshot) -> Result<Vec<DayView<'a>>> {
        let mut notes = self.notes(user)?;
        Ok(model::group_days(&snap.absences)
            .into_iter()
            .map(|(date, absences)| {
                let note = notes.remove(&date).unwrap_or_default();
                let excused = absences.iter().filter(|a| a.excused).count();
                DayView {
                    date,
                    status: match excused {
                        0 => DayStatus::Open,
                        n if n == absences.len() => DayStatus::Excused,
                        _ => DayStatus::Partial,
                    },
                    only_late: absences.iter().all(|a| a.late),
                    reason: note.reason,
                    exported_at: note.exported_at,
                    asked_at: note.asked_at,
                    absences,
                }
            })
            .collect())
    }

    /// Keeps up to 2000 characters.
    pub fn save_reason(&self, user: UserId, day: Date, reason: String) -> Result<()> {
        let reason = truncate(reason, 2000);
        self.db.write(|c| {
            c.execute(
                "INSERT INTO absence_notes (user_id, date, reason, updated_at) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT DO UPDATE SET reason = excluded.reason, updated_at = excluded.updated_at",
                (user, day.to_string(), &reason, now()),
            )
        })?;
        Ok(())
    }

    fn mark_exported(&self, user: UserId, days: &[Date]) -> Result<()> {
        let at = utc_iso();
        self.db.write(|c| {
            let mut mark = c.prepare_cached(
                "INSERT INTO absence_notes (user_id, date, updated_at, exported_at) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT DO UPDATE SET exported_at = excluded.exported_at",
            )?;
            for d in days {
                mark.execute((user, d.to_string(), now(), &at))?;
            }
            Ok(())
        })
    }

    pub fn groups(&self, user: UserId) -> Result<Vec<Group>> {
        self.db.read(|c| {
            let mut rows =
                c.prepare_cached("SELECT name, subjects FROM subject_groups WHERE user_id = ?1 ORDER BY id")?;
            let rows = rows.query_map([user], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
            rows.map(|row| {
                let (name, subjects) = row?;
                Ok(Group { name, subjects: serde_json::from_str(&subjects).unwrap_or_default() })
            })
            .collect()
        })
    }

    /// Creates or replaces a group; its subjects leave any other group, and groups left with one subject go.
    pub fn save_group(&self, user: UserId, group: Group) -> Result<()> {
        let mut groups: Vec<Group> = self
            .groups(user)?
            .into_iter()
            .filter(|g| g.name != group.name)
            .map(|mut g| {
                g.subjects.retain(|s| !group.subjects.contains(s));
                g
            })
            .filter(|g| g.subjects.len() >= 2)
            .collect();
        groups.push(group);
        self.db.write(|c| {
            let tx = c.unchecked_transaction()?;
            tx.execute("DELETE FROM subject_groups WHERE user_id = ?1", [user])?;
            for g in &groups {
                tx.execute(
                    "INSERT INTO subject_groups (user_id, name, subjects) VALUES (?1, ?2, ?3)",
                    (user, &g.name, serde_json::to_string(&g.subjects).expect("strings serialize")),
                )?;
            }
            tx.commit()
        })
    }

    pub fn delete_group(&self, user: UserId, name: &str) -> Result<()> {
        self.db.write(|c| c.execute("DELETE FROM subject_groups WHERE user_id = ?1 AND name = ?2", (user, name)))?;
        Ok(())
    }

    /// The total and the rows per subject (groups merged) in `range`.
    pub fn attendance(&self, user: UserId, snap: &Snapshot, range: &Range) -> Result<(Stats, Vec<Stats>)> {
        let stats = model::subject_stats(snap, range.start, range.end, vienna_now());
        let stats = model::group_stats(stats, &self.groups(user)?);
        Ok((model::total_stats(&stats), stats))
    }

    /// The letter for these days, which then count as exported. Errors are German: they reach the user.
    pub async fn letter(&self, user: UserId, dates: &[String]) -> Result<(Vec<u8>, String)> {
        let fail = |m: String| Error::bad(m).of(Service::Untis);
        let snap = self.snapshot(user).await?;
        let wanted: Vec<Date> = dates.iter().filter_map(|d| iso_date(d)).collect();
        let (Some(snap), false) = (snap, wanted.is_empty()) else { return Err(fail("Keine Tage ausgewählt".into())) };

        let mut days: Vec<DayView> =
            self.day_views(user, &snap)?.into_iter().filter(|d| wanted.contains(&d.date)).collect();
        if days.is_empty() {
            return Err(fail("Keine Abwesenheiten an diesen Tagen".into()));
        }
        days.sort_by_key(|d| d.date);
        let missing: Vec<String> =
            days.iter().filter(|d| d.reason.trim().is_empty()).map(|d| d.date.to_string()).collect();
        if !missing.is_empty() {
            return Err(fail(format!("Für jeden Tag braucht es einen Grund (fehlt: {})", missing.join(", "))));
        }

        let today = today();
        let place = self.login(user)?.map(|l| l.place).unwrap_or_default();
        let pdf = letter::render(&snap.name, &snap.klasse, &place, today, &days);
        self.mark_exported(user, &days.iter().map(|d| d.date).collect::<Vec<_>>())?;
        let name = format!("Entschuldigung_{}_{today}.pdf", snap.name.split_whitespace().collect::<Vec<_>>().join("_"));
        Ok((pdf, name))
    }
}

/// A `YYYY-MM-DD` date.
pub fn iso_date(s: &str) -> Option<Date> {
    static ISO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d{4}-\d{2}-\d{2}$").expect("static regex"));
    ISO.is_match(s).then(|| s.parse().ok()).flatten()
}

/// The current semester (default), `s1`, `s2`, `year`, or `from` to `to`.
pub fn pick_range(snap: &Snapshot, which: &str, from: Option<Date>, to: Option<Date>, today: Date) -> Range {
    let [s1, s2] = &snap.semesters;
    let current = if today >= s2.start { "s2" } else { "s1" };
    if let (Some(start), Some(end)) = (from, to) {
        return Range { key: "custom", start, end, label: format!("{start} bis {end}"), current };
    }
    let key = match which {
        "s1" | "s2" | "year" => which,
        _ => current,
    };
    let (key, start, end, label) = match key {
        "s1" => ("s1", s1.start, s1.end, s1.name),
        "s2" => ("s2", s2.start, s2.end, s2.name),
        _ => ("year", snap.schoolyear.start, snap.schoolyear.end, "Schuljahr"),
    };
    Range { key, start, end, label: label.into(), current }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn servers_parse_from_hosts_and_urls() {
        let url = parse_server("https://x.webuntis.com/WebUntis/?school=abc#/basic/login");
        assert_eq!(url, ("x.webuntis.com".into(), Some("abc".into())));
        assert_eq!(parse_server("Spengergasse.WebUntis.com"), ("spengergasse.webuntis.com".into(), None));
        let fragment = parse_server("x.webuntis.com/WebUntis/#/basic/login?school=a%20b");
        assert_eq!(fragment.1.as_deref(), Some("a b"));
    }

    #[test]
    fn only_webuntis_hosts_pass() {
        for ok in ["spengergasse.webuntis.com", "a-b.c.webuntis.com"] {
            assert!(HOST.is_match(ok), "{ok}");
        }
        for bad in ["webuntis.com", "evil.com", "x.webuntis.com.evil.com", "localhost", "-x.webuntis.com", "127.0.0.1"]
        {
            assert!(!HOST.is_match(bad), "{bad}");
        }
    }
}
