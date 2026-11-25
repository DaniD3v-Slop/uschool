//! `read` (AI-written): the details of one ref, as text.

use axum::http::request::Parts;
use rmcp::{
    handler::server::{common::Extension, wrapper::Parameters},
    schemars::JsonSchema,
    tool, tool_router,
};
use serde::Deserialize;

use super::{
    Mcp, ToolResult, fail,
    refs::{Course, Ref, Task},
    text::{chars, message_lines, plain},
};
use crate::{
    db::UserId,
    file::{self, FileId},
    microsoft::assignments::Resource,
    moodle::views::FileLink,
};

/// Files are read whole up to this size.
const MAX_FILE: usize = 4 << 20;

/// Characters per part of a long text.
const PART: usize = 20_000;

#[derive(Deserialize, JsonSchema)]
pub struct Read {
    /// A ref= from list or an earlier read.
    #[serde(rename = "ref")]
    target: String,
    /// books: the page (default: the contents); files: the part of a long text, from 1.
    page: Option<usize>,
}

/// One part of a long text, with a note how to get the next.
fn part(text: &str, page: usize) -> String {
    let mut cuts: Vec<usize> = text.char_indices().map(|(i, _)| i).step_by(PART).collect();
    cuts.push(text.len());
    let parts = cuts.len().saturating_sub(1).max(1);
    let page = page.clamp(1, parts);
    let shown = text.get(cuts[page - 1]..cuts.get(page).copied().unwrap_or(text.len())).unwrap_or_default();
    if parts == 1 { shown.to_owned() } else { format!("(part {page} of {parts}: page= for the others)\n{shown}") }
}

fn moodle_files(lines: &mut Vec<String>, title: &str, files: &[FileLink]) {
    if !files.is_empty() {
        lines.push(format!("## {title}"));
        lines.extend(files.iter().map(|f| format!("- {} ({}) ref=file:{}", f.name, f.mime, f.id)));
    }
}

fn teams_files(lines: &mut Vec<String>, title: &str, items: &[Resource], removable: bool) {
    if items.is_empty() {
        return;
    }
    lines.push(format!("## {title}"));
    for r in items {
        let mut line = format!("- {}", r.name);
        if let Some(id) = r.id.as_ref().filter(|_| removable) {
            line += &format!(" (file={id} for remove_file)");
        }
        match (&r.file, &r.url) {
            (Some(f), _) => line += &format!(" ref=file:{f}"),
            (None, Some(url)) => line += &format!(" {url}"),
            _ => {}
        }
        lines.push(line);
    }
}

