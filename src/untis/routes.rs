//! HTTP routes of the absence pages under /api/v1/untis/absences (AI-written); shapes in docs/API.md.

use axum::{
    Json, Router,
    extract::State,
    http::{HeaderValue, header},
    response::IntoResponse,
    routing::{delete, get, post, put},
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{LoginInput, iso_date, model::Group, pick_range, today};
use crate::{
    App,
    db::UserId,
    error::{Error, Result, truncate},
    extract::{Json as Payload, Path, Query},
    file,
};

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/v1/untis/absences", get(days))
        .route("/api/v1/untis/absences/sync", post(sync))
        .route("/api/v1/untis/absences/{day}/reason", put(set_reason))
        .route("/api/v1/untis/absences/letter", post(letter))
        .route("/api/v1/untis/absences/attendance", get(attendance))
        .route("/api/v1/untis/absences/groups", post(save_group))
        .route("/api/v1/untis/absences/groups/{name}", delete(delete_group))
        .route("/api/v1/untis/absences/login", get(login).post(set_login))
}

fn ok() -> Json<Value> {
    Json(json!({"ok": true}))
}

async fn days(State(app): State<App>, user: UserId) -> Result<Json<Value>> {
    let sync = app.untis.status(user)?;
    let Some(snap) = app.untis.snapshot(user).await? else {
        return Ok(Json(json!({"sync": sync, "name": "", "klasse": "", "days": []})));
    };
    let days = app.untis.day_views(user, &snap)?;
    Ok(Json(json!({"sync": sync, "name": snap.name, "klasse": snap.klasse, "days": days})))
}

#[derive(Deserialize)]
struct Force {
    #[serde(default)]
    force: bool,
}

async fn sync(State(app): State<App>, user: UserId, Query(q): Query<Force>) -> Result<impl IntoResponse> {
    Ok(Json(app.untis.sync(user, q.force).await?))
}

#[derive(Deserialize)]
struct Reason {
    #[serde(default)]
    reason: String,
}

async fn set_reason(
    State(app): State<App>,
    user: UserId,
    Path(day): Path<String>,
    Payload(body): Payload<Reason>,
) -> Result<Json<Value>> {
    let day = iso_date(&day).ok_or_else(|| Error::bad("Bad date"))?;
    app.untis.save_reason(user, day, &truncate(body.reason, 2000))?;
    Ok(ok())
}

#[derive(Deserialize)]
struct Dates {
    #[serde(default)]
    dates: Vec<String>,
}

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

#[derive(Deserialize)]
struct RangeQuery {
    #[serde(default)]
    range: String,
    #[serde(default)]
    from: String,
    #[serde(default)]
    to: String,
}

async fn attendance(State(app): State<App>, user: UserId, Query(q): Query<RangeQuery>) -> Result<Json<Value>> {
    let Some(snap) = app.untis.snapshot(user).await? else {
        return Ok(Json(json!({
            "range": null, "semesters": [], "total": null, "subjects": [], "groups": [], "allSubjects": [],
        })));
    };
    let range = pick_range(&snap, &q.range, iso_date(&q.from), iso_date(&q.to), today());
    let (total, subjects) = app.untis.attendance(user, &snap, &range)?;
    let mut all: Vec<&str> = snap.lessons.iter().map(|l| l.subject.as_str()).collect();
    all.sort_unstable();
    all.dedup();
    Ok(Json(json!({
        "range": range,
        "semesters": snap.semesters,
        "total": total,
        "subjects": subjects,
        "groups": app.untis.groups(user)?,
        "allSubjects": all,
    })))
}

async fn save_group(State(app): State<App>, user: UserId, Payload(group): Payload<Group>) -> Result<Json<Value>> {
    let name = truncate(group.name.trim().to_owned(), 40);
    let mut subjects: Vec<String> = vec![];
    for s in group.subjects {
        if !subjects.contains(&s) {
            subjects.push(s);
        }
    }
    if name.is_empty() || subjects.len() < 2 {
        return Err(Error::bad("A group needs a name and two subjects"));
    }
    app.untis.save_group(user, Group { name, subjects })?;
    Ok(ok())
}

async fn delete_group(State(app): State<App>, user: UserId, Path(name): Path<String>) -> Result<Json<Value>> {
    app.untis.delete_group(user, &name)?;
    Ok(ok())
}

async fn login(State(app): State<App>, user: UserId) -> Result<Json<Value>> {
    Ok(Json(app.untis.login_info(user)?))
}

async fn set_login(State(app): State<App>, user: UserId, Payload(input): Payload<LoginInput>) -> Result<Json<Value>> {
    app.untis.set_login(user, input).await?;
    Ok(ok())
}
