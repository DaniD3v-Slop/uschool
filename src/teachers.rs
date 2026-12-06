//! The teachers of the user's school (AI-written): WebUntis codes with the full name WebUntis shows, and the school
//! account with exactly that name. The directory is asked once a month and the result stored.

use std::collections::HashMap;

use axum::{Json, extract::State};
use serde::Serialize;
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{App, db::UserId, error::Result};

#[derive(Serialize, ToSchema)]
#[schema(as = teachers::Teacher)]
pub struct Teacher {
    /// The WebUntis code.
    pub code: String,
    /// Forename and surname where WebUntis gives them, else what it shows instead.
    pub name: String,
    /// The school account's user id, as in `/api/v1/microsoft/people`.
    pub person: Option<String>,
    pub address: Option<String>,
}

pub fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new().routes(routes!(list))
}

/// The school's teachers, each with the school account of exactly the same name.
#[utoipa::path(get, path = "/api/v1/teachers", responses((status = 200, body = Vec<Teacher>)))]
async fn list(State(app): State<App>, user: UserId) -> Result<Json<Vec<Teacher>>> {
    let sql = "SELECT EXISTS (SELECT 1 FROM teachers WHERE user_id = $1 AND checked > now() - interval '30 days')";
    let fresh: bool = app.db.conn().await?.query_one(sql, &[&user]).await?.get(0);
    if !fresh {
        return Ok(Json(refresh(&app, user).await?));
    }

    let sql = "SELECT code, name, person, address FROM teachers WHERE user_id = $1 ORDER BY code";
    let rows = app.db.conn().await?.query(sql, &[&user]).await?;
    Ok(Json(
        rows.iter().map(|r| Teacher { code: r.get(0), name: r.get(1), person: r.get(2), address: r.get(3) }).collect(),
    ))
}

/// Matches the WebUntis teachers against the directory and stores them; without a Microsoft account nothing is
/// stored, so the match runs once one is connected.
async fn refresh(app: &App, user: UserId) -> Result<Vec<Teacher>> {
    let elements = app.untis.elements(user).await?;
    let names: Vec<String> = elements.teachers.iter().map(|t| t.long.clone()).collect();
    let Ok(ms) = app.ms.get(user).await else {
        let teachers = elements.teachers.iter().map(|t| Teacher {
            code: t.name.clone(),
            name: t.long.clone(),
            person: None,
            address: None,
        });
        return Ok(teachers.collect());
    };
    // a name two teachers share says nothing about which of them an account is
    let mut seen = HashMap::<String, usize>::new();
    for n in &names {
        *seen.entry(n.to_lowercase()).or_default() += 1;
    }
    let unique: Vec<String> = names.iter().filter(|n| seen[&n.to_lowercase()] == 1).cloned().collect();
    let mut found = unique.iter().cloned().zip(ms.named(&unique).await?).collect::<HashMap<_, _>>();
    let matched: Vec<_> = names.iter().map(|n| found.remove(n).flatten()).collect();

    let teachers: Vec<Teacher> = elements
        .teachers
        .iter()
        .zip(matched)
        .map(|(t, m)| Teacher {
            code: t.name.clone(),
            name: t.long.clone(),
            person: m.as_ref().map(|m| m.id.clone()),
            address: m.map(|m| m.address),
        })
        .collect();

    let codes: Vec<&str> = teachers.iter().map(|t| t.code.as_str()).collect();
    let names: Vec<&str> = teachers.iter().map(|t| t.name.as_str()).collect();
    let persons: Vec<Option<&str>> = teachers.iter().map(|t| t.person.as_deref()).collect();
    let addresses: Vec<Option<&str>> = teachers.iter().map(|t| t.address.as_deref()).collect();
    let mut c = app.db.conn().await?;
    let tx = c.transaction().await?;
    tx.execute("DELETE FROM teachers WHERE user_id = $1", &[&user]).await?;
    tx.execute(
        "INSERT INTO teachers (user_id, code, name, person, address)
         SELECT $1, * FROM unnest($2::text[], $3::text[], $4::text[], $5::text[])
         ON CONFLICT DO NOTHING",
        &[&user, &codes, &names, &persons, &addresses],
    )
    .await?;
    tx.commit().await?;
    Ok(teachers)
}
