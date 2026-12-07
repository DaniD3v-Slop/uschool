//! The MCP's OAuth: metadata, registration and metadata documents, consent, PKCE, rotation and revocation
//! (AI-written).

mod common;

use axum::{body::Body, http::Request};
use common::{
    Server, VERIFIER, authorize, body, body_json, challenge, consent, form, header, json, mcp, mcp_tokens, server,
    server_with, tool_names,
};
use serde_json::json;
use wiremock::{Mock, MockServer, ResponseTemplate, matchers::path};

/// tools/list in bytes; raise it only for a tool that earns its place.
const SIZE_CAP: usize = 6050;

async fn app() -> Server {
    server(&["--public-url", "https://school.example"]).await
}

#[tokio::test]
async fn clients_find_the_server_from_the_mcp_challenge() {
    let s = app().await;
    let res = s.send(mcp("nope", json!({}))).await;
    assert_eq!(res.status(), 401);
    assert_eq!(
        header(&res, "www-authenticate"),
        r#"Bearer error="invalid_token", resource_metadata="https://school.example/.well-known/oauth-protected-resource/api/mcp", scope="tasks courses chats messages files mail people absences choices books""#
    );
    let res = s.send(Request::post("/api/mcp").body(Body::empty()).unwrap()).await;
    assert!(header(&res, "www-authenticate").starts_with("Bearer resource_metadata="));

    let prm = body_json(s.get("/.well-known/oauth-protected-resource/api/mcp").await).await;
    assert_eq!(prm["resource"], "https://school.example/api/mcp");
    assert_eq!(prm["authorization_servers"], json!(["https://school.example"]));

    let meta = body_json(s.get("/.well-known/oauth-authorization-server").await).await;
    assert_eq!(meta["issuer"], "https://school.example");
    assert_eq!(meta["token_endpoint"], "https://school.example/oauth/token");
    assert_eq!(meta["code_challenge_methods_supported"], json!(["S256"]));
    assert_eq!(meta["client_id_metadata_document_supported"], true);

    // Without PUBLIC_URL there is no issuer and no MCP.
    let s = server(&[]).await;
    assert_eq!(s.get("/.well-known/oauth-authorization-server").await.status(), 404);
    assert_eq!(s.send(mcp("x", json!({}))).await.status(), 404);
}

#[tokio::test]
async fn a_token_sees_only_its_granted_tools() {
    let s = app().await;
    let tokens = mcp_tokens(&s, &["chats", "courses"]).await;
    assert_eq!(tokens["token_type"], "Bearer");
    assert_eq!(tokens["expires_in"], 3600);
    assert_eq!(tokens["scope"], "courses chats");
    let token = tokens["access_token"].as_str().unwrap();
    assert_eq!(tool_names(&s, token).await, ["list", "read"]);

    let call = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
        "params": {"name": "send", "arguments": {"to": "chat:19:a@thread.v2", "text": "hi"}}});
    let res = body_json(s.send(mcp(token, call)).await).await;
    assert_eq!(res["result"]["isError"], true);
    assert_eq!(res["result"]["content"][0]["text"], "Not granted: connect the app again and allow chats_write");

    // `read` and `list` check the scope of the kind.
    for (name, arguments) in [("read", json!({"ref": "book:1"})), ("list", json!({"kind": "books"}))] {
        let call = json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": name, "arguments": arguments}});
        let res = body_json(s.send(mcp(token, call)).await).await;
        assert_eq!(res["result"]["content"][0]["text"], "Not granted: connect the app again and allow books");
    }
}

#[tokio::test]
async fn the_tool_list_stays_small() {
    let s = app().await;
    let all = [
        "tasks",
        "courses",
        "chats",
        "messages",
        "files",
        "mail",
        "people",
        "absences",
        "choices",
        "books",
        "classwork_write",
        "chats_write",
        "mail_write",
        "absences_write",
    ];
    let token = mcp_tokens(&s, &all).await;
    let token = token["access_token"].as_str().unwrap();
    let names = tool_names(&s, token).await;
    assert_eq!(names.len(), 12, "{names:?}");
    let res = s.send(mcp(token, json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}))).await;
    let size = body(res).await.len();
    // Every client sends the list to the model with each turn.
    assert!(size < SIZE_CAP, "tools/list grew to {size} bytes");
}

