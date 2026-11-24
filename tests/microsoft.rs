//! Microsoft routes and MCP tools against a mocked login, chat service, Graph and Assignments backend (AI-written).

mod common;

use std::os::unix::fs::PermissionsExt;

use axum::{body::Body, http::Request};
use common::{Server, body, body_json, json, server_with};
use serde_json::{Value, json};
use url::Url;
use wiremock::{
    Mock, MockServer, Request as Seen, ResponseTemplate,
    matchers::{body_string_contains, header, method, path, query_param},
};

/// A server whose Microsoft endpoints all point at `mock`, signed in when `refresh` is given.
async fn connected(mock: &MockServer, refresh: Option<&str>) -> Server {
    let base = mock.uri();
    server_with(&[], |c| {
        let url = |p: &str| Url::parse(&format!("{base}{p}")).unwrap();
        c.upstreams.ms_login = url("/login/");
        c.upstreams.teams_authz = url("/authz");
        c.upstreams.graph = url("/graph/");
        c.upstreams.assignments = url("/edu/");
        if let Some(refresh) = refresh {
            let data = c.data_dir.clone();
            std::fs::create_dir_all(&data).unwrap();
            std::fs::write(data.join("tokens.json"), json!({"refresh_token": refresh}).to_string()).unwrap();
        }
    })
}

async fn tokens(mock: &MockServer) {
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

async fn graph(mock: &MockServer, p: &str, body: Value) {
    Mock::given(method("GET"))
        .and(path(p))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(mock)
        .await;
}

fn bodies(seen: &[Seen], p: &str) -> Vec<Value> {
    seen.iter()
        .filter(|r| r.url.path() == p && !r.body.is_empty())
        .map(|r| serde_json::from_slice(&r.body).unwrap())
        .collect()
}

#[tokio::test]
async fn signed_out_calls_ask_for_the_microsoft_login() {
    let mock = MockServer::start().await;
    let s = connected(&mock, None).await;

    assert_eq!(body_json(s.get("/api/ms/status").await).await, json!({"connected": false, "device": null}));
    assert_eq!(body_json(s.get("/api/ms/device").await).await, json!({"state": "none"}));
    let res = s.get("/api/chats").await;
    assert_eq!(res.status(), 409);
    assert_eq!(body_json(res).await["error"], "ms_not_connected");
}

#[tokio::test]
async fn device_login_saves_a_private_refresh_token() {
    let mock = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/login/devicecode"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "device_code": "dc", "user_code": "ABCD", "verification_uri": "https://microsoft.com/devicelogin",
            "expires_in": 900, "interval": 0,
        })))
        .mount(&mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/login/token"))
        .and(body_string_contains("device_code=dc"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({"error": "authorization_pending"})))
        .up_to_n_times(2)
        .mount(&mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/login/token"))
        .and(body_string_contains("device_code=dc"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"refresh_token": "rt", "access_token": "x"})))
        .mount(&mock)
        .await;
    let s = connected(&mock, None).await;

    let started = body_json(s.send(json("POST", "/api/ms/device", json!({}))).await).await;
    assert_eq!((&started["state"], &started["userCode"]), (&json!("pending"), &json!("ABCD")));
    assert!(started["expiresAt"].as_f64().unwrap() > 1e9);

    let mut state = Value::Null;
    for _ in 0..200 {
        state = body_json(s.get("/api/ms/device").await).await["state"].clone();
        if state != "pending" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(state, "done");
    let file = s.dir.path().join("data/tokens.json");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), r#"{"refresh_token":"rt"}"#);
    assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);

    assert_eq!(s.send(json("POST", "/api/ms/logout", json!({}))).await.status(), 204);
    assert!(!file.exists());
}

#[tokio::test]
async fn a_revoked_refresh_token_signs_out() {
    let mock = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/login/token"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({"error": "invalid_grant"})))
        .mount(&mock)
        .await;
    let s = connected(&mock, Some("old")).await;

    let res = s.get("/api/teams").await;
    assert_eq!(res.status(), 409);
    assert!(!s.dir.path().join("data/tokens.json").exists());
    assert_eq!(body_json(s.get("/api/ms/status").await).await["connected"], false);
}

