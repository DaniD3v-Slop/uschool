//! MCP tools for the Microsoft account (AI-written). Answers are plain text for the model, ids spelled out for the next
//! call.

use std::{fmt::Write, sync::LazyLock};

use axum::http::request::Parts;
use regex::Regex;
use rmcp::{
    handler::server::{common::Extension, wrapper::Parameters},
    schemars::JsonSchema,
    tool, tool_router,
};
use serde::Deserialize;

use crate::file::FileId;
use crate::mcp::{Mcp, ToolResult, fail};

static BLOCK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)</?(p|div|br|li|tr|h[1-6]|blockquote)[^>]*>").expect("static regex"));
static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").expect("static regex"));
static BLANK_LINES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n{3,}").expect("static regex"));

/// HTML to readable text: block tags become line breaks, other tags go.
pub fn plain(html: &str) -> String {
    let text = BLOCK.replace_all(html, "\n");
    let text = html_escape::decode_html_entities(&TAG.replace_all(&text, "")).into_owned();
    BLANK_LINES.replace_all(&text, "\n\n").trim().to_owned()
}

fn chars(s: &str, n: usize) -> &str {
    s.char_indices().nth(n).map_or(s, |(i, _)| &s[..i])
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Chat,
    Meeting,
    Channel,
}

#[derive(Deserialize, JsonSchema)]
pub struct ListChats {
    #[serde(default)]
    unread_only: bool,
    kind: Option<Kind>,
}

#[derive(Deserialize, JsonSchema)]
pub struct ReadMessages {
    chat_id: String,
    /// 1 to 200, default 40.
    limit: Option<u32>,
}

#[derive(Deserialize, JsonSchema)]
pub struct SendMessage {
    chat_id: String,
    text: String,
}

#[derive(Deserialize, JsonSchema)]
pub struct EditMessage {
    chat_id: String,
    /// The message_id read_messages shows on the user's own messages.
    message_id: String,
    text: String,
}

#[derive(Deserialize, JsonSchema)]
pub struct DeleteMessage {
    chat_id: String,
    message_id: String,
}

#[derive(Deserialize, JsonSchema)]
pub struct ListFiles {
    #[serde(default)]
    team_id: String,
    #[serde(default)]
    channel_id: String,
    #[serde(default)]
    folder_id: String,
}

#[derive(Deserialize, JsonSchema)]
pub struct ListAssignments {
    #[serde(default)]
    include_done: bool,
}

#[derive(Deserialize, JsonSchema)]
pub struct AssignmentRef {
    class_id: String,
    assignment_id: String,
}

#[derive(Deserialize, JsonSchema)]
pub struct AssignmentFile {
    class_id: String,
    assignment_id: String,
    resource_id: String,
}

