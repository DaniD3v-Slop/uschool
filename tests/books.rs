//! Books routes against a mocked digi4school and viewer host, no real account. Written by an AI.

mod common;

use std::time::Duration;

use common::{body, body_json, header, json};
use serde_json::{Value, json};
use url::Url;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{method, path},
};

struct Fake {
    site: MockServer,
    viewer: MockServer,
    s: common::Server,
}

const INDEX: &str = r#"<html><head><meta name="pageLabels" content="Cover,1"><meta name="pageCount" content="2"></head>
<body><script>IDRViewer.makeNavBar(2)</script></body></html>"#;

const CONTENT: &str = r#"<pdf2xml>
<page number="1" position="absolute" top="0" left="0" height="200" width="100">
<text top="10" left="10" width="80" height="10" font="0">Die Stra&#223;e der Mathematik</text>
</page>
<page number="2" position="absolute" top="0" left="0" height="200" width="100">
<text top="10" left="10" width="80" height="10" font="0">Kapitel <b>and</b> &#220;bungen</text>
</page>
</pdf2xml>"#;

fn svg(image: bool) -> String {
    let image = if image { r#"<image xlink:href="img/a.png" width="5" height="5"/>"# } else { "" };
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 200">{image}<use xlink:href="#g" transform="matrix(1,0,0,1,10,18)"/></svg>"##
    )
}

async fn get(mock: &MockServer, at: &str, answer: ResponseTemplate) {
    Mock::given(method("GET")).and(path(at)).respond_with(answer).mount(mock).await;
}

fn ok(body: impl Into<Vec<u8>>, mime: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(body.into(), mime)
}

async fn fake() -> Fake {
    fake_with(|_| {}).await
}

