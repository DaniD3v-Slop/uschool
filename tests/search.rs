//! The search over course files against mocks of Graph and Moodle (AI-written).

mod common;

use std::time::Duration;

use common::{
    body_json, json, mcp, mcp_tokens,
    ms::{graph, tokens},
    server_with,
};
use serde_json::{Value, json};
use url::Url;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{body_string_contains, header, method, path, query_param},
};

const DRIVE: &str = "/graph/drives/b!d";

/// Graph and Moodle on one mock server, the user connected to Teams with one class.
async fn both() -> (MockServer, common::Server) {
    let (mock, s) = with_extractor(None).await;
    // Not text: listed by name, never downloaded.
    Mock::given(path(format!("{DRIVE}/items/f2/content")))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&mock)
        .await;
    (mock, s)
}

/// Xberg's answer for one file with these pages.
fn read(pages: &[(u32, &str)]) -> serde_json::Value {
    let pages: Vec<_> = pages.iter().map(|(n, t)| json!({"page_number": n, "content": t})).collect();
    json!({"results": [{"content": "", "pages": pages}]})
}

/// The same with the extractor at `extract`, the address of Xberg's server: a path on the mock server or another one.
async fn with_extractor(extract: Option<&str>) -> (MockServer, common::Server) {
    let mock = MockServer::start().await;
    let base = mock.uri();
    let s = server_with(&["--public-url", "https://school.example"], |c| {
        let url = |p: &str| Url::parse(&format!("{base}{p}")).unwrap();
        c.upstreams.ms_login = url("/login/");
        c.upstreams.teams_authz = url("/authz");
        c.upstreams.graph = url("/graph/");
        c.upstreams.assignments = url("/edu/");
        c.moodle_url = url("/");
        c.extract_url = extract.map(|e| if e.starts_with('/') { url(e) } else { Url::parse(e).unwrap() });
        c.extract_token = Some("xt".into());
    })
    .await;
    s.app.db.set_login(common::local_user(&s).await, "microsoft", &json!({"refresh_token": "rt"})).await.unwrap();
    tokens(&mock).await;
    graph(&mock, "/graph/me/joinedTeams", json!({"value": [{"id": "t1", "displayName": "Bio 3A"}]})).await;
    graph(&mock, "/graph/teams/t1/channels", json!({"value": []})).await;
    graph(&mock, "/graph/groups/t1/drive", json!({"id": "b!d"})).await;
    graph(&mock, &format!("{DRIVE}/items/f1"), json!({"name": "notes.txt", "file": {"mimeType": "text/plain"}})).await;
    Mock::given(path(format!("{DRIVE}/items/f1/content")))
        .respond_with(ResponseTemplate::new(200).set_body_string("Zellen\nDas Chlorophyll fängt Licht.\n"))
        .mount(&mock)
        .await;
    (mock, s)
}

fn file(id: &str, name: &str, mime: &str, hash: &str) -> Value {
    json!({"id": id, "name": name, "size": 40, "lastModifiedDateTime": "2026-11-02T10:00:00Z",
        "file": {"mimeType": mime, "hashes": {"quickXorHash": hash}}})
}

/// A delta page; `link` is the token of the next sync.
fn page(mock: &MockServer, items: Value, link: &str) -> Value {
    json!({"value": items, "@odata.deltaLink": format!("{}{DRIVE}/root/delta?token={link}", mock.uri())})
}

async fn first_delta(mock: &MockServer) {
    let mut notes = file("f1", "notes.txt", "text/plain", "h1");
    notes["createdBy"] = json!({"user": {"id": "u9", "displayName": "Anna Huber"}});
    let items = json!([
        {"id": "root", "name": "root", "folder": {}, "root": {}},
        notes,
        file("f2", "Zellatmung slides.pptx", "application/vnd.ms-powerpoint", "h2"),
    ]);
    Mock::given(path(format!("{DRIVE}/root/delta")))
        .respond_with(ResponseTemplate::new(200).set_body_json(page(mock, items, "t2")))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(mock)
        .await;
}

