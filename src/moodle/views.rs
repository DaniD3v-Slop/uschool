//! What the Moodle tab reads, built from web service answers. Written by an AI; docs/API.md has the shapes.

use std::{cmp::Reverse, collections::HashMap, sync::LazyLock};

use futures_util::{StreamExt, stream};
use moodle::ws::{self, FileInfo};
use regex::Regex;
use serde::Serialize;
use utoipa::ToSchema;

use super::{
    Moodle,
    html::{Html, iso, plain, text},
};
use crate::{
    cache,
    courses::Course,
    db::{UserId, now},
    error::{Code, Error, Result, Service},
    prefs::{Kind, Prefs},
    tasks::{CourseRef, Task, TaskState, TaskText},
};

/// Turns a Moodle error into `default`, so one failed read doesn't break a whole page. A missing or rejected
/// login still fails, since nothing else on the page would load either.
fn fallback<T>(r: Result<T>, default: T) -> Result<T> {
    match r {
        Err(e) if e.service() == Some(Service::Moodle) && !e.is(Code::NotConnected) => Ok(default),
        other => other,
    }
}

fn not_found(what: &str) -> Error {
    Error::not_found(format!("{what} not found in your courses")).of(Service::Moodle)
}

/// Moodle answers "new" or nothing for an assignment the user hasn't touched yet.
/// Whether the course hasn't ended.
fn current(c: &ws::Course, now: i64) -> bool {
    !c.enddate.is_some_and(|e| e != 0 && e < now)
}

fn status_name(s: &str) -> String {
    if matches!(s, "" | "new") { "none".into() } else { s.into() }
}

/// Moodle formats whole grades as "100.00".
fn whole(number: &str) -> String {
    static PAD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\d)[.,]00\b").expect("static regex"));
    PAD.replace_all(number, "$1").into_owned()
}

/// Requests for "all courses" leave the course list empty.
fn courses(course: i64) -> Vec<i64> {
    if course == 0 { vec![] } else { vec![course] }
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = moodle::FileLink)]
pub struct FileLink {
    /// The file id for `/api/v1/files/{id}`.
    pub id: String,
    pub name: String,
    pub mime: String,
    pub size: u64,
    pub modified: Option<String>,
}

/// The files of the site; Moodle lists no others here.
fn links<'a>(html: &Html, files: impl IntoIterator<Item = &'a FileInfo>) -> Vec<FileLink> {
    let link = |f: &FileInfo| {
        let dir = f.filepath.trim_matches('/');
        Some(FileLink {
            id: html.file_id(&f.fileurl)?,
            name: if dir.is_empty() { f.filename.0.clone() } else { format!("{dir}/{}", &*f.filename) },
            mime: f.mimetype.0.clone(),
            size: f.filesize.unwrap_or(0),
            modified: iso(f.timemodified),
        })
    };
    files.into_iter().filter_map(link).collect()
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = moodle::Deadline)]
pub struct Deadline {
    cmid: Option<i64>,
    name: String,
    course: String,
    course_id: Option<i64>,
    #[serde(rename = "type")]
    kind: String,
    due: Option<String>,
    overdue: bool,
    action: Option<String>,
    url: String,
}

#[derive(Serialize, ToSchema)]
#[schema(as = moodle::Home)]
pub struct Home {
    due: Vec<Deadline>,
}

#[derive(Serialize, ToSchema)]
#[schema(as = moodle::Section)]
pub struct Section {
    pub id: i64,
    pub number: i64,
    pub name: String,
    pub summary: String,
    pub modules: Vec<Module>,
}

#[derive(Serialize, ToSchema)]
#[schema(as = moodle::Module)]
pub struct Module {
    pub cmid: i64,
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub instance: Option<i64>,
    pub url: String,
    pub description: String,
    pub files: Vec<FileLink>,
    pub link: Option<String>,
    pub done: bool,
    /// Why the user can't open it yet; such modules are listed but not filled in.
    pub restricted: Option<String>,
    /// For assignments: none, draft, submitted or reopened.
    pub status: Option<String>,
    pub grade: Option<String>,
    pub dates: Vec<ModuleDate>,
}