#[tokio::test]
async fn the_consent_page_ticks_what_the_client_asked_for_else_the_reads() {
    let s = app().await;
    let reg =
        json("POST", "/oauth/register", json!({"client_name": "Agent\u{7}", "redirect_uris": ["http://127.0.0.1/cb"]}));
    let res = s.send(reg).await;
    assert_eq!(res.status(), 201);
    let client = body_json(res).await;
    assert_eq!(client["client_name"], "Agent");
    assert_eq!(client["token_endpoint_auth_method"], "none");

    let id = authorize(
        &s,
        client["client_id"].as_str().unwrap(),
        "http://127.0.0.1:5555/cb",
        "chats chats_write send bogus",
    )
    .await;
    let req = body_json(s.get(&format!("/api/v1/oauth/requests/{id}")).await).await;
    assert_eq!(req["name"], "Agent");
    assert_eq!(req["site"], json!(null));
    assert_eq!(req["redirectHost"], "127.0.0.1");
    let ticked: Vec<_> =
        req["scopes"].as_array().unwrap().iter().filter(|c| c["ticked"] == true).map(|c| c["scope"].clone()).collect();
    assert_eq!(ticked, ["chats", "chats_write"]);

    let id = authorize(&s, client["client_id"].as_str().unwrap(), "http://127.0.0.1:5555/cb", "").await;
    let req = body_json(s.get(&format!("/api/v1/oauth/requests/{id}")).await).await;
    let ticked = req["scopes"].as_array().unwrap().iter().filter(|c| c["ticked"] == true).count();
    assert_eq!(ticked, 10);

    let answer = body_json(s.send(json("DELETE", &format!("/api/v1/oauth/requests/{id}"), json!({}))).await).await;
    assert_eq!(
        answer["redirect"],
        "http://127.0.0.1:5555/cb?error=access_denied&error_description=The+user+said+no&state=st&iss=https%3A%2F%2Fschool.example"
    );
    assert_eq!(s.get(&format!("/api/v1/oauth/requests/{id}")).await.status(), 404);
}

#[tokio::test]
async fn a_code_needs_its_verifier_and_works_once() {
    let s = app().await;
    let reg = json("POST", "/oauth/register", json!({"redirect_uris": ["https://app.example/cb"]}));
    let client = body_json(s.send(reg).await).await["client_id"].as_str().unwrap().to_owned();
    let exchange = |code: String, verifier: &'static str| {
        form(
            "/oauth/token",
            &[
                ("grant_type", "authorization_code"),
                ("code", &code),
                ("client_id", &client),
                ("code_verifier", verifier),
            ],
        )
    };

    let code = consent(&s, &authorize(&s, &client, "https://app.example/cb", "").await, &["tasks"]).await;
    let res = s.send(exchange(code.clone(), "wrong-verifier-wrong-verifier-wrong-verifier-wrong")).await;
    assert_eq!(res.status(), 400);
    assert_eq!(header(&res, "cache-control"), "no-store");
    assert_eq!(body_json(res).await["error"], "invalid_grant");
    // The failed try used the code up.
    assert_eq!(s.send(exchange(code, VERIFIER)).await.status(), 400);

    let code = consent(&s, &authorize(&s, &client, "https://app.example/cb", "").await, &["tasks"]).await;
    assert_eq!(s.send(exchange(code.clone(), VERIFIER)).await.status(), 200);
    assert_eq!(body_json(s.send(exchange(code, VERIFIER)).await).await["error"], "invalid_grant");

    // A code issued just before its account was deleted grants nothing.
    let code = consent(&s, &authorize(&s, &client, "https://app.example/cb", "").await, &["tasks"]).await;
    common::sql(&s, "UPDATE users SET issuer = 'deleted'").await;
    assert_eq!(body_json(s.send(exchange(code, VERIFIER)).await).await["error"], "invalid_grant");
}

