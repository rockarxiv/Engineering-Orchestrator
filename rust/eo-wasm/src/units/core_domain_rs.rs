//! `packages/core/src/domain.ts`: the bindings of rust/core-domain-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../core-domain-rs/src/port.rs"]
pub mod port;
#[path = "core_domain_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `agentSandboxed`.
fn agent_sandboxed_inner(agent: String) -> Result<bool, String> {
    let agent = crate::js::from_json(&agent)?;
    let out = port::agent_sandboxed(agent)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_domain_rs__agentSandboxed")]
pub fn agent_sandboxed(agent: String) -> Result<bool, JsError> {
    agent_sandboxed_inner(agent).map_err(|e| JsError::new(&e))
}

/// `isDispatchable`.
fn is_dispatchable_inner(agent: String) -> Result<String, String> {
    let agent = crate::js::from_json(&agent)?;
    let out = port::is_dispatchable(agent)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_domain_rs__isDispatchable")]
pub fn is_dispatchable(agent: String) -> Result<String, JsError> {
    is_dispatchable_inner(agent).map_err(|e| JsError::new(&e))
}

/// `isSystemAgent`.
fn is_system_agent_inner(agent: String) -> Result<bool, String> {
    let agent = crate::js::from_json(&agent)?;
    let out = port::is_system_agent(agent)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_domain_rs__isSystemAgent")]
pub fn is_system_agent(agent: String) -> Result<bool, JsError> {
    is_system_agent_inner(agent).map_err(|e| JsError::new(&e))
}

/// `isBoundAgent`.
fn is_bound_agent_inner(agent: String) -> Result<bool, String> {
    let agent = crate::js::from_json(&agent)?;
    let out = port::is_bound_agent(agent)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_domain_rs__isBoundAgent")]
pub fn is_bound_agent(agent: String) -> Result<bool, JsError> {
    is_bound_agent_inner(agent).map_err(|e| JsError::new(&e))
}

/// `isPreviewAgent`.
fn is_preview_agent_inner(agent: String) -> Result<bool, String> {
    let agent = crate::js::from_json(&agent)?;
    let out = port::is_preview_agent(agent)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_domain_rs__isPreviewAgent")]
pub fn is_preview_agent(agent: String) -> Result<bool, JsError> {
    is_preview_agent_inner(agent).map_err(|e| JsError::new(&e))
}

/// `servesProject`.
fn serves_project_inner(agent: String, item: String) -> Result<bool, String> {
    let agent = crate::js::from_json(&agent)?;
    let item = crate::js::from_json(&item)?;
    let out = port::serves_project(agent, item)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_domain_rs__servesProject")]
pub fn serves_project(agent: String, item: String) -> Result<bool, JsError> {
    serves_project_inner(agent, item).map_err(|e| JsError::new(&e))
}

/// `staffsItem`.
fn staffs_item_inner(agent: String, item: String) -> Result<bool, String> {
    let agent = crate::js::from_json(&agent)?;
    let item = crate::js::from_json(&item)?;
    let out = port::staffs_item(agent, item)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_domain_rs__staffsItem")]
pub fn staffs_item(agent: String, item: String) -> Result<bool, JsError> {
    staffs_item_inner(agent, item).map_err(|e| JsError::new(&e))
}

/// `projectHasOwnAgent`.
fn project_has_own_agent_inner(agents: String, role: String, item: String) -> Result<bool, String> {
    let agents = crate::js::from_json(&agents)?;
    let role = crate::js::from_json(&role)?;
    let item = crate::js::from_json(&item)?;
    let out = port::project_has_own_agent(agents, role, item)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_domain_rs__projectHasOwnAgent")]
pub fn project_has_own_agent(agents: String, role: String, item: String) -> Result<bool, JsError> {
    project_has_own_agent_inner(agents, role, item).map_err(|e| JsError::new(&e))
}

/// `staffingAgents`.
fn staffing_agents_inner(agents: String, role: String, item: String) -> Result<String, String> {
    let agents = crate::js::from_json(&agents)?;
    let role = crate::js::from_json(&role)?;
    let item = crate::js::from_json(&item)?;
    let out = port::staffing_agents(agents, role, item)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_domain_rs__staffingAgents")]
pub fn staffing_agents(agents: String, role: String, item: String) -> Result<String, JsError> {
    staffing_agents_inner(agents, role, item).map_err(|e| JsError::new(&e))
}

/// `stepAgentOf`.
fn step_agent_of_inner(agents: String, step: String) -> Result<String, String> {
    let agents = crate::js::from_json(&agents)?;
    let step = crate::js::from_json(&step)?;
    let out = port::step_agent_of(agents, step)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_domain_rs__stepAgentOf")]
pub fn step_agent_of(agents: String, step: String) -> Result<String, JsError> {
    step_agent_of_inner(agents, step).map_err(|e| JsError::new(&e))
}

/// `stepAgentKind`.
fn step_agent_kind_inner(agents: String, step: String) -> Result<String, String> {
    let agents = crate::js::from_json(&agents)?;
    let step = crate::js::from_json(&step)?;
    let out = port::step_agent_kind(agents, step)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_domain_rs__stepAgentKind")]
pub fn step_agent_kind(agents: String, step: String) -> Result<String, JsError> {
    step_agent_kind_inner(agents, step).map_err(|e| JsError::new(&e))
}

/// `stepAgentRefusal`.
fn step_agent_refusal_inner(agent: String, item: String) -> Result<Option<String>, String> {
    let agent = crate::js::from_json(&agent)?;
    let item = crate::js::from_json(&item)?;
    let out = port::step_agent_refusal(agent, item)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_domain_rs__stepAgentRefusal")]
pub fn step_agent_refusal(agent: String, item: String) -> Result<Option<String>, JsError> {
    step_agent_refusal_inner(agent, item).map_err(|e| JsError::new(&e))
}

/// `stepAgentProblem`.
fn step_agent_problem_inner(
    agents: String,
    step: String,
    pipeline_project_id: String,
) -> Result<Option<String>, String> {
    let agents = crate::js::from_json(&agents)?;
    let step = crate::js::from_json(&step)?;
    let pipeline_project_id = crate::js::from_json(&pipeline_project_id)?;
    let out = port::step_agent_problem(agents, step, pipeline_project_id)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_domain_rs__stepAgentProblem")]
pub fn step_agent_problem(
    agents: String,
    step: String,
    pipeline_project_id: String,
) -> Result<Option<String>, JsError> {
    step_agent_problem_inner(agents, step, pipeline_project_id).map_err(|e| JsError::new(&e))
}

/// `summarizeInstructions`.
fn summarize_instructions_inner(instructions: String) -> Result<String, String> {
    let out = port::summarize_instructions(instructions)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_domain_rs__summarizeInstructions")]
pub fn summarize_instructions(instructions: String) -> Result<String, JsError> {
    summarize_instructions_inner(instructions).map_err(|e| JsError::new(&e))
}

/// `isThreadPerConversationAction`.
fn is_thread_per_conversation_action_inner(action: String) -> Result<bool, String> {
    let action = crate::js::from_json(&action)?;
    let out = port::is_thread_per_conversation_action(action)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_domain_rs__isThreadPerConversationAction")]
pub fn is_thread_per_conversation_action(action: String) -> Result<bool, JsError> {
    is_thread_per_conversation_action_inner(action).map_err(|e| JsError::new(&e))
}

/// `resultsFromRoutes`.
fn results_from_routes_inner(step: String, routes: String) -> Result<String, String> {
    let step = crate::js::from_json(&step)?;
    let routes = crate::js::from_json(&routes)?;
    let out = port::results_from_routes(step, routes)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_domain_rs__resultsFromRoutes")]
pub fn results_from_routes(step: String, routes: String) -> Result<String, JsError> {
    results_from_routes_inner(step, routes).map_err(|e| JsError::new(&e))
}

/// `acceptanceCriteriaOf`.
fn acceptance_criteria_of_inner(item: String, shape: String) -> Result<String, String> {
    let item = crate::js::from_json(&item)?;
    let shape = crate::js::from_json(&shape)?;
    let out = port::acceptance_criteria_of(item, shape)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_domain_rs__acceptanceCriteriaOf")]
pub fn acceptance_criteria_of(item: String, shape: String) -> Result<String, JsError> {
    acceptance_criteria_of_inner(item, shape).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "core_domain_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "core_domain_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "core_domain_rs__rustAnythingWireOut")]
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

static S_AGENT_SANDBOXED_0: wire::Schema = wire::Schema::Dyn;

/// `agentSandboxed` over the binary wire.
#[wasm_bindgen(js_name = "core_domain_rs__agentSandboxedWire")]
pub fn agent_sandboxed_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let agent: Value = wire::read_value(r, &S_AGENT_SANDBOXED_0)?;
        let out = &port::agent_sandboxed(agent)?;
        w.bool(*out);
        Ok(())
    })
}

static S_IS_DISPATCHABLE_0: wire::Schema = wire::Schema::Dyn;
static S_IS_DISPATCHABLE_OUT: wire::Schema = wire::Schema::Bool;

/// `isDispatchable` over the binary wire.
#[wasm_bindgen(js_name = "core_domain_rs__isDispatchableWire")]
pub fn is_dispatchable_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let agent: Value = wire::read_value(r, &S_IS_DISPATCHABLE_0)?;
        let out = &port::is_dispatchable(agent)?;
        wire::write_value(w, out, &S_IS_DISPATCHABLE_OUT)?;
        Ok(())
    })
}

static S_IS_SYSTEM_AGENT_0: wire::Schema = wire::Schema::Dyn;

/// `isSystemAgent` over the binary wire.
#[wasm_bindgen(js_name = "core_domain_rs__isSystemAgentWire")]
pub fn is_system_agent_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let agent: Value = wire::read_value(r, &S_IS_SYSTEM_AGENT_0)?;
        let out = &port::is_system_agent(agent)?;
        w.bool(*out);
        Ok(())
    })
}

static S_IS_BOUND_AGENT_0: wire::Schema = wire::Schema::Dyn;

/// `isBoundAgent` over the binary wire.
#[wasm_bindgen(js_name = "core_domain_rs__isBoundAgentWire")]
pub fn is_bound_agent_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let agent: Value = wire::read_value(r, &S_IS_BOUND_AGENT_0)?;
        let out = &port::is_bound_agent(agent)?;
        w.bool(*out);
        Ok(())
    })
}

static S_IS_PREVIEW_AGENT_0: wire::Schema = wire::Schema::Dyn;

/// `isPreviewAgent` over the binary wire.
#[wasm_bindgen(js_name = "core_domain_rs__isPreviewAgentWire")]
pub fn is_preview_agent_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let agent: Value = wire::read_value(r, &S_IS_PREVIEW_AGENT_0)?;
        let out = &port::is_preview_agent(agent)?;
        w.bool(*out);
        Ok(())
    })
}

static S_SERVES_PROJECT_0: wire::Schema = wire::Schema::Dyn;
static S_SERVES_PROJECT_1: wire::Schema = wire::Schema::Dyn;

/// `servesProject` over the binary wire.
#[wasm_bindgen(js_name = "core_domain_rs__servesProjectWire")]
pub fn serves_project_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let agent: Value = wire::read_value(r, &S_SERVES_PROJECT_0)?;
        let item: Value = wire::read_value(r, &S_SERVES_PROJECT_1)?;
        let out = &port::serves_project(agent, item)?;
        w.bool(*out);
        Ok(())
    })
}