async fn fake_with(tweak: impl FnOnce(&mut uschool::config::Config)) -> Fake {
    let (site, viewer) = (MockServer::start().await, MockServer::start().await);
    let base = Url::parse(&format!("{}/", site.uri())).unwrap();
    let s = common::server_with(&[], |c| {
        c.upstreams.books = digi4school::Sites { base, domains: vec!["127.0.0.1".into()] };
        tweak(c);
    })
    .await;

    let shelf = json!({"books": [
        {"id": 1, "code": "B1", "title": "Mathe", "publisher": "Verlag"},
        {"id": 1, "code": "B1", "title": "Mathe", "publisher": "Verlag"},
        {"id": 2, "code": 7, "title": " Deutsch ", "publisher": "Verlag"},
    ]});
    get(&site, "/br/xhr/v2/synch", ResponseTemplate::new(200).set_body_json(shelf)).await;
    let form = format!(r#"<form action="{}/lti" method="post"><input name="k" value="v"></form>"#, viewer.uri());
    get(&site, "/ebook/B1", ok(form, "text/html")).await;
    let to_book = ResponseTemplate::new(302).insert_header("location", format!("{}/ebook/B1/index.html", viewer.uri()));
    Mock::given(method("POST")).and(path("/lti")).respond_with(to_book).mount(&viewer).await;

    let files: [(&str, Vec<u8>, &str); 7] = [
        ("index.html", INDEX.into(), "text/html"),
        ("assets/content.xml", CONTENT.into(), "text/xml"),
        ("1.svg", svg(true).into(), "image/svg+xml"),
        ("2.svg", svg(false).into(), "image/svg+xml"),
        // a type that would close the attribute it is written into
        ("img/a.png", b"PNG".to_vec(), r#"image/png" onload="x"#),
        (
            "bookmarks/bookmarks.js",
            br#"var bookmarks = [{"title": "Kapitel", "page": 2}];"#.to_vec(),
            "text/javascript",
        ),
        ("thumbnails/1.jpg", b"JPG".to_vec(), "image/jpeg"),
    ];
    for (file, bytes, mime) in files {
        get(&viewer, &format!("/ebook/B1/{file}"), ok(bytes, mime)).await;
    }
    Fake { site, viewer, s }
}

async fn accepts(f: &Fake) {
    let answer = ResponseTemplate::new(200).set_body_string("OK").insert_header("set-cookie", "digi4s=SESS; Path=/");
    Mock::given(method("POST")).and(path("/br/xhr/login")).respond_with(answer).mount(&f.site).await;
}

async fn connect(f: &Fake, password: &str) -> u16 {
    let login = json!({"user": "me@example.com", "password": password});
    f.s.send(json("PUT", "/api/v1/connections/digi4school", login)).await.status().as_u16()
}

async fn logins(mock: &MockServer) -> usize {
    mock.received_requests().await.unwrap().iter().filter(|r| r.url.path() == "/br/xhr/login").count()
}

async fn hits(f: &Fake, at: &str) -> Vec<Value> {
    body_json(f.s.get(at).await).await.as_array().unwrap().clone()
}

/// Opens book 1 and waits until its download ends.
async fn download(f: &Fake) -> Value {
    assert_eq!(f.s.send(json("POST", "/api/v1/books/1/open", json!({}))).await.status(), 200);
    for _ in 0..200 {
        let book = body_json(f.s.get("/api/v1/books/1").await).await;
        if book["state"] == "ready" || book["state"] == "error" {
            return book;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("the download did not end");
}

#[tokio::test]
async fn a_rejected_login_is_never_sent_again() {
    let f = fake().await;
    let reject = ResponseTemplate::new(200).set_body_string("KO");
    Mock::given(method("POST")).and(path("/br/xhr/login")).respond_with(reject).mount(&f.site).await;

    assert_eq!(connect(&f, "wrong").await, 400);
    assert_eq!(connect(&f, "wrong").await, 400);
    // Another password waits for the cooldown.
    assert_eq!(connect(&f, "other").await, 400);
    assert_eq!(logins(&f.site).await, 1);
    assert_eq!(common::connection(&f.s, "digi4school").await["connected"], false);
}

#[tokio::test]
async fn concurrent_requests_fetch_the_shelf_once() {
    let f = fake().await;
    accepts(&f).await;
    assert_eq!(connect(&f, "pw").await, 204);
    let slow = ResponseTemplate::new(200).set_body_json(json!({"books": []})).set_delay(Duration::from_millis(200));
    let shelf = Mock::given(method("GET")).and(path("/br/xhr/v2/synch")).respond_with(slow);
    shelf.with_priority(1).mount(&f.site).await;

    let answers = futures_util::future::join_all((0..8).map(|_| f.s.get("/api/v1/books"))).await;
    assert!(answers.iter().all(|r| r.status() == 200));
    let synchs = async || {
        let seen = f.site.received_requests().await.unwrap();
        seen.iter().filter(|r| r.url.path() == "/br/xhr/v2/synch").count()
    };
    assert_eq!(synchs().await, 1);

    assert_eq!(f.s.send(common::fresh("/api/v1/books")).await.status(), 200);
    assert_eq!(synchs().await, 2, "no-cache reads the shelf again");
}

#[tokio::test]
async fn a_forgotten_login_ends_the_session() {
    let f = fake().await;
    accepts(&f).await;
    assert_eq!(connect(&f, "pw").await, 204);
    let forget = json("DELETE", "/api/v1/connections/digi4school", json!({}));
    assert_eq!(f.s.send(forget).await.status(), 204);

    let before = f.site.received_requests().await.unwrap().len();
    let shelf = body_json(f.s.get("/api/v1/books").await).await;
    assert_eq!((&shelf["connected"], &shelf["user"]), (&json!(false), &json!("")));
    assert_eq!(f.site.received_requests().await.unwrap().len(), before);
}

#[tokio::test]
async fn the_session_is_kept_instead_of_the_password() {
    let f = fake().await;
    assert_eq!(f.s.get("/api/v1/books").await.status(), 200);
    accepts(&f).await;
    assert_eq!(connect(&f, "pw").await, 204);
    assert_eq!(logins(&f.site).await, 1);

    let shelf = body_json(f.s.get("/api/v1/books").await).await;
    assert_eq!(
        (shelf["connected"].clone(), shelf["blocked"].clone(), shelf["user"].clone()),
        (json!(true), json!(false), json!("me@example.com"))
    );
    let books: Vec<(Value, Value, Value)> = shelf["books"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| (b["id"].clone(), b["code"].clone(), b["state"].clone()))
        .collect();
    assert_eq!(books, [(json!(1), json!("B1"), json!("none")), (json!(2), json!("7"), json!("none"))]);

    let rename = json!({"name": "Own", "hidden": true});
    assert_eq!(f.s.send(json("PUT", "/api/v1/prefs/book/2", rename)).await.status(), 204);
    assert_eq!(f.s.send(json("PUT", "/api/v1/prefs/book", json!({"order": ["2"]}))).await.status(), 204);
    let shelf = body_json(f.s.get("/api/v1/books").await).await;
    let first = &shelf["books"][0];
    assert_eq!((&first["id"], &first["name"], &first["hidden"]), (&json!(2), &json!("Own"), &json!(true)));
    assert_ne!(first["original"], "Own");

    let stored: String = common::one(&f.s, "SELECT data FROM logins", &[]).await;
    assert!(stored.contains("SESS") && !stored.contains("pw"), "{stored}");
}

#[tokio::test]
async fn an_ended_session_asks_for_a_new_login() {
    let f = fake().await;
    accepts(&f).await;
    assert_eq!(connect(&f, "pw").await, 204);
    let ended = ResponseTemplate::new(260);
    Mock::given(path("/br/xhr/v2/synch")).respond_with(ended).with_priority(1).mount(&f.site).await;

    let shelf = body_json(f.s.send(common::fresh("/api/v1/books")).await).await;
    assert_eq!((shelf["connected"].clone(), shelf["blocked"].clone()), (json!(true), json!(true)));
    let open = f.s.send(json("POST", "/api/v1/books/1/open", json!({}))).await;
    assert_eq!(open.status(), 409);
    let body = body_json(open).await;
    assert_eq!((&body["error"], &body["service"]), (&json!("not_connected"), &json!("digi4school")));
}

#[tokio::test]
async fn a_downloaded_book_has_pages_text_and_search() {
    let f = fake().await;
    accepts(&f).await;
    assert_eq!(connect(&f, "pw").await, 204);

    let book = download(&f).await;
    assert_eq!(book["state"], "ready", "{book}");
    assert_eq!((book["done"].clone(), book["text"].clone()), (json!(2), json!(true)));
    assert_eq!(
        book["pages"],
        json!([{"label": "Cover", "w": 100.0, "h": 200.0}, {"label": "1", "w": 100.0, "h": 200.0}])
    );
    assert_eq!(book["toc"], json!([{"title": "Kapitel", "page": 2}]));

    let page = f.s.get("/api/v1/books/1/pages/1.svg").await;
    assert_eq!(header(&page, "content-type"), "image/svg+xml");
    assert!(header(&page, "content-security-policy").contains("sandbox"));
    let page = String::from_utf8(body(page).await).unwrap();
    assert!(page.contains(r#"xlink:href="data:image/png;base64,UE5H""#), "{page}");
    assert_eq!(f.s.get("/api/v1/books/1/pages/3.svg").await.status(), 404);

    // The first request compresses the page into a file next to it; later ones send that file.
    let br = axum::http::Request::get("/api/v1/books/1/pages/1.svg").header("accept-encoding", "br");
    let res = f.s.send(br.body(axum::body::Body::empty()).unwrap()).await;
    assert_eq!(header(&res, "content-encoding"), "br");
    let mut svg = String::new();
    std::io::Read::read_to_string(&mut brotli::Decompressor::new(&body(res).await[..], 4096), &mut svg).unwrap();
    assert_eq!(svg, page);
    let books = f.s.app.config.data_dir.join("books");
    let user = std::fs::read_dir(&books).unwrap().next().unwrap().unwrap().path();
    assert!(user.join("1/p/1.svg.br").is_file());
    assert_eq!(body(f.s.get("/api/v1/books/1/cover.jpg").await).await, b"JPG");

    let runs = body_json(f.s.get("/api/v1/books/1/text/2").await).await;
    assert_eq!(runs[0][4], "Kapitel and Übungen");

    for (q, page) in [("strasse", 1), ("STRASS", 1), ("Mathem", 1), ("ubung", 2), ("and", 2)] {
        let found = hits(&f, &format!("/api/v1/books/search?q={q}")).await;
        assert_eq!(found.iter().map(|h| h["page"].clone()).collect::<Vec<_>>(), [json!(page)], "{q}");
        assert_eq!(found[0]["title"], "Mathe");
    }
    let found = hits(&f, "/api/v1/books/search?q=kapitel&book=1").await;
    assert_eq!((found[0]["title"].clone(), found[0]["label"].clone()), (json!("Mathe"), json!("1")));
    assert!(found[0]["snippet"].as_str().unwrap().contains("\u{2}Kapitel\u{3}"));
}

#[tokio::test]
async fn a_lost_viewer_session_opens_the_book_again() {
    let f = fake().await;
    accepts(&f).await;
    assert_eq!(connect(&f, "pw").await, 204);
    let away = ResponseTemplate::new(302).insert_header("location", format!("{}/login", f.site.uri()));
    Mock::given(path("/ebook/B1/2.svg")).respond_with(away).with_priority(1).up_to_n_times(1).mount(&f.viewer).await;

    assert_eq!(download(&f).await["state"], "ready");
    let launches = f.site.received_requests().await.unwrap().iter().filter(|r| r.url.path() == "/ebook/B1").count();
    assert_eq!(launches, 2);
}

#[tokio::test]
async fn removing_a_book_drops_its_text() {
    let f = fake().await;
    accepts(&f).await;
    assert_eq!(connect(&f, "pw").await, 204);
    assert_eq!(download(&f).await["state"], "ready");

    assert_eq!(f.s.send(json("DELETE", "/api/v1/books/1", json!({}))).await.status(), 204);
    assert_eq!(f.s.get("/api/v1/books/1").await.status(), 404);
    assert!(hits(&f, "/api/v1/books/search?q=kapitel").await.is_empty());
    let left: i64 = common::one(&f.s, "SELECT count(*) FROM book_pages", &[]).await;
    assert_eq!(left, 0);
}

#[tokio::test]
async fn a_full_quota_stops_the_download() {
    let f = fake_with(|c| c.book_quota_gb = 0).await;
    accepts(&f).await;
    assert_eq!(connect(&f, "pw").await, 204);

    let book = download(&f).await;
    assert_eq!(book["state"], "error");
    assert_eq!(book["error"], "Your books take up the 0 GB this server allows; remove one to download more");
}

#[tokio::test]
async fn a_bad_path_gets_the_json_error() {
    let f = fake().await;
    let res = f.s.get("/api/v1/books/abc").await;
    assert_eq!(res.status(), 400);
    assert_eq!(body_json(res).await["error"], "bad_request");
}

#[tokio::test]
async fn a_book_whose_files_are_gone_downloads_them_again() {
    let f = fake().await;
    accepts(&f).await;
    assert_eq!(connect(&f, "pw").await, 204);
    assert_eq!(download(&f).await["state"], "ready");

    // A volume restored from before the download.
    let user = common::local_user(&f.s).await.0.to_string();
    std::fs::remove_dir_all(f.s.app.config.data_dir.join("books").join(&user).join("1")).unwrap();
    let book = body_json(f.s.get("/api/v1/books/1").await).await;
    assert_eq!(book["state"], "partial", "{book}");
    assert_eq!(hits(&f, "/api/v1/books/search?q=kapitel").await.len(), 1);

    assert_eq!(download(&f).await["state"], "ready");
    assert_eq!(f.s.get("/api/v1/books/1/pages/1.svg").await.status(), 200);
}

#[tokio::test]
async fn the_start_drops_files_no_book_has() {
    let f = fake().await;
    accepts(&f).await;
    assert_eq!(connect(&f, "pw").await, 204);
    assert_eq!(download(&f).await["state"], "ready");

    // A database restored from before these books.
    let books = f.s.app.config.data_dir.join("books");
    let user = books.join(common::local_user(&f.s).await.0.to_string());
    for dir in [user.join("99/p"), books.join("424242/5")] {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("1.svg"), "<svg/>").unwrap();
    }
    uschool::App::new(f.s.app.config.clone()).await.unwrap();

    assert!(user.join("1/p/1.svg").is_file());
    assert!(!user.join("99").exists() && !books.join("424242").exists());
}
