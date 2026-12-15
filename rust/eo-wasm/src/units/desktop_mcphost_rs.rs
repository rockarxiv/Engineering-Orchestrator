//! `apps/desktop/src/main/mcpHost/`: the bindings of rust/desktop-mcphost-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../desktop-mcphost-rs/src/port.rs"]
pub mod port;
#[path = "desktop_mcphost_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `isVoidChannel`.
fn is_void_channel_inner(channel: String) -> Result<bool, String> {
    let channel = crate::js::from_json(&channel)?;
    let out = port::is_void_channel(channel)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__isVoidChannel")]
pub fn is_void_channel(channel: String) -> Result<bool, JsError> {
    is_void_channel_inner(channel).map_err(|e| JsError::new(&e))
}

/// `inputSchemaFor`.
fn input_schema_for_inner(schema: String) -> Result<String, String> {
    let schema = crate::js::from_json(&schema)?;
    let out = port::input_schema_for(schema)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__inputSchemaFor")]
pub fn input_schema_for(schema: String) -> Result<String, JsError> {
    input_schema_for_inner(schema).map_err(|e| JsError::new(&e))
}

/// `itemIdArgumentsOf`.
fn item_id_arguments_of_inner(schema: String) -> Result<Vec<String>, String> {
    let schema = crate::js::from_json(&schema)?;
    let out = port::item_id_arguments_of(schema)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__itemIdArgumentsOf")]
pub fn item_id_arguments_of(schema: String) -> Result<Vec<String>, JsError> {
    item_id_arguments_of_inner(schema).map_err(|e| JsError::new(&e))
}

/// `withKeyAcceptingProperties`.
fn with_key_accepting_properties_inner(schema: String, names: String) -> Result<String, String> {
    let schema = crate::js::from_json(&schema)?;
    let names = crate::js::from_json(&names)?;
    let out = port::with_key_accepting_properties(schema, names)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__withKeyAcceptingProperties")]
pub fn with_key_accepting_properties(schema: String, names: String) -> Result<String, JsError> {
    with_key_accepting_properties_inner(schema, names).map_err(|e| JsError::new(&e))
}

/// `boundaryArguments`.
fn boundary_arguments_inner(schema: String, spelling: String) -> Result<String, String> {
    let schema = crate::js::from_json(&schema)?;
    let out = port::boundary_arguments(schema, spelling)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__boundaryArguments")]
pub fn boundary_arguments(schema: String, spelling: String) -> Result<String, JsError> {
    boundary_arguments_inner(schema, spelling).map_err(|e| JsError::new(&e))
}

/// `toLegacyShape`.
fn to_legacy_shape_inner(value: String) -> Result<String, String> {
    let value = crate::js::from_json(&value)?;
    let out = port::to_legacy_shape(value)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__toLegacyShape")]
pub fn to_legacy_shape(value: String) -> Result<String, JsError> {
    to_legacy_shape_inner(value).map_err(|e| JsError::new(&e))
}

/// `guideNamed`.
fn guide_named_inner(name: String) -> Result<String, String> {
    let out = port::guide_named(name)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__guideNamed")]
pub fn guide_named(name: String) -> Result<String, JsError> {
    guide_named_inner(name).map_err(|e| JsError::new(&e))
}

/// `advertisedSpelling`.
fn advertised_spelling_inner(name: String) -> Result<String, String> {
    let out = port::advertised_spelling(name)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__advertisedSpelling")]
pub fn advertised_spelling(name: String) -> Result<String, JsError> {
    advertised_spelling_inner(name).map_err(|e| JsError::new(&e))
}

/// `describeAgentRemoval`.
fn describe_agent_removal_inner(impact: String) -> Result<String, String> {
    let impact = crate::js::from_json(&impact)?;
    let out = port::describe_agent_removal(impact)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__describeAgentRemoval")]
pub fn describe_agent_removal(impact: String) -> Result<String, JsError> {
    describe_agent_removal_inner(impact).map_err(|e| JsError::new(&e))
}

/// `narrowingKeysFor`.
fn narrowing_keys_for_inner(list: Option<String>) -> Result<String, String> {
    let out = port::narrowing_keys_for(list)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__narrowingKeysFor")]
pub fn narrowing_keys_for(list: Option<String>) -> Result<String, JsError> {
    narrowing_keys_for_inner(list).map_err(|e| JsError::new(&e))
}

/// `withNarrowingProperties`.
fn with_narrowing_properties_inner(schema: String, list: Option<String>) -> Result<String, String> {
    let schema = crate::js::from_json(&schema)?;
    let out = port::with_narrowing_properties(schema, list)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__withNarrowingProperties")]
pub fn with_narrowing_properties(schema: String, list: Option<String>) -> Result<String, JsError> {
    with_narrowing_properties_inner(schema, list).map_err(|e| JsError::new(&e))
}

/// `splitArguments`.
fn split_arguments_inner(args: String, keys: String) -> Result<String, String> {
    let args = crate::js::from_json(&args)?;
    let keys = crate::js::from_json(&keys)?;
    let out = port::split_arguments(args, keys)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__splitArguments")]
pub fn split_arguments(args: String, keys: String) -> Result<String, JsError> {
    split_arguments_inner(args, keys).map_err(|e| JsError::new(&e))
}

/// `matches`.
fn matches_inner(element: String, condition: String) -> Result<String, String> {
    let element = crate::js::from_json(&element)?;
    let condition = crate::js::from_json(&condition)?;
    let out = port::matches(element, condition)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__matches")]
pub fn matches(element: String, condition: String) -> Result<String, JsError> {
    matches_inner(element, condition).map_err(|e| JsError::new(&e))
}

/// `narrowAnswer`.
fn narrow_answer_inner(
    data: String,
    list: Option<String>,
    narrowing: String,
) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let narrowing = crate::js::from_json(&narrowing)?;
    let out = port::narrow_answer(data, list, narrowing)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__narrowAnswer")]
pub fn narrow_answer(
    data: String,
    list: Option<String>,
    narrowing: String,
) -> Result<String, JsError> {
    narrow_answer_inner(data, list, narrowing).map_err(|e| JsError::new(&e))
}

/// `answerSize`.
fn answer_size_inner(text: String, data: String) -> Result<f64, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::answer_size(text, data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__answerSize")]
pub fn answer_size(text: String, data: String) -> Result<f64, JsError> {
    answer_size_inner(text, data).map_err(|e| JsError::new(&e))
}

/// `withinBudget`.
fn within_budget_inner(
    text: String,
    data: String,
    list: Option<String>,
    tool: String,
) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::within_budget(text, data, list, tool)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__withinBudget")]
pub fn within_budget(
    text: String,
    data: String,
    list: Option<String>,
    tool: String,
) -> Result<String, JsError> {
    within_budget_inner(text, data, list, tool).map_err(|e| JsError::new(&e))
}

/// `renderProjects`.
fn render_projects_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_projects(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderProjects")]
pub fn render_projects(data: String) -> Result<String, JsError> {
    render_projects_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderRepositories`.
fn render_repositories_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_repositories(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderRepositories")]
pub fn render_repositories(data: String) -> Result<String, JsError> {
    render_repositories_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderCurrentView`.
fn render_current_view_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_current_view(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderCurrentView")]
pub fn render_current_view(data: String) -> Result<String, JsError> {
    render_current_view_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderItems`.
fn render_items_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_items(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderItems")]
pub fn render_items(data: String) -> Result<String, JsError> {
    render_items_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderItem`.
fn render_item_inner(data: String, request: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let request = crate::js::from_json(&request)?;
    let out = port::render_item(data, request)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderItem")]
pub fn render_item(data: String, request: String) -> Result<String, JsError> {
    render_item_inner(data, request).map_err(|e| JsError::new(&e))
}

/// `renderInbox`.
fn render_inbox_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_inbox(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderInbox")]
pub fn render_inbox(data: String) -> Result<String, JsError> {
    render_inbox_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderMessageHandled`.
fn render_message_handled_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_message_handled(data)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderMessageHandled")]
pub fn render_message_handled(data: String) -> Result<String, JsError> {
    render_message_handled_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderRunEvents`.
fn render_run_events_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_run_events(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderRunEvents")]
pub fn render_run_events(data: String) -> Result<String, JsError> {
    render_run_events_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderRuns`.
fn render_runs_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_runs(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderRuns")]
pub fn render_runs(data: String) -> Result<String, JsError> {
    render_runs_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderRunSummary`.
fn render_run_summary_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_run_summary(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderRunSummary")]
pub fn render_run_summary(data: String) -> Result<String, JsError> {
    render_run_summary_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderMemorySearch`.
fn render_memory_search_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_memory_search(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderMemorySearch")]
pub fn render_memory_search(data: String) -> Result<String, JsError> {
    render_memory_search_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderMemoryEntry`.
fn render_memory_entry_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_memory_entry(data)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderMemoryEntry")]
pub fn render_memory_entry(data: String) -> Result<String, JsError> {
    render_memory_entry_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderMemoryConsolidations`.
fn render_memory_consolidations_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_memory_consolidations(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderMemoryConsolidations")]
pub fn render_memory_consolidations(data: String) -> Result<String, JsError> {
    render_memory_consolidations_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderMemoryConsolidateNow`.
fn render_memory_consolidate_now_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_memory_consolidate_now(data)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderMemoryConsolidateNow")]
pub fn render_memory_consolidate_now(data: String) -> Result<String, JsError> {
    render_memory_consolidate_now_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderMemoryConsolidationRestored`.
fn render_memory_consolidation_restored_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_memory_consolidation_restored(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderMemoryConsolidationRestored")]
pub fn render_memory_consolidation_restored(data: String) -> Result<String, JsError> {
    render_memory_consolidation_restored_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderEngineStatus`.
fn render_engine_status_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_engine_status(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderEngineStatus")]
pub fn render_engine_status(data: String) -> Result<String, JsError> {
    render_engine_status_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderAgents`.
fn render_agents_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_agents(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderAgents")]
pub fn render_agents(data: String) -> Result<String, JsError> {
    render_agents_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderItemTypes`.
fn render_item_types_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_item_types(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderItemTypes")]
pub fn render_item_types(data: String) -> Result<String, JsError> {
    render_item_types_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderRegistry`.
fn render_registry_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_registry(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderRegistry")]
pub fn render_registry(data: String) -> Result<String, JsError> {
    render_registry_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderPipelines`.
fn render_pipelines_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_pipelines(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderPipelines")]
pub fn render_pipelines(data: String) -> Result<String, JsError> {
    render_pipelines_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderPipeline`.
fn render_pipeline_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_pipeline(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderPipeline")]
pub fn render_pipeline(data: String) -> Result<String, JsError> {
    render_pipeline_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderModules`.
fn render_modules_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_modules(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderModules")]
pub fn render_modules(data: String) -> Result<String, JsError> {
    render_modules_inner(data).map_err(|e| JsError::new(&e))
}

/// `approvalWithdrawnNote`.
fn approval_withdrawn_note_inner(withdrawn: bool) -> Result<String, String> {
    let out = port::approval_withdrawn_note(withdrawn)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__approvalWithdrawnNote")]
pub fn approval_withdrawn_note(withdrawn: bool) -> Result<String, JsError> {
    approval_withdrawn_note_inner(withdrawn).map_err(|e| JsError::new(&e))
}

/// `renderMachineSpecific`.
fn render_machine_specific_inner(
    warnings: String,
    subject: Option<String>,
) -> Result<String, String> {
    let warnings = crate::js::from_json(&warnings)?;
    let out = port::render_machine_specific(warnings, subject)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderMachineSpecific")]
pub fn render_machine_specific(
    warnings: String,
    subject: Option<String>,
) -> Result<String, JsError> {
    render_machine_specific_inner(warnings, subject).map_err(|e| JsError::new(&e))
}

/// `renderModuleTests`.
fn render_module_tests_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_module_tests(data)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderModuleTests")]
pub fn render_module_tests(data: String) -> Result<String, JsError> {
    render_module_tests_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderModuleVersions`.
fn render_module_versions_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_module_versions(data)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderModuleVersions")]
pub fn render_module_versions(data: String) -> Result<String, JsError> {
    render_module_versions_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderModuleVersion`.
fn render_module_version_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_module_version(data)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderModuleVersion")]
pub fn render_module_version(data: String) -> Result<String, JsError> {
    render_module_version_inner(data).map_err(|e| JsError::new(&e))
}

/// `kindBindingLine`.
fn kind_binding_line_inner(slot: String) -> Result<String, String> {
    let slot = crate::js::from_json(&slot)?;
    let out = port::kind_binding_line(slot)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__kindBindingLine")]
pub fn kind_binding_line(slot: String) -> Result<String, JsError> {
    kind_binding_line_inner(slot).map_err(|e| JsError::new(&e))
}

/// `renderModuleTestRun`.
fn render_module_test_run_inner(run: String) -> Result<String, String> {
    let run = crate::js::from_json(&run)?;
    let out = port::render_module_test_run(run)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderModuleTestRun")]
pub fn render_module_test_run(run: String) -> Result<String, JsError> {
    render_module_test_run_inner(run).map_err(|e| JsError::new(&e))
}

/// `renderMcpServers`.
fn render_mcp_servers_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_mcp_servers(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderMcpServers")]
pub fn render_mcp_servers(data: String) -> Result<String, JsError> {
    render_mcp_servers_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderMcpServerSaved`.
fn render_mcp_server_saved_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_mcp_server_saved(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderMcpServerSaved")]
pub fn render_mcp_server_saved(data: String) -> Result<String, JsError> {
    render_mcp_server_saved_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderMcpServerSwitched`.
fn render_mcp_server_switched_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_mcp_server_switched(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderMcpServerSwitched")]
pub fn render_mcp_server_switched(data: String) -> Result<String, JsError> {
    render_mcp_server_switched_inner(data).map_err(|e| JsError::new(&e))
}

/// `skillUsageLine`.
fn skill_usage_line_inner(usage: String) -> Result<String, String> {
    let usage = crate::js::from_json(&usage)?;
    let out = port::skill_usage_line(usage)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__skillUsageLine")]
pub fn skill_usage_line(usage: String) -> Result<String, JsError> {
    skill_usage_line_inner(usage).map_err(|e| JsError::new(&e))
}

/// `renderSkills`.
fn render_skills_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_skills(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderSkills")]
pub fn render_skills(data: String) -> Result<String, JsError> {
    render_skills_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderSkillSaved`.
fn render_skill_saved_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_skill_saved(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderSkillSaved")]
pub fn render_skill_saved(data: String) -> Result<String, JsError> {
    render_skill_saved_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderSkillSwitched`.
fn render_skill_switched_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_skill_switched(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderSkillSwitched")]
pub fn render_skill_switched(data: String) -> Result<String, JsError> {
    render_skill_switched_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderSkillVersions`.
fn render_skill_versions_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_skill_versions(data)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderSkillVersions")]
pub fn render_skill_versions(data: String) -> Result<String, JsError> {
    render_skill_versions_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderSkillRestored`.
fn render_skill_restored_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_skill_restored(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderSkillRestored")]
pub fn render_skill_restored(data: String) -> Result<String, JsError> {
    render_skill_restored_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderSkillLocked`.
fn render_skill_locked_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_skill_locked(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderSkillLocked")]
pub fn render_skill_locked(data: String) -> Result<String, JsError> {
    render_skill_locked_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderAgentAttachments`.
fn render_agent_attachments_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_agent_attachments(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderAgentAttachments")]
pub fn render_agent_attachments(data: String) -> Result<String, JsError> {
    render_agent_attachments_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderCliTools`.
fn render_cli_tools_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_cli_tools(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderCliTools")]
pub fn render_cli_tools(data: String) -> Result<String, JsError> {
    render_cli_tools_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderCliToolSaved`.
fn render_cli_tool_saved_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_cli_tool_saved(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderCliToolSaved")]
pub fn render_cli_tool_saved(data: String) -> Result<String, JsError> {
    render_cli_tool_saved_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderAgentCliToolSet`.
fn render_agent_cli_tool_set_inner(data: String, tools: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let tools = crate::js::from_json(&tools)?;
    let out = port::render_agent_cli_tool_set(data, tools)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderAgentCliToolSet")]
pub fn render_agent_cli_tool_set(data: String, tools: String) -> Result<String, JsError> {
    render_agent_cli_tool_set_inner(data, tools).map_err(|e| JsError::new(&e))
}

/// `renderAgentAttachmentSet`.
fn render_agent_attachment_set_inner(
    data: String,
    servers: String,
    skills: String,
) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let servers = crate::js::from_json(&servers)?;
    let skills = crate::js::from_json(&skills)?;
    let out = port::render_agent_attachment_set(data, servers, skills)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderAgentAttachmentSet")]
pub fn render_agent_attachment_set(
    data: String,
    servers: String,
    skills: String,
) -> Result<String, JsError> {
    render_agent_attachment_set_inner(data, servers, skills).map_err(|e| JsError::new(&e))
}

/// `renderSettings`.
fn render_settings_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_settings(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderSettings")]
pub fn render_settings(data: String) -> Result<String, JsError> {
    render_settings_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderGuards`.
fn render_guards_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_guards(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderGuards")]
pub fn render_guards(data: String) -> Result<String, JsError> {
    render_guards_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderSpend`.
fn render_spend_inner(report: String) -> Result<String, String> {
    let report = crate::js::from_json(&report)?;
    let out = port::render_spend(report)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderSpend")]
pub fn render_spend(report: String) -> Result<String, JsError> {
    render_spend_inner(report).map_err(|e| JsError::new(&e))
}

/// `renderWorktrees`.
fn render_worktrees_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_worktrees(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderWorktrees")]
pub fn render_worktrees(data: String) -> Result<String, JsError> {
    render_worktrees_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderRuntimes`.
fn render_runtimes_inner(entries: String) -> Result<String, String> {
    let entries = crate::js::from_json(&entries)?;
    let out = port::render_runtimes(entries)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderRuntimes")]
pub fn render_runtimes(entries: String) -> Result<String, JsError> {
    render_runtimes_inner(entries).map_err(|e| JsError::new(&e))
}

/// `renderRuntimeDescription`.
fn render_runtime_description_inner(runtime: String, data: String) -> Result<String, String> {
    let runtime = crate::js::from_json(&runtime)?;
    let data = crate::js::from_json(&data)?;
    let out = port::render_runtime_description(runtime, data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderRuntimeDescription")]
pub fn render_runtime_description(runtime: String, data: String) -> Result<String, JsError> {
    render_runtime_description_inner(runtime, data).map_err(|e| JsError::new(&e))
}

/// `renderCommentPosted`.
fn render_comment_posted_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_comment_posted(data)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderCommentPosted")]
pub fn render_comment_posted(data: String) -> Result<String, JsError> {
    render_comment_posted_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderCommentPinned`.
fn render_comment_pinned_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_comment_pinned(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderCommentPinned")]
pub fn render_comment_pinned(data: String) -> Result<String, JsError> {
    render_comment_pinned_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderItemUpdated`.
fn render_item_updated_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_item_updated(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderItemUpdated")]
pub fn render_item_updated(data: String) -> Result<String, JsError> {
    render_item_updated_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderMoved`.
fn render_moved_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_moved(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderMoved")]
pub fn render_moved(data: String) -> Result<String, JsError> {
    render_moved_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderMovedToVersion`.
fn render_moved_to_version_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_moved_to_version(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderMovedToVersion")]
pub fn render_moved_to_version(data: String) -> Result<String, JsError> {
    render_moved_to_version_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderDecided`.
fn render_decided_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_decided(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderDecided")]
pub fn render_decided(data: String) -> Result<String, JsError> {
    render_decided_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderHeld`.
fn render_held_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_held(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderHeld")]
pub fn render_held(data: String) -> Result<String, JsError> {
    render_held_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderResumed`.
fn render_resumed_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_resumed(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderResumed")]
pub fn render_resumed(data: String) -> Result<String, JsError> {
    render_resumed_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderArchived`.
fn render_archived_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_archived(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderArchived")]
pub fn render_archived(data: String) -> Result<String, JsError> {
    render_archived_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderRunCancelled`.
fn render_run_cancelled_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_run_cancelled(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderRunCancelled")]
pub fn render_run_cancelled(data: String) -> Result<String, JsError> {
    render_run_cancelled_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderPipelineProblems`.
fn render_pipeline_problems_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_pipeline_problems(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderPipelineProblems")]
pub fn render_pipeline_problems(data: String) -> Result<String, JsError> {
    render_pipeline_problems_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderPipelineSaved`.
fn render_pipeline_saved_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_pipeline_saved(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderPipelineSaved")]
pub fn render_pipeline_saved(data: String) -> Result<String, JsError> {
    render_pipeline_saved_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderSuggested`.
fn render_suggested_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_suggested(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderSuggested")]
pub fn render_suggested(data: String) -> Result<String, JsError> {
    render_suggested_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderPipelineVersions`.
fn render_pipeline_versions_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_pipeline_versions(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderPipelineVersions")]
pub fn render_pipeline_versions(data: String) -> Result<String, JsError> {
    render_pipeline_versions_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderStepItemsMoved`.
fn render_step_items_moved_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_step_items_moved(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderStepItemsMoved")]
pub fn render_step_items_moved(data: String) -> Result<String, JsError> {
    render_step_items_moved_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderSettingsWritten`.
fn render_settings_written_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_settings_written(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderSettingsWritten")]
pub fn render_settings_written(data: String) -> Result<String, JsError> {
    render_settings_written_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderGuardsWritten`.
fn render_guards_written_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_guards_written(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderGuardsWritten")]
pub fn render_guards_written(data: String) -> Result<String, JsError> {
    render_guards_written_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderAgentSaved`.
fn render_agent_saved_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_agent_saved(data)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderAgentSaved")]
pub fn render_agent_saved(data: String) -> Result<String, JsError> {
    render_agent_saved_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderProjectWritten`.
fn render_project_written_inner(data: String, done: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_project_written(data, done)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderProjectWritten")]
pub fn render_project_written(data: String, done: String) -> Result<String, JsError> {
    render_project_written_inner(data, done).map_err(|e| JsError::new(&e))
}

/// `renderRepositoryCreated`.
fn render_repository_created_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_repository_created(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderRepositoryCreated")]
pub fn render_repository_created(data: String) -> Result<String, JsError> {
    render_repository_created_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderWorkspaces`.
fn render_workspaces_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_workspaces(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderWorkspaces")]
pub fn render_workspaces(data: String) -> Result<String, JsError> {
    render_workspaces_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderWorkspaceCreated`.
fn render_workspace_created_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_workspace_created(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderWorkspaceCreated")]
pub fn render_workspace_created(data: String) -> Result<String, JsError> {
    render_workspace_created_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderWorkspaceUpdated`.
fn render_workspace_updated_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_workspace_updated(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderWorkspaceUpdated")]
pub fn render_workspace_updated(data: String) -> Result<String, JsError> {
    render_workspace_updated_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderRepositoryUpdated`.
fn render_repository_updated_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_repository_updated(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderRepositoryUpdated")]
pub fn render_repository_updated(data: String) -> Result<String, JsError> {
    render_repository_updated_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderJiraConnections`.
fn render_jira_connections_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_jira_connections(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderJiraConnections")]
pub fn render_jira_connections(data: String) -> Result<String, JsError> {
    render_jira_connections_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderJiraCheck`.
fn render_jira_check_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_jira_check(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderJiraCheck")]
pub fn render_jira_check(data: String) -> Result<String, JsError> {
    render_jira_check_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderJiraFields`.
fn render_jira_fields_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_jira_fields(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderJiraFields")]
pub fn render_jira_fields(data: String) -> Result<String, JsError> {
    render_jira_fields_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderJiraStatuses`.
fn render_jira_statuses_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_jira_statuses(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderJiraStatuses")]
pub fn render_jira_statuses(data: String) -> Result<String, JsError> {
    render_jira_statuses_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderJiraOutbox`.
fn render_jira_outbox_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_jira_outbox(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderJiraOutbox")]
pub fn render_jira_outbox(data: String) -> Result<String, JsError> {
    render_jira_outbox_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderForgeDetection`.
fn render_forge_detection_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_forge_detection(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderForgeDetection")]
pub fn render_forge_detection(data: String) -> Result<String, JsError> {
    render_forge_detection_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderUpdateConflict`.
fn render_update_conflict_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_update_conflict(data)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderUpdateConflict")]
pub fn render_update_conflict(data: String) -> Result<String, JsError> {
    render_update_conflict_inner(data).map_err(|e| JsError::new(&e))
}

/// `agentJobTrigger`.
fn agent_job_trigger_inner(trigger: String) -> Result<String, String> {
    let trigger = crate::js::from_json(&trigger)?;
    let out = port::agent_job_trigger(trigger)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__agentJobTrigger")]
pub fn agent_job_trigger(trigger: String) -> Result<String, JsError> {
    agent_job_trigger_inner(trigger).map_err(|e| JsError::new(&e))
}

/// `agentJob`.
fn agent_job_inner(job: String) -> Result<String, String> {
    let job = crate::js::from_json(&job)?;
    let out = port::agent_job(job)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__agentJob")]
pub fn agent_job(job: String) -> Result<String, JsError> {
    agent_job_inner(job).map_err(|e| JsError::new(&e))
}

/// `renderJobs`.
fn render_jobs_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_jobs(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderJobs")]
pub fn render_jobs(data: String) -> Result<String, JsError> {
    render_jobs_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderJob`.
fn render_job_inner(data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_job(data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderJob")]
pub fn render_job(data: String) -> Result<String, JsError> {
    render_job_inner(data).map_err(|e| JsError::new(&e))
}

/// `renderJobSaved`.
fn render_job_saved_inner(verb: String, data: String) -> Result<String, String> {
    let data = crate::js::from_json(&data)?;
    let out = port::render_job_saved(verb, data)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderJobSaved")]
pub fn render_job_saved(verb: String, data: String) -> Result<String, JsError> {
    render_job_saved_inner(verb, data).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__rustAnythingWireOut")]
pub fn rust_anything_wire_out() -> u32 {
    WIRE_OUT.with(|b| b.borrow().as_ptr() as usize as u32)
}

/// Reads `len` argument bytes, runs `f`, and keeps its result for `rustAnythingWireOut`.
fn wire_io(
    len: u32,
    f: impl FnOnce(&mut wire::Reader, &mut wire::Writer) -> Result<(), String>,
) -> Result<u32, JsError> {
    let input = WIRE_IN.with(|b| std::mem::take(&mut *b.borrow_mut()));
    let mut w = wire::Writer::default();
    let result = f(
        &mut wire::Reader::new(&input[..(len as usize).min(input.len())]),
        &mut w,
    );
    WIRE_IN.with(|b| *b.borrow_mut() = input);
    match result {
        // A result of another shape than the TS type: JS runs the call through JSON.
        Err(e) if e.starts_with(wire::MISMATCH) => return Ok(u32::MAX),
        other => other.map_err(|e| JsError::new(&e))?,
    }
    let n = w.0.len();
    WIRE_OUT.with(|b| *b.borrow_mut() = w.0);
    Ok(u32::try_from(n).unwrap_or(u32::MAX))
}

static S_IS_VOID_CHANNEL_0: wire::Schema = wire::Schema::Dyn;

/// `isVoidChannel` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__isVoidChannelWire")]
pub fn is_void_channel_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let channel: Value = wire::read_value(r, &S_IS_VOID_CHANNEL_0)?;
        let out = &port::is_void_channel(channel)?;
        w.bool(*out);
        Ok(())
    })
}

static S_INPUT_SCHEMA_FOR_0: wire::Schema = wire::Schema::Dyn;
static S_INPUT_SCHEMA_FOR_OUT: wire::Schema = wire::Schema::Map16(&wire::Schema::Dyn);

/// `inputSchemaFor` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__inputSchemaForWire")]
pub fn input_schema_for_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let schema: Value = wire::read_value(r, &S_INPUT_SCHEMA_FOR_0)?;
        let out = &port::input_schema_for(schema)?;
        wire::write_value(w, out, &S_INPUT_SCHEMA_FOR_OUT)?;
        Ok(())
    })
}

static S_ITEM_ID_ARGUMENTS_OF_0: wire::Schema = wire::Schema::Dyn;

/// `itemIdArgumentsOf` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__itemIdArgumentsOfWire")]
pub fn item_id_arguments_of_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let schema: Value = wire::read_value(r, &S_ITEM_ID_ARGUMENTS_OF_0)?;
        let out = &port::item_id_arguments_of(schema)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            w.string16(x0);
        }
        Ok(())
    })
}

static S_WITH_KEY_ACCEPTING_PROPERTIES_0: wire::Schema = wire::Schema::Dyn;
static S_WITH_KEY_ACCEPTING_PROPERTIES_1: wire::Schema = wire::Schema::Dyn;
static S_WITH_KEY_ACCEPTING_PROPERTIES_OUT: wire::Schema = wire::Schema::Map16(&wire::Schema::Dyn);

/// `withKeyAcceptingProperties` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__withKeyAcceptingPropertiesWire")]
pub fn with_key_accepting_properties_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let schema: Value = wire::read_value(r, &S_WITH_KEY_ACCEPTING_PROPERTIES_0)?;
        let names: Value = wire::read_value(r, &S_WITH_KEY_ACCEPTING_PROPERTIES_1)?;
        let out = &port::with_key_accepting_properties(schema, names)?;
        wire::write_value(w, out, &S_WITH_KEY_ACCEPTING_PROPERTIES_OUT)?;
        Ok(())
    })
}

static S_BOUNDARY_ARGUMENTS_0: wire::Schema = wire::Schema::Dyn;
static S_BOUNDARY_ARGUMENTS_OUT: wire::Schema = wire::Schema::Obj(&[
    ("advertised", wire::Schema::Dyn),
    ("accepts", wire::Schema::Dyn),
    ("translated", wire::Schema::Bool),
]);

/// `boundaryArguments` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__boundaryArgumentsWire")]
pub fn boundary_arguments_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let schema: Value = wire::read_value(r, &S_BOUNDARY_ARGUMENTS_0)?;
        let spelling: String = r.string16()?;
        let out = &port::boundary_arguments(schema, spelling)?;
        wire::write_value(w, out, &S_BOUNDARY_ARGUMENTS_OUT)?;
        Ok(())
    })
}

static S_TO_LEGACY_SHAPE_0: wire::Schema = wire::Schema::Dyn;
static S_TO_LEGACY_SHAPE_OUT: wire::Schema = wire::Schema::Dyn;

/// `toLegacyShape` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__toLegacyShapeWire")]
pub fn to_legacy_shape_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let value: Value = wire::read_value(r, &S_TO_LEGACY_SHAPE_0)?;
        let out = &port::to_legacy_shape(value)?;
        wire::write_value(w, out, &S_TO_LEGACY_SHAPE_OUT)?;
        Ok(())
    })
}

static S_GUIDE_NAMED_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Obj(&[
    ("name", wire::Schema::Str16),
    ("title", wire::Schema::Str16),
    ("description", wire::Schema::Str16),
    ("body", wire::Schema::Str16),
]));

/// `guideNamed` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__guideNamedWire")]
pub fn guide_named_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let name: String = r.string16()?;
        let out = &port::guide_named(name)?;
        match out {
            Some(x0) => {
                w.tag(1);
                wire::write_value(w, x0, S_GUIDE_NAMED_OUT.inner())?;
            }
            None => w.tag(0),
        }
        Ok(())
    })
}

static S_DESCRIBE_AGENT_REMOVAL_0: wire::Schema = wire::Schema::Dyn;

/// `describeAgentRemoval` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__describeAgentRemovalWire")]
pub fn describe_agent_removal_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let impact: Value = wire::read_value(r, &S_DESCRIBE_AGENT_REMOVAL_0)?;
        let out = &port::describe_agent_removal(impact)?;
        w.string16(out);
        Ok(())
    })
}

static S_NARROWING_KEYS_FOR_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Dyn);

/// `narrowingKeysFor` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__narrowingKeysForWire")]
pub fn narrowing_keys_for_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let list: Option<String> = r.opt_js(|r| r.string16())?;
        let out = &port::narrowing_keys_for(list)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            wire::write_value(w, x0, S_NARROWING_KEYS_FOR_OUT.inner())?;
        }
        Ok(())
    })
}

static S_WITH_NARROWING_PROPERTIES_0: wire::Schema = wire::Schema::Dyn;
static S_WITH_NARROWING_PROPERTIES_OUT: wire::Schema = wire::Schema::Map16(&wire::Schema::Dyn);

/// `withNarrowingProperties` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__withNarrowingPropertiesWire")]
pub fn with_narrowing_properties_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let schema: Value = wire::read_value(r, &S_WITH_NARROWING_PROPERTIES_0)?;
        let list: Option<String> = r.opt_js(|r| r.string16())?;
        let out = &port::with_narrowing_properties(schema, list)?;
        wire::write_value(w, out, &S_WITH_NARROWING_PROPERTIES_OUT)?;
        Ok(())
    })
}

static S_SPLIT_ARGUMENTS_0: wire::Schema = wire::Schema::Dyn;
static S_SPLIT_ARGUMENTS_1: wire::Schema = wire::Schema::Dyn;
static S_SPLIT_ARGUMENTS_OUT: wire::Schema = wire::Schema::Dyn;

/// `splitArguments` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__splitArgumentsWire")]
pub fn split_arguments_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let args: Value = wire::read_value(r, &S_SPLIT_ARGUMENTS_0)?;
        let keys: Value = wire::read_value(r, &S_SPLIT_ARGUMENTS_1)?;
        let out = &port::split_arguments(args, keys)?;
        wire::write_value(w, out, &S_SPLIT_ARGUMENTS_OUT)?;
        Ok(())
    })
}

static S_MATCHES_0: wire::Schema = wire::Schema::Dyn;
static S_MATCHES_1: wire::Schema = wire::Schema::Dyn;
static S_MATCHES_OUT: wire::Schema = wire::Schema::Bool;

/// `matches` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__matchesWire")]
pub fn matches_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let element: Value = wire::read_value(r, &S_MATCHES_0)?;
        let condition: Value = wire::read_value(r, &S_MATCHES_1)?;
        let out = &port::matches(element, condition)?;
        wire::write_value(w, out, &S_MATCHES_OUT)?;
        Ok(())
    })
}

static S_NARROW_ANSWER_0: wire::Schema = wire::Schema::Dyn;
static S_NARROW_ANSWER_2: wire::Schema = wire::Schema::Dyn;
static S_NARROW_ANSWER_OUT: wire::Schema = wire::Schema::Obj(&[
    ("text", wire::Schema::Str16),
    ("data", wire::Schema::Map16(&wire::Schema::Dyn)),
]);

/// `narrowAnswer` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__narrowAnswerWire")]
pub fn narrow_answer_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_NARROW_ANSWER_0)?;
        let list: Option<String> = r.opt_js(|r| r.string16())?;
        let narrowing: Value = wire::read_value(r, &S_NARROW_ANSWER_2)?;
        let out = &port::narrow_answer(data, list, narrowing)?;
        wire::write_value(w, out, &S_NARROW_ANSWER_OUT)?;
        Ok(())
    })
}

static S_ANSWER_SIZE_1: wire::Schema = wire::Schema::Dyn;

/// `answerSize` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__answerSizeWire")]
pub fn answer_size_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let text: String = r.string16()?;
        let data: Value = wire::read_value(r, &S_ANSWER_SIZE_1)?;
        let out = &port::answer_size(text, data)?;
        w.f64(*out);
        Ok(())
    })
}

static S_WITHIN_BUDGET_1: wire::Schema = wire::Schema::Dyn;
static S_WITHIN_BUDGET_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Obj(&[
    ("text", wire::Schema::Str16),
    ("data", wire::Schema::Map16(&wire::Schema::Dyn)),
]));

/// `withinBudget` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__withinBudgetWire")]
pub fn within_budget_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let text: String = r.string16()?;
        let data: Value = wire::read_value(r, &S_WITHIN_BUDGET_1)?;
        let list: Option<String> = r.opt_js(|r| r.string16())?;
        let tool: String = r.string16()?;
        let out = &port::within_budget(text, data, list, tool)?;
        match out {
            Some(x0) => {
                w.tag(1);
                wire::write_value(w, x0, S_WITHIN_BUDGET_OUT.inner())?;
            }
            None => w.tag(2),
        }
        Ok(())
    })
}

static S_RENDER_PROJECTS_0: wire::Schema = wire::Schema::Dyn;

/// `renderProjects` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderProjectsWire")]
pub fn render_projects_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_PROJECTS_0)?;
        let out = &port::render_projects(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_REPOSITORIES_0: wire::Schema = wire::Schema::Dyn;

/// `renderRepositories` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderRepositoriesWire")]
pub fn render_repositories_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_REPOSITORIES_0)?;
        let out = &port::render_repositories(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_CURRENT_VIEW_0: wire::Schema = wire::Schema::Dyn;

/// `renderCurrentView` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderCurrentViewWire")]
pub fn render_current_view_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_CURRENT_VIEW_0)?;
        let out = &port::render_current_view(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_ITEMS_0: wire::Schema = wire::Schema::Dyn;

/// `renderItems` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderItemsWire")]
pub fn render_items_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_ITEMS_0)?;
        let out = &port::render_items(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_ITEM_0: wire::Schema = wire::Schema::Dyn;
static S_RENDER_ITEM_1: wire::Schema = wire::Schema::Dyn;

/// `renderItem` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderItemWire")]
pub fn render_item_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_ITEM_0)?;
        let request: Value = wire::read_value(r, &S_RENDER_ITEM_1)?;
        let out = &port::render_item(data, request)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_INBOX_0: wire::Schema = wire::Schema::Dyn;

/// `renderInbox` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderInboxWire")]
pub fn render_inbox_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_INBOX_0)?;
        let out = &port::render_inbox(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_MESSAGE_HANDLED_0: wire::Schema = wire::Schema::Dyn;
static S_RENDER_MESSAGE_HANDLED_OUT: wire::Schema = wire::Schema::Str16;

/// `renderMessageHandled` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderMessageHandledWire")]
pub fn render_message_handled_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_MESSAGE_HANDLED_0)?;
        let out = &port::render_message_handled(data)?;
        wire::write_value(w, out, &S_RENDER_MESSAGE_HANDLED_OUT)?;
        Ok(())
    })
}

static S_RENDER_RUN_EVENTS_0: wire::Schema = wire::Schema::Dyn;

/// `renderRunEvents` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderRunEventsWire")]
pub fn render_run_events_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_RUN_EVENTS_0)?;
        let out = &port::render_run_events(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_RUNS_0: wire::Schema = wire::Schema::Dyn;

/// `renderRuns` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderRunsWire")]
pub fn render_runs_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_RUNS_0)?;
        let out = &port::render_runs(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_RUN_SUMMARY_0: wire::Schema = wire::Schema::Dyn;

/// `renderRunSummary` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderRunSummaryWire")]
pub fn render_run_summary_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_RUN_SUMMARY_0)?;
        let out = &port::render_run_summary(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_MEMORY_SEARCH_0: wire::Schema = wire::Schema::Dyn;

/// `renderMemorySearch` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderMemorySearchWire")]
pub fn render_memory_search_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_MEMORY_SEARCH_0)?;
        let out = &port::render_memory_search(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_MEMORY_ENTRY_0: wire::Schema = wire::Schema::Dyn;
static S_RENDER_MEMORY_ENTRY_OUT: wire::Schema = wire::Schema::Str16;

/// `renderMemoryEntry` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderMemoryEntryWire")]
pub fn render_memory_entry_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_MEMORY_ENTRY_0)?;
        let out = &port::render_memory_entry(data)?;
        wire::write_value(w, out, &S_RENDER_MEMORY_ENTRY_OUT)?;
        Ok(())
    })
}

static S_RENDER_MEMORY_CONSOLIDATIONS_0: wire::Schema = wire::Schema::Dyn;

/// `renderMemoryConsolidations` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderMemoryConsolidationsWire")]
pub fn render_memory_consolidations_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_MEMORY_CONSOLIDATIONS_0)?;
        let out = &port::render_memory_consolidations(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_MEMORY_CONSOLIDATE_NOW_0: wire::Schema = wire::Schema::Dyn;
static S_RENDER_MEMORY_CONSOLIDATE_NOW_OUT: wire::Schema = wire::Schema::Str16;

/// `renderMemoryConsolidateNow` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderMemoryConsolidateNowWire")]
pub fn render_memory_consolidate_now_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_MEMORY_CONSOLIDATE_NOW_0)?;
        let out = &port::render_memory_consolidate_now(data)?;
        wire::write_value(w, out, &S_RENDER_MEMORY_CONSOLIDATE_NOW_OUT)?;
        Ok(())
    })
}

static S_RENDER_MEMORY_CONSOLIDATION_RESTORED_0: wire::Schema = wire::Schema::Dyn;

/// `renderMemoryConsolidationRestored` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderMemoryConsolidationRestoredWire")]
pub fn render_memory_consolidation_restored_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_MEMORY_CONSOLIDATION_RESTORED_0)?;
        let out = &port::render_memory_consolidation_restored(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_ENGINE_STATUS_0: wire::Schema = wire::Schema::Dyn;

/// `renderEngineStatus` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderEngineStatusWire")]
pub fn render_engine_status_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_ENGINE_STATUS_0)?;
        let out = &port::render_engine_status(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_AGENTS_0: wire::Schema = wire::Schema::Dyn;

/// `renderAgents` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderAgentsWire")]
pub fn render_agents_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_AGENTS_0)?;
        let out = &port::render_agents(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_ITEM_TYPES_0: wire::Schema = wire::Schema::Dyn;

/// `renderItemTypes` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderItemTypesWire")]
pub fn render_item_types_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_ITEM_TYPES_0)?;
        let out = &port::render_item_types(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_REGISTRY_0: wire::Schema = wire::Schema::Dyn;

/// `renderRegistry` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderRegistryWire")]
pub fn render_registry_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_REGISTRY_0)?;
        let out = &port::render_registry(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_PIPELINES_0: wire::Schema = wire::Schema::Dyn;

/// `renderPipelines` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderPipelinesWire")]
pub fn render_pipelines_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_PIPELINES_0)?;
        let out = &port::render_pipelines(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_PIPELINE_0: wire::Schema = wire::Schema::Dyn;

/// `renderPipeline` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderPipelineWire")]
pub fn render_pipeline_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_PIPELINE_0)?;
        let out = &port::render_pipeline(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_MODULES_0: wire::Schema = wire::Schema::Dyn;

/// `renderModules` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderModulesWire")]
pub fn render_modules_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_MODULES_0)?;
        let out = &port::render_modules(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_MACHINE_SPECIFIC_0: wire::Schema = wire::Schema::Dyn;

/// `renderMachineSpecific` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderMachineSpecificWire")]
pub fn render_machine_specific_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let warnings: Value = wire::read_value(r, &S_RENDER_MACHINE_SPECIFIC_0)?;
        let subject: Option<String> = r.opt_js(|r| r.string16())?;
        let out = &port::render_machine_specific(warnings, subject)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_MODULE_TESTS_0: wire::Schema = wire::Schema::Dyn;
static S_RENDER_MODULE_TESTS_OUT: wire::Schema = wire::Schema::Str16;

/// `renderModuleTests` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderModuleTestsWire")]
pub fn render_module_tests_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_MODULE_TESTS_0)?;
        let out = &port::render_module_tests(data)?;
        wire::write_value(w, out, &S_RENDER_MODULE_TESTS_OUT)?;
        Ok(())
    })
}

static S_RENDER_MODULE_VERSIONS_0: wire::Schema = wire::Schema::Dyn;
static S_RENDER_MODULE_VERSIONS_OUT: wire::Schema = wire::Schema::Str16;

/// `renderModuleVersions` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderModuleVersionsWire")]
pub fn render_module_versions_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_MODULE_VERSIONS_0)?;
        let out = &port::render_module_versions(data)?;
        wire::write_value(w, out, &S_RENDER_MODULE_VERSIONS_OUT)?;
        Ok(())
    })
}

static S_RENDER_MODULE_VERSION_0: wire::Schema = wire::Schema::Dyn;
static S_RENDER_MODULE_VERSION_OUT: wire::Schema = wire::Schema::Str16;

/// `renderModuleVersion` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderModuleVersionWire")]
pub fn render_module_version_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_MODULE_VERSION_0)?;
        let out = &port::render_module_version(data)?;
        wire::write_value(w, out, &S_RENDER_MODULE_VERSION_OUT)?;
        Ok(())
    })
}

static S_KIND_BINDING_LINE_0: wire::Schema = wire::Schema::Dyn;
static S_KIND_BINDING_LINE_OUT: wire::Schema = wire::Schema::Str16;

/// `kindBindingLine` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__kindBindingLineWire")]
pub fn kind_binding_line_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let slot: Value = wire::read_value(r, &S_KIND_BINDING_LINE_0)?;
        let out = &port::kind_binding_line(slot)?;
        wire::write_value(w, out, &S_KIND_BINDING_LINE_OUT)?;
        Ok(())
    })
}

static S_RENDER_MODULE_TEST_RUN_0: wire::Schema = wire::Schema::Dyn;

/// `renderModuleTestRun` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderModuleTestRunWire")]
pub fn render_module_test_run_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let run: Value = wire::read_value(r, &S_RENDER_MODULE_TEST_RUN_0)?;
        let out = &port::render_module_test_run(run)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_MCP_SERVERS_0: wire::Schema = wire::Schema::Dyn;

/// `renderMcpServers` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderMcpServersWire")]
pub fn render_mcp_servers_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_MCP_SERVERS_0)?;
        let out = &port::render_mcp_servers(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_MCP_SERVER_SAVED_0: wire::Schema = wire::Schema::Dyn;

/// `renderMcpServerSaved` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderMcpServerSavedWire")]
pub fn render_mcp_server_saved_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_MCP_SERVER_SAVED_0)?;
        let out = &port::render_mcp_server_saved(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_MCP_SERVER_SWITCHED_0: wire::Schema = wire::Schema::Dyn;

/// `renderMcpServerSwitched` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderMcpServerSwitchedWire")]
pub fn render_mcp_server_switched_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_MCP_SERVER_SWITCHED_0)?;
        let out = &port::render_mcp_server_switched(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_SKILL_USAGE_LINE_0: wire::Schema = wire::Schema::Dyn;

/// `skillUsageLine` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__skillUsageLineWire")]
pub fn skill_usage_line_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let usage: Value = wire::read_value(r, &S_SKILL_USAGE_LINE_0)?;
        let out = &port::skill_usage_line(usage)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_SKILLS_0: wire::Schema = wire::Schema::Dyn;

/// `renderSkills` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderSkillsWire")]
pub fn render_skills_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_SKILLS_0)?;
        let out = &port::render_skills(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_SKILL_SAVED_0: wire::Schema = wire::Schema::Dyn;

/// `renderSkillSaved` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderSkillSavedWire")]
pub fn render_skill_saved_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_SKILL_SAVED_0)?;
        let out = &port::render_skill_saved(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_SKILL_SWITCHED_0: wire::Schema = wire::Schema::Dyn;

/// `renderSkillSwitched` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderSkillSwitchedWire")]
pub fn render_skill_switched_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_SKILL_SWITCHED_0)?;
        let out = &port::render_skill_switched(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_SKILL_VERSIONS_0: wire::Schema = wire::Schema::Dyn;
static S_RENDER_SKILL_VERSIONS_OUT: wire::Schema = wire::Schema::Str16;

/// `renderSkillVersions` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderSkillVersionsWire")]
pub fn render_skill_versions_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_SKILL_VERSIONS_0)?;
        let out = &port::render_skill_versions(data)?;
        wire::write_value(w, out, &S_RENDER_SKILL_VERSIONS_OUT)?;
        Ok(())
    })
}

static S_RENDER_SKILL_RESTORED_0: wire::Schema = wire::Schema::Dyn;

/// `renderSkillRestored` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderSkillRestoredWire")]
pub fn render_skill_restored_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_SKILL_RESTORED_0)?;
        let out = &port::render_skill_restored(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_SKILL_LOCKED_0: wire::Schema = wire::Schema::Dyn;

/// `renderSkillLocked` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderSkillLockedWire")]
pub fn render_skill_locked_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_SKILL_LOCKED_0)?;
        let out = &port::render_skill_locked(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_AGENT_ATTACHMENTS_0: wire::Schema = wire::Schema::Dyn;

/// `renderAgentAttachments` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderAgentAttachmentsWire")]
pub fn render_agent_attachments_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_AGENT_ATTACHMENTS_0)?;
        let out = &port::render_agent_attachments(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_CLI_TOOLS_0: wire::Schema = wire::Schema::Dyn;

/// `renderCliTools` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderCliToolsWire")]
pub fn render_cli_tools_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_CLI_TOOLS_0)?;
        let out = &port::render_cli_tools(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_CLI_TOOL_SAVED_0: wire::Schema = wire::Schema::Dyn;

/// `renderCliToolSaved` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderCliToolSavedWire")]
pub fn render_cli_tool_saved_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_CLI_TOOL_SAVED_0)?;
        let out = &port::render_cli_tool_saved(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_AGENT_CLI_TOOL_SET_0: wire::Schema = wire::Schema::Dyn;
static S_RENDER_AGENT_CLI_TOOL_SET_1: wire::Schema = wire::Schema::Dyn;

/// `renderAgentCliToolSet` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderAgentCliToolSetWire")]
pub fn render_agent_cli_tool_set_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_AGENT_CLI_TOOL_SET_0)?;
        let tools: Value = wire::read_value(r, &S_RENDER_AGENT_CLI_TOOL_SET_1)?;
        let out = &port::render_agent_cli_tool_set(data, tools)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_AGENT_ATTACHMENT_SET_0: wire::Schema = wire::Schema::Dyn;
static S_RENDER_AGENT_ATTACHMENT_SET_1: wire::Schema = wire::Schema::Dyn;
static S_RENDER_AGENT_ATTACHMENT_SET_2: wire::Schema = wire::Schema::Dyn;

/// `renderAgentAttachmentSet` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderAgentAttachmentSetWire")]
pub fn render_agent_attachment_set_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_AGENT_ATTACHMENT_SET_0)?;
        let servers: Value = wire::read_value(r, &S_RENDER_AGENT_ATTACHMENT_SET_1)?;
        let skills: Value = wire::read_value(r, &S_RENDER_AGENT_ATTACHMENT_SET_2)?;
        let out = &port::render_agent_attachment_set(data, servers, skills)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_SETTINGS_0: wire::Schema = wire::Schema::Dyn;

/// `renderSettings` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderSettingsWire")]
pub fn render_settings_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_SETTINGS_0)?;
        let out = &port::render_settings(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_GUARDS_0: wire::Schema = wire::Schema::Dyn;

/// `renderGuards` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderGuardsWire")]
pub fn render_guards_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_GUARDS_0)?;
        let out = &port::render_guards(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_SPEND_0: wire::Schema = wire::Schema::Dyn;

/// `renderSpend` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderSpendWire")]
pub fn render_spend_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let report: Value = wire::read_value(r, &S_RENDER_SPEND_0)?;
        let out = &port::render_spend(report)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_WORKTREES_0: wire::Schema = wire::Schema::Dyn;

/// `renderWorktrees` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderWorktreesWire")]
pub fn render_worktrees_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_WORKTREES_0)?;
        let out = &port::render_worktrees(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_RUNTIMES_0: wire::Schema = wire::Schema::Dyn;

/// `renderRuntimes` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderRuntimesWire")]
pub fn render_runtimes_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let entries: Value = wire::read_value(r, &S_RENDER_RUNTIMES_0)?;
        let out = &port::render_runtimes(entries)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_RUNTIME_DESCRIPTION_0: wire::Schema = wire::Schema::Dyn;
static S_RENDER_RUNTIME_DESCRIPTION_1: wire::Schema = wire::Schema::Dyn;

/// `renderRuntimeDescription` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderRuntimeDescriptionWire")]
pub fn render_runtime_description_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let runtime: Value = wire::read_value(r, &S_RENDER_RUNTIME_DESCRIPTION_0)?;
        let data: Value = wire::read_value(r, &S_RENDER_RUNTIME_DESCRIPTION_1)?;
        let out = &port::render_runtime_description(runtime, data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_COMMENT_POSTED_0: wire::Schema = wire::Schema::Dyn;
static S_RENDER_COMMENT_POSTED_OUT: wire::Schema = wire::Schema::Str16;

/// `renderCommentPosted` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderCommentPostedWire")]
pub fn render_comment_posted_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_COMMENT_POSTED_0)?;
        let out = &port::render_comment_posted(data)?;
        wire::write_value(w, out, &S_RENDER_COMMENT_POSTED_OUT)?;
        Ok(())
    })
}

static S_RENDER_COMMENT_PINNED_0: wire::Schema = wire::Schema::Dyn;

/// `renderCommentPinned` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderCommentPinnedWire")]
pub fn render_comment_pinned_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_COMMENT_PINNED_0)?;
        let out = &port::render_comment_pinned(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_ITEM_UPDATED_0: wire::Schema = wire::Schema::Dyn;

/// `renderItemUpdated` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderItemUpdatedWire")]
pub fn render_item_updated_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_ITEM_UPDATED_0)?;
        let out = &port::render_item_updated(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_MOVED_0: wire::Schema = wire::Schema::Dyn;

/// `renderMoved` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderMovedWire")]
pub fn render_moved_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_MOVED_0)?;
        let out = &port::render_moved(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_MOVED_TO_VERSION_0: wire::Schema = wire::Schema::Dyn;

/// `renderMovedToVersion` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderMovedToVersionWire")]
pub fn render_moved_to_version_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_MOVED_TO_VERSION_0)?;
        let out = &port::render_moved_to_version(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_DECIDED_0: wire::Schema = wire::Schema::Dyn;

/// `renderDecided` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderDecidedWire")]
pub fn render_decided_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_DECIDED_0)?;
        let out = &port::render_decided(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_HELD_0: wire::Schema = wire::Schema::Dyn;

/// `renderHeld` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderHeldWire")]
pub fn render_held_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_HELD_0)?;
        let out = &port::render_held(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_RESUMED_0: wire::Schema = wire::Schema::Dyn;

/// `renderResumed` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderResumedWire")]
pub fn render_resumed_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_RESUMED_0)?;
        let out = &port::render_resumed(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_ARCHIVED_0: wire::Schema = wire::Schema::Dyn;

/// `renderArchived` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderArchivedWire")]
pub fn render_archived_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_ARCHIVED_0)?;
        let out = &port::render_archived(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_RUN_CANCELLED_0: wire::Schema = wire::Schema::Dyn;

/// `renderRunCancelled` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderRunCancelledWire")]
pub fn render_run_cancelled_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_RUN_CANCELLED_0)?;
        let out = &port::render_run_cancelled(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_PIPELINE_PROBLEMS_0: wire::Schema = wire::Schema::Dyn;

/// `renderPipelineProblems` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderPipelineProblemsWire")]
pub fn render_pipeline_problems_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_PIPELINE_PROBLEMS_0)?;
        let out = &port::render_pipeline_problems(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_PIPELINE_SAVED_0: wire::Schema = wire::Schema::Dyn;

/// `renderPipelineSaved` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderPipelineSavedWire")]
pub fn render_pipeline_saved_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_PIPELINE_SAVED_0)?;
        let out = &port::render_pipeline_saved(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_SUGGESTED_0: wire::Schema = wire::Schema::Dyn;

/// `renderSuggested` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderSuggestedWire")]
pub fn render_suggested_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_SUGGESTED_0)?;
        let out = &port::render_suggested(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_PIPELINE_VERSIONS_0: wire::Schema = wire::Schema::Dyn;

/// `renderPipelineVersions` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderPipelineVersionsWire")]
pub fn render_pipeline_versions_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_PIPELINE_VERSIONS_0)?;
        let out = &port::render_pipeline_versions(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_STEP_ITEMS_MOVED_0: wire::Schema = wire::Schema::Dyn;

/// `renderStepItemsMoved` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderStepItemsMovedWire")]
pub fn render_step_items_moved_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_STEP_ITEMS_MOVED_0)?;
        let out = &port::render_step_items_moved(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_SETTINGS_WRITTEN_0: wire::Schema = wire::Schema::Dyn;

/// `renderSettingsWritten` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderSettingsWrittenWire")]
pub fn render_settings_written_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_SETTINGS_WRITTEN_0)?;
        let out = &port::render_settings_written(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_GUARDS_WRITTEN_0: wire::Schema = wire::Schema::Dyn;

/// `renderGuardsWritten` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderGuardsWrittenWire")]
pub fn render_guards_written_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_GUARDS_WRITTEN_0)?;
        let out = &port::render_guards_written(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_AGENT_SAVED_0: wire::Schema = wire::Schema::Dyn;
static S_RENDER_AGENT_SAVED_OUT: wire::Schema = wire::Schema::Str16;

/// `renderAgentSaved` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderAgentSavedWire")]
pub fn render_agent_saved_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_AGENT_SAVED_0)?;
        let out = &port::render_agent_saved(data)?;
        wire::write_value(w, out, &S_RENDER_AGENT_SAVED_OUT)?;
        Ok(())
    })
}

