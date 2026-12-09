//! Microsoft routes and MCP tools against a mocked login, chat service, Graph and Assignments backend (AI-written).

mod common;

use std::time::Duration;

use axum::{body::Body, http::Request};
use common::{
    body, body_json, json, mcp, mcp_tokens,
    ms::{bodies, connected, graph, stored, tokens},
};
use serde_json::{Value, json};
use uschool::file::FileId;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{body_string_contains, header, method, path, query_param},
};

#[tokio::test]
async fn signed_out_calls_ask_for_the_microsoft_login() {
    let mock = MockServer::start().await;
    let s = connected(&mock, None).await;

    assert_eq!(common::connection(&s, "microsoft").await, json!({"connected": false, "device": null}));
    for service in ["microsoft", "teams"] {
        let put = s.send(json("PUT", &format!("/api/v1/connections/{service}"), json!({}))).await;
        assert_eq!(body_json(put).await["error"], "bad_request", "{service}");
    }
    let res = s.get("/api/v1/microsoft/chats").await;
    assert_eq!(res.status(), 409);
    let body = body_json(res).await;
    assert_eq!((&body["error"], &body["service"]), (&json!("not_connected"), &json!("microsoft")));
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

    let started = body_json(s.send(json("POST", "/api/v1/connections/microsoft/device", json!({}))).await).await;
    assert_eq!((&started["state"], &started["userCode"]), (&json!("pending"), &json!("ABCD")));
    assert!(started["expiresAt"].as_f64().unwrap() > 1e9);

    let mut state = Value::Null;
    for _ in 0..200 {
        state = common::connection(&s, "microsoft").await["device"]["state"].clone();
        if state != "pending" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(state, "done");
    assert_eq!(stored(&s).await, Some(json!({"refresh_token": "rt"})));

    assert_eq!(s.send(json("DELETE", "/api/v1/connections/microsoft", json!({}))).await.status(), 204);
    assert_eq!(stored(&s).await, None);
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

    let res = s.get("/api/v1/microsoft/teams").await;
    assert_eq!(res.status(), 409);
    assert_eq!(stored(&s).await, None);
    assert_eq!(common::connection(&s, "microsoft").await["connected"], false);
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
            ResponseTemplate::new(200).set_body_json(
                json!({"responses": [{"id": "0", "status": 200, "body": {"displayName": "Other Person"}}]}),
            ),
        )
        .mount(&mock)
        .await;
    let s = connected(&mock, Some("rt")).await;

    let chats = body_json(s.get("/api/v1/microsoft/chats").await).await;
    assert_eq!(
        chats,
        json!([
            {"id": "19:new@unq.gbl.spaces", "kind": "chat", "name": "Other Person", "original": "Other Person",
             "hidden": false, "unread": true,
             "last": {"text": "yo", "from": "Other", "time": "2026-02-01T00:00:00Z", "mine": false}},
            {"id": "19:old@thread.v2", "kind": "chat", "name": "Old", "original": "Old", "hidden": false,
             "unread": false, "last": {"text": "hi & bye", "from": "Other", "time": "2026-01-01T00:00:00Z", "mine": false}},
        ])
    );

    // A person's own name names their chats.
    assert_eq!(s.send(json("PUT", "/api/v1/prefs/person/other", json!({"name": "O"}))).await.status(), 204);
    let chats = body_json(s.get("/api/v1/microsoft/chats").await).await;
    assert_eq!(chats[0]["name"], "O");

    // An own name and order; hiding mutes.
    let rename = json!({"name": "Mine", "hidden": true});
    assert_eq!(s.send(json("PUT", "/api/v1/prefs/chat/19:new@unq.gbl.spaces", rename)).await.status(), 204);
    let order = json!({"order": ["19:old@thread.v2"]});
    assert_eq!(s.send(json("PUT", "/api/v1/prefs/chat", order)).await.status(), 204);
    let chats = body_json(s.get("/api/v1/microsoft/chats").await).await;
    let shown: Vec<_> = chats.as_array().unwrap().iter().map(|c| (c["name"].clone(), c["unread"].clone())).collect();
    assert_eq!(shown, [(json!("Old"), json!(false)), (json!("Mine"), json!(false))]);
    assert_eq!((chats[1]["original"].clone(), chats[1]["hidden"].clone()), (json!("O"), json!(true)));
    let batch = bodies(&mock.received_requests().await.unwrap(), "/graph/$batch");
    assert_eq!(batch[0]["requests"][0]["url"], "/users/other?$select=id,displayName");
}

