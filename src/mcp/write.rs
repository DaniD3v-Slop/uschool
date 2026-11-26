//! Write tools (AI-written): each changes the real school account (excuse only the local letter) and has its own
//! scope.

use axum::http::request::Parts;
use bytes::Bytes;
use futures_util::stream;
use rmcp::{
    handler::server::{common::Extension, wrapper::Parameters},
    schemars::JsonSchema,
    tool, tool_router,
};
use serde::Deserialize;
use tokio_util::io::ReaderStream;

use super::{
    Mcp, ToolResult, fail,
    refs::{Ref, Task},
};
use crate::{
    db::UserId,
    file,
    microsoft::mail::{Draft, Mode, paragraphs},
    oauth::Scope,
    untis::iso_date,
    uploads::{Taken, Uploads, file_name},
};

#[derive(Deserialize, JsonSchema)]
pub struct SendMessage {
    /// A chat, channel or person ref.
    to: String,
    text: String,
}

#[derive(Deserialize, JsonSchema)]
pub struct MailSend {
    /// Mail addresses.
    to: Vec<String>,
    /// Empty in a reply keeps the original's.
    #[serde(default)]
    subject: String,
    text: String,
    /// A mail ref to reply to.
    reply_to: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
pub struct Edit {
    /// One of the user's own messages.
    message: String,
    text: String,
}

#[derive(Deserialize, JsonSchema)]
pub struct Delete {
    message: String,
}

#[derive(Deserialize, JsonSchema)]
pub struct Upload {
    /// A task or publication ref.
    target: String,
    name: String,
    text: Option<String>,
    /// Or a file ref to copy.
    from: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
pub struct RemoveFile {
    /// A task or publication ref.
    target: String,
    /// A file= from read.
    file: String,
}

#[derive(Deserialize, JsonSchema)]
pub struct TaskRef {
    task: String,
}

#[derive(Deserialize, JsonSchema)]
pub struct Excuse {
    /// YYYY-MM-DD.
    day: String,
    reason: String,
}

#[derive(Deserialize, JsonSchema)]
pub struct Vote {
    choice: String,
    /// The option= ids; one unless the choice takes several.
    options: Vec<i64>,
}

fn message(r: &str) -> Result<(String, String), String> {
    match r.parse()? {
        Ref::Message { chat, id } => Ok((chat, id)),
        _ => Err("message: give a message ref".into()),
    }
}

/// Where a file goes: a task's own work or a Moodle publication.
enum Target {
    Task(Task),
    Publication(i64),
}

fn target(r: &str) -> Result<Target, String> {
    match r.parse()? {
        Ref::Task(t) => Ok(Target::Task(t)),
        Ref::Publication(cmid) => Ok(Target::Publication(cmid)),
        _ => Err("target: give a task or publication ref".into()),
    }
}

fn task(r: &str) -> Result<Task, String> {
    match r.parse()? {
        Ref::Task(t) => Ok(t),
        _ => Err("Give a task ref".into()),
    }
}

#[tool_router(router = write_tools, vis = "pub(crate)")]
impl Mcp {
    #[tool(
        description = "Send a Teams message as the user to a chat, channel or person.",
        annotations(read_only_hint = false, destructive_hint = false, open_world_hint = true)
    )]
    async fn send(&self, Extension(parts): Extension<Parts>, Parameters(p): Parameters<SendMessage>) -> ToolResult {
        let ms = self.ms(&parts).await?;
        let conv = match p.to.parse()? {
            Ref::Person(id) => ms.open_chat(&[id]).await.map_err(fail)?,
            to => to.conversation().ok_or("to: give a chat, channel or person ref")?,
        };
        ms.send(&conv, &p.text).await.map_err(fail)?;
        Ok(format!("Sent to ref=chat:{conv}."))
    }

