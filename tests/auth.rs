//! OIDC login against a wiremock IdP, sessions and per-user data (AI-written). The key in fixtures/ is a test key.

mod common;

use std::collections::HashMap;

use axum::{
    body::Body,
    http::{Request, Response},
};
use chrono::{Duration, Utc};
use common::{Server, body_json, header, json, server, set_cookie};
use openidconnect::{
    Audience, EmptyAdditionalClaims, IssuerUrl, JsonWebKeyId, Nonce, PrivateSigningKey, StandardClaims,
    SubjectIdentifier,
    core::{CoreIdToken, CoreIdTokenClaims, CoreJwsSigningAlgorithm, CoreRsaPrivateSigningKey},
};
use school::{
    db::UserId,
    prefs::{Kind, Prefs},
};
use serde_json::json;
use url::Url;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{method, path},
};

struct Idp {
    mock: MockServer,
    key: CoreRsaPrivateSigningKey,
}

async fn idp() -> Idp {
    let mock = MockServer::start().await;
    let key =
        CoreRsaPrivateSigningKey::from_pem(include_str!("fixtures/idp-key.pem"), Some(JsonWebKeyId::new("k1".into())))
            .unwrap();
    let base = mock.uri();
    let discovery = json!({
        "issuer": base,
        "authorization_endpoint": format!("{base}/authorize"),
        "token_endpoint": format!("{base}/token"),
        "jwks_uri": format!("{base}/jwks"),
        "response_types_supported": ["code"],
        "subject_types_supported": ["public"],
        "id_token_signing_alg_values_supported": ["RS256"],
    });
    Mock::given(method("GET"))
        .and(path("/.well-known/openid-configuration"))
        .respond_with(ResponseTemplate::new(200).set_body_json(discovery))
        .mount(&mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/jwks"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"keys": [key.as_verification_key()]})))
        .mount(&mock)
        .await;
    Idp { mock, key }
}

fn app(idp: &Idp) -> Server {
    app_with_secret(idp, "s3cret")
}

fn app_with_secret(idp: &Idp, secret: &str) -> Server {
    let issuer = idp.mock.uri();
    server(&[
        "--app-auth",
        "oidc",
        "--oidc-issuer",
        &issuer,
        "--oidc-client-id",
        "school",
        "--oidc-client-secret",
        secret,
        "--public-url",
        "https://school.example",
    ])
}

fn id_token(idp: &Idp, audience: &str, sub: &str, nonce: &str) -> String {
    let claims = CoreIdTokenClaims::new(
        IssuerUrl::new(idp.mock.uri()).unwrap(),
        vec![Audience::new(audience.into())],
        Utc::now() + Duration::hours(1),
        Utc::now(),
        StandardClaims::new(SubjectIdentifier::new(sub.into())),
        EmptyAdditionalClaims {},
    )
    .set_nonce(Some(Nonce::new(nonce.into())));
    let token = CoreIdToken::new(claims, &idp.key, CoreJwsSigningAlgorithm::RsaSsaPkcs1V15Sha256, None, None).unwrap();
    serde_json::to_value(token).unwrap().as_str().unwrap().to_owned()
}

/// The redirect to the IdP: its query and the state cookie (`name=value`).
async fn start(s: &Server, redirect: &str) -> (HashMap<String, String>, String) {
    let res = s.get(&format!("/auth/login?redirect={redirect}")).await;
    assert_eq!(res.status(), 303);
    let cookie = set_cookie(&res, "__Host-tm_oidc");
    for attr in ["HttpOnly", "Secure", "SameSite=Lax", "Path=/"] {
        assert!(cookie.contains(attr), "{cookie}");
    }
    let to = Url::parse(header(&res, "location")).unwrap();
    assert_eq!(to.path(), "/authorize");
    (to.query_pairs().into_owned().collect(), cookie.split(';').next().unwrap().to_owned())
}

async fn finish(s: &Server, state: &str, cookie: Option<&str>) -> Response<Body> {
    let mut req = Request::get(format!("/auth/callback?code=the-code&state={state}"));
    if let Some(cookie) = cookie {
        req = req.header("cookie", cookie);
    }
    s.send(req.body(Body::empty()).unwrap()).await
}

/// Signs `sub` in through the IdP and returns the session cookie (`name=value`).
async fn login(s: &Server, idp: &Idp, sub: &str) -> String {
    let (q, state_cookie) = start(s, "/teams").await;
    assert_eq!((q["client_id"].as_str(), q["code_challenge_method"].as_str()), ("school", "S256"));
    assert_eq!(q["redirect_uri"], "https://school.example/auth/callback");

    let tokens =
        json!({"access_token": "at", "token_type": "Bearer", "id_token": id_token(idp, "school", sub, &q["nonce"])});
    let _token = Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(tokens))
        .mount_as_scoped(&idp.mock)
        .await;
    let res = finish(s, &q["state"], Some(&state_cookie)).await;
    assert_eq!(res.status(), 303);
    assert_eq!(header(&res, "location"), "/teams");

    let session = set_cookie(&res, "__Host-tm_session");
    for attr in ["HttpOnly", "Secure", "SameSite=Strict", "Path=/", "Max-Age=7776000"] {
        assert!(session.contains(attr), "{session}");
    }
    session.split(';').next().unwrap().to_owned()
}

async fn authenticated(s: &Server, cookie: &str) -> bool {
    let me = Request::get("/api/v1/me").header("cookie", cookie).body(Body::empty()).unwrap();
    body_json(s.send(me).await).await["authenticated"].as_bool().unwrap()
}

