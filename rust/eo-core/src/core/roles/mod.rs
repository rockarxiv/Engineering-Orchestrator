//! W7c, roles (rust/CORE.md, "W7 is developed in four dark sub-steps"): the synchronous functions
//! of `apps/desktop/src/main/roles/` the supervisor and the core call, in Rust, on top of W7a's
//! store.
//!
//! What a role leaves in an item's thread once its run has ended, and what the supervisor reads
//! back out of that thread, are the part of `roles/` that sits inside the loop: each is a
//! synchronous function of the database, posting comments through [`comments::post_comment`] and
//! appending run events through [`run_events::append_run_event`] (both W7a's), so a write here is
//! the store's write, announced as the store announces it. Nothing here moves an item
//! (invariant 1: only `transitionItem` writes `items.step_id`, and nothing here calls it) and
//! nothing here rewrites a run's events (invariant 3: one append, never an update or a delete).
//! A role whose answer cannot be read still leaves a comment saying so (invariant 8), and an
//! agent's claim is read through the schema it was held to (invariant 5) rather than trusted.
//!
//! - [`outputs`]: the agents' answer schemas the posters read a result through
//!   (`ImplementOutputSchema`, `ClarifyOutputSchema`, `RespondOutputSchema`,
//!   `InterpretOutputSchema`), as `safeParse` decides them.
//! - [`answers`]: `answers.ts`, what a step that stopped and asked may treat as an answer
//!   (EO-183, EO-184), the one reader every waiting step agrees through.
//! - [`posters`]: `handoff.ts`, `clarification.ts`, `mentionReply.ts` and
//!   `clarificationQuestions.ts`: the implementer's handoff, the clarify note, the reply to a
//!   mention, an agent's questions one comment each, and which of them nobody has answered.
//! - [`interpretation`]: `interpretation.ts`, the system agent's reading of a free-text reply to
//!   a parked step: whether one is due, which replies it has read, whether a comment wakes the
//!   step, and what its run leaves in the thread.
//! - [`review_verdict`]: `reviewVerdict.ts`, the reviewer's feedback with its acceptance-criteria
//!   coverage, the verdict's run event, and the census an approval reports.
//! - [`guards`]: `itemGuards.ts`, the refusal an item's content change meets while it cannot be
//!   touched.
//! - [`prompts`]: `promptHash` from `prompts.ts`, and `conversationSteps.ts`'s steps, keys and
//!   turn options.
//! - The part of `trials/onBehalf.ts` these read (the system agent answering in a person's place
//!   on a trial item, EO-585) is the trials' one copy, `core::trials::on_behalf`.
//! - [`reads`]: the repo reads they make that W7a had no need of: agents, an item's step as its
//!   own version defines it, an item type's spec shape, the review verdicts by item.
//!
//! - [`assist`], [`conversation_thread`], [`cli_tool_cards`]: the assistant's room
//!   (`assist.ts`): which chat is on show, the order of the open ones, opening, starting,
//!   clearing and going back to one, the boards its exchanges came from; one conversation's thread
//!   read once (`conversationThread.ts`); and the command-line tool cards (`cliToolCards.ts`).
//!   Held by `apps/shell/tests/ported/roles_assist.rs` replaying `apps/shell/tests/fixtures/ported-roles-assist.json`
//!   (recorded by `apps/desktop/src/main/shell/ported.rolesAssist.test.ts`).
//!
//! - [`dependency_change`], [`item_create`], [`refine_apply`], [`discussion_apply`]: the writing
//!   half — what an item waits for changed, judged whole and written with its comment
//!   (`itemDependencies.ts`), and the gate warnings a `reached` rule is written despite, asked of
//!   the developer pack through [`dependency_change::ReachedGateWarning`]; an item created as
//!   `createItem` judges and writes one (`itemsRepo.ts`); an approved plan's stories
//!   (`refine.ts`'s `applyApprovedProposal`); and a conversation's new work placed and filed
//!   (`discussion.ts`'s `resolvePlacement`, `proposedPipelineProblem`, `applyNewItem`,
//!   `applyNewFeature`). Held by `apps/shell/tests/ported/roles_apply.rs` replaying
//!   `apps/shell/tests/fixtures/ported-roles-apply.json` (recorded by
//!   `apps/desktop/src/main/shell/ported.rolesApply.test.ts`).
//!
//! - [`scenario`], [`scenario_output`], [`module_change`], [`module_manifest`], [`module_reads`],
//!   [`architect`]: a module's scenario chat (`scenario.ts`): its conversation, what a turn is
//!   handed, what EO adds to a reply from the stored test run and the turn's own log, the record of
//!   a withdrawn approval, and a change card and its Apply (`moduleChange.ts`), with the module
//!   catalog's reads and `ModuleManifestSchema`; and which agent answers a conversation
//!   (`architect.ts`'s `architectAgent`). The staging area of `moduleChangeProposals.ts` and the
//!   catalog's writes are asked through `core::unported::Unported`. Held by
//!   `apps/shell/tests/ported/roles_build.rs` replaying `apps/shell/tests/fixtures/ported-roles-build.json` (recorded
//!   by `apps/desktop/src/main/shell/ported.rolesBuild.test.ts`).
//!
//! - [`discussion_proposals`], [`discussion_cards`]: the rest of `discussion.ts` — which of its
//!   run's proposals a card is, the proposal a person approved applied whole in one transaction
//!   (asked through `core::unported::Unported`, as `applyModuleChange`'s is), an amendment and a
//!   reorder, a proposal as a hand-over, the fields a project added that may be set before Create,
//!   and the card's body, rows and length; and [`item_type_cards`] with [`item_type_commands`]
//!   (`itemTypeCards.ts`, and the judgements of `ipc/itemTypeCommands.ts` it asks) and
//!   [`job_cards`] (`jobCards.ts`, with `jobs/placement.ts`'s `runsOnOf`): the assistant's
//!   cards for item types and jobs, read and refused, never written. Held by
//!   `apps/shell/tests/ported/roles_discussion.rs` replaying
//!   `apps/shell/tests/fixtures/ported-roles-discussion.json` (recorded by
//!   `apps/desktop/src/main/shell/ported.rolesDiscussion.test.ts`).
//!
//! - [`assist_output`], [`assist_reply`], [`assist_drafts`], [`assist_cards`]: what an `assist`
//!   turn returned read through `AssistOutputSchema` (the gated `core-schemas-assist-rs`), the
//!   reply posted (`postAssistReply`: the message, questions, work proposals, then the cards, the
//!   module change, the proposed modules or the drafts, each refused with its reason where it
//!   cannot be offered), the change, module and draft cards read back with Apply and Publish's
//!   reads (`assist.ts`), and the person-only cards (`assistCards.ts`). What they call that is not
//!   ported yet is asked through `core::unported::Unported`. Held by
//!   `apps/shell/tests/ported/roles_assist_reply.rs` replaying `apps/shell/tests/fixtures/ported-roles-assist-reply.json`
//!   (recorded by `apps/desktop/src/main/shell/ported.rolesAssistReply.test.ts`).
//!
//! Each function is held to the TypeScript by `apps/shell/tests/ported/roles.rs` replaying
//! `apps/shell/tests/fixtures/ported-roles.json` (recorded by
//! `apps/desktop/src/main/shell/ported.roles.test.ts`), byte for byte in every stored column.
//!
//! Dark: nothing in production calls this yet. The backend still runs every role until W7's
//! flip.

