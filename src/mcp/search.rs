//! `search` (AI-written): one line per hit with the ref to read it.

use axum::http::request::Parts;
use rmcp::{
    handler::server::{common::Extension, wrapper::Parameters},
    schemars::JsonSchema,
    tool, tool_router,
};
use serde::Deserialize;

use super::{
    Mcp, ToolResult, fail,
    refs::{Course, Ref},
};
use crate::{
    books::{MARK_OFF, MARK_ON},
    oauth::Scope,
    search::{self, Kind},
};

#[derive(Deserialize, JsonSchema, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
#[schemars(inline)]
pub enum SearchKind {
    File,
    Task,
    Book,
}

#[derive(Deserialize, JsonSchema)]
pub struct Search {
    query: String,
    /// Default all.
    kind: Option<SearchKind>,
    /// A course or book ref to search in.
    #[serde(rename = "in")]
    within: Option<String>,
    /// At most 50, default 10.
    limit: Option<usize>,
    /// From the previous answer.
    cursor: Option<usize>,
}

#[tool_router(router = search_tools, vis = "pub(crate)")]
impl Mcp {
    #[tool(
        description = "Search course files, assignments and book pages, best first. Tags: subject:X from:X after:/before:2026-11-03",
        annotations(read_only_hint = true)
    )]
    async fn search(&self, Extension(parts): Extension<Parts>, Parameters(p): Parameters<Search>) -> ToolResult {
        let user = self.user(&parts)?;
        let (mut course, mut book) = (None, None);
        match p.within.as_deref().map(str::parse).transpose()? {
            Some(Ref::Course(Course::Teams(t))) => course = Some(format!("teams:{t}")),
            Some(Ref::Course(Course::Moodle(c))) => course = Some(format!("moodle:{c}")),
            Some(Ref::Book(id)) => book = Some(id),
            Some(_) => return Err("in: give a course or book ref".into()),
            None => {}
        }
        let scope = |k| match k {
            Kind::File => Scope::Files,
            Kind::Task => Scope::Tasks,
            Kind::Book => Scope::Books,
        };
        let asked = match p.kind {
            Some(SearchKind::File) => vec![Kind::File],
            Some(SearchKind::Task) => vec![Kind::Task],
            Some(SearchKind::Book) => vec![Kind::Book],
            None => Kind::ALL.to_vec(),
        };
        // Without a kind, the granted ones.
        let kinds: Vec<Kind> = asked.iter().copied().filter(|&k| self.need(&parts, scope(k)).is_ok()).collect();
        if kinds.is_empty() {
            return self.need(&parts, scope(asked[0])).map(|()| String::new());
        }

        search::start(&self.app, user, true).await.map_err(fail)?;
        let query = search::Query {
            q: &p.query,
            kinds: &kinds,
            course: course.as_deref(),
            subject: None,
            book,
            limit: p.limit.unwrap_or(10).clamp(1, 50),
            offset: p.cursor.unwrap_or(0),
        };
        let found = self.app.search.find(&self.app.books, user, query).await.map_err(fail)?;

        let mut lines: Vec<String> = found
            .hits
            .iter()
            .map(|h| {
                let tags = [
                    (!h.place.is_empty()).then(|| h.place.clone()),
                    h.subject.as_ref().map(|s| format!("subject: {}", s.name)),
                    h.author.as_ref().map(|a| format!("from: {a}")),
                    h.modified.as_ref().map(|m| format!("changed {}", m.get(..10).unwrap_or(m))),
                ];
                let tags = tags.into_iter().flatten().collect::<Vec<_>>().join("; ");
                let tags = if tags.is_empty() { String::new() } else { format!(" ({tags})") };
                let mut line = match h.kind {
                    Kind::File => format!("- {}{tags} ref=file:{}", h.title, h.id),
                    Kind::Task => format!("- {}{tags} ref=task:{}", h.title, h.id),
                    Kind::Book => {
                        format!("- {} p. {}{tags} ref=book:{} page={}", h.title, h.at, h.id, h.page.unwrap_or(1))
                    }
                };
                if h.hidden {
                    line += " (hidden)";
                }
                if !h.snippet.is_empty() {
                    let at =
                        if h.kind != Kind::Book && !h.at.is_empty() { format!("{}: ", h.at) } else { String::new() };
                    line += &format!("\n  {at}{}", h.snippet.replace([MARK_ON, MARK_OFF], "**"));
                }
                line
            })
            .collect();
        if lines.is_empty() {
            lines.push("No hits.".into());
        }
        if let Some(next) = found.next {
            lines.push(format!("(more: cursor={next})"));
        }
        if found.syncing {
            lines.push("(the files are being indexed: search again in a minute for more)".into());
        }
        Ok(lines.join("\n"))
    }
}