#[tokio::test]
async fn a_reply_needs_the_mail_it_quotes() {
    let s = app().await;
    let tokens = mcp_tokens(&s, &["mail_write"]).await;
    let call = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "mail_send",
        "arguments": {"to": ["a@school.example"], "text": "hi", "reply_to": "mail:AAMk"}}});
    let res = body_json(s.send(mcp(tokens["access_token"].as_str().unwrap(), call)).await).await;
    assert_eq!(res["result"]["content"][0]["text"], "Not granted: connect the app again and allow mail");
}

#[tokio::test]
async fn bad_requests_never_reach_a_foreign_redirect() {
    let s = app().await;
    let reg = json("POST", "/oauth/register", json!({"redirect_uris": ["https://app.example/cb"]}));
    let client = body_json(s.send(reg).await).await["client_id"].as_str().unwrap().to_owned();

    let res = s
        .get(&format!("/oauth/authorize?response_type=code&client_id={client}&redirect_uri=https://evil.example/cb"))
        .await;
    assert_eq!(res.status(), 400);
    assert_eq!(s.get("/oauth/authorize?client_id=nope&redirect_uri=https://app.example/cb").await.status(), 400);

    // Anyone can register a client, so a bad request never sends the browser on to its redirect URI.
    let res = s
        .get(&format!(
            "/oauth/authorize?response_type=code&client_id={client}&redirect_uri=https://app.example/cb&state=s"
        ))
        .await;
    assert_eq!(res.status(), 400);
    let long = "s".repeat(1025);
    let res =
        s.get(&format!("/oauth/authorize?client_id={client}&redirect_uri=https://app.example/cb&state={long}")).await;
    assert_eq!(res.status(), 400);

    let bad = ["http://app.example/cb", "myapp://cb", "https://app.example/cb#frag"];
    for uri in bad {
        let res = s.send(json("POST", "/oauth/register", json!({"redirect_uris": [uri]}))).await;
        assert_eq!(body_json(res).await["error"], "invalid_redirect_uri", "{uri}");
    }
}

#[tokio::test]
async fn refresh_tokens_rotate_and_a_reused_one_ends_the_grant() {
    let s = app().await;
    let first = mcp_tokens(&s, &["chats"]).await;
    let client = first["client_id"].as_str().unwrap();
    let refresh = |token: &str| {
        form("/oauth/token", &[("grant_type", "refresh_token"), ("refresh_token", token), ("client_id", client)])
    };

    let second = body_json(s.send(refresh(first["refresh_token"].as_str().unwrap())).await).await;
    assert_eq!(second["scope"], "chats");
    assert_ne!(second["refresh_token"], first["refresh_token"]);
    assert_eq!(s.send(mcp(first["access_token"].as_str().unwrap(), json!({}))).await.status(), 401);
    assert_eq!(tool_names(&s, second["access_token"].as_str().unwrap()).await, ["list", "read"]);

    // Another client can't use it.
    let res = s
        .send(form(
            "/oauth/token",
            &[
                ("grant_type", "refresh_token"),
                ("refresh_token", second["refresh_token"].as_str().unwrap()),
                ("client_id", "x"),
            ],
        ))
        .await;
    assert_eq!(body_json(res).await["error"], "invalid_grant");

    // The old one again: whoever holds the new tokens loses them too.
    assert_eq!(s.send(refresh(first["refresh_token"].as_str().unwrap())).await.status(), 400);
    assert_eq!(s.send(mcp(second["access_token"].as_str().unwrap(), json!({}))).await.status(), 401);
    assert_eq!(s.send(refresh(second["refresh_token"].as_str().unwrap())).await.status(), 400);
}