    #[tool(
        description = "Send a mail as the user, new or as a reply.",
        annotations(read_only_hint = false, destructive_hint = false, open_world_hint = true)
    )]
    async fn mail_send(&self, Extension(parts): Extension<Parts>, Parameters(p): Parameters<MailSend>) -> ToolResult {
        let id = match p.reply_to.as_deref().map(str::parse).transpose()? {
            // A reply quotes the original, so it reads mail.
            Some(Ref::Mail(id)) => {
                self.need(&parts, Scope::Mail)?;
                Some(id)
            }
            Some(_) => return Err("reply_to: give a mail ref".into()),
            None => None,
        };
        let mode = if id.is_some() { Mode::Reply } else { Mode::New };
        let html = paragraphs(&p.text);
        let draft = Draft { mode, id, to: p.to, cc: vec![], subject: p.subject, html, files: &[] };
        self.ms(&parts).await?.compose(draft).await.map_err(fail)?;
        Ok("Sent.".into())
    }

    #[tool(
        description = "Replace the text of one of the user's own messages.",
        annotations(read_only_hint = false, destructive_hint = true, idempotent_hint = true, open_world_hint = true)
    )]
    async fn edit(&self, Extension(parts): Extension<Parts>, Parameters(p): Parameters<Edit>) -> ToolResult {
        let (chat, id) = message(&p.message)?;
        self.ms(&parts).await?.edit(&chat, &id, &p.text).await.map_err(fail)?;
        Ok("Edited.".into())
    }

    #[tool(
        description = "Delete one of the user's own messages for everyone.",
        annotations(read_only_hint = false, destructive_hint = true, idempotent_hint = true, open_world_hint = true)
    )]
    async fn delete(&self, Extension(parts): Extension<Parts>, Parameters(p): Parameters<Delete>) -> ToolResult {
        let (chat, id) = message(&p.message)?;
        self.ms(&parts).await?.delete(&chat, &id).await.map_err(fail)?;
        Ok("Deleted.".into())
    }

    #[tool(
        description = "Add a file to the user's work on a task or a Moodle publication; Moodle replaces a same-named one.",
        annotations(read_only_hint = false, destructive_hint = false, open_world_hint = true)
    )]
    async fn upload(&self, Extension(parts): Extension<Parts>, Parameters(p): Parameters<Upload>) -> ToolResult {
        let user = self.user(&parts)?;
        let to = target(&p.target)?;
        let name = file_name(&p.name).map_err(fail)?;
        let uploads = &self.app.uploads;
        let taken = match (p.text, p.from) {
            (Some(text), None) => {
                let mut t = uploads.spool(user, &name, stream::iter([Ok::<_, String>(Bytes::from(text))])).await;
                if let Ok(t) = &mut t {
                    t.kind = "text/plain; charset=utf-8".into();
                }
                t
            }
            (None, Some(from)) => {
                let Ref::File(id) = from.parse()? else { return Err("from: give a file ref".into()) };
                self.need(&parts, Scope::Files)?;
                let opened = file::open_file(&self.app, user, id).await.map_err(fail)?;
                uploads.spool(user, &name, opened.body.bytes_stream()).await
            }
            _ => return Err("Give either text or from".into()),
        }
        .map_err(fail)?;
        let done = self.put(user, &parts, to, &taken).await;
        Uploads::remove(std::slice::from_ref(&taken)).await;
        done?;
        Ok("Uploaded.".into())
    }

    #[tool(
        description = "Remove one of the user's files from a task or publication.",
        annotations(read_only_hint = false, destructive_hint = true, open_world_hint = true)
    )]
    async fn remove_file(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(p): Parameters<RemoveFile>,
    ) -> ToolResult {
        let user = self.user(&parts)?;
        let m = &self.app.moodle;
        match target(&p.target)? {
            Target::Task(Task::Teams { class, id }) => {
                self.ms(&parts).await?.remove_file(&class, &id, &p.file).await.map_err(fail)?;
            }
            Target::Task(Task::Moodle { course, cmid }) => {
                let (a, _) = m.find_assignment(user, cmid, course).await.map_err(fail)?;
                m.save_submission(user, &a, &[], &[p.file], None).await.map_err(fail)?;
            }
            Target::Publication(cmid) => m.change_publication(user, cmid, &[], &[p.file]).await.map_err(fail)?,
        }
        Ok("Removed.".into())
    }

    #[tool(
        description = "Turn in the user's work on a task, or undo the turn in when it is turned in.",
        annotations(read_only_hint = false, destructive_hint = true, open_world_hint = true)
    )]
    async fn toggle_turn_in(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(p): Parameters<TaskRef>,
    ) -> ToolResult {
        match task(&p.task)? {
            Task::Teams { class, id } => {
                let ms = self.ms(&parts).await?;
                let undo = ms.assignment(&class, &id).await.map_err(fail)?.can_undo == Some(true);
                ms.turn_in(&class, &id, undo).await.map_err(fail)?;
                Ok(if undo { "Turn in undone." } else { "Turned in." }.into())
            }
            Task::Moodle { course, cmid } => {
                let user = self.user(&parts)?;
                let m = &self.app.moodle;
                let (a, _) = m.find_assignment(user, cmid, course).await.map_err(fail)?;
                m.submit_for_grading(user, &a).await.map_err(fail)?;
                Ok("Turned in; on Moodle only the teacher can undo it.".into())
            }
        }
    }

    #[tool(
        description = "Set the user's reason for an absence day, used in the excuse letter they print.",
        annotations(read_only_hint = false, destructive_hint = false, idempotent_hint = true, open_world_hint = false)
    )]
    async fn excuse(&self, Extension(parts): Extension<Parts>, Parameters(p): Parameters<Excuse>) -> ToolResult {
        let day = iso_date(&p.day).ok_or("day: YYYY-MM-DD")?;
        self.app.untis.save_reason(self.user(&parts)?, day, p.reason).await.map_err(fail)?;
        Ok("Saved.".into())
    }

    #[tool(
        description = "Answer a Moodle choice, replacing an earlier answer.",
        annotations(read_only_hint = false, destructive_hint = true, idempotent_hint = true, open_world_hint = true)
    )]
    async fn vote(&self, Extension(parts): Extension<Parts>, Parameters(p): Parameters<Vote>) -> ToolResult {
        let Ref::Choice { course, cmid } = p.choice.parse()? else { return Err("choice: give a choice ref".into()) };
        self.app.moodle.answer_choice(self.user(&parts)?, cmid, course, p.options).await.map_err(fail)?;
        Ok("Voted.".into())
    }
}

impl Mcp {
    async fn put(&self, user: UserId, parts: &Parts, to: Target, file: &Taken) -> Result<(), String> {
        let m = &self.app.moodle;
        match to {
            Target::Task(Task::Teams { class, id }) => {
                let body = ReaderStream::new(tokio::fs::File::open(&file.path).await.map_err(|e| e.to_string())?);
                self.ms(parts).await?.upload(&class, &id, &file.name, file.size, body).await.map_err(fail)?;
            }
            Target::Task(Task::Moodle { course, cmid }) => {
                let (a, _) = m.find_assignment(user, cmid, course).await.map_err(fail)?;
                m.save_submission(user, &a, std::slice::from_ref(file), &[], None).await.map_err(fail)?;
            }
            Target::Publication(cmid) => {
                m.change_publication(user, cmid, std::slice::from_ref(file), &[]).await.map_err(fail)?
            }
        }
        Ok(())
    }
}