#[tokio::test]
async fn chats_are_named_sorted_and_marked_unread() {
    let mock = MockServer::start().await;
    tokens(&mock).await;
    Mock::given(method("GET"))
        .and(path("/chat/v1/users/ME/conversations"))
        .and(header("authentication", "skypetoken=sk"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"conversations": [
            {"id": "19:old@thread.v2", "threadProperties": {"threadType": "chat", "topic": "Old"},
             "properties": {"consumptionhorizon": "5;1;5"},
             "lastMessage": {"id": "5", "from": "8:orgid:other", "imdisplayname": "Other", "composetime": "2026-01-01T00:00:00Z", "content": "<p>hi &amp; bye</p>", "messagetype": "RichText/Html"}},
            {"id": "19:new@unq.gbl.spaces", "threadProperties": {"threadType": "chat"},
             "properties": {"consumptionhorizon": "5;1;5"},
             "lastMessage": {"id": "9", "from": "8:orgid:other", "imdisplayname": "Other", "composetime": "2026-02-01T00:00:00Z", "content": "yo", "messagetype": "Text"}},
            {"id": "19:empty@thread.v2", "threadProperties": {"threadType": "chat"}, "properties": {"isemptyconversation": "True"}},
            {"id": "48:notes", "threadProperties": {"threadType": "streamofnotes"}},
        ]})))
        .mount(&mock)
        .await;
    graph(
        &mock,
        "/chat/v1/threads/19:new@unq.gbl.spaces",
        json!({"members": [{"id": "8:orgid:me-oid"}, {"id": "8:orgid:other"}]}),
    )
    .await;
    Mock::given(method("POST"))
        .and(path("/graph/$batch"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"responses": [{"id": "0", "body": {"displayName": "Other Person"}}]})),
        )
        .mount(&mock)
        .await;
    let s = connected(&mock, Some("rt")).await;

    let chats = body_json(s.get("/api/chats").await).await;
    assert_eq!(
        chats,
        json!([
            {"id": "19:new@unq.gbl.spaces", "kind": "chat", "title": "Other Person", "unread": true,
             "last": {"text": "yo", "from": "Other", "time": "2026-02-01T00:00:00Z", "mine": false}},
            {"id": "19:old@thread.v2", "kind": "chat", "title": "Old", "unread": false,
             "last": {"text": "hi & bye", "from": "Other", "time": "2026-01-01T00:00:00Z", "mine": false}},
        ])
    );
    let batch = bodies(&mock.received_requests().await.unwrap(), "/graph/$batch");
    assert_eq!(batch[0]["requests"][0]["url"], "/users/other?$select=id,displayName");
}