async fn ws(mock: &MockServer, function: &str, answer: Value) {
    Mock::given(path("/webservice/rest/server.php"))
        .and(body_string_contains(format!("wsfunction={function}&")))
        .respond_with(ResponseTemplate::new(200).set_body_json(answer))
        .mount(mock)
        .await;
}

async fn connect_moodle(mock: &MockServer, s: &common::Server) {
    Mock::given(method("POST"))
        .and(path("/login/token.php"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"token": "TK1"})))
        .mount(mock)
        .await;
    ws(mock, "core_webservice_get_site_info", json!({"userid": 5, "sitename": "Test"})).await;
    let res = s.send(json("PUT", "/api/v1/connections/moodle", json!({"user": "me", "password": "pw"}))).await;
    assert_eq!(res.status(), 204);
}

/// Searches, then waits for the sync it started and searches again.
async fn search(s: &common::Server, query: &str) -> Value {
    let mut found = body_json(s.get(&format!("/api/v1/search?{query}")).await).await;
    for _ in 0..250 {
        if found["syncing"] == false {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
        found = body_json(s.get(&format!("/api/v1/search?{query}")).await).await;
    }
    panic!("the sync didn't end");
}

/// Lets the next on-demand sync run at once.
async fn sync_due(s: &common::Server) {
    common::sql(s, "UPDATE cursors SET synced_at = synced_at - 3600").await;
}

async fn resync(s: &common::Server) {
    sync_due(s).await;
    assert_eq!(s.send(json("POST", "/api/v1/search/sync", json!({}))).await.status(), 202);
    search(s, "q=x").await;
}

fn ids(found: &Value) -> Vec<&str> {
    found["hits"].as_array().unwrap().iter().map(|h| h["id"].as_str().unwrap()).collect()
}

async fn count(s: &common::Server, table: &str) -> i64 {
    common::one(s, &format!("SELECT count(*) FROM {table}"), &[]).await
}

#[tokio::test]
async fn files_are_found_by_name_and_text_in_teams_and_moodle() {
    let (mock, s) = both().await;
    first_delta(&mock).await;
    connect_moodle(&mock, &s).await;
    ws(&mock, "core_enrol_get_users_courses", json!([{"id": 7, "fullname": "Biologie", "shortname": "B"}])).await;
    let zelle = json!({"type": "file", "filename": "zelle.txt", "filepath": "/", "filesize": 30, "timemodified": 1_700_000_000,
        "mimetype": "text/plain", "fileurl": format!("{}/webservice/pluginfile.php/5/mod_resource/content/1/zelle.txt", mock.uri())});
    ws(
        &mock,
        "core_course_get_contents",
        json!([{"id": 1, "section": 0, "name": "Start", "modules": [
        {"id": 50, "name": "Zelle", "modname": "resource", "uservisible": true, "contents": [zelle]}]}]),
    )
    .await;
    Mock::given(path("/webservice/pluginfile.php/5/mod_resource/content/1/zelle.txt"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw("Die Mitochondrien atmen.", "text/plain")
                .insert_header("content-disposition", "inline"),
        )
        .mount(&mock)
        .await;

    let found = search(&s, "q=chlorophyll").await;
    assert_eq!(
        found["hits"],
        json!([{"kind": "file", "id": "drive:b!d:f1", "title": "notes.txt", "course": "teams:t1", "place": "Bio 3A",
            "at": "line 1", "page": null, "snippet": "Zellen Das \u{2}Chlorophyll\u{3} fängt Licht",
            "modified": "2026-11-02T10:00:00Z", "hidden": false, "subject": null, "author": "Anna Huber"}])
    );
    // By name only, and across both services; the snippet is empty for a name.
    let found = search(&s, "q=zell").await;
    let mut both = ids(&found);
    both.sort();
    assert_eq!(both, ["drive:b!d:f1", "drive:b!d:f2", "moodle:file:5/mod_resource/content/1/zelle.txt"]);
    let found = search(&s, "q=mitochondrien&course=moodle:7").await;
    assert_eq!(
        (ids(&found), &found["hits"][0]["place"]),
        (vec!["moodle:file:5/mod_resource/content/1/zelle.txt"], &json!("Biologie"))
    );
    assert!(ids(&search(&s, "q=chlorophyll&course=moodle:7").await).is_empty());
    assert!(ids(&search(&s, "q=chlorophyll&kind=book").await).is_empty());

    // A hidden class stays, marked; the own name shows.
    let hide = json("PUT", "/api/v1/prefs/course/teams:t1", json!({"name": "Biologie Teams", "hidden": true}));
    assert_eq!(s.send(hide).await.status(), 204);
    let found = search(&s, "q=chlorophyll").await;
    assert_eq!((&found["hits"][0]["place"], &found["hits"][0]["hidden"]), (&json!("Biologie Teams"), &json!(true)));

    // The MCP tool searches the kinds its token may read.
    let token = mcp_tokens(&s, &["files"]).await;
    let token = token["access_token"].as_str().unwrap();
    let call = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": "search", "arguments": {"query": "mitochondrien"}}});
    let res = body_json(s.send(mcp(token, call)).await).await;
    assert_eq!(
        res["result"]["content"][0]["text"],
        "- zelle.txt (Biologie; changed 2023-11-14) ref=file:moodle:file:5/mod_resource/content/1/zelle.txt\n  line 1: **Mitochondrien** atmen"
    );
    let books = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
        "params": {"name": "search", "arguments": {"query": "x", "kind": "book"}}});
    let res = body_json(s.send(mcp(token, books)).await).await;
    assert_eq!(res["result"]["isError"], true);
}

