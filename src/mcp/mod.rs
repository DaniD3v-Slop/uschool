//! MCP server (AI-written): streamable HTTP at /api/mcp, stateless with JSON answers, behind OAuth access tokens
//! (`oauth`). A few tools over the same services as API v1: `list` and `read` take refs (`refs`) and check the scope of
//! the kind, each write tool has its own scope. Tools act for the token's user and are left out without their scope.

mod list;
mod read;
mod refs;
mod search;
pub(crate) mod text;
mod write;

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
    pub(crate) fn user(&self, parts: &Parts) -> Result<UserId, String> {
        parts.extensions.get::<UserId>().copied().ok_or_else(|| "unauthorized".into())
    }

    /// The Microsoft account of the token's user.
    pub(crate) async fn ms(&self, parts: &Parts) -> Result<Arc<Microsoft>, String> {
        self.app.ms.get(self.user(parts)?).await.map_err(fail)
    }

    /// Fails unless the token has the scope.
    pub(crate) fn need(&self, parts: &Parts, scope: Scope) -> Result<(), String> {
        let granted = parts.extensions.get::<Access>().is_some_and(|a| a.scopes.contains(&scope));
        granted.then_some(()).ok_or_else(|| format!("Not granted: connect the app again and allow {}", scope.name()))
    }
}

#[tool_handler(
    router = self.router,
    name = "uschool",
    instructions = "The user's school accounts: Teams and Moodle tasks and courses, Teams chats, files and mail, \
        WebUntis absences, Moodle choices and school books. list a kind, then read or write with the ref= it shows. \
        Write tools act as the user on the real accounts: use them only for what the user asked."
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
            let needed = Scope::of_tool(&request.name).map_or_else(|| request.name.to_string(), |s| s.name().into());
            let text = format!("Not granted: connect the app again and allow {needed}");
            return Ok(CallToolResult::error(vec![ContentBlock::text(text)]).into());
        }
        self.router.call(ToolCallContext::new(self, request, context)).await
    }
}

/// `list` and `read` need any read scope and check the kind's, `search` files or books; a write tool needs its own.
fn granted(context: &RequestContext<RoleServer>, tool: &str) -> bool {
    let Some(access) = context.extensions.get::<Parts>().and_then(|p| p.extensions.get::<Access>()) else {
        return false;
    };
    match tool {
        "list" | "read" => access.scopes.iter().any(|s| !s.writes()),
        "search" => access.scopes.iter().any(|s| matches!(s, Scope::Files | Scope::Tasks | Scope::Books)),
        tool => Scope::of_tool(tool).is_some_and(|s| access.scopes.contains(&s)),
    }
}

pub fn routes(app: &App) -> Router<App> {
    let mut router = Mcp::list_tools() + Mcp::read_tools() + Mcp::search_tools() + Mcp::write_tools();
    // 2020-12 is MCP's default dialect; the key would cost every turn's context about 50 bytes a tool.
    for route in router.map.values_mut() {
        Arc::make_mut(&mut route.attr.input_schema).remove("$schema");
    }
    let router = Arc::new(router);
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
    match oauth.access(&app.db, token).await {
        Ok(Some(access)) => {
            req.extensions_mut().insert(access.user);
            req.extensions_mut().insert(access);
            next.run(req).await
        }
        Ok(None) => oauth.challenge(true),
        Err(e) => e.into_response(),
    }
}