impl Module {
    /// Only assignments the user can open have a submission status.
    fn has_status(&self) -> bool {
        self.kind == "assign" && self.restricted.is_none() && self.instance.is_some()
    }
}

#[derive(Serialize, ToSchema)]
#[schema(as = moodle::ModuleDate)]
pub struct ModuleDate {
    /// Moodle's name for the date, such as duedate or timeopen; the label is in the site's language.
    id: String,
    label: String,
    time: Option<String>,
}

#[derive(Serialize, ToSchema)]
#[schema(as = moodle::CourseDetail)]
pub struct CourseDetail {
    pub id: i64,
    pub name: String,
    /// The course on the Moodle site.
    pub url: String,
    pub total: Option<String>,
    /// Graded items that no assignment in `sections` shows already.
    pub grades: Vec<GradeRow>,
    pub sections: Vec<Section>,
}

#[derive(Serialize, Clone, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = moodle::GradeRow)]
pub struct GradeRow {
    name: String,
    #[serde(rename = "type")]
    kind: String,
    total: bool,
    cmid: Option<i64>,
    grade: String,
    range: String,
    percentage: String,
    weight: String,
    feedback: String,
    graded_at: Option<String>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = moodle::Assignment)]
pub struct Assignment {
    pub id: i64,
    pub cmid: i64,
    pub course_id: i64,
    pub course: String,
    pub name: String,
    pub url: String,
    pub opens: Option<String>,
    pub due: Option<String>,
    pub cutoff: Option<String>,
    pub extension_due: Option<String>,
    pub description: String,
    pub attachments: Vec<FileLink>,
    pub files: bool,
    pub max_files: Option<i64>,
    pub max_bytes: Option<i64>,
    pub file_types: String,
    pub online_text: bool,
    pub submit_button: bool,
    pub team: bool,
    pub submission: Option<Submission>,
    pub feedback: Option<Feedback>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = moodle::Submission)]
pub struct Submission {
    pub status: String,
    pub grading: String,
    pub modified: Option<String>,
    pub can_edit: bool,
    /// A draft that still has to be handed in with the submit button.
    pub needs_submit: bool,
    pub locked: bool,
    pub files: Vec<FileLink>,
    pub text: String,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = moodle::Feedback)]
pub struct Feedback {
    pub grade: String,
    pub graded_at: Option<String>,
    pub comments: String,
    pub files: Vec<FileLink>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = moodle::Choice)]
pub struct Choice {
    pub id: i64,
    pub cmid: i64,
    pub name: String,
    pub intro: String,
    pub multiple: bool,
    pub answered: bool,
    pub can_answer: bool,
    /// Moodle's reason when the choice is closed or not open yet.
    pub note: String,
    pub options: Vec<ChoiceOption>,
    /// Who hasn't answered, if the teacher shows it.
    pub unanswered: Vec<String>,
}

#[derive(Serialize, ToSchema)]
#[schema(as = moodle::ChoiceOption)]
pub struct ChoiceOption {
    pub id: i64,
    pub text: String,
    pub checked: bool,
    pub disabled: bool,
    pub count: Option<i64>,
    pub max: Option<i64>,
    /// Who picked it, if the teacher shows it.
    pub people: Vec<String>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = moodle::Publication)]
pub struct Publication {
    cmid: i64,
    pub own: Vec<Own>,
    pub files: Vec<Shared>,
    pub can_upload: bool,
}

/// An own file; everyone in the course sees it.
#[derive(Serialize, ToSchema)]
#[schema(as = moodle::Own)]
pub struct Own {
    /// The file id: `moodle:pub:{cmid}:{id}`.
    pub id: String,
    pub name: String,
    /// Moodle's approval note, "" when none.
    pub state: String,
}

/// A file everyone in the course sees.
#[derive(Serialize, ToSchema)]
#[schema(as = moodle::Shared)]
pub struct Shared {
    /// The file id: `moodle:pub:{cmid}:{id}`.
    pub id: String,
    pub name: String,
    pub modified: String,
    pub by: String,
}

impl Moodle {
    async fn enrolled(&self, user: UserId) -> Result<Vec<ws::Course>> {
        let userid = self.userid(user).await?;
        self.get(user, &ws::UsersCourses { userid }).await
    }