#[tool_router(router = microsoft_tools, vis = "pub(crate)")]
impl Mcp {
    #[tool(
        description = "List chats, meeting chats and active channels with their last message, newest first. Use the id with read_messages.",
        annotations(read_only_hint = true)
    )]
    async fn list_chats(&self, Extension(parts): Extension<Parts>, Parameters(p): Parameters<ListChats>) -> ToolResult {
        let ms = self.ms(&parts)?;
        let mut out = String::new();
        for c in ms.chats().await.map_err(fail)? {
            let kind_matches = match p.kind {
                None => true,
                Some(Kind::Chat) => c.kind == "chat",
                Some(Kind::Meeting) => c.kind == "meeting",
                Some(Kind::Channel) => c.kind == "channel",
            };
            if (p.unread_only && !c.unread) || !kind_matches {
                continue;
            }
            let (time, who, text) = c.last.as_ref().map_or(("", "", ""), |l| {
                (
                    chars(l.time.as_deref().unwrap_or_default(), 16),
                    if l.mine { "me" } else { l.from.as_str() },
                    chars(&l.text, 160),
                )
            });
            let unread = if c.unread { ", UNREAD" } else { "" };
            let _ = writeln!(out, "- {} [{}{unread}] id={}\n  last {time} {who}: {text}", c.name, c.kind, c.id);
        }
        Ok(if out.is_empty() { "No chats.".to_owned() } else { out.trim_end().to_owned() })
    }

    #[tool(
        description = "Read the latest messages of a chat or channel (oldest first), including cards, attached files and assignment links. The user's own messages carry the message_id for edit_message and delete_message.",
        annotations(read_only_hint = true)
    )]
    async fn read_messages(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(p): Parameters<ReadMessages>,
    ) -> ToolResult {
        let ms = self.ms(&parts)?;
        let limit = p.limit.unwrap_or(40).clamp(1, 200) as usize;
        let mut msgs = vec![];
        let mut cursor = None;
        while msgs.len() < limit {
            let page = ms.messages(&p.chat_id, cursor.as_deref()).await.map_err(fail)?;
            let empty = page.messages.is_empty();
            msgs.splice(0..0, page.messages);
            cursor = page.cursor;
            if cursor.is_none() || empty {
                break;
            }
        }

        let mut lines = vec![];
        for m in &msgs[msgs.len().saturating_sub(limit)..] {
            if m.deleted {
                continue;
            }
            let body = if m.format == "html" { plain(&m.html) } else { m.html.clone() };
            let time = chars(m.time.as_deref().unwrap_or_default(), 16);
            let who = if m.mine { format!("me (message_id={})", m.id) } else { m.from.clone() };
            let mut parts = vec![format!("[{time}] {who}:")];
            if let Some(subject) = &m.subject {
                parts.push(format!("**{subject}**"));
            }
            if !body.is_empty() {
                parts.push(body);
            }
            for card in &m.cards {
                parts.push(format!(
                    "[card] {}",
                    card.blocks.iter().map(|b| b.text.as_str()).collect::<Vec<_>>().join(" | ")
                ));
                for a in card.actions.iter().filter_map(|a| a.assignment.as_ref()) {
                    parts.push(format!("  -> assignment class_id={} assignment_id={}", a.class_id, a.id));
                }
            }
            for f in &m.files {
                parts.push(match &f.url {
                    Some(url) => format!("[file] {} ({url})", f.name),
                    None => format!("[file] {}", f.name),
                });
            }
            lines.push(parts.join(" "));
        }
        Ok(if lines.is_empty() { "No messages.".to_owned() } else { lines.join("\n") })
    }

    #[tool(
        description = "Send a plain text message to a chat or channel as the user (real school account: only when the user asked for this exact message).",
        annotations(read_only_hint = false, destructive_hint = false, open_world_hint = true)
    )]
    async fn send_message(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(p): Parameters<SendMessage>,
    ) -> ToolResult {
        self.ms(&parts)?.send(&p.chat_id, &p.text).await.map_err(fail)?;
        Ok("Sent.".to_owned())
    }

    #[tool(
        description = "Replace the text of one of the user's own messages (real school account: only when the user asked for this exact change).",
        annotations(read_only_hint = false, destructive_hint = true, idempotent_hint = true, open_world_hint = true)
    )]
    async fn edit_message(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(p): Parameters<EditMessage>,
    ) -> ToolResult {
        self.ms(&parts)?.edit(&p.chat_id, &p.message_id, &p.text).await.map_err(fail)?;
        Ok("Edited.".to_owned())
    }

    #[tool(
        description = "Delete one of the user's own messages for everyone (real school account: only when the user asked for it).",
        annotations(read_only_hint = false, destructive_hint = true, idempotent_hint = true, open_world_hint = true)
    )]
    async fn delete_message(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(p): Parameters<DeleteMessage>,
    ) -> ToolResult {
        self.ms(&parts)?.delete(&p.chat_id, &p.message_id).await.map_err(fail)?;
        Ok("Deleted.".to_owned())
    }

    #[tool(
        description = "List the user's class teams with their channels (ids for read_messages and list_files).",
        annotations(read_only_hint = true)
    )]
    async fn list_teams(&self, Extension(parts): Extension<Parts>) -> ToolResult {
        let ms = self.ms(&parts)?;
        let mut out = String::new();
        for t in ms.teams().await.map_err(fail)? {
            let hidden = |h| if h { " (hidden)" } else { "" };
            let _ = writeln!(out, "- {}{} team_id={}", t.name, hidden(t.hidden), t.id);
            for c in t.channels() {
                let _ = writeln!(out, "  # {}{} channel_id={}", c.name, hidden(c.hidden), c.id);
            }
        }
        Ok(if out.is_empty() { "No teams.".to_owned() } else { out.trim_end().to_owned() })
    }

    #[tool(
        description = "List a channel's files (team_id + channel_id) or a subfolder (folder_id).",
        annotations(read_only_hint = true)
    )]
    async fn list_files(&self, Extension(parts): Extension<Parts>, Parameters(p): Parameters<ListFiles>) -> ToolResult {
        let ms = self.ms(&parts)?;
        let (items, head) = if !p.folder_id.is_empty() {
            let Ok(FileId::Drive(drive, item)) = FileId::try_from(p.folder_id) else {
                return Err("Bad arguments: bad folder_id".to_owned());
            };
            (ms.folder(&drive, &item).await.map_err(fail)?.items, String::new())
        } else if !p.team_id.is_empty() && !p.channel_id.is_empty() {
            let d = ms.channel_folder(&p.team_id, &p.channel_id).await.map_err(fail)?;
            let head = format!("Folder {} (folder_id={})\n", d.name, d.id);
            (d.items, head)
        } else {
            return Err("Bad arguments: give team_id + channel_id, or folder_id".to_owned());
        };

        let rows: Vec<String> = items
            .iter()
            .map(|i| {
                let folder = if i.folder { "[folder] " } else { "" };
                let key = if i.folder { "folder_id" } else { "file_id" };
                let modified = chars(i.modified.as_deref().unwrap_or("None"), 10);
                format!("- {folder}{}  {key}={}  modified {modified}", i.name, i.id)
            })
            .collect();
        Ok(head + &if rows.is_empty() { "Empty folder.".to_owned() } else { rows.join("\n") })
    }

    #[tool(
        description = "List assignments by due date; by default only open ones (not turned in, not closed, due within the last 60 days or later).",
        annotations(read_only_hint = true)
    )]
    async fn list_assignments(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(p): Parameters<ListAssignments>,
    ) -> ToolResult {
        let ms = self.ms(&parts)?;
        let format = |t: jiff::Timestamp| t.strftime("%Y-%m-%dT%H:%M:%SZ").to_string();
        let now = jiff::Timestamp::now();
        let stale = format(now - jiff::SignedDuration::from_hours(60 * 24));
        let now = format(now);

        let mut out = vec![];
        for a in ms.assignments().await.map_err(fail)? {
            let closed = a.closes.as_deref().is_some_and(|c| !c.is_empty() && c < now.as_str());
            let due = a.due.as_deref().filter(|d| !d.is_empty());
            // Open, like the app: not done, not closed, not abandoned more than 60 days ago.
            if !p.include_done && (a.done || closed || due.is_some_and(|d| d < stale.as_str())) {
                continue;
            }
            let state = match () {
                _ if a.done => "done",
                _ if closed => "closed",
                _ if due.is_some_and(|d| d < now.as_str()) => "LATE",
                _ => "open",
            };
            let class = if a.class_name.is_empty() { "?" } else { &a.class_name };
            out.push(format!(
                "- {} [{state}] class={class} due={}\n  class_id={} assignment_id={}",
                a.title,
                chars(a.due.as_deref().unwrap_or("None"), 16),
                a.class_id,
                a.id
            ));
        }
        Ok(if out.is_empty() { "Nothing open.".to_owned() } else { out.join("\n") })
    }

    #[tool(
        description = "Assignment details: instructions, material files (readable with read_file), own submission with resource ids of My work, feedback and points.",
        annotations(read_only_hint = true)
    )]
    async fn get_assignment(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(p): Parameters<AssignmentRef>,
    ) -> ToolResult {
        let ms = self.ms(&parts)?;
        let a = ms.assignment(&p.class_id, &p.assignment_id).await.map_err(fail)?;
        let show = |v: &Option<String>| v.clone().unwrap_or_else(|| "None".to_owned());
        let points = |v: &serde_json::Value| if v.is_null() { "None".to_owned() } else { super::show(v) };
        let x = &a.assignment;
        let mut lines = vec![
            format!("# {}", x.title),
            format!(
                "Class: {}  Due: {}  Closes: {}  Points: {}",
                x.class_name,
                show(&x.due),
                show(&x.closes),
                points(&x.points)
            ),
        ];
        if let Some(sub) = &a.submission {
            lines.push(format!(
                "My status: {}  submitted: {}  points: {}",
                show(&sub.status),
                show(&sub.submitted),
                points(&sub.points)
            ));
        }
        if !a.instructions.is_empty() {
            lines.extend(["".to_owned(), "## Instructions".to_owned(), plain(&a.instructions)]);
        }

        let files = |lines: &mut Vec<String>, title: &str, items: &[super::assignments::Resource]| {
            if items.is_empty() {
                return;
            }
            lines.extend([String::new(), format!("## {title}")]);
            for r in items {
                let mut line = format!("- {}", r.name);
                if let Some(id) = r.id.as_ref().filter(|_| title == "My work") {
                    let _ = write!(line, "  resource_id={id}");
                }
                if let Some(id) = r.file.as_ref().or(r.url.as_ref()) {
                    let _ = write!(line, "  {id}");
                }
                lines.push(line);
            }
        };
        files(&mut lines, "Material", &a.resources);
        if let Some(sub) = &a.submission {
            files(&mut lines, "My work", &sub.resources);
            if !sub.feedback.is_empty() {
                lines.extend([String::new(), "## Feedback".to_owned()]);
                lines.extend(sub.feedback.iter().map(|f| plain(f)));
            }
        }
        Ok(lines.join("\n"))
    }

    #[tool(
        description = "Teams assignment: remove a file from My work (resource_id from get_assignment). Only when the user asked for it.",
        annotations(read_only_hint = false, destructive_hint = true, open_world_hint = true)
    )]
    async fn remove_assignment_file(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(p): Parameters<AssignmentFile>,
    ) -> ToolResult {
        let ms = self.ms(&parts)?;
        ms.remove_file(&p.class_id, &p.assignment_id, &p.resource_id).await.map_err(fail)?;
        Ok("Removed.".to_owned())
    }

    #[tool(
        description = "Teams assignment: turn in My work for real (the teacher sees it). Only when the user clearly said to turn it in.",
        annotations(read_only_hint = false, destructive_hint = true, open_world_hint = true)
    )]
    async fn turn_in(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(p): Parameters<AssignmentRef>,
    ) -> ToolResult {
        let ms = self.ms(&parts)?;
        ms.turn_in(&p.class_id, &p.assignment_id, false).await.map_err(fail)?;
        Ok("Turned in.".to_owned())
    }

    #[tool(
        description = "Teams assignment: undo the turn in (back to editing). Only when the user asked for it.",
        annotations(read_only_hint = false, destructive_hint = true, open_world_hint = true)
    )]
    async fn undo_turn_in(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(p): Parameters<AssignmentRef>,
    ) -> ToolResult {
        let ms = self.ms(&parts)?;
        ms.turn_in(&p.class_id, &p.assignment_id, true).await.map_err(fail)?;
        Ok("Turn in undone.".to_owned())
    }
}
