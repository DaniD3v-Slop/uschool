//! The committed API description matches the server's; `just api-types` writes it and the website's types anew.

mod common;

use common::body;
use serde_json::Value;

const COMMITTED: &str = "docs/openapi.json";

#[tokio::test]
async fn the_committed_description_is_current() {
    let s = common::server(&[]).await;
    let res = s.get("/api/v1/openapi.json").await;
    assert_eq!(res.status(), 200);
    let served = String::from_utf8(body(res).await).unwrap();

    if std::env::var_os("OPENAPI_WRITE").is_some() {
        std::fs::write(COMMITTED, &served).unwrap();
    }
    let committed = std::fs::read_to_string(COMMITTED).unwrap_or_default();
    assert!(committed == served, "{COMMITTED} is stale: run `just api-types`");
}

/// A type used only as a parameter isn't registered by utoipa; its reference would point nowhere.
#[tokio::test]
async fn every_reference_resolves() {
    fn refs<'a>(v: &'a Value, out: &mut Vec<&'a str>) {
        match v {
            Value::Object(m) => {
                if let Some(Value::String(r)) = m.get("$ref") {
                    out.push(r);
                }
                m.values().for_each(|v| refs(v, out));
            }
            Value::Array(a) => a.iter().for_each(|v| refs(v, out)),
            _ => {}
        }
    }

    let s = common::server(&[]).await;
    let api = common::body_json(s.get("/api/v1/openapi.json").await).await;
    let mut found = vec![];
    refs(&api, &mut found);
    for r in found {
        let target = r.strip_prefix('#').and_then(|p| api.pointer(p));
        assert!(target.is_some(), "{r} points nowhere");
    }
}