    /// Timeline events from `overdue_days` ago to `days` ahead. Moodle drops an event once it's submitted.
    async fn deadlines(&self, user: UserId, days: i64, overdue_days: i64) -> Result<Vec<Deadline>> {
        // Rounding to the hour keeps the cache key stable between page loads.
        let hour = now() / 3600 * 3600;
        let q = ws::ActionEvents {
            timesortfrom: hour - overdue_days * 86400,
            timesortto: hour + 3600 + days.clamp(1, 180) * 86400,
            limitnum: 50,
            limittononsuspendedevents: true,
        };
        let out = self.get(user, &q).await?;
        Ok(out
            .events
            .iter()
            .map(|e| {
                let course = e.course.clone().unwrap_or_default();
                let action = e.action.clone().unwrap_or_default();
                // Moodle 5 doesn't say which id `instance` holds, but the view address always ends in the cmid.
                let cmid = url::Url::parse(&e.url)
                    .ok()
                    .and_then(|u| u.query_pairs().find(|(k, _)| k == "id").and_then(|(_, v)| v.parse().ok()));
                Deadline {
                    cmid,
                    name: plain(if e.activityname.is_empty() { &e.name } else { &e.activityname }),
                    course: plain(&course.fullname),
                    course_id: course.id,
                    kind: e.modulename.0.clone(),
                    due: iso(e.timesort),
                    overdue: e.overdue.0,
                    action: action.actionable.0.then(|| action.name.0.clone()),
                    url: e.url.0.clone(),
                }
            })
            .collect())
    }

    /// What's due in the next half year or overdue by up to a month.
    pub async fn home(&self, user: UserId) -> Result<Home> {
        let mut due = self.deadlines(user, 180, 30).await?;
        let prefs = Prefs::load(&self.db, user).await?;
        for d in &mut due {
            if let Some(id) = d.course_id {
                d.course = prefs.name(Kind::Course, &format!("moodle:{id}"), &d.course);
            }
        }
        Ok(Home { due })
    }

    /// Current courses, most recently used first.
    pub async fn courses(&self, user: UserId, prefs: &Prefs) -> Result<Vec<Course>> {
        let this = self.clone();
        let mut courses: Vec<Course> =
            self.stored.get(user, &cache::MOODLE_COURSES, "", async move { this.fetch_courses(user).await }).await?;
        for c in &mut courses {
            c.name = prefs.name(Kind::Course, &c.id, &c.original);
            c.hidden = prefs.hidden(Kind::Course, &c.id);
        }
        Ok(courses)
    }

    async fn fetch_courses(&self, user: UserId) -> Result<Vec<Course>> {
        let grades_query = ws::CourseGrades {};
        let (mut enrolled, grades) = tokio::try_join!(self.enrolled(user), self.get(user, &grades_query))?;

        let grades: HashMap<i64, &str> = grades.grades.iter().map(|g| (g.courseid, g.grade.trim())).collect();
        let now = now();
        enrolled.sort_by_key(|c| Reverse(c.lastaccess));
        Ok(enrolled
            .iter()
            .filter(|c| current(c, now))
            .map(|c| {
                let id = format!("moodle:{}", c.id);
                let original = plain(&c.fullname);
                Course {
                    name: original.clone(),
                    hidden: false,
                    id,
                    source: Service::Moodle,
                    original,
                    short: Some(plain(&c.shortname)),
                    grade: grades.get(&c.id).filter(|g| !matches!(**g, "" | "-")).map(|g| g.to_string()),
                    channels: None,
                }
            })
            .collect())
    }

    /// Each current course with its name and the files of its open modules, for the search index.
    pub async fn course_files(&self, user: UserId) -> Result<Vec<(i64, String, Result<Vec<FileLink>>)>> {
        let now = now();
        let enrolled = self.enrolled(user).await?;
        Ok(stream::iter(enrolled.into_iter().filter(|c| current(c, now)))
            .map(|c| async move {
                let files = self.get(user, &ws::CourseContents { courseid: c.id }).await.map(|contents| {
                    let modules = contents.iter().flat_map(|s| &s.modules).filter_map(|m| self.module(m));
                    modules.filter(|m| m.restricted.is_none()).flat_map(|m| m.files).collect()
                });
                (c.id, plain(&c.fullname), files)
            })
            .buffered(2)
            .collect()
            .await)
    }

