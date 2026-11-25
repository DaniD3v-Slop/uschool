//! One task list over Teams and Moodle assignments (AI-written). Each task opens in its own service's page.

use axum::{Json, Router, extract::State, routing::get};
use serde::Serialize;

use crate::{
    App,
    db::UserId,
    error::{Result, Service},
    list::Page,
    prefs::Prefs,
};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    /// `teams:{class}:{assignment}` or `moodle:{course}:{cmid}`.
    pub id: String,
    pub source: Service,
    pub title: String,
    pub course: CourseRef,
    pub due: Option<String>,
    /// After this nothing can be handed in any more.
    pub closes: Option<String>,
    pub state: TaskState,
    pub max_points: Option<f64>,
}

#[derive(Serialize)]
pub struct CourseRef {
    /// `teams:{class}` or `moodle:{course}`.
    pub id: String,
    /// The own name when one is set.
    pub name: String,
}

#[derive(Serialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum TaskState {
    Open,
    Submitted,
    Returned,
    Graded,
}

pub fn routes() -> Router<App> {
    Router::new().route("/api/v1/tasks", get(tasks))
}

async fn tasks(State(app): State<App>, user: UserId) -> Result<Json<Page<Task>>> {
    let prefs = Prefs::load(&app.db, user)?;
    let teams = async { app.ms.get(user)?.tasks().await };
    let (teams, moodle) = tokio::join!(teams, app.moodle.tasks(user, &prefs));

    let mut page = Page::merge([teams, moodle]);
    page.items.sort_by(|a, b| a.due.as_deref().unwrap_or("9999").cmp(b.due.as_deref().unwrap_or("9999")));
    Ok(Json(page))
}
