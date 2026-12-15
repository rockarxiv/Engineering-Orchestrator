//! Whether the system agent read the pipeline it is changing (`roles/pipelineRead.ts`): the gated
//! port (`desktop-roles-pipelineread-rs`), used rather than written again, behind the names the
//! roles call it by.

use serde_json::Value;

use crate::core::store::Outcome;

use super::thrown;

/// `PIPELINE_GRAPH_TOOL`.
pub const PIPELINE_GRAPH_TOOL: &str = "pipeline_get";
/// `SCREEN_TOOL`.
pub const SCREEN_TOOL: &str = "view_current";
/// `PIPELINE_READ_SERVER`: EO's administrative server (`ADMIN_MCP_SERVER_NAME`).
// recorded-literal: the constant ADMIN_MCP_SERVER_NAME from @eo/core
pub const PIPELINE_READ_SERVER: &str = "eo_admin";

/// `pipelineReadToolOf(name)`.
pub fn pipeline_read_tool_of(name: &str) -> Outcome<Option<Value>> {
    desktop_roles_pipelineread_rs::port::pipeline_read_tool_of(name.to_owned()).map_err(thrown)
}

/// `adminToolOf(name)`.
pub fn admin_tool_of(name: &str) -> Outcome<Value> {
    desktop_roles_pipelineread_rs::port::admin_tool_of(name.to_owned()).map_err(thrown)
}

/// `pipelineReadVerdict(events, pipelineId)`.
pub fn pipeline_read_verdict(events: &Value, pipeline_id: &str) -> Outcome<Value> {
    desktop_roles_pipelineread_rs::port::pipeline_read_verdict(
        events.clone(),
        pipeline_id.to_owned(),
    )
    .map_err(thrown)
}
