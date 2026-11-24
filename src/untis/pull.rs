//! The pull behind the absence pages (AI-written): everything they need, in WebUntis' own JSON.

use jiff::civil::Date;
use serde_json::{Value, json};
use webuntis::{Error, Session};

use super::model::SchoolYear;

/// The school year up to `today`; dates stay YYYYMMDD, times HHMM.
pub async fn pull(s: &mut Session<'_>, today: Date, fetched_at: String) -> Result<Value, Error> {
    let schoolyear = s.rpc("getCurrentSchoolyear", json!({})).await?;
    let holidays = s.rpc("getHolidays", json!({})).await?;
    let timegrid = s.rpc("getTimegridUnits", json!({})).await?;

    let year: SchoolYear = serde_json::from_value(schoolyear.clone())
        .map_err(|_| Error::Failed("getCurrentSchoolyear: no school year".into()))?;
    let (start, end) = (year.start_date.0, year.end_date.0.min(today));
    let kind = if s.person_type == 0 { 5 } else { s.person_type };
    let lessons = s.timetable(s.person_id, kind, start, end).await?;
    let absences = s.absences(s.person_id, start, end).await?;

    // Real absences and lateness each; without them the model falls back to its own overlap logic.
    let (mut absence_times, mut lateness_times) = (Value::Null, Value::Null);
    if let Ok(a) = s.absence_times(s.person_id, start, end, false).await
        && let Ok(l) = s.absence_times(s.person_id, start, end, true).await
    {
        (absence_times, lateness_times) = (a, l);
    }
    let display_name = s.display_name().await.unwrap_or_default();

    Ok(json!({
        "fetchedAt": fetched_at,
        "personId": s.person_id,
        "klasseId": s.klasse_id,
        "displayName": display_name,
        "schoolyear": schoolyear,
        "holidays": holidays,
        "timegrid": timegrid,
        "lessons": lessons,
        "absences": absences,
        "absenceTimes": absence_times,
        "latenessTimes": lateness_times,
    }))
}
