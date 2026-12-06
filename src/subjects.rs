//! The user's subjects (AI-written): one name and color over WebUntis subject codes, Moodle courses, Teams classes
//! and books. A code, course or book is in one subject at most; saving a subject takes its parts out of the others.
//! The absence page merges the codes of one subject into one row.

use axum::{Json, extract::State, http::StatusCode};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{
    App,
    db::{Db, UserId},
    error::{Error, Result},
    extract::{Json as Payload, Path},
};

const MAX_SUBJECTS: i64 = 200;
const MAX_PARTS: usize = 50;

#[derive(Serialize, ToSchema)]
#[schema(as = subjects::Subject)]
pub struct Subject {
    pub id: i64,
    pub name: String,
    /// An OKLCH hue in degrees; null when the website picks one from the name.
    pub hue: Option<i16>,
    /// WebUntis subject codes such as `POS1`.
    pub untis: Vec<String>,
    /// `moodle:{course}` and `teams:{team}` ids as in `/api/v1/courses`.
    pub courses: Vec<String>,
    /// Book ids as in `/api/v1/books`.
    pub books: Vec<String>,
    /// Out of the list, menus and colors; its parts stay taken.
    pub hidden: bool,
}

#[derive(Deserialize, ToSchema)]
#[schema(as = subjects::SubjectInput)]
pub struct SubjectInput {
    name: String,
    hue: Option<i16>,
    #[serde(default)]
    untis: Vec<String>,
    #[serde(default)]
    courses: Vec<String>,
    #[serde(default)]
    books: Vec<String>,
    #[serde(default)]
    hidden: bool,
}

#[derive(Serialize, ToSchema)]
#[schema(as = subjects::Code)]
pub struct Code {
    pub code: String,
    /// WebUntis' long name, else the code.
    pub name: String,
}

#[derive(Serialize, ToSchema)]
#[schema(as = subjects::Subjects)]
pub struct Subjects {
    /// In the own order.
    subjects: Vec<Subject>,
    /// Every WebUntis subject of this school year's timetable, by code.
    untis: Vec<Code>,
}

#[derive(Deserialize, ToSchema)]
#[schema(as = subjects::Order)]
pub struct Order {
    order: Vec<i64>,
}

pub fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new().routes(routes!(list, create, set_order)).routes(routes!(update, delete))
}

pub async fn load(db: &Db, user: UserId) -> Result<Vec<Subject>> {
    let sql =
        "SELECT id, name, hue, untis, courses, books, hidden FROM subjects WHERE user_id = $1 ORDER BY position, id";
    let rows = db.conn().await?.query(sql, &[&user]).await?;
    Ok(rows
        .iter()
        .map(|r| Subject {
            id: r.get(0),
            name: r.get(1),
            hue: r.get(2),
            untis: r.get(3),
            courses: r.get(4),
            books: r.get(5),
            hidden: r.get(6),
        })
        .collect())
}

/// The subjects and the WebUntis codes to link.
#[utoipa::path(get, path = "/api/v1/subjects", responses((status = 200, body = Subjects)))]
async fn list(State(app): State<App>, user: UserId) -> Result<Json<Subjects>> {
    let subjects = load(&app.db, user).await?;
    let untis = app.untis.snapshot(user).await?.map(|s| s.subjects()).unwrap_or_default();
    let untis = untis.into_iter().map(|(code, name)| Code { code, name }).collect();
    Ok(Json(Subjects { subjects, untis }))
}

fn clean(input: SubjectInput) -> Result<SubjectInput> {
    let name = input.name.trim().to_owned();
    if name.is_empty() || name.chars().count() > 80 {
        return Err(Error::bad("A name of 1 to 80 letters"));
    }
    if input.hue.is_some_and(|h| !(0..360).contains(&h)) {
        return Err(Error::bad("A hue from 0 to 359"));
    }
    let parts = [&input.untis, &input.courses, &input.books];
    if parts.iter().any(|p| p.len() > MAX_PARTS || p.iter().any(|i| i.is_empty() || i.len() > 200)) {
        return Err(Error::bad_id());
    }
    Ok(SubjectInput { name, ..input })
}