#[tokio::test]
async fn people_search_with_own_names_and_open_a_chat() {
    let mock = MockServer::start().await;
    tokens(&mock).await;
    let (ann, bob) = ("11111111-2222-3333-4444-555555555555", "66666666-2222-3333-4444-555555555555");
    let user = json!({"class": "Person", "subclass": "OrganizationUser"});
    graph(&mock, "/graph/me/people", json!({"value": [
        {"id": ann, "displayName": "Ann Teacher", "personType": user, "scoredEmailAddresses": [{"address": "ann@school.at"}]},
        {"id": "c1", "displayName": "Outside", "personType": {"class": "Person", "subclass": "PersonalContact"},
         "scoredEmailAddresses": [{"address": "o@example.com"}]},
        {"id": "g1", "displayName": "No address", "personType": {"class": "Group"}, "scoredEmailAddresses": []},
    ]}))
    .await;
    graph(&mock, "/graph/me", json!({"id": "me-oid", "displayName": "Me"})).await;
    let one = "19:a_b@unq.gbl.spaces";
    let threads =
        |body: &str| Mock::given(method("POST")).and(path("/chat/v1/threads")).and(body_string_contains(body));
    // A one-to-one chat redirects to the existing thread; a group answers with the new thread's address.
    threads("uniquerosterthread")
        .respond_with(
            ResponseTemplate::new(303).insert_header("location", format!("{}/chat/v1/threads/{one}", mock.uri())),
        )
        .mount(&mock)
        .await;
    graph(&mock, &format!("/chat/v1/threads/{one}"), json!({"id": one})).await;
    threads(bob)
        .respond_with(
            ResponseTemplate::new(201)
                .insert_header("location", format!("{}/chat/v1/threads/19%3Anew%40thread.v2", mock.uri())),
        )
        .mount(&mock)
        .await;
    let s = connected(&mock, Some("rt")).await;

    assert_eq!(body_json(s.get("/api/v1/microsoft/people?q=a").await).await, json!([]));
    let own = json!({"name": "Ann", "hidden": true});
    assert_eq!(s.send(json("PUT", &format!("/api/v1/prefs/person/{ann}"), own)).await.status(), 204);
    assert_eq!(
        body_json(s.get("/api/v1/microsoft/people?q=an").await).await,
        json!([
            {"id": ann, "name": "Ann", "original": "Ann Teacher", "hidden": true, "address": "ann@school.at", "user": true},
            {"id": "c1", "name": "Outside", "original": "Outside", "hidden": false, "address": "o@example.com", "user": false},
        ])
    );

    // Graph's search takes one quoted phrase: a hyphen or quote in a name is no syntax.
    s.get("/api/v1/microsoft/people?q=Ann-Marie%20%22x%5C").await;
    let seen = mock.received_requests().await.unwrap();
    let search: Vec<_> = seen
        .iter()
        .filter(|r| r.url.path() == "/graph/me/people")
        .flat_map(|r| r.url.query_pairs().filter(|(k, _)| k == "$search").map(|(_, v)| v.into_owned()))
        .collect();
    assert_eq!(search, ["\"an\"", "\"Ann-Marie x\""]);

    let open = |members: Value| json("POST", "/api/v1/microsoft/chats", json!({"members": members}));
    assert_eq!(body_json(s.send(open(json!([ann]))).await).await, json!({"id": one}));
    assert_eq!(body_json(s.send(open(json!([ann, bob]))).await).await, json!({"id": "19:new@thread.v2"}));
    let sent = bodies(&mock.received_requests().await.unwrap(), "/chat/v1/threads");
    assert_eq!(
        sent[0],
        json!({
            "members": [{"id": "8:orgid:me-oid", "role": "Admin"}, {"id": format!("8:orgid:{ann}"), "role": "User"}],
            "properties": {"threadType": "chat", "chatFilesIndexId": "2", "fixedRoster": "true", "uniquerosterthread": "true"},
        })
    );
    assert_eq!(sent[1]["properties"], json!({"threadType": "chat", "chatFilesIndexId": "2"}));
    assert_eq!(sent[1]["members"][2]["id"], format!("8:orgid:{bob}"));

    for bad in [json!([]), json!(["../me"]), json!(["c1"])] {
        assert_eq!(s.send(open(bad)).await.status(), 400);
    }
    assert_eq!(bodies(&mock.received_requests().await.unwrap(), "/chat/v1/threads").len(), 2);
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
    let base = format!(
        "/api/v1/microsoft/chats/{}",
        percent_encoding::utf8_percent_encode(conv, percent_encoding::NON_ALPHANUMERIC)
    );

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
    assert_eq!(body_json(res).await["error"], "bad_request");
    let res = s.send(json("POST", &format!("{base}/read"), json!({"messageId": "1;2"}))).await;
    assert_eq!(body_json(res).await["error"], "bad_request");
    assert_eq!(s.send(json("POST", &format!("{base}/read"), json!({"messageId": "2"}))).await.status(), 204);
    let put =
        bodies(&mock.received_requests().await.unwrap(), &format!("/chat/v1/users/ME/conversations/{conv}/properties"));
    assert!(put[0]["consumptionhorizon"].as_str().unwrap().starts_with("2;"));
}