fn user(s: &Server, sub: &str) -> UserId {
    s.app.db.write(|c| c.query_row("SELECT id FROM users WHERE subject = ?1", [sub], |r| r.get(0))).unwrap()
}

#[tokio::test]
async fn login_opens_a_session_per_user() {
    let idp = idp().await;
    let s = app(&idp);

    let res = s.send(json("PUT", "/api/v1/prefs/course/teams:0123456789", json!({"hidden": true}))).await;
    assert_eq!(res.status(), 401);
    assert_eq!(body_json(res).await["error"], "login_required");
    assert!(!authenticated(&s, "__Host-tm_session=nope").await);

    let alice = login(&s, &idp, "alice").await;
    let bob = login(&s, &idp, "bob").await;
    assert!(authenticated(&s, &alice).await && authenticated(&s, &bob).await);

    let token_call =
        idp.mock.received_requests().await.unwrap().into_iter().find(|r| r.url.path() == "/token").unwrap();
    let form = String::from_utf8(token_call.body).unwrap();
    assert!(form.contains("grant_type=authorization_code") && form.contains("code_verifier="), "{form}");

    let mut put = json("PUT", "/api/v1/prefs/course/teams:0123456789", json!({"hidden": true}));
    put.headers_mut().insert("cookie", alice.parse().unwrap());
    assert_eq!(s.send(put).await.status(), 204);
    assert!(Prefs::load(&s.app.db, user(&s, "alice")).unwrap().hidden(Kind::Course, "teams:0123456789"));
    assert!(!Prefs::load(&s.app.db, user(&s, "bob")).unwrap().has(Kind::Course));

    let out = Request::post("/auth/logout").header("cookie", &alice).body(Body::empty()).unwrap();
    assert_eq!(s.send(out).await.status(), 204);
    assert!(!authenticated(&s, &alice).await);
    assert!(authenticated(&s, &bob).await);
}

#[tokio::test]
async fn a_login_finishes_once_and_only_in_its_browser() {
    let idp = idp().await;
    let s = app(&idp);

    let (q, _) = start(&s, "/").await;
    let res = finish(&s, &q["state"], None).await;
    assert_eq!(res.status(), 400);
    assert_eq!(body_json(res).await["error"], "bad_request");

    let (q, cookie) = start(&s, "/").await;
    let tokens =
        json!({"access_token": "at", "token_type": "Bearer", "id_token": id_token(&idp, "school", "a", &q["nonce"])});
    // The IdP takes a code once.
    Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(tokens))
        .up_to_n_times(1)
        .mount(&idp.mock)
        .await;
    assert_eq!(finish(&s, &q["state"], Some(&cookie)).await.status(), 303);
    assert_eq!(finish(&s, &q["state"], Some(&cookie)).await.status(), 502);
    let other = cookie.replacen('=', "=x", 1);
    assert_eq!(finish(&s, &q["state"], Some(&other)).await.status(), 400);
}

#[tokio::test]
async fn an_id_token_for_another_client_is_refused() {
    let idp = idp().await;
    let s = app(&idp);

    let (q, cookie) = start(&s, "/").await;
    let tokens =
        json!({"access_token": "at", "token_type": "Bearer", "id_token": id_token(&idp, "other", "a", &q["nonce"])});
    Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(tokens))
        .mount(&idp.mock)
        .await;
    let res = finish(&s, &q["state"], Some(&cookie)).await;
    assert_eq!(res.status(), 502);
    assert_eq!(body_json(res).await["error"], "upstream");
    let users: i64 = s.app.db.write(|c| c.query_row("SELECT count(*) FROM users", [], |r| r.get(0))).unwrap();
    assert_eq!(users, 0);
}

#[tokio::test]
async fn logins_return_only_to_this_site() {
    let s = server(&[]);
    for (asked, back) in [
        ("/teams?x=1", "/teams?x=1"),
        ("//evil.example", "/"),
        ("https://evil.example", "/"),
        ("/%5Cevil", "/"),
        ("/%09/evil.example", "/"),
        ("/%C3%A4", "/"),
        ("/%01", "/"),
    ] {
        let res = s.get(&format!("/auth/login?redirect={asked}")).await;
        assert_eq!(header(&res, "location"), back, "{asked}");
    }
}

#[test]
fn oidc_needs_its_settings() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().to_string_lossy().into_owned();
    let config = <school::config::Config as clap::Parser>::try_parse_from(["school", "--data-dir", &data]).unwrap();
    let err = school::App::new(config).err().unwrap();
    assert!(err.to_string().contains("OIDC_ISSUER"), "{err}");
}

/// Unfinished logins cost the server nothing, so starting many locks nobody out.
#[tokio::test]
async fn unfinished_logins_never_block_a_new_one() {
    let idp = idp().await;
    let s = app(&idp);
    for _ in 0..1001 {
        assert_eq!(s.get("/auth/login").await.status(), 303);
    }
    login(&s, &idp, "alice").await;
}

/// `OIDC_CLIENT_SECRET=` in a compose file means a public client, not an empty password.
#[tokio::test]
async fn an_empty_secret_is_a_public_client() {
    let idp = idp().await;
    let s = app_with_secret(&idp, "");
    login(&s, &idp, "alice").await;

    let token = idp.mock.received_requests().await.unwrap().into_iter().find(|r| r.url.path() == "/token").unwrap();
    assert!(!token.headers.contains_key("authorization"));
    assert!(String::from_utf8_lossy(&token.body).contains("client_id=school"));
}
