//! Reading the chat service's messages into the API's shapes (AI-written): their HTML, cards, files and recordings.

use std::sync::LazyLock;

use base64::Engine;
use regex::Regex;
use serde_json::Value;
use url::Url;

use super::{Action, AssignmentLink, Block, Card, File, Format, Message};
use crate::microsoft::{show, text};

fn regex(re: &str) -> Regex {
    Regex::new(re).expect("static regex")
}

static TAG: LazyLock<Regex> = LazyLock::new(|| regex(r"<[^>]+>"));
static SWIFT: LazyLock<Regex> = LazyLock::new(|| regex(r#"<Swift b64="([^"]+)""#));
static REC_TITLE: LazyLock<Regex> = LazyLock::new(|| regex(r"(?s)<Title>(.*?)</Title>"));
static REC_HREF: LazyLock<Regex> = LazyLock::new(|| regex(r#"<a href="([^"]+)">"#));
static REC_DURATION: LazyLock<Regex> = LazyLock::new(|| regex(r#"duration="(\d+):(\d+):(\d+)"#));

/// Assignments app id in Teams deep links.
const ASSIGNMENT_APP: &str = "66aeee93-507d-479a-a3ef-8f494af43945";

/// `8:orgid:<uuid>` or a contact URL ending in it gives `<uuid>`.
pub(super) fn oid(mri: &str) -> &str {
    mri.rsplit_once("8:orgid:").map_or("", |(_, id)| id)
}

fn unescape(s: &str) -> String {
    html_escape::decode_html_entities(s).into_owned()
}

fn chars(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

/// The first line of a message's text, for previews.
pub fn text_of(content: &str) -> String {
    let plain = unescape(&TAG.replace_all(content, " "));
    chars(plain.split('\n').next().unwrap_or_default().trim(), 200)
}

/// Only Teams' own media hosts (pasted images, stickers) go through the proxy.
pub fn media_allowed(url: &str) -> bool {
    Url::parse(url).is_ok_and(|u| {
        let host = u.host_str().unwrap_or_default();
        u.scheme() == "https" && (host.ends_with(".asyncgw.teams.microsoft.com") || host.ends_with(".asm.skype.com"))
    })
}

/// Teams deep link of the Assignments app to our own page.
fn assignment_target(url: &str) -> Option<AssignmentLink> {
    if !url.contains(ASSIGNMENT_APP) {
        return None;
    }
    let url = Url::parse(url).ok()?;
    let (_, context) = url.query_pairs().find(|(k, _)| k == "context")?;
    let context: Value = serde_json::from_str(&context).ok()?;
    let sub: Value = serde_json::from_str(context["subEntityId"].as_str()?).ok()?;
    let class = &sub["config"]["classes"][0];
    Some(AssignmentLink {
        class_id: class["id"].as_str()?.to_owned(),
        id: class["assignmentIds"][0].as_str()?.to_owned(),
    })
}

fn action(a: &Value) -> Option<Action> {
    let url = text(&a["url"]).or_else(|| text(&a["value"]))?;
    if !matches!(a["type"].as_str(), Some("Action.OpenUrl" | "openUrl")) || !url.starts_with("https://") {
        return None;
    }
    Some(Action {
        title: text(&a["title"]).unwrap_or("Open").to_owned(),
        url: url.to_owned(),
        assignment: assignment_target(url),
    })
}

fn block(text: String, size: &str, bold: bool, subtle: bool) -> Block {
    Block { text, size: size.to_owned(), bold, subtle }
}

/// Collects what can be shown from an Adaptive Card body: text, facts, images, buttons.
fn walk(node: &Value, out: &mut Card) {
    if let Value::Array(nodes) = node {
        return nodes.iter().for_each(|n| walk(n, out));
    }
    let Value::Object(map) = node else { return };

    let kind = node["type"].as_str().unwrap_or_default();
    let text = show(&node["text"]);
    match kind {
        "TextBlock" if !text.trim().is_empty() => {
            let size = node["size"].as_str().unwrap_or("default").to_lowercase();
            let bold = node["weight"].as_str().is_some_and(|w| w.eq_ignore_ascii_case("bolder"));
            let subtle = node["isSubtle"].as_bool().unwrap_or(false);
            out.blocks.push(block(text.trim().to_owned(), &size, bold, subtle));
        }
        "RichTextBlock" => {
            let inlines = node["inlines"].as_array().map(Vec::as_slice).unwrap_or_default();
            let text: String = inlines.iter().map(|i| if i.is_object() { show(&i["text"]) } else { show(i) }).collect();
            if !text.trim().is_empty() {
                out.blocks.push(block(text.trim().to_owned(), "default", false, false));
            }
        }
        "FactSet" => {
            for f in node["facts"].as_array().into_iter().flatten() {
                out.blocks.push(block(format!("{}: {}", show(&f["title"]), show(&f["value"])), "small", false, false));
            }
        }
        "Image" if node["url"].as_str().is_some_and(|u| u.starts_with("https://")) => {
            out.images.push(node["url"].as_str().unwrap_or_default().to_owned());
        }
        k if k.starts_with("Action.") => out.actions.extend(action(node)),
        _ => {}
    }

    for key in ["body", "items", "columns", "actions", "card"] {
        if let Some(child) = map.get(key) {
            walk(child, out);
        }
    }
    if map.get("selectAction").is_some_and(|a| !a.is_null()) {
        walk(&node["selectAction"], out);
    }
}

/// Cards carried base64-encoded in a `<Swift>` element.
fn cards(content: &str) -> Vec<Card> {
    let Some(b64) = SWIFT.captures(content).map(|c| c[1].to_owned()) else {
        return vec![];
    };
    let engine = base64::engine::GeneralPurpose::new(
        &base64::alphabet::STANDARD,
        base64::engine::GeneralPurposeConfig::new()
            .with_decode_padding_mode(base64::engine::DecodePaddingMode::Indifferent),
    );
    let Some(swift) = engine.decode(b64).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) else {
        return vec![];
    };

    let mut out = vec![];
    for att in swift["attachments"].as_array().into_iter().flatten() {
        let c = &att["content"];
        let mut card = Card::default();
        if att["contentType"].as_str().unwrap_or_default().ends_with("card.adaptive") {
            walk(&c["body"], &mut card);
            walk(&c["actions"], &mut card);
        } else {
            // Hero, thumbnail and O365 connector cards.
            for (key, size, bold) in
                [("title", "large", true), ("subtitle", "default", false), ("text", "default", false)]
            {
                if !c[key].is_null() && c[key] != "" {
                    let text = TAG.replace_all(&show(&c[key]), " ").trim().to_owned();
                    card.blocks.push(block(text, size, bold, key == "subtitle"));
                }
            }
            for img in c["images"].as_array().into_iter().flatten() {
                if let Some(url) = img["url"].as_str().filter(|u| u.starts_with("https://")) {
                    card.images.push(url.to_owned());
                }
            }
            card.actions.extend(c["buttons"].as_array().into_iter().flatten().filter_map(action));
        }
        if !card.blocks.is_empty() || !card.actions.is_empty() {
            out.push(card);
        }
    }
    out
}

fn files(props: &Value) -> Vec<File> {
    let parsed;
    let list = match &props["files"] {
        Value::String(s) => {
            parsed = serde_json::from_str::<Value>(s).unwrap_or_default();
            &parsed
        }
        v => v,
    };
    list.as_array()
        .into_iter()
        .flatten()
        .filter(|f| f.is_object())
        .map(|f| File {
            name: text(&f["fileName"]).or_else(|| text(&f["title"])).unwrap_or("File").to_owned(),
            url: text(&f["objectUrl"]).or_else(|| text(&f["fileInfo"]["fileUrl"])).map(str::to_owned),
            kind: f["fileType"].as_str().unwrap_or_default().to_lowercase(),
            size: f["fileSize"].as_u64().or_else(|| f["fileSize"].as_str()?.parse().ok()),
        })
        .collect()
}

/// A finished meeting recording as a file entry. Teams also posts interim chunks (empty link): those give None.
fn recording(content: &str) -> Option<File> {
    let href = REC_HREF.captures(content)?;
    let mut name = REC_TITLE.captures(content).map_or("Recording".to_owned(), |t| unescape(&t[1]).trim().to_owned());
    if let Some(d) = REC_DURATION.captures(content) {
        let n = |i: usize| d[i].parse::<u64>().unwrap_or(0);
        let (h, m, s) = (n(1), n(2), n(3));
        if h > 0 {
            name += &format!(" ({h}:{m:02}:{s:02})");
        } else if m > 0 || s > 0 {
            name += &format!(" ({m}:{s:02})");
        }
    }
    Some(File { name, url: Some(unescape(&href[1])), kind: "recording".to_owned(), size: None })
}

pub(super) fn preview(m: &Value) -> String {
    let content = m["content"].as_str().unwrap_or_default();
    match m["messagetype"].as_str() {
        Some("RichText/Media_CallRecording") => "Recording".to_owned(),
        Some("RichText/Media_Card") => {
            cards(content).first().and_then(|c| c.blocks.first()).map_or("Card".to_owned(), |b| chars(&b.text, 200))
        }
        _ => {
            let text = text_of(content);
            if !text.is_empty() {
                return text;
            }
            files(&m["properties"]).into_iter().next().map(|f| f.name).unwrap_or_default()
        }
    }
}

pub(super) fn message(m: &Value, my: &str) -> Option<Message> {
    let kind = m["messagetype"].as_str().unwrap_or_default();
    if !(kind.starts_with("RichText") || kind == "Text") || kind == "RichText/Media_CallTranscript" {
        return None;
    }

    let props = &m["properties"];
    let deleted = !props["deletetime"].is_null() && props["deletetime"] != "" && props["deletetime"] != 0;
    let content = m["content"].as_str().unwrap_or_default();
    let is_recording = kind == "RichText/Media_CallRecording";
    let is_card = kind == "RichText/Media_Card";
    let rich = kind.starts_with("RichText");
    let files = if is_recording {
        let rec = recording(content)?;
        if deleted {
            return None;
        }
        vec![rec]
    } else {
        files(props)
    };

    let from = m["from"].as_str().unwrap_or_default();
    Some(Message {
        id: show(&m["id"]),
        from_id: oid(from).to_owned(),
        from: m["imdisplayname"].as_str().unwrap_or_default().to_owned(),
        mine: oid(from) == my,
        time: m["composetime"].as_str().map(str::to_owned),
        html: if deleted || is_card || is_recording {
            String::new()
        } else if rich {
            ammonia::clean(content)
        } else {
            content.to_owned()
        },
        format: if rich { Format::Html } else { Format::Text },
        cards: if is_card { cards(content) } else { vec![] },
        files,
        edited: !props["edittime"].is_null() && props["edittime"] != "",
        deleted,
        subject: text(&props["subject"]).map(str::to_owned),
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn cards_from_adaptive_and_hero_attachments() {
        let link = format!(
            "https://teams.microsoft.com/l/entity/{ASSIGNMENT_APP}/classroom?context={}",
            percent_encoding::utf8_percent_encode(
                &json!({"subEntityId": json!({"config": {"classes": [{"id": "c1", "assignmentIds": ["a1"]}]}}).to_string()})
                    .to_string(),
                percent_encoding::NON_ALPHANUMERIC
            )
        );
        let swift = json!({"attachments": [
            {"contentType": "application/vnd.microsoft.card.adaptive", "content": {
                "body": [
                    {"type": "TextBlock", "text": " Hi ", "size": "Large", "weight": "Bolder"},
                    {"type": "TextBlock", "text": "  "},
                    {"type": "Container", "items": [{"type": "FactSet", "facts": [{"title": "Due", "value": 3}]}]},
                    {"type": "Image", "url": "http://insecure.example/x.png"},
                ],
                "actions": [{"type": "Action.OpenUrl", "title": "View", "url": link}],
            }},
            {"contentType": "application/vnd.microsoft.card.hero", "content": {
                "title": "<b>Title</b>", "subtitle": "Sub", "images": [{"url": "https://img.example/a.png"}],
                "buttons": [{"type": "openUrl", "value": "https://example.com"}, {"type": "imBack", "value": "x"}],
            }},
            {"contentType": "application/vnd.microsoft.card.adaptive", "content": {"body": []}},
        ]});
        let b64 = base64::engine::general_purpose::STANDARD.encode(swift.to_string());
        let out = serde_json::to_value(cards(&format!(r#"<URIObject><Swift b64="{b64}"/></URIObject>"#))).unwrap();
        assert_eq!(
            out,
            json!([
                {"blocks": [
                    {"text": "Hi", "size": "large", "bold": true, "subtle": false},
                    {"text": "Due: 3", "size": "small", "bold": false, "subtle": false},
                ], "images": [], "actions": [{"title": "View", "url": link, "assignment": {"classId": "c1", "id": "a1"}}]},
                {"blocks": [
                    {"text": "Title", "size": "large", "bold": true, "subtle": false},
                    {"text": "Sub", "size": "default", "bold": false, "subtle": true},
                ], "images": ["https://img.example/a.png"], "actions": [{"title": "Open", "url": "https://example.com", "assignment": null}]},
            ])
        );
    }

    #[test]
    fn message_html_is_sanitized() {
        let html = r#"<p onclick="x()">hi <a href="https://x.example/">link</a></p><script>bad()</script>"#;
        let m = message(&json!({"id": "1", "messagetype": "RichText/Html", "content": html}), "me").unwrap();
        assert_eq!(m.html, r#"<p>hi <a href="https://x.example/" rel="noopener noreferrer">link</a></p>"#);
    }

    #[test]
    fn recordings_files_and_previews() {
        let rec = r#"<URIObject><Title>Mathe &amp; Co</Title><a href="https://x.sharepoint.com/r?a=1&amp;b=2">link</a><OriginalName duration="0:05:07"/></URIObject>"#;
        let m = message(
            &json!({"id": "1", "messagetype": "RichText/Media_CallRecording", "content": rec, "from": "8:orgid:me"}),
            "me",
        )
        .unwrap();
        assert_eq!(
            serde_json::to_value(&m.files).unwrap(),
            json!([{"name": "Mathe & Co (5:07)", "url": "https://x.sharepoint.com/r?a=1&b=2", "type": "recording", "size": null}])
        );
        assert!(m.mine && m.html.is_empty());

        let interim = json!({"id": "2", "messagetype": "RichText/Media_CallRecording", "content": "<URIObject/>"});
        assert!(message(&interim, "me").is_none());
        assert!(message(&json!({"messagetype": "Control/Typing"}), "me").is_none());

        let with_file = json!({"messagetype": "RichText/Html", "content": "<p></p>", "properties": {"files": r#"[{"fileName": "A.PDF", "fileType": "PDF", "objectUrl": "https://x/a.pdf", "fileSize": 3}]"#}});
        assert_eq!(preview(&with_file), "A.PDF");
        assert_eq!(
            serde_json::to_value(files(&with_file["properties"])).unwrap(),
            json!([{"name": "A.PDF", "url": "https://x/a.pdf", "type": "pdf", "size": 3}])
        );
        assert_eq!(text_of("<p>Hallo&nbsp;&amp; tsch\u{fc}ss</p>\n<p>zweite</p>"), "Hallo\u{a0}& tsch\u{fc}ss");
    }

    #[test]
    fn media_only_from_teams_hosts() {
        assert!(media_allowed("https://eu-api.asm.skype.com/v1/objects/0-weu-d1/views/imgo"));
        assert!(media_allowed("https://eu-prod.asyncgw.teams.microsoft.com/v1/objects/x"));
        for url in [
            "http://eu-api.asm.skype.com/x",
            "https://evil.example/.asm.skype.com",
            "https://asm.skype.com.evil.example/x",
            "https://a.asm.skype.com@evil.example/",
        ] {
            assert!(!media_allowed(url), "{url}");
        }
    }
}
