//! Words of a query that narrow the search instead of being looked for (AI-written): `subject:Bio`, `kind:task`,
//! `from:Siller`, `after:1.11.2026` and `before:2026-11-30`.

use jiff::civil::Date;

use super::Kind;

#[derive(Default, Debug, PartialEq)]
pub struct Tags {
    /// A subject's name or one of its WebUntis codes, in any case.
    pub subject: Option<String>,
    pub kind: Option<Kind>,
    /// Part of the name of who put a file up.
    pub from: Option<String>,
    /// The first and the last day, both as `2026-11-03`.
    pub after: Option<String>,
    pub before: Option<String>,
}

impl Tags {
    pub fn any(&self) -> bool {
        *self != Self::default()
    }

    /// Only files and tasks carry an author and a date.
    pub fn of_items(&self) -> bool {
        self.from.is_some() || self.after.is_some() || self.before.is_some()
    }
}

/// The query's words without its tags, and the tags; a tag with a value it can't take stays a word.
pub fn split(q: &str) -> (String, Tags) {
    let mut tags = Tags::default();
    let mut words = vec![];
    for w in q.split_whitespace() {
        match w.split_once(':') {
            Some(("subject", v)) if !v.is_empty() => tags.subject = Some(v.to_owned()),
            Some(("from", v)) if !v.is_empty() => tags.from = Some(v.to_owned()),
            Some(("kind", v)) if kind(v).is_some() => tags.kind = kind(v),
            Some(("after", v)) if day(v).is_some() => tags.after = day(v),
            Some(("before", v)) if day(v).is_some() => tags.before = day(v),
            _ => words.push(w),
        }
    }
    (words.join(" "), tags)
}

fn kind(v: &str) -> Option<Kind> {
    Kind::ALL.into_iter().find(|k| serde_json::to_value(k).is_ok_and(|n| n == v.to_lowercase()))
}

/// `2026-11-03` or `3.11.2026`.
fn day(v: &str) -> Option<String> {
    let date = v.parse::<Date>().ok().or_else(|| {
        let mut parts = v.split('.').map(str::parse::<i16>);
        match (parts.next(), parts.next(), parts.next(), parts.next()) {
            (Some(Ok(d)), Some(Ok(m)), Some(Ok(y)), None) => Date::new(y, m.try_into().ok()?, d.try_into().ok()?).ok(),
            _ => None,
        }
    })?;
    Some(date.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_leave_the_words_and_bad_values_stay_words() {
        let (words, tags) = split("Zelle subject:bio kind:TASK from:Siller after:3.11.2026 before:2026-11-30");
        assert_eq!(words, "Zelle");
        assert_eq!(
            tags,
            Tags {
                subject: Some("bio".into()),
                kind: Some(Kind::Task),
                from: Some("Siller".into()),
                after: Some("2026-11-03".into()),
                before: Some("2026-11-30".into()),
            }
        );
        let (words, tags) = split("kind:mail after:31.2.2026 subject: 12:30");
        assert_eq!(words, "kind:mail after:31.2.2026 subject: 12:30");
        assert!(!tags.any());
    }
}