static S_STAFFS_ITEM_0: wire::Schema = wire::Schema::Dyn;
static S_STAFFS_ITEM_1: wire::Schema = wire::Schema::Dyn;

/// `staffsItem` over the binary wire.
#[wasm_bindgen(js_name = "core_domain_rs__staffsItemWire")]
pub fn staffs_item_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let agent: Value = wire::read_value(r, &S_STAFFS_ITEM_0)?;
        let item: Value = wire::read_value(r, &S_STAFFS_ITEM_1)?;
        let out = &port::staffs_item(agent, item)?;
        w.bool(*out);
        Ok(())
    })
}

static S_PROJECT_HAS_OWN_AGENT_0: wire::Schema = wire::Schema::Dyn;
static S_PROJECT_HAS_OWN_AGENT_1: wire::Schema = wire::Schema::Dyn;
static S_PROJECT_HAS_OWN_AGENT_2: wire::Schema = wire::Schema::Dyn;

/// `projectHasOwnAgent` over the binary wire.
#[wasm_bindgen(js_name = "core_domain_rs__projectHasOwnAgentWire")]
pub fn project_has_own_agent_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let agents: Value = wire::read_value(r, &S_PROJECT_HAS_OWN_AGENT_0)?;
        let role: Value = wire::read_value(r, &S_PROJECT_HAS_OWN_AGENT_1)?;
        let item: Value = wire::read_value(r, &S_PROJECT_HAS_OWN_AGENT_2)?;
        let out = &port::project_has_own_agent(agents, role, item)?;
        w.bool(*out);
        Ok(())
    })
}