#[tokio::test]
async fn messages_page_send_and_read() {
    let mock = MockServer::start().await;
    tokens(&mock).await;
    let conv = "19:abc@thread.v2";
    let older = format!("{}/chat/v1/users/ME/conversations/{conv}/messages?startTime=0&syncState=x", mock.uri());
    Mock::given(method("GET"))
        .and(path(format!("/chat/v1/users/ME/conversations/{conv}/messages")))
        .and(query_param("pageSize", "50"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "messages": [
                {"id": "2", "messagetype": "RichText/Html", "content": "<p>second</p>", "from": "8:orgid:me-oid", "imdisplayname": "Me", "composetime": "t2", "properties": {"edittime": "1"}},
                {"id": "1", "messagetype": "Text", "content": "first", "from": "8:orgid:x", "imdisplayname": "X", "composetime": "t1"},
                {"id": "0", "messagetype": "ThreadActivity/AddMember", "content": ""},
            ],
            "_metadata": {"backwardLink": older},
        })))
        .mount(&mock)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("/chat/v1/users/ME/conversations/{conv}/messages")))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({"OriginalArrivalTime": 1700000000000u64})))
        .mount(&mock)
        .await;
    Mock::given(method("PUT"))
        .and(path(format!("/chat/v1/users/ME/conversations/{conv}/properties")))
        .and(query_param("name", "consumptionhorizon"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&mock)
        .await;
    let s = connected(&mock, Some("rt")).await;
    let base =
        format!("/api/chats/{}", percent_encoding::utf8_percent_encode(conv, percent_encoding::NON_ALPHANUMERIC));

    let page = body_json(s.get(&format!("{base}/messages")).await).await;
    assert_eq!(page["cursor"], older);
    let ids: Vec<&Value> = page["messages"].as_array().unwrap().iter().map(|m| &m["id"]).collect();
    assert_eq!(ids, [&json!("1"), &json!("2")]);
    assert_eq!(page["messages"][1]["format"], "html");
    assert_eq!(page["messages"][1]["mine"], true);
    assert_eq!(page["messages"][1]["edited"], true);

    // A cursor elsewhere would carry the skype token off the chat service.
    for cursor in ["https://evil.example/v1/x", "/v1/users/ME", &format!("{}/graph/me", mock.uri())] {
        let q = percent_encoding::utf8_percent_encode(cursor, percent_encoding::NON_ALPHANUMERIC);
        let res = s.get(&format!("{base}/messages?cursor={q}")).await;
        assert_eq!(res.status(), 400, "{cursor}");
    }

    let sent =
        body_json(s.send(json("POST", &format!("{base}/messages"), json!({"text": " <b>a</b>\n\nb "}))).await).await;
    assert_eq!(sent["id"], "1700000000000");
    let posted =
        bodies(&mock.received_requests().await.unwrap(), &format!("/chat/v1/users/ME/conversations/{conv}/messages"));
    assert_eq!(posted[0]["content"], "<p>&lt;b&gt;a&lt;/b&gt;</p><p>&nbsp;</p><p>b</p>");
    assert_eq!(posted[0]["clientmessageid"], sent["clientId"]);
    assert_eq!(posted[0]["imdisplayname"], "Me");

    let res = s.send(json("POST", &format!("{base}/messages"), json!({"text": "  "}))).await;
    assert_eq!(body_json(res).await["error"], "bad_text");
    let res = s.send(json("POST", &format!("{base}/read"), json!({"messageId": "1;2"}))).await;
    assert_eq!(body_json(res).await["error"], "bad_id");
    assert_eq!(s.send(json("POST", &format!("{base}/read"), json!({"messageId": "2"}))).await.status(), 204);
    let put =
        bodies(&mock.received_requests().await.unwrap(), &format!("/chat/v1/users/ME/conversations/{conv}/properties"));
    assert!(put[0]["consumptionhorizon"].as_str().unwrap().starts_with("2;"));
}

#[tokio::test]
async fn media_proxy_only_fetches_teams_hosts() {
    let mock = MockServer::start().await;
    let s = connected(&mock, Some("rt")).await;
    let res = s
        .get(&format!(
            "/api/media?url={}",
            percent_encoding::utf8_percent_encode(&format!("{}/x.png", mock.uri()), percent_encoding::NON_ALPHANUMERIC)
        ))
        .await;
    assert_eq!(res.status(), 400);
    assert!(mock.received_requests().await.unwrap().is_empty());
}

async fn teams_mocks(mock: &MockServer) {
    graph(
        mock,
        "/graph/me/joinedTeams",
        json!({"value": [{"id": "t1", "displayName": "b class"}, {"id": "t2", "displayName": "A class"}]}),
    )
    .await;
    graph(mock, "/graph/teams/t1/channels", json!({"value": [{"id": "19:c1@thread.tacv2", "displayName": "General"}]}))
        .await;
    Mock::given(method("GET"))
        .and(path("/graph/teams/t2/channels"))
        .respond_with(ResponseTemplate::new(403))
        .mount(mock)
        .await;
}