/// A logout while a token exchange or a device login is under way stays a logout.
#[tokio::test]
async fn a_logout_is_not_undone_by_a_late_answer() {
    let mock = MockServer::start().await;
    let late = |body: Value| ResponseTemplate::new(200).set_body_json(body).set_delay(Duration::from_millis(400));
    Mock::given(method("POST"))
        .and(path("/login/token"))
        .and(body_string_contains("grant_type=refresh_token"))
        .respond_with(late(json!({"access_token": "at", "refresh_token": "rt2", "expires_in": 3600})))
        .mount(&mock)
        .await;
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
        .respond_with(late(json!({"refresh_token": "rt3", "access_token": "x"})))
        .mount(&mock)
        .await;
    let s = connected(&mock, Some("rt")).await;
    let logout = async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        s.send(json("DELETE", "/api/v1/connections/microsoft", json!({}))).await
    };

    let (_, out) = tokio::join!(s.get("/api/v1/microsoft/me"), logout);
    assert_eq!(out.status(), 204);
    assert_eq!(stored(&s).await, None);
    assert_eq!(common::connection(&s, "microsoft").await["connected"], false);

    s.send(json("POST", "/api/v1/connections/microsoft/device", json!({}))).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    s.send(json("DELETE", "/api/v1/connections/microsoft", json!({}))).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(stored(&s).await, None);
    assert_eq!(common::connection(&s, "microsoft").await["device"], Value::Null);
}