#[tokio::test]
async fn the_website_lists_and_ends_grants() {
    let s = app().await;
    let tokens = mcp_tokens(&s, &["files", "chats_write"]).await;
    let grants = body_json(s.get("/api/v1/oauth/grants").await).await;
    assert_eq!(grants.as_array().unwrap().len(), 1);
    assert_eq!(grants[0]["name"], "Test");
    assert_eq!(grants[0]["scopes"], json!(["files", "chats_write"]));

    let id = grants[0]["id"].as_i64().unwrap();
    // New scopes hold for the token at once.
    let token = tokens["access_token"].as_str().unwrap();
    assert!(tool_names(&s, token).await.contains(&"edit".to_owned()));
    let change = json("PUT", &format!("/api/v1/oauth/grants/{id}"), json!({"scopes": ["books"]}));
    assert_eq!(s.send(change).await.status(), 204);
    assert_eq!(body_json(s.get("/api/v1/oauth/grants").await).await[0]["scopes"], json!(["books"]));
    assert_eq!(tool_names(&s, token).await, ["list", "read", "search"]);
    let none = json("PUT", &format!("/api/v1/oauth/grants/{id}"), json!({"scopes": []}));
    assert_eq!(s.send(none).await.status(), 400);
    let unknown = json("PUT", "/api/v1/oauth/grants/999", json!({"scopes": ["books"]}));
    assert_eq!(s.send(unknown).await.status(), 404);

    assert_eq!(s.send(json("DELETE", &format!("/api/v1/oauth/grants/{id}"), json!({}))).await.status(), 204);
    assert_eq!(s.send(mcp(tokens["access_token"].as_str().unwrap(), json!({}))).await.status(), 401);
    assert_eq!(body_json(s.get("/api/v1/oauth/grants").await).await, json!([]));
}

#[tokio::test]
async fn clients_can_be_metadata_documents() {
    let docs = MockServer::start().await;
    let id = format!("{}/client.json", docs.uri());
    let doc = json!({"client_id": id, "client_name": "Doc client", "redirect_uris": ["http://127.0.0.1/cb"]});
    Mock::given(path("/client.json")).respond_with(ResponseTemplate::new(200).set_body_json(&doc)).mount(&docs).await;
    let other = json!({"client_id": "https://elsewhere.example/c", "client_name": "x", "redirect_uris": ["http://127.0.0.1/cb"]});
    Mock::given(path("/other.json")).respond_with(ResponseTemplate::new(200).set_body_json(&other)).mount(&docs).await;
    let s =
        server_with(&["--public-url", "https://school.example"], |c| c.upstreams.local_client_documents = true).await;

    let request = authorize(&s, &id, "http://127.0.0.1:9000/cb", "").await;
    let req = body_json(s.get(&format!("/api/v1/oauth/requests/{request}")).await).await;
    assert_eq!(req["name"], "Doc client");
    assert_eq!(req["site"], "127.0.0.1");
    let code = consent(&s, &request, &["tasks"]).await;
    let res = s
        .send(form(
            "/oauth/token",
            &[("grant_type", "authorization_code"), ("code", &code), ("client_id", &id), ("code_verifier", VERIFIER)],
        ))
        .await;
    assert_eq!(body_json(res).await["scope"], "tasks");

    // A document must name itself; nothing else is fetched from the network for a client.
    let res =
        s.get(&format!("/oauth/authorize?client_id={}/other.json&redirect_uri=http://127.0.0.1/cb", docs.uri())).await;
    assert_eq!(body_json(res).await["detail"], "The metadata document names another client id");
    let s = app().await;
    let res = s.get(&format!("/oauth/authorize?client_id={id}&redirect_uri=http://127.0.0.1/cb")).await;
    assert_eq!(res.status(), 400);
    assert_eq!(docs.received_requests().await.unwrap().len(), 2);
}

