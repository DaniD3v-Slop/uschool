//! Login, request guards, prefs and the website (AI-written).

mod common;

use axum::{body::Body, http::Request};
use common::{body, body_json, json, server};
use serde_json::json;

fn header<'a>(res: &'a axum::http::Response<Body>, name: &str) -> &'a str {
    res.headers().get(name).map_or("", |v| v.to_str().unwrap())
}

#[tokio::test]
async fn healthz() {
    let s = server(&[]);
    assert_eq!(body_json(s.get("/healthz").await).await, json!({"ok": true}));
}

#[tokio::test(start_paused = true)]
async fn password_login_guards_the_api() {
    let s = server(&["--app-auth", "password", "--app-password", "secret"]);

    let res = s.send(json("PUT", "/api/prefs/0123456789", json!({"hidden": true}))).await;
    assert_eq!(res.status(), 401);
    assert_eq!(body_json(res).await["error"], "login_required");
    assert_eq!(body_json(s.get("/api/auth/me").await).await, json!({"authenticated": false}));

    let res = s.send(json("POST", "/api/auth/login", json!({"password": "nope"}))).await;
    assert_eq!(res.status(), 401);
    assert_eq!(body_json(res).await["error"], "bad_password");

    let res = s.send(json("POST", "/api/auth/login", json!({"password": "secret"}))).await;
    assert_eq!(res.status(), 204);
    let set_cookie = header(&res, "set-cookie");
    for attr in ["HttpOnly", "Secure", "SameSite=Strict", "Path=/", "Max-Age=7776000"] {
        assert!(set_cookie.contains(attr), "{set_cookie}");
    }
    let cookie = set_cookie.split(';').next().unwrap().to_owned();

    let me = Request::get("/api/auth/me").header("cookie", &cookie).body(Body::empty()).unwrap();
    assert_eq!(body_json(s.send(me).await).await, json!({"authenticated": true}));

    let mut put = json("PUT", "/api/prefs/0123456789", json!({"hidden": true}));
    put.headers_mut().insert("cookie", cookie.parse().unwrap());
    assert_eq!(s.send(put).await.status(), 204);

    let forged = format!("{}0", cookie);
    let me = Request::get("/api/auth/me").header("cookie", forged).body(Body::empty()).unwrap();
    assert_eq!(body_json(s.send(me).await).await, json!({"authenticated": false}));
}

#[tokio::test(start_paused = true)]
async fn login_locks_after_ten_failures() {
    let s = server(&["--app-auth", "password", "--app-password", "secret"]);
    for _ in 0..10 {
        let res = s.send(json("POST", "/api/auth/login", json!({"password": "x"}))).await;
        assert_eq!(res.status(), 401);
    }

    let res = s.send(json("POST", "/api/auth/login", json!({"password": "secret"}))).await;
    assert_eq!(res.status(), 429);
    assert_eq!(body_json(res).await["error"], "too_many_attempts");
}

#[tokio::test]
async fn generated_password_and_secret_are_private() {
    use std::os::unix::fs::PermissionsExt;

    let s = server(&["--app-auth", "password"]);
    for name in ["app-password", "session-secret"] {
        let meta = std::fs::metadata(s.app.config.data_dir.join(name)).unwrap();
        assert_eq!(meta.permissions().mode() & 0o777, 0o600, "{name}");
    }
}

#[tokio::test]
async fn cross_site_writes_are_refused() {
    let s = server(&[]);
    fn put(headers: &[(&'static str, &str)]) -> Request<Body> {
        let mut req = json("PUT", "/api/prefs/0123456789", json!({"hidden": true}));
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
    let s = server(&[]);
    let id = "19:abc@thread.tacv2";
    let put = |body| json("PUT", &format!("/api/prefs/{id}"), body);

    assert_eq!(s.send(put(json!({"name": "  Mathe  ", "hidden": true}))).await.status(), 204);
    assert_eq!(s.app.prefs.name(id, "orig"), "Mathe");
    assert!(s.app.prefs.hidden(id));

    assert_eq!(s.send(put(json!({"hidden": false}))).await.status(), 204);
    assert_eq!(s.app.prefs.name(id, "orig"), "Mathe");
    assert!(!s.app.prefs.hidden(id));

    assert_eq!(s.send(put(json!({"name": null}))).await.status(), 204);
    assert_eq!(s.app.prefs.name(id, "orig"), "orig");
    assert!(!s.app.prefs.any_set());

    let res = s.send(json("PUT", "/api/prefs/short", json!({}))).await;
    assert_eq!(body_json(res).await["error"], "bad_id");

    let saved: serde_json::Value =
        serde_json::from_slice(&std::fs::read(s.app.config.data_dir.join("prefs.json")).unwrap()).unwrap();
    assert_eq!(saved, json!({"names": {}, "hidden": []}));
}

#[tokio::test]
async fn bad_json_is_a_bad_request() {
    let s = server(&[]);
    let req =
        Request::put("/api/prefs/0123456789").header("content-type", "application/json").body(Body::from("{")).unwrap();
    let res = s.send(req).await;
    assert_eq!(res.status(), 400);
    assert_eq!(body_json(res).await["error"], "bad_request");
}

#[tokio::test]
async fn old_host_names_move_to_the_canonical_host() {
    let s = server(&["--canonical-host", "school.galsever.com"]);
    let get = |host: &str, path: &str| Request::get(path).header("host", host).body(Body::empty()).unwrap();

    let res = s.send(get("teams.galsever.com", "/chats?x=1")).await;
    assert_eq!(res.status(), 308);
    assert_eq!(header(&res, "location"), "https://school.galsever.com/chats?x=1");

    for (host, path) in [
        ("teams.galsever.com", "/api/auth/me"),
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
    let s = server(&[]);
    let web = &s.app.config.web_dir;

    let res = s.get("/chats").await;
    assert_eq!(res.status(), 503);
    assert_eq!(body_json(res).await["error"], "no_frontend");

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

    let res = s.get("/api/nope").await;
    assert_eq!(res.status(), 404);
    assert_eq!(body_json(res).await["error"], "not_found");
}
