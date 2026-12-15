//! The template passes `startMain` runs before the window (rust/W8.md, B2), where no backend is
//! spawned: `migrateCarriedSchemas` (EO-421), then the bundled template history read
//! (`loadTemplateHistory`, EO-531), the origins backfilled (`backfillPipelineOrigins`), the
//! pipelines projects shared split (`splitSharedPipelinesOrHold`, EO-766) and every installed
//! template brought up to its newest version (`applyTemplateUpdates`, EO-532), each logged in
//! `startMain`'s words. And `onMessageAnswered(TEMPLATE_AGENT_CHOICE_SOURCE)` (EO-877): the
//! person's choice of agent for the steps an update adds, answered in the Inbox, applies the
//! update ([`answered`]).
//!
//! `isTheRecord` is the desktop's (`!platform.hasMachine`, false), as B1's passes have it, so
//! `markEveryMessageOwn`, which only the record runs, is not here.
//!
//! What is not the core's yet, each left as it is rather than half done, for a start that has a
//! backend: a template step whose agent must be made from the template's role (`agentFromRole`)
//! or whose role's actions must be adopted (`adoptExportedActions`); a shared pipeline copied for
//! a second project (`copyPipeline`); and a carried schema that needs a new action definition
//! (`saveActionDefinition`).

pub mod agents;
pub mod carried;
pub mod conflicts;
pub mod export;
pub mod graph;
pub mod history;
pub mod judge;
pub mod origins;
pub mod shared;
pub mod updates;

use std::path::Path;

use serde_json::{Value, json};

use crate::core::store::{Outcome, Store};

/// The desktop is never the organisation's record (`!platform.hasMachine`).
const IS_THE_RECORD: bool = false;

/// The passes, in `startMain`'s order, from `migrateCarriedSchemas` to the template updates,
/// over the history this build ships in `gallery`. Answers what they did, as the start logs it.
pub fn at_start(store: &Store, gallery: &Path) -> Outcome<Value> {
    at_start_with(store, &history::load_template_history(gallery))
}

/// [`at_start`] over `history`: the lines it logged under `said`, each also written to stderr.
pub fn at_start_with(store: &Store, history: &history::TemplateHistory) -> Outcome<Value> {
    let mut said = Vec::new();
    let carried = carried::migrate_carried_schemas(store)?;
    for origin in origins::backfill_pipeline_origins(store, history)?.unwrap_or_default() {
        said.push(format!(
            "[eo] pipeline {} comes from template {} {}",
            origin.pipeline_id, origin.slug, origin.version
        ));
    }
    for split in shared::split_shared_pipelines_or_hold(store, IS_THE_RECORD)? {
        said.push(format!(
            "[eo] pipeline {} is project {}'s now",
            split.pipeline_id, split.kept_by
        ));
    }
    said.extend(update_templates(store, history)?);
    if !carried.left.is_empty() {
        said.push(format!(
            "[eo] action definitions not yet written from agent config, left for a start with EO's backend: {}",
            carried.left.join(", ")
        ));
    }
    for line in &said {
        eprintln!("{line}");
    }
    Ok(json!({ "said": said }))
}

/// `updateTemplates`: `applyTemplateUpdates`, each pipeline's outcome as the start logs it.
fn update_templates(store: &Store, history: &history::TemplateHistory) -> Outcome<Vec<String>> {
    let updates = updates::apply_template_updates(store, history, IS_THE_RECORD)?;
    Ok(updates
        .iter()
        .map(|update| {
            let what = match &update.outcome {
                updates::Outcome_::Applied { version, .. } => format!(
                    "updated as v{}",
                    version
                        .as_f64()
                        .map_or_else(|| version.to_string(), eo_js::number_to_string)
                ),
                updates::Outcome_::CaughtUp => "already had every change".to_owned(),
                updates::Outcome_::Waiting { kinds } => format!(
                    "waiting for the person to choose the {} agent",
                    kinds.join(", ")
                ),
                updates::Outcome_::Conflict { .. } => "held: it conflicts".to_owned(),
            };
            format!(
                "[eo] pipeline {}: template {} {} \u{2192} {}, {what}",
                update.pipeline_id, update.slug, update.from, update.to
            )
        })
        .collect())
}

/// `onMessageAnswered(TEMPLATE_AGENT_CHOICE_SOURCE, …)`: the answered message's choice recorded
/// (`chooseTemplateAgent`) and, where it settled one, the templates updated again
/// (`updateTemplates`) over `history`. Answers the lines it logged, or `None` where the answer
/// settled nothing.
pub fn answered_with(
    store: &Store,
    history: &history::TemplateHistory,
    message: &Value,
) -> Outcome<Option<Vec<String>>> {
    if !agents::choose_template_agent(store, message)? {
        return Ok(None);
    }
    let said = update_templates(store, history)?;
    for line in &said {
        eprintln!("{line}");
    }
    Ok(Some(said))
}

/// [`answered_with`] over the history this build ships in `gallery`, which the start read.
pub fn answered(store: &Store, gallery: &Path, message: &Value) -> Outcome<bool> {
    Ok(answered_with(store, &history::load_template_history(gallery), message)?.is_some())
}