    /// Assignments due in the last 60 days or later (or opened then, when they have no due date), with the own
    /// submission's state. Each needs its own status call, so older ones stay in their course only.
    pub async fn tasks(&self, user: UserId, prefs: &Prefs) -> Result<Vec<Task>> {
        let this = self.clone();
        let mut tasks: Vec<Task> =
            self.stored.get(user, &cache::MOODLE_TASKS, "", async move { this.fetch_tasks(user).await }).await?;
        for t in &mut tasks {
            t.course.name = prefs.name(Kind::Course, &t.course.id, &t.course.name);
        }
        Ok(tasks)
    }

    async fn fetch_tasks(&self, user: UserId) -> Result<Vec<Task>> {
        let out = self.get(user, &ws::Assignments { courseids: vec![] }).await?;
        let since = now() - 60 * 86400;
        let current: Vec<(&ws::AssignmentCourse, &ws::Assignment)> = out
            .courses
            .iter()
            .flat_map(|c| c.assignments.iter().map(move |a| (c, a)))
            .filter(|(_, a)| {
                let when = a.duedate.filter(|&d| d != 0).or(a.allowsubmissionsfromdate.filter(|&d| d != 0));
                when.is_some_and(|t| t >= since)
            })
            .collect();
        let ids: Vec<i64> = current.iter().map(|(_, a)| a.id).collect();
        let statuses: Vec<Result<ws::Status>> = stream::iter(ids)
            .map(|assignid| async move {
                fallback(self.get(user, &ws::SubmissionStatus { assignid }).await, ws::Status::default())
            })
            .buffered(4)
            .collect()
            .await;

        current
            .iter()
            .zip(statuses)
            .map(|((c, a), status)| {
                let status = status?;
                let graded = status.feedback.as_ref().is_some_and(|f| !text(&f.gradefordisplay).is_empty());
                let state = match status.submission().map(|s| &*s.status) {
                    _ if graded => TaskState::Graded,
                    Some("submitted") => TaskState::Submitted,
                    _ => TaskState::Open,
                };
                let course = format!("moodle:{}", c.id);
                Ok(Task {
                    id: format!("{course}:{}", a.cmid),
                    source: Service::Moodle,
                    title: plain(&a.name),
                    original: plain(&a.name),
                    hidden: false,
                    course: CourseRef { name: plain(&c.fullname), id: course },
                    due: iso(a.duedate),
                    closes: iso(a.cutoffdate),
                    state,
                    max_points: (a.grade > 0).then_some(a.grade as f64),
                })
            })
            .collect()
    }

    /// Every assignment with its intro as text, also the old ones.
    pub async fn task_texts(&self, user: UserId) -> Result<Vec<TaskText>> {
        let out = self.get(user, &ws::Assignments { courseids: vec![] }).await?;
        Ok(out
            .courses
            .iter()
            .flat_map(|c| {
                let course = format!("moodle:{}", c.id);
                c.assignments.iter().map(move |a| TaskText {
                    id: format!("{course}:{}", a.cmid),
                    course: course.clone(),
                    course_name: plain(&c.fullname),
                    title: plain(&a.name),
                    text: Some(text(&a.intro)),
                    modified: None,
                })
            })
            .collect())
    }

    /// Hidden modules are left out unless Moodle explains when they open.
    fn module(&self, m: &ws::Module) -> Option<Module> {
        let visible = m.uservisible.0;
        if !visible && m.availabilityinfo.is_empty() {
            return None;
        }

        let restricted = (!visible)
            .then(|| Some(text(&m.availabilityinfo)).filter(|t| !t.is_empty()).unwrap_or("Not available".into()));
        let dates = m
            .dates
            .iter()
            .map(|d| ModuleDate {
                id: d.dataid.0.clone(),
                label: plain(&d.label).trim_end_matches(':').into(),
                time: iso(d.timestamp),
            })
            .collect();
        Some(Module {
            cmid: m.id,
            name: plain(&m.name),
            kind: m.modname.0.clone(),
            instance: m.instance,
            url: m.url.0.clone(),
            description: self.html.local(&m.description),
            files: links(&self.html, m.contents.iter().filter(|c| &*c.kind == "file" && !c.isexternalfile.0)),
            link: m.contents.iter().rfind(|c| &*c.kind == "url").map(|c| c.fileurl.0.clone()),
            done: m.completiondata.as_ref().is_some_and(|c| c.state > 0),
            restricted,
            status: None,
            grade: None,
            dates,
        })
    }

