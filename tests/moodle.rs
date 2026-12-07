//! Moodle routes against a mocked Moodle, no real school account. Written by an AI.

mod common;

use common::{body, body_json, json, upload};
use serde_json::{Value, json};
use url::Url;
use uschool::file::FileId;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{body_string_contains, method, path},
};

const WS: &str = "/webservice/rest/server.php";

/// A read that asks Moodle, for the login and token tests.
const GRADES: &str = "/api/v1/moodle/courses/3/grades";

async fn moodle() -> (MockServer, common::Server) {
    let mock = MockServer::start().await;
    let site = Url::parse(&format!("{}/", mock.uri())).unwrap();
    let s = common::server_with(&[], |c| c.moodle_url = site).await;
    ws(&mock, "core_webservice_get_site_info", json!({"userid": 5, "sitename": "Test"})).await;
    (mock, s)
}

async fn ws(mock: &MockServer, function: &str, answer: Value) {
    Mock::given(path(WS))
        .and(body_string_contains(format!("wsfunction={function}&")))
        .respond_with(ResponseTemplate::new(200).set_body_json(answer))
        .mount(mock)
        .await;
}

async fn tokens(mock: &MockServer, answer: Value) {
    Mock::given(path("/login/token.php"))
        .respond_with(ResponseTemplate::new(200).set_body_json(answer))
        .mount(mock)
        .await;
}

async fn accepts(mock: &MockServer) {
    tokens(mock, json!({"token": "TK1"})).await;
}

async fn sent(mock: &MockServer, needle: &str) -> Vec<String> {
    let seen = mock.received_requests().await.unwrap();
    seen.iter().map(|r| String::from_utf8_lossy(&r.body).into_owned()).filter(|b| b.contains(needle)).collect()
}

async fn logins(mock: &MockServer) -> usize {
    let seen = mock.received_requests().await.unwrap();
    seen.iter().filter(|r| r.url.path() == "/login/token.php").count()
}

async fn connect(s: &common::Server) -> u16 {
    s.send(json("PUT", "/api/v1/connections/moodle", json!({"user": "me", "password": "pw"}))).await.status().as_u16()
}

#[tokio::test]
async fn login_is_kept_only_once_moodle_accepts_it() {
    let (mock, s) = moodle().await;
    assert_eq!(s.get(GRADES).await.status(), 409);

    tokens(&mock, json!({"error": "Invalid login", "errorcode": "invalidlogin"})).await;
    assert_eq!(connect(&s).await, 400);
    // The cooldown keeps a second guess from reaching Moodle.
    assert_eq!(connect(&s).await, 400);
    assert_eq!(logins(&mock).await, 1);

    let status = common::connection(&s, "moodle").await;
    assert_eq!(status["connected"], false);
}

#[tokio::test]
async fn one_token_serves_many_reads_and_is_renewed_once_refused() {
    let (mock, s) = moodle().await;
    accepts(&mock).await;
    assert_eq!(connect(&s).await, 204);
    let status = common::connection(&s, "moodle").await;
    assert_eq!(status, json!({"connected": true, "url": mock.uri(), "user": "me", "blocked": false}));
    assert!(!status.to_string().contains("pw"));

    ws(&mock, "core_webservice_get_site_info", json!({"userid": 5})).await;
    ws(&mock, "gradereport_user_get_grade_items", json!({"usergrades": []})).await;
    for _ in 0..3 {
        assert_eq!(s.get(GRADES).await.status(), 200);
    }
    assert_eq!(logins(&mock).await, 1);
    let grades = sent(&mock, "wsfunction=gradereport_user_get_grade_items&").await;
    assert_eq!(grades.len(), 1, "reads are cached");
    assert_eq!(s.send(common::fresh(GRADES)).await.status(), 200);
    let grades = sent(&mock, "wsfunction=gradereport_user_get_grade_items&").await;
    assert_eq!(grades.len(), 2, "no-cache asks Moodle again");

    mock.reset().await;
    // The old token is refused once, then the new one works.
    Mock::given(path(WS))
        .and(body_string_contains("wstoken=TK1&"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"exception": "x", "errorcode": "invalidtoken"})))
        .with_priority(1)
        .mount(&mock)
        .await;
    ws(&mock, "core_webservice_get_site_info", json!({"userid": 5})).await;
    ws(&mock, "core_course_get_contents", json!([])).await;
    ws(&mock, "core_enrol_get_users_courses", json!([])).await;
    ws(&mock, "gradereport_user_get_grade_items", json!({"usergrades": []})).await;
    tokens(&mock, json!({"token": "TK2"})).await;
    s.app.moodle.refresh(common::local_user(&s).await);
    let res = s.get("/api/v1/moodle/courses/3").await;
    assert_eq!(res.status(), 200, "{}", String::from_utf8_lossy(&body(res).await));
    assert_eq!(logins(&mock).await, 1, "one renewal for all reads in flight");
}

