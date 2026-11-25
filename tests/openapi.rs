//! The committed API description matches the server's; `just api-types` writes it and the website's types anew.

mod common;

use common::body;

const COMMITTED: &str = "docs/openapi.json";

#[tokio::test]
async fn the_committed_description_is_current() {
    let s = common::server(&[]);
    let res = s.get("/api/v1/openapi.json").await;
    assert_eq!(res.status(), 200);
    let served = String::from_utf8(body(res).await).unwrap();

    if std::env::var_os("OPENAPI_WRITE").is_some() {
        std::fs::write(COMMITTED, &served).unwrap();
    }
    let committed = std::fs::read_to_string(COMMITTED).unwrap_or_default();
    assert!(committed == served, "{COMMITTED} is stale: run `just api-types`");
}