    /// The course's sections; assignments carry the user's submission status and grade.
    pub async fn course(&self, user: UserId, id: i64) -> Result<CourseDetail> {
        let contents_query = ws::CourseContents { courseid: id };
        let (contents, enrolled, items) =
            tokio::try_join!(self.get(user, &contents_query), self.enrolled(user), async {
                fallback(self.grade_items(user, id).await, vec![])
            },)?;

        let mut sections = vec![];
        for s in &contents {
            let modules: Vec<Module> = s.modules.iter().filter_map(|m| self.module(m)).collect();
            let summary = self.html.local(&s.summary);
            if modules.is_empty() && text(&summary).is_empty() {
                continue;
            }
            sections.push(Section { id: s.id, number: s.section, name: plain(&s.name), summary, modules });
        }

        let assignments = || sections.iter().flat_map(|s| &s.modules).filter(|m| m.has_status());
        let instances: Vec<i64> = assignments().filter_map(|m| m.instance).collect();
        let shown: Vec<i64> = assignments().map(|m| m.cmid).collect();
        let statuses: Vec<Result<ws::Status>> = stream::iter(instances)
            .map(|assignid| async move {
                fallback(self.get(user, &ws::SubmissionStatus { assignid }).await, ws::Status::default())
            })
            .buffered(6)
            .collect()
            .await;

        let graded: Vec<&GradeRow> = items.iter().filter(|g| g.grade != "-").collect();
        let by_cmid: HashMap<i64, &str> = graded.iter().filter_map(|g| Some((g.cmid?, g.grade.as_str()))).collect();
        let assignments = sections.iter_mut().flat_map(|s| &mut s.modules).filter(|m| m.has_status());
        for (m, status) in assignments.zip(statuses) {
            m.status = Some(status_name(status?.submission().map_or("", |s| &s.status)));
            m.grade = by_cmid.get(&m.cmid).map(|g| g.to_string());
        }

        Ok(CourseDetail {
            id,
            name: enrolled.iter().find(|c| c.id == id).map(|c| plain(&c.fullname)).unwrap_or_default(),
            url: format!("{}/course/view.php?id={id}", self.site()),
            total: graded.iter().find(|g| g.kind == "course").map(|g| g.grade.clone()),
            grades: graded
                .into_iter()
                .filter(|g| g.kind != "course" && g.cmid.is_none_or(|c| !shown.contains(&c)))
                .cloned()
                .collect(),
            sections,
        })
    }

    /// The user's visible grade items in a course, totals included.
    pub async fn grade_items(&self, user: UserId, course: i64) -> Result<Vec<GradeRow>> {
        let userid = self.userid(user).await?;
        let out = self.get(user, &ws::GradeItems { courseid: course, userid }).await?;
        let items = out.usergrades.first().map_or(&[][..], |g| &g.gradeitems);
        Ok(items
            .iter()
            .filter(|it| !it.gradeishidden.0)
            .map(|it| {
                let kind = &*it.itemtype;
                let unnamed = match kind {
                    "course" => "Course total",
                    "category" => "Category total",
                    _ => "(unnamed)",
                };
                let grade = whole(&plain(&it.gradeformatted));
                GradeRow {
                    name: Some(plain(&it.itemname)).filter(|n| !n.is_empty()).unwrap_or(unnamed.into()),
                    kind: if it.itemmodule.is_empty() { kind.into() } else { it.itemmodule.0.clone() },
                    total: matches!(kind, "course" | "category"),
                    cmid: it.cmid.filter(|&c| c != 0),
                    grade: if grade.is_empty() { "-".into() } else { grade },
                    range: plain(&it.rangeformatted),
                    percentage: whole(&plain(&it.percentageformatted)),
                    weight: if &*it.weightformatted == "-" { String::new() } else { it.weightformatted.0.clone() },
                    feedback: text(&it.feedback),
                    graded_at: iso(it.gradedategraded),
                }
            })
            .collect())
    }

