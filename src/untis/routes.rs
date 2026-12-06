//! HTTP routes of the absence pages under /api/v1/untis/absences, the agenda and the school search (AI-written);
//! shapes in docs/API.md.

use std::sync::Arc;

use axum::{
    Json,
    extract::State,
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::{router::OpenApiRouter, routes};

use super::{
    DayView, Range, Schools, SyncStatus,
    agenda::Agenda,
    iso_date,
    model::{Group, Semester, Stats},
    pick_range, today,
    week::{Elements, Kind, Week},
};
use crate::{
    App,
    db::UserId,
    error::{Error, Result},
    extract::{Json as Payload, Path, Query},
    file,
};

pub fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(days))
        .routes(routes!(agenda))
        .routes(routes!(elements))
        .routes(routes!(week))
        .routes(routes!(sync))
        .routes(routes!(set_reason))
        .routes(routes!(letter))
        .routes(routes!(attendance))
        .routes(routes!(schools))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct Search {
    /// Part of the school's name or place, at least 3 letters.
    q: String,
}

/// Finds a school for the WebUntis login.
#[utoipa::path(get, path = "/api/v1/untis/schools", params(Search), responses((status = 200, body = Schools)))]
async fn schools(State(app): State<App>, _: UserId, Query(s): Query<Search>) -> Result<Json<Arc<Schools>>> {
    Ok(Json(app.untis.search_schools(&s.q).await?))
}

#[derive(Serialize, ToSchema)]
#[schema(as = untis::Absences)]
struct Absences<'a> {
    sync: SyncStatus,
    name: &'a str,
    klasse: &'a str,
    /// Newest first.
    days: Vec<DayView<'a>>,
}

/// The absences from the last sync, by day.
#[utoipa::path(get, path = "/api/v1/untis/absences", responses((status = 200, body = Absences)))]
async fn days(State(app): State<App>, user: UserId) -> Result<Response> {
    let sync = app.untis.status(user).await?;
    let Some(snap) = app.untis.snapshot(user).await? else {
        return Ok(Json(Absences { sync, name: "", klasse: "", days: vec![] }).into_response());
    };
    let days = app.untis.day_views(user, &snap).await?;
    Ok(Json(Absences { sync, name: &snap.name, klasse: &snap.klasse, days }).into_response())
}

#[derive(Serialize, ToSchema)]
#[schema(as = untis::AgendaView)]
struct AgendaView<'a> {
    sync: SyncStatus,
    agenda: &'a Agenda,
}

/// This and next week of lessons, homework and exams from the last sync.
#[utoipa::path(get, path = "/api/v1/untis/agenda", responses((status = 200, body = AgendaView)))]
async fn agenda(State(app): State<App>, user: UserId) -> Result<Response> {
    let sync = app.untis.status(user).await?;
    let snap = app.untis.snapshot(user).await?;
    let empty = Agenda::default();
    let agenda = snap.as_ref().map_or(&empty, |s| &s.agenda);
    Ok(Json(AgendaView { sync, agenda }).into_response())
}

