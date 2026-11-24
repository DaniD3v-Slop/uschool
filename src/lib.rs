//! School hub server (AI-written Rust port of the Python server). Contract: docs/API.md.

pub mod auth;
pub mod books;
pub mod config;
pub mod db;
pub mod error;
pub mod extract;
pub mod file;
pub mod mcp;
pub mod microsoft;
pub mod moodle;
pub mod prefs;
pub mod store;
pub mod untis;
pub mod web;

use std::{ops::Deref, sync::Arc, time::Duration};

use axum::{
    Json, Router,
    extract::State,
    http::{Extensions, HeaderMap, Request, StatusCode, Version, header},
    middleware,
    response::IntoResponse,
    routing::{get, put},
};
use serde_json::json;
use tower_http::{
    catch_panic::CatchPanicLayer,
    compression::{CompressionLayer, DefaultPredicate, Predicate},
    trace::TraceLayer,
};

use crate::{
    config::Config,
    db::{Db, UserId},
    error::{Error, Result},
    extract::Json as Body,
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
}

impl Deref for App {
    type Target = Inner;

    fn deref(&self) -> &Inner {
        &self.0
    }
}

impl App {
    pub fn new(config: Config) -> Result<Self, Box<dyn std::error::Error>> {
        std::fs::create_dir_all(&config.data_dir)?;
        let db = Arc::new(Db::open(&config.data_dir.join("school.db"))?);

        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(Duration::from_secs(60))
            .build()?;

        Ok(Self(Arc::new(Inner {
            auth: auth::Auth::new(&config, &db)?,
            ms: microsoft::Accounts::new(http, config.upstreams.clone(), db.clone()),
            untis: untis::Untis::new(config.upstreams.clone(), db.clone())?,
            moodle: moodle::Moodle::new(&config, db.clone())?,
            // Its own connection: storing a book's text is one long write that must not hold up every request.
            books: books::Books::new(&config, Arc::new(Db::open(&config.data_dir.join("school.db"))?)),
            db,
            config,
        })))
    }
}

pub fn router(app: App) -> Router {
    let guarded = Router::new()
        .route("/api/prefs/{item}", put(set_pref))
        .merge(microsoft::routes::routes())
        .merge(untis::routes::routes())
        .merge(moodle::routes::routes())
        .merge(books::routes::routes())
        .merge(mcp::token_routes())
        .route_layer(middleware::from_fn_with_state(app.clone(), auth::require));

    Router::new()
        .route("/healthz", get(|| async { Json(json!({"ok": true})) }))
        .merge(auth::routes())
        .merge(guarded)
        .merge(mcp::routes(&app))
        .merge(web::website(&app))
        .layer(middleware::from_fn_with_state(app.clone(), web::canonical_host))
        .layer(middleware::from_fn(web::same_origin))
        .layer(CompressionLayer::new().compress_when(DefaultPredicate::new().and(compressible)))
        // Spans carry the path only: signed links keep their signature in the query.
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

async fn set_pref(
    State(app): State<App>,
    user: UserId,
    extract::Path(item): extract::Path<String>,
    Body(change): Body<prefs::Change>,
) -> Result<impl IntoResponse> {
    if !prefs::ID.is_match(&item) {
        return Err(Error::bad_id());
    }
    prefs::update(&app.db, user, &item, change)?;
    Ok(StatusCode::NO_CONTENT)
}