    /// Finds an assignment by its cmid; `course` 0 searches all courses. Returns the course name too.
    pub async fn find_assignment(&self, user: UserId, cmid: i64, course: i64) -> Result<(ws::Assignment, String)> {
        let out = self.get(user, &ws::Assignments { courseids: courses(course) }).await?;
        out.courses
            .iter()
            .find_map(|c| Some((c.assignments.iter().find(|a| a.cmid == cmid)?.clone(), plain(&c.fullname))))
            .ok_or_else(|| not_found("Assignment"))
    }

    pub async fn describe_assignment(&self, user: UserId, a: &ws::Assignment, course: &str) -> Result<Assignment> {
        let status = self.get(user, &ws::SubmissionStatus { assignid: a.id }).await?;
        let number = |name| a.config("file", name).parse::<i64>().ok().filter(|n| *n >= 0);

        let submission = status.lastattempt.as_ref().map(|last| {
            let sub = status.submission().cloned().unwrap_or_default();
            Submission {
                status: status_name(&sub.status),
                grading: last.gradingstatus.0.clone(),
                modified: iso(sub.timemodified),
                can_edit: last.canedit.0,
                needs_submit: a.submissiondrafts.0 && &*sub.status == "draft",
                locked: last.locked.0,
                files: links(&self.html, sub.files("file")),
                text: sub.text("onlinetext").to_owned(),
            }
        });
        let feedback = status.feedback.as_ref().and_then(|fb| {
            let comments: Vec<&str> = fb
                .plugins
                .iter()
                .flat_map(|p| &p.editorfields)
                .map(|f| &*f.text)
                .filter(|t| !text(t).is_empty())
                .collect();
            let files = links(&self.html, fb.plugins.iter().flat_map(|p| p.files()));
            let grade = text(&fb.gradefordisplay);
            (!grade.is_empty() || !comments.is_empty() || !files.is_empty()).then(|| Feedback {
                grade,
                graded_at: iso(fb.gradeddate),
                comments: self.html.local(&comments.join("<br>")),
                files,
            })
        });

        Ok(Assignment {
            id: a.id,
            cmid: a.cmid,
            course_id: a.course,
            course: course.into(),
            name: plain(&a.name),
            url: format!("{}/mod/assign/view.php?id={}", self.site(), a.cmid),
            opens: iso(a.allowsubmissionsfromdate),
            due: iso(a.duedate),
            cutoff: iso(a.cutoffdate),
            extension_due: status.lastattempt.as_ref().and_then(|l| iso(l.extensionduedate)),
            description: self.html.local(&a.intro),
            attachments: links(&self.html, &a.introattachments),
            files: a.takes_files(),
            max_files: number("maxfilesubmissions"),
            max_bytes: number("maxsubmissionsizebytes").filter(|n| *n > 0),
            file_types: a.config("file", "filetypeslist").into(),
            online_text: a.takes_text(),
            submit_button: a.submissiondrafts.0,
            team: a.teamsubmission.0,
            submission,
            feedback,
        })
    }

    async fn find_choice(&self, user: UserId, cmid: i64, course: i64) -> Result<ws::Choice> {
        let out = self.get(user, &ws::Choices { courseids: courses(course) }).await?;
        out.choices.into_iter().find(|c| c.coursemodule == cmid).ok_or_else(|| not_found("Choice"))
    }

