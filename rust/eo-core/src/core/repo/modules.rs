//! `modulesRepo.ts`, `moduleVersionsRepo.ts` and `moduleTrialGrantsRepo.ts`'s reads: a module,
//! the module a trial copy was forked from, a module's filed versions, and whether any live work
//! could still run one.

use rusqlite::Connection;
use serde_json::Value;

use crate::core::roles::module_reads;
use crate::core::store::refuse;
use crate::core::store::sql::{all, bound, first, js, json_column};
use crate::core::store::{Outcome, Store};

use super::{or_undefined, text};

pub(super) fn answer(store: &Store, function: &str, args: &[Value]) -> Option<Outcome<Value>> {
    Some(match function {
        "getModule" => module_reads::get_module(store, text(args, 0)).map(or_undefined),
        "listModuleTests" => {
            module_reads::list_module_tests(store, text(args, 0)).map(Value::Array)
        }
        "moduleForkedFrom" => store.read(|c| {
            Ok(first(
                c,
                "SELECT forked_from_module_id FROM modules WHERE modules.id = ?1",
                &[bound(text(args, 0))],
            )?
            .map_or(Value::Null, |row| js(&row[0])))
        }),
        "listModuleVersions" => store.read(|c| {
            crate::ported::pipelines::module_versions(c, text(args, 0))
                .map(Value::Array)
                .map_err(refuse)
        }),
        "moduleInLiveUse" => store.read(|c| module_in_live_use(c, text(args, 0)).map(Value::Bool)),
        _ => return None,
    })
}

/// `moduleInLiveUse(db, moduleId)`: whether a step of a live pipeline runs it, or any version of
/// one still could.
pub fn module_in_live_use(connection: &Connection, module_id: &str) -> rusqlite::Result<bool> {
    if first(
        connection,
        "SELECT pipeline_steps.id FROM pipeline_steps INNER JOIN pipelines ON pipelines.id = pipeline_steps.pipeline_id \
         WHERE (pipeline_steps.type = 'module' AND pipeline_steps.entry_action = ?1 AND pipelines.trial_at IS NULL)",
        &[bound(module_id)],
    )?
    .is_some()
    {
        return Ok(true);
    }
    for row in all(
        connection,
        "SELECT pipeline_versions.steps FROM pipeline_versions INNER JOIN pipelines ON pipelines.id = pipeline_versions.pipeline_id \
         WHERE pipelines.trial_at IS NULL",
        &[],
    )? {
        let steps = json_column(&row[0], "pipeline_versions.steps")?;
        if steps.as_array().is_some_and(|steps| {
            steps.iter().any(|step| {
                step.get("type") == Some(&Value::String("module".into()))
                    && step.get("entryAction") == Some(&Value::String(module_id.into()))
            })
        }) {
            return Ok(true);
        }
    }
    Ok(false)
}
