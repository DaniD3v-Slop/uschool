//! One course list over Teams teams and Moodle courses in one own order (AI-written). Each course opens in its own
//! service's page.

use axum::{Json, extract::State};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{
    App,
    db::UserId,
    error::{Result, Service},
    list::Page,
    microsoft::teams::Team,
    prefs::{Kind, Prefs},
};

#[derive(Serialize, Deserialize, ToSchema)]
pub struct Course {
    /// `teams:{team}` or `moodle:{course}`; also its id in the prefs.
    pub id: String,
    pub source: Service,
    /// The own name, else the service's.
    pub name: String,
    pub original: String,
    pub hidden: bool,
    /// Moodle: the short name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub short: Option<String>,
    /// Moodle: the course total once graded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grade: Option<String>,
    /// Teams: the channels in the own order.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channels: Option<Vec<Team>>,
}

impl From<Team> for Course {
    fn from(t: Team) -> Self {
        Self {
            id: format!("teams:{}", t.id),
            source: Service::Microsoft,
            name: t.name,
            original: t.original,
            hidden: t.hidden,
            short: None,
            grade: None,
            channels: Some(t.channels.unwrap_or_default()),
        }
    }
}

pub fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new().routes(routes!(courses))
}

/// Teams and Moodle courses in the own order; without one Moodle's by last use, then the teams by name.
#[utoipa::path(get, path = "/api/v1/courses", responses((status = 200, body = Page<Course>)))]
async fn courses(State(app): State<App>, user: UserId) -> Result<Json<Page<Course>>> {
    Ok(Json(list(&app, user).await?))
}

/// Teams and Moodle courses in the own order; a failing service is named in `failed`.
pub async fn list(app: &App, user: UserId) -> Result<Page<Course>> {
    let prefs = Prefs::load(&app.db, user).await?;
    let teams = async { Ok(app.ms.get(user).await?.teams().await?.into_iter().map(Course::from).collect()) };
    let (moodle, teams) = tokio::join!(app.moodle.courses(user, &prefs), teams);

    let mut page = Page::merge([moodle, teams]);
    prefs.sort(Kind::Course, &mut page.items, |c| c.id.clone());
    Ok(page)
}
