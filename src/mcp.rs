//! MCP server (AI-written): streamable HTTP at /api/mcp, stateless with JSON answers, behind OAuth access tokens
//! (`oauth`). Tools live next to the code they call (`microsoft::tools`), act for the token's user and are left out
//! when the token lacks their scope.

use std::sync::Arc;

use axum::{
    Router,
    extract::{Request, State},
    http::{HeaderMap, header, request::Parts},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use rmcp::{
    ErrorData, RoleServer, ServerHandler,
    handler::server::{router::tool::ToolRouter, tool::ToolCallContext},
    model::{
        CacheScope, CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, ListToolsResult,
        PaginatedRequestParams, ProtocolVersion, ResultType,
    },
    service::RequestContext,
    tool_handler,
    transport::streamable_http_server::{
        StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
    },
};

use crate::{
    App,
    db::UserId,
    error::Error,
    microsoft::Microsoft,
    oauth::{Access, Scope},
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
impl ServerHandler for Mcp {
    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let cache_hints = context.protocol_version().is_some_and(|v| v >= ProtocolVersion::V_2026_07_28);
        let tools = self.router.list_all().into_iter().filter(|t| granted(&context, &t.name)).collect();
        Ok(ListToolsResult {
            result_type: Some(ResultType::COMPLETE),
            tools,
            meta: None,
            next_cursor: None,
            ttl_ms: cache_hints.then_some(0),
            // The list depends on the token's scopes.
            cache_scope: cache_hints.then_some(CacheScope::Private),
        })
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        if self.router.has_route(&request.name) && !granted(&context, &request.name) {
            let text = format!("Not granted: connect the app again and allow {}", request.name);
            return Ok(CallToolResult::error(vec![ContentBlock::text(text)]).into());
        }
        self.router.call(ToolCallContext::new(self, request, context)).await
    }
}

/// The scope a tool needs; a tool without one is never shown.
fn scope(tool: &str) -> Option<Scope> {
    Some(match tool {
        "list_assignments" | "get_assignment" => Scope::Tasks,
        "list_teams" => Scope::Courses,
        "list_chats" => Scope::Chats,
        "read_messages" => Scope::Messages,
        "list_files" => Scope::Files,
        "send_message" => Scope::Send,
        "edit_message" => Scope::Edit,
        "delete_message" => Scope::Delete,
        "remove_assignment_file" => Scope::RemoveFile,
        "turn_in" | "undo_turn_in" => Scope::ToggleTurnIn,
        _ => return None,
    })
}

fn granted(context: &RequestContext<RoleServer>, tool: &str) -> bool {
    let access = context.extensions.get::<Parts>().and_then(|p| p.extensions.get::<Access>());
    access.zip(scope(tool)).is_some_and(|(a, s)| a.scopes.contains(&s))
}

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

/// Finds the token's grant and hands its user and scopes to the tools as request extensions.
async fn bearer(State(app): State<App>, headers: HeaderMap, mut req: Request, next: Next) -> Response {
    let Some(oauth) = &app.oauth else { return Error::not_found("The MCP needs PUBLIC_URL").into_response() };
    let token = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()?.strip_prefix("Bearer "));
    let Some(token) = token else { return oauth.challenge(false) };
    match oauth.access(&app.db, token) {
        Ok(Some(access)) => {
            req.extensions_mut().insert(access.user);
            req.extensions_mut().insert(access);
            next.run(req).await
        }
        Ok(None) => oauth.challenge(true),
        Err(e) => e.into_response(),
    }
}
