//! One course list over Teams teams and Moodle courses in one own order (AI-written). Each course opens in its own
//! service's page.

use axum::{Json, Router, extract::State, routing::get};
use serde::Serialize;

use crate::{
    App,
    db::UserId,
    error::{Result, Service},
    list::Page,
    microsoft::teams::Team,
    prefs::{Kind, Prefs},
};

#[derive(Serialize)]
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

pub fn routes() -> Router<App> {
    Router::new().route("/api/v1/courses", get(courses))
}

/// Without an own order: Moodle's courses by last use, then the teams by name.
async fn courses(State(app): State<App>, user: UserId) -> Result<Json<Page<Course>>> {
    let prefs = Prefs::load(&app.db, user)?;
    let teams = async { Ok(app.ms.get(user)?.teams().await?.into_iter().map(Course::from).collect()) };
    let (moodle, teams) = tokio::join!(app.moodle.courses(user, &prefs), teams);

    let mut page = Page::merge([moodle, teams]);
    prefs.sort(Kind::Course, &mut page.items, |c| c.id.clone());
    Ok(Json(page))
}
