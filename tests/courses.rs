//! The course list over Teams and Moodle against mocks of both (AI-written).

mod common;

use common::{
    body_json, json,
    ms::{graph, tokens},
    server_with,
};
use serde_json::{Value, json};
use url::Url;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{body_string_contains, method, path},
};

/// Graph and Moodle on one mock server: their paths don't overlap.
async fn both() -> (MockServer, common::Server) {
    let mock = MockServer::start().await;
    let base = mock.uri();
    let s = server_with(&[], |c| {
        let url = |p: &str| Url::parse(&format!("{base}{p}")).unwrap();
        c.upstreams.ms_login = url("/login/");
        c.upstreams.teams_authz = url("/authz");
        c.upstreams.graph = url("/graph/");
        c.moodle_url = url("/");
    })
    .await;
    s.app.db.set_login(common::local_user(&s).await, "microsoft", &json!({"refresh_token": "rt"})).await.unwrap();
    tokens(&mock).await;
    graph(&mock, "/graph/me/joinedTeams", json!({"value": [{"id": "t1", "displayName": "Info"}]})).await;
    graph(
        &mock,
        "/graph/teams/t1/channels",
        json!({"value": [{"id": "19:c1@thread.tacv2", "displayName": "General"}]}),
    )
    .await;
    (mock, s)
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

fn ids(list: &Value) -> Vec<&str> {
    list["items"].as_array().unwrap().iter().map(|c| c["id"].as_str().unwrap()).collect()
}

#[tokio::test]
async fn teams_and_courses_share_one_list_and_order() {
    let (mock, s) = both().await;
    let list = body_json(s.get("/api/v1/courses").await).await;
    // Moodle isn't connected yet: only the team shows, and nothing failed.
    assert_eq!(
        list,
        json!({"items": [{"id": "teams:t1", "source": "microsoft", "name": "Info", "original": "Info", "hidden": false,
            "channels": [{"id": "19:c1@thread.tacv2", "name": "General", "original": "General", "hidden": false}]}]})
    );

    connect_moodle(&mock, &s).await;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    ws(
        &mock,
        "core_enrol_get_users_courses",
        json!([
            {"id": 3, "fullname": "Math &amp; more", "shortname": "M", "lastaccess": now - 10},
            {"id": 4, "fullname": "Old", "shortname": "O", "enddate": now - 1000},
            {"id": 6, "fullname": "Physics", "shortname": "P", "lastaccess": now},
        ]),
    )
    .await;
    ws(&mock, "gradereport_overview_get_course_grades", json!({"grades": [{"courseid": 3, "grade": "2"}]})).await;

    let list = body_json(s.get("/api/v1/courses").await).await;
    assert_eq!(ids(&list), ["moodle:6", "moodle:3", "teams:t1"]);
    assert_eq!(list["items"][1]["name"], "Math & more");
    assert_eq!((&list["items"][1]["short"], &list["items"][1]["grade"]), (&json!("M"), &json!("2")));

    // One own order and one rename across both services; the team's name also shows in the Teams list.
    let order = json("PUT", "/api/v1/prefs/course", json!({"order": ["teams:t1", "moodle:3"]}));
    assert_eq!(s.send(order).await.status(), 204);
    let rename = json("PUT", "/api/v1/prefs/course/teams:t1", json!({"name": "Informatik", "hidden": true}));
    assert_eq!(s.send(rename).await.status(), 204);
    let list = body_json(s.get("/api/v1/courses").await).await;
    assert_eq!(ids(&list), ["teams:t1", "moodle:3", "moodle:6"]);
    assert_eq!((&list["items"][0]["name"], &list["items"][0]["hidden"]), (&json!("Informatik"), &json!(true)));
    let teams = body_json(s.get("/api/v1/microsoft/teams").await).await;
    assert_eq!((&teams[0]["name"], &teams[0]["hidden"]), (&json!("Informatik"), &json!(true)));
}

#[tokio::test]
async fn a_failing_service_leaves_the_courses_of_the_other() {
    let (mock, s) = both().await;
    connect_moodle(&mock, &s).await;
    ws(&mock, "core_enrol_get_users_courses", json!({"exception": "x", "errorcode": "servererror", "message": "down"}))
        .await;
    ws(&mock, "gradereport_overview_get_course_grades", json!({"grades": []})).await;

    let list = body_json(s.get("/api/v1/courses").await).await;
    assert_eq!(ids(&list), ["teams:t1"]);
    assert_eq!((&list["failed"][0]["error"], &list["failed"][0]["service"]), (&json!("upstream"), &json!("moodle")));
}
