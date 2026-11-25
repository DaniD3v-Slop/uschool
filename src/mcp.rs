//! MCP server (AI-written): streamable HTTP at /api/mcp, stateless with JSON answers, behind a per-user bearer token
//! instead of the app login. Tools live next to the code they call (`microsoft::tools`) and act for the token's user.
//! Provisional until the MCP design is agreed with the user.

use std::sync::Arc;

use axum::{
    Json, Router,
    extract::{Request, State},
    http::{HeaderMap, StatusCode, header, request::Parts},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use rmcp::{
    ServerHandler,
    handler::server::router::tool::ToolRouter,
    tool_handler,
    transport::streamable_http_server::{
        StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
    },
};
use rusqlite::OptionalExtension;
use serde::Serialize;
use serde_json::json;
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{
    App,
    db::UserId,
    error::{Error, Result},
    microsoft::Microsoft,
    store,
};

pub type ToolResult = Result<String, String>;

/// The text a tool answers with on failure.
pub fn fail(e: Error) -> String {
    match e {
        Error::Upstream { service: Some(s), status, detail } => format!("{s:?} error {status}: {detail}"),
        e => e.to_string(),
    }
}

#[derive(Clone)]
pub struct Mcp {
    pub(crate) app: App,
    router: Arc<ToolRouter<Mcp>>,
}

impl Mcp {
    /// The Microsoft account of the token's user.
    pub(crate) fn ms(&self, parts: &Parts) -> Result<Arc<Microsoft>, String> {
        let user = parts.extensions.get::<UserId>().copied().ok_or("unauthorized")?;
        self.app.ms.get(user).map_err(fail)
    }
}

#[tool_handler(
    router = self.router,
    name = "school",
    instructions = "The user's school hub (HTL Spengergasse). Microsoft account: Teams chats, class teams, channel files \
        and assignments. Reading is free; send_message acts as the user on the real school account, so only send what \
        the user asked for. Own messages: edit_message, delete_message. Teams assignments: remove_assignment_file, \
        turn_in, undo_turn_in. Every write (send, edit, delete, turn in, remove) changes the real school account: only \
        on the user's word."
)]
impl ServerHandler for Mcp {}

pub fn routes(app: &App) -> Router<App> {
    let router = Arc::new(Mcp::microsoft_tools());
    let app_for_tools = app.clone();
    let service = StreamableHttpService::new(
        move || Ok(Mcp { app: app_for_tools.clone(), router: router.clone() }),
        Arc::new(LocalSessionManager::default()),
        StreamableHttpServerConfig::default()
            .with_legacy_session_mode(false)
            .with_json_response(true)
            .with_sse_keep_alive(None)
            // Reached through the reverse proxy under the public name; DNS rebinding needs the token anyway.
            .disable_allowed_hosts()
            // MCP clients aren't browsers: any Origin header is refused.
            .enforce_origin_validation()
            .with_max_request_body_bytes(1024 * 1024),
    );
    Router::new().route_service("/api/mcp", service).route_layer(middleware::from_fn_with_state(app.clone(), bearer))
}

/// Finds the token's user by the token's hash and hands it to the tools as a request extension.
async fn bearer(State(app): State<App>, headers: HeaderMap, mut req: Request, next: Next) -> Response {
    let token = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()?.strip_prefix("Bearer "));
    let user = token.map_or(Ok(None), |t| {
        app.db.read(|c| {
            c.query_row("SELECT user_id FROM mcp_tokens WHERE token_hash = ?1", [store::hash(t)], |r| {
                r.get::<_, UserId>(0)
            })
            .optional()
        })
    });
    match user {
        Ok(Some(user)) => {
            req.extensions_mut().insert(user);
            next.run(req).await
        }
        Ok(None) => (StatusCode::UNAUTHORIZED, Json(json!({"error": "unauthorized"}))).into_response(),
        Err(e) => e.into_response(),
    }
}

/// `POST /api/v1/mcp/token` (app login): a new token for the user; the old one stops working.
pub fn token_routes() -> OpenApiRouter<App> {
    OpenApiRouter::new().routes(routes!(new_token))
}

#[derive(Serialize, ToSchema)]
#[schema(as = mcp::Token)]
struct Token {
    /// The bearer token for `/api/mcp`, shown once.
    token: String,
}

/// A new MCP token; the previous one stops working.
#[utoipa::path(post, path = "/api/v1/mcp/token", responses((status = 200, body = Token)))]
async fn new_token(State(app): State<App>, user: UserId) -> Result<Json<Token>> {
    let token = store::token(36);
    app.db.write(|c| {
        c.execute(
            "INSERT INTO mcp_tokens (token_hash, user_id) VALUES (?1, ?2)
             ON CONFLICT (user_id) DO UPDATE SET token_hash = excluded.token_hash",
            (store::hash(&token), user),
        )
    })?;
    Ok(Json(Token { token }))
}