#[tokio::test]
async fn teams_apply_own_names_and_hidden_flags() {
    let mock = MockServer::start().await;
    tokens(&mock).await;
    teams_mocks(&mock).await;
    let s = connected(&mock, Some("rt")).await;

    assert_eq!(
        s.send(json("PUT", "/api/prefs/19:c1@thread.tacv2", json!({"name": "Allgemein", "hidden": true})))
            .await
            .status(),
        204
    );
    let teams = body_json(s.get("/api/teams").await).await;
    assert_eq!(
        teams,
        json!([
            {"id": "t2", "name": "A class", "original": "A class", "hidden": false, "channels": []},
            {"id": "t1", "name": "b class", "original": "b class", "hidden": false, "channels": [
                {"id": "19:c1@thread.tacv2", "name": "Allgemein", "original": "General", "hidden": true},
            ]},
        ])
    );
}

#[tokio::test]
async fn files_list_view_and_open() {
    let mock = MockServer::start().await;
    tokens(&mock).await;
    graph(
        &mock,
        "/graph/teams/t1/channels/19:c1@thread.tacv2/filesFolder",
        json!({"id": "root", "name": "General", "webUrl": "https://sp/x", "parentReference": {"driveId": "b!drive"}}),
    )
    .await;
    graph(
        &mock,
        "/graph/drives/b!drive/items/root/children",
        json!({"value": [
            {"id": "f2", "name": "z.docx", "size": 3, "file": {}},
            {"id": "f1", "name": "Sub", "folder": {"childCount": 2}},
        ]}),
    )
    .await;
    graph(&mock, "/graph/drives/b!drive/items/f2", json!({"name": "z.docx", "file": {"mimeType": "application/vnd.openxmlformats"}, "webUrl": "https://school.sharepoint.com/z"})).await;
    Mock::given(method("GET"))
        .and(path("/graph/drives/b!drive/items/f2/content"))
        .and(query_param("format", "pdf"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"%PDF-1".to_vec()))
        .mount(&mock)
        .await;
    let s = connected(&mock, Some("rt")).await;

    let folder = body_json(s.get("/api/teams/t1/channels/19%3Ac1%40thread.tacv2/files").await).await;
    assert_eq!(folder["drive"], "b!drive");
    let names: Vec<&Value> = folder["items"].as_array().unwrap().iter().map(|i| &i["name"]).collect();
    assert_eq!(names, [&json!("Sub"), &json!("z.docx")]);
    assert_eq!(folder["items"][0]["count"], 2);

    let res = s.get("/api/drives/b!drive/items/f2/view").await;
    assert_eq!(res.status(), 200);
    assert_eq!(res.headers()["content-type"], "application/pdf");
    assert_eq!(res.headers()["content-disposition"], "inline; filename*=UTF-8''z%2Epdf");
    assert_eq!(body(res).await, b"%PDF-1");
    let res = s.get("/api/drives/b!drive/items/f2/view?download=true").await;
    assert!(res.headers()["content-disposition"].to_str().unwrap().starts_with("attachment;"));
    assert_eq!(s.get("/api/drives/b!drive/items/..%2Fme/children").await.status(), 400);

    let graph_url = format!("{}/graph/drives/b!drive/items/f2", mock.uri());
    let open = |u: &str| {
        format!("/api/files/open?url={}", percent_encoding::utf8_percent_encode(u, percent_encoding::NON_ALPHANUMERIC))
    };
    let res = s.get(&open(&graph_url)).await;
    assert_eq!(res.status(), 302);
    assert_eq!(res.headers()["location"], "https://school.sharepoint.com/z");
    for bad in [
        format!("{}/graph/drives/b!drive/items/f2/../../me", mock.uri()),
        "https://evil.example/drives/a/items/b".to_owned(),
    ] {
        assert_eq!(s.get(&open(&bad)).await.status(), 400, "{bad}");
    }
}

