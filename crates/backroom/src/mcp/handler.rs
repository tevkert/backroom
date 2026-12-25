//! The MCP `ServerHandler`: an adapter over [`crate::tools`]. It turns each
//! [`ToolSpec`] into an `rmcp` tool and each [`ToolOutput`] into a `CallToolResult`; the tools,
//! their schemas and every check live in `tools`.

use std::sync::Arc;

use base64::Engine as _;
use laravel::axum::http::request::Parts;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, CustomRequest, CustomResult, ErrorCode,
    Implementation, ListToolsResult, PaginatedRequestParams, ResourceContents, ServerCapabilities, ServerConfig, Tool,
    ToolAnnotations,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler};

use super::McpBridge;
use crate::tools::instructions::MCP as INSTRUCTIONS;
use crate::tools::{ToolContent, ToolOutput, ToolSpec, Toolset};

/// The stateless MCP handler.
#[derive(Clone, Copy, Debug)]
pub struct BackroomMcp;

/// The name the MCP server gives itself on `initialize`.
pub(crate) const SERVER_NAME: &str = "backroom";

impl ServerHandler for BackroomMcp {
    fn get_info(&self) -> ServerConfig {
        let mut info = ServerConfig::new(ServerCapabilities::builder().enable_tools().build());
        info.server_info = Implementation::new(SERVER_NAME, env!("CARGO_PKG_VERSION"));
        info.instructions = Some(INSTRUCTIONS.into());
        info
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let bridge = bridge(&context)?;
        let (admin, asked) = (bridge.admin.clone(), bridge.asked.clone());
        let work = async move {
            let rt = admin.runtime().await?;
            #[cfg(feature = "testing")]
            if crate::testing::explain_probing() {
                crate::explain::probe(&rt, &admin).await;
            }
            let narrowing = asked.narrowing(&rt, &admin).await?;
            Toolset::new(&rt, &admin).narrowed(narrowing).list().await
        };
        // A test's explanation counter reaches the spawned handler.
        #[cfg(feature = "testing")]
        let work = Box::pin(crate::testing::with_check_scope(bridge.checks.clone(), Box::pin(work)));
        let tools = bridge
            .laravel
            .clone()
            .scope(work)
            .await
            .map_err(|error| ErrorData::internal_error(error.public_message(), None))?;
        Ok(ListToolsResult::with_all_items(
            tools.into_iter().map(mcp_tool).collect(),
        ))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let bridge = bridge(&context)?;
        let (admin, asked) = (bridge.admin.clone(), bridge.asked.clone());
        let work = async move {
            let rt = admin.runtime().await.map_err(|error| (error, None))?;
            let narrowing = asked.narrowing(&rt, &admin).await.map_err(|error| (error, None))?;
            let tools = Toolset::new(&rt, &admin).narrowed(narrowing);
            tools
                .call_for_agent(&request.name, request.arguments.unwrap_or_default())
                .await
                .map_err(|refusal| (refusal.error, refusal.text))
        };
        // A test's file points and upload probe reach the spawned handler.
        #[cfg(feature = "testing")]
        let work = Box::pin(crate::testing::with_file_scopes(bridge.files.clone(), Box::pin(work)));
        #[cfg(feature = "testing")]
        let work = Box::pin(crate::testing::with_check_scope(bridge.checks.clone(), work));
        let outcome = bridge.laravel.clone().scope(work).await;
        Ok(match outcome {
            Ok(output) => mcp_result(output),
            Err((error, text)) => {
                let mut result = CallToolResult::structured_error(error.envelope(Some(&bridge.admin.trace_id)));
                if let Some(text) = text {
                    result.content = vec![ContentBlock::text(text)];
                }
                result
            }
        }
        .into())
    }

    /// A `tools/call` with params that don't parse is JSON-RPC's invalid params (`-32602`), as MCP
    /// specifies; any other method stays unknown (`-32601`).
    async fn on_custom_request(
        &self,
        request: CustomRequest,
        _context: RequestContext<RoleServer>,
    ) -> Result<CustomResult, ErrorData> {
        let CustomRequest { method, params, .. } = request;
        Err(match invalid_params(&method, params) {
            Some(message) => ErrorData::invalid_params(message, None),
            None => ErrorData::new(ErrorCode::METHOD_NOT_FOUND, method, None),
        })
    }
}