static S_STAFFING_AGENTS_0: wire::Schema = wire::Schema::Dyn;
static S_STAFFING_AGENTS_1: wire::Schema = wire::Schema::Dyn;
static S_STAFFING_AGENTS_2: wire::Schema = wire::Schema::Dyn;
static S_STAFFING_AGENTS_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Dyn);

/// `staffingAgents` over the binary wire.
#[wasm_bindgen(js_name = "core_domain_rs__staffingAgentsWire")]
pub fn staffing_agents_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let agents: Value = wire::read_value(r, &S_STAFFING_AGENTS_0)?;
        let role: Value = wire::read_value(r, &S_STAFFING_AGENTS_1)?;
        let item: Value = wire::read_value(r, &S_STAFFING_AGENTS_2)?;
        let out = &port::staffing_agents(agents, role, item)?;
        wire::write_value(w, out, &S_STAFFING_AGENTS_OUT)?;
        Ok(())
    })
}

static S_STEP_AGENT_OF_0: wire::Schema = wire::Schema::Dyn;
static S_STEP_AGENT_OF_1: wire::Schema = wire::Schema::Dyn;
static S_STEP_AGENT_OF_OUT: wire::Schema =
    wire::Schema::OptJs(&wire::Schema::Obj(&[("id", wire::Schema::Str16)]));