#[tool_router(router = read_tools, vis = "pub(crate)")]
impl Mcp {
    #[tool(
        description = "Read one item by its ref: details, text, files and the refs inside.",
        annotations(read_only_hint = true)
    )]
    async fn read(&self, Extension(parts): Extension<Parts>, Parameters(p): Parameters<Read>) -> ToolResult {
        let target: Ref = p.target.parse()?;
        self.need(&parts, target.scope())?;
        let user = self.user(&parts)?;
        match target {
            Ref::Task(Task::Teams { class, id }) => self.teams_task(&parts, &class, &id).await,
            Ref::Task(Task::Moodle { course, cmid }) => self.moodle_task(user, course, cmid).await,
            Ref::Course(Course::Teams(id)) => {
                let teams = self.ms(&parts)?.teams().await.map_err(fail)?;
                let team = teams.iter().find(|t| t.id == id).ok_or("No such team")?;
                let mut lines = vec![format!("# {}", team.name)];
                lines.extend(team.channels().iter().map(|c| format!("- # {} ref=channel:{id}:{}", c.name, c.id)));
                Ok(lines.join("\n"))
            }
            Ref::Course(Course::Moodle(id)) => {
                let c = self.app.moodle.course(user, id).await.map_err(fail)?;
                let mut lines = vec![format!("# {}", c.name)];
                for s in &c.sections {
                    lines.push(format!("## {}", s.name));
                    let summary = plain(&s.summary);
                    if !summary.is_empty() {
                        lines.push(chars(&summary, 300).to_owned());
                    }
                    for m in &s.modules {
                        let r = match &*m.kind {
                            "assign" => format!(" ref=task:moodle:{id}:{}", m.cmid),
                            "choice" => format!(" ref=choice:{id}:{}", m.cmid),
                            "publication" => format!(" ref=publication:{}", m.cmid),
                            _ => String::new(),
                        };
                        let done = if m.done { " (done)" } else { "" };
                        lines.push(format!("- [{}] {}{done}{r}", m.kind, m.name));
                        lines.extend(m.files.iter().map(|f| format!("  - {} ref=file:{}", f.name, f.id)));
                        if let Some(link) = &m.link {
                            lines.push(format!("  - {link}"));
                        }
                    }
                }
                Ok(lines.join("\n"))
            }
            Ref::Chat(conv) | Ref::Channel { channel: conv, .. } => {
                let page = self.ms(&parts)?.messages(&conv, None).await.map_err(fail)?;
                let text = message_lines(&conv, &page.messages);
                let older = page.cursor.map(|c| format!("(older: list kind=messages in={} cursor={c})\n", p.target));
                Ok(older.unwrap_or_default() + if text.is_empty() { "No messages." } else { &text })
            }
            Ref::Message { chat, .. } => Err(format!("Messages are read with their chat: ref=chat:{chat}")),
            Ref::File(id) => self.file(user, id, p.page.unwrap_or(1)).await,
            Ref::Mail(id) => {
                let m = self.ms(&parts)?.mail(&id).await.map_err(fail)?;
                let s = &m.summary;
                let names = |a: &[crate::microsoft::mail::Address]| {
                    a.iter().map(|a| format!("{} <{}>", a.name, a.address)).collect::<Vec<_>>().join(", ")
                };
                let mut lines = vec![
                    format!("# {}", s.subject),
                    format!("From: {} <{}>", s.from.name, s.from.address),
                    format!("To: {}", names(&s.to)),
                ];
                if !m.cc.is_empty() {
                    lines.push(format!("Cc: {}", names(&m.cc)));
                }
                lines.push(format!("Time: {}", s.time.as_deref().unwrap_or_default()));
                lines.extend(["".into(), part(&plain(&m.html), p.page.unwrap_or(1))]);
                if !m.files.is_empty() {
                    lines.push("## Attachments".into());
                    lines.extend(m.files.iter().map(|f| format!("- {} ({})", f.name, f.kind)));
                }
                Ok(lines.join("\n"))
            }
            Ref::Person(_) => Err("People have nothing to read: send(to=person:…) writes to them".into()),
            Ref::Book(id) => {
                let book = self.app.books.book(user, id).map_err(fail)?;
                let Some(n) = p.page else {
                    let mut lines = vec![format!("# {} ({} pages, page= reads one)", book.title, book.pages.len())];
                    lines.extend(book.toc.iter().map(|t| format!("- {} page={}", t.title, t.page)));
                    return Ok(lines.join("\n"));
                };
                let text = self.app.books.page_text(user, id, n).map_err(fail)?;
                let label = book.pages.get(n.wrapping_sub(1)).map_or("", |p| p.label.as_str());
                Ok(format!("# {} page {n} ({label})\n{}", book.title, if text.is_empty() { "No text." } else { &text }))
            }
            Ref::Publication(cmid) => {
                let p = self.app.moodle.publication(user, cmid).await.map_err(fail)?;
                let mut lines = vec![if p.can_upload { "Takes uploads." } else { "Closed for uploads." }.to_owned()];
                if !p.own.is_empty() {
                    lines.push("## Mine".into());
                }
                for f in &p.own {
                    let state = if f.state.is_empty() { String::new() } else { format!(" ({})", f.state) };
                    lines.push(format!("- {}{state} (file={} for remove_file) ref=file:{}", f.name, f.name, f.id));
                }
                if !p.files.is_empty() {
                    lines.push("## Shared".into());
                }
                lines.extend(
                    p.files.iter().map(|f| format!("- {} by {} {} ref=file:{}", f.name, f.by, f.modified, f.id)),
                );
                Ok(lines.join("\n"))
            }
            Ref::Choice { course, cmid } => {
                let c = self.app.moodle.choice(user, cmid, course).await.map_err(fail)?;
                let mut lines = vec![format!("# {}", c.name)];
                let intro = plain(&c.intro);
                if !intro.is_empty() {
                    lines.push(intro);
                }
                let how = if c.multiple { "several options" } else { "one option" };
                let state = match () {
                    _ if !c.can_answer => format!("closed: {}", c.note),
                    _ if c.answered => format!("answered, may change ({how})"),
                    _ => format!("open ({how})"),
                };
                lines.push(state);
                for o in &c.options {
                    let mark = if o.checked { "x" } else { " " };
                    let count = match (o.count, o.max) {
                        (Some(n), Some(m)) if m > 0 => format!(" {n}/{m}"),
                        (Some(n), _) => format!(" {n}"),
                        _ => String::new(),
                    };
                    let full = if o.disabled { " (full)" } else { "" };
                    lines.push(format!("- [{mark}] {}{count}{full} option={}", o.text, o.id));
                }
                Ok(lines.join("\n"))
            }
        }
    }
}

