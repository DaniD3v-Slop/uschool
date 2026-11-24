//! School hub server (AI-written Rust port of the Python server). Contract: docs/API.md.

pub mod auth;
pub mod config;
pub mod error;
pub mod extract;
pub mod mcp;
pub mod microsoft;
pub mod prefs;
pub mod store;
pub mod web;

use std::{ops::Deref, sync::Arc, time::Duration};

use axum::{
    Json, Router,
    extract::State,
    http::{Request, StatusCode},
    middleware,
    response::IntoResponse,
    routing::{get, put},
};
use serde_json::json;
use tower_http::{compression::CompressionLayer, trace::TraceLayer};

use crate::{
    config::{AppAuth, Config},
    error::{Error, Result},
    extract::Json as Body,
};

/// Shared server state.
#[derive(Clone)]
pub struct App(Arc<Inner>);

pub struct Inner {
    pub config: Config,
    pub auth: auth::Auth,
    pub prefs: Arc<prefs::Prefs>,
    pub ms: Arc<microsoft::Microsoft>,
    pub mcp_token: String,
}

impl Deref for App {
    type Target = Inner;

    fn deref(&self) -> &Inner {
        &self.0
    }
}

impl App {
    pub fn new(config: Config) -> std::io::Result<Self> {
        let data = &config.data_dir;
        std::fs::create_dir_all(data)?;

        let secret = store::secret(&data.join("session-secret"), || hex::encode(rand::random::<[u8; 32]>()))?;
        let password = match (&config.app_password, config.app_auth) {
            (Some(p), _) if !p.is_empty() => p.clone(),
            (_, AppAuth::Password) => store::secret(&data.join("app-password"), || store::token(18))?,
            (_, AppAuth::None) => String::new(),
        };

        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(Duration::from_secs(60))
            .build()
            .map_err(std::io::Error::other)?;
        let prefs = Arc::new(prefs::Prefs::load(data.join("prefs.json")));

        Ok(Self(Arc::new(Inner {
            auth: auth::Auth::new(config.app_auth, secret, password, config.secure_cookies),
            ms: Arc::new(microsoft::Microsoft::new(http, config.upstreams.clone(), prefs.clone(), data)),
            mcp_token: store::secret(&data.join("mcp-token"), || store::token(36))?,
            prefs,
            config,
        })))
    }
}

pub fn router(app: App) -> Router {
    let guarded = Router::new()
        .route("/api/prefs/{item}", put(set_pref))
        .merge(microsoft::routes::routes())
        .route_layer(middleware::from_fn_with_state(app.clone(), auth::require));

    Router::new()
        .route("/healthz", get(|| async { Json(json!({"ok": true})) }))
        .merge(auth::routes())
        .merge(guarded)
        .merge(mcp::routes(&app))
        .merge(web::website(&app))
        .layer(middleware::from_fn_with_state(app.clone(), web::canonical_host))
        .layer(middleware::from_fn(web::same_origin))
        .layer(CompressionLayer::new())
        // Spans carry the path only: signed links keep their signature in the query.
        .layer(TraceLayer::new_for_http().make_span_with(
            |req: &Request<_>| tracing::info_span!("request", method = %req.method(), path = req.uri().path()),
        ))
        .with_state(app)
}

async fn set_pref(
    State(app): State<App>,
    axum::extract::Path(item): axum::extract::Path<String>,
    Body(change): Body<prefs::Change>,
) -> Result<impl IntoResponse> {
    if !prefs::ID.is_match(&item) {
        return Err(Error::bad_id());
    }
    app.prefs.update(&item, change)?;
    Ok(StatusCode::NO_CONTENT)
}