pub mod answers;
pub mod architect;
pub mod assist;
pub mod assist_cards;
pub mod assist_deltas;
pub mod assist_drafts;
pub mod assist_output;
pub mod assist_reply;
pub mod briefed_chat;
pub mod cli_tool_cards;
pub mod conversation_thread;
pub mod conversation_view;
pub mod dependency_change;
pub mod discussion_apply;
pub mod discussion_cards;
pub mod discussion_proposals;
pub mod feature;
pub mod guards;
pub mod intake;
pub mod interpretation;
pub mod item_create;
pub mod item_dependencies;
pub mod item_type_cards;
pub mod item_type_commands;
pub mod job_cards;
pub mod module_change;
pub mod module_change_proposals;
pub mod module_manifest;
pub mod module_reads;
pub mod outputs;
pub mod pipeline_judgements;
pub mod pipeline_read;
pub mod posters;
pub mod prompts;
pub mod proposal;
pub mod reads;
pub mod refine;
pub mod refine_apply;
pub mod review_verdict;
pub mod scenario;
pub mod scenario_output;
pub mod spec_issues;
#[cfg(test)]
mod tests;
pub mod update_conflict_chat;

use serde_json::{Value, json};

use super::store::Thrown;

/// The role of the agent that runs EO itself (`SYSTEM_ROLE`, `@eo/core`'s `domain.ts`).
// recorded-literal: the constant SYSTEM_ROLE from @eo/core
pub const SYSTEM_ROLE: &str = "system";

/// What a gated port's error becomes: what the TypeScript would have thrown.
pub(crate) fn thrown(error: String) -> Thrown {
    Thrown(error)
}

/// `obj[key]` read off a JSON value, `undefined` (here `None`) where it has no such key.
pub(crate) fn field<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    value.as_object().and_then(|object| object.get(key))
}

/// `a === b` for two values a JSON document can hold, `undefined` being `None`.
pub(crate) fn same(left: Option<&Value>, right: Option<&Value>) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(Value::Number(a)), Some(Value::Number(b))) => a.as_f64() == b.as_f64(),
        (Some(a @ (Value::Null | Value::Bool(_) | Value::String(_))), Some(b)) => a == b,
        // Two objects or arrays are never `===` unless they are the same object, which two values
        // read apart never are.
        _ => false,
    }
}

/// A string field, where it holds one.
pub(crate) fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    field(value, key).and_then(Value::as_str)
}

/// `${value}` in a template literal: what `String(value)` writes.
pub(crate) fn template(value: Option<&Value>) -> String {
    match value {
        None => "undefined".to_owned(),
        Some(Value::Null) => "null".to_owned(),
        Some(Value::Bool(flag)) => flag.to_string(),
        Some(Value::Number(number)) => eo_js::number_to_string(number.as_f64().unwrap_or(f64::NAN)),
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| match item {
                Value::Null => String::new(),
                other => template(Some(other)),
            })
            .collect::<Vec<_>>()
            .join(","),
        Some(Value::Object(_)) => "[object Object]".to_owned(),
    }
}

/// `String(x)` of a number.
pub(crate) fn number(x: f64) -> String {
    eo_js::number_to_string(x)
}

/// `{ type: "agent", agentId }`, a comment's author.
pub(crate) fn agent_author(agent_id: &str) -> Value {
    json!({ "type": "agent", "agentId": agent_id })
}