/// The classes, teachers and rooms whose timetables the user may open, live from WebUntis (kept a day).
#[utoipa::path(get, path = "/api/v1/untis/elements", responses((status = 200, body = Elements)))]
async fn elements(State(app): State<App>, user: UserId) -> Result<Json<Arc<Elements>>> {
    Ok(Json(app.untis.elements(user).await?))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct WeekQuery {
    #[param(inline)]
    kind: Kind,
    /// The class, teacher or room id from `/api/v1/untis/elements`; not needed for `me`.
    #[serde(default)]
    id: i64,
    /// Any day of the week, YYYY-MM-DD; this week when left out.
    date: Option<String>,
}

/// One week of a timetable, live from WebUntis (kept 15 minutes).
#[utoipa::path(get, path = "/api/v1/untis/week", params(WeekQuery), responses((status = 200, body = Week)))]
async fn week(State(app): State<App>, user: UserId, Query(q): Query<WeekQuery>) -> Result<Json<Arc<Week>>> {
    let date = match q.date.as_deref() {
        Some(d) => iso_date(d).ok_or_else(|| Error::bad("A date as YYYY-MM-DD"))?,
        None => today(),
    };
    if (date - today()).get_days().abs() > 400 || (q.kind != Kind::Me && q.id <= 0) {
        return Err(Error::bad_id());
    }
    Ok(Json(app.untis.week(user, q.kind, q.id, date).await?))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct Force {
    /// Sync even when the last one is recent.
    #[serde(default)]
    force: bool,
}

/// Reads the absences from WebUntis again.
#[utoipa::path(post, path = "/api/v1/untis/absences/sync", params(Force), responses((status = 200, body = SyncStatus)))]
async fn sync(State(app): State<App>, user: UserId, Query(q): Query<Force>) -> Result<Json<SyncStatus>> {
    Ok(Json(app.untis.sync(user, q.force).await?))
}

#[derive(Deserialize, ToSchema)]
#[schema(as = untis::Reason)]
struct Reason {
    #[serde(default)]
    reason: String,
}

/// Stores the own reason for a day, which goes into the letter.
#[utoipa::path(
    put,
    path = "/api/v1/untis/absences/{day}/reason",
    params(("day" = String, Path, format = Date)),
    request_body = Reason,
    responses((status = 204, description = "Saved"))
)]
async fn set_reason(
    State(app): State<App>,
    user: UserId,
    Path(day): Path<String>,
    Payload(body): Payload<Reason>,
) -> Result<StatusCode> {
    let day = iso_date(&day).ok_or_else(|| Error::bad("Bad date"))?;
    app.untis.save_reason(user, day, body.reason).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, ToSchema)]
#[schema(as = untis::Dates)]
struct Dates {
    /// ISO dates of days with absences.
    #[serde(default)]
    dates: Vec<String>,
}

/// The excuse letter for the given days, and marks them exported.
#[utoipa::path(
    post,
    path = "/api/v1/untis/absences/letter",
    request_body = Dates,
    responses((status = 200, description = "The letter", content_type = "application/pdf"))
)]
async fn letter(State(app): State<App>, user: UserId, Payload(body): Payload<Dates>) -> Result<impl IntoResponse> {
    let (pdf, name) = app.untis.letter(user, &body.dates).await?;
    Ok((
        [
            (header::CONTENT_TYPE, HeaderValue::from_static("application/pdf")),
            (header::CONTENT_DISPOSITION, file::disposition(false, &name)),
            (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
        ],
        pdf,
    ))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct RangeQuery {
    /// A semester's or the school year's key, or `custom` with `from` and `to`; empty picks the current one.
    #[serde(default)]
    range: String,
    #[serde(default)]
    from: String,
    #[serde(default)]
    to: String,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = untis::Attendance)]
struct Attendance<'a> {
    range: Option<Range>,
    semesters: &'a [Semester],
    total: Option<Stats>,
    /// Grouped subjects are merged into one row.
    subjects: Vec<Stats>,
    groups: Vec<Group>,
    all_subjects: Vec<&'a str>,
}

/// Attendance per subject in a range, counted in units.
#[utoipa::path(
    get,
    path = "/api/v1/untis/absences/attendance",
    params(RangeQuery),
    responses((status = 200, body = Attendance))
)]
async fn attendance(State(app): State<App>, user: UserId, Query(q): Query<RangeQuery>) -> Result<Response> {
    let Some(snap) = app.untis.snapshot(user).await? else {
        let none = Attendance {
            range: None,
            semesters: &[],
            total: None,
            subjects: vec![],
            groups: vec![],
            all_subjects: vec![],
        };
        return Ok(Json(none).into_response());
    };
    let range = pick_range(&snap, &q.range, iso_date(&q.from), iso_date(&q.to), today());
    let (total, subjects) = app.untis.attendance(user, &snap, &range).await?;
    let mut all: Vec<&str> = snap.lessons.iter().map(|l| l.subject.as_str()).collect();
    all.sort_unstable();
    all.dedup();
    let groups = app.untis.groups(user).await?;
    Ok(Json(Attendance {
        range: Some(range),
        semesters: &snap.semesters,
        total: Some(total),
        subjects,
        groups,
        all_subjects: all,
    })
    .into_response())
}
