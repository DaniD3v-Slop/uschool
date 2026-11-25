//! One task list over Teams and Moodle assignments (AI-written). Each task opens in its own service's page.

use axum::{Json, Router, extract::State, routing::get};
use serde::Serialize;
use serde_json::Value;

use crate::{
    App,
    db::UserId,
    error::{Code, Result, Service},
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

/// A list from several services: what one of them answered still shows when another fails.
#[derive(Serialize)]
pub struct Page<T> {
    pub items: Vec<T>,
    /// The errors of the services that failed, in the shape of an error response.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub failed: Vec<Value>,
}

pub fn routes() -> Router<App> {
    Router::new().route("/api/v1/tasks", get(tasks))
}

/// Services the user hasn't connected are left out.
async fn tasks(State(app): State<App>, user: UserId) -> Result<Json<Page<Task>>> {
    let prefs = Prefs::load(&app.db, user)?;
    let teams = async { app.ms.get(user)?.tasks().await };
    let (teams, moodle) = tokio::join!(teams, app.moodle.tasks(user, &prefs));

    let mut page = Page { items: vec![], failed: vec![] };
    for result in [teams, moodle] {
        match result {
            Ok(tasks) => page.items.extend(tasks),
            Err(e) if e.is(Code::NotConnected) => {}
            Err(e) => page.failed.push(e.reply().1),
        }
    }
    page.items.sort_by(|a, b| a.due.as_deref().unwrap_or("9999").cmp(b.due.as_deref().unwrap_or("9999")));
    Ok(Json(page))
}