#[tokio::test]
async fn a_rejected_stored_login_is_never_sent_again() {
    let (mock, s) = moodle().await;
    accepts(&mock).await;
    assert_eq!(connect(&s).await, 204);

    // The password changed at school and the token expired.
    mock.reset().await;
    tokens(&mock, json!({"error": "Invalid login", "errorcode": "invalidlogin"})).await;
    Mock::given(path(WS))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"exception": "x", "errorcode": "invalidtoken"})))
        .mount(&mock)
        .await;
    assert_eq!(s.get(GRADES).await.status(), 409);
    assert_eq!(s.get(GRADES).await.status(), 409);
    assert_eq!(logins(&mock).await, 1);
    assert_eq!(common::connection(&s, "moodle").await["blocked"], true);

    assert_eq!(s.send(json("DELETE", "/api/v1/connections/moodle", json!({}))).await.status(), 204);
    assert_eq!(connect(&s).await, 400, "forgetting a rejected login doesn't make it new");
    assert_eq!(logins(&mock).await, 1);
}

#[tokio::test]
async fn a_forgotten_login_is_not_used_again() {
    let (mock, s) = moodle().await;
    accepts(&mock).await;
    assert_eq!(connect(&s).await, 204);
    assert_eq!(s.send(json("DELETE", "/api/v1/connections/moodle", json!({}))).await.status(), 204);

    assert_eq!(common::connection(&s, "moodle").await["connected"], false);
    assert_eq!(s.get(GRADES).await.status(), 409);
    assert_eq!(logins(&mock).await, 1);
}