/// `stepAgentOf` over the binary wire.
#[wasm_bindgen(js_name = "core_domain_rs__stepAgentOfWire")]
pub fn step_agent_of_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let agents: Value = wire::read_value(r, &S_STEP_AGENT_OF_0)?;
        let step: Value = wire::read_value(r, &S_STEP_AGENT_OF_1)?;
        let out = &port::step_agent_of(agents, step)?;
        wire::write_value(w, out, &S_STEP_AGENT_OF_OUT)?;
        Ok(())
    })
}

static S_STEP_AGENT_KIND_0: wire::Schema = wire::Schema::Dyn;
static S_STEP_AGENT_KIND_1: wire::Schema = wire::Schema::Dyn;
static S_STEP_AGENT_KIND_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Str16);

/// `stepAgentKind` over the binary wire.
#[wasm_bindgen(js_name = "core_domain_rs__stepAgentKindWire")]
pub fn step_agent_kind_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let agents: Value = wire::read_value(r, &S_STEP_AGENT_KIND_0)?;
        let step: Value = wire::read_value(r, &S_STEP_AGENT_KIND_1)?;
        let out = &port::step_agent_kind(agents, step)?;
        wire::write_value(w, out, &S_STEP_AGENT_KIND_OUT)?;
        Ok(())
    })
}

static S_STEP_AGENT_REFUSAL_0: wire::Schema = wire::Schema::Dyn;
static S_STEP_AGENT_REFUSAL_1: wire::Schema = wire::Schema::Dyn;

/// `stepAgentRefusal` over the binary wire.
#[wasm_bindgen(js_name = "core_domain_rs__stepAgentRefusalWire")]
pub fn step_agent_refusal_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let agent: Value = wire::read_value(r, &S_STEP_AGENT_REFUSAL_0)?;
        let item: Value = wire::read_value(r, &S_STEP_AGENT_REFUSAL_1)?;
        let out = &port::step_agent_refusal(agent, item)?;
        match out {
            Some(x0) => {
                w.tag(1);
                w.string16(x0);
            }
            None => w.tag(2),
        }
        Ok(())
    })
}

