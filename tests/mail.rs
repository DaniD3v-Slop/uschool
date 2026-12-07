//! Mail routes against a mocked Graph, no real mailbox (AI-written).

mod common;

use common::{
    body, body_json, header as res_header, json,
    ms::{connected, tokens},
    upload,
};
use serde_json::{Value, json};
use wiremock::{
    Mock, MockServer, Request as Seen, ResponseTemplate,
    matchers::{method, path, path_regex, query_param},
};

async fn mailbox() -> (MockServer, common::Server) {
    let mock = MockServer::start().await;
    tokens(&mock).await;
    let s = connected(&mock, Some("rt")).await;
    // Anything not mocked more specifically succeeds empty.
    Mock::given(path_regex("^/graph/me/"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .with_priority(10)
        .mount(&mock)
        .await;
    (mock, s)
}

async fn answer(mock: &MockServer, verb: &str, p: &str, status: u16, body: Value) {
    Mock::given(method(verb))
        .and(path(p))
        .respond_with(ResponseTemplate::new(status).set_body_json(body))
        .mount(mock)
        .await;
}

/// Method and path of every call to Graph's messages.
async fn calls(mock: &MockServer) -> Vec<(String, String)> {
    let seen = mock.received_requests().await.unwrap();
    seen.iter()
        .filter(|r| r.url.path().starts_with("/graph/me/messages"))
        .map(|r| (r.method.to_string(), r.url.path().trim_start_matches("/graph").to_owned()))
        .collect()
}

async fn sent_json(mock: &MockServer, p: &str) -> Value {
    let seen = mock.received_requests().await.unwrap();
    serde_json::from_slice(&seen.iter().find(|r| r.url.path() == p).unwrap().body).unwrap()
}

fn compose(body: Value) -> axum::http::Request<axum::body::Body> {
    json("POST", "/api/v1/microsoft/mail/compose", body)
}

#[tokio::test]
async fn a_reply_patches_the_draft_and_sends_it() {
    let (mock, s) = mailbox().await;
    let draft = json!({"id": "draft1", "body": {"contentType": "html", "content": "<html><body><hr>q</body></html>"}});
    answer(&mock, "POST", "/graph/me/messages/abcdefghijk/createReplyAll", 200, draft).await;

    let file = upload(&s, "f.txt", "text/plain", b"hi".to_vec()).await;
    let reply = json!({
        "mode": "replyAll", "id": "abcdefghijk", "to": ["a@b.at"], "cc": ["c@d.at"], "html": "<div>x</div>",
        "files": [file],
    });
    let res = s.send(compose(reply.clone())).await;
    assert_eq!(res.status(), 204);

    let expected = [
        ("POST", "/me/messages/abcdefghijk/createReplyAll"),
        ("PATCH", "/me/messages/draft1"),
        ("POST", "/me/messages/draft1/attachments"),
        ("POST", "/me/messages/draft1/send"),
    ];
    assert_eq!(calls(&mock).await, expected.map(|(m, p)| (m.to_owned(), p.to_owned())));

    let patch = sent_json(&mock, "/graph/me/messages/draft1").await;
    assert_eq!(patch["body"]["content"], "<html><body><div>x</div><hr>q</body></html>");
    assert_eq!(patch["toRecipients"], json!([{"emailAddress": {"address": "a@b.at"}}]));
    assert_eq!(patch["ccRecipients"], json!([{"emailAddress": {"address": "c@d.at"}}]));
    assert!(patch.get("subject").is_none());
    let attached = sent_json(&mock, "/graph/me/messages/draft1/attachments").await;
    assert_eq!(
        (&attached["name"], &attached["contentType"], &attached["contentBytes"]),
        (&json!("f.txt"), &json!("text/plain"), &json!("aGk="))
    );

    let seen = mock.received_requests().await.unwrap();
    let send = seen.iter().find(|r| r.url.path() == "/graph/me/messages/draft1/send").unwrap();
    assert_eq!(send.headers.get("content-length").unwrap(), "0");

    // A sent mail's uploads are gone.
    assert_eq!(s.send(compose(reply)).await.status(), 400);
}

#[tokio::test]
async fn a_failed_send_deletes_the_draft() {
    let (mock, s) = mailbox().await;
    answer(&mock, "POST", "/graph/me/messages", 201, json!({"id": "d2"})).await;
    answer(&mock, "POST", "/graph/me/messages/d2/send", 400, json!({"error": {"message": "nope"}})).await;

    let res = s.send(compose(json!({"to": ["a@b.at"], "subject": "s", "html": "<p>x</p>"}))).await;
    assert_eq!(res.status(), 400);
    assert_eq!(body_json(res).await, json!({"error": "upstream", "detail": "nope", "service": "microsoft"}));
    assert_eq!(sent_json(&mock, "/graph/me/messages").await["subject"], "s");
    assert_eq!(calls(&mock).await.last().unwrap(), &("DELETE".to_owned(), "/me/messages/d2".to_owned()));
}

#[tokio::test]
async fn compose_checks_mode_size_and_addresses() {
    let (mock, s) = mailbox().await;
    let big = upload(&s, "big", "application/zip", vec![b'0'; (25 << 20) + 1]).await;
    for (body, detail) in [
        (json!({"mode": "reply", "to": ["a@b.at"], "html": "x"}), "Bad mode"),
        (json!({"mode": "new", "id": "abcdefghijk", "to": ["a@b.at"], "html": "x"}), "Bad mode"),
        (json!({"to": ["not an address"], "html": "x"}), "Bad address: not an address"),
        (json!({"to": [], "html": "x"}), "Recipient and text needed"),
        (json!({"to": ["a@b.at"], "html": "  "}), "Recipient and text needed"),
        (
            json!({"to": ["a@b.at"], "html": "x", "files": ["nope"]}),
            "Upload nope is unknown, expired or has no file yet",
        ),
        (json!({"to": ["a@b.at"], "html": "x", "files": [big]}), "Attachments larger than 25 MB"),
    ] {
        let res = s.send(compose(body.clone())).await;
        assert_eq!(res.status(), 400, "{body:.80}");
        assert_eq!(body_json(res).await, json!({"error": "bad_request", "detail": detail}), "{body:.80}");
    }
    assert!(calls(&mock).await.is_empty());
}

#[tokio::test]
async fn large_attachments_go_through_an_upload_session() {
    let (mock, s) = mailbox().await;
    answer(&mock, "POST", "/graph/me/messages", 201, json!({"id": "d3"})).await;
    let session = json!({"uploadUrl": format!("{}/upload/abc", mock.uri())});
    answer(&mock, "POST", "/graph/me/messages/d3/attachments/createUploadSession", 200, session).await;
    answer(&mock, "PUT", "/upload/abc", 200, json!({})).await;

    let file = upload(&s, "big.bin", "application/zip", vec![7; 4 << 20]).await;
    let res = s.send(compose(json!({"to": ["a@b.at"], "html": "x", "files": [file]}))).await;
    assert_eq!(res.status(), 204);

    let item = sent_json(&mock, "/graph/me/messages/d3/attachments/createUploadSession").await;
    assert_eq!(
        item["AttachmentItem"],
        json!({"attachmentType": "file", "name": "big.bin", "size": 4 << 20, "contentType": "application/zip"})
    );
    let seen = mock.received_requests().await.unwrap();
    let puts: Vec<&Seen> = seen.iter().filter(|r| r.url.path() == "/upload/abc").collect();
    let ranges: Vec<&str> = puts.iter().map(|r| r.headers.get("content-range").unwrap().to_str().unwrap()).collect();
    assert_eq!(ranges, ["bytes 0-3932159/4194304", "bytes 3932160-4194303/4194304"]);
    assert!(puts.iter().all(|r| r.headers.get("authorization").is_none() && r.body.iter().all(|b| *b == 7)));
    assert_eq!(calls(&mock).await.last().unwrap().1, "/me/messages/d3/send");
}

#[tokio::test]
async fn a_thread_is_sorted_without_drafts_and_deleted_mails() {
    let (mock, s) = mailbox().await;
    let msg = |id: &str, t: &str, folder: &str, read: bool| {
        json!({"id": id, "receivedDateTime": t, "isRead": read, "parentFolderId": folder,
               "body": {"contentType": "html", "content": format!("<p>{id}</p>")}})
    };
    let mut draft = msg("draft000001", "2026-11-03T10:00:00Z", "drafts-id", true);
    draft["isDraft"] = json!(true);
    let listing = json!({"value": [
        msg("opened00001", "2026-11-02T10:00:00Z", "inbox", true),
        msg("older000001", "2026-11-01T10:00:00Z", "sent", false),
        draft,
        msg("trash000001", "2026-11-04T10:00:00Z", "deleted-id", true),
    ]});
    Mock::given(method("GET"))
        .and(path("/graph/me/messages/opened00001"))
        .and(query_param("$select", "conversationId,subject"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"conversationId": "c'1", "subject": "Re: x"})))
        .mount(&mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/graph/me/messages"))
        .and(query_param("$filter", "conversationId eq 'c''1'"))
        .respond_with(ResponseTemplate::new(200).set_body_json(listing))
        .mount(&mock)
        .await;
    answer(&mock, "GET", "/graph/me/mailFolders/deleteditems", 200, json!({"id": "deleted-id"})).await;
    answer(&mock, "GET", "/graph/me/mailFolders/drafts", 200, json!({"id": "drafts-id"})).await;

    let t = body_json(s.get("/api/v1/microsoft/mail/opened00001/thread").await).await;
    assert_eq!(t["subject"], "Re: x");
    let ids: Vec<&str> = t["messages"].as_array().unwrap().iter().map(|m| m["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["older000001", "opened00001"]);
    assert_eq!(t["messages"][0]["html"], "<p>older000001</p>");

    let patched: Vec<String> = calls(&mock).await.into_iter().filter(|(m, _)| m == "PATCH").map(|(_, p)| p).collect();
    assert_eq!(patched, ["/me/messages/older000001"]);
    assert_eq!(sent_json(&mock, "/graph/me/messages/older000001").await, json!({"isRead": true}));
}

#[tokio::test]
async fn an_oversized_answer_is_refused() {
    let (mock, s) = mailbox().await;
    let huge = format!("{{\"conversationId\": \"c\", \"subject\": \"{}\"}}", "a".repeat(33 << 20));
    Mock::given(path("/graph/me/messages/opened00001"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(huge, "application/json"))
        .mount(&mock)
        .await;

    assert_eq!(s.get("/api/v1/microsoft/mail/opened00001/thread").await.status(), 502);
}

const SIGNED: &str = "Content-Type: multipart/signed; protocol=\"application/pkcs7-signature\"; boundary=\"s\"\r\n\r\n\
--s\r\nContent-Type: multipart/mixed; boundary=\"m\"\r\n\r\n\
--m\r\nContent-Type: multipart/related; boundary=\"r\"\r\n\r\n\
--r\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<p>x</p>\r\n\
--r\r\nContent-Type: image/png\r\nContent-ID: <img1@x>\r\nContent-Transfer-Encoding: base64\r\n\r\naW1n\r\n\
--r--\r\n\
--m\r\nContent-Type: application/pdf; name=\"a.pdf\"\r\nContent-Disposition: attachment; filename=\"a.pdf\"\r\n\
Content-Transfer-Encoding: base64\r\n\r\nJVBERi0=\r\n\
--m--\r\n\
--s\r\nContent-Type: application/pkcs7-signature; name=\"smime.p7s\"\r\nContent-Transfer-Encoding: base64\r\n\r\nAAAA\r\n\
--s--\r\n";

#[tokio::test]
async fn files_of_a_signed_mail_come_out_of_its_smime_part() {
    let (mock, s) = mailbox().await;
    let mail = json!({"id": "signed00001", "subject": "Signed", "isRead": true, "hasAttachments": true,
                      "body": {"contentType": "html", "content": "<p>x</p><img src=\"cid:img1@x\">"}});
    answer(&mock, "GET", "/graph/me/messages/signed00001", 200, mail).await;
    let atts = json!({"value": [{"id": "p7m0000001", "name": "smime.p7m", "contentType": "multipart/signed",
                                 "isInline": false, "size": 900}]});
    answer(&mock, "GET", "/graph/me/messages/signed00001/attachments", 200, atts).await;
    Mock::given(method("GET"))
        .and(path("/graph/me/messages/signed00001/attachments/p7m0000001/$value"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(SIGNED, "multipart/signed"))
        .expect(1)
        .mount(&mock)
        .await;

    let m = body_json(s.get("/api/v1/microsoft/mail/signed00001").await).await;
    let base = "/api/v1/microsoft/mail/signed00001/attachments/p7m0000001/parts";
    assert_eq!(m["html"], format!("<p>x</p><img src=\"{base}/0\">"));
    let file = json!({"id": "p7m0000001/parts/1", "name": "a.pdf", "size": 5, "type": "application/pdf",
                      "url": format!("{base}/1")});
    assert_eq!(m["files"], json!([file]));

    let res = s.get(&format!("{base}/1")).await;
    assert_eq!(res_header(&res, "content-type"), "application/pdf");
    // Anyone can mail a PDF, and the browser's viewer shows it on this origin: it downloads.
    assert_eq!(res_header(&res, "content-disposition"), "attachment; filename*=UTF-8''a%2Epdf");
    assert_eq!(body(res).await, b"%PDF-");
    let res = s.get(&format!("{base}/0?download=true")).await;
    assert!(res_header(&res, "content-disposition").starts_with("attachment;"));
    assert_eq!(body(res).await, b"img");
    assert_eq!(s.get(&format!("{base}/2")).await.status(), 404);
}

#[tokio::test]
async fn the_mail_list_searches_one_phrase_and_pages_only_on_graph() {
    let (mock, s) = mailbox().await;
    let page = json!({"value": [{"id": "m1", "subject": "Hi", "from": {"emailAddress": {"address": "t@school.at"}}}],
                      "@odata.nextLink": format!("{}/graph/me/mailFolders/inbox/messages?$skip=50", mock.uri())});
    answer(&mock, "GET", "/graph/me/mailFolders/sentitems/messages", 200, page).await;

    let list = body_json(s.get("/api/v1/microsoft/mail?folder=sent&q=%20a%22b%5C%20").await).await;
    assert_eq!(list["messages"][0]["from"], json!({"name": "t@school.at", "address": "t@school.at"}));
    let seen = mock.received_requests().await.unwrap();
    let asked = seen.iter().find(|r| r.url.path() == "/graph/me/mailFolders/sentitems/messages").unwrap();
    let query: Vec<(String, String)> = asked.url.query_pairs().into_owned().collect();
    assert!(query.contains(&("$search".into(), "\"a b\"".into())), "{query:?}");
    assert!(!query.iter().any(|(k, _)| k == "$orderby"));

    let cursor = list["cursor"].as_str().unwrap();
    let res = s.get(&format!("/api/v1/microsoft/mail?cursor={}", urlencode(cursor))).await;
    assert_eq!(res.status(), 200);
    let res = s.get(&format!("/api/v1/microsoft/mail?cursor={}", urlencode("https://evil.example/graph/me/x"))).await;
    assert_eq!(body_json(res).await["error"], "bad_request");
    assert_eq!(s.get("/api/v1/microsoft/mail/short").await.status(), 400);
}

fn urlencode(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

/// The sender picks an attachment's type: one that can run script must never open on the hub's origin.
#[tokio::test]
async fn an_attachment_that_could_run_script_only_downloads() {
    let (mock, s) = mailbox().await;
    for (aid, kind) in [("svg0000001", "image/SVG+xml"), ("htm0000001", "Text/HTML"), ("png0000001", "IMAGE/PNG")] {
        let meta = json!({"name": "a", "contentType": kind});
        answer(&mock, "GET", &format!("/graph/me/messages/m0000000001/attachments/{aid}"), 200, meta).await;
        Mock::given(path(format!("/graph/me/messages/m0000000001/attachments/{aid}/$value")))
            .respond_with(ResponseTemplate::new(200).set_body_raw(b"<svg onload=alert(1)>".to_vec(), kind))
            .mount(&mock)
            .await;
    }

    for (aid, shown) in [("svg0000001", false), ("htm0000001", false), ("png0000001", true)] {
        let res = s.get(&format!("/api/v1/microsoft/mail/m0000000001/attachments/{aid}")).await;
        assert_eq!(res_header(&res, "content-disposition").starts_with("inline;"), shown, "{aid}");
        assert!(res_header(&res, "content-security-policy").contains("sandbox"), "{aid}");
    }
}

#[tokio::test]
async fn a_huge_signed_mail_is_refused_instead_of_read() {
    let (mock, s) = mailbox().await;
    Mock::given(path("/graph/me/messages/signed00002/attachments/p7m0000002/$value"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(vec![b'a'; 49 << 20], "multipart/signed"))
        .mount(&mock)
        .await;
    let res = s.get("/api/v1/microsoft/mail/signed00002/attachments/p7m0000002/parts/0").await;
    assert_eq!(res.status(), 502);
    assert!(body_json(res).await["detail"].as_str().unwrap().contains("larger"));
}

/// A signed mail is read whole: two at a time, and the same one once.
#[tokio::test]
async fn signed_mails_are_read_two_at_a_time_and_once() {
    let (mock, s) = mailbox().await;
    let delay = std::time::Duration::from_millis(300);
    for aid in ["p7m0000003", "p7m0000004", "p7m0000005"] {
        Mock::given(path(format!("/graph/me/messages/signed00003/attachments/{aid}/$value")))
            .respond_with(ResponseTemplate::new(200).set_body_raw(SIGNED, "multipart/signed").set_delay(delay))
            .expect(1)
            .mount(&mock)
            .await;
    }
    let part = |aid: &str| format!("/api/v1/microsoft/mail/signed00003/attachments/{aid}/parts/1");
    let (a, b, c) = (part("p7m0000003"), part("p7m0000004"), part("p7m0000005"));

    let start = std::time::Instant::now();
    let all = tokio::join!(s.get(&a), s.get(&b), s.get(&c), s.get(&a));
    assert!(start.elapsed() >= delay * 2, "{:?}", start.elapsed());
    for res in [all.0, all.1, all.2, all.3] {
        assert_eq!(res.status(), 200);
    }
}

#[tokio::test]
async fn binary_files_are_not_compressed_again() {
    let (mock, s) = mailbox().await;
    for (aid, kind) in [("pdf0000001", "application/pdf"), ("txt0000001", "text/plain")] {
        let meta = json!({"name": "a", "contentType": kind});
        answer(&mock, "GET", &format!("/graph/me/messages/m0000000001/attachments/{aid}"), 200, meta).await;
        Mock::given(path(format!("/graph/me/messages/m0000000001/attachments/{aid}/$value")))
            .respond_with(ResponseTemplate::new(200).set_body_raw(vec![b'a'; 4096], kind))
            .mount(&mock)
            .await;
    }

    for (aid, gzip) in [("pdf0000001", false), ("txt0000001", true)] {
        let req = axum::http::Request::get(format!("/api/v1/microsoft/mail/m0000000001/attachments/{aid}"))
            .header("accept-encoding", "gzip")
            .body(axum::body::Body::empty())
            .unwrap();
        let res = s.send(req).await;
        assert_eq!(res.headers().contains_key("content-encoding"), gzip, "{aid}");
    }
}

#[tokio::test]
async fn a_mail_is_marked_and_moved_without_opening_it() {
    let (mock, s) = mailbox().await;
    let change = |body| json("PATCH", "/api/v1/microsoft/mail/m0000000001", body);
    assert_eq!(s.send(change(json!({"read": false, "folder": "archive"}))).await.status(), 204);
    assert_eq!(s.send(change(json!({"folder": "deleted"}))).await.status(), 204);
    assert_eq!(s.send(change(json!({"folder": "drafts"}))).await.status(), 400);

    let expected = [
        ("PATCH", "/me/messages/m0000000001"),
        ("POST", "/me/messages/m0000000001/move"),
        ("POST", "/me/messages/m0000000001/move"),
    ];
    assert_eq!(calls(&mock).await, expected.map(|(m, p)| (m.to_owned(), p.to_owned())));
    assert_eq!(sent_json(&mock, "/graph/me/messages/m0000000001").await, json!({"isRead": false}));
    let moves: Vec<Value> = mock
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path().ends_with("/move"))
        .map(|r| serde_json::from_slice(&r.body).unwrap())
        .collect();
    assert_eq!(moves, [json!({"destinationId": "archive"}), json!({"destinationId": "deleteditems"})]);
}
