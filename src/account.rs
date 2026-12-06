//! The app account (AI-written): the user's sessions on their devices, and deleting the account with all its data.

use axum::{extract::State, http::StatusCode, response::IntoResponse};
use axum_extra::extract::CookieJar;
use serde::Serialize;
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{
    App,
    auth::{IDLE, Session},
    connections,
    db::{UserId, now},
    error::{Error, Result, Service},
    extract::Path,
    search,
};

pub fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new().routes(routes!(sessions, end_others)).routes(routes!(end)).routes(routes!(delete_account))
}

/// A signed-in browser.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfo {
    id: i64,
    /// Browser and system, such as "Firefox on Linux".
    device: String,
    created_at: i64,
    used_at: i64,
    /// The session of this request.
    current: bool,
}

/// The user's sessions, last used first; empty with `APP_AUTH=none`.
#[utoipa::path(get, path = "/api/v1/sessions", responses((status = 200, body = Vec<SessionInfo>)))]
async fn sessions(State(app): State<App>, session: Session) -> Result<axum::Json<Vec<SessionInfo>>> {
    let at = now();
    let sql = "SELECT id, device, created_at, used_at FROM sessions
               WHERE user_id = $1 AND expires_at > $2 AND used_at > $3 ORDER BY used_at DESC, id DESC";
    let rows = app.db.conn().await?.query(sql, &[&session.user, &at, &(at - IDLE.as_secs() as i64)]).await?;
    let list = rows.iter().map(|r| {
        let id = r.get(0);
        SessionInfo { id, device: r.get(1), created_at: r.get(2), used_at: r.get(3), current: session.id == Some(id) }
    });
    Ok(axum::Json(list.collect()))
}

/// Signs every other session of the user out.
#[utoipa::path(delete, path = "/api/v1/sessions", responses((status = 204, description = "Signed out")))]
async fn end_others(State(app): State<App>, session: Session) -> Result<StatusCode> {
    let sql = "DELETE FROM sessions WHERE user_id = $1 AND id IS DISTINCT FROM $2";
    app.db.conn().await?.execute(sql, &[&session.user, &session.id]).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Signs one session out.
#[utoipa::path(
    delete,
    path = "/api/v1/sessions/{id}",
    params(("id" = i64, Path)),
    responses((status = 204, description = "Signed out"))
)]
async fn end(State(app): State<App>, user: UserId, Path(id): Path<i64>) -> Result<StatusCode> {
    app.db.conn().await?.execute("DELETE FROM sessions WHERE id = $1 AND user_id = $2", &[&id, &user]).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Deletes the account: the stored logins, prefs, absences, books, uploads, MCP grants and sessions. The school
/// accounts themselves stay. The next login with the same identity starts a new, empty account.
#[utoipa::path(delete, path = "/api/v1/me", responses((status = 204, description = "Deleted")))]
async fn delete_account(State(app): State<App>, jar: CookieJar, user: UserId) -> Result<impl IntoResponse> {
    if app.auth.local().is_some() {
        return Err(Error::bad("The local user of APP_AUTH=none can't be deleted"));
    }

    // Dropping the user ends its sessions and grants first, so no new request comes in. A placeholder keeps the id
    // taken, so nothing still cached under it can reach a later user. Requests already running may still write under
    // it while the services forget their copies, so the rows go a second time.
    let purge = async || -> Result<()> {
        let mut c = app.db.conn().await?;
        let tx = c.transaction().await?;
        tx.execute("DELETE FROM users WHERE id = $1", &[&user]).await?;
        tx.execute(
            "INSERT INTO users (id, issuer, subject, created_at) VALUES ($1, 'deleted', $2, $3)",
            &[&user, &user.0.to_string(), &now()],
        )
        .await?;
        Ok(tx.commit().await?)
    };
    purge().await?;
    for service in [Service::Microsoft, Service::Untis, Service::Moodle, Service::Digi4school] {
        connections::forget(&app, user, service).await?;
    }
    purge().await?;
    for dir in ["uploads", "books"] {
        match tokio::fs::remove_dir_all(app.config.data_dir.join(dir).join(user.0.to_string())).await {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
    }
    search::drop_gone(&app.db).await?;
    Ok((StatusCode::NO_CONTENT, app.auth.sign_out(jar)))
}
