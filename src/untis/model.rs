//! The absence model built from a raw WebUntis pull, attendance per subject and German formatting (AI-written).
//! Times are minutes since midnight. Lateness never counts as absent.

use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
};

use jiff::{ToSpan, civil::Date};
use serde::{Deserialize, Deserializer, Serialize};
use utoipa::ToSchema;

use super::agenda::{self, Agenda};

/// Fields WebUntis sends as null or leaves out read as their default.
fn or_default<'de, D: Deserializer<'de>, T: Default + Deserialize<'de>>(d: D) -> Result<T, D::Error> {
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

/// A WebUntis date (YYYYMMDD as a number).
#[derive(Debug, Clone, Copy)]
pub struct UntisDate(pub Date);

impl<'de> Deserialize<'de> for UntisDate {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let n = i32::deserialize(d)?;
        let date = Date::new((n / 10000) as i16, (n / 100 % 100) as i8, (n % 100) as i8)
            .map_err(|_| serde::de::Error::custom(format!("bad WebUntis date {n}")))?;
        Ok(Self(date))
    }
}

/// A WebUntis date as a number: 20261006.
pub use webuntis::date_number as untis_date;

/// A WebUntis time (HHMM as a number) in minutes since midnight.
#[derive(Debug, Clone, Copy)]
pub struct Minutes(pub i32);

impl<'de> Deserialize<'de> for Minutes {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let hhmm = i32::deserialize(d)?;
        Ok(Self(hhmm / 100 * 60 + hhmm % 100))
    }
}

