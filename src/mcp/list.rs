//! `list` (AI-written): one tool for every kind, one line per item with the ref for the next call.

use std::fmt::Write;

use axum::http::request::Parts;
use futures_util::{StreamExt, stream};
use rmcp::{
    handler::server::{common::Extension, wrapper::Parameters},
    schemars::JsonSchema,
    tool, tool_router,
};
use serde::Deserialize;

use super::{
    Mcp, ToolResult, fail,
    refs::{Course, Ref},
    text::{chars, message_lines},
};
use crate::{file::FileId, oauth::Scope, prefs::Prefs, tasks::TaskState};

#[derive(Deserialize, JsonSchema, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Tasks,
    Courses,
    Chats,
    Messages,
    Files,
    Mail,
    People,
    Absences,
    Choices,
    Books,
}

impl Kind {
    fn scope(self) -> Scope {
        match self {
            Self::Tasks => Scope::Tasks,
            Self::Courses => Scope::Courses,
            Self::Chats => Scope::Chats,
            Self::Messages => Scope::Messages,
            Self::Files => Scope::Files,
            Self::Mail => Scope::Mail,
            Self::People => Scope::People,
            Self::Absences => Scope::Absences,
            Self::Choices => Scope::Choices,
            Self::Books => Scope::Books,
        }
    }
}

#[derive(Deserialize, JsonSchema, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Open,
    Unread,
    All,
}

#[derive(Deserialize, JsonSchema)]
pub struct List {
    kind: Kind,
    /// messages: a chat or channel ref; files: a channel or folder ref (both needed); tasks, choices: a course ref;
    /// mail: a folder (inbox, sentitems, drafts, archive; default inbox).
    #[serde(rename = "in")]
    within: Option<String>,
    /// Keeps names or titles containing it; for people and mail it is the search (people need one).
    query: Option<String>,
    /// tasks, absences: open (default) or all; chats, mail: unread or all (default).
    state: Option<State>,
    /// tasks (due), absences: from this day, YYYY-MM-DD.
    since: Option<String>,
    /// tasks (due), absences: up to this day, YYYY-MM-DD.
    until: Option<String>,
    /// The cursor from the end of the previous answer.
    cursor: Option<String>,
    /// Lines per answer: default 30, at most 100.
    limit: Option<u32>,
}

impl List {
    fn named(&self, name: &str) -> bool {
        self.query.as_deref().is_none_or(|q| name.to_lowercase().contains(&q.to_lowercase()))
    }

    /// Whether an ISO date or time is within `since` and `until`.
    fn within_days(&self, iso: Option<&str>) -> bool {
        let day = iso.map(|t| chars(t, 10));
        let after = self.since.as_deref().is_none_or(|s| day.is_some_and(|d| d >= s));
        let before = self.until.as_deref().is_none_or(|u| day.is_some_and(|d| d <= u));
        after && before
    }

    fn limit(&self) -> usize {
        self.limit.unwrap_or(30).clamp(1, 100) as usize
    }

    /// One page of lines that were all fetched at once; the cursor is the offset.
    fn page(&self, lines: Vec<String>, empty: &str) -> String {
        let start = self.cursor.as_deref().and_then(|c| c.parse().ok()).unwrap_or(0usize);
        let end = lines.len().min(start + self.limit());
        if start >= end {
            return empty.to_owned();
        }
        let mut out = lines[start..end].join("\n");
        if end < lines.len() {
            let _ = write!(out, "\n({} more: cursor={end})", lines.len() - end);
        }
        out
    }

    fn within_ref(&self) -> Result<Option<Ref>, String> {
        self.within.as_deref().map(str::parse).transpose()
    }
}

/// The services that failed while their part of a merged list was fetched.
fn failures(out: &mut String, failed: &[crate::error::ErrorBody]) {
    for f in failed {
        let _ = write!(out, "\n({} failed: {})", f.service.map_or("a service".into(), |s| format!("{s:?}")), f.detail);
    }
}

