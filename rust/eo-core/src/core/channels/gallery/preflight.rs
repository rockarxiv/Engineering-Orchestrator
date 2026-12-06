//! The part of `preflightImport` (`modules/pipelineTransfer.ts`) the gallery reads: the pipeline's
//! name, each kind's role slot, the connectors and what its modules need. And `kindChoices`,
//! `documentKinds` and `chosenAgents`, which a card and "Use this" ask before anything is written.
//! Each is W8 C7's ([`crate::core::channels::transfer::preflight`]), one implementation for the
//! gallery and for `pipelines:importPreflight`.
//!
//! A document that carries modules is not read here: what a module needs (its binaries, its
//! secrets, a slug already taken) is the module catalogue's, and the channel is handed back
//! whole ([`super::needs_the_backend`]).

use rusqlite::Connection;
use serde_json::{Value, json};

use crate::core::channels::transfer::preflight::{connector_needs, role_slots_in};
use crate::core::repo::agents::list_agents;
use crate::core::store::{Outcome, Thrown};

pub use crate::core::channels::transfer::preflight::{
    chosen_agents, document_kinds, document_steps, kind_candidates, kind_choices, role_of,
};

/// `preflightImport(db, secrets, document, { projectId, signedInBackends })`, as much of it as
/// `galleryNeeds` reads, for a document that carries no modules.
pub fn preflight(
    connection: &Connection,
    document: &Value,
    project_id: Option<&str>,
    signed_in: Option<&[String]>,
) -> Outcome<Value> {
    let agents = list_agents(connection).map_err(|error| Thrown(error.to_string()))?;
    Ok(json!({
        "pipelineName": document["pipeline"]["name"],
        "roleSlots": role_slots_in(&agents, document, signed_in, project_id)?,
        "connectors": connector_needs(connection, document, project_id)?,
        "missingBinaries": [],
        "missingSecrets": [],
        "moduleCount": document["modules"].as_array().map_or(0, Vec::len),
    }))
}