static S_STEP_AGENT_PROBLEM_0: wire::Schema = wire::Schema::Dyn;
static S_STEP_AGENT_PROBLEM_1: wire::Schema = wire::Schema::Dyn;
static S_STEP_AGENT_PROBLEM_2: wire::Schema = wire::Schema::Dyn;

/// `stepAgentProblem` over the binary wire.
#[wasm_bindgen(js_name = "core_domain_rs__stepAgentProblemWire")]
pub fn step_agent_problem_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let agents: Value = wire::read_value(r, &S_STEP_AGENT_PROBLEM_0)?;
        let step: Value = wire::read_value(r, &S_STEP_AGENT_PROBLEM_1)?;
        let pipeline_project_id: Value = wire::read_value(r, &S_STEP_AGENT_PROBLEM_2)?;
        let out = &port::step_agent_problem(agents, step, pipeline_project_id)?;
        match out {
            Some(x0) => {
                w.tag(1);
                w.string16(x0);
            }
            None => w.tag(2),
        }
        Ok(())
    })
}

static S_SUMMARIZE_INSTRUCTIONS_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Str16);

/// `summarizeInstructions` over the binary wire.
#[wasm_bindgen(js_name = "core_domain_rs__summarizeInstructionsWire")]
pub fn summarize_instructions_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let instructions: String = r.string16()?;
        let out = &port::summarize_instructions(instructions)?;
        wire::write_value(w, out, &S_SUMMARIZE_INSTRUCTIONS_OUT)?;
        Ok(())
    })
}

static S_IS_THREAD_PER_CONVERSATION_ACTION_0: wire::Schema = wire::Schema::Dyn;

/// `isThreadPerConversationAction` over the binary wire.
#[wasm_bindgen(js_name = "core_domain_rs__isThreadPerConversationActionWire")]
pub fn is_thread_per_conversation_action_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let action: Value = wire::read_value(r, &S_IS_THREAD_PER_CONVERSATION_ACTION_0)?;
        let out = &port::is_thread_per_conversation_action(action)?;
        wire::write_dyn(w, &serde_json::to_value(out).map_err(|e| e.to_string())?);
        Ok(())
    })
}

static S_RESULTS_FROM_ROUTES_0: wire::Schema = wire::Schema::Dyn;
static S_RESULTS_FROM_ROUTES_1: wire::Schema = wire::Schema::Dyn;
static S_RESULTS_FROM_ROUTES_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Dyn);

/// `resultsFromRoutes` over the binary wire.
#[wasm_bindgen(js_name = "core_domain_rs__resultsFromRoutesWire")]
pub fn results_from_routes_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let step: Value = wire::read_value(r, &S_RESULTS_FROM_ROUTES_0)?;
        let routes: Value = wire::read_value(r, &S_RESULTS_FROM_ROUTES_1)?;
        let out = &port::results_from_routes(step, routes)?;
        wire::write_value(w, out, &S_RESULTS_FROM_ROUTES_OUT)?;
        Ok(())
    })
}

static S_ACCEPTANCE_CRITERIA_OF_0: wire::Schema = wire::Schema::Dyn;
static S_ACCEPTANCE_CRITERIA_OF_1: wire::Schema = wire::Schema::Dyn;
static S_ACCEPTANCE_CRITERIA_OF_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Str16);

/// `acceptanceCriteriaOf` over the binary wire.
#[wasm_bindgen(js_name = "core_domain_rs__acceptanceCriteriaOfWire")]
pub fn acceptance_criteria_of_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let item: Value = wire::read_value(r, &S_ACCEPTANCE_CRITERIA_OF_0)?;
        let shape: Value = wire::read_value(r, &S_ACCEPTANCE_CRITERIA_OF_1)?;
        let out = &port::acceptance_criteria_of(item, shape)?;
        wire::write_value(w, out, &S_ACCEPTANCE_CRITERIA_OF_OUT)?;
        Ok(())
    })
}
