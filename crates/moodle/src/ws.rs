//! The web service functions the school hub uses, typed (AI-written). Moodle is PHP: fields come and go and
//! may be null, so answers read leniently ([`Text`], [`Flag`], defaults everywhere).

use std::{fmt, ops::Deref};

use serde::{Deserialize, Deserializer, Serialize, de::DeserializeOwned};
use serde_json::Value;

use crate::{Error, Result};

/// A web service function: its parameters are the struct, `Output` its answer.
pub trait Function: Serialize {
    const NAME: &'static str;
    type Output: DeserializeOwned + Send + Sync + 'static;
}

pub fn parse<F: Function>(body: &[u8]) -> Result<F::Output> {
    serde_json::from_slice(body).map_err(|e| Error::Http(format!("{}: unexpected answer ({e})", F::NAME)))
}

/// Parameters the way Moodle reads them: `a[0][b]=c`, booleans as 1 and 0, nulls left out.
pub fn flatten(params: &impl Serialize) -> Vec<(String, String)> {
    fn walk(prefix: &str, value: &Value, out: &mut Vec<(String, String)>) {
        let key = |k: &str| if prefix.is_empty() { k.to_owned() } else { format!("{prefix}[{k}]") };
        match value {
            Value::Object(map) => map.iter().for_each(|(k, v)| walk(&key(k), v, out)),
            Value::Array(items) => items.iter().enumerate().for_each(|(i, v)| walk(&key(&i.to_string()), v, out)),
            Value::Bool(b) => out.push((prefix.to_owned(), if *b { "1" } else { "0" }.to_owned())),
            Value::Number(n) => out.push((prefix.to_owned(), n.to_string())),
            Value::String(s) => out.push((prefix.to_owned(), s.clone())),
            Value::Null => {}
        }
    }
    let mut out = vec![];
    walk("", &serde_json::to_value(params).expect("parameters serialize"), &mut out);
    out
}

/// Text that may be missing, null or a number.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Text(pub String);

impl Deref for Text {
    type Target = str;

    fn deref(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl<'de> Deserialize<'de> for Text {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(Self(match Value::deserialize(d)? {
            Value::String(s) => s,
            Value::Null => String::new(),
            other => other.to_string(),
        }))
    }
}

/// A yes/no that may come as a boolean, a number or text.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Flag(pub bool);

impl fmt::Debug for Flag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl<'de> Deserialize<'de> for Flag {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(Self(match Value::deserialize(d)? {
            Value::Bool(b) => b,
            Value::Number(n) => n.as_f64().is_some_and(|n| n != 0.0),
            Value::String(s) => !matches!(s.as_str(), "" | "0" | "false"),
            _ => false,
        }))
    }
}

/// Null reads as the default.
fn nullable<'de, D: Deserializer<'de>, T: Default + Deserialize<'de>>(d: D) -> Result<T, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_default())
}

