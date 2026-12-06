//! Any WebUntis timetable by week (AI-written): the own one, or that of a class, teacher or room, live from the web
//! UI's week view. Entries WebUntis sends in an unexpected shape are left out.

use std::collections::HashMap;

use jiff::{ToSpan, civil::Date};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use utoipa::ToSchema;
use webuntis::{Error as UntisError, Session};

use super::model::{Minutes, UntisDate};

/// Whose timetable: `me` needs no id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
#[schema(as = untis::Kind)]
pub enum Kind {
    Me,
    Class,
    Teacher,
    Room,
}

/// What one live read asks WebUntis for.
pub enum Read {
    Elements,
    Week(Kind, i64, Date),
}

/// Runs a read on an open session; the caller logs out.
pub async fn read(s: &mut Session<'_>, what: Read, today: Date) -> Result<Value, UntisError> {
    Ok(match what {
        // a school may hide teachers or rooms: that list stays empty
        Read::Elements => json!({
            "classes": s.elements(1, today).await.unwrap_or_default(),
            "teachers": s.elements(2, today).await.unwrap_or_default(),
            "rooms": s.elements(4, today).await.unwrap_or_default(),
        }),
        Read::Week(kind, id, date) => {
            let (code, id) = match kind {
                Kind::Me => (if s.person_type == 0 { 5 } else { s.person_type }, s.person_id),
                Kind::Class => (1, id),
                Kind::Teacher => (2, id),
                Kind::Room => (4, id),
            };
            let mut week = s.week(code, id, date).await?;
            week["self"] = json!({"type": code, "id": id});
            week
        }
    })
}

#[derive(Serialize, Deserialize, ToSchema)]
#[schema(as = untis::Element)]
pub struct Element {
    pub id: i64,
    /// The short name, e.g. `4AHIF`, a teacher's code or a room number.
    pub name: String,
    /// The full name; the short one when WebUntis has none.
    pub long: String,
}

/// The timetables the user may open.
#[derive(Serialize, Deserialize, ToSchema)]
#[schema(as = untis::Elements)]
pub struct Elements {
    pub classes: Vec<Element>,
    pub teachers: Vec<Element>,
    pub rooms: Vec<Element>,
}

#[derive(Serialize, Deserialize, ToSchema)]
#[schema(as = untis::Week)]
pub struct Week {
    /// The opened timetable's name.
    pub name: String,
    #[schema(value_type = String, format = Date)]
    pub monday: Date,
    /// By date and start.
    pub lessons: Vec<Lesson>,
}

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = untis::Lesson)]
pub struct Lesson {
    #[schema(value_type = String, format = Date)]
    pub date: Date,
    /// Minutes since midnight.
    pub start: i32,
    pub end: i32,
    /// The WebUntis code, empty for events without a subject.
    pub subject: String,
    pub subject_long: String,
    pub classes: Vec<Ref>,
    pub teachers: Vec<Ref>,
    pub rooms: Vec<Ref>,
    pub state: State,
    /// WebUntis' texts on the lesson, joined.
    pub note: String,
}

/// A class, teacher or room of a lesson.
#[derive(Serialize, Deserialize, ToSchema)]
#[schema(as = untis::Ref)]
pub struct Ref {
    pub id: i64,
    pub name: String,
    pub long: String,
    /// The one this replaces, e.g. the regular teacher of a substitution.
    pub was: Option<String>,
}