#[tokio::test]
async fn hits_carry_their_subject_and_author_and_tags_narrow_them() {
    let (mock, s) = both().await;
    first_delta(&mock).await;
    let bio = json!({"name": "Biologie", "untis": ["BIO"], "courses": ["teams:t1"]});
    let bio = body_json(s.send(json("POST", "/api/v1/subjects", bio)).await).await;

    let found = search(&s, "q=zell").await;
    let tagged: Vec<_> =
        found["hits"].as_array().unwrap().iter().map(|h| (&h["id"], &h["subject"], &h["author"])).collect();
    let subject = json!({"id": bio, "name": "Biologie"});
    assert_eq!(tagged.len(), 2);
    assert!(tagged.contains(&(&json!("drive:b!d:f1"), &subject, &json!("Anna Huber"))));
    assert!(tagged.contains(&(&json!("drive:b!d:f2"), &subject, &Value::Null)));

    assert_eq!(ids(&search(&s, "q=zell%20from:huber").await), ["drive:b!d:f1"]);
    // Tags alone list what has them; a subject is found by its WebUntis code too.
    assert_eq!(ids(&search(&s, "q=subject:bio%20kind:file").await).len(), 2);
    assert!(ids(&search(&s, "q=zell%20subject:Chemie").await).is_empty());
    assert!(ids(&search(&s, "q=zell%20kind:task").await).is_empty());
    assert!(ids(&search(&s, "q=zell%20after:3.11.2026").await).is_empty());
    assert_eq!(ids(&search(&s, "q=zell%20before:2026-11-02").await).len(), 2);
}

