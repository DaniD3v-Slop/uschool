//! A mocked Microsoft login and Graph (AI-written).

use serde_json::{Value, json};
use url::Url;
use wiremock::{
    Mock, MockServer, Request as Seen, ResponseTemplate,
    matchers::{body_string_contains, header, method, path},
};

use super::{Server, local_user, server_with};

/// A server whose Microsoft endpoints all point at `mock`, signed in when `refresh` is given.
pub async fn connected(mock: &MockServer, refresh: Option<&str>) -> Server {
    let base = mock.uri();
    let s = server_with(&["--public-url", "https://school.example"], |c| {
        let url = |p: &str| Url::parse(&format!("{base}{p}")).unwrap();
        c.upstreams.ms_login = url("/login/");
        c.upstreams.teams_authz = url("/authz");
        c.upstreams.graph = url("/graph/");
        c.upstreams.assignments = url("/edu/");
        c.upstreams.trouter = url("/trouter/v4/a");
        c.upstreams.teams_registrar = url("/registrar");
    })
    .await;
    if let Some(refresh) = refresh {
        s.app.db.set_login(local_user(&s).await, "microsoft", &json!({"refresh_token": refresh})).await.unwrap();
    }
    s
}

/// The stored Microsoft login of the local user.
pub async fn stored(s: &Server) -> Option<Value> {
    s.app.db.login(local_user(s).await, "microsoft").await.unwrap()
}

pub async fn tokens(mock: &MockServer) {
    Mock::given(method("POST"))
        .and(path("/login/token"))
        .and(body_string_contains("grant_type=refresh_token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"access_token": "at", "expires_in": 3600})))
        .mount(mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/authz"))
        .and(header("authorization", "Bearer at"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "tokens": {"skypeToken": "sk", "expiresIn": 86400},
            "regionGtms": {"chatService": format!("{}/chat", mock.uri())},
        })))
        .mount(mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/graph/me"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"id": "me-oid", "displayName": "Me", "userPrincipalName": "me@school"})),
        )
        .mount(mock)
        .await;
}

pub async fn graph(mock: &MockServer, p: &str, body: Value) {
    Mock::given(method("GET"))
        .and(path(p))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(mock)
        .await;
}

pub fn bodies(seen: &[Seen], p: &str) -> Vec<Value> {
    seen.iter()
        .filter(|r| r.url.path() == p && !r.body.is_empty())
        .map(|r| serde_json::from_slice(&r.body).unwrap())
        .collect()
}
