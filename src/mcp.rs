//! MCP server (AI-written): streamable HTTP at /api/mcp, stateless with JSON answers, behind its own bearer token
//! (DATA_DIR/mcp-token) instead of the app login. Tools live next to the code they call (`microsoft::tools`).

use std::sync::Arc;

use axum::{
    Json, Router,
    extract::{Request, State},
    http::{HeaderMap, StatusCode, header},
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
use serde_json::json;
use subtle::ConstantTimeEq;

use crate::{App, error::Error};

pub type ToolResult = Result<String, String>;

/// The text a tool answers with on failure.
pub fn fail(e: Error) -> String {
    match e {
        Error::Upstream { status, detail } => format!("Microsoft error {status}: {detail}"),
        e => e.to_string(),
    }
}

#[derive(Clone)]
pub struct Mcp {
    pub(crate) app: App,
    router: Arc<ToolRouter<Mcp>>,
}

#[tool_handler(
    router = self.router,
    name = "school",
    instructions = "The user's school hub (HTL Spengergasse). Microsoft account: Teams chats, class teams, channel files \
        and assignments. Reading is free; send_message acts as the user on the real school account, so only send what \
        the user asked for. Teams assignments: remove_assignment_file, turn_in, undo_turn_in. Every write (send, turn \
        in, remove) changes the real school account: only on the user's word."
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

async fn bearer(State(app): State<App>, headers: HeaderMap, req: Request, next: Next) -> Response {
    let expected = format!("Bearer {}", app.mcp_token);
    let given = headers.get(header::AUTHORIZATION).map(|v| v.as_bytes()).unwrap_or_default();
    if !bool::from(given.ct_eq(expected.as_bytes())) {
        return (StatusCode::UNAUTHORIZED, Json(json!({"error": "unauthorized"}))).into_response();
    }
    next.run(req).await
}
