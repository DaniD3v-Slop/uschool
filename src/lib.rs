//! uschool server (AI-written Rust port of the Python server). Contract: docs/API.md.

pub mod account;
pub mod auth;
pub mod books;
pub mod cache;
pub mod config;
pub mod connections;
pub mod courses;
pub mod db;
pub mod error;
pub mod events;
pub mod extract;
pub mod file;
pub mod list;
pub mod login;
pub mod mcp;
pub mod microsoft;
pub mod moodle;
pub mod oauth;
pub mod openapi;
pub mod prefs;
pub mod search;
pub mod settings;
pub mod store;
pub mod subjects;
pub mod tasks;
pub mod teachers;
pub mod untis;
pub mod uploads;
pub mod web;

use std::{ops::Deref, sync::Arc, time::Duration};

use axum::{
    Json, Router,
    body::Bytes,
    http::{Extensions, HeaderMap, Request, StatusCode, Version, header},
    middleware,
    response::IntoResponse,
    routing::get,
};
use serde_json::json;
use tower_http::{
    catch_panic::CatchPanicLayer,
    compression::{CompressionLayer, DefaultPredicate, Predicate},
    trace::TraceLayer,
};
use utoipa::OpenApi;
use utoipa_axum::router::OpenApiRouter;

use crate::{
    config::Config,
    db::Db,
    error::{Error, Result},
};

/// Shared server state.
#[derive(Clone)]
pub struct App(Arc<Inner>);

pub struct Inner {
    pub config: Config,
    pub db: Arc<Db>,
    pub auth: auth::Auth,
    pub ms: microsoft::Accounts,
    pub untis: untis::Untis,
    pub moodle: moodle::Moodle,
    pub books: books::Books,
    pub search: search::Search,
    pub uploads: uploads::Uploads,
    pub cache: cache::Cache,
    /// None without `PUBLIC_URL`; the MCP needs it.
    pub oauth: Option<oauth::Oauth>,
}

impl Deref for App {
    type Target = Inner;

    fn deref(&self) -> &Inner {
        &self.0
    }
}

impl App {
    pub async fn new(config: Config) -> Result<Self, Box<dyn std::error::Error>> {
        std::fs::create_dir_all(&config.data_dir)?;
        let db = Arc::new(Db::open(&config.database_url).await?);

        let client = || {
            reqwest::Client::builder().connect_timeout(Duration::from_secs(10)).read_timeout(Duration::from_secs(60))
        };
        let http = client().build()?;
        // The chat service's token is a custom header, which reqwest keeps on a redirect to another host.
        let chat_http = client().redirect(reqwest::redirect::Policy::none()).build()?;

        let cache = cache::Cache::new(db.clone());
        let uploads = uploads::Uploads::new(config.data_dir.join("uploads"));
        let books = books::Books::new(&config, db.clone());
        books.sweep().await?;
        Ok(Self(Arc::new(Inner {
            auth: auth::Auth::new(&config, &db).await?,
            ms: microsoft::Accounts::new(http, chat_http, config.upstreams.clone(), db.clone(), cache.clone()),
            untis: untis::Untis::new(config.upstreams.clone(), db.clone(), cache.clone())?,
            moodle: moodle::Moodle::new(&config, db.clone(), uploads.clone(), cache.clone())?,
            books,
            search: search::Search::new(
                db.clone(),
                config
                    .extract_url
                    .clone()
                    .map(|u| search::Extractor::new(u, config.extract_token.clone()))
                    .transpose()?,
                config
                    .embed_url
                    .clone()
                    .zip(config.embed_model.clone())
                    .map(|(u, m)| search::Vectors::new(u, m, config.embed_token.clone()))
                    .transpose()?,
            ),
            uploads,
            cache,
            oauth: oauth::Oauth::new(&config, db.clone())?,
            db,
            config,
        })))
    }
}

pub fn router(app: App) -> Router {
    let (guarded, api) = OpenApiRouter::with_openapi(openapi::Doc::openapi())
        .merge(account::routes())
        .merge(connections::routes())
        .merge(prefs::routes())
        .merge(settings::routes())
        .merge(microsoft::routes::routes())
        .merge(untis::routes::routes())
        .merge(moodle::routes::routes())
        .merge(books::routes::routes())
        .merge(search::routes())
        .merge(tasks::routes())
        .merge(courses::routes())
        .merge(subjects::routes())
        .merge(teachers::routes())
        .merge(file::routes())
        .merge(uploads::routes())
        .merge(oauth::api_routes())
        .merge(events::routes())
        .split_for_parts();
    let api = Bytes::from(openapi::finish(api).to_pretty_json().expect("the API description serializes"));
    let guarded = guarded
        .route("/api/v1/openapi.json", get(async move || ([(header::CONTENT_TYPE, "application/json")], api)))
        .route_layer(middleware::from_fn_with_state(app.clone(), moodle::routes::fresh))
        .route_layer(middleware::from_fn(cache::scope))
        .route_layer(middleware::from_fn_with_state(app.clone(), auth::require));

    let all = Router::new()
        .route("/healthz", get(|| async { Json(json!({"ok": true})) }))
        .merge(auth::routes())
        .merge(oauth::routes())
        .merge(guarded)
        .merge(mcp::routes(&app))
        .merge(web::website(&app));
    web::headers(&app, all)
        .layer(middleware::from_fn_with_state(app.clone(), web::canonical_host))
        .layer(middleware::from_fn(web::same_origin))
        .layer(CompressionLayer::new().compress_when(DefaultPredicate::new().and(compressible)))
        // Spans carry the path only: queries hold search terms and upstream addresses.
        .layer(TraceLayer::new_for_http().make_span_with(
            |req: &Request<_>| tracing::info_span!("request", method = %req.method(), path = req.uri().path()),
        ))
        .layer(CatchPanicLayer::custom(|_| Error::Internal(std::io::Error::other("handler panicked")).into_response()))
        .with_state(app)
}

/// Text compresses; PDFs, archives, audio and video from the school services are compressed already.
fn compressible(_: StatusCode, _: Version, headers: &HeaderMap, _: &Extensions) -> bool {
    let mime = headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).map(file::essence).unwrap_or_default();
    mime.starts_with("text/")
        || ["application/json", "application/javascript", "application/xml", "image/svg+xml"].contains(&mime.as_str())
}
