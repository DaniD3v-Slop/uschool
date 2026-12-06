//! One task list over Teams and Moodle assignments (AI-written). Each task opens in its own service's page.

use axum::{Json, extract::State};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{
    App,
    db::UserId,
    error::{Result, Service},
    list::Page,
    prefs::{Kind, Prefs},
};

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    /// `teams:{class}:{assignment}` or `moodle:{course}:{cmid}`.
    pub id: String,
    pub source: Service,
    /// The own name when one is set.
    pub title: String,
    /// The service's title.
    pub original: String,
    pub hidden: bool,
    pub course: CourseRef,
    pub due: Option<String>,
    /// After this nothing can be handed in any more.
    pub closes: Option<String>,
    pub state: TaskState,
    pub max_points: Option<f64>,
}

/// An assignment as the search reads it.
pub struct TaskText {
    /// As [`Task::id`].
    pub id: String,
    pub course: String,
    /// The service's name of the course.
    pub course_name: String,
    pub title: String,
    /// The instructions; none when the list leaves them out, so they're read one by one when `modified` changed.
    pub text: Option<String>,
    pub modified: Option<String>,
}

#[derive(Serialize, Deserialize, ToSchema)]
pub struct CourseRef {
    /// `teams:{class}` or `moodle:{course}`.
    pub id: String,
    /// The own name when one is set.
    pub name: String,
}

#[derive(Serialize, Deserialize, ToSchema, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum TaskState {
    Open,
    Submitted,
    Returned,
    Graded,
}

pub fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new().routes(routes!(tasks))
}

/// Teams and Moodle assignments by due date, undated last.
#[utoipa::path(get, path = "/api/v1/tasks", responses((status = 200, body = Page<Task>)))]
async fn tasks(State(app): State<App>, user: UserId) -> Result<Json<Page<Task>>> {
    Ok(Json(list(&app, user).await?))
}

/// Teams and Moodle assignments by due date, undated last; a failing service is named in `failed`.
pub async fn list(app: &App, user: UserId) -> Result<Page<Task>> {
    let prefs = Prefs::load(&app.db, user).await?;
    let teams = async { app.ms.get(user).await?.tasks().await };
    let (teams, moodle) = tokio::join!(teams, app.moodle.tasks(user, &prefs));

    let mut page = Page::merge([teams, moodle]);
    for t in &mut page.items {
        t.title = prefs.name(Kind::Task, &t.id, &t.original);
        t.hidden = prefs.hidden(Kind::Task, &t.id);
    }
    page.items.sort_by(|a, b| a.due.as_deref().unwrap_or("9999").cmp(b.due.as_deref().unwrap_or("9999")));
    Ok(page)
}