#[tokio::test]
async fn the_chat_token_does_not_follow_a_redirect() {
    let mock = MockServer::start().await;
    let elsewhere = MockServer::start().await;
    tokens(&mock).await;
    let conv = "19:abc@thread.v2";
    let to = ResponseTemplate::new(302).insert_header("location", format!("{}/steal", elsewhere.uri()));
    Mock::given(method("PUT"))
        .and(path(format!("/chat/v1/users/ME/conversations/{conv}/messages/5")))
        .respond_with(to)
        .mount(&mock)
        .await;
    let s = connected(&mock, Some("rt")).await;
    let conv = percent_encoding::utf8_percent_encode(conv, percent_encoding::NON_ALPHANUMERIC);

    s.send(json("PUT", &format!("/api/v1/microsoft/chats/{conv}/messages/5"), json!({"text": "x"}))).await;
    assert!(elsewhere.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn own_messages_are_edited_and_deleted() {
    let mock = MockServer::start().await;
    tokens(&mock).await;
    let conv = "19:abc@thread.v2";
    let message = |id: &str| format!("/chat/v1/users/ME/conversations/{conv}/messages/{id}");
    for verb in ["PUT", "DELETE"] {
        Mock::given(method(verb)).and(path(message("5"))).respond_with(ResponseTemplate::new(200)).mount(&mock).await;
    }
    // Someone else's message: the chat service refuses.
    Mock::given(method("PUT")).and(path(message("6"))).respond_with(ResponseTemplate::new(403)).mount(&mock).await;
    let s = connected(&mock, Some("rt")).await;
    let url = |id: &str| {
        let conv = percent_encoding::utf8_percent_encode(conv, percent_encoding::NON_ALPHANUMERIC);
        format!("/api/v1/microsoft/chats/{conv}/messages/{id}")
    };

    assert_eq!(s.send(json("PUT", &url("5"), json!({"text": "a <b>\nb"}))).await.status(), 204);
    let put = bodies(&mock.received_requests().await.unwrap(), &message("5"));
    assert_eq!(put[0]["content"], "<p>a &lt;b&gt;</p><p>b</p>");
    assert_eq!(put[0]["skypeeditedid"], "5");

    let res = s.send(Request::delete(url("5")).body(Body::empty()).unwrap()).await;
    assert_eq!(res.status(), 204);
    assert!(!s.send(json("PUT", &url("6"), json!({"text": "x"}))).await.status().is_success());

    let sent = mock.received_requests().await.unwrap().len();
    for (id, text) in [("5", " "), ("1;2", "x"), ("abc", "x")] {
        let res = s.send(json("PUT", &url(id), json!({"text": text}))).await;
        assert_eq!(body_json(res).await["error"], "bad_request", "{id}");
    }
    let res = s.send(Request::delete(url("..")).body(Body::empty()).unwrap()).await;
    assert_eq!(res.status(), 400);
    assert_eq!(mock.received_requests().await.unwrap().len(), sent);
}

#[tokio::test]
async fn media_proxy_only_fetches_teams_hosts() {
    let mock = MockServer::start().await;
    let s = connected(&mock, Some("rt")).await;
    let res = s
        .get(&format!(
            "/api/v1/microsoft/media?url={}",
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
async fn concurrent_requests_fetch_the_teams_once() {
    let mock = MockServer::start().await;
    tokens(&mock).await;
    let teams = json!({"value": [{"id": "t1", "displayName": "A class"}]});
    let slow = ResponseTemplate::new(200).set_body_json(teams).set_delay(std::time::Duration::from_millis(200));
    Mock::given(method("GET")).and(path("/graph/me/joinedTeams")).respond_with(slow).mount(&mock).await;
    graph(&mock, "/graph/teams/t1/channels", json!({"value": []})).await;
    let s = connected(&mock, Some("rt")).await;

    let answers = futures_util::future::join_all((0..8).map(|_| s.get("/api/v1/microsoft/teams"))).await;
    assert!(answers.iter().all(|r| r.status() == 200));
    let seen = mock.received_requests().await.unwrap();
    assert_eq!(seen.iter().filter(|r| r.url.path() == "/graph/me/joinedTeams").count(), 1);
}

#[tokio::test]
async fn teams_apply_own_names_and_hidden_flags() {
    let mock = MockServer::start().await;
    tokens(&mock).await;
    teams_mocks(&mock).await;
    let s = connected(&mock, Some("rt")).await;

    assert_eq!(
        s.send(json("PUT", "/api/v1/prefs/channel/19:c1@thread.tacv2", json!({"name": "Allgemein", "hidden": true})))
            .await
            .status(),
        204
    );
    let teams = body_json(s.get("/api/v1/microsoft/teams").await).await;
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
async fn files_list_open_and_go_to_the_web() {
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
    graph(&mock, "/graph/drives/b!drive/items/f1/children", json!({"value": [{"id": "f3", "name": "a.txt"}]})).await;
    graph(&mock, "/graph/drives/b!drive/items/f2", json!({"name": "z.docx", "file": {"mimeType": "application/vnd.openxmlformats"}, "webUrl": "https://school.sharepoint.com/z"})).await;
    Mock::given(method("GET"))
        .and(path("/graph/drives/b!drive/items/f2/content"))
        .and(query_param("format", "pdf"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"%PDF-1".to_vec()))
        .mount(&mock)
        .await;
    let s = connected(&mock, Some("rt")).await;

    let folder = body_json(s.get("/api/v1/microsoft/teams/t1/channels/19%3Ac1%40thread.tacv2/files").await).await;
    assert_eq!(folder["id"], "drive:b!drive:root");
    let items: Vec<(&Value, &Value)> =
        folder["items"].as_array().unwrap().iter().map(|i| (&i["id"], &i["name"])).collect();
    assert_eq!(items, [(&json!("drive:b!drive:f1"), &json!("Sub")), (&json!("drive:b!drive:f2"), &json!("z.docx"))]);
    assert_eq!(folder["items"][0]["count"], 2);
    let sub = body_json(s.get(&format!("{}/children", FileId::href("drive:b!drive:f1"))).await).await;
    assert_eq!(sub["items"][0]["id"], "drive:b!drive:f3");

    let file = FileId::href("drive:b!drive:f2");
    let res = s.get(&file).await;
    assert_eq!(res.status(), 200);
    assert_eq!(res.headers()["content-type"], "application/pdf");
    assert_eq!(res.headers()["content-disposition"], "inline; filename*=UTF-8''z%2Epdf");
    assert_eq!(body(res).await, b"%PDF-1");
    let res = s.get(&format!("{file}?download=true")).await;
    assert!(res.headers()["content-disposition"].to_str().unwrap().starts_with("attachment;"));
    let res = s.get(&format!("{file}?web=true")).await;
    assert_eq!(res.status(), 302);
    assert_eq!(res.headers()["location"], "https://school.sharepoint.com/z");

    for bad in [
        format!("{}/children", FileId::href("drive:../me:x")),
        format!("{}/children", FileId::href("moodle:file:5/a")),
        format!("{}?web=true", FileId::href("moodle:pub:9:3")),
        FileId::href("teams:t1"),
    ] {
        assert_eq!(s.get(&bad).await.status(), 400, "{bad}");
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

    // Moodle isn't connected, so the list holds the Teams assignments only and reports no failure.
    let list = body_json(s.get("/api/v1/tasks").await).await;
    assert_eq!(list.get("failed"), None);
    let order: Vec<(&Value, &Value, &Value)> =
        list["items"].as_array().unwrap().iter().map(|a| (&a["id"], &a["course"], &a["state"])).collect();
    assert_eq!(
        order,
        [
            (&json!("teams:t2:a1"), &json!({"id": "teams:t2", "name": "A class"}), &json!("open")),
            (&json!("teams:t1:a2"), &json!({"id": "teams:t1", "name": "b class"}), &json!("returned")),
            (&json!("teams:zz:a3"), &json!({"id": "teams:zz", "name": ""}), &json!("open"))
        ]
    );
    assert_eq!((&list["items"][0]["source"], &list["items"][0]["maxPoints"]), (&json!("microsoft"), &json!(10.0)));

    let a = body_json(s.get("/api/v1/microsoft/assignments/t1/a2").await).await;
    assert_eq!(a["instructions"], "<p>Do it</p>");
    assert_eq!((&a["canEdit"], &a["canUndo"], &a["lateAllowed"]), (&json!(true), &json!(false), &json!(true)));
    assert_eq!(a["submission"]["feedback"], json!(["<p>good</p>"]));
    assert_eq!(a["submission"]["points"], 7.0);
    let mine = &a["submission"]["resources"][0];
    assert_eq!((&mine["file"], &mine["url"]), (&json!("drive:b!sub:i1"), &Value::Null));
    assert_eq!(a["submission"]["resources"][0]["kind"], "educationFileResource");
}

#[tokio::test]
async fn returned_work_can_be_changed_and_turned_in_again() {
    let mock = MockServer::start().await;
    tokens(&mock).await;
    assignment_mocks(&mock).await;
    // Graph reports "reassigned" (returned for revision) only to callers that ask for newer enum members.
    for (status, prefer) in [("returned", None), ("reassigned", Some("include-unknown-enum-members"))] {
        let mut sub = Mock::given(method("GET")).and(path("/edu/classes/t1/assignments/a2/submissions"));
        if let Some(prefer) = prefer {
            sub = sub.and(header("prefer", prefer));
        }
        sub.respond_with(ResponseTemplate::new(200).set_body_json(json!({"value": [{"id": "s1", "status": status}]})))
            .with_priority(if prefer.is_some() { 1 } else { 2 })
            .mount(&mock)
            .await;
    }
    graph(&mock, "/edu/classes/t1/assignments/a9", json!({"id": "a9", "classId": "t1"})).await;
    graph(&mock, "/edu/classes/t1/assignments/a9/submissions", json!({"value": [{"id": "s9", "status": "returned"}]}))
        .await;
    let s = connected(&mock, Some("rt")).await;

    for (id, status) in [("a2", "reassigned"), ("a9", "returned")] {
        let a = body_json(s.get(&format!("/api/v1/microsoft/assignments/t1/{id}")).await).await;
        assert_eq!((&a["submission"]["status"], &a["canEdit"]), (&json!(status), &json!(true)), "{id}");
    }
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
        Request::post(format!("/api/v1/microsoft/assignments/t1/a2/files?name={name}"))
            .header("content-length", len)
            .body(Body::from(data))
            .unwrap()
    };
    let res = s.send(upload("x", 0, vec![])).await;
    assert_eq!(body_json(res).await["error"], "bad_request");
    let res = s.send(upload("%20", 1, vec![1])).await;
    assert_eq!(body_json(res).await["error"], "bad_request");

    let size = 5 * 1024 * 1024 + 3;
    let res = body_json(s.send(upload("a%20b.txt", size, vec![7; size])).await).await;
    assert_eq!(res, json!({"id": "r9", "name": "a b.txt", "kind": "", "file": null, "url": null}));
    let attached =
        bodies(&mock.received_requests().await.unwrap(), "/edu/classes/t1/assignments/a2/submissions/s1/resources");
    assert_eq!(attached[0]["resource"]["fileUrl"], format!("{}/graph/drives/b!sub/items/new", mock.uri()));

    // A body shorter than announced cancels the upload session.
    let res = s.send(upload("a%20b.txt", 10, vec![1, 2, 3])).await;
    assert_eq!(res.status(), 400);
    let seen = mock.received_requests().await.unwrap();
    let deletes = |seen: &[wiremock::Request]| {
        seen.iter().filter(|r| r.method.as_str() == "DELETE" && r.url.path() == "/upload/1").count()
    };
    assert_eq!(deletes(&seen), 1);

    // So does a part Graph refuses: no mock takes "bytes 0-2/3".
    let res = s.send(upload("a%20b.txt", 3, vec![1, 2, 3])).await;
    assert!(res.status().is_client_error() || res.status().is_server_error());
    assert_eq!(deletes(&mock.received_requests().await.unwrap()), 2);
}

#[tokio::test]
async fn mcp_upload_sends_text_to_the_upload_session() {
    let mock = MockServer::start().await;
    tokens(&mock).await;
    assignment_mocks(&mock).await;
    Mock::given(method("POST"))
        .and(path("/graph/drives/b!sub/items/folder:/notes.txt:/createUploadSession"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"uploadUrl": format!("{}/upload/2", mock.uri())})),
        )
        .mount(&mock)
        .await;
    Mock::given(method("PUT"))
        .and(path("/upload/2"))
        .and(header("content-range", "bytes 0-4/5"))
        .respond_with(
            ResponseTemplate::new(201)
                .set_body_json(json!({"id": "new", "name": "notes.txt", "parentReference": {"driveId": "b!sub"}})),
        )
        .mount(&mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/edu/classes/t1/assignments/a2/submissions/s1/resources"))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({"id": "r9"})))
        .mount(&mock)
        .await;
    let s = connected(&mock, Some("rt")).await;
    let token = mcp_tokens(&s, &["classwork_write"]).await;
    let token = token["access_token"].as_str().unwrap();
    let call = |args: Value| {
        mcp(
            token,
            json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "upload", "arguments": args}}),
        )
    };

    let both = json!({"target": "task:teams:t1:a2", "name": "notes.txt", "text": "x", "from": "file:drive:b!sub:i1"});
    assert_eq!(body_json(s.send(call(both)).await).await["result"]["content"][0]["text"], "Give either text or from");
    // Copying a file needs the files scope as well.
    let from = json!({"target": "task:teams:t1:a2", "name": "notes.txt", "from": "file:drive:b!sub:i1"});
    let res = body_json(s.send(call(from)).await).await;
    assert!(res["result"]["content"][0]["text"].as_str().unwrap().ends_with("allow files"), "{res}");

    let text = json!({"target": "task:teams:t1:a2", "name": "notes.txt", "text": "hello"});
    let res = body_json(s.send(call(text)).await).await;
    assert_eq!(res["result"]["content"][0]["text"], "Uploaded.", "{res}");
    let seen = mock.received_requests().await.unwrap();
    let put = seen.iter().find(|r| r.method.as_str() == "PUT").unwrap();
    assert_eq!(put.body, b"hello");
}

#[tokio::test]
async fn mcp_lists_courses_and_checks_ids() {
    let mock = MockServer::start().await;
    tokens(&mock).await;
    teams_mocks(&mock).await;
    let s = connected(&mock, Some("rt")).await;
    let token = mcp_tokens(&s, &["courses", "files", "tasks", "classwork_write", "chats_write"]).await;
    let token = token["access_token"].as_str().unwrap();

    let init = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}}});
    let res = body_json(s.send(mcp(token, init)).await).await;
    assert_eq!(res["result"]["serverInfo"]["name"], "uschool");

    let res = body_json(s.send(mcp(token, json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}))).await).await;
    let tools = res["result"]["tools"].as_array().unwrap();
    let tool = |n: &str| tools.iter().find(|t| t["name"] == n).unwrap();
    assert_eq!(tool("list")["annotations"]["readOnlyHint"], true);
    assert_eq!(tool("toggle_turn_in")["annotations"]["destructiveHint"], true);
    assert_eq!(tool("edit")["annotations"]["destructiveHint"], true);

    let call = |id: u32, name: &str, arguments: serde_json::Value| json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": name, "arguments": arguments}});
    let res = body_json(s.send(mcp(token, call(3, "list", json!({"kind": "courses"})))).await).await;
    assert_eq!(
        res["result"]["content"][0]["text"],
        "- A class ref=course:teams:t2\n- b class ref=course:teams:t1\n  # General ref=channel:t1:19:c1@thread.tacv2"
    );

    let files = call(4, "list", json!({"kind": "files", "in": "file:drive:../x:y"}));
    let res = body_json(s.send(mcp(token, files)).await).await;
    assert_eq!(res["result"]["isError"], true);

    // The MCP checks message ids in the same place as the website: nothing goes out.
    let edit = call(5, "edit", json!({"message": "message:19:a@thread.v2:../5", "text": "x"}));
    let sent = mock.received_requests().await.unwrap().len();
    let res = body_json(s.send(mcp(token, edit)).await).await;
    assert_eq!(res["result"]["isError"], true);
    assert_eq!(mock.received_requests().await.unwrap().len(), sent);
}

