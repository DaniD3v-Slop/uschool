//! Absence routes against a mocked WebUntis, no real school account (AI-written).

mod common;

use axum::http::StatusCode;
use common::{body, body_json, header, json};
use serde_json::{Value, json};
use url::Url;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{body_partial_json, method, path, query_param},
};

const RPC: &str = "/WebUntis/jsonrpc.do";

async fn untis() -> (MockServer, common::Server) {
    let mock = MockServer::start().await;
    let base = Url::parse(&format!("{}/WebUntis/", mock.uri())).unwrap();
    let schools = Url::parse(&format!("{}/schoolquery2", mock.uri())).unwrap();
    let s = common::server_with(&[], |c| {
        c.upstreams.untis = Some(base);
        c.upstreams.untis_schools = schools;
    })
    .await;
    // Every other JSON-RPC call (logout) succeeds empty.
    Mock::given(method("POST"))
        .and(path(RPC))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"result": null})))
        .with_priority(10)
        .mount(&mock)
        .await;
    (mock, s)
}

async fn rpc(mock: &MockServer, name: &str, result: Value) {
    Mock::given(path(RPC))
        .and(body_partial_json(json!({"method": name})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"result": result})))
        .mount(mock)
        .await;
}

async fn accepts(mock: &MockServer) {
    rpc(mock, "authenticate", json!({"sessionId": "S1", "personId": 1, "personType": 5, "klasseId": 7})).await;
}

async fn rejects(mock: &MockServer) {
    Mock::given(path(RPC))
        .and(body_partial_json(json!({"method": "authenticate"})))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"error": {"code": -8504, "message": "bad credentials"}})),
        )
        .mount(mock)
        .await;
}

async fn logins(mock: &MockServer) -> usize {
    let seen = mock.received_requests().await.unwrap();
    seen.iter()
        .filter(|r| serde_json::from_slice::<Value>(&r.body).is_ok_and(|b| b["method"] == "authenticate"))
        .count()
}

fn login(password: &str) -> axum::http::Request<axum::body::Body> {
    let body = json!({"server": "x.webuntis.com", "school": "x", "user": "me", "password": password, "place": "Wien"});
    json("PUT", "/api/v1/connections/untis", body)
}

fn lesson(day: i32, start: i32, end: i32, su: &str) -> Value {
    json!({"id": 0, "date": day, "startTime": start, "endTime": end, "kl": [{"id": 7, "name": "5XHIF"}],
           "su": [{"id": 1, "name": su, "longname": format!("{su} lang")}]})
}

fn absence(id: i64, day: i32, start: i32, end: i32, excused: bool, reason: &str) -> Value {
    json!({"id": id, "startDate": day, "endDate": day, "startTime": start, "endTime": end, "isExcused": excused,
           "excuseStatus": if excused { Some("entschuldigt") } else { None }, "reason": reason})
}

/// A school year with one excused sick day and one lateness.
async fn school(mock: &MockServer) {
    accepts(mock).await;
    rpc(
        mock,
        "getCurrentSchoolyear",
        json!({"id": 1, "name": "2026/2027", "startDate": 20260907, "endDate": 20270704}),
    )
    .await;
    rpc(mock, "getHolidays", json!([])).await;
    let grid = json!([
        {"name": "1", "startTime": 800, "endTime": 850},
        {"name": "2", "startTime": 850, "endTime": 940},
        {"name": "3", "startTime": 955, "endTime": 1045},
    ]);
    rpc(mock, "getTimegridUnits", json!([{"day": 2, "timeUnits": grid}])).await;
    let lessons = [lesson(20260928, 800, 850, "AM"), lesson(20260928, 850, 940, "D"), lesson(20260929, 955, 1045, "D")];
    rpc(mock, "getTimetable", json!(lessons)).await;

    let absences =
        [absence(10, 20260928, 800, 940, true, "Krankheit"), absence(11, 20260929, 955, 1007, false, "Verspätung")];
    Mock::given(path("/WebUntis/api/classreg/absences/students"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": {"absences": absences}})))
        .mount(mock)
        .await;
    // No per-lesson view, as at schools that do not allow it: the model's own overlap logic takes over.
    Mock::given(path("/WebUntis/api/classreg/absencetimes/student"))
        .respond_with(ResponseTemplate::new(403))
        .mount(mock)
        .await;
    let claims = base64_url(r#"{"tenant_id":"42"}"#);
    Mock::given(path("/WebUntis/api/token/new"))
        .respond_with(ResponseTemplate::new(200).set_body_string(format!("h.{claims}.s")))
        .mount(mock)
        .await;
    Mock::given(path("/WebUntis/api/rest/view/v1/app/data"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"user": {"person": {"displayName": "Test Person"}}})),
        )
        .mount(mock)
        .await;
}

fn base64_url(s: &str) -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(s)
}