    pub async fn choice(&self, user: UserId, cmid: i64, course: i64) -> Result<Choice> {
        let c = self.find_choice(user, cmid, course).await?;
        let options_query = ws::ChoiceOptions { choiceid: c.id };
        let (me, opts, results) = tokio::try_join!(self.userid(user), self.get(user, &options_query), async {
            fallback(self.get(user, &ws::ChoiceResults { choiceid: c.id }).await, ws::Results::default())
        },)?;

        // Results list the users without an answer under option 0.
        let picks: HashMap<i64, &ws::ChoiceResult> =
            results.options.iter().filter(|r| r.id != 0).map(|r| (r.id, r)).collect();
        let unanswered = results
            .options
            .iter()
            .filter(|r| r.id == 0)
            .flat_map(|r| &r.userresponses)
            .map(|u| plain(&u.fullname))
            .collect();

        // A closed choice has no options, so the results stand in for them.
        let closed = opts.options.is_empty();
        let rows: Vec<ws::ChoiceOption> = if closed {
            results
                .options
                .iter()
                .filter(|r| r.id != 0)
                .map(|r| ws::ChoiceOption {
                    id: r.id,
                    text: r.text.clone(),
                    maxanswers: r.maxanswer,
                    disabled: ws::Flag(true),
                    ..Default::default()
                })
                .collect()
        } else {
            opts.options
        };
        let options: Vec<ChoiceOption> = rows
            .iter()
            .map(|o| {
                let result = picks.get(&o.id);
                let people = result.map_or(&[][..], |r| &r.userresponses);
                ChoiceOption {
                    id: o.id,
                    text: plain(&o.text),
                    checked: o.checked.0 || people.iter().any(|u| u.userid == me),
                    disabled: o.disabled.0,
                    count: o.countanswers.or(result.and_then(|r| r.numberofuser)),
                    max: o.maxanswers.filter(|&m| c.limitanswers.0 && m != 0),
                    people: people.iter().map(|u| plain(&u.fullname)).collect(),
                }
            })
            .collect();

        let answered = options.iter().any(|o| o.checked);
        let open = options.iter().any(|o| !o.disabled || o.checked);
        Ok(Choice {
            id: c.id,
            cmid,
            name: plain(&c.name),
            intro: self.html.local(&c.intro),
            multiple: c.allowmultiple.0,
            answered,
            can_answer: !closed && open && (!answered || c.allowupdate.0),
            note: if closed {
                opts.warnings.iter().map(|w| &*w.message).collect::<Vec<_>>().join("; ")
            } else {
                String::new()
            },
            options,
            unanswered,
        })
    }

    pub async fn answer_choice(&self, user: UserId, cmid: i64, course: i64, responses: Vec<i64>) -> Result<()> {
        let c = self.find_choice(user, cmid, course).await?;
        if responses.is_empty() || (responses.len() > 1 && !c.allowmultiple.0) {
            return Err(Error::bad("Pick one option").of(Service::Moodle));
        }

        let out = self.run(user, &ws::SubmitChoice { choiceid: c.id, responses }).await?;
        super::check("Choice", &out.warnings)
    }

    pub async fn publication(&self, user: UserId, cmid: i64) -> Result<Publication> {
        let p = self.web(user, |w| async move { w.publication(cmid).await }).await?;
        let id = |f| format!("moodle:pub:{cmid}:{f}");
        let own = p.own.into_iter().map(|f| Own { id: id(f.id), name: f.name, state: f.state }).collect();
        let files = p
            .files
            .into_iter()
            .map(|f| Shared { id: id(f.id), name: f.name, modified: f.modified, by: f.by })
            .collect();
        Ok(Publication { cmid, own, files, can_upload: p.can_upload })
    }

    pub async fn publication_file(&self, user: UserId, cmid: i64, id: i64) -> Result<moodle::File> {
        self.web(user, |w| async move { w.publication_file(cmid, id).await }).await
    }

    pub async fn open_file(&self, user: UserId, url: &str) -> Result<moodle::File> {
        self.with_token(user, |token| async move { self.client.open_file(url, &token).await }).await
    }

    /// A page activity's index.html, sanitized. Pages are read whole, so they're capped.
    pub async fn page_html(&self, user: UserId, url: &str) -> Result<String> {
        const MAX_PAGE: usize = 8 << 20;
        let f = self.open_file(user, url).await?;
        let mut body = f.response.bytes_stream();
        let mut data = vec![];
        while let Some(chunk) = body.next().await {
            data.extend_from_slice(&chunk?);
            if data.len() > MAX_PAGE {
                return Err(Error::bad("Page is too large").of(Service::Moodle));
            }
        }
        Ok(self.html.local(&String::from_utf8_lossy(&data)))
    }
}