#[tokio::test]
async fn signed_out_users_log_in_first_and_requests_stay_with_their_user() {
    let s = server(&[
        "--app-auth",
        "oidc",
        "--oidc-issuer",
        "https://idp.example",
        "--oidc-client-id",
        "school",
        "--public-url",
        "https://school.example",
    ])
    .await;
    let reg = json("POST", "/oauth/register", json!({"redirect_uris": ["https://app.example/cb"]}));
    let client = body_json(s.send(reg).await).await["client_id"].as_str().unwrap().to_owned();
    let query = format!(
        "response_type=code&client_id={client}&redirect_uri=https%3A%2F%2Fapp.example%2Fcb&code_challenge={}&code_challenge_method=S256",
        challenge(VERIFIER)
    );
    let res = s.get(&format!("/oauth/authorize?{query}")).await;
    assert_eq!(res.status(), 303);
    let login = url::Url::parse(&format!("https://school.example{}", header(&res, "location"))).unwrap();
    assert_eq!(login.path(), "/auth/login");
    let back = login.query_pairs().find(|(k, _)| k == "redirect").unwrap().1.into_owned();
    assert_eq!(back, format!("/oauth/authorize?{query}"));

    let session = async |sub: &str| {
        let token = format!("session-{sub}");
        let c = s.app.db.conn().await.unwrap();
        let sql = "INSERT INTO users (issuer, subject, created_at) VALUES ('i', $1, 0) RETURNING id";
        let user: i64 = c.query_one(sql, &[&sub]).await.unwrap().get(0);
        let sql = "INSERT INTO sessions (token_hash, user_id, created_at, used_at, expires_at, device)
                   VALUES ($1, $2, extract(epoch FROM now())::bigint, extract(epoch FROM now())::bigint, 9999999999, '')";
        c.execute(sql, &[&uschool::store::hash(&token), &user]).await.unwrap();
        format!("__Host-tm_session={token}")
    };
    let (a, b) = (session("a").await, session("b").await);
    let get =
        |path: String, cookie: &str| s.send(Request::get(path).header("cookie", cookie).body(Body::empty()).unwrap());
    let res = get(format!("/oauth/authorize?{query}"), &a).await;
    let id = header(&res, "location").strip_prefix("/consent?request=").unwrap().to_owned();
    assert_eq!(get(format!("/api/v1/oauth/requests/{id}"), &b).await.status(), 404);
    assert_eq!(get(format!("/api/v1/oauth/requests/{id}"), &a).await.status(), 200);
}

#[tokio::test]
async fn an_app_token_signs_in_to_the_api_and_others_dont() {
    let s = server(&[
        "--app-auth",
        "oidc",
        "--oidc-issuer",
        "https://idp.example",
        "--oidc-client-id",
        "school",
        "--public-url",
        "https://school.example",
    ])
    .await;
    let c = s.app.db.conn().await.unwrap();
    let sql = "INSERT INTO users (issuer, subject, name, created_at) VALUES ('i', 'a', 'Ada', 0) RETURNING id";
    let user: i64 = c.query_one(sql, &[]).await.unwrap().get(0);
    let grant = async |token: &str, scopes: &str| {
        let sql = "INSERT INTO oauth_grants (user_id, client_id, client_name, scopes, created_at, used_at, access_hash,
                   access_expires, refresh_hash, refresh_expires) VALUES ($1, 'c', 'App', $2, 0, 0, $3, 9999999999, $4, 9999999999)";
        let hashes = (uschool::store::hash(token), uschool::store::hash(&format!("r-{token}")));
        c.execute(sql, &[&user, &scopes, &hashes.0, &hashes.1]).await.unwrap();
    };
    grant("app-token", "app").await;
    grant("mcp-token", "tasks courses").await;

    let me = |token: &str| {
        let auth = format!("Bearer {token}");
        s.send(Request::get("/api/v1/me").header("authorization", auth).body(Body::empty()).unwrap())
    };
    let res = me("app-token").await;
    assert_eq!(res.status(), 200);
    assert_eq!(body_json(res).await["account"]["name"], "Ada");
    assert_eq!(me("mcp-token").await.status(), 401);
    assert_eq!(me("nope").await.status(), 401);

    // An app token isn't an MCP grant.
    let tools = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"});
    let res = body_json(s.send(mcp("app-token", tools)).await).await;
    assert_eq!(res["result"]["tools"], json!([]));
}

#[tokio::test]
async fn an_app_is_offered_only_the_app_scope_and_named_by_its_scheme() {
    let s = app().await;
    let reg = json(
        "POST",
        "/oauth/register",
        json!({"client_name": "Phone", "redirect_uris": ["vip.danidev.uschool:/oauth"]}),
    );
    let client = body_json(s.send(reg).await).await["client_id"].as_str().unwrap().to_owned();
    let id = authorize(&s, &client, "vip.danidev.uschool:/oauth", "app").await;
    let req = body_json(s.get(&format!("/api/v1/oauth/requests/{id}")).await).await;
    assert_eq!(req["redirectHost"], "vip.danidev.uschool");
    assert_eq!(req["scopes"], json!([{"scope": "app", "write": true, "ticked": true}]));
}