// ---- the raw pull: only the fields the model reads ----

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Raw {
    pub fetched_at: String,
    #[serde(default, deserialize_with = "or_default")]
    pub klasse_id: i64,
    pub display_name: Option<String>,
    pub schoolyear: SchoolYear,
    #[serde(default, deserialize_with = "or_default")]
    pub holidays: Vec<Holiday>,
    #[serde(default, deserialize_with = "or_default")]
    pub timegrid: Vec<GridDay>,
    #[serde(default, deserialize_with = "or_default")]
    pub lessons: Vec<RawLesson>,
    #[serde(default, deserialize_with = "or_default")]
    pub absences: Vec<RawAbsence>,
    /// Absent when the school doesn't let students call the per-lesson view.
    #[serde(default)]
    pub absence_times: Option<Vec<Piece>>,
    #[serde(default)]
    pub lateness_times: Option<Vec<Piece>>,
    /// The coming two weeks, homework and exams; null when not pulled.
    #[serde(default)]
    pub upcoming: serde_json::Value,
    #[serde(default)]
    pub homework: serde_json::Value,
    #[serde(default)]
    pub exams: serde_json::Value,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SchoolYear {
    #[serde(default, deserialize_with = "or_default")]
    pub name: String,
    pub start_date: UntisDate,
    pub end_date: UntisDate,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Holiday {
    #[serde(default, deserialize_with = "or_default")]
    name: String,
    #[serde(default, deserialize_with = "or_default")]
    long_name: String,
    start_date: UntisDate,
    end_date: UntisDate,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GridDay {
    #[serde(default, deserialize_with = "or_default")]
    time_units: Vec<GridUnit>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GridUnit {
    #[serde(default, deserialize_with = "or_default")]
    name: String,
    start_time: Minutes,
    end_time: Minutes,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawLesson {
    date: UntisDate,
    start_time: Minutes,
    end_time: Minutes,
    #[serde(default, deserialize_with = "or_default")]
    su: Vec<Subject>,
    #[serde(default, deserialize_with = "or_default")]
    kl: Vec<Klasse>,
    code: Option<String>,
}

impl RawLesson {
    fn cancelled(&self) -> bool {
        self.code.as_deref() == Some("cancelled")
    }
}

#[derive(Deserialize)]
struct Subject {
    name: String,
    longname: Option<String>,
}

#[derive(Deserialize)]
struct Klasse {
    id: i64,
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawAbsence {
    id: i64,
    start_date: UntisDate,
    end_date: UntisDate,
    start_time: Minutes,
    end_time: Minutes,
    #[serde(default, deserialize_with = "or_default")]
    is_excused: bool,
    excuse_status: Option<String>,
    excuse: Option<Excuse>,
    #[serde(default, deserialize_with = "or_default")]
    reason: String,
    student_name: Option<String>,
}

impl RawAbsence {
    fn is_lateness(&self) -> bool {
        self.reason == "Verspätung"
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Excuse {
    excuse_status: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Piece {
    absence_id: i64,
    date: UntisDate,
    start_time: Minutes,
    end_time: Minutes,
    #[serde(default, deserialize_with = "or_default")]
    excused: bool,
    missed_mins: Option<i32>,
    klasse_name: Option<String>,
}

// ---- the model ----

pub struct Snapshot {
    pub fetched_at: String,
    pub name: String,
    pub klasse: String,
    pub schoolyear: Year,
    pub semesters: [Semester; 2],
    pub units: Vec<Unit>,
    pub lessons: Vec<Lesson>,
    pub parts: Vec<Part>,
    /// Newest day first, within a day by start.
    pub absences: Vec<Absence>,
    pub agenda: Agenda,
}

impl Snapshot {
    /// Every subject code of the year's lessons with its long name, by code.
    pub fn subjects(&self) -> Vec<(String, String)> {
        let mut codes: Vec<(String, String)> = self
            .lessons
            .iter()
            .filter(|l| !l.subject.is_empty())
            .map(|l| {
                (l.subject.clone(), if l.subject_long.is_empty() { l.subject.clone() } else { l.subject_long.clone() })
            })
            .collect();
        codes.sort();
        codes.dedup_by(|a, b| a.0 == b.0);
        codes
    }
}

pub struct Year {
    pub start: Date,
    pub end: Date,
}

#[derive(Serialize, ToSchema, Clone)]
#[schema(as = untis::Semester)]
pub struct Semester {
    pub name: &'static str,
    #[schema(value_type = String, format = Date)]
    pub start: Date,
    #[schema(value_type = String, format = Date)]
    pub end: Date,
}

/// One unit of the time grid (a Stunde).
pub struct Unit {
    name: String,
    start: i32,
    end: i32,
}

pub struct Lesson {
    pub date: Date,
    pub start: i32,
    pub end: i32,
    pub subject: String,
    subject_long: String,
    pub cancelled: bool,
}

/// The slice of an absence inside one lesson.
pub struct Part {
    absence_id: i64,
    date: Date,
    start: i32,
    end: i32,
    late: bool,
    excused: bool,
    minutes: i32,
}

#[derive(Serialize, ToSchema, Clone)]
#[serde(rename_all = "camelCase")]
#[schema(as = untis::Absence)]
pub struct Absence {
    pub id: i64,
    #[schema(value_type = String, format = Date)]
    pub date: Date,
    pub start: i32,
    pub end: i32,
    pub excused: bool,
    pub status: Option<String>,
    pub untis_reason: String,
    pub late: bool,
    pub late_minutes: i32,
    pub units: Vec<String>,
}

pub fn overlap(a0: i32, a1: i32, b0: i32, b1: i32) -> i32 {
    0.max(a1.min(b1) - a0.max(b0))
}

/// 0 = Sunday, like [`WEEKDAYS`].
pub fn weekday(d: Date) -> usize {
    d.weekday().to_sunday_zero_offset() as usize
}

pub const WEEKDAYS: [&str; 7] = ["So", "Mo", "Di", "Mi", "Do", "Fr", "Sa"];

fn add_days(d: Date, days: i64) -> Date {
    d.checked_add(days.days()).expect("dates stay in range")
}

/// Semester 1 ends before the Semesterferien, semester 2 starts after them.
pub fn semesters(raw: &Raw) -> [Semester; 2] {
    let (start, end) = (raw.schoolyear.start_date.0, raw.schoolyear.end_date.0);
    let found = raw.holidays.iter().find_map(|h| {
        let (h_start, h_end) = (h.start_date.0, h.end_date.0);
        let named = format!("{} {}", h.name, h.long_name).to_lowercase().contains("semester");
        (named && h_start > start && h_end < end).then_some((h_start, h_end))
    });
    let (brk_start, brk_end) = found.unwrap_or_else(|| {
        // Vienna: the first full week (Monday to Sunday) of February.
        let mut monday = Date::new(end.year(), 2, 1).expect("1 February");
        while weekday(monday) != 1 {
            monday = add_days(monday, 1);
        }
        (monday, add_days(monday, 6))
    });
    [
        Semester { name: "1. Semester", start, end: add_days(brk_start, -1) },
        Semester { name: "2. Semester", start: add_days(brk_end, 1), end },
    ]
}

/// The grid is the same every weekday at Spengergasse; the day with the most units counts.
fn time_units(raw: &Raw) -> Vec<Unit> {
    let Some(day) = raw.timegrid.iter().rev().max_by_key(|d| d.time_units.len()) else { return vec![] };
    day.time_units.iter().map(|u| Unit { name: u.name.clone(), start: u.start_time.0, end: u.end_time.0 }).collect()
}

/// Lessons with a subject (excursions and events have none and stay out of the stats), without duplicates.
fn lessons(raw: &Raw) -> Vec<Lesson> {
    let mut seen = HashSet::new();
    let mut out: Vec<Lesson> = raw
        .lessons
        .iter()
        .filter_map(|l| {
            let su = l.su.first()?;
            let key = (l.date.0, l.start_time.0, l.end_time.0, su.name.as_str(), l.cancelled());
            seen.insert(key).then(|| Lesson {
                date: l.date.0,
                start: l.start_time.0,
                end: l.end_time.0,
                subject: su.name.clone(),
                subject_long: su.longname.clone().filter(|n| !n.is_empty()).unwrap_or_else(|| su.name.clone()),
                cancelled: l.cancelled(),
            })
        })
        .collect();
    out.sort_by_key(|l| (l.date, l.start));
    out
}

fn part(t: &Piece, late: bool) -> Part {
    let (start, end) = (t.start_time.0, t.end_time.0);
    Part {
        absence_id: t.absence_id,
        date: t.date.0,
        start,
        end,
        late,
        excused: t.excused,
        minutes: t.missed_mins.unwrap_or(end - start),
    }
}

/// One absence on one day (WebUntis can return one absence spanning several days).
struct DayAbsence<'a> {
    date: Date,
    start: i32,
    end: i32,
    src: &'a RawAbsence,
}

fn absence_days<'a>(raw: &'a Raw, units: &[Unit]) -> Vec<DayAbsence<'a>> {
    let first = units.first().map_or(0, |u| u.start);
    let last = units.last().map_or(24 * 60, |u| u.end);
    let mut out = vec![];
    for a in &raw.absences {
        let (start, end) = (a.start_date.0, a.end_date.0);
        let mut d = start;
        while d <= end {
            if start == end || !matches!(weekday(d), 0 | 6) {
                out.push(DayAbsence {
                    date: d,
                    start: if d == start { a.start_time.0 } else { first },
                    end: if d == end { a.end_time.0 } else { last },
                    src: a,
                });
            }
            d = add_days(d, 1);
        }
    }
    out
}

/// Without the per-lesson view: an absence inside one unit that starts at its start and ends early is lateness.
fn guess_parts(days: &[DayAbsence], units: &[Unit]) -> Vec<Part> {
    let mut parts = vec![];
    for a in days {
        for u in units {
            let o = overlap(a.start, a.end, u.start, u.end);
            if o == 0 {
                continue;
            }
            let alone = units.iter().all(|x| std::ptr::eq(x, u) || overlap(a.start, a.end, x.start, x.end) == 0);
            let late = a.src.is_lateness() || (a.start <= u.start && u.start < a.end && a.end < u.end && alone);
            parts.push(Part {
                absence_id: a.src.id,
                date: a.date,
                start: a.start.max(u.start),
                end: a.end.min(u.end),
                late,
                excused: a.src.is_excused,
                minutes: o,
            });
        }
    }
    parts
}

pub fn build(raw: &Raw) -> Snapshot {
    let units = time_units(raw);
    let days = absence_days(raw, &units);
    let parts = match (&raw.absence_times, &raw.lateness_times) {
        (Some(absent), Some(late)) => {
            absent.iter().map(|t| part(t, false)).chain(late.iter().map(|t| part(t, true))).collect()
        }
        _ => guess_parts(&days, &units),
    };

    // Every timetable entry that took place, subject-less ones like a Lehrausgang included: they decide which
    // lesson numbers an absence is listed with.
    let slots: Vec<_> =
        raw.lessons.iter().filter(|l| !l.cancelled()).map(|l| (l.date.0, l.start_time.0, l.end_time.0)).collect();

    let mut absences: Vec<Absence> = days
        .iter()
        .map(|a| {
            let src = a.src;
            let own: Vec<&Part> = parts.iter().filter(|p| p.absence_id == src.id && p.date == a.date).collect();
            let day_slots: Vec<_> = slots.iter().filter(|s| s.0 == a.date).collect();
            let touched: Vec<&Unit> = units
                .iter()
                .filter(|u| {
                    overlap(a.start, a.end, u.start, u.end) > 0
                        && (day_slots.is_empty() || day_slots.iter().any(|s| overlap(s.1, s.2, u.start, u.end) > 0))
                })
                .collect();
            let status = src
                .excuse_status
                .clone()
                .filter(|s| !s.is_empty())
                .or_else(|| src.excuse.as_ref()?.excuse_status.clone().filter(|s| !s.is_empty()));
            Absence {
                id: src.id,
                date: a.date,
                // Only the time that overlaps actual lessons (school may start later than the absence entry).
                start: touched.first().map_or(a.start, |u| a.start.max(u.start)),
                end: touched.last().map_or(a.end, |u| a.end.min(u.end)),
                excused: src.is_excused,
                status,
                untis_reason: src.reason.clone(),
                late: if own.is_empty() { src.is_lateness() } else { own.iter().all(|p| p.late) },
                late_minutes: own.iter().filter(|p| p.late).map(|p| p.minutes).sum(),
                units: touched.iter().map(|u| u.name.clone()).collect(),
            }
        })
        .collect();
    absences.sort_by_key(|a| (Reverse(a.date), a.start));

    let klasse = raw
        .lessons
        .iter()
        .flat_map(|l| &l.kl)
        .find(|k| k.id == raw.klasse_id)
        .map(|k| k.name.clone())
        .or_else(|| raw.absence_times.as_ref()?.first()?.klasse_name.clone())
        .unwrap_or_default();
    let name = raw
        .display_name
        .clone()
        .filter(|n| !n.is_empty())
        .or_else(|| raw.absences.first()?.student_name.clone())
        .unwrap_or_default();

    Snapshot {
        fetched_at: raw.fetched_at.clone(),
        name,
        klasse,
        schoolyear: Year { start: raw.schoolyear.start_date.0, end: raw.schoolyear.end_date.0 },
        semesters: semesters(raw),
        lessons: lessons(raw),
        units,
        parts,
        absences,
        agenda: agenda::build(&raw.upcoming, &raw.homework, &raw.exams),
    }
}

/// Absences grouped per day, newest day first (the order of `Snapshot::absences`).
pub fn group_days(absences: &[Absence]) -> Vec<(Date, Vec<&Absence>)> {
    let mut out: Vec<(Date, Vec<&Absence>)> = vec![];
    for a in absences {
        match out.last_mut() {
            Some((d, list)) if *d == a.date => list.push(a),
            _ => out.push((a.date, vec![a])),
        }
    }
    out
}

// ---- attendance per subject, counted in time-grid units (Stunden) ----

#[derive(Serialize, ToSchema, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[schema(as = untis::Stats)]
pub struct Stats {
    pub subject: String,
    pub subject_long: String,
    pub held: u32,
    pub excused: u32,
    pub unexcused: u32,
    pub present: u32,
    /// Present share in percent, None when nothing was held.
    pub percent: Option<f64>,
}

impl Stats {
    fn new(subject: String, subject_long: String) -> Self {
        Self { subject, subject_long, held: 0, excused: 0, unexcused: 0, present: 0, percent: None }
    }

    fn finish(&mut self) {
        self.present = self.held - self.excused - self.unexcused;
        self.percent = (self.held > 0).then(|| f64::from(self.present) / f64::from(self.held) * 100.0);
    }
}

/// Units a lesson covers (a double lesson covers two); one unit for odd times.
fn lesson_units(l: &Lesson, units: &[Unit]) -> Vec<(i32, i32)> {
    let covered: Vec<_> = units
        .iter()
        .filter(|u| overlap(l.start, l.end, u.start, u.end) * 2 >= u.end - u.start)
        .map(|u| (l.start.max(u.start), l.end.min(u.end)))
        .collect();
    if covered.is_empty() { vec![(l.start, l.end)] } else { covered }
}

/// Worst attendance first, then by subject.
fn finish(mut rows: Vec<Stats>) -> Vec<Stats> {
    rows.iter_mut().for_each(Stats::finish);
    rows.sort_by(|a, b| {
        let key = |s: &Stats| s.percent.unwrap_or(101.0);
        key(a).total_cmp(&key(b)).then_with(|| a.subject.to_lowercase().cmp(&b.subject.to_lowercase()))
    });
    rows
}

/// Now in Vienna: the date and minutes since midnight.
#[derive(Clone, Copy)]
pub struct Now {
    pub date: Date,
    pub minutes: i32,
}

pub fn subject_stats(snap: &Snapshot, start: Date, end: Date, now: Now) -> Vec<Stats> {
    let absent: Vec<&Part> = snap.parts.iter().filter(|p| !p.late).collect();
    let mut order = vec![];
    let mut by_subject: HashMap<&str, Stats> = HashMap::new();
    for l in &snap.lessons {
        if l.cancelled || l.date < start || l.date > end {
            continue;
        }
        if l.date > now.date || (l.date == now.date && l.end > now.minutes) {
            continue; // not held yet
        }
        let s = by_subject.entry(&l.subject).or_insert_with(|| {
            order.push(l.subject.as_str());
            Stats::new(l.subject.clone(), l.subject_long.clone())
        });
        for (u_start, u_end) in lesson_units(l, &snap.units) {
            s.held += 1;
            // Absent when at least half of the unit is covered by a (non-late) absence slice.
            let hit: Vec<&&Part> =
                absent.iter().filter(|p| p.date == l.date && overlap(p.start, p.end, u_start, u_end) > 0).collect();
            let missed: i32 = hit.iter().map(|p| overlap(p.start, p.end, u_start, u_end)).sum();
            if missed * 2 >= u_end - u_start {
                if hit.iter().all(|p| p.excused) {
                    s.excused += 1;
                } else {
                    s.unexcused += 1;
                }
            }
        }
    }
    finish(order.into_iter().map(|s| by_subject.remove(s).expect("ordered subject")).collect())
}

pub fn total_stats(stats: &[Stats]) -> Stats {
    let mut t = Stats::new("Gesamt".into(), "Alle Fächer".into());
    for s in stats {
        t.held += s.held;
        t.excused += s.excused;
        t.unexcused += s.unexcused;
    }
    t.finish();
    t
}

#[derive(Serialize, Deserialize, ToSchema, Clone, Debug, PartialEq)]
#[schema(as = untis::Group)]
pub struct Group {
    pub name: String,
    pub subjects: Vec<String>,
}

/// Merges the stats of grouped subjects (BWM = BWM1 + BWM2) into one row per group.
pub fn group_stats(stats: Vec<Stats>, groups: &[Group]) -> Vec<Stats> {
    let group_of: HashMap<&str, &Group> =
        groups.iter().flat_map(|g| g.subjects.iter().map(move |s| (s.as_str(), g))).collect();
    let known: HashSet<String> = stats.iter().map(|s| s.subject.clone()).collect();
    let mut merged: HashMap<&str, usize> = HashMap::new();
    let mut out: Vec<Stats> = vec![];
    for s in stats {
        let Some(g) = group_of.get(s.subject.as_str()) else {
            out.push(s);
            continue;
        };
        if let Some(&i) = merged.get(g.name.as_str()) {
            out[i].held += s.held;
            out[i].excused += s.excused;
            out[i].unexcused += s.unexcused;
        } else {
            let long = g.subjects.iter().filter(|x| known.contains(*x)).cloned().collect::<Vec<_>>().join(" + ");
            merged.insert(&g.name, out.len());
            out.push(Stats { subject: g.name.clone(), subject_long: long, ..s });
        }
    }
    finish(out)
}

// ---- German formatting for the letter and the MCP output ----

pub fn format_date(d: Date) -> String {
    d.strftime("%d.%m.%Y").to_string()
}

pub fn format_day(d: Date) -> String {
    format!("{}, {}", WEEKDAYS[weekday(d)], format_date(d))
}

pub fn format_time(minutes: i32) -> String {
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

pub fn format_range(start: i32, end: i32) -> String {
    format!("{} bis {}", format_time(start), format_time(end))
}

/// `["3","4","5","7"]` gives "3. bis 5., 7. Stunde"; `["2"]` gives "2. Stunde".
pub fn format_units(units: &[String]) -> String {
    if units.is_empty() {
        return String::new();
    }
    let Ok(nums) = units.iter().map(|u| u.parse::<i64>()).collect::<Result<Vec<_>, _>>() else {
        return format!("{} Stunde", units.join(", "));
    };
    let mut runs: Vec<(i64, i64)> = vec![];
    for n in nums {
        match runs.last_mut() {
            Some(run) if n == run.1 + 1 => run.1 = n,
            _ => runs.push((n, n)),
        }
    }
    let runs: Vec<String> =
        runs.iter().map(|&(a, b)| if a == b { format!("{a}.") } else { format!("{a}. bis {b}.") }).collect();
    format!("{} Stunde", runs.join(", "))
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;
    use serde_json::{Value, json};

    use super::*;

    fn lesson(day: i32, start: i32, end: i32, su: &str, code: Option<&str>) -> Value {
        json!({"id": 0, "date": day, "startTime": start, "endTime": end, "kl": [{"id": 7, "name": "5XHIF"}],
               "su": [{"id": 1, "name": su, "longname": format!("{su} lang")}], "code": code})
    }

    fn absence(id: i64, day: i32, start: i32, end: i32, excused: bool, reason: &str) -> Value {
        json!({"id": id, "startDate": day, "endDate": day, "startTime": start, "endTime": end, "isExcused": excused,
               "excuseStatus": if excused { Some("entschuldigt") } else { None }, "reason": reason})
    }

    fn piece(id: i64, day: i32, start: i32, end: i32, excused: bool) -> Value {
        let mins = |t: i32| t / 100 * 60 + t % 100;
        json!({"absenceId": id, "date": day, "startTime": start, "endTime": end, "excused": excused,
               "missedMins": mins(end) - mins(start)})
    }

    /// A small made-up pull; `over` replaces top-level fields.
    fn raw(over: Value) -> Raw {
        let grid = json!([
            {"name": "1", "startTime": 800, "endTime": 850},
            {"name": "2", "startTime": 850, "endTime": 940},
            {"name": "3", "startTime": 955, "endTime": 1045},
            {"name": "4", "startTime": 1045, "endTime": 1135},
        ]);
        let mut v = json!({
            "fetchedAt": "2026-10-06T08:00:00Z",
            "personId": 1,
            "klasseId": 7,
            "displayName": "Test Person",
            "schoolyear": {"id": 1, "name": "2026/2027", "startDate": 20260907, "endDate": 20270704},
            "holidays": [{"id": 1, "name": "Ferien4", "longName": "Semesterferien", "startDate": 20270201, "endDate": 20270207}],
            "timegrid": [{"day": 2, "timeUnits": grid}],
            "lessons": [
                lesson(20260928, 800, 850, "AM", None),
                lesson(20260928, 850, 940, "AM", None),
                lesson(20260928, 955, 1045, "D", None),
                lesson(20260928, 1045, 1135, "D", Some("cancelled")),
                lesson(20260929, 800, 940, "POS", None),
                lesson(20260929, 955, 1045, "D", None),
            ],
            "absences": [absence(10, 20260928, 800, 940, true, "Krankheit"), absence(11, 20260929, 955, 1007, false, "Verspätung")],
            "absenceTimes": [piece(10, 20260928, 800, 850, true), piece(10, 20260928, 850, 940, true)],
            "latenessTimes": [piece(11, 20260929, 955, 1007, false)],
        });
        for (k, x) in over.as_object().expect("object") {
            v[k] = x.clone();
        }
        serde_json::from_value(v).expect("raw pull")
    }

    const NOW: Now = Now { date: date(2026, 10, 6), minutes: 12 * 60 };

    fn year(snap: &Snapshot) -> Vec<Stats> {
        subject_stats(snap, date(2026, 9, 7), date(2027, 7, 4), NOW)
    }

    #[test]
    fn semesters_split_at_the_semesterferien() {
        let [s1, s2] = semesters(&raw(json!({})));
        assert_eq!((s1.start, s1.end), (date(2026, 9, 7), date(2027, 1, 31)));
        assert_eq!((s2.start, s2.end), (date(2027, 2, 8), date(2027, 7, 4)));
    }

    #[test]
    fn semesters_fall_back_to_the_first_full_week_of_february() {
        // 1 February 2027 is a Monday.
        let [s1, s2] = semesters(&raw(json!({"holidays": []})));
        assert_eq!((s1.end, s2.start), (date(2027, 1, 31), date(2027, 2, 8)));
    }

    #[test]
    fn snapshot_reads_name_class_lateness_and_lesson_numbers() {
        let snap = build(&raw(json!({})));
        assert_eq!((snap.name.as_str(), snap.klasse.as_str()), ("Test Person", "5XHIF"));
        let [late, sick] = &snap.absences[..] else { panic!("two absences") };
        assert_eq!(
            (late.date, late.late, late.late_minutes, &late.units[..]),
            (date(2026, 9, 29), true, 12, &["3".to_owned()][..])
        );
        assert_eq!((sick.date, sick.late, sick.excused), (date(2026, 9, 28), false, true));
        assert_eq!((&sick.units[..], sick.untis_reason.as_str()), (&["1".to_owned(), "2".to_owned()][..], "Krankheit"));
        let days: Vec<Date> = group_days(&snap.absences).iter().map(|d| d.0).collect();
        assert_eq!(days, [date(2026, 9, 29), date(2026, 9, 28)]);
    }

    #[test]
    fn multi_day_absences_split_per_weekday() {
        let mut long = absence(20, 20261002, 955, 1135, false, "");
        long["endDate"] = json!(20261005);
        let snap = build(&raw(json!({"absences": [long], "absenceTimes": [], "latenessTimes": []})));
        let got: Vec<_> = snap.absences.iter().map(|a| (a.date, a.start, a.end)).collect();
        assert_eq!(got, [(date(2026, 10, 5), 480, 695), (date(2026, 10, 2), 595, 695)]);
    }

    #[test]
    fn lateness_is_guessed_without_the_per_lesson_view() {
        let over = json!({"absenceTimes": null, "latenessTimes": null, "absences": [absence(30, 20260928, 800, 812, false, "")]});
        let snap = build(&raw(over));
        assert!(snap.absences[0].late && snap.parts.iter().all(|p| p.late));
    }

    #[test]
    fn subject_stats_count_units() {
        let snap = build(&raw(json!({})));
        let rows = year(&snap);
        let by = |s: &str| rows.iter().find(|r| r.subject == s).expect("subject").clone();
        // Excused absences per subject, cancelled lessons skipped.
        let am = by("AM");
        assert_eq!((am.held, am.excused, am.unexcused, am.percent), (2, 2, 0, Some(0.0)));
        let d = by("D");
        assert_eq!((d.held, d.excused, d.percent), (2, 0, Some(100.0)));
        // A double lesson is two units, lateness is not an absence.
        assert_eq!((by("POS").held, by("POS").present), (2, 2));
        let total = total_stats(&rows);
        assert_eq!((total.held, total.excused, total.unexcused), (6, 2, 0));
        // Lessons that have not happened yet don't count.
        let early =
            subject_stats(&snap, date(2026, 9, 7), date(2027, 7, 4), Now { date: date(2026, 9, 28), minutes: 9 * 60 });
        assert_eq!(early.iter().find(|s| s.subject == "AM").expect("AM").held, 1);
        let one_day = subject_stats(&snap, date(2026, 9, 29), date(2026, 9, 29), NOW);
        let mut names: Vec<_> = one_day.iter().map(|s| s.subject.as_str()).collect();
        names.sort();
        assert_eq!(names, ["D", "POS"]);
    }

    #[test]
    fn grouped_subjects_merge_into_one_row() {
        let rows = year(&build(&raw(json!({}))));
        let before = total_stats(&rows);
        let groups = [Group { name: "AMD".into(), subjects: vec!["AM".into(), "D".into(), "X".into()] }];
        let grouped = group_stats(rows, &groups);
        let amd = grouped.iter().find(|s| s.subject == "AMD").expect("group row");
        assert_eq!(
            (amd.subject_long.as_str(), amd.held, amd.excused, amd.present, amd.percent),
            ("AM + D", 4, 2, 2, Some(50.0))
        );
        assert!(!grouped.iter().any(|s| s.subject == "AM" || s.subject == "D"));
        assert_eq!(total_stats(&grouped), before);
    }

    #[test]
    fn german_formats() {
        assert_eq!(format_units(&["2".into()]), "2. Stunde");
        assert_eq!(format_units(&["1".into(), "2".into(), "3".into(), "5".into()]), "1. bis 3., 5. Stunde");
        assert_eq!(format_units(&[]), "");
        assert_eq!(format_day(date(2026, 10, 6)), "Di, 06.10.2026");
    }
}
