//! `builtins.ts`: what EO hands a function it runs itself, and what one hands back (KAN-144) —
//! the contract, with none of the functions. The TypeScript re-exports the workspace types from
//! `workspaceKind.ts` so that a builtin, a module and an agent dispatch are handed the same
//! prepared workspace; the Rust holds that half of the contract here too ([`WorkspaceKind`]),
//! for the kinds the core builds in (`none`, `scratch`, `folder`) and the tests' stand-in.
//!
//! Items, runs, steps and outcomes are JSON, as the rest of the core's ports hold them. Every
//! method is synchronous: what the TypeScript awaited on its own (`filesUnder`) is asked through
//! [`Deps`] until the supervisor (S5) answers it, and the developer pack's kinds stay behind the
//! `call pack.<kind>.<method>` seam (rust/W7D.md).

use serde_json::{Value, json};

use super::side_call_slots::AbortSignal;
use crate::core::store::Outcome;
use crate::core::unported::Deps;

/// The verifier a kind registers for every action (`ANY_ACTION`).
pub const ANY_ACTION: &str = "*";

/// `NOTHING_ATTACHED`: a workspace that lends nothing.
pub fn nothing_attached() -> Value {
    json!({ "mcpServers": [], "skills": [], "notices": [] })
}

/// `{ ok: true, workspace: { cwd, kind, workspaceId } }`.
pub fn prepared(cwd: &str, kind: &str, workspace_id: Value) -> Value {
    json!({ "ok": true, "workspace": { "cwd": cwd, "kind": kind, "workspaceId": workspace_id } })
}

/// `{ ok: false, reason }`.
pub fn refused(reason: String) -> Value {
    json!({ "ok": false, "reason": reason })
}

/// `ReleaseRequest`.
pub enum ReleaseRequest<'a> {
    /// What the run produced is EO's now (`what: "collected"`).
    Collected {
        item: &'a Value,
        workspace: &'a Value,
    },
    /// The item reached a terminal step (`what: "settled"`).
    Settled { item: &'a Value, step: &'a Value },
    /// The sweep, asking which item keys still have an active run (`what: "stale"`).
    Stale {
        has_active_run: &'a dyn Fn(&str) -> Outcome<bool>,
    },
}

/// `WorkspaceKind`: the five members every kind has. A verifier is looked up by action, then
/// under [`ANY_ACTION`] (`verifyRun`).
pub trait WorkspaceKind {
    fn slug(&self) -> String;
    /// `prepare(item, action)`: `{ ok: true, workspace }` or `{ ok: false, reason }`.
    fn prepare(&self, deps: Deps<'_>, item: &Value) -> Outcome<Value>;
    /// `attach(item, agent, workspace)`: what this workspace lends one agent for one turn.
    fn attach(&self, _deps: Deps<'_>) -> Outcome<Value> {
        Ok(nothing_attached())
    }
    /// The actions with a verifier of their own (the keys of `verifiers`).
    fn verifier_actions(&self) -> Vec<String>;
    /// `verifiers[action].describes(step)`; `None` where there is no such verifier.
    fn describes(&self, action: &str, step: &Value) -> Outcome<Option<Vec<String>>>;
    /// `verifiers[action](item, run)`: the checks, or `None` where there is no such verifier.
    fn verify(
        &self,
        deps: Deps<'_>,
        action: &str,
        item: &Value,
        run: &Value,
    ) -> Outcome<Option<Value>>;
    /// `release(request)`: `{}` or `{ keptReason }`.
    fn release(&self, deps: Deps<'_>, request: &ReleaseRequest<'_>) -> Outcome<Value>;
    /// `artifacts(item, run)`: what the run produced.
    fn artifacts(&self, deps: Deps<'_>, item: &Value, run: &Value) -> Outcome<Value>;
    /// `capacityKeyOf(item)`: a string, or `null` for no bucket.
    fn capacity_key_of(&self, deps: Deps<'_>, item: &Value) -> Outcome<Value>;
}

/// `verifyRun(kind, item, run)`: the verifier for the run's action, else the one for any action.
pub fn verify_run(
    kind: &dyn WorkspaceKind,
    deps: Deps<'_>,
    item: &Value,
    run: &Value,
) -> Outcome<Value> {
    let action = run
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if let Some(checks) = kind.verify(deps, action, item, run)? {
        return Ok(checks);
    }
    Ok(kind
        .verify(deps, ANY_ACTION, item, run)?
        .unwrap_or_else(|| json!([])))
}

/// `BuiltinContext`: what a function EO runs itself is handed.
pub struct BuiltinContext<'a> {
    pub deps: Deps<'a>,
    pub item: &'a Value,
    /// The run this is happening under.
    pub run_id: &'a str,
    /// What the step running this set for its inputs; `None` where no step is in hand.
    pub inputs: Option<&'a Value>,
    /// Where the run says what it is doing (one `output` event each).
    pub report: Option<&'a dyn Fn(&str)>,
    /// Aborted when a person cancels the run, or EO shuts down.
    pub signal: Option<AbortSignal>,
    /// Makes sure the run named by `run_id` has its row (a check's, EO-456).
    pub ensure_run: Option<&'a dyn Fn() -> Outcome<()>>,
}

/// `BuiltinOutcome`: `{ ok: true, result, detail, … }` or `{ ok: false, reason, options? }`.
pub type BuiltinOutcome = Value;

/// `BuiltinRunner`.
pub type BuiltinRunner = dyn Fn(&BuiltinContext<'_>) -> Outcome<BuiltinOutcome>;