#[derive(Serialize, Deserialize, ToSchema, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
#[schema(as = untis::LessonState)]
pub enum State {
    Normal,
    Cancelled,
    /// A substitution, room change or extra lesson.
    Changed,
    Exam,
    Event,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawElement {
    #[serde(rename = "type", default)]
    kind: i64,
    id: i64,
    name: Option<String>,
    long_name: Option<String>,
    displayname: Option<String>,
    forename: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawRef {
    #[serde(rename = "type")]
    kind: i64,
    id: i64,
    #[serde(default)]
    org_id: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawPeriod {
    date: UntisDate,
    start_time: Minutes,
    end_time: Minutes,
    #[serde(default)]
    elements: Vec<RawRef>,
    cell_state: Option<String>,
    lesson_text: Option<String>,
    period_text: Option<String>,
    subst_text: Option<String>,
    period_info: Option<String>,
    #[serde(default)]
    is: HashMap<String, Value>,
}

/// Each entry that parses, the rest left out.
fn each<T: DeserializeOwned>(v: &Value) -> Vec<T> {
    v.as_array().into_iter().flatten().filter_map(|x| serde_json::from_value(x.clone()).ok()).collect()
}

fn element(e: RawElement) -> Element {
    let name = e.name.unwrap_or_default();
    // a teacher's full name where the school shows it: forename and surname, else e.g. "Surname (CODE)"
    let full = e.forename.filter(|f| !f.trim().is_empty()).zip(e.long_name.clone()).map(|(f, l)| format!("{f} {l}"));
    let long =
        [full, e.displayname, e.long_name].into_iter().flatten().find(|s| !s.trim().is_empty()).unwrap_or(name.clone());
    Element { id: e.id, name, long }
}

fn list(v: &Value) -> Vec<Element> {
    let mut out: Vec<Element> = each::<RawElement>(v).into_iter().filter(|e| e.id > 0).map(element).collect();
    out.sort_by_key(|a| a.name.to_lowercase());
    out
}

pub fn elements(v: &Value) -> Elements {
    Elements { classes: list(&v["classes"]), teachers: list(&v["teachers"]), rooms: list(&v["rooms"]) }
}

fn state(p: &RawPeriod) -> State {
    let is = |k: &str| p.is.get(k).and_then(Value::as_bool).unwrap_or(false);
    match p.cell_state.as_deref().unwrap_or_default() {
        "CANCEL" | "FREE" => State::Cancelled,
        "EXAM" => State::Exam,
        "SUBSTITUTION" | "ROOMSUBSTITUTION" | "ADDITIONAL" | "SHIFT" => State::Changed,
        _ if is("cancelled") => State::Cancelled,
        _ if is("exam") => State::Exam,
        _ if is("event") => State::Event,
        _ if is("substitution") || is("roomSubstitution") || is("additional") => State::Changed,
        _ => State::Normal,
    }
}

pub fn week(v: &Value, date: Date) -> Week {
    let monday =
        date.checked_sub(i64::from(date.weekday().to_monday_zero_offset()).days()).expect("dates stay in range");
    let named: HashMap<(i64, i64), Element> =
        each::<RawElement>(&v["elements"]).into_iter().map(|e| ((e.kind, e.id), element(e))).collect();
    let own = (v["self"]["type"].as_i64().unwrap_or_default(), v["self"]["id"].as_i64().unwrap_or_default());

    let refs = |p: &RawPeriod, kind: i64| -> Vec<Ref> {
        p.elements
            .iter()
            .filter(|r| r.kind == kind)
            .map(|r| {
                let e = named.get(&(kind, r.id));
                let was = (r.org_id != 0 && r.org_id != r.id)
                    .then(|| named.get(&(kind, r.org_id)).map(|o| o.name.clone()))
                    .flatten();
                Ref {
                    id: r.id,
                    name: e.map(|e| e.name.clone()).unwrap_or_default(),
                    long: e.map(|e| e.long.clone()).unwrap_or_default(),
                    was,
                }
            })
            .collect()
    };

    let periods = v["elementPeriods"][own.1.to_string()].clone();
    let mut lessons: Vec<Lesson> = each::<RawPeriod>(&periods)
        .into_iter()
        .map(|p| {
            let subject = refs(&p, 3).into_iter().next();
            // Schools often put the same text in several of these fields.
            let mut note = Vec::new();
            for t in [&p.lesson_text, &p.period_text, &p.subst_text, &p.period_info].into_iter().flatten() {
                let t = t.trim();
                if !t.is_empty() && !note.contains(&t) {
                    note.push(t);
                }
            }
            let note = note.join(" · ");
            Lesson {
                date: p.date.0,
                start: p.start_time.0,
                end: p.end_time.0,
                subject: subject.as_ref().map(|s| s.name.clone()).unwrap_or_default(),
                subject_long: subject.map(|s| s.long).unwrap_or_default(),
                classes: refs(&p, 1),
                teachers: refs(&p, 2),
                rooms: refs(&p, 4),
                state: state(&p),
                note,
            }
        })
        .collect();
    lessons.sort_by(|a, b| (a.date, a.start, &a.subject).cmp(&(b.date, b.start, &b.subject)));

    let name = named.get(&own).map(|e| e.name.clone()).unwrap_or_default();
    Week { name, monday, lessons }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_week_names_its_lessons_and_marks_substitutions() {
        let v = json!({
            "self": {"type": 5, "id": 7},
            "elements": [
                {"type": 3, "id": 1, "name": "POS1", "longName": "Programmieren"},
                {"type": 2, "id": 2, "name": "ABC", "longName": "Muster"},
                {"type": 2, "id": 3, "name": "XYZ", "longName": "Beispiel"},
                {"type": 4, "id": 4, "name": "A101"}
            ],
            "elementPeriods": {"7": [
                {"date": 20261208, "startTime": 1000, "endTime": 1050, "cellState": "SUBSTITUTION",
                 "elements": [{"type": 3, "id": 1}, {"type": 2, "id": 3, "orgId": 2}, {"type": 4, "id": 4}],
                 "lessonText": "", "periodText": "Raum geändert", "substText": "Raum geändert "},
                {"date": 20261207, "startTime": 800, "endTime": 850, "cellState": "CANCEL",
                 "elements": [{"type": 3, "id": 1}]},
                {"date": "bad"}
            ]}
        });
        let w = week(&v, Date::constant(2026, 12, 9));
        assert_eq!(w.monday, Date::constant(2026, 12, 7));
        assert_eq!(w.lessons.len(), 2);
        assert_eq!(w.lessons[0].state, State::Cancelled);
        let sub = &w.lessons[1];
        assert_eq!((sub.start, sub.end, sub.subject.as_str()), (600, 650, "POS1"));
        assert_eq!(sub.teachers[0].name, "XYZ");
        assert_eq!(sub.teachers[0].was.as_deref(), Some("ABC"));
        assert_eq!(sub.rooms[0].long, "A101");
        assert_eq!(sub.note, "Raum geändert");
        assert_eq!(sub.state, State::Changed);
    }
}