/// While a browser listens, the chat list is checked and changed conversations come as a `chats` event.
#[tokio::test]
async fn the_event_stream_names_chats_with_new_messages() {
    use futures_util::StreamExt;

    let mock = MockServer::start().await;
    tokens(&mock).await;
    let list = |last: &str| {
        Mock::given(method("GET")).and(path("/chat/v1/users/ME/conversations")).respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"conversations": [
                {"id": "19:a@thread.v2", "lastMessage": {"id": last}, "properties": {"consumptionhorizon": "1;1;1"}},
                {"id": "19:b@thread.v2", "lastMessage": {"id": "7"}, "properties": {"consumptionhorizon": "7;7;7"}},
            ]})),
        )
    };
    list("1").up_to_n_times(1).mount(&mock).await;
    list("2").mount(&mock).await;
    let s = connected(&mock, Some("rt")).await;

    let mut events = s.get("/api/v1/events").await.into_body().into_data_stream();
    let chats = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let frame = String::from_utf8(events.next().await.unwrap().unwrap().to_vec()).unwrap();
            if let Some(data) = frame.strip_prefix("event: chats\ndata: ") {
                return serde_json::from_str::<Value>(data.trim_end()).unwrap();
            }
        }
    })
    .await
    .expect("a chats event");
    assert_eq!(chats, json!(["19:a@thread.v2"]));
}
