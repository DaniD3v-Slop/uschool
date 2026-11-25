//! The app user's logins at the school services, one API for all of them (AI-written).

use axum::{Router, extract::State, http::StatusCode, routing::get};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::{
    App,
    db::UserId,
    error::{Error, Result, Service},
    extract::{Json, Path},
    microsoft::routes::Ms,
};

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/v1/me", get(me))
        .route("/api/v1/connections/{service}", axum::routing::put(connect).delete(disconnect))
        .route("/api/v1/connections/microsoft/device", get(device).post(start_device))
}

/// Every connection's state from the app's own records: it never waits on a school service.
async fn me(State(app): State<App>, user: UserId, Ms(ms): Ms) -> Result<axum::Json<Value>> {
    Ok(axum::Json(json!({"connections": {
        "microsoft": {"connected": ms.connected(), "device": ms.device()},
        "untis": app.untis.login_info(user)?,
        "moodle": app.moodle.status(user)?,
        "digi4school": app.books.status(user)?,
    }})))
}

/// Stores a login once the service accepted it; the body is the service's own login form.
async fn connect(
    State(app): State<App>,
    user: UserId,
    Path(service): Path<Service>,
    Json(body): Json<Value>,
) -> Result<StatusCode> {
    match service {
        Service::Microsoft => return Err(Error::bad("Microsoft connects through a device login")),
        Service::Untis => app.untis.set_login(user, input(body)?).await?,
        Service::Moodle => app.moodle.set_login(user, input(body)?).await?,
        Service::Digi4school => app.books.set_login(user, input(body)?).await?,
    }
    Ok(StatusCode::NO_CONTENT)
}

fn input<T: DeserializeOwned>(body: Value) -> Result<T> {
    serde_json::from_value(body).map_err(|e| Error::bad(e.to_string()))
}

/// Forgets the stored login; what was already fetched with it stays.
async fn disconnect(State(app): State<App>, user: UserId, Path(service): Path<Service>) -> Result<StatusCode> {
    match service {
        Service::Microsoft => app.ms.get(user)?.logout()?,
        Service::Untis => app.untis.forget(user).await?,
        Service::Moodle => app.moodle.forget(user).await?,
        Service::Digi4school => app.books.forget(user).await?,
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn device(Ms(ms): Ms) -> axum::Json<Value> {
    axum::Json(ms.device().map_or_else(|| json!({"state": "none"}), |d| json!(d)))
}

async fn start_device(Ms(ms): Ms) -> Result<axum::Json<crate::microsoft::Device>> {
    Ok(axum::Json(ms.start_device_login().await?))
}
