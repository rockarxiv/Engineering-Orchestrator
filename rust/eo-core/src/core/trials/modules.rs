//! Which module a trial runs for a step's module (EO-588), as `trials/trialModules.ts` chooses:
//! the module itself, a copy an earlier design carried, or a fork of whichever is in live use —
//! a trial never edits what live work runs.

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::core::memory::js::{get, strict_eq, text};
use crate::core::store::Outcome;
use crate::core::unported::Deps;

fn fork_or(deps: Deps<'_>, module_id: &Value, otherwise: Value) -> Outcome<Value> {
    let live = deps.ask("moduleInLiveUse", vec![module_id.clone()])?;
    Ok(if eo_js::Js::of(&live).truthy() {
        json!({ "kind": "fork", "contentsOf": module_id })
    } else {
        otherwise
    })
}

/// `trialModuleFor(db, moduleId, carried)`.
pub fn trial_module_for(deps: Deps<'_>, module_id: &str, carried: &Value) -> Outcome<Value> {
    let copy = match get(carried, module_id) {
        Some(copy_id) => deps.find("getModule", vec![copy_id.clone()])?,
        None => None,
    };
    if let Some(copy) = copy
        && matches!(get(&copy, "archivedAt"), Some(Value::Null))
    {
        let copy_id = get(&copy, "id").cloned().unwrap_or(Value::Null);
        let forked = deps.ask("moduleForkedFrom", vec![copy_id.clone()])?;
        if strict_eq(Some(&forked), Some(&json!(module_id))) {
            return fork_or(
                deps,
                &copy_id,
                json!({ "kind": "carried", "moduleId": copy_id }),
            );
        }
    }
    fork_or(
        deps,
        &json!(module_id),
        json!({ "kind": "itself", "moduleId": module_id }),
    )
}

/// `moduleShownFor(choice)`: the module whose code a trial would run for this choice.
pub fn module_shown_for(choice: &Value) -> Value {
    let key = if text(choice, "kind") == Some("fork") {
        "contentsOf"
    } else {
        "moduleId"
    };
    get(choice, key)
        .cloned()
        .unwrap_or_else(eo_js::undefined_value)
}

/// `moduleCodeDigest(db, moduleId)`: the SHA-256 of a module's code, hex; empty for none.
pub fn module_code_digest(deps: Deps<'_>, module_id: &str) -> Outcome<String> {
    let Some(module) = deps.find("getModule", vec![json!(module_id)])? else {
        return Ok(String::new());
    };
    let code = crate::core::memory::js::to_string(get(&module, "code").unwrap_or(&Value::Null));
    Ok(Sha256::digest(code.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}