#[tokio::test]
async fn course_files_rank_before_equally_good_book_pages() {
    let (mock, s) = both().await;
    first_delta(&mock).await;
    let user = common::local_user(&s).await;
    let c = s.app.db.conn().await.unwrap();
    let book =
        "INSERT INTO books (user_id, id, code, title, publisher, state) VALUES ($1, 1, 'c', 'Aa Bio', 'p', 'ready')";
    c.execute(book, &[&user]).await.unwrap();
    let page = "INSERT INTO book_pages (user_id, book_id, n, label, runs, text)
                VALUES ($1, 1, 1, '7', '[]', 'Das Chlorophyll im Blatt.')";
    c.execute(page, &[&user]).await.unwrap();
    drop(c);

    let found = search(&s, "q=chlorophyll").await;
    let kinds: Vec<&str> = found["hits"].as_array().unwrap().iter().map(|h| h["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["file", "book"]);
}

/// A PDF and the slides of `first_delta`; each test mounts the extractor's answers.
async fn pdf_and_slides(mock: &MockServer) {
    let items = json!([
        {"id": "root", "name": "root", "folder": {}, "root": {}},
        file("f2", "Zellatmung slides.pptx", "application/vnd.ms-powerpoint", "h2"),
        file("f3", "Skript.pdf", "application/pdf", "h3"),
    ]);
    Mock::given(path(format!("{DRIVE}/root/delta")))
        .respond_with(ResponseTemplate::new(200).set_body_json(page(mock, items, "t2")))
        .mount(mock)
        .await;
    for (id, name, body) in [("f2", "Zellatmung slides.pptx", "PK slides"), ("f3", "Skript.pdf", "%PDF-1.7 skript")] {
        graph(
            mock,
            &format!("{DRIVE}/items/{id}"),
            json!({"name": name, "file": {"mimeType": "application/octet-stream"}}),
        )
        .await;
        Mock::given(path(format!("{DRIVE}/items/{id}/content")))
            .respond_with(ResponseTemplate::new(200).set_body_string(body))
            .mount(mock)
            .await;
    }
}

#[tokio::test]
async fn pdf_text_is_found_on_its_page_and_unreadable_files_are_not_sent_again() {
    let (mock, s) = with_extractor(Some("/")).await;
    pdf_and_slides(&mock).await;
    // Teams gives Office files as PDF.
    let pages = read(&[(1, "Einleitung"), (2, "Die Photosynthese braucht Licht.")]);
    Mock::given(method("POST"))
        .and(path("/extract"))
        .and(header("authorization", "Bearer xt"))
        .and(body_string_contains("PK slides"))
        .and(body_string_contains(r#""extract_pages":true"#))
        .respond_with(ResponseTemplate::new(200).set_body_json(pages))
        .expect(1)
        .mount(&mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/extract"))
        .and(body_string_contains("%PDF-1.7 skript"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"results": [], "errors": [{"error_type": "parsing"}]})),
        )
        .expect(1)
        .mount(&mock)
        .await;

    let found = search(&s, "q=photosynthese").await;
    assert_eq!(
        (&found["hits"][0]["id"], &found["hits"][0]["at"], &found["hits"][0]["page"]),
        (&json!("drive:b!d:f2"), &json!("p. 2"), &json!(2))
    );
    // The script is stored without text: the next sync leaves it be.
    resync(&s).await;
    assert_eq!(ids(&search(&s, "q=skript").await), ["drive:b!d:f3"]);
}

#[tokio::test]
async fn files_wait_for_the_next_sync_while_the_extractor_is_down() {
    // Nothing listens on port 9.
    let (mock, s) = with_extractor(Some("http://127.0.0.1:9/")).await;
    pdf_and_slides(&mock).await;

    search(&s, "q=x").await;
    let waiting: i64 = common::one(&s, "SELECT count(*) FROM items WHERE doc_id IS NULL", &[]).await;
    assert_eq!(waiting, 2);
}

#[tokio::test]
async fn a_sync_follows_the_delta_and_drops_gone_files_and_their_text() {
    let (mock, s) = both().await;
    first_delta(&mock).await;
    assert_eq!(ids(&search(&s, "q=chlorophyll").await), ["drive:b!d:f1"]);
    assert_eq!((count(&s, "docs").await, count(&s, "chunks").await), (1, 1));

    // Graph dropped the link: a full run, in which notes.txt is missing.
    Mock::given(path(format!("{DRIVE}/root/delta")))
        .and(query_param("token", "t2"))
        .respond_with(ResponseTemplate::new(410))
        .with_priority(1)
        .mount(&mock)
        .await;
    let rest = page(&mock, json!([file("f2", "Zellatmung slides.pptx", "application/vnd.ms-powerpoint", "h2")]), "t3");
    Mock::given(path(format!("{DRIVE}/root/delta")))
        .respond_with(ResponseTemplate::new(200).set_body_json(rest))
        .with_priority(2)
        .mount(&mock)
        .await;
    resync(&s).await;
    assert!(ids(&search(&s, "q=chlorophyll").await).is_empty());
    assert_eq!(ids(&search(&s, "q=zellatmung").await), ["drive:b!d:f2"]);
    // The text went with the last file that had it.
    assert_eq!((count(&s, "docs").await, count(&s, "chunks").await), (0, 0));

    // Then only the changes since.
    let gone = page(&mock, json!([{"id": "f2", "deleted": {}}]), "t4");
    Mock::given(path(format!("{DRIVE}/root/delta")))
        .and(query_param("token", "t3"))
        .respond_with(ResponseTemplate::new(200).set_body_json(gone))
        .with_priority(1)
        .mount(&mock)
        .await;
    resync(&s).await;
    assert!(ids(&search(&s, "q=zellatmung").await).is_empty());
    assert_eq!(count(&s, "items").await, 0);
}

#[tokio::test]
async fn status_counts_the_files_by_how_far_they_are() {
    let (mock, s) = with_extractor(Some("/")).await;
    pdf_and_slides(&mock).await;
    Mock::given(path("/extract"))
        .and(body_string_contains("%PDF-1.7 skript"))
        .respond_with(ResponseTemplate::new(200).set_body_json(read(&[(1, "Atmung")])))
        .mount(&mock)
        .await;
    Mock::given(path("/extract")).respond_with(ResponseTemplate::new(422)).mount(&mock).await;
    search(&s, "q=x").await;
    // Found by a sync that hasn't read them yet.
    let user = common::local_user(&s).await;
    let found = "INSERT INTO items (user_id, kind, ref, parent, place, title, mime, version, size)
                 VALUES ($1, 'file', $2, 'teams:t1', 'Bio 3A', $3, $4, 'v', $5)";
    let c = s.app.db.conn().await.unwrap();
    c.execute(found, &[&user, &"drive:b!d:f4", &"Foto.jpg", &"image/jpeg", &9_i64]).await.unwrap();
    c.execute(found, &[&user, &"drive:b!d:f5", &"Film.pdf", &"application/pdf", &(1_i64 << 40)]).await.unwrap();
    c.execute(found, &[&user, &"drive:b!d:f6", &"Neu.pdf", &"application/pdf", &9_i64]).await.unwrap();
    drop(c);

    let status = body_json(s.get("/api/v1/search/status").await).await;
    assert_eq!(
        (&status["read"], &status["empty"], &status["waiting"], &status["names"], &status["syncing"]),
        (&json!(1), &json!(1), &json!(1), &json!(2), &json!(false))
    );
    assert!(status["synced_at"].is_i64());
}

#[tokio::test]
async fn failed_files_wait_before_the_next_try_and_refused_ones_until_they_change() {
    let (mock, s) = with_extractor(Some("/")).await;
    pdf_and_slides(&mock).await;
    Mock::given(path(format!("{DRIVE}/items/f3/content")))
        .respond_with(ResponseTemplate::new(404))
        .with_priority(1)
        .expect(1)
        .mount(&mock)
        .await;
    Mock::given(path("/extract")).respond_with(ResponseTemplate::new(503)).expect(1).mount(&mock).await;

    search(&s, "q=x").await;
    resync(&s).await;
    let status = body_json(s.get("/api/v1/search/status").await).await;
    assert_eq!((&status["waiting"], &status["names"]), (&json!(1), &json!(1)));
}

#[tokio::test]
async fn a_text_file_that_comes_as_pdf_is_read_as_pdf() {
    let (mock, s) = with_extractor(Some("/")).await;
    let items =
        json!([{"id": "root", "name": "root", "folder": {}, "root": {}}, file("f4", "Brief.rtf", "text/rtf", "h4")]);
    Mock::given(path(format!("{DRIVE}/root/delta")))
        .respond_with(ResponseTemplate::new(200).set_body_json(page(&mock, items, "t2")))
        .mount(&mock)
        .await;
    graph(&mock, &format!("{DRIVE}/items/f4"), json!({"name": "Brief.rtf", "file": {"mimeType": "text/rtf"}})).await;
    Mock::given(path(format!("{DRIVE}/items/f4/content")))
        .and(query_param("format", "pdf"))
        .respond_with(ResponseTemplate::new(200).set_body_string("%PDF-1.4 obj endobj"))
        .mount(&mock)
        .await;
    // Pages count from 1: a 0 is no page.
    let pages = read(&[(0, "Sehr geehrte Eltern")]);
    Mock::given(path("/extract"))
        .respond_with(ResponseTemplate::new(200).set_body_json(pages))
        .expect(1)
        .mount(&mock)
        .await;

    let found = search(&s, "q=eltern").await;
    assert_eq!((&found["hits"][0]["id"], &found["hits"][0]["page"]), (&json!("drive:b!d:f4"), &Value::Null));
    assert_eq!(ids(&search(&s, "q=endobj").await), Vec::<&str>::new());
}

/// A user with a sync just stamped, so a search starts none, and an item with `doc` as its text.
async fn item(s: &common::Server, id: &str, course: &str, title: &str, doc: Option<i64>) {
    let user = common::local_user(s).await;
    let c = s.app.db.conn().await.unwrap();
    let sync = "INSERT INTO cursors (user_id, source, cursor, synced_at)
                VALUES ($1, 'sync', NULL, extract(epoch FROM now())::bigint) ON CONFLICT DO NOTHING";
    c.execute(sync, &[&user]).await.unwrap();
    let sql = "INSERT INTO items (user_id, ref, kind, parent, place, title, mime, version, size, doc_id)
               VALUES ($1, $2, 'file', $3, 'P', $4, 'text/plain', 'v', 9, $5)";
    c.execute(sql, &[&user, &id, &course, &title, &doc]).await.unwrap();
}

async fn doc(s: &common::Server, hash: &str, texts: &[&str]) -> i64 {
    let c = s.app.db.conn().await.unwrap();
    let sql = "INSERT INTO docs (hash) VALUES ($1) RETURNING id";
    let doc: i64 = c.query_one(sql, &[&hash.as_bytes()]).await.unwrap().get(0);
    for (n, t) in texts.iter().enumerate() {
        let sql = "INSERT INTO chunks (doc_id, n, at, text) VALUES ($1, $2, '', $3)";
        c.execute(sql, &[&doc, &(n as i64), t]).await.unwrap();
    }
    doc
}

#[tokio::test]
async fn hidden_courses_rank_lower_and_files_with_many_matches_crowd_out_no_hits() {
    let s = common::server(&[]).await;
    item(&s, "drive:b!h:1", "teams:hid", "Blatt", None).await;
    item(&s, "drive:b!v:1", "teams:vis", "Blatt", None).await;
    let hide = json("PUT", "/api/v1/prefs/course/teams:hid", json!({"hidden": true}));
    assert_eq!(s.send(hide).await.status(), 204);
    let found = search(&s, "q=blatt").await;
    let hidden: Vec<_> = found["hits"].as_array().unwrap().iter().map(|h| &h["hidden"]).collect();
    assert_eq!((ids(&found), hidden), (vec!["drive:b!v:1", "drive:b!h:1"], vec![&json!(false), &json!(true)]));

    let many = doc(&s, "h1", &["Photosynthese"; 100]).await;
    let long = format!("{} Photosynthese {}", "Wort ".repeat(200), "Satz ".repeat(200));
    let one = doc(&s, "h2", &[&long]).await;
    item(&s, "drive:b!d:f1", "teams:vis", "eins.txt", Some(many)).await;
    item(&s, "drive:b!d:f2", "teams:vis", "zwei.txt", Some(one)).await;
    let found = search(&s, "q=photosynthese").await;
    let mut found = ids(&found);
    found.sort();
    assert_eq!(found, ["drive:b!d:f1", "drive:b!d:f2"]);

    let res = s.get("/api/v1/search?q=blatt&cursor=18446744073709551615").await;
    assert_eq!(body_json(res).await["hits"], json!([]));
}

async fn work(mock: &MockServer, items: Value, priority: u8) {
    Mock::given(path("/edu/me/work"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"value": items})))
        .with_priority(priority)
        .mount(mock)
        .await;
}

/// The instructions of one assignment, read `times` times: the list of all leaves them out.
async fn instructions(mock: &MockServer, class: &str, id: &str, content: &str, priority: u8, times: u64) {
    Mock::given(path(format!("/edu/classes/{class}/assignments/{id}")))
        .and(query_param("$select", "instructions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"instructions": {"content": content}})))
        .with_priority(priority)
        .expect(times)
        .mount(mock)
        .await;
}

#[tokio::test]
async fn assignments_are_found_by_title_and_instructions() {
    let (mock, s) = both().await;
    first_delta(&mock).await;
    let osmose = json!({"id": "a1", "classId": "t1", "displayName": "Protokoll", "lastModifiedDateTime": "2026-11-03T08:00:00Z"});
    let lab =
        json!({"id": "a3", "classId": "t1", "displayName": "Labor", "lastModifiedDateTime": "2026-11-01T08:00:00Z"});
    let old = json!({"id": "a2", "classId": "old", "displayName": "Altes Referat", "lastModifiedDateTime": "2026-10-01T08:00:00Z"});
    work(&mock, json!([osmose, lab, old]), 5).await;
    instructions(&mock, "t1", "a1", "<p>Beschreibe die <b>Osmose</b> im Versuch.</p>", 5, 1).await;
    // Unchanged instructions are read once.
    instructions(&mock, "t1", "a3", "Pipette", 5, 1).await;
    instructions(&mock, "old", "a2", "", 5, 1).await;
    connect_moodle(&mock, &s).await;
    ws(&mock, "core_enrol_get_users_courses", json!([{"id": 7, "fullname": "Biologie", "shortname": "B"}])).await;
    ws(&mock, "core_course_get_contents", json!([])).await;
    ws(
        &mock,
        "mod_assign_get_assignments",
        json!({"courses": [{"id": 7, "fullname": "Biologie", "assignments": [
        {"id": 3, "cmid": 30, "course": 7, "name": "Mikroskopieren", "intro": "<p>Zeichne eine Zwiebelzelle.</p>"}]}]}),
    )
    .await;

    let found = search(&s, "q=osmose").await;
    assert_eq!(
        found["hits"],
        json!([{"kind": "task", "id": "teams:t1:a1", "title": "Protokoll", "course": "teams:t1", "place": "Bio 3A",
            "at": "", "page": null, "snippet": "Beschreibe die \u{2}Osmose\u{3} im Versuch", "modified": "2026-11-03T08:00:00Z",
            "hidden": false, "subject": null, "author": null}])
    );
    assert_eq!(ids(&search(&s, "q=zwiebelzelle&kind=task").await), ["moodle:7:30"]);
    assert!(ids(&search(&s, "q=zwiebelzelle&kind=file").await).is_empty());
    // A class without files keeps its assignments.
    assert_eq!(ids(&search(&s, "q=referat").await), ["teams:old:a2"]);

    // The own name shows; a hidden task stays, marked.
    let rename = json("PUT", "/api/v1/prefs/task/teams:t1:a1", json!({"name": "Mein Protokoll"}));
    assert_eq!(s.send(rename).await.status(), 204);
    assert_eq!(search(&s, "q=osmose").await["hits"][0]["title"], "Mein Protokoll");
    let hide = json("PUT", "/api/v1/prefs/task/moodle:7:30", json!({"hidden": true}));
    assert_eq!(s.send(hide).await.status(), 204);
    assert_eq!(search(&s, "q=zwiebelzelle").await["hits"][0]["hidden"], true);

    // The MCP tool searches the kinds its token may read.
    let token = mcp_tokens(&s, &["tasks"]).await;
    let token = token["access_token"].as_str().unwrap();
    let call = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": "search", "arguments": {"query": "osmose"}}});
    let res = body_json(s.send(mcp(token, call)).await).await;
    assert_eq!(
        res["result"]["content"][0]["text"],
        "- Mein Protokoll (Bio 3A; changed 2026-11-03) ref=task:teams:t1:a1\n  Beschreibe die **Osmose** im Versuch"
    );

    // Changed instructions are read again; a gone assignment leaves the index.
    let changed = json!({"id": "a1", "classId": "t1", "displayName": "Protokoll", "lastModifiedDateTime": "2026-11-04T08:00:00Z"});
    work(&mock, json!([changed, lab]), 1).await;
    instructions(&mock, "t1", "a1", "Diffusion", 1, 1).await;
    resync(&s).await;
    assert!(ids(&search(&s, "q=osmose").await).is_empty());
    assert_eq!(ids(&search(&s, "q=diffusion").await), ["teams:t1:a1"]);
    assert_eq!(ids(&search(&s, "q=pipette").await), ["teams:t1:a3"]);
    assert!(ids(&search(&s, "q=referat").await).is_empty());
}

#[tokio::test]
async fn pages_neither_repeat_nor_skip_hits() {
    let s = common::server(&[]).await;
    // The title and text rankings disagree, so a fused rank depends on how deep each was read.
    for n in 0..40 {
        let text = format!("{} {}", "Blatt ".repeat(n % 7 + 1), "Wort ".repeat(n * 3));
        let d = doc(&s, &format!("p{n}"), &[&text]).await;
        let title = format!("Blatt {}{}", "x ".repeat(39 - n), n);
        item(&s, &format!("drive:b!p:{n}"), "teams:p", &title, (n % 3 != 0).then_some(d)).await;
    }
    let whole = search(&s, "q=blatt&limit=50").await;
    let mut paged = vec![];
    let mut cursor = 0;
    loop {
        let found = search(&s, &format!("q=blatt&limit=7&cursor={cursor}")).await;
        paged.extend(ids(&found).into_iter().map(str::to_owned));
        match found["next"].as_u64() {
            Some(next) => cursor = next,
            None => break,
        }
    }
    assert_eq!(paged, ids(&whole));
}

#[tokio::test]
async fn the_same_bytes_read_two_ways_are_two_texts() {
    let (mock, s) = with_extractor(Some("/")).await;
    let items = json!([{"id": "root", "name": "root", "folder": {}, "root": {}},
        file("f5", "Notiz.txt", "text/plain", "h5"), file("f6", "Scan.pdf", "application/pdf", "h6")]);
    Mock::given(path(format!("{DRIVE}/root/delta")))
        .respond_with(ResponseTemplate::new(200).set_body_json(page(&mock, items, "t2")))
        .mount(&mock)
        .await;
    // Not UTF-8, so as text it has none.
    let bytes = b"%PDF-1.4 \xff\xfe obj".to_vec();
    for (id, name, mime) in [("f5", "Notiz.txt", "text/plain"), ("f6", "Scan.pdf", "application/pdf")] {
        graph(&mock, &format!("{DRIVE}/items/{id}"), json!({"name": name, "file": {"mimeType": mime}})).await;
        Mock::given(path(format!("{DRIVE}/items/{id}/content")))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(bytes.clone()))
            .mount(&mock)
            .await;
    }
    Mock::given(path("/extract"))
        .respond_with(ResponseTemplate::new(200).set_body_json(read(&[(1, "Sehr geehrte Eltern")])))
        .expect(1)
        .mount(&mock)
        .await;

    assert_eq!(ids(&search(&s, "q=eltern").await), ["drive:b!d:f6"]);
}
