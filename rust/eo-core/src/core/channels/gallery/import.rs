//! `importPipeline` (`modules/pipelineTransfer.ts`) as the gallery asks it: a bundled or fetched
//! template onto a project or the Preview project. The import itself is W8 C7's
//! ([`crate::core::channels::transfer::import`]), one implementation for the gallery and for
//! `pipelines:import`, and so is what it judges: a template carrying modules, entry rules or briefs
//! is written here as a dropped-in file is (W8 LB-2), and only what the import itself hands back
//! (a schema no installed pack ships, a definition whose fields this cannot vouch compile) is the
//! backend's.

use serde_json::{Map, Value};

use crate::core::channels::transfer::import::ImportInput;
use crate::core::store::{Outcome, Store};

pub use crate::core::channels::transfer::import::{
    Imported, UNBOUND_BACKEND, agent_from_role, agent_name_for, create_agent,
    with_memory_note_grant,
};
pub use crate::core::channels::transfer::preflight::document_boards;

/// Whether the gallery judges and writes this document here: the import's own
/// ([`crate::core::channels::transfer::import::judged_here`]). `false` hands the channel back.
pub fn judged_here(document: &Value) -> Outcome<bool> {
    Ok(crate::core::channels::transfer::import::judged_here(
        document,
    ))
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