async fn assignment_mocks(mock: &MockServer) {
    teams_mocks(mock).await;
    graph(mock, "/edu/me/work", json!({"value": [
        {"id": "a2", "classId": "t1", "displayName": "Later", "dueDateTime": "2026-03-01T00:00:00Z", "submissions": [{"status": "returned"}]},
        {"id": "a3", "classId": "zz", "displayName": "No due"},
        {"id": "a1", "classId": "t2", "displayName": "Sooner", "dueDateTime": "2026-02-01T00:00:00Z", "submissions": [{"status": "working"}], "grading": {"maxPoints": 10}},
    ]})).await;
    graph(mock, "/edu/classes/t1/assignments/a2/submissions", json!({"value": [{
        "id": "s1", "status": "working", "resourcesFolderUrl": format!("{}/graph/drives/b!sub/items/folder", mock.uri()),
        "resources": [{"id": "r1", "resource": {"@odata.type": "#microsoft.education.assignments.api.educationFileResource", "displayName": "mine.pdf", "fileUrl": format!("{}/graph/drives/b!sub/items/i1", mock.uri())}}],
        "outcomes": [{"feedback": {"text": {"content": "<p>good</p>"}}}, {"points": {"points": 7}}],
    }]})).await;
    graph(mock, "/edu/classes/t1/assignments/a2", json!({"id": "a2", "classId": "t1", "displayName": "Later", "instructions": {"content": "<p>Do it</p>"}, "resources": [], "allowStudentsToUndoTurnIn": false})).await;
}

#[tokio::test]
async fn assignments_list_and_detail() {
    let mock = MockServer::start().await;
    tokens(&mock).await;
    assignment_mocks(&mock).await;
    let s = connected(&mock, Some("rt")).await;

    let list = body_json(s.get("/api/assignments").await).await;
    let order: Vec<(&Value, &Value, &Value)> =
        list.as_array().unwrap().iter().map(|a| (&a["id"], &a["className"], &a["done"])).collect();
    assert_eq!(
        order,
        [
            (&json!("a1"), &json!("A class"), &json!(false)),
            (&json!("a2"), &json!("b class"), &json!(true)),
            (&json!("a3"), &json!(""), &json!(false))
        ]
    );
    assert_eq!(list[0]["points"], 10);

    let a = body_json(s.get("/api/assignments/t1/a2").await).await;
    assert_eq!(a["instructions"], "<p>Do it</p>");
    assert_eq!((&a["canEdit"], &a["canUndo"], &a["lateAllowed"]), (&json!(true), &json!(false), &json!(true)));
    assert_eq!(a["submission"]["feedback"], json!(["<p>good</p>"]));
    assert_eq!(a["submission"]["points"], 7);
    let url = a["submission"]["resources"][0]["url"].as_str().unwrap();
    assert!(url.starts_with("/api/files/open?url=http%3A%2F%2F"), "{url}");
    assert_eq!(a["submission"]["resources"][0]["kind"], "educationFileResource");
}

