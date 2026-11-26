//! The search by meaning against a mock embedder and the real Postgres at `TEST_VECTORS_URL` (AI-written).

mod common;

use std::time::Duration;

use deadpool_postgres::tokio_postgres::{self, NoTls};
use serde_json::{Value, json};
use url::Url;
use wiremock::{Mock, MockServer, Request, ResponseTemplate, matchers::path};

/// A vector along `axis`: texts about light point one way, all others another.
fn vector(text: &str) -> Vec<f32> {
    let axis = if ["licht", "sonne", "chlorophyll"].iter().any(|w| text.to_lowercase().contains(w)) { 0 } else { 1 };
    let mut v = vec![0.01; 1024];
    v[axis] = 1.0;
    v
}

async fn embedder() -> MockServer {
    let mock = MockServer::start().await;
    Mock::given(path("/info"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"model_id": "test/model"})))
        .mount(&mock)
        .await;
    Mock::given(path("/embed"))
        .respond_with(|r: &Request| {
            let body: Value = r.body_json().unwrap();
            let out: Vec<_> = body["inputs"].as_array().unwrap().iter().map(|t| vector(t.as_str().unwrap())).collect();
            ResponseTemplate::new(200).set_body_json(out)
        })
        .mount(&mock)
        .await;
    mock
}

/// A database of its own, so tests don't drop each other's vectors.
async fn store() -> String {
    let base = std::env::var("TEST_VECTORS_URL").expect("TEST_VECTORS_URL names a Postgres with pgvector");
    let (pg, conn) = tokio_postgres::connect(&base, NoTls).await.unwrap();
    tokio::spawn(conn);
    let name = format!("t{}", rand::random::<u64>());
    pg.batch_execute(&format!("CREATE DATABASE {name}")).await.unwrap();
    format!("{base} dbname={name}")
}

async fn server(embed: &str) -> common::Server {
    let store = store().await;
    common::server_with(&[], |c| {
        c.embed_url = Some(Url::parse(embed).unwrap());
        c.vectors_url = Some(store);
    })
}

fn file(s: &common::Server, id: &str, title: &str, text: &str) {
    let user = common::local_user(s);
    s.app
        .db
        .write(|c| {
            let sync = "INSERT OR IGNORE INTO cursors (user_id, source, cursor, synced_at)
                        VALUES (?1, 'sync', NULL, unixepoch())";
            c.execute(sync, [user])?;
            c.execute("INSERT INTO docs (hash) VALUES (?1)", [id.as_bytes()])?;
            let doc = c.last_insert_rowid();
            c.execute("INSERT INTO chunks (doc_id, n, at, text) VALUES (?1, 0, '', ?2)", (doc, text))?;
            let sql = "INSERT INTO items (user_id, ref, kind, parent, place, title, mime, version, size, doc_id)
                       VALUES (?1, ?2, 'file', 'teams:c', 'P', ?3, 'text/plain', 'v', 9, ?4)";
            c.execute(sql, (user, id, title, doc))
        })
        .unwrap();
}

async fn ids(s: &common::Server, q: &str) -> Vec<String> {
    let found = common::body_json(s.get(&format!("/api/v1/search?q={q}")).await).await;
    found["hits"].as_array().unwrap().iter().map(|h| h["id"].as_str().unwrap().to_owned()).collect()
}

#[tokio::test]
async fn files_are_found_by_meaning_without_a_shared_word() {
    let mock = embedder().await;
    let s = server(&mock.uri()).await;
    file(&s, "drive:b!d:f1", "eins.txt", "Das Chlorophyll fängt Licht.");
    file(&s, "drive:b!d:f2", "zwei.txt", "Die Zelle teilt sich.");
    tokio::spawn(uschool::search::embed(s.app.clone()));

    let mut found = vec![];
    for _ in 0..250 {
        found = ids(&s, "sonnenstrahlen").await;
        if !found.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(found[0], "drive:b!d:f1");
    // A word match still ranks first.
    assert_eq!(ids(&s, "zelle").await[0], "drive:b!d:f2");
}

#[tokio::test]
async fn the_search_answers_by_words_while_the_embedder_is_down() {
    let s = server("http://127.0.0.1:9").await;
    file(&s, "drive:b!d:f1", "eins.txt", "Das Chlorophyll fängt Licht.");
    tokio::spawn(uschool::search::embed(s.app.clone()));
    assert_eq!(ids(&s, "licht").await, ["drive:b!d:f1"]);
}

#[tokio::test]
async fn book_pages_are_found_by_meaning_and_only_by_their_owner() {
    let mock = embedder().await;
    let s = server(&mock.uri()).await;
    let (user, other) = (common::local_user(&s).0, common::local_user(&s).0 + 1);
    s.app
        .db
        .write(|c| {
            let book = "INSERT INTO books (user_id, id, code, title, publisher, state) VALUES (?1, 1, 'c', 'Bio', 'p', 'ready')";
            let page = "INSERT INTO book_pages (user_id, book_id, n, label, runs, text) VALUES (?1, 1, ?2, ?3, '[]', ?4)";
            c.execute("INSERT INTO users (id, issuer, subject, created_at) VALUES (?1, 'i', 'other', 0)", [other])?;
            c.execute(book, [user])?;
            c.execute(book, [other])?;
            c.execute(page, (user, 1, "7", "Die Zelle teilt sich."))?;
            c.execute(page, (user, 2, "8", "Das Chlorophyll fängt Licht."))?;
            c.execute(page, (other, 1, "3", "Die Sonne scheint auf das Blatt."))
        })
        .unwrap();
    tokio::spawn(uschool::search::embed(s.app.clone()));

    let mut found = Value::Null;
    for _ in 0..250 {
        found = common::body_json(s.get("/api/v1/search?q=sonnenstrahlen").await).await;
        if !found["hits"].as_array().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let pages: Vec<(&str, i64)> = found["hits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| (h["kind"].as_str().unwrap(), h["page"].as_i64().unwrap()))
        .collect();
    assert_eq!(pages[0], ("book", 2));
    assert_eq!(pages.len(), 2, "the other user's page stays out: {found}");
}