static S_RENDER_PROJECT_WRITTEN_0: wire::Schema = wire::Schema::Dyn;

/// `renderProjectWritten` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderProjectWrittenWire")]
pub fn render_project_written_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_PROJECT_WRITTEN_0)?;
        let done: String = r.string16()?;
        let out = &port::render_project_written(data, done)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_REPOSITORY_CREATED_0: wire::Schema = wire::Schema::Dyn;

/// `renderRepositoryCreated` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderRepositoryCreatedWire")]
pub fn render_repository_created_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_REPOSITORY_CREATED_0)?;
        let out = &port::render_repository_created(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_WORKSPACES_0: wire::Schema = wire::Schema::Dyn;

/// `renderWorkspaces` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderWorkspacesWire")]
pub fn render_workspaces_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_WORKSPACES_0)?;
        let out = &port::render_workspaces(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_WORKSPACE_CREATED_0: wire::Schema = wire::Schema::Dyn;

/// `renderWorkspaceCreated` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderWorkspaceCreatedWire")]
pub fn render_workspace_created_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_WORKSPACE_CREATED_0)?;
        let out = &port::render_workspace_created(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_WORKSPACE_UPDATED_0: wire::Schema = wire::Schema::Dyn;

/// `renderWorkspaceUpdated` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderWorkspaceUpdatedWire")]
pub fn render_workspace_updated_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_WORKSPACE_UPDATED_0)?;
        let out = &port::render_workspace_updated(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_REPOSITORY_UPDATED_0: wire::Schema = wire::Schema::Dyn;

/// `renderRepositoryUpdated` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderRepositoryUpdatedWire")]
pub fn render_repository_updated_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_REPOSITORY_UPDATED_0)?;
        let out = &port::render_repository_updated(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_JIRA_CONNECTIONS_0: wire::Schema = wire::Schema::Dyn;

/// `renderJiraConnections` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderJiraConnectionsWire")]
pub fn render_jira_connections_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_JIRA_CONNECTIONS_0)?;
        let out = &port::render_jira_connections(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_JIRA_CHECK_0: wire::Schema = wire::Schema::Dyn;

/// `renderJiraCheck` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderJiraCheckWire")]
pub fn render_jira_check_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_JIRA_CHECK_0)?;
        let out = &port::render_jira_check(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_JIRA_FIELDS_0: wire::Schema = wire::Schema::Dyn;

/// `renderJiraFields` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderJiraFieldsWire")]
pub fn render_jira_fields_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_JIRA_FIELDS_0)?;
        let out = &port::render_jira_fields(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_JIRA_STATUSES_0: wire::Schema = wire::Schema::Dyn;

/// `renderJiraStatuses` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderJiraStatusesWire")]
pub fn render_jira_statuses_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_JIRA_STATUSES_0)?;
        let out = &port::render_jira_statuses(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_JIRA_OUTBOX_0: wire::Schema = wire::Schema::Dyn;

/// `renderJiraOutbox` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderJiraOutboxWire")]
pub fn render_jira_outbox_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_JIRA_OUTBOX_0)?;
        let out = &port::render_jira_outbox(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_FORGE_DETECTION_0: wire::Schema = wire::Schema::Dyn;

/// `renderForgeDetection` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderForgeDetectionWire")]
pub fn render_forge_detection_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_FORGE_DETECTION_0)?;
        let out = &port::render_forge_detection(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_UPDATE_CONFLICT_0: wire::Schema = wire::Schema::Dyn;
static S_RENDER_UPDATE_CONFLICT_OUT: wire::Schema = wire::Schema::Str16;

/// `renderUpdateConflict` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderUpdateConflictWire")]
pub fn render_update_conflict_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_UPDATE_CONFLICT_0)?;
        let out = &port::render_update_conflict(data)?;
        wire::write_value(w, out, &S_RENDER_UPDATE_CONFLICT_OUT)?;
        Ok(())
    })
}