async fn synced() -> (MockServer, common::Server) {
    let (mock, s) = untis().await;
    school(&mock).await;
    assert_eq!(s.send(login("pw")).await.status(), StatusCode::NO_CONTENT);
    let status = body_json(s.send(json("POST", "/api/v1/untis/absences/sync?force=true", json!({}))).await).await;
    assert!(status["lastSync"].is_string() && status["lastError"].is_null(), "{status}");
    (mock, s)
}

#[tokio::test]
async fn the_school_search_finds_schools_once_per_query() {
    let (mock, s) = untis().await;
    let found = json!({"result": {"schools": [
        {"displayName": "HTL Spengergasse", "address": "Wien", "server": "spengergasse.webuntis.com",
         "loginName": "spengergasse"},
        {"displayName": "Without login", "server": "x.webuntis.com", "loginName": ""},
    ]}});
    Mock::given(path("/schoolquery2"))
        .and(body_partial_json(json!({"method": "searchSchool", "params": [{"search": "spenger"}]})))
        .respond_with(ResponseTemplate::new(200).set_body_json(found))
        .expect(1)
        .mount(&mock)
        .await;
    let too_many = json!({"error": {"code": -6003, "message": "too many results"}});
    Mock::given(path("/schoolquery2"))
        .and(body_partial_json(json!({"params": [{"search": "htl"}]})))
        .respond_with(ResponseTemplate::new(200).set_body_json(too_many))
        .mount(&mock)
        .await;

    let want = json!({"schools": [{"name": "HTL Spengergasse", "address": "Wien",
                      "server": "spengergasse.webuntis.com", "school": "spengergasse"}], "tooMany": false});
    for q in ["spenger", "Spenger%20"] {
        assert_eq!(body_json(s.get(&format!("/api/v1/untis/schools?q={q}")).await).await, want);
    }
    assert_eq!(body_json(s.get("/api/v1/untis/schools?q=htl").await).await["tooMany"], true);
    assert_eq!(s.get("/api/v1/untis/schools?q=ab").await.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn the_login_looks_up_the_schools_login_name() {
    let (mock, s) = untis().await;
    Mock::given(path(RPC))
        .and(query_param("school", "Spengergasse Wien"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&mock)
        .await;
    accepts(&mock).await;
    let found = json!({"result": {"schools": [
        {"server": "other.webuntis.com", "loginName": "nope"},
        {"server": "spengergasse.webuntis.com", "loginName": "spengergasse"},
    ]}});
    Mock::given(path("/schoolquery2")).respond_with(ResponseTemplate::new(200).set_body_json(found)).mount(&mock).await;

    let body = json!({"server": "https://spengergasse.webuntis.com/WebUntis/", "school": "Spengergasse Wien",
                      "user": "me", "password": "pw"});
    assert_eq!(s.send(json("PUT", "/api/v1/connections/untis", body)).await.status(), StatusCode::NO_CONTENT);

    let info = common::connection(&s, "untis").await;
    assert_eq!(
        info,
        json!({"connected": true, "server": "spengergasse.webuntis.com", "school": "spengergasse", "user": "me", "place": "",
               "blocked": false})
    );
}

#[tokio::test]
async fn the_stored_password_stays_with_its_school() {
    let (mock, s) = untis().await;
    accepts(&mock).await;
    assert!(s.send(login("secret")).await.status().is_success());

    let other = json!({"server": "x.webuntis.com", "school": "y", "user": "me", "password": "", "place": "Wien"});
    let res = s.send(json("PUT", "/api/v1/connections/untis", other)).await;
    assert_eq!(body_json(res).await["detail"], "Fill in all fields");
    assert!(s.send(login("")).await.status().is_success());
    assert_eq!(logins(&mock).await, 1);
}

#[tokio::test]
async fn a_rejected_login_is_never_retried() {
    let (mock, s) = untis().await;
    rejects(&mock).await;

    let res = s.send(login("wrong")).await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    assert_eq!(body_json(res).await["detail"], "WebUntis rejects the user name or password");
    let again = body_json(s.send(login("other")).await).await;
    assert_eq!(again["detail"], "WebUntis just rejected a login, try again in a minute");
    assert_eq!(logins(&mock).await, 1);
    assert_eq!(common::connection(&s, "untis").await["connected"], false);
}

#[tokio::test]
async fn a_stored_login_that_starts_failing_blocks_the_sync() {
    let (mock, s) = untis().await;
    accepts(&mock).await;
    assert_eq!(s.send(login("pw")).await.status(), StatusCode::NO_CONTENT);

    // The password changed at school: the next pull is rejected once, then nothing logs in until the login changes.
    mock.reset().await;
    rejects(&mock).await;
    let status = body_json(s.send(json("POST", "/api/v1/untis/absences/sync?force=true", json!({}))).await).await;
    assert_eq!((&status["blocked"], &status["lastError"]), (&json!(true), &json!("WebUntis rejects the stored login")));
    s.send(json("POST", "/api/v1/untis/absences/sync?force=true", json!({}))).await;
    assert_eq!(logins(&mock).await, 1);
}

#[tokio::test]
async fn a_locked_account_blocks_the_sync_until_saved_again() {
    let (mock, s) = untis().await;
    accepts(&mock).await;
    assert_eq!(s.send(login("pw")).await.status(), StatusCode::NO_CONTENT);

    mock.reset().await;
    Mock::given(path(RPC))
        .and(body_partial_json(json!({"method": "authenticate"})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"error": {"code": -8998, "message": "locked"}})))
        .mount(&mock)
        .await;
    let status = body_json(s.send(json("POST", "/api/v1/untis/absences/sync?force=true", json!({}))).await).await;
    assert_eq!(status["lastError"], "WebUntis refuses the stored login: locked");
    s.send(json("POST", "/api/v1/untis/absences/sync?force=true", json!({}))).await;
    assert_eq!(logins(&mock).await, 1);

    let res = s.send(login("pw")).await;
    assert_eq!(body_json(res).await["detail"], "WebUntis refuses the login: locked");
    assert_eq!(logins(&mock).await, 2);
}

#[tokio::test]
async fn a_forgotten_login_is_not_used_again() {
    let (mock, s) = untis().await;
    accepts(&mock).await;
    assert_eq!(s.send(login("pw")).await.status(), StatusCode::NO_CONTENT);
    let forget = json("DELETE", "/api/v1/connections/untis", json!({}));
    assert_eq!(s.send(forget).await.status(), StatusCode::NO_CONTENT);

    assert_eq!(common::connection(&s, "untis").await["connected"], false);
    s.send(json("POST", "/api/v1/untis/absences/sync?force=true", json!({}))).await;
    assert_eq!(logins(&mock).await, 1);
}

#[tokio::test]
async fn only_webuntis_hosts_are_contacted() {
    let (mock, s) = untis().await;
    for server in ["evil.example", "127.0.0.1", "http://x.webuntis.com.evil.example/"] {
        let body = json!({"server": server, "school": "x", "user": "me", "password": "pw"});
        let res = s.send(json("PUT", "/api/v1/connections/untis", body)).await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "{server}");
    }
    assert!(mock.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn the_pages_show_the_synced_days_and_attendance() {
    let (_mock, s) = synced().await;

    let page = body_json(s.get("/api/v1/untis/absences").await).await;
    assert_eq!((&page["name"], &page["klasse"]), (&json!("Test Person"), &json!("5XHIF")));
    let days: Vec<(&str, &str, bool)> = page["days"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| (d["date"].as_str().unwrap(), d["status"].as_str().unwrap(), d["onlyLate"].as_bool().unwrap()))
        .collect();
    assert_eq!(days, [("2026-09-29", "open", true), ("2026-09-28", "excused", false)]);

    let res = s.send(json("PUT", "/api/v1/untis/absences/2026-09-29/reason", json!({"reason": "Bus"}))).await;
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    let bad = s.send(json("PUT", "/api/v1/untis/absences/29.09.2026/reason", json!({"reason": "Bus"}))).await;
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
    assert_eq!(body_json(s.get("/api/v1/untis/absences").await).await["days"][0]["reason"], "Bus");

    let subject = json!({"name": " Deutsch+AM ", "untis": ["D", "AM"], "courses": ["moodle:7"]});
    let res = s.send(json("POST", "/api/v1/subjects", subject)).await;
    assert_eq!(res.status(), StatusCode::CREATED);
    let id = body_json(res).await;
    let other = json!({"name": "Mathe", "untis": ["AM"], "courses": ["moodle:7", "teams:t1"]});
    let other = body_json(s.send(json("POST", "/api/v1/subjects", other)).await).await;
    let list = body_json(s.get("/api/v1/subjects").await).await;
    assert_eq!(list["subjects"][0]["untis"], json!(["D"]), "a code and a course move to the subject saved last");
    assert_eq!(list["subjects"][0]["courses"], json!([]));
    assert_eq!(list["untis"][0]["code"], "AM");
    assert_eq!(s.send(json("POST", "/api/v1/subjects", json!({"name": " "}))).await.status(), StatusCode::BAD_REQUEST);
    s.send(json("DELETE", &format!("/api/v1/subjects/{other}"), json!({}))).await;
    let back = json!({"name": "Deutsch+AM", "hue": 40, "untis": ["D", "AM"]});
    assert_eq!(s.send(json("PUT", &format!("/api/v1/subjects/{id}"), back)).await.status(), StatusCode::NO_CONTENT);

    let att = body_json(s.get("/api/v1/untis/absences/attendance?range=year").await).await;
    assert_eq!(att["range"]["key"], "year");
    assert_eq!(att["allSubjects"], json!(["AM", "D"]));
    assert_eq!(att["groups"], json!([{"name": "Deutsch+AM", "subjects": ["D", "AM"]}]));
    assert_eq!(att["subjects"].as_array().unwrap().len(), 1);
    assert_eq!((&att["total"]["held"], &att["total"]["excused"]), (&json!(3), &json!(2)));

    assert_eq!(
        s.send(json("DELETE", &format!("/api/v1/subjects/{id}"), json!({}))).await.status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(body_json(s.get("/api/v1/untis/absences/attendance").await).await["groups"], json!([]));
}

#[tokio::test]
async fn the_letter_needs_a_reason_and_marks_its_days() {
    let (_mock, s) = synced().await;
    let letter = |dates: Value| json("POST", "/api/v1/untis/absences/letter", json!({"dates": dates}));

    let missing = body_json(s.send(letter(json!(["2026-09-29"]))).await).await;
    assert_eq!(missing["detail"], "Für jeden Tag braucht es einen Grund (fehlt: 2026-09-29)");
    let none = body_json(s.send(letter(json!(["2026-10-01"]))).await).await;
    assert_eq!(none["detail"], "Keine Abwesenheiten an diesen Tagen");

    s.send(json("PUT", "/api/v1/untis/absences/2026-09-29/reason", json!({"reason": "Bus"}))).await;
    let res = s.send(letter(json!(["2026-09-29"]))).await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(header(&res, "content-type"), "application/pdf");
    assert!(
        header(&res, "content-disposition")
            .starts_with("attachment; filename*=UTF-8''Entschuldigung%5FTest%5FPerson%5F20")
    );
    assert!(body(res).await.starts_with(b"%PDF-"));

    let page = body_json(s.get("/api/v1/untis/absences").await).await;
    assert!(page["days"][0]["exportedAt"].is_string() && page["days"][1]["exportedAt"].is_null());
}

#[tokio::test]
async fn a_long_reason_continues_on_the_next_page() {
    let (_mock, s) = synced().await;
    let reason = "Krank mit Fieber und Arztbesuch. ".repeat(60);
    s.send(json("PUT", "/api/v1/untis/absences/2026-09-29/reason", json!({"reason": reason}))).await;

    let pdf = body(s.send(json("POST", "/api/v1/untis/absences/letter", json!({"dates": ["2026-09-29"]}))).await).await;
    let pdf = String::from_utf8_lossy(&pdf);
    let pages = pdf.split("/Count ").nth(1).and_then(|r| r.split(|c: char| !c.is_ascii_digit()).next()).unwrap();
    assert!(pages.parse::<u32>().unwrap() >= 2, "{pages} page(s)");
}