async fn status(mock: &MockServer, assignid: i64, answer: Value) {
    Mock::given(path(WS))
        .and(body_string_contains("wsfunction=mod_assign_get_submission_status&"))
        .and(body_string_contains(format!("assignid={assignid}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(answer))
        .mount(mock)
        .await;
}

#[tokio::test]
async fn tasks_hold_recent_assignments_with_the_own_state() {
    let (mock, s) = moodle().await;
    accepts(&mock).await;
    connect(&s).await;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    let day = 86400;
    ws(&mock, "mod_assign_get_assignments", json!({"courses": [{"id": 3, "fullname": "Math &amp; more", "assignments": [
        {"id": 11, "cmid": 101, "course": 3, "name": "Soon", "duedate": now + 7 * day, "grade": 10},
        {"id": 12, "cmid": 102, "course": 3, "name": "Long ago", "duedate": now - 90 * day},
        {"id": 13, "cmid": 103, "course": 3, "name": "No due", "duedate": 0, "allowsubmissionsfromdate": now - 5 * day, "grade": -1},
        {"id": 14, "cmid": 104, "course": 3, "name": "Tomorrow", "duedate": now + day, "cutoffdate": now + 2 * day},
    ]}]}))
    .await;
    status(&mock, 11, json!({"lastattempt": {"submission": {"status": "submitted"}}})).await;
    status(
        &mock,
        13,
        json!({"lastattempt": {"submission": {"status": "new"}}, "feedback": {"gradefordisplay": "Sehr gut"}}),
    )
    .await;
    status(&mock, 14, json!({"lastattempt": {"submission": {"status": "new"}}})).await;
    assert_eq!(s.send(json("PUT", "/api/v1/prefs/course/moodle:3", json!({"name": "Mathe"}))).await.status(), 204);

    // Microsoft isn't connected, so only Moodle's tasks show and nothing failed.
    let list = body_json(s.get("/api/v1/tasks").await).await;
    assert_eq!(list.get("failed"), None);
    let items = list["items"].as_array().unwrap();
    let got: Vec<(&Value, &Value, &Value)> = items.iter().map(|t| (&t["id"], &t["state"], &t["maxPoints"])).collect();
    assert_eq!(
        got,
        [
            (&json!("moodle:3:104"), &json!("open"), &Value::Null),
            (&json!("moodle:3:101"), &json!("submitted"), &json!(10.0)),
            (&json!("moodle:3:103"), &json!("graded"), &Value::Null),
        ]
    );
    assert_eq!(items[0]["course"], json!({"id": "moodle:3", "name": "Mathe"}));
    assert_eq!((&items[0]["source"], items[0]["closes"].is_string()), (&json!("moodle"), true));
    assert!(sent(&mock, "assignid=12").await.is_empty());

    // A task takes an own name and a hidden flag; hidden ones still list.
    let pref = json!({"name": "Hausübung", "hidden": true});
    assert_eq!(s.send(json("PUT", "/api/v1/prefs/task/moodle:3:104", pref)).await.status(), 204);
    let list = body_json(s.get("/api/v1/tasks").await).await;
    let t = &list["items"][0];
    assert_eq!((&t["title"], &t["original"], &t["hidden"]), (&json!("Hausübung"), &json!("Tomorrow"), &json!(true)));
    assert_eq!(list["items"][1]["hidden"], false);
}

#[tokio::test]
async fn a_failing_service_leaves_the_tasks_of_the_others() {
    let (mock, s) = moodle().await;
    accepts(&mock).await;
    connect(&s).await;
    ws(&mock, "mod_assign_get_assignments", json!({"exception": "x", "errorcode": "boom", "message": "Broken"})).await;

    let list = body_json(s.get("/api/v1/tasks").await).await;
    assert_eq!(list["items"], json!([]));
    assert_eq!((&list["failed"][0]["error"], &list["failed"][0]["service"]), (&json!("upstream"), &json!("moodle")));
}

/// A list made from cached answers says its age and freshness, and comes back empty while it is unchanged.
#[tokio::test]
async fn cached_lists_say_their_age_and_answer_if_none_match() {
    let (mock, s) = moodle().await;
    accepts(&mock).await;
    connect(&s).await;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    let assignments = |name: &str| {
        json!({"courses": [{"id": 3, "fullname": "Math", "assignments": [
            {"id": 11, "cmid": 101, "course": 3, "name": name, "duedate": now + 86400},
        ]}]})
    };
    ws(&mock, "mod_assign_get_assignments", assignments("Essay")).await;
    status(&mock, 11, json!({"lastattempt": {"submission": {"status": "new"}}})).await;
    let asked = async || sent(&mock, "wsfunction=mod_assign_get_assignments&").await.len();
    let with_tag = |req: axum::http::Request<axum::body::Body>, tag: &str| {
        let mut req = req;
        req.headers_mut().insert("if-none-match", tag.parse().unwrap());
        req
    };

    let res = s.get("/api/v1/tasks").await;
    assert_eq!(res.status(), 200);
    let header = |name: &str| res.headers()[name].to_str().unwrap().to_owned();
    assert_eq!((header("age"), header("cache-control")), ("0".into(), "private, no-cache, max-age=300".into()));
    let tag = header("etag");
    assert_eq!(asked().await, 1);

    let plain = axum::http::Request::get("/api/v1/tasks").body(axum::body::Body::empty()).unwrap();
    let res = s.send(with_tag(plain, &tag)).await;
    assert_eq!(res.status(), 304);
    assert!(body(res).await.is_empty());
    assert_eq!(asked().await, 1, "the stored answer serves it");

    let res = s.send(with_tag(common::fresh("/api/v1/tasks"), &tag)).await;
    assert_eq!(res.status(), 304, "Moodle answered the same");
    assert_eq!(asked().await, 2);

    mock.reset().await;
    ws(&mock, "mod_assign_get_assignments", assignments("Essay, longer")).await;
    status(&mock, 11, json!({"lastattempt": {"submission": {"status": "new"}}})).await;
    let res = s.send(with_tag(common::fresh("/api/v1/tasks"), &tag)).await;
    assert_eq!(res.status(), 200);
    assert_ne!(res.headers()["etag"].to_str().unwrap(), tag);
    assert_eq!(body_json(res).await["items"][0]["title"], "Essay, longer");
}

fn file(mock: &MockServer, name: &str) -> Value {
    json!({"filename": name, "filepath": "/", "mimetype": "application/pdf", "filesize": 3,
           "fileurl": format!("{}/webservice/pluginfile.php/1/assignsubmission_file/submission_files/9/{name}", mock.uri())})
}

/// An assignment taking up to five files, with `a.pdf` handed in as a draft.
async fn assignment(mock: &MockServer, files: Value) {
    let cfg = |name: &str, value: &str| json!({"plugin": "file", "subtype": "assignsubmission", "name": name, "value": value});
    ws(
        mock,
        "mod_assign_get_assignments",
        json!({"courses": [{"id": 3, "fullname": "Math", "assignments": [{
            "id": 11, "cmid": 21, "course": 3, "name": "HW", "submissiondrafts": 1,
            "configs": [cfg("enabled", "1"), cfg("maxfilesubmissions", "5"), cfg("maxsubmissionsizebytes", "1048576")],
        }]}]}),
    )
    .await;
    ws(mock, "mod_assign_get_submission_status", json!({"lastattempt": {"canedit": true, "gradingstatus": "notgraded",
        "submission": {"status": "draft", "plugins": [{"type": "file", "fileareas": [{"area": "submission_files", "files": files}]}]}}}))
    .await;
}

#[tokio::test]
async fn adding_a_file_keeps_the_files_already_handed_in() {
    let (mock, s) = moodle().await;
    accepts(&mock).await;
    connect(&s).await;
    assignment(&mock, json!([file(&mock, "a.pdf")])).await;
    Mock::given(method("GET"))
        .and(path("/webservice/pluginfile.php/1/assignsubmission_file/submission_files/9/a.pdf"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw("old", "application/pdf")
                .insert_header("content-disposition", "inline"),
        )
        .mount(&mock)
        .await;
    ws(&mock, "core_files_get_unused_draft_itemid", json!({"itemid": 77})).await;
    Mock::given(path("/webservice/upload.php"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{"itemid": 77}])))
        .mount(&mock)
        .await;
    ws(&mock, "mod_assign_save_submission", json!([])).await;

    let assignment = body_json(s.get("/api/v1/moodle/assignments/21").await).await;
    assert_eq!(assignment["submission"]["needsSubmit"], true);
    assert_eq!(assignment["maxBytes"], 1048576);

    let id = upload(&s, "b.pdf", "application/pdf", b"new".to_vec()).await;
    let res = s.send(json("POST", "/api/v1/moodle/assignments/21/submission", json!({"add": [id]}))).await;
    assert_eq!(res.status(), 200, "{}", String::from_utf8_lossy(&body(res).await));

    let uploads = sent(&mock, "name=\"file_1\"").await;
    assert_eq!(uploads.len(), 2);
    assert!(uploads[0].contains("filename=\"a.pdf\"") && uploads[0].contains("old"));
    assert!(uploads[1].contains("filename=\"b.pdf\"") && uploads[1].contains("new"));
    let save = sent(&mock, "wsfunction=mod_assign_save_submission&").await;
    assert!(save[0].contains("plugindata%5Bfiles_filemanager%5D=77"), "{}", save[0]);

    // The upload was used up.
    let again = s.send(json("POST", "/api/v1/moodle/assignments/21/submission", json!({"add": [id]}))).await;
    assert_eq!(again.status(), 400);
}

#[tokio::test]
async fn removing_the_last_file_removes_the_submission() {
    let (mock, s) = moodle().await;
    accepts(&mock).await;
    connect(&s).await;
    assignment(&mock, json!([file(&mock, "a.pdf")])).await;
    ws(&mock, "mod_assign_remove_submission", json!({"warnings": []})).await;

    let res = s.send(json("POST", "/api/v1/moodle/assignments/21/submission", json!({"remove": ["a.pdf"]}))).await;
    assert_eq!(res.status(), 200);
    assert_eq!(sent(&mock, "wsfunction=mod_assign_remove_submission&").await.len(), 1);
    assert!(sent(&mock, "wsfunction=mod_assign_save_submission&").await.is_empty());
}

#[tokio::test]
async fn files_too_large_or_for_the_wrong_plugin_are_refused_before_moodle_sees_them() {
    let (mock, s) = moodle().await;
    accepts(&mock).await;
    connect(&s).await;
    assignment(&mock, json!([])).await;

    let id = upload(&s, "big.pdf", "application/pdf", vec![b'x'; (1 << 20) + 1]).await;
    let res = s.send(json("POST", "/api/v1/moodle/assignments/21/submission", json!({"add": [id]}))).await;
    assert_eq!(res.status(), 400);
    let res = s.send(json("POST", "/api/v1/moodle/assignments/21/submission", json!({"text": "<p>hi</p>"}))).await;
    assert_eq!(res.status(), 400);
    let seen = mock.received_requests().await.unwrap();
    assert!(!seen.iter().any(|r| r.url.path() == "/webservice/upload.php"));
}

#[tokio::test]
async fn moodle_warnings_fail_the_change() {
    let (mock, s) = moodle().await;
    accepts(&mock).await;
    connect(&s).await;
    assignment(&mock, json!([file(&mock, "a.pdf")])).await;
    ws(
        &mock,
        "mod_assign_submit_for_grading",
        json!([{"item": "HW", "warningcode": "couldnotsubmitforgrading", "message": "Not allowed"}]),
    )
    .await;

    let res = s.send(json("POST", "/api/v1/moodle/assignments/21/submit", json!({}))).await;
    assert_eq!(res.status(), 400);
    assert!(body_json(res).await["detail"].as_str().unwrap().contains("couldnotsubmitforgrading"));
}

#[tokio::test]
async fn choices_show_the_own_pick_and_take_one_answer() {
    let (mock, s) = moodle().await;
    accepts(&mock).await;
    connect(&s).await;
    ws(
        &mock,
        "mod_choice_get_choices_by_courses",
        json!({"choices": [{"id": 8, "coursemodule": 30, "name": "Trip", "allowupdate": 1}]}),
    )
    .await;
    ws(
        &mock,
        "mod_choice_get_choice_options",
        json!({"options": [{"id": 1, "text": "Vienna"}, {"id": 2, "text": "Graz"}]}),
    )
    .await;
    ws(
        &mock,
        "mod_choice_get_choice_results",
        json!({"options": [
            {"id": 1, "text": "Vienna", "numberofuser": 1, "userresponses": [{"userid": 5, "fullname": "Me"}]},
            {"id": 0, "userresponses": [{"userid": 6, "fullname": "Other"}]},
        ]}),
    )
    .await;
    ws(&mock, "mod_choice_submit_choice_response", json!({"warnings": []})).await;

    let choice = body_json(s.get("/api/v1/moodle/choices/30").await).await;
    assert_eq!((choice["answered"].as_bool(), choice["canAnswer"].as_bool()), (Some(true), Some(true)));
    assert_eq!(choice["options"][0]["checked"], true);
    assert_eq!(choice["unanswered"], json!(["Other"]));

    let two = s.send(json("POST", "/api/v1/moodle/choices/30", json!({"options": [1, 2]}))).await;
    assert_eq!(two.status(), 400);
    let one = s.send(json("POST", "/api/v1/moodle/choices/30", json!({"options": [2]}))).await;
    assert_eq!(one.status(), 200);
    assert!(sent(&mock, "wsfunction=mod_choice_submit_choice_response&").await[0].contains("responses%5B0%5D=2"));
}

#[tokio::test]
async fn files_stream_from_the_site_only() {
    let (mock, s) = moodle().await;
    accepts(&mock).await;
    connect(&s).await;
    Mock::given(path("/pluginfile.php/1/a.html")).respond_with(ResponseTemplate::new(200)).expect(0).mount(&mock).await;
    Mock::given(method("GET"))
        .and(path("/webservice/pluginfile.php/1/a.html"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw("<script>x</script>", "text/html")
                .insert_header("content-disposition", "inline"),
        )
        .mount(&mock)
        .await;

    assert_eq!(s.get(&FileId::href("moodle:file:1/../../login/index.php")).await.status(), 400);

    let res = s.get(&FileId::href("moodle:file:1/a.html")).await;
    assert_eq!(res.status(), 200);
    // HTML downloads instead of running on the hub's origin.
    assert!(common::header(&res, "content-disposition").starts_with("attachment"));
    assert_eq!(common::header(&res, "x-content-type-options"), "nosniff");
    let seen = mock.received_requests().await.unwrap();
    let get = seen.iter().find(|r| r.url.path().ends_with("a.html")).unwrap();
    assert!(get.url.query().unwrap().contains("token=TK1"));
}

/// Moodle answers file errors as JSON, but a course's own JSON file is a file.
#[tokio::test]
async fn a_json_file_is_a_file() {
    let (mock, s) = moodle().await;
    accepts(&mock).await;
    connect(&s).await;
    Mock::given(path("/webservice/pluginfile.php/1/data.json"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(r#"{"cells": 3}"#, "application/json")
                .insert_header("content-disposition", "inline"),
        )
        .mount(&mock)
        .await;
    Mock::given(path("/webservice/pluginfile.php/1/gone.json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"error": "x", "errorcode": "filenotfound"})))
        .mount(&mock)
        .await;

    let res = s.get(&FileId::href("moodle:file:1/data.json")).await;
    assert_eq!(res.status(), 200);
    assert_eq!(common::body(res).await, r#"{"cells": 3}"#.as_bytes());
    assert_ne!(s.get(&FileId::href("moodle:file:1/gone.json")).await.status(), 200);
}

/// A login the website refuses stays refused across restarts, until the user saves it again.
#[tokio::test]
async fn a_website_refusal_is_remembered() {
    let (mock, s) = moodle().await;
    accepts(&mock).await;
    assert_eq!(connect(&s).await, 204);
    let form = r#"<form><input name="logintoken" value="LT"></form>"#;
    Mock::given(method("GET"))
        .and(path("/login/index.php"))
        .respond_with(ResponseTemplate::new(200).set_body_string(form))
        .mount(&mock)
        .await;
    let back = ResponseTemplate::new(303).insert_header("location", "/login/index.php");
    Mock::given(method("POST")).and(path("/login/index.php")).respond_with(back).mount(&mock).await;

    assert!(!s.get(&FileId::href("moodle:pub:9:3")).await.status().is_success());
    assert!(!s.get(&FileId::href("moodle:pub:9:3")).await.status().is_success());
    let seen = mock.received_requests().await.unwrap();
    assert_eq!(seen.iter().filter(|r| r.method.as_str() == "POST" && r.url.path() == "/login/index.php").count(), 1);
    let stored: Option<String> = common::one(&s, "SELECT web_refused FROM moodle_state", &[]).await;
    assert!(stored.is_some());

    assert_eq!(connect(&s).await, 204);
    let stored: Option<String> = common::one(&s, "SELECT web_refused FROM moodle_state", &[]).await;
    assert!(stored.is_none());
}

/// Connects Moodle and lets the website login set the `MoodleSession=abc` cookie.
async fn website(mock: &MockServer, s: &common::Server) {
    accepts(mock).await;
    assert_eq!(connect(s).await, 204);
    let form = r#"<form><input name="logintoken" value="LT"></form>"#;
    Mock::given(method("GET"))
        .and(path("/login/index.php"))
        .respond_with(ResponseTemplate::new(200).set_body_string(form))
        .mount(mock)
        .await;
    let logged_in = ResponseTemplate::new(303)
        .insert_header("location", "/my/")
        .insert_header("set-cookie", "MoodleSession=abc; Path=/; HttpOnly");
    Mock::given(method("POST"))
        .and(path("/login/index.php"))
        .and(body_string_contains("logintoken=LT"))
        .respond_with(logged_in)
        .mount(mock)
        .await;
    Mock::given(path("/my/")).respond_with(ResponseTemplate::new(200)).mount(mock).await;
}

/// The website session: its cookie rides along through on-site redirects, an off-site one is refused.
#[tokio::test]
async fn the_website_session_keeps_its_cookie_on_the_site() {
    use wiremock::matchers::header;

    let (mock, s) = moodle().await;
    website(&mock, &s).await;
    let to_file = ResponseTemplate::new(302).insert_header("location", "/pluginfile.php/1/a.pdf");
    Mock::given(path("/mod/publication/view.php"))
        .and(header("cookie", "MoodleSession=abc"))
        .respond_with(to_file)
        .mount(&mock)
        .await;
    let file = ResponseTemplate::new(200).set_body_raw(b"PDF".to_vec(), "application/pdf");
    Mock::given(path("/pluginfile.php/1/a.pdf"))
        .and(header("cookie", "MoodleSession=abc"))
        .respond_with(file)
        .mount(&mock)
        .await;

    let res = s.get(&FileId::href("moodle:pub:9:3")).await;
    assert_eq!(res.status(), 200);
    assert_eq!(body(res).await, b"PDF");

    let away = ResponseTemplate::new(302).insert_header("location", "https://elsewhere.example/x");
    Mock::given(path("/mod/publication/view.php")).respond_with(away).with_priority(1).mount(&mock).await;
    assert_eq!(s.get(&FileId::href("moodle:pub:9:4")).await.status(), 502);
}

/// A published HTML file is a file: Moodle names it in `Content-Disposition`, which its error pages lack.
#[tokio::test]
async fn a_published_html_file_downloads() {
    use wiremock::matchers::query_param;

    let (mock, s) = moodle().await;
    website(&mock, &s).await;
    let file = ResponseTemplate::new(200)
        .insert_header("content-disposition", "attachment; filename=\"notes.html\"")
        .set_body_raw(b"<p>notes</p>".to_vec(), "text/html");
    Mock::given(path("/mod/publication/view.php"))
        .and(query_param("download", "3"))
        .respond_with(file)
        .mount(&mock)
        .await;
    let error = ResponseTemplate::new(200).set_body_raw(b"<p>error</p>".to_vec(), "text/html");
    Mock::given(path("/mod/publication/view.php"))
        .and(query_param("download", "4"))
        .respond_with(error)
        .mount(&mock)
        .await;

    let res = s.get(&FileId::href("moodle:pub:9:3")).await;
    assert_eq!(res.status(), 200);
    assert!(res.headers()["content-disposition"].to_str().unwrap().starts_with("attachment"));
    assert_eq!(body(res).await, b"<p>notes</p>");

    assert_eq!(s.get(&FileId::href("moodle:pub:9:4")).await.status(), 404);
}