macro_rules! function {
    ($(#[$meta:meta])* $name:ident = $wsname:literal -> $out:ty { $($field:ident: $ty:ty),* $(,)? }) => {
        $(#[$meta])*
        #[derive(Serialize, Debug, Clone, Default)]
        pub struct $name { $(pub $field: $ty),* }

        impl Function for $name {
            const NAME: &'static str = $wsname;
            type Output = $out;
        }
    };
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct Warning {
    pub item: Text,
    pub warningcode: Text,
    pub message: Text,
}

/// The answers that carry only warnings.
#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct Warnings {
    #[serde(deserialize_with = "nullable")]
    pub warnings: Vec<Warning>,
}

/// A file in a module, an intro or a submission.
#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct FileInfo {
    #[serde(rename = "type")]
    pub kind: Text,
    pub filename: Text,
    pub filepath: Text,
    pub fileurl: Text,
    pub mimetype: Text,
    pub filesize: Option<u64>,
    pub timemodified: Option<i64>,
    pub author: Text,
    pub isexternalfile: Flag,
}

function!(SiteInfo = "core_webservice_get_site_info" -> Site {});

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct Site {
    pub userid: i64,
    pub sitename: Text,
}

function!(UsersCourses = "core_enrol_get_users_courses" -> Vec<Course> { userid: i64 });

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct Course {
    pub id: i64,
    pub fullname: Text,
    pub shortname: Text,
    pub progress: Option<f64>,
    pub lastaccess: Option<i64>,
    pub enddate: Option<i64>,
    pub isfavourite: Flag,
}

function!(
    /// The dashboard timeline: open to-dos; submitted work drops out.
    ActionEvents = "core_calendar_get_action_events_by_timesort" -> Events {
        timesortfrom: i64,
        timesortto: i64,
        limitnum: i64,
        limittononsuspendedevents: bool,
    }
);

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct Events {
    #[serde(deserialize_with = "nullable")]
    pub events: Vec<Event>,
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct Event {
    pub name: Text,
    pub activityname: Text,
    pub modulename: Text,
    pub course: Option<EventCourse>,
    pub action: Option<Action>,
    pub timesort: Option<i64>,
    pub overdue: Flag,
    pub url: Text,
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct EventCourse {
    pub id: Option<i64>,
    pub fullname: Text,
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct Action {
    pub name: Text,
    pub actionable: Flag,
}

function!(CourseGrades = "gradereport_overview_get_course_grades" -> CourseGradeList {});

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct CourseGradeList {
    #[serde(deserialize_with = "nullable")]
    pub grades: Vec<CourseGrade>,
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct CourseGrade {
    pub courseid: i64,
    pub grade: Text,
}

function!(CourseContents = "core_course_get_contents" -> Vec<Section> { courseid: i64 });

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct Section {
    pub id: i64,
    pub section: i64,
    pub name: Text,
    pub summary: Text,
    #[serde(deserialize_with = "nullable")]
    pub modules: Vec<Module>,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(default)]
pub struct Module {
    pub id: i64,
    pub name: Text,
    pub modname: Text,
    pub instance: Option<i64>,
    pub url: Text,
    pub description: Text,
    pub uservisible: Flag,
    pub availabilityinfo: Text,
    pub completiondata: Option<Completion>,
    #[serde(deserialize_with = "nullable")]
    pub dates: Vec<ModuleDate>,
    #[serde(deserialize_with = "nullable")]
    pub contents: Vec<FileInfo>,
}

impl Default for Module {
    fn default() -> Self {
        Self {
            id: 0,
            name: Text::default(),
            modname: Text::default(),
            instance: None,
            url: Text::default(),
            description: Text::default(),
            uservisible: Flag(true),
            availabilityinfo: Text::default(),
            completiondata: None,
            dates: vec![],
            contents: vec![],
        }
    }
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct Completion {
    pub state: i64,
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct ModuleDate {
    pub dataid: Text,
    pub label: Text,
    pub timestamp: Option<i64>,
}

function!(GradeItems = "gradereport_user_get_grade_items" -> UserGrades { courseid: i64, userid: i64 });

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct UserGrades {
    #[serde(deserialize_with = "nullable")]
    pub usergrades: Vec<UserGrade>,
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct UserGrade {
    #[serde(deserialize_with = "nullable")]
    pub gradeitems: Vec<GradeItem>,
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct GradeItem {
    pub itemname: Text,
    pub itemtype: Text,
    pub itemmodule: Text,
    pub cmid: Option<i64>,
    pub gradeishidden: Flag,
    pub gradeformatted: Text,
    pub rangeformatted: Text,
    pub percentageformatted: Text,
    pub weightformatted: Text,
    pub feedback: Text,
    pub gradedategraded: Option<i64>,
}

function!(SubmissionStatus = "mod_assign_get_submission_status" -> Status { assignid: i64 });

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct Status {
    pub lastattempt: Option<LastAttempt>,
    pub feedback: Option<Feedback>,
}

impl Status {
    /// The user's submission, or the team's in a team assignment.
    pub fn submission(&self) -> Option<&Submission> {
        let last = self.lastattempt.as_ref()?;
        last.teamsubmission.as_ref().or(last.submission.as_ref())
    }
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct LastAttempt {
    pub submission: Option<Submission>,
    pub teamsubmission: Option<Submission>,
    pub canedit: Flag,
    pub locked: Flag,
    pub gradingstatus: Text,
    pub extensionduedate: Option<i64>,
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct Submission {
    pub status: Text,
    pub timemodified: Option<i64>,
    #[serde(deserialize_with = "nullable")]
    pub plugins: Vec<Plugin>,
}

impl Submission {
    pub fn files(&self, kind: &str) -> impl Iterator<Item = &FileInfo> {
        self.plugins.iter().filter(move |p| *p.kind == *kind).flat_map(Plugin::files)
    }

    /// The first non-empty editor text of a plugin (the online text).
    pub fn text(&self, kind: &str) -> &str {
        let fields = self.plugins.iter().filter(|p| *p.kind == *kind).flat_map(|p| &p.editorfields);
        fields.map(|f| &*f.text).find(|t| !t.is_empty()).unwrap_or("")
    }
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct Plugin {
    #[serde(rename = "type")]
    pub kind: Text,
    #[serde(deserialize_with = "nullable")]
    pub fileareas: Vec<FileArea>,
    #[serde(deserialize_with = "nullable")]
    pub editorfields: Vec<EditorField>,
}

impl Plugin {
    pub fn files(&self) -> impl Iterator<Item = &FileInfo> {
        self.fileareas.iter().flat_map(|a| &a.files)
    }
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct FileArea {
    pub area: Text,
    #[serde(deserialize_with = "nullable")]
    pub files: Vec<FileInfo>,
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct EditorField {
    pub name: Text,
    pub text: Text,
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct Feedback {
    pub gradefordisplay: Text,
    pub gradeddate: Option<i64>,
    #[serde(deserialize_with = "nullable")]
    pub plugins: Vec<Plugin>,
}

function!(
    /// Assignments of the given courses, of all courses when empty.
    Assignments = "mod_assign_get_assignments" -> AssignmentCourses { courseids: Vec<i64> }
);

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct AssignmentCourses {
    #[serde(deserialize_with = "nullable")]
    pub courses: Vec<AssignmentCourse>,
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct AssignmentCourse {
    pub id: i64,
    pub fullname: Text,
    #[serde(deserialize_with = "nullable")]
    pub assignments: Vec<Assignment>,
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct Assignment {
    pub id: i64,
    pub cmid: i64,
    pub course: i64,
    pub name: Text,
    pub intro: Text,
    #[serde(deserialize_with = "nullable")]
    pub introattachments: Vec<FileInfo>,
    pub allowsubmissionsfromdate: Option<i64>,
    pub duedate: Option<i64>,
    pub cutoffdate: Option<i64>,
    /// The maximum grade; a negative one is a scale.
    pub grade: i64,
    pub submissiondrafts: Flag,
    pub teamsubmission: Flag,
    #[serde(deserialize_with = "nullable")]
    pub configs: Vec<Config>,
}

impl Assignment {
    /// A setting of a submission plugin (`file`, `onlinetext`), "" when unset.
    pub fn config(&self, plugin: &str, name: &str) -> &str {
        let found =
            self.configs.iter().find(|c| &*c.subtype == "assignsubmission" && *c.plugin == *plugin && *c.name == *name);
        found.map_or("", |c| &c.value)
    }

    pub fn takes_files(&self) -> bool {
        self.config("file", "enabled") == "1"
    }

    pub fn takes_text(&self) -> bool {
        self.config("onlinetext", "enabled") == "1"
    }
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct Config {
    pub plugin: Text,
    pub subtype: Text,
    pub name: Text,
    pub value: Text,
}

function!(UnusedDraft = "core_files_get_unused_draft_itemid" -> Draft {});

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct Draft {
    pub itemid: i64,
}

#[derive(Serialize, Debug, Clone, Default)]
pub struct PluginData {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub files_filemanager: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub onlinetext_editor: Option<Editor>,
}

#[derive(Serialize, Debug, Clone, Default)]
pub struct Editor {
    pub text: String,
    /// 1 = HTML.
    pub format: i64,
    pub itemid: i64,
}

function!(
    /// Replaces the data of every enabled plugin: send again what stays.
    SaveSubmission = "mod_assign_save_submission" -> Vec<Warning> { assignmentid: i64, plugindata: PluginData }
);

function!(RemoveSubmission = "mod_assign_remove_submission" -> Warnings { userid: i64, assignid: i64 });

function!(
    SubmitForGrading = "mod_assign_submit_for_grading" -> Vec<Warning> {
        assignmentid: i64,
        acceptsubmissionstatement: bool,
    }
);

function!(
    /// Choices of the given courses, of all courses when empty.
    Choices = "mod_choice_get_choices_by_courses" -> ChoiceList { courseids: Vec<i64> }
);

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct ChoiceList {
    #[serde(deserialize_with = "nullable")]
    pub choices: Vec<Choice>,
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct Choice {
    pub id: i64,
    pub coursemodule: i64,
    pub name: Text,
    pub intro: Text,
    pub allowmultiple: Flag,
    pub allowupdate: Flag,
    pub limitanswers: Flag,
}

function!(ChoiceOptions = "mod_choice_get_choice_options" -> Options { choiceid: i64 });

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct Options {
    #[serde(deserialize_with = "nullable")]
    pub options: Vec<ChoiceOption>,
    #[serde(deserialize_with = "nullable")]
    pub warnings: Vec<Warning>,
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct ChoiceOption {
    pub id: i64,
    pub text: Text,
    pub maxanswers: Option<i64>,
    pub countanswers: Option<i64>,
    pub checked: Flag,
    pub disabled: Flag,
}

function!(ChoiceResults = "mod_choice_get_choice_results" -> Results { choiceid: i64 });

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct Results {
    #[serde(deserialize_with = "nullable")]
    pub options: Vec<ChoiceResult>,
}

/// One option's takers; id 0 lists who has not answered yet.
#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct ChoiceResult {
    pub id: i64,
    pub text: Text,
    pub maxanswer: Option<i64>,
    pub numberofuser: Option<i64>,
    #[serde(deserialize_with = "nullable")]
    pub userresponses: Vec<UserResponse>,
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct UserResponse {
    pub userid: i64,
    pub fullname: Text,
}

function!(SubmitChoice = "mod_choice_submit_choice_response" -> Warnings { choiceid: i64, responses: Vec<i64> });

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn params_flatten_the_way_moodle_reads_them() {
        let params = json!({"assignmentid": 3, "plugindata": {"files_filemanager": 9, "onlinetext_editor": {"text": "x", "format": 1}}, "ids": [4, 5], "on": true, "none": null});
        // In any order: another crate in the build may turn on serde_json's `preserve_order`.
        let mut got = flatten(&params);
        got.sort();
        let want = [
            ("assignmentid", "3"),
            ("ids[0]", "4"),
            ("ids[1]", "5"),
            ("on", "1"),
            ("plugindata[files_filemanager]", "9"),
            ("plugindata[onlinetext_editor][format]", "1"),
            ("plugindata[onlinetext_editor][text]", "x"),
        ];
        assert_eq!(got, want.map(|(k, v)| (k.to_owned(), v.to_owned())));
    }

    #[test]
    fn answers_read_leniently() {
        let c: Course =
            serde_json::from_value(json!({"id": 2, "fullname": null, "shortname": 5, "isfavourite": 1})).unwrap();
        assert_eq!((&*c.fullname, &*c.shortname, c.isfavourite.0), ("", "5", true));
        let m: Module = serde_json::from_value(json!({"id": 1, "contents": null})).unwrap();
        assert!(m.uservisible.0 && m.contents.is_empty());
    }
}