#[tokio::test]
async fn upload_goes_in_chunks_to_the_upload_session() {
    let mock = MockServer::start().await;
    tokens(&mock).await;
    assignment_mocks(&mock).await;
    Mock::given(method("POST"))
        .and(path("/graph/drives/b!sub/items/folder:/a%20b.txt:/createUploadSession"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"uploadUrl": format!("{}/upload/1", mock.uri())})),
        )
        .mount(&mock)
        .await;
    Mock::given(method("PUT"))
        .and(path("/upload/1"))
        .and(header("content-range", "bytes 0-5242879/5242883"))
        .respond_with(ResponseTemplate::new(202))
        .mount(&mock)
        .await;
    Mock::given(method("PUT"))
        .and(path("/upload/1"))
        .and(header("content-range", "bytes 5242880-5242882/5242883"))
        .respond_with(
            ResponseTemplate::new(201)
                .set_body_json(json!({"id": "new", "name": "a b.txt", "parentReference": {"driveId": "b!sub"}})),
        )
        .mount(&mock)
        .await;
    Mock::given(method("DELETE")).and(path("/upload/1")).respond_with(ResponseTemplate::new(204)).mount(&mock).await;
    Mock::given(method("POST"))
        .and(path("/edu/classes/t1/assignments/a2/submissions/s1/resources"))
        .respond_with(
            ResponseTemplate::new(201).set_body_json(json!({"id": "r9", "resource": {"displayName": "a b.txt"}})),
        )
        .mount(&mock)
        .await;
    let s = connected(&mock, Some("rt")).await;

    let upload = |name: &str, len: usize, data: Vec<u8>| {
        Request::post(format!("/api/assignments/t1/a2/files?name={name}"))
            .header("content-length", len)
            .body(Body::from(data))
            .unwrap()
    };
    let res = s.send(upload("x", 0, vec![])).await;
    assert_eq!(body_json(res).await["error"], "bad_file");
    let res = s.send(upload("%20", 1, vec![1])).await;
    assert_eq!(body_json(res).await["error"], "bad_file");

    let size = 5 * 1024 * 1024 + 3;
    let res = body_json(s.send(upload("a%20b.txt", size, vec![7; size])).await).await;
    assert_eq!(res, json!({"id": "r9", "name": "a b.txt", "kind": "", "url": null}));
    let attached =
        bodies(&mock.received_requests().await.unwrap(), "/edu/classes/t1/assignments/a2/submissions/s1/resources");
    assert_eq!(attached[0]["resource"]["fileUrl"], format!("{}/graph/drives/b!sub/items/new", mock.uri()));

    // A body shorter than announced cancels the upload session.
    let res = s.send(upload("a%20b.txt", 10, vec![1, 2, 3])).await;
    assert_eq!(res.status(), 400);
    let seen = mock.received_requests().await.unwrap();
    assert!(seen.iter().any(|r| r.method.as_str() == "DELETE" && r.url.path() == "/upload/1"));
}

#[tokio::test]
async fn mcp_needs_its_token_and_lists_chats() {
    let mock = MockServer::start().await;
    tokens(&mock).await;
    teams_mocks(&mock).await;
    let s = connected(&mock, Some("rt")).await;
    let token = std::fs::read_to_string(s.dir.path().join("data/mcp-token")).unwrap();
    let rpc = |auth: &str, body: Value| {
        Request::post("/api/mcp")
            .header("host", "school.example")
            .header("authorization", auth)
            .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream")
            .header("mcp-protocol-version", "2025-06-18")
            .body(Body::from(body.to_string()))
            .unwrap()
    };

    let res = s.send(rpc("Bearer nope", json!({}))).await;
    assert_eq!(res.status(), 401);
    assert_eq!(body_json(res).await, json!({"error": "unauthorized"}));

    let auth = format!("Bearer {token}");
    let init = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}}});
    let res = body_json(s.send(rpc(&auth, init)).await).await;
    assert_eq!(res["result"]["serverInfo"]["name"], "school");

    let res = body_json(s.send(rpc(&auth, json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}))).await).await;
    let tools = res["result"]["tools"].as_array().unwrap();
    let tool = |n: &str| tools.iter().find(|t| t["name"] == n).unwrap();
    assert_eq!(tool("list_chats")["annotations"]["readOnlyHint"], true);
    assert_eq!(tool("turn_in")["annotations"]["destructiveHint"], true);

    let call =
        json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "list_teams", "arguments": {}}});
    let res = body_json(s.send(rpc(&auth, call)).await).await;
    assert_eq!(
        res["result"]["content"][0]["text"],
        "- A class team_id=t2\n- b class team_id=t1\n  # General channel_id=19:c1@thread.tacv2"
    );

    let call = json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "list_files", "arguments": {"drive_id": "../x", "folder_id": "y"}}});
    let res = body_json(s.send(rpc(&auth, call)).await).await;
    assert_eq!(res["result"]["isError"], true);
}
