//! Login, request guards, prefs and the website (AI-written).

mod common;

use axum::{body::Body, http::Request};
use common::{body, body_json, header, json, local_user, server};
use serde_json::{Value, json};
use uschool::prefs::{Kind, Prefs};

#[tokio::test]
async fn healthz() {
    let s = server(&[]).await;
    assert_eq!(body_json(s.get("/healthz").await).await, json!({"ok": true}));
}

#[tokio::test]
async fn cross_site_writes_are_refused() {
    let s = server(&[]).await;
    fn put(headers: &[(&'static str, &str)]) -> Request<Body> {
        let mut req = json("PUT", "/api/v1/prefs/chat/19:abc@thread.v2", json!({"hidden": true}));
        for (k, v) in headers {
            req.headers_mut().insert(*k, v.parse().unwrap());
        }
        req
    }

    let res = s.send(put(&[("sec-fetch-site", "cross-site")])).await;
    assert_eq!(res.status(), 403);
    assert_eq!(s.send(put(&[("sec-fetch-site", "same-site")])).await.status(), 403);
    assert_eq!(s.send(put(&[("origin", "https://evil.example"), ("host", "school.example")])).await.status(), 403);

    assert_eq!(s.send(put(&[("sec-fetch-site", "same-origin")])).await.status(), 204);
    assert_eq!(s.send(put(&[("origin", "https://school.example"), ("host", "school.example")])).await.status(), 204);
    assert_eq!(s.send(put(&[])).await.status(), 204);
}

#[tokio::test]
async fn prefs_rename_hide_and_reset() {
    let s = server(&[]).await;
    let id = "19:abc@thread.tacv2";
    let put = |body| json("PUT", &format!("/api/v1/prefs/channel/{id}"), body);
    let prefs = async || Prefs::load(&s.app.db, local_user(&s).await).await.unwrap();
    let rows = async || -> i64 { common::one(&s, "SELECT count(*) FROM item_prefs", &[]).await };

    assert_eq!(s.send(put(json!({"name": "  Mathe  ", "hidden": true}))).await.status(), 204);
    assert_eq!(prefs().await.name(Kind::Channel, id, "orig"), "Mathe");
    assert!(prefs().await.hidden(Kind::Channel, id));
    // The same id as another kind is another item.
    assert_eq!(prefs().await.name(Kind::Chat, id, "orig"), "orig");

    assert_eq!(s.send(put(json!({"hidden": false}))).await.status(), 204);
    assert_eq!(prefs().await.name(Kind::Channel, id, "orig"), "Mathe");
    assert!(!prefs().await.hidden(Kind::Channel, id));

    assert_eq!(s.send(put(json!({"name": null}))).await.status(), 204);
    assert_eq!(prefs().await.name(Kind::Channel, id, "orig"), "orig");
    assert_eq!(rows().await, 0);

    let res = s.send(json("PUT", "/api/v1/prefs/channel/a%20b", json!({}))).await;
    assert_eq!(body_json(res).await["error"], "bad_request");
    let res = s.send(json("PUT", "/api/v1/prefs/folder/x", json!({}))).await;
    assert_eq!(body_json(res).await["error"], "bad_request");
}

#[tokio::test]
async fn an_own_order_comes_first_and_the_rest_keeps_its_order() {
    let s = server(&[]).await;
    let order = |kind: &str, ids: Value| json("PUT", &format!("/api/v1/prefs/{kind}"), json!({"order": ids}));
    let sorted = async |kind| {
        let mut ids = vec!["1", "2", "3", "4"];
        Prefs::load(&s.app.db, local_user(&s).await).await.unwrap().sort(kind, &mut ids, |i| *i);
        ids
    };

    assert_eq!(s.send(order("book", json!(["3", "1"]))).await.status(), 204);
    assert_eq!(sorted(Kind::Book).await, ["3", "1", "2", "4"]);
    assert_eq!(sorted(Kind::Course).await, ["1", "2", "3", "4"]);

    // Channels are ordered per team: another team's order leaves these in place.
    assert_eq!(s.send(order("channel", json!(["4", "2"]))).await.status(), 204);
    assert_eq!(s.send(order("channel", json!(["9", "8"]))).await.status(), 204);
    assert_eq!(sorted(Kind::Channel).await, ["4", "2", "1", "3"]);

    let res = s.send(order("book", json!(["ok", "not ok"]))).await;
    assert_eq!(body_json(res).await["error"], "bad_request");
}

/// Prefs grow with every new id a request names: each user and list keeps a bounded number.
#[tokio::test]
async fn prefs_have_a_row_limit() {
    let s = server(&[]).await;
    let ids = |from: usize| (from..from + 1000).map(|i| i.to_string()).collect::<Vec<_>>();
    let order = |ids: &[String]| json("PUT", "/api/v1/prefs/chat", json!({"order": ids}));
    let hide = |id: &str| json("PUT", &format!("/api/v1/prefs/chat/{id}"), json!({"hidden": true}));
    for from in (0..5000).step_by(1000) {
        assert_eq!(s.send(order(&ids(from))).await.status(), 204);
    }

    assert_eq!(s.send(order(&ids(5000))).await.status(), 400);
    assert_eq!(s.send(hide("new")).await.status(), 400);
    assert_eq!(s.send(order(&ids(0))).await.status(), 204);
    assert_eq!(s.send(hide("1")).await.status(), 204);
    assert_eq!(s.send(json("PUT", "/api/v1/prefs/book/new", json!({"hidden": true}))).await.status(), 204);
}

#[tokio::test]
async fn bad_json_is_a_bad_request() {
    let s = server(&[]).await;
    let req = Request::put("/api/v1/prefs/chat/19:abc@thread.v2")
        .header("content-type", "application/json")
        .body(Body::from("{"))
        .unwrap();
    let res = s.send(req).await;
    assert_eq!(res.status(), 400);
    assert_eq!(body_json(res).await["error"], "bad_request");
}

#[tokio::test]
async fn old_host_names_move_to_the_canonical_host() {
    let s = server(&["--canonical-host", "school.galsever.com"]).await;
    let get = |host: &str, path: &str| Request::get(path).header("host", host).body(Body::empty()).unwrap();

    let res = s.send(get("teams.galsever.com", "/chats?x=1")).await;
    assert_eq!(res.status(), 308);
    assert_eq!(header(&res, "location"), "https://school.galsever.com/chats?x=1");

    for (host, path) in [
        ("teams.galsever.com", "/api/v1/me"),
        ("teams.galsever.com", "/healthz"),
        ("school.galsever.com", "/chats"),
        ("evilgalsever.com", "/chats"),
        ("localhost:8000", "/chats"),
    ] {
        assert_ne!(s.send(get(host, path)).await.status(), 308, "{host}{path}");
    }
}

#[tokio::test]
async fn website_serves_the_spa() {
    let s = server(&[]).await;
    let web = &s.app.config.web_dir;

    let res = s.get("/chats").await;
    assert_eq!(res.status(), 503);
    assert_eq!(body_json(res).await["error"], "unavailable");

    std::fs::create_dir_all(web.join("assets")).unwrap();
    std::fs::write(web.join("index.html"), "<html>app</html>").unwrap();
    std::fs::write(web.join("assets/app-123.js"), "js").unwrap();
    std::fs::write(web.join("favicon.svg"), "<svg/>").unwrap();

    for path in ["/", "/chats/19:abc"] {
        let res = s.get(path).await;
        assert_eq!(res.status(), 200, "{path}");
        assert_eq!(header(&res, "cache-control"), "no-cache", "{path}");
        assert_eq!(body(res).await, b"<html>app</html>", "{path}");
    }

    let res = s.get("/assets/app-123.js").await;
    assert_eq!(header(&res, "cache-control"), "public, max-age=31536000, immutable");
    assert_eq!(body(res).await, b"js");

    assert_eq!(s.get("/assets/missing.js").await.status(), 404);
    for path in ["/assets/../index.html", "/..%2f..%2fetc/passwd", "/assets/..%2f..%2f..%2fetc/passwd"] {
        assert!(!String::from_utf8(body(s.get(path).await).await).unwrap().contains("root:"), "{path}");
    }
    assert_eq!(body(s.get("/favicon.svg").await).await, b"<svg/>");

    std::fs::write(web.join("assets/app-123.js.br"), "js-br").unwrap();
    std::fs::write(web.join("index.html.br"), "app-br").unwrap();
    for (path, copy) in [("/assets/app-123.js", "js-br"), ("/chats", "app-br")] {
        let res = s.send(Request::get(path).header("accept-encoding", "br").body(Body::empty()).unwrap()).await;
        assert_eq!(header(&res, "content-encoding"), "br", "{path}");
        assert_eq!(header(&res, "vary"), "accept-encoding", "{path}");
        assert_eq!(body(res).await, copy.as_bytes(), "{path}");
    }

    let res = s.get("/api/nope").await;
    assert_eq!(res.status(), 404);
    assert_eq!(body_json(res).await["error"], "not_found");
}

#[tokio::test]
async fn responses_carry_the_security_headers() {
    let s = server(&["--public-url", "https://school.example"]).await;
    let web = &s.app.config.web_dir;
    std::fs::create_dir_all(web).unwrap();
    std::fs::write(web.join("index.html"), "<html>app</html>").unwrap();

    let page = s.get("/chats").await;
    let csp = header(&page, "content-security-policy").to_owned();
    for directive in ["script-src 'self'", "object-src 'none'", "base-uri 'none'", "frame-ancestors 'none'"] {
        assert!(csp.contains(directive), "{csp}");
    }
    for res in [page, s.get("/healthz").await, s.get("/api/nope").await] {
        assert_eq!(header(&res, "x-content-type-options"), "nosniff");
        assert!(header(&res, "content-security-policy").contains("frame-ancestors 'none'"));
        assert_eq!(header(&res, "strict-transport-security"), "max-age=31536000");
    }

    // HTTP only: browsers ignore the header there anyway, and a later HTTPS origin starts clean.
    let plain = server(&["--public-url", "http://localhost:8788"]).await;
    assert_eq!(header(&plain.get("/healthz").await, "strict-transport-security"), "");
}

#[tokio::test]
async fn settings_are_set_listed_and_removed() {
    let s = server(&[]).await;
    let put = |key: &str, body| json("PUT", &format!("/api/v1/settings/{key}"), body);
    let all = async || body_json(s.get("/api/v1/settings").await).await;

    assert_eq!(s.send(put("nav-order", json!(["mail", "chats"]))).await.status(), 204);
    assert_eq!(s.send(put("book-page:12", json!(7))).await.status(), 204);
    assert_eq!(s.send(put("book-page:12", json!(8))).await.status(), 204);
    assert_eq!(all().await, json!({"nav-order": ["mail", "chats"], "book-page:12": 8}));

    assert_eq!(s.send(put("nav-order", Value::Null)).await.status(), 204);
    assert_eq!(all().await, json!({"book-page:12": 8}));

    assert_eq!(s.send(put("Bad%20key", json!(1))).await.status(), 400);
    assert_eq!(s.send(put("big", json!("x".repeat(5000)))).await.status(), 400);
}
