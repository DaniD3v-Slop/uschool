//! Refs (AI-written): the MCP's ids are `{kind}:{API v1 id}`, so a tool knows what it got and which scope it needs.

use std::str::FromStr;

use crate::{file::FileId, oauth::Scope};

pub enum Ref {
    /// `task:teams:{class}:{assignment}` or `task:moodle:{course}:{cmid}`.
    Task(Task),
    /// `course:teams:{team}` or `course:moodle:{course}`.
    Course(Course),
    /// `channel:{team}:{channel}`: messages like a chat, files like a folder.
    Channel {
        team: String,
        channel: String,
    },
    Chat(String),
    /// `message:{chat}:{id}`.
    Message {
        chat: String,
        id: String,
    },
    /// `file:{file id}`, folders too.
    File(FileId),
    Mail(String),
    Person(String),
    Book(i64),
    /// `choice:{course}:{cmid}`.
    Choice {
        course: i64,
        cmid: i64,
    },
    /// `publication:{cmid}`: a Moodle folder the whole course shares.
    Publication(i64),
}

pub enum Task {
    Teams { class: String, id: String },
    Moodle { course: i64, cmid: i64 },
}

pub enum Course {
    Teams(String),
    Moodle(i64),
}

impl Ref {
    /// The read scope that shows this ref.
    pub fn scope(&self) -> Scope {
        match self {
            Self::Task(_) => Scope::Tasks,
            Self::Course(_) | Self::Publication(_) => Scope::Courses,
            Self::Chat(_) | Self::Channel { .. } | Self::Message { .. } => Scope::Messages,
            Self::File(_) => Scope::Files,
            Self::Mail(_) => Scope::Mail,
            Self::Person(_) => Scope::People,
            Self::Book(_) => Scope::Books,
            Self::Choice { .. } => Scope::Choices,
        }
    }

    /// The chat service's id for a chat or channel.
    pub fn conversation(self) -> Option<String> {
        match self {
            Self::Chat(id) | Self::Channel { channel: id, .. } => Some(id),
            _ => None,
        }
    }
}

impl FromStr for Ref {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        let bad = || format!("Unknown ref {s:?}: use a ref= from list or read");
        let (kind, rest) = s.split_once(':').filter(|(_, r)| !r.is_empty()).ok_or_else(bad)?;
        let numbers = |r| pair(r).and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)));
        let parsed = match kind {
            "task" => match rest.split_once(':') {
                Some(("teams", r)) => pair(r).map(|(c, a)| Task::Teams { class: c.into(), id: a.into() }),
                Some(("moodle", r)) => numbers(r).map(|(course, cmid)| Task::Moodle { course, cmid }),
                _ => None,
            }
            .map(Self::Task),
            "course" => match rest.split_once(':') {
                Some(("teams", t)) if !t.is_empty() => Some(Course::Teams(t.into())),
                Some(("moodle", c)) => c.parse().ok().map(Course::Moodle),
                _ => None,
            }
            .map(Self::Course),
            "channel" => pair(rest).map(|(t, c)| Self::Channel { team: t.into(), channel: c.into() }),
            "chat" => Some(Self::Chat(rest.into())),
            "message" => rest
                .rsplit_once(':')
                .filter(|(c, i)| !c.is_empty() && !i.is_empty())
                .map(|(c, i)| Self::Message { chat: c.into(), id: i.into() }),
            "file" => FileId::try_from(rest.to_owned()).ok().map(Self::File),
            "mail" => Some(Self::Mail(rest.into())),
            "person" => Some(Self::Person(rest.into())),
            "book" => rest.parse().ok().map(Self::Book),
            "choice" => numbers(rest).map(|(course, cmid)| Self::Choice { course, cmid }),
            "publication" => rest.parse().ok().map(Self::Publication),
            _ => None,
        };
        parsed.ok_or_else(bad)
    }
}

/// Two non-empty parts split at the first colon.
fn pair(r: &str) -> Option<(&str, &str)> {
    r.split_once(':').filter(|(a, b)| !a.is_empty() && !b.is_empty())
}

#[cfg(test)]
mod tests {
    use super::{Course, Ref, Task};

    #[test]
    fn refs_name_their_kind() {
        let r = |s: &str| s.parse::<Ref>();
        assert!(
            matches!(r("task:teams:c1:a1"), Ok(Ref::Task(Task::Teams { class, id })) if class == "c1" && id == "a1")
        );
        assert!(matches!(r("task:moodle:12:345"), Ok(Ref::Task(Task::Moodle { course: 12, cmid: 345 }))));
        assert!(matches!(r("course:moodle:12"), Ok(Ref::Course(Course::Moodle(12)))));
        assert!(
            matches!(r("message:19:a@thread.v2:17"), Ok(Ref::Message { chat, id }) if chat == "19:a@thread.v2" && id == "17")
        );
        assert!(
            matches!(r("channel:t1:19:c@thread.tacv2"), Ok(Ref::Channel { team, channel }) if team == "t1" && channel == "19:c@thread.tacv2")
        );
        for bad in ["", "task", "task:", "task:moodle:x:1", "file:nope", "course:teams:", "book:1a", "x:1"] {
            assert!(r(bad).is_err(), "{bad}");
        }
    }
}
