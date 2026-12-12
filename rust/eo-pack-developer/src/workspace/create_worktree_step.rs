//! The `create_worktree` builtin step (`builtins.ts`' `createWorktree`, run by
//! `shell/coreModuleSteps.ts`' `builtins.run`), in Rust (rust/W8.md LF-3): the item's checkout
//! prepared through the git kind's own `prepare`, as a dispatch prepares it, and the run's row told
//! where it is. Before this the step was asked of Node's pack, which a launch with no backend does
//! not have, so the shipped Delivery pipeline's first step escalated every item.
//!
//! Held to the TypeScript by `apps/shell/tests/ported/git_kind.rs`, whose story
//! (`ported-git-kind.json`) ends with the step run over the same checkouts.

use std::cell::RefCell;

use eo_core::core::store::Store;
use eo_core::core::supervisor::side_call_slots::AbortSignal;
use serde_json::{Value, json};

use super::dispatch_workspace::prepare_reporting;
use super::git_kind::is_git_kind;

/// `"create_worktree"`.
pub const CREATE_WORKTREE_ACTION: &str = "create_worktree";

/// `builtins.run` for `create_worktree` with `{ action, itemId, runId, inputs, ensure }`: `{
/// outcome, lines, cwd, ensured }`, or what `requireItem` throws. `worktree_root` is where item
/// worktrees are cut, `~/.eo/worktrees` when none is given.
pub async fn run(
    store: &Store,
    worktree_root: Option<&str>,
    args: &Value,
    signal: Option<&AbortSignal>,
) -> Result<Value, String> {
    let item = crate::answering::read(store, |connection| {
        crate::answering::require_item(connection, &args["itemId"])
    })?;
    let lines = RefCell::new(Vec::<String>::new());
    let report = |text: &str| lines.borrow_mut().push(text.to_owned());
    let mut cwd: Option<String> = None;
    // `createWorktree`, whatever it throws caught as the step's refusal.
    let outcome =
        match prepare_workspace(store, worktree_root, args, &item, signal, &report, &mut cwd).await
        {
            Err(reason) => json!({ "ok": false, "reason": reason }),
            Ok(prepared) if prepared["ok"] != true => {
                let mut refused = json!({ "ok": false, "reason": prepared["reason"] });
                if let Some(options) = prepared.get("options").filter(|options| truthy(options)) {
                    refused["options"] = options.clone();
                }
                refused
            }
            Ok(prepared) => json!({
                "ok": true,
                "result": "ready",
                "detail": format!(
                    "Worktree ready at {}",
                    crate::answering::js_string(&prepared["workspace"]["cwd"])
                ),
            }),
        };
    Ok(json!({
        "outcome": outcome,
        "lines": lines.into_inner(),
        "cwd": cwd,
        "ensured": false,
    }))
}

/// The context's `prepareWorkspace(item, "create_worktree", { onProgress: report, signal })`:
/// refused where the item's workspace is not this pack's kind; else the kind's `prepare`, and
/// where it is ready the directory kept and written onto the run unless the run's row is still
/// the step's to make (`ensure`, which this step never makes).
async fn prepare_workspace(
    store: &Store,
    worktree_root: Option<&str>,
    args: &Value,
    item: &Value,
    signal: Option<&AbortSignal>,
    report: &dyn Fn(&str),
    cwd: &mut Option<String>,
) -> Result<Value, String> {
    let kind = super::state::with_deps(store, |deps| {
        eo_core::core::supervisor::workspace_resolution::resolve_item_workspace(deps, item)
    })
    .map_err(|thrown| thrown.0)?["kind"]
        .clone();
    if !is_git_kind(&kind) {
        return Ok(json!({
            "ok": false,
            "reason": format!(
                "\"{CREATE_WORKTREE_ACTION}\" cannot prepare a \"{}\" workspace: that kind is the core's, and a pack's function works in its own pack's.",
                crate::answering::js_string(&kind)
            ),
        }));
    }
    let prepared = prepare_reporting(
        store,
        worktree_root,
        item,
        CREATE_WORKTREE_ACTION,
        signal,
        Some(report),
    )
    .await?;
    if prepared["ok"] == true {
        let at = crate::answering::js_string(&prepared["workspace"]["cwd"]);
        *cwd = Some(at.clone());
        if args.get("ensure").is_none_or(Value::is_null) {
            eo_core::core::store::runs::update_run(
                store,
                &crate::answering::js_string(&args["runId"]),
                &json!({ "cwd": at }),
            )
            .map_err(|thrown| thrown.0)?;
        }
    }
    Ok(prepared)
}

/// JavaScript's truthiness, for `prepared.options ? { options } : {}`.
fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_f64().is_some_and(|n| n != 0.0 && !n.is_nan()),
        Value::String(text) => !text.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}
