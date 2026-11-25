//! Text for the model (AI-written): HTML as plain lines, messages one per line.

use std::sync::LazyLock;

use regex::Regex;

use crate::microsoft::chats::{Format, Message};

static HIDDEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<script\b.*?</script>|<style\b.*?</style>").expect("static regex"));
static BLOCK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)</?(p|div|br|li|tr|h[1-6]|blockquote)[^>]*>").expect("static regex"));
static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").expect("static regex"));
static BLANK_LINES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n{3,}").expect("static regex"));

/// HTML to readable text: block tags become line breaks, other tags, scripts and styles go.
pub fn plain(html: &str) -> String {
    let shown = HIDDEN.replace_all(html, "");
    let text = BLOCK.replace_all(&shown, "\n");
    let text = html_escape::decode_html_entities(&TAG.replace_all(&text, "")).into_owned();
    BLANK_LINES.replace_all(&text, "\n\n").trim().to_owned()
}

/// The first `n` characters.
pub fn chars(s: &str, n: usize) -> &str {
    s.char_indices().nth(n).map_or(s, |(i, _)| &s[..i])
}

/// Messages oldest first; the user's own carry the ref for edit and delete.
pub fn message_lines(chat: &str, msgs: &[Message]) -> String {
    let mut lines = vec![];
    for m in msgs.iter().filter(|m| !m.deleted) {
        let body = if m.format == Format::Html { plain(&m.html) } else { m.html.clone() };
        let time = chars(m.time.as_deref().unwrap_or_default(), 16);
        let who = if m.mine { format!("me (ref=message:{chat}:{})", m.id) } else { m.from.clone() };
        let mut parts = vec![format!("[{time}] {who}:")];
        if let Some(subject) = &m.subject {
            parts.push(format!("**{subject}**"));
        }
        if !body.is_empty() {
            parts.push(body);
        }
        for card in &m.cards {
            let blocks: Vec<&str> = card.blocks.iter().map(|b| b.text.as_str()).collect();
            parts.push(format!("[card] {}", blocks.join(" | ")));
            for a in card.actions.iter().filter_map(|a| a.assignment.as_ref()) {
                parts.push(format!("ref=task:teams:{}:{}", a.class_id, a.id));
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
    lines.join("\n")
}