impl Mcp {
    async fn teams_task(&self, parts: &Parts, class: &str, id: &str) -> ToolResult {
        let a = self.ms(parts)?.assignment(class, id).await.map_err(fail)?;
        let show = |v: &Option<String>| v.as_deref().map_or("none".to_owned(), |v| chars(v, 16).to_owned());
        let points = |p: Option<f64>| p.map_or("none".to_owned(), |p| p.to_string());
        let x = &a.assignment;
        let mut lines = vec![
            format!("# {}", x.title),
            format!("{} due {} closes {} points {}", x.class_name, show(&x.due), show(&x.closes), points(x.points)),
        ];
        if let Some(sub) = &a.submission {
            let state = sub.status.as_deref().unwrap_or("none");
            lines.push(format!("Mine: {state}, turned in {}, points {}", show(&sub.submitted), points(sub.points)));
        }
        if !a.instructions.is_empty() {
            lines.extend(["## Instructions".into(), plain(&a.instructions)]);
        }
        teams_files(&mut lines, "Material", &a.resources, false);
        if let Some(sub) = &a.submission {
            teams_files(&mut lines, "My work", &sub.resources, true);
            if !sub.feedback.is_empty() {
                lines.push("## Feedback".into());
                lines.extend(sub.feedback.iter().map(|f| plain(f)));
            }
        }
        Ok(lines.join("\n"))
    }

    async fn moodle_task(&self, user: UserId, course: i64, cmid: i64) -> ToolResult {
        let m = &self.app.moodle;
        let (raw, course_name) = m.find_assignment(user, cmid, course).await.map_err(fail)?;
        let a = m.describe_assignment(user, &raw, &course_name).await.map_err(fail)?;
        let show = |v: &Option<String>| v.as_deref().map_or("none".to_owned(), |v| chars(v, 16).to_owned());
        let mut lines = vec![
            format!("# {}", a.name),
            format!("{} opens {} due {} closes {}", a.course, show(&a.opens), show(&a.due), show(&a.cutoff)),
        ];
        let description = plain(&a.description);
        if !description.is_empty() {
            lines.extend(["## Instructions".into(), description]);
        }
        moodle_files(&mut lines, "Material", &a.attachments);
        if let Some(s) = &a.submission {
            let todo = if s.needs_submit { ", not turned in yet" } else { "" };
            lines.push(format!("## Mine: {}, {}{todo}", s.status, s.grading));
            lines.extend(
                s.files.iter().map(|f| format!("- {} (file={} for remove_file) ref=file:{}", f.name, f.name, f.id)),
            );
            let text = plain(&s.text);
            if !text.is_empty() {
                lines.push(text);
            }
        }
        if let Some(f) = &a.feedback {
            lines.push(format!("## Feedback: {}", f.grade));
            let comments = plain(&f.comments);
            if !comments.is_empty() {
                lines.push(comments);
            }
            moodle_files(&mut lines, "Feedback files", &f.files);
        }
        Ok(lines.join("\n"))
    }

    /// Text files as text, in parts; other types only by name until text extraction exists.
    async fn file(&self, user: UserId, id: FileId, page: usize) -> ToolResult {
        let mut f = file::open_file(&self.app, user, id).await.map_err(fail)?;
        let mime = file::essence(&f.mime);
        let html = matches!(&*mime, "text/html" | "application/xhtml+xml");
        let text = html || mime.starts_with("text/") || matches!(&*mime, "application/json" | "application/xml");
        if !text {
            return Ok(format!("{} ({mime}): only text files can be read here so far.", f.name));
        }
        let mut data = vec![];
        while let Some(chunk) = f.body.chunk().await.map_err(|e| fail(e.into()))? {
            data.extend_from_slice(&chunk);
            if data.len() > MAX_FILE {
                return Err(format!("{} is larger than {} MB", f.name, MAX_FILE >> 20));
            }
        }
        let body = String::from_utf8_lossy(&data);
        Ok(format!("# {}\n{}", f.name, part(&if html { plain(&body) } else { body.into_owned() }, page)))
    }
}