/// Takes the subject's parts out of the user's other subjects.
async fn release(tx: &deadpool_postgres::Transaction<'_>, user: UserId, id: i64, s: &SubjectInput) -> Result<()> {
    tx.execute(
        "UPDATE subjects SET untis = ARRAY(SELECT x FROM unnest(untis) x WHERE x <> ALL($3)),
                             courses = ARRAY(SELECT x FROM unnest(courses) x WHERE x <> ALL($4)),
                             books = ARRAY(SELECT x FROM unnest(books) x WHERE x <> ALL($5))
         WHERE user_id = $1 AND id <> $2",
        &[&user, &id, &s.untis, &s.courses, &s.books],
    )
    .await?;
    Ok(())
}

/// Adds a subject at the end.
#[utoipa::path(post, path = "/api/v1/subjects", request_body = SubjectInput, responses((status = 201, body = i64)))]
async fn create(
    State(app): State<App>,
    user: UserId,
    Payload(input): Payload<SubjectInput>,
) -> Result<(StatusCode, Json<i64>)> {
    let s = clean(input)?;
    let mut c = app.db.conn().await?;
    let tx = c.transaction().await?;
    let count: i64 = tx.query_one("SELECT count(*) FROM subjects WHERE user_id = $1", &[&user]).await?.get(0);
    if count >= MAX_SUBJECTS {
        return Err(Error::bad(format!("At most {MAX_SUBJECTS} subjects")));
    }
    let id: i64 = tx
        .query_one(
            "INSERT INTO subjects (user_id, name, hue, untis, courses, books, hidden, position)
             VALUES ($1, $2, $3, $4, $5, $6, $7, (SELECT coalesce(max(position), 0) + 1 FROM subjects WHERE user_id = $1))
             RETURNING id",
            &[&user, &s.name, &s.hue, &s.untis, &s.courses, &s.books, &s.hidden],
        )
        .await?
        .get(0);
    release(&tx, user, id, &s).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(id)))
}

/// Replaces a subject's name, color and parts.
#[utoipa::path(
    put,
    path = "/api/v1/subjects/{id}",
    params(("id" = i64, Path)),
    request_body = SubjectInput,
    responses((status = 204, description = "Saved"))
)]
async fn update(
    State(app): State<App>,
    user: UserId,
    Path(id): Path<i64>,
    Payload(input): Payload<SubjectInput>,
) -> Result<StatusCode> {
    let s = clean(input)?;
    let mut c = app.db.conn().await?;
    let tx = c.transaction().await?;
    let changed = tx
        .execute(
            "UPDATE subjects SET name = $3, hue = $4, untis = $5, courses = $6, books = $7, hidden = $8
             WHERE user_id = $1 AND id = $2",
            &[&user, &id, &s.name, &s.hue, &s.untis, &s.courses, &s.books, &s.hidden],
        )
        .await?;
    if changed == 0 {
        return Err(Error::not_found("No such subject"));
    }
    release(&tx, user, id, &s).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Deletes a subject; its courses and books stay as they are.
#[utoipa::path(
    delete,
    path = "/api/v1/subjects/{id}",
    params(("id" = i64, Path)),
    responses((status = 204, description = "Deleted"))
)]
async fn delete(State(app): State<App>, user: UserId, Path(id): Path<i64>) -> Result<StatusCode> {
    let sql = "DELETE FROM subjects WHERE user_id = $1 AND id = $2";
    app.db.conn().await?.execute(sql, &[&user, &id]).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The given subjects get positions in the given order.
#[utoipa::path(put, path = "/api/v1/subjects", request_body = Order, responses((status = 204, description = "Saved")))]
async fn set_order(
    State(app): State<App>,
    user: UserId,
    Payload(Order { order }): Payload<Order>,
) -> Result<StatusCode> {
    if order.len() > MAX_SUBJECTS as usize {
        return Err(Error::bad_id());
    }
    let sql = "UPDATE subjects SET position = array_position($2, id) WHERE user_id = $1 AND id = ANY($2)";
    app.db.conn().await?.execute(sql, &[&user, &order]).await?;
    Ok(StatusCode::NO_CONTENT)
}
