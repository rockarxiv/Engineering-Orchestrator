//! The part of `preflightImport` (`modules/pipelineTransfer.ts`) the gallery reads: the pipeline's
//! name, each kind's role slot, the connectors and what its modules need. And `kindChoices`,
//! `documentKinds` and `chosenAgents`, which a card and "Use this" ask before anything is written.
//! Each is W8 C7's ([`crate::core::channels::transfer::preflight`]), one implementation for the
//! gallery and for `pipelines:importPreflight`.
//!
//! What a module needs (its binaries, its secrets) is read as the import's preflight reads it: the
//! secrets through the module host's files where the core has one, every name missing where it
//! has none (W8 LB-2).

use rusqlite::Connection;
use serde_json::Value;

use crate::core::channels::modules::Modules;
use crate::core::channels::transfer::preflight::{Machine, preflight_import};
use crate::core::store::Outcome;

pub use crate::core::channels::transfer::preflight::{
    chosen_agents, document_kinds, document_steps, kind_candidates, kind_choices, role_of,
};

/// `preflightImport(db, context.moduleSecrets, document, { projectId, signedInBackends })`, as
/// `cardOf` and `needsOf` ask it.
pub fn preflight(
    connection: &Connection,
    modules: &Modules,
    document: &Value,
    project_id: Option<&str>,
    signed_in: Option<&[String]>,
) -> Outcome<Value> {
    let prompts =
        crate::ported::registry::development_prompts_dir(&crate::backend::development_entry());
    let secrets = modules
        .host
        .as_ref()
        .map(crate::core::jobs::module_host::ModuleHost::secret_files);
    let machine = Machine {
        secrets: secrets.as_ref(),
        prompts: &prompts,
    };
    preflight_import(connection, &machine, document, project_id, signed_in)
}
