//! The coming lessons, homework and exams of the last WebUntis pull (AI-written). Times are minutes since midnight.
//! An entry WebUntis sends in an unexpected shape is left out instead of failing the absence pages.

use std::collections::HashMap;

use jiff::civil::Date;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use utoipa::ToSchema;

use super::model::{Minutes, UntisDate};

#[derive(Serialize, ToSchema, Default)]
#[schema(as = untis::Agenda)]
pub struct Agenda {
    /// This and next week by date and start, cancelled ones included.
    pub lessons: Vec<Slot>,
    /// By due date.
    pub homework: Vec<Homework>,
    /// By date.
    pub exams: Vec<Exam>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = untis::Slot)]
pub struct Slot {
    #[schema(value_type = String, format = Date)]
    pub date: Date,
    pub start: i32,
    pub end: i32,
    /// Short name, empty for events without a subject.
    pub subject: String,
    pub subject_long: String,
    pub teachers: Vec<String>,
    pub rooms: Vec<String>,
    pub cancelled: bool,
    /// An event or substitution instead of the regular lesson.
    pub changed: bool,
    /// WebUntis' texts on the lesson, joined.
    pub note: String,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = untis::Homework)]
pub struct Homework {
    pub id: i64,
    pub subject: String,
    #[schema(value_type = String, format = Date)]
    pub given: Date,
    #[schema(value_type = String, format = Date)]
    pub due: Date,
    pub text: String,
    pub remark: String,
    pub completed: bool,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = untis::Exam)]
pub struct Exam {
    pub id: i64,
    #[schema(value_type = String, format = Date)]
    pub date: Date,
    pub start: i32,
    pub end: i32,
    pub subject: String,
    pub name: String,
    /// Such as Schularbeit or Test.
    pub kind: String,
    pub rooms: Vec<String>,
    pub text: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawSlot {
    date: UntisDate,
    start_time: Minutes,
    end_time: Minutes,
    #[serde(default)]
    su: Vec<Element>,
    #[serde(default)]
    te: Vec<Element>,
    #[serde(default)]
    ro: Vec<Element>,
    code: Option<String>,
    #[serde(default)]
    lstext: String,
    #[serde(default)]
    subst_text: String,
    #[serde(default)]
    info: String,
}

#[derive(Deserialize)]
struct Element {
    #[serde(default)]
    name: String,
    #[serde(default)]
    longname: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawHomework {
    id: i64,
    lesson_id: i64,
    date: UntisDate,
    due_date: UntisDate,
    #[serde(default)]
    text: String,
    #[serde(default)]
    remark: String,
    #[serde(default)]
    completed: bool,
}

#[derive(Deserialize)]
struct RawHomeworkLesson {
    id: i64,
    #[serde(default)]
    subject: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawExam {
    id: i64,
    exam_date: UntisDate,
    start_time: Minutes,
    end_time: Minutes,
    #[serde(default)]
    subject: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    exam_type: String,
    #[serde(default)]
    rooms: Vec<String>,
    #[serde(default)]
    text: String,
}

/// The entries of a JSON array that parse.
fn each<T: DeserializeOwned>(v: &Value) -> Vec<T> {
    v.as_array().into_iter().flatten().filter_map(|e| T::deserialize(e).ok()).collect()
}

fn names(elements: &[Element]) -> Vec<String> {
    elements.iter().map(|e| e.name.clone()).filter(|n| !n.is_empty()).collect()
}

pub fn build(upcoming: &Value, homework: &Value, exams: &Value) -> Agenda {
    let mut lessons: Vec<Slot> = each::<RawSlot>(upcoming)
        .into_iter()
        .map(|l| {
            let subject = l.su.first();
            let note = [l.lstext, l.subst_text, l.info].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>();
            Slot {
                date: l.date.0,
                start: l.start_time.0,
                end: l.end_time.0,
                subject: subject.map(|s| s.name.clone()).unwrap_or_default(),
                subject_long: subject.map(|s| s.longname.clone()).unwrap_or_default(),
                teachers: names(&l.te),
                rooms: names(&l.ro),
                cancelled: l.code.as_deref() == Some("cancelled"),
                changed: l.code.as_deref() == Some("irregular"),
                note: note.join(" · "),
            }
        })
        .collect();
    lessons.sort_by_key(|l| (l.date, l.start, l.cancelled));

    let subjects: HashMap<i64, String> =
        each::<RawHomeworkLesson>(&homework["lessons"]).into_iter().map(|l| (l.id, l.subject)).collect();
    let mut homework: Vec<Homework> = each::<RawHomework>(&homework["homeworks"])
        .into_iter()
        .map(|h| Homework {
            id: h.id,
            subject: subjects.get(&h.lesson_id).cloned().unwrap_or_default(),
            given: h.date.0,
            due: h.due_date.0,
            text: h.text,
            remark: h.remark,
            completed: h.completed,
        })
        .collect();
    homework.sort_by_key(|h| (h.due, h.id));

    let mut exams: Vec<Exam> = each::<RawExam>(exams)
        .into_iter()
        .map(|e| Exam {
            id: e.id,
            date: e.exam_date.0,
            start: e.start_time.0,
            end: e.end_time.0,
            subject: e.subject,
            name: e.name,
            kind: e.exam_type,
            rooms: e.rooms,
            text: e.text,
        })
        .collect();
    exams.sort_by_key(|e| (e.date, e.start));

    Agenda { lessons, homework, exams }
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;
    use serde_json::json;

    use super::*;

    #[test]
    fn reads_lessons_homework_and_exams_and_skips_broken_entries() {
        let upcoming = json!([
            {"date": 20261204, "startTime": 1000, "endTime": 1050, "su": [{"name": "M", "longname": "Mathe"}],
             "te": [{"name": "ABC"}], "ro": [{"name": "A101"}], "code": "cancelled", "lstext": "Ausfall"},
            {"date": 20261204, "startTime": 800, "endTime": 850, "su": [], "code": "irregular", "substText": "Ausflug"},
            {"date": "broken"},
        ]);
        let homework = json!({
            "homeworks": [{"id": 1, "lessonId": 7, "date": 20261201, "dueDate": 20261208, "text": "S. 12"}],
            "lessons": [{"id": 7, "subject": "E"}],
        });
        let exams = json!([{"id": 3, "examDate": 20261210, "startTime": 800, "endTime": 940, "subject": "D",
                            "examType": "SA", "rooms": ["B2"]}]);

        let a = build(&upcoming, &homework, &exams);

        assert_eq!(a.lessons.len(), 2);
        assert_eq!((a.lessons[0].start, a.lessons[0].changed, a.lessons[0].note.as_str()), (480, true, "Ausflug"));
        let m = &a.lessons[1];
        assert_eq!(
            (m.subject.as_str(), m.cancelled, m.teachers.clone(), m.rooms.clone()),
            ("M", true, vec!["ABC".into()], vec!["A101".into()])
        );
        assert_eq!((a.homework[0].subject.as_str(), a.homework[0].due), ("E", date(2026, 12, 8)));
        assert_eq!((a.exams[0].kind.as_str(), a.exams[0].end), ("SA", 580));
    }

    #[test]
    fn a_pull_without_them_has_an_empty_agenda() {
        let a = build(&Value::Null, &Value::Null, &Value::Null);
        assert!(a.lessons.is_empty() && a.homework.is_empty() && a.exams.is_empty());
    }
}
