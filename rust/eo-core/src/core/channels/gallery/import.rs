//! `importPipeline` (`modules/pipelineTransfer.ts`) as the gallery asks it: a bundled or fetched
//! template onto a project or the Preview project. The import itself is W8 C7's
//! ([`crate::core::channels::transfer::import`]), one implementation for the gallery and for
//! `pipelines:import`; what is here is what the gallery will not have it judge.
//!
//! [`judged_here`] is narrower than the import's own: a template carrying modules, entry rules
//! or briefs is still handed back to the backend whole, because the rest of "Use this" (its needs
//! check, the first job, the staffing) was ported for documents without them.

use serde_json::{Map, Value};

use crate::core::channels::transfer::import::{ImportInput, exported_actions};
use crate::core::store::{Outcome, Store};
use crate::ported::agents_writes::Carried;

pub use crate::core::channels::transfer::import::{
    Imported, UNBOUND_BACKEND, agent_from_role, agent_name_for, create_agent,
    with_memory_note_grant,
};
pub use crate::core::channels::transfer::preflight::document_boards;

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

/// Whether the gallery judges and writes this document here: no modules, no entry rules, no
/// briefs, no schema for an action no installed pack ships, and every definition's fields ones
/// this can vouch compile. `false` hands the channel back.
pub fn judged_here(document: &Value) -> Outcome<bool> {
    if !list(&document["modules"]).is_empty() {
        return Ok(false);
    }
    for board in document_boards(document)? {
        if !list(&board["pipeline"]["entryRules"]).is_empty() {
            return Ok(false);
        }
        if list(&board["steps"])
            .iter()
            .any(|step| !step["brief"].is_null() && step.get("brief").is_some())
        {
            return Ok(false);
        }
    }
    for role in list(&document["roles"]) {
        let slug = role["slug"].as_str().unwrap_or_default();
        if role["schemasByAction"].as_object().is_some_and(|schemas| {
            schemas
                .keys()
                .any(|action| !crate::ported::registry::role_ships_action(slug, action))
        }) {
            return Ok(false);
        }
        if !exported_actions(role).iter().all(Carried::judged_here) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// `importPipeline(db, { document, projectId, signedInBackends, agents, preview })`, for a
/// document [`judged_here`] holds: the refusal, or what was written, in one transaction.
pub fn import_pipeline(
    store: &Store,
    document: &Value,
    project_id: Option<&str>,
    signed_in: &[String],
    answers: &Map<String, Value>,
    preview: bool,
) -> Outcome<Result<Imported, String>> {
    crate::core::channels::transfer::import::import_pipeline(
        store,
        &ImportInput {
            document,
            choices: &Map::new(),
            project_id,
            signed_in,
            agents: answers,
            preview,
        },
    )
}