/// Why `params` don't fit `tools/call`, or `None` for another method. A `tools/call` whose params
/// don't parse reaches the handler as a custom request, which rmcp would answer as an unknown
/// method.
fn invalid_params(method: &str, params: Option<serde_json::Value>) -> Option<String> {
    if method != "tools/call" {
        return None;
    }
    let error = serde_json::from_value::<CallToolRequestParams>(params.unwrap_or(serde_json::Value::Null)).err();
    Some(match error {
        Some(error) => format!("Invalid params for `{method}`: {error}."),
        None => format!("Invalid params for `{method}`."),
    })
}

/// The bridge the route handler stored; without it the request never passed authentication.
fn bridge(context: &RequestContext<RoleServer>) -> Result<McpBridge, ErrorData> {
    context
        .extensions
        .get::<Parts>()
        .and_then(|parts| parts.extensions.get::<McpBridge>())
        .cloned()
        .ok_or_else(|| ErrorData::invalid_request("Unauthenticated.", None))
}

/// A tool as `rmcp` lists it.
fn mcp_tool(spec: ToolSpec) -> Tool {
    let schema = match spec.input_schema {
        serde_json::Value::Object(schema) => schema,
        _ => serde_json::Map::new(),
    };
    let annotations = ToolAnnotations::new()
        .read_only(spec.hints.read_only)
        .destructive(spec.hints.destructive)
        .idempotent(spec.hints.idempotent);
    let mut tool = Tool::new(spec.name, spec.description, Arc::new(schema)).with_annotations(annotations);
    if let Some(title) = spec.title {
        tool = tool.with_title(title);
    }
    if let Some(serde_json::Value::Object(output)) = spec.output_schema {
        tool = tool.with_raw_output_schema(Arc::new(output));
    }
    tool
}

/// The tool result: the structured value (or error), the summary text in place of the JSON, then
/// the file content as base64 (`image`, or an embedded `application/octet-stream` blob).
fn mcp_result(output: ToolOutput) -> CallToolResult {
    let mut result = if output.is_error {
        CallToolResult::structured_error(output.value)
    } else {
        CallToolResult::structured(output.value)
    };
    if let Some(text) = output.text {
        result.content = vec![ContentBlock::text(text)];
    }
    let base64 = base64::engine::general_purpose::STANDARD;
    result
        .content
        .extend(output.content.into_iter().map(|content| match content {
            ToolContent::Image { bytes, mime_type } => ContentBlock::image(base64.encode(bytes), mime_type),
            ToolContent::File { bytes, uri } => ContentBlock::resource(
                ResourceContents::blob(base64.encode(bytes), uri).with_mime_type(crate::files::serve::OCTET_STREAM),
            ),
            ToolContent::Text(text) => ContentBlock::text(text),
        }));
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::BUILTIN_TOOLS;

    #[test]
    fn instructions_mention_runs_and_dry_runs() {
        for phrase in ["runs_get", "dry_run", "more than one"] {
            assert!(INSTRUCTIONS.contains(phrase), "{phrase}");
        }
    }

    /// Clients pass this on to people as a promise, so it says no more than the audit log keeps.
    #[test]
    fn instructions_say_what_is_audited_and_what_is_not() {
        assert!(INSTRUCTIONS.contains("checked against this token's permissions"));
        assert!(INSTRUCTIONS.contains("Ordinary reads, searches and dry runs do not create an audit entry"));
        assert!(!INSTRUCTIONS.contains("Every call is authorized for this token's actor and audited"));
    }

    /// What an agent would otherwise say wrongly with confidence: that a hidden field doesn't exist,
    /// that its person's confirmation is an admin's approval, that a UTC time is a local one.
    #[test]
    fn instructions_say_how_to_speak_of_hidden_fields_confirmations_and_times() {
        for said in [
            "it isn't visible to you, never that the panel or the record doesn't have it",
            "(`confirm_by_id` in `approvals_get` and `approvals_list`) it is a personal confirmation",
            "another person who holds one of its `approver_roles`",
            "label it `UTC` or convert it to the panel's time zone",
        ] {
            assert!(INSTRUCTIONS.contains(said), "{said}: {INSTRUCTIONS}");
        }
    }

    /// The page tools are built-ins (a resource slugged `pages` collides) and the
    /// instructions name them.
    #[test]
    fn the_page_tools_are_built_ins_named_in_the_instructions() {
        for name in ["pages_list", "pages_get", "pages_update"] {
            assert!(BUILTIN_TOOLS.contains(&name), "{name}");
            assert!(INSTRUCTIONS.contains(name), "{name}");
        }
        assert!(INSTRUCTIONS.contains("Pages:"));
    }
}
