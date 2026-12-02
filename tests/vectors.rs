//! The search by meaning against a mock embedder and the real Postgres at `TEST_DATABASE_URL` (AI-written).

mod common;

use std::time::Duration;

use serde_json::{Value, json};
use url::Url;
use wiremock::{
    Mock, MockServer, Request, ResponseTemplate,
    matchers::{body_partial_json, header, method, path},
};

/// A vector along `axis`: texts about light point one way, all others another. The length tilts it a little, so no
/// two texts tie.
fn vector(text: &str) -> Vec<f32> {
    let axis = if ["licht", "sonne", "chlorophyll"].iter().any(|w| text.to_lowercase().contains(w)) { 0 } else { 1 };
    let mut v = vec![0.01; 1024];
    v[axis] = 1.0;
    v[2] = text.len() as f32 / 100.0;
    v
}

/// An OpenAI-compatible embedder that answers only for the configured model and token, listing the vectors in reverse
/// as the API allows.
async fn embedder() -> MockServer {
    let mock = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/embeddings"))
        .and(header("authorization", "Bearer et"))
        .and(body_partial_json(json!({"model": "test/model"})))
        .respond_with(|r: &Request| {
            let body: Value = r.body_json().unwrap();
            let mut data: Vec<_> = body["input"]
                .as_array()
                .unwrap()
                .iter()
                .enumerate()
                .map(|(i, t)| json!({"object": "embedding", "index": i, "embedding": vector(t.as_str().unwrap())}))
                .collect();
            data.reverse();
            ResponseTemplate::new(200).set_body_json(json!({"object": "list", "data": data, "model": "test/model"}))
        })
        .mount(&mock)
        .await;
    mock
}

async fn server(embed: &str) -> common::Server {
    common::server_with(&[], |c| {
        c.embed_url = Some(Url::parse(&format!("{embed}/v1")).unwrap());
        c.embed_model = Some("test/model".into());
        c.embed_token = Some("et".into());
    })
    .await
}

async fn file(s: &common::Server, id: &str, title: &str, text: &str) {
    let user = common::local_user(s).await;
    let c = s.app.db.conn().await.unwrap();
    let sync = "INSERT INTO cursors (user_id, source, cursor, synced_at)
                VALUES ($1, 'sync', NULL, extract(epoch FROM now())::bigint) ON CONFLICT DO NOTHING";
    c.execute(sync, &[&user]).await.unwrap();
    let doc: i64 =
        c.query_one("INSERT INTO docs (hash) VALUES ($1) RETURNING id", &[&id.as_bytes()]).await.unwrap().get(0);
    c.execute("INSERT INTO chunks (doc_id, n, at, text) VALUES ($1, 0, '', $2)", &[&doc, &text]).await.unwrap();
    let sql = "INSERT INTO items (user_id, ref, kind, parent, place, title, mime, version, size, doc_id)
               VALUES ($1, $2, 'file', 'teams:c', 'P', $3, 'text/plain', 'v', 9, $4)";
    c.execute(sql, &[&user, &id, &title, &doc]).await.unwrap();
}

async fn ids(s: &common::Server, q: &str) -> Vec<String> {
    let found = common::body_json(s.get(&format!("/api/v1/search?q={q}")).await).await;
    found["hits"].as_array().unwrap().iter().map(|h| h["id"].as_str().unwrap().to_owned()).collect()
}

#[tokio::test]
async fn files_are_found_by_meaning_without_a_shared_word() {
    let mock = embedder().await;
    let s = server(&mock.uri()).await;
    file(&s, "drive:b!d:f1", "eins.txt", "Das Chlorophyll fängt Licht.").await;
    file(&s, "drive:b!d:f2", "zwei.txt", "Die Zelle teilt sich.").await;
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
    file(&s, "drive:b!d:f1", "eins.txt", "Das Chlorophyll fängt Licht.").await;
    tokio::spawn(uschool::search::embed(s.app.clone()));
    assert_eq!(ids(&s, "licht").await, ["drive:b!d:f1"]);
}

