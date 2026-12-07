//! What the website remembers per user (table `settings`, AI-written): small JSON values only it reads.

use std::{collections::HashMap, sync::LazyLock};

use axum::{extract::State, http::StatusCode};
use regex::Regex;
use serde_json::Value;
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{
    App,
    db::UserId,
    error::{Error, Result},
    extract::{Json, Path},
};

/// Per user; one per book's last page leaves room for far more books than a school has.
const MAX_KEYS: i64 = 2000;
const MAX_VALUE: usize = 4096;

static KEY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z][a-z0-9:._-]{0,99}$").expect("static regex"));

pub fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new().routes(routes!(settings)).routes(routes!(set))
}

/// All of the user's settings by key.
#[utoipa::path(get, path = "/api/v1/settings", responses((status = 200, body = HashMap<String, Value>)))]
async fn settings(State(app): State<App>, user: UserId) -> Result<axum::Json<HashMap<String, Value>>> {
    let sql = "SELECT key, value::text FROM settings WHERE user_id = $1";
    let rows = app.db.conn().await?.query(sql, &[&user]).await?;
    Ok(axum::Json(rows.iter().map(|r| (r.get(0), serde_json::from_str(r.get(1)).unwrap_or(Value::Null))).collect()))
}

/// Sets a setting; null removes it.
#[utoipa::path(
    put,
    path = "/api/v1/settings/{key}",
    params(("key" = String, Path)),
    request_body = Value,
    responses((status = 204, description = "Saved"))
)]
async fn set(
    State(app): State<App>,
    user: UserId,
    Path(key): Path<String>,
    Json(value): Json<Value>,
) -> Result<StatusCode> {
    if !KEY.is_match(&key) {
        return Err(Error::bad("Bad setting name"));
    }
    let c = app.db.conn().await?;
    if value.is_null() {
        c.execute("DELETE FROM settings WHERE user_id = $1 AND key = $2", &[&user, &key]).await?;
        return Ok(StatusCode::NO_CONTENT);
    }

    let value = value.to_string();
    if value.len() > MAX_VALUE {
        return Err(Error::bad(format!("A setting takes at most {MAX_VALUE} bytes")));
    }
    let sql = "INSERT INTO settings (user_id, key, value)
               SELECT $1, $2, $3::text::jsonb
               WHERE (SELECT count(*) FROM settings WHERE user_id = $1 AND key <> $2) < $4
               ON CONFLICT (user_id, key) DO UPDATE SET value = excluded.value";
    if c.execute(sql, &[&user, &key, &value, &MAX_KEYS]).await? == 0 {
        return Err(Error::bad(format!("More than {MAX_KEYS} settings")));
    }
    Ok(StatusCode::NO_CONTENT)
}
