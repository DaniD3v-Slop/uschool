//! The app user's logins at the school services, one API for all of them (AI-written).

use axum::{extract::State, http::StatusCode};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{
    App, books,
    db::UserId,
    error::{Error, Result, Service},
    extract::{Json, Path},
    microsoft::{Device, routes::Ms},
    moodle, untis,
};

pub fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new().routes(routes!(me)).routes(routes!(connect, disconnect)).routes(routes!(start_device))
}

#[derive(Serialize, ToSchema)]
pub struct Me {
    account: Account,
    connections: Connections,
}

/// Who is signed in, as the IdP names them; empty with `APP_AUTH=none`.
#[derive(Serialize, ToSchema)]
struct Account {
    name: String,
    email: String,
}

#[derive(Serialize, ToSchema)]
struct Connections {
    microsoft: MicrosoftConnection,
    untis: untis::LoginInfo,
    moodle: moodle::Status,
    digi4school: books::Status,
}

#[derive(Serialize, ToSchema)]
struct MicrosoftConnection {
    connected: bool,
    /// The last device login, also once it ended.
    device: Option<Device>,
}

/// The service's own login form.
#[derive(ToSchema)]
#[serde(untagged)]
pub enum LoginForm {
    Untis(untis::LoginInput),
    Moodle(moodle::LoginInput),
    Digi4school(books::LoginInput),
}

/// Every connection's state from the app's own records: it never waits on a school service.
#[utoipa::path(get, path = "/api/v1/me", responses((status = 200, body = Me)))]
async fn me(State(app): State<App>, user: UserId, Ms(ms): Ms) -> Result<axum::Json<Me>> {
    let r = app.db.conn().await?.query_one("SELECT name, email FROM users WHERE id = $1", &[&user]).await?;
    let account = Account { name: r.get(0), email: r.get(1) };
    Ok(axum::Json(Me {
        account,
        connections: Connections {
            microsoft: MicrosoftConnection { connected: ms.connected(), device: ms.device() },
            untis: app.untis.login_info(user).await?,
            moodle: app.moodle.status(user).await?,
            digi4school: app.books.status(user).await?,
        },
    }))
}

/// Stores a login once the service accepted it.
#[utoipa::path(
    put,
    path = "/api/v1/connections/{service}",
    params(("service" = inline(Service), Path)),
    request_body = LoginForm,
    responses((status = 204, description = "Stored"))
)]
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
#[utoipa::path(
    delete,
    path = "/api/v1/connections/{service}",
    params(("service" = inline(Service), Path)),
    responses((status = 204, description = "Forgotten"))
)]
async fn disconnect(State(app): State<App>, user: UserId, Path(service): Path<Service>) -> Result<StatusCode> {
    forget(&app, user, service).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Drops the login to `service` and what the cache holds from it.
pub async fn forget(app: &App, user: UserId, service: Service) -> Result<()> {
    match service {
        Service::Microsoft => app.ms.get(user).await?.logout().await,
        Service::Untis => app.untis.forget(user).await,
        Service::Moodle => app.moodle.forget(user).await,
        Service::Digi4school => app.books.forget(user).await,
    }
}

/// Starts a Microsoft device login; `/api/v1/me` shows how it goes.
#[utoipa::path(post, path = "/api/v1/connections/microsoft/device", responses((status = 200, body = Device)))]
async fn start_device(Ms(ms): Ms) -> Result<axum::Json<Device>> {
    Ok(axum::Json(ms.start_device_login().await?))
}