static S_AGENT_JOB_TRIGGER_0: wire::Schema = wire::Schema::Dyn;
static S_AGENT_JOB_TRIGGER_OUT: wire::Schema = wire::Schema::Dyn;

/// `agentJobTrigger` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__agentJobTriggerWire")]
pub fn agent_job_trigger_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let trigger: Value = wire::read_value(r, &S_AGENT_JOB_TRIGGER_0)?;
        let out = &port::agent_job_trigger(trigger)?;
        wire::write_value(w, out, &S_AGENT_JOB_TRIGGER_OUT)?;
        Ok(())
    })
}

static S_AGENT_JOB_0: wire::Schema = wire::Schema::Dyn;
static S_AGENT_JOB_OUT: wire::Schema = wire::Schema::Dyn;

/// `agentJob` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__agentJobWire")]
pub fn agent_job_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let job: Value = wire::read_value(r, &S_AGENT_JOB_0)?;
        let out = &port::agent_job(job)?;
        wire::write_value(w, out, &S_AGENT_JOB_OUT)?;
        Ok(())
    })
}

static S_RENDER_JOBS_0: wire::Schema = wire::Schema::Dyn;

/// `renderJobs` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderJobsWire")]
pub fn render_jobs_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_JOBS_0)?;
        let out = &port::render_jobs(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_JOB_0: wire::Schema = wire::Schema::Dyn;

/// `renderJob` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderJobWire")]
pub fn render_job_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let data: Value = wire::read_value(r, &S_RENDER_JOB_0)?;
        let out = &port::render_job(data)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_JOB_SAVED_1: wire::Schema = wire::Schema::Dyn;

/// `renderJobSaved` over the binary wire.
#[wasm_bindgen(js_name = "desktop_mcphost_rs__renderJobSavedWire")]
pub fn render_job_saved_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let verb: String = r.string16()?;
        let data: Value = wire::read_value(r, &S_RENDER_JOB_SAVED_1)?;
        let out = &port::render_job_saved(verb, data)?;
        w.string16(out);
        Ok(())
    })
}