#[tokio::test]
async fn book_pages_are_found_by_meaning_and_only_by_their_owner() {
    let mock = embedder().await;
    let s = server(&mock.uri()).await;
    let (user, other) = (common::local_user(&s).await.0, common::local_user(&s).await.0 + 1);
    let c = s.app.db.conn().await.unwrap();
    let book =
        "INSERT INTO books (user_id, id, code, title, publisher, state) VALUES ($1, 1, 'c', 'Bio', 'p', 'ready')";
    let page = "INSERT INTO book_pages (user_id, book_id, n, label, runs, text) VALUES ($1, 1, $2, $3, '[]', $4)";
    c.execute("INSERT INTO users (id, issuer, subject, created_at) VALUES ($1, 'i', 'other', 0)", &[&other])
        .await
        .unwrap();
    c.execute(book, &[&user]).await.unwrap();
    c.execute(book, &[&other]).await.unwrap();
    c.execute(page, &[&user, &1i64, &"7", &"Die Zelle teilt sich."]).await.unwrap();
    c.execute(page, &[&user, &2i64, &"8", &"Das Chlorophyll fängt Licht."]).await.unwrap();
    c.execute(page, &[&other, &1i64, &"3", &"Die Sonne scheint auf das Blatt."]).await.unwrap();
    drop(c);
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

#[tokio::test]
async fn vectors_of_another_model_and_of_texts_gone_stay_out_of_the_search() {
    let mock = embedder().await;
    let s = server(&mock.uri()).await;
    file(&s, "drive:b!d:f1", "eins.txt", "Das Chlorophyll fängt Licht.").await;
    file(&s, "drive:b!d:f2", "zwei.txt", "Die Zelle teilt sich.").await;
    // Another model put the cell text right onto the query: a search that read its vectors would find it first.
    let query = pgvector::Vector::from(vector("sonnenstrahlen"));
    let old = "INSERT INTO embeddings (model, hash, v) VALUES ('old/model', sha256(convert_to('Die Zelle teilt sich.', 'UTF8')), $1)";
    let c = s.app.db.conn().await.unwrap();
    c.execute(old, &[&query]).await.unwrap();
    c.execute("INSERT INTO embeddings (model, hash, v) VALUES ('test/model', 'gone', $1)", &[&query]).await.unwrap();
    drop(c);
    tokio::spawn(uschool::search::embed(s.app.clone()));

    let mut found = vec![];
    for _ in 0..250 {
        found = ids(&s, "sonnenstrahlen").await;
        if found.len() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(found[0], "drive:b!d:f1");
    let kept: i64 =
        common::one(&s, "SELECT count(*) FROM embeddings WHERE model = 'old/model' OR hash = 'gone'", &[]).await;
    assert_eq!(kept, 2);
}

/// The next `status` event of a status stream, waiting at most two seconds.
async fn next_status(events: &mut axum::body::BodyDataStream) -> Value {
    use futures_util::StreamExt;

    let frame = tokio::time::timeout(Duration::from_secs(2), events.next()).await.expect("an event").unwrap().unwrap();
    let frame = String::from_utf8(frame.to_vec()).unwrap();
    let data = frame.strip_prefix("event: status\ndata: ").expect("a status event");
    serde_json::from_str(data.trim_end()).unwrap()
}

#[tokio::test]
async fn the_status_stream_follows_the_embedding() {
    let mock = embedder().await;
    let s = server(&mock.uri()).await;
    file(&s, "drive:b!d:f1", "eins.txt", "Das Chlorophyll fängt Licht.").await;
    file(&s, "drive:b!d:f2", "zwei.txt", "Die Zelle teilt sich.").await;
    let mut events = s.get("/api/v1/search/status/events").await.into_body().into_data_stream();
    let status = next_status(&mut events).await;
    assert_eq!((&status["texts"], &status["embedded"]), (&json!(2), &json!(0)));

    tokio::spawn(uschool::search::embed(s.app.clone()));
    let status = next_status(&mut events).await;
    assert_eq!((&status["texts"], &status["embedded"]), (&json!(2), &json!(2)));
}