#[tool_router(router = list_tools, vis = "pub(crate)")]
impl Mcp {
    #[tool(
        description = "List items of one kind, one line each with the ref for read and the write tools.",
        annotations(read_only_hint = true)
    )]
    async fn list(&self, Extension(parts): Extension<Parts>, Parameters(p): Parameters<List>) -> ToolResult {
        self.need(&parts, p.kind.scope())?;
        let user = self.user(&parts)?;
        match p.kind {
            Kind::Tasks => {
                let course = match p.within_ref()? {
                    Some(Ref::Course(Course::Teams(id))) => Some(format!("teams:{id}")),
                    Some(Ref::Course(Course::Moodle(id))) => Some(format!("moodle:{id}")),
                    Some(_) => return Err("in: give a course ref".into()),
                    None => None,
                };
                let page = crate::tasks::list(&self.app, user).await.map_err(fail)?;
                let open = p.state.unwrap_or(State::Open) == State::Open;
                let lines = page
                    .items
                    .iter()
                    .filter(|t| !open || t.state == TaskState::Open)
                    .filter(|t| course.as_ref().is_none_or(|c| *c == t.course.id))
                    .filter(|t| p.named(&t.title) && p.within_days(t.due.as_deref()))
                    .map(|t| {
                        let due = t.due.as_deref().map_or("none".into(), |d| chars(d, 16).to_owned());
                        let hidden = if t.hidden { " (hidden)" } else { "" };
                        format!("- {}{hidden} [{:?}] {} due {due} ref=task:{}", t.title, t.state, t.course.name, t.id)
                    })
                    .collect();
                let mut out = p.page(lines, "No tasks.");
                failures(&mut out, &page.failed);
                Ok(out)
            }
            Kind::Courses => {
                let page = crate::courses::list(&self.app, user).await.map_err(fail)?;
                let mut lines = vec![];
                for c in page.items.iter().filter(|c| p.named(&c.name)) {
                    let hidden = if c.hidden { " (hidden)" } else { "" };
                    lines.push(format!("- {}{hidden} ref=course:{}", c.name, c.id));
                    let team = c.id.strip_prefix("teams:").unwrap_or_default();
                    for ch in c.channels.iter().flatten() {
                        lines.push(format!("  # {} ref=channel:{team}:{}", ch.name, ch.id));
                    }
                }
                let mut out = p.page(lines, "No courses.");
                failures(&mut out, &page.failed);
                Ok(out)
            }
            Kind::Chats => {
                let unread = p.state == Some(State::Unread);
                // The last message is a message: without that scope only the chats show.
                let previews = self.need(&parts, Scope::Messages).is_ok();
                let lines = self
                    .ms(&parts)
                    .await?
                    .chats()
                    .await
                    .map_err(fail)?
                    .into_iter()
                    .filter(|c| (!unread || c.unread) && p.named(&c.name))
                    .map(|c| {
                        let (time, who, text) = c.last.as_ref().map_or(("", "", ""), |l| {
                            let who = if l.mine { "me" } else { l.from.as_str() };
                            (chars(l.time.as_deref().unwrap_or_default(), 16), who, chars(&l.text, 120))
                        });
                        let unread = if c.unread { ", unread" } else { "" };
                        let line = format!("- {} [{}{unread}] ref=chat:{}", c.name, c.kind, c.id);
                        if previews { format!("{line}\n  {time} {who}: {text}") } else { line }
                    })
                    .collect();
                Ok(p.page(lines, "No chats."))
            }
            Kind::Messages => {
                let chat = p.within_ref()?.and_then(Ref::conversation).ok_or("in: give a chat or channel ref")?;
                let ms = self.ms(&parts).await?;
                let limit = p.limit();
                let mut msgs = vec![];
                let mut cursor = p.cursor.clone();
                while msgs.len() < limit {
                    let page = ms.messages(&chat, cursor.as_deref()).await.map_err(fail)?;
                    let empty = page.messages.is_empty();
                    msgs.splice(0..0, page.messages);
                    cursor = page.cursor;
                    if cursor.is_none() || empty {
                        break;
                    }
                }
                let shown = &msgs[msgs.len().saturating_sub(limit)..];
                let mut out = message_lines(&chat, shown);
                if out.is_empty() {
                    out = "No messages.".into();
                }
                if let Some(c) = cursor {
                    out = format!("(older: cursor={c})\n{out}");
                }
                Ok(out)
            }
            Kind::Files => {
                let ms = self.ms(&parts).await?;
                let (items, head) = match p.within_ref()? {
                    Some(Ref::Channel { team, channel }) => {
                        let d = ms.channel_folder(&team, &channel).await.map_err(fail)?;
                        (d.items, format!("{} ref=file:{}\n", d.name, d.id))
                    }
                    Some(Ref::File(FileId::Drive(drive, item))) => {
                        (ms.folder(&drive, &item).await.map_err(fail)?.items, String::new())
                    }
                    _ => return Err("in: give a channel or folder ref".into()),
                };
                let lines = items
                    .iter()
                    .filter(|i| p.named(&i.name))
                    .map(|i| {
                        let folder = if i.folder { "[folder] " } else { "" };
                        let modified = chars(i.modified.as_deref().unwrap_or_default(), 10);
                        format!("- {folder}{} {modified} ref=file:{}", i.name, i.id)
                    })
                    .collect();
                Ok(head + &p.page(lines, "Empty folder."))
            }
            Kind::Mail => {
                let folder = p.within.as_deref().unwrap_or("inbox");
                let unread = p.state == Some(State::Unread);
                let page = self
                    .ms(&parts)
                    .await?
                    .mails(
                        folder,
                        p.cursor.as_deref(),
                        unread,
                        p.query.as_deref().unwrap_or_default(),
                        p.limit() as u32,
                    )
                    .await
                    .map_err(fail)?;
                let mut out: Vec<String> = page
                    .messages
                    .iter()
                    .map(|m| {
                        let time = chars(m.time.as_deref().unwrap_or_default(), 16);
                        let flags = [(!m.read, "unread"), (m.attachments, "files"), (m.flagged, "flagged")];
                        let flags: Vec<_> = flags.iter().filter(|f| f.0).map(|f| f.1).collect();
                        let flags = if flags.is_empty() { String::new() } else { format!(" [{}]", flags.join(", ")) };
                        format!("- {time} {}: {}{flags} ref=mail:{}", m.from.name, m.subject, m.id)
                    })
                    .collect();
                if let Some(c) = page.cursor {
                    out.push(format!("(more: cursor={c})"));
                }
                Ok(if out.is_empty() { "No mail.".into() } else { out.join("\n") })
            }
            Kind::People => {
                let q = p.query.as_deref().filter(|q| q.chars().count() >= 2).ok_or("query: at least 2 characters")?;
                let lines = self
                    .ms(&parts)
                    .await?
                    .people(q)
                    .await
                    .map_err(fail)?
                    .into_iter()
                    .map(|x| {
                        let address = x.address.map(|a| format!(" <{a}>")).unwrap_or_default();
                        let chat = if x.user { "" } else { " (no chats)" };
                        format!("- {}{address}{chat} ref=person:{}", x.name, x.id)
                    })
                    .collect();
                Ok(p.page(lines, "Nobody found."))
            }
            Kind::Absences => {
                let Some(snap) = self.app.untis.snapshot(user).await.map_err(fail)? else {
                    return Ok("No absences synced yet: connect WebUntis on the website.".into());
                };
                let open = p.state.unwrap_or(State::Open) == State::Open;
                let lines = self
                    .app
                    .untis
                    .day_views(user, &snap)
                    .await
                    .map_err(fail)?
                    .into_iter()
                    .filter(|d| p.within_days(Some(&d.date.to_string())))
                    .filter(|d| !open || d.absences.iter().any(|a| !a.excused))
                    .map(|d| {
                        let units: Vec<&str> = d.absences.iter().flat_map(|a| &a.units).map(String::as_str).collect();
                        let excused = d.absences.iter().filter(|a| a.excused).count();
                        let reason = if d.reason.is_empty() { String::new() } else { format!(" reason: {}", d.reason) };
                        let (n, units) = (d.absences.len(), units.join(" "));
                        format!("- {} {n} absences, {excused} excused ({units}){reason}", d.date)
                    })
                    .collect();
                Ok(p.page(lines, "No absences."))
            }
            Kind::Choices => {
                let courses = match p.within_ref()? {
                    Some(Ref::Course(Course::Moodle(id))) => vec![id],
                    Some(_) => return Err("in: give a Moodle course ref".into()),
                    None => {
                        let prefs = Prefs::load(&self.app.db, user).await.map_err(fail)?;
                        let courses = self.app.moodle.courses(user, &prefs).await.map_err(fail)?;
                        courses.iter().filter_map(|c| c.id.strip_prefix("moodle:")?.parse().ok()).collect()
                    }
                };
                let details: Vec<_> = stream::iter(courses)
                    .map(|id| async move { (id, self.app.moodle.course(user, id).await) })
                    .buffered(4)
                    .collect()
                    .await;
                let mut lines = vec![];
                for (id, detail) in details {
                    let detail = detail.map_err(fail)?;
                    for m in detail.sections.iter().flat_map(|s| &s.modules) {
                        if m.kind == "choice" && p.named(&m.name) {
                            lines.push(format!("- {} ({}) ref=choice:{id}:{}", m.name, detail.name, m.cmid));
                        }
                    }
                }
                Ok(p.page(lines, "No choices."))
            }
            Kind::Books => {
                let shelf = self.app.books.shelf(user, false).await.map_err(fail)?;
                let lines = shelf
                    .books
                    .iter()
                    .filter(|b| p.named(&b.name))
                    .map(|b| format!("- {}{} ref=book:{}", b.name, if b.hidden { " (hidden)" } else { "" }, b.id))
                    .collect();
                Ok(p.page(lines, "No books."))
            }
        }
    }
}
