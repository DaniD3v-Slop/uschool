//! Request guards and the website (AI-written).

use axum::{
    Router,
    extract::{Request, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Redirect, Response},
};
use tower::{Layer, ServiceExt};
use tower_http::{
    services::{ServeDir, ServeFile},
    set_header::SetResponseHeaderLayer,
};

use crate::{
    App,
    error::{Code, Error},
};

/// Refuses cross-site writes, like Go's `CrossOriginProtection`: browsers send `Sec-Fetch-Site`, older ones `Origin`.
/// Requests without either (curl, MCP clients) aren't from a browser and pass.
pub async fn same_origin(req: Request, next: Next) -> Response {
    let safe = matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS);
    if safe || is_same_origin(req.headers()) {
        return next.run(req).await;
    }
    Error::new(StatusCode::FORBIDDEN, Code::Forbidden, "Cross-origin request").into_response()
}

fn is_same_origin(headers: &HeaderMap) -> bool {
    if let Some(site) = headers.get("sec-fetch-site") {
        return site == "same-origin" || site == "none";
    }

    let Some(origin) = headers.get(header::ORIGIN) else {
        return true;
    };
    let host = headers.get(header::HOST).and_then(|h| h.to_str().ok());
    let origin_host = origin.to_str().ok().and_then(|o| url::Url::parse(o).ok()).map(|u| match u.port() {
        Some(port) => format!("{}:{port}", u.host_str().unwrap_or_default()),
        None => u.host_str().unwrap_or_default().to_owned(),
    });
    host.is_some() && host == origin_host.as_deref()
}

/// Pages opened on another host name under the canonical host's parent domain (the old teams.galsever.com) move to
/// CANONICAL_HOST; API and MCP calls are answered on any name.
pub async fn canonical_host(State(app): State<App>, req: Request, next: Next) -> Response {
    if let Some(target) =
        app.config.canonical_host.as_deref().filter(|h| !h.is_empty()).and_then(|canonical| redirect(canonical, &req))
    {
        // The answer depends on X-Forwarded-Host, which a cache in between may not key on.
        return ([(header::CACHE_CONTROL, "no-store")], Redirect::permanent(&target)).into_response();
    }
    next.run(req).await
}

fn redirect(canonical: &str, req: &Request) -> Option<String> {
    let path = req.uri().path();
    if req.method() != Method::GET
        || path.starts_with("/api/")
        || path.starts_with("/auth/")
        || path.starts_with("/oauth/")
        || path.starts_with("/.well-known/")
        || path == "/healthz"
    {
        return None;
    }

    let headers = req.headers();
    let host = headers.get("x-forwarded-host").or_else(|| headers.get(header::HOST))?.to_str().ok()?;
    let host = host.split(':').next()?;
    let (_, parent) = canonical.split_once('.')?;
    if host == canonical || !host.strip_suffix(parent)?.ends_with('.') {
        return None;
    }

    let query = req.uri().query().map(|q| format!("?{q}")).unwrap_or_default();
    Some(format!("https://{canonical}{path}{query}"))
}

/// The built frontend: hashed assets cached forever, everything else revalidated, unknown paths get index.html.
pub fn website(app: &App) -> Router<App> {
    let dir = &app.config.web_dir;
    // The build writes .br and .gz copies; the compression layer leaves those alone.
    let assets = ServeDir::new(dir.join("assets"))
        .append_index_html_on_directories(false)
        .precompressed_br()
        .precompressed_gzip();
    let cache = |v| SetResponseHeaderLayer::overriding(header::CACHE_CONTROL, HeaderValue::from_static(v));
    let index = ServeFile::new(dir.join("index.html")).precompressed_br().precompressed_gzip();
    let pages = ServeDir::new(dir).precompressed_br().precompressed_gzip().fallback(index);
    Router::new()
        .nest_service("/assets", cache("public, max-age=31536000, immutable").layer(assets))
        .fallback(move |req: Request| page(pages.clone(), req))
        .layer(SetResponseHeaderLayer::if_not_present(header::CACHE_CONTROL, HeaderValue::from_static("no-cache")))
        // The precompressed copies depend on Accept-Encoding too, but only the compression layer says so on its own.
        .layer(SetResponseHeaderLayer::if_not_present(header::VARY, HeaderValue::from_static("accept-encoding")))
        .layer(SetResponseHeaderLayer::overriding(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(PAGE_CSP)))
}

/// Only the built scripts run, so a sanitizer miss in a message, mail or course page can't run any. Images and fonts
/// come from anywhere: a mail's frame inherits this policy, and its own decides on remote images.
const PAGE_CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; \
    img-src 'self' data: blob: https: http:; font-src 'self' data: https: http:; media-src 'self' https:; \
    object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'";

/// Headers for every response that doesn't set its own: no other site frames it, nothing is sniffed into another
/// type, and with an HTTPS origin browsers stay on HTTPS.
pub fn headers(app: &App, router: Router<App>) -> Router<App> {
    let https = app.config.public_url.as_ref().is_some_and(|u| u.scheme() == "https");
    let hsts = https.then(|| HeaderValue::from_static("max-age=31536000"));
    let header = |name, value| SetResponseHeaderLayer::if_not_present(name, HeaderValue::from_static(value));
    router
        .layer(header(header::CONTENT_SECURITY_POLICY, "frame-ancestors 'none'"))
        .layer(header(header::X_CONTENT_TYPE_OPTIONS, "nosniff"))
        .layer(header(header::REFERRER_POLICY, "same-origin"))
        .layer(SetResponseHeaderLayer::if_not_present(header::STRICT_TRANSPORT_SECURITY, move |_: &Response| {
            hsts.clone()
        }))
}

async fn page(pages: ServeDir<ServeFile>, req: Request) -> Response {
    if req.uri().path().starts_with("/api/") {
        return Error::not_found("Not found").into_response();
    }

    let res = pages.oneshot(req).await.expect("ServeDir is infallible");
    if res.status() == StatusCode::NOT_FOUND {
        return Error::new(StatusCode::SERVICE_UNAVAILABLE, Code::Unavailable, "Website not built").into_response();
    }
    res.into_response()
}
