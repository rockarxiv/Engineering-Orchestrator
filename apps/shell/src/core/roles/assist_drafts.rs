//! Reading an assistant's cards back (`roles/assist.ts`): which comment is a change card, a module
//! card or a draft card, what each proposed, and what Apply and Publish read from it (EO-381,
//! EO-398, EO-399, EO-401, EO-418, EO-534, EO-814, EO-833).
//!
//! A card is found by its place among the last comments its run posted, the order
//! `postAssistReply` sets (`assist_reply`), and what it proposed is re-read from the run's answer
//! through `AssistOutputSchema` (`assist_output`), never from anything a panel kept: what is
//! applied or published is what was shown. Apply's one write is `module_change::apply_module_change`
//! (whose catalog writes are asked); Publish's graph is handed back, never saved here. The rest are
//! reads.
//!
//! Asked through [`Unported`](crate::core::unported::Unported): the staging area's
//! `resolveModuleChangeProposal` (W7d); `architect.ts`'s `validateDraft` and the publish helpers
//! `draftAgentBinder` (and each `agentFor` it returns), `withoutDraftSettings`,
//! `settledStepSettings`, `publishedStepInputs`, `draftStepResults`, `draftStepBrief`,
//! `settledTraversalLimit` (W7c's rest); and `listModuleVersions`. And, through the draft's
//! refusals and its posting (`assist_reply`), what those ask.

use std::collections::HashMap;

use serde_json::{Map, Value, json};

use crate::core::store::{Outcome, comments, runs};
use crate::core::unported::Deps;
use crate::ported::js::utf16_cmp;

use super::assist::{drafts_of, is_assist_proposal};
use super::assist_output::{
    ASSIST_OUTPUT, assist_output, get_module_by_slug, get_pipeline, item_ids_on_step, list_modules,
    list_steps_for_pipeline, listed, route_limits,
};
use super::assist_reply::{
    Destination, action_drafts, draft_destination, draft_refusal, joined, judged_against,
    render_assist_draft, save_proposed_modules,
};
use super::conversation_thread::{ConversationThread, output_of, thread_of};
use super::module_change::{ChangeCases, apply_module_change, canonical, same_manifest};
use super::module_reads::{get_module, list_module_tests};
use super::prompts::ASSIST_STEP;
use super::proposal::PROPOSAL_KIND;
use super::{field, same, template, text};

const SPEC_KEY: &str = "assist";
const MODULE_CHANGES_FIELD: &str = "moduleChanges";

fn id_of(value: &Value) -> String {
    template(field(value, "id"))
}

/// A comment's run id, `None` for `null`.
fn run_id_of(comment: &Value) -> Option<String> {
    match field(comment, "runId") {
        None | Some(Value::Null) => None,
        run_id => Some(template(run_id)),
    }
}

/// The thread handed in, or the conversation's read here.
fn held<'t, 's>(
    deps: Deps<'s>,
    conversation_id: &str,
    thread: Option<&'t ConversationThread<'s>>,
    owned: &'t mut Option<ConversationThread<'s>>,
) -> Outcome<&'t ConversationThread<'s>> {
    if let Some(thread) = thread {
        return Ok(thread);
    }
    Ok(owned.insert(thread_of(deps.store, conversation_id, None)?))
}

/// `listCommentsForItem(db, conversation.id).find((entry) => entry.id === commentId)`.
fn comment_on(deps: Deps<'_>, conversation: &Value, comment_id: &str) -> Outcome<Option<Value>> {
    Ok(
        comments::list_comments_for_item(deps.store, &id_of(conversation))?
            .into_iter()
            .find(|entry| text(entry, "id") == Some(comment_id)),
    )
}

/// `array.slice(-count)`: the last `count`, or all of them where there are fewer.
fn last_of<T: Copy>(items: &[T], count: usize) -> Vec<T> {
    items[items.len().saturating_sub(count)..].to_vec()
}

// ── A change to a module that exists (EO-418) ───────────────────────

/// `recordedChange(conversation, commentId)`: `(moduleId, proposalId, base)` as the room recorded
/// the card, or `None`.
fn recorded_change(
    conversation: &Value,
    comment_id: &str,
) -> Option<(String, Option<String>, Value)> {
    let scope = field(conversation, "spec").and_then(|spec| field(spec, SPEC_KEY))?;
    let changes = field(scope, MODULE_CHANGES_FIELD).filter(|changes| changes.is_object())?;
    let entry = field(changes, comment_id).filter(|entry| entry.is_object())?;
    let module_id = text(entry, "moduleId").filter(|id| !id.is_empty())?;
    let proposal_id = text(entry, "proposalId")
        .filter(|id| !id.is_empty())
        .map(str::to_owned);
    Some((module_id.to_owned(), proposal_id, entry.clone()))
}

/// `assistChangeOf(db, conversation, comment, thread?)`: the change a card proposed and what it
/// was drawn against, or `None` when the comment is not a change card.
fn assist_change_of(
    deps: Deps<'_>,
    conversation: &Value,
    comment: &Value,
    thread: Option<&ConversationThread<'_>>,
) -> Outcome<Option<(Value, Value)>> {
    if !is_assist_proposal(deps.store, comment, thread)? {
        return Ok(None);
    }
    let Some((module_id, proposal_id, base)) = recorded_change(conversation, &id_of(comment))
    else {
        return Ok(None);
    };
    let run_id = run_id_of(comment);
    let output = output_of(deps.store, run_id.as_deref(), ASSIST_OUTPUT, thread)?;
    if let Some(proposal_id) = proposal_id {
        let answered = output
            .as_ref()
            .and_then(|output| text(output, "changeProposalId"));
        let Some(run_id) = run_id.filter(|_| answered == Some(proposal_id.as_str())) else {
            return Ok(None);
        };
        let resolved = deps.ask(
            "resolveModuleChangeProposal",
            vec![
                json!(proposal_id),
                json!({ "itemId": field(conversation, "id").cloned().unwrap_or(Value::Null), "runId": run_id, "moduleId": module_id }),
            ],
        )?;
        if !field(&resolved, "ok").is_some_and(crate::ported::js::truthy) {
            return Ok(None);
        }
        let change = field(&resolved, "proposal")
            .and_then(|proposal| field(proposal, "change"))
            .cloned()
            .unwrap_or(Value::Null);
        return Ok(Some((change, base)));
    }
    let change = output
        .as_ref()
        .and_then(|output| field(output, "change"))
        .filter(|change| !change.is_null());
    Ok(match change {
        Some(change) if text(change, "moduleId") == Some(module_id.as_str()) => {
            Some((change.clone(), base))
        }
        _ => None,
    })
}

/// `assistModuleChangeFor(db, conversation, commentId)`: the change a card proposes, by the
/// card's id, or `None`.
pub fn assist_module_change_for(
    deps: Deps<'_>,
    conversation: &Value,
    comment_id: &str,
) -> Outcome<Option<Value>> {
    Ok(match comment_on(deps, conversation, comment_id)? {
        None => None,
        Some(comment) => {
            assist_change_of(deps, conversation, &comment, None)?.map(|(change, _)| change)
        }
    })
}

/// `isAssistModuleChangeCard(db, conversation, comment, thread?)`.
pub fn is_assist_module_change_card(
    deps: Deps<'_>,
    conversation: &Value,
    comment: &Value,
    thread: Option<&ConversationThread<'_>>,
) -> Outcome<bool> {
    Ok(assist_change_of(deps, conversation, comment, thread)?.is_some())
}

/// `assistModuleChangeCard(db, conversation, comment, thread?)`: `{ moduleId, applied,
/// describesSaved }`, or `None` for a comment that is not a change card.
pub fn assist_module_change_card(
    deps: Deps<'_>,
    conversation: &Value,
    comment: &Value,
    thread: Option<&ConversationThread<'_>>,
) -> Outcome<Option<Value>> {
    let Some((change, _)) = assist_change_of(deps, conversation, comment, thread)? else {
        return Ok(None);
    };
    let mut owned = None;
    let here = held(deps, &id_of(conversation), thread, &mut owned)?;
    let applied = here
        .under(&id_of(comment))
        .iter()
        .any(|entry| text(entry, "kind") == Some("approval"));
    let module_id = template(field(&change, "moduleId"));
    let module = get_module(deps.store, &module_id)?;
    let describes_saved = module.as_ref().is_some_and(|module| {
        field(module, "archivedAt") == Some(&Value::Null)
            && same(field(module, "code"), field(&change, "code"))
            && match field(&change, "manifest") {
                Some(Value::Null) => true,
                manifest => same_manifest(
                    field(module, "manifest").unwrap_or(&Value::Null),
                    &manifest.cloned().unwrap_or_else(eo_js::undefined_value),
                ),
            }
    });
    Ok(Some(json!({
        "moduleId": field(&change, "moduleId").cloned().unwrap_or(Value::Null),
        "applied": applied,
        "describesSaved": describes_saved,
    })))
}

/// `applyAssistModuleChange(db, conversation, commentId)`: what a change card proposed, saved —
/// the person having pressed Apply — or why nothing was.
pub fn apply_assist_module_change(
    deps: Deps<'_>,
    conversation: &Value,
    comment_id: &str,
) -> Outcome<Value> {
    let found = match comment_on(deps, conversation, comment_id)? {
        None => None,
        Some(comment) => assist_change_of(deps, conversation, &comment, None)?,
    };
    let Some((change, base)) = found else {
        return Ok(json!({ "ok": false, "reason": "That card is not a change to a module." }));
    };
    let Some(module) = get_module(deps.store, &template(field(&change, "moduleId")))? else {
        return Ok(json!({
            "ok": false,
            "reason": "That module no longer exists, so there is nothing to apply this to.",
        }));
    };
    if field(&module, "archivedAt") != Some(&Value::Null) {
        return Ok(json!({
            "ok": false,
            "reason": format!("{} has been deleted, so there is nothing to apply this to.", template(field(&module, "name"))),
        }));
    }
    let mut cases = Map::new();
    if let Some(tests) = field(&change, "tests") {
        cases.insert("tests".into(), tests.clone());
    }
    if let Some(remove) = field(&change, "removeTests") {
        cases.insert("removeTests".into(), remove.clone());
    }
    cases.insert("requireCases".into(), Value::Bool(true));
    apply_module_change(
        deps,
        &module,
        &change,
        Some(&base),
        &ChangeCases::of(Some(&Value::Object(cases))),
    )
}

// ── A module card (EO-398, EO-401) ──────────────────────────────────

/// `assistModuleCardModule(db, conversation, comment, thread?)`: the module a card proposed, as
/// its run wrote it.
fn assist_module_card_module(
    deps: Deps<'_>,
    conversation_id: &str,
    comment: &Value,
    thread: Option<&ConversationThread<'_>>,
) -> Outcome<Option<Value>> {
    if !is_assist_proposal(deps.store, comment, thread)? {
        return Ok(None);
    }
    let run_id = run_id_of(comment);
    let Some(output) = output_of(deps.store, run_id.as_deref(), ASSIST_OUTPUT, thread)? else {
        return Ok(None);
    };
    if field(&output, "draft").is_some_and(crate::ported::js::truthy) {
        return Ok(None);
    }
    let modules = listed(&output, "modules");
    if modules.is_empty() {
        return Ok(None);
    }
    let mut owned = None;
    let here = held(deps, conversation_id, thread, &mut owned)?;
    let said = here.agent_comments_of(run_id.as_deref());
    let cards = last_of(&said, modules.len());
    if cards.len() != modules.len()
        || cards
            .iter()
            .any(|card| text(card, "kind") != Some(PROPOSAL_KIND))
    {
        return Ok(None);
    }
    Ok(cards
        .iter()
        .position(|card| same(field(card, "id"), field(comment, "id")))
        .and_then(|index| modules.get(index))
        .cloned())
}

/// `assistModuleCardSlug(db, conversation, comment, thread?)`.
pub fn assist_module_card_slug(
    deps: Deps<'_>,
    conversation: &Value,
    comment: &Value,
    thread: Option<&ConversationThread<'_>>,
) -> Outcome<Option<Value>> {
    Ok(
        assist_module_card_module(deps, &id_of(conversation), comment, thread)?
            .and_then(|module| field(&module, "slug").cloned())
            .filter(|slug| !slug.is_null()),
    )
}

/// `said(module)`: what a card says about a module — its code, manifest and cases.
fn said(module: &Value) -> String {
    let cases: Vec<Value> = listed(module, "tests")
        .iter()
        .map(|test| {
            json!([
                field(test, "description").cloned().unwrap_or(Value::Null),
                field(test, "source").cloned().unwrap_or(Value::Null)
            ])
        })
        .collect();
    canonical(
        &json!([
            field(module, "code").cloned().unwrap_or(Value::Null),
            field(module, "manifest").cloned().unwrap_or(Value::Null),
            cases
        ]),
        false,
    )
}

/// `postedAfter(entry, than)`: by the stamp, and by the id within one millisecond.
fn posted_after(entry: &Value, than: &Value) -> bool {
    let at = |comment: &Value| {
        field(comment, "createdAt")
            .and_then(Value::as_f64)
            .unwrap_or(f64::NAN)
    };
    at(entry) > at(than)
        || (at(entry) == at(than)
            && utf16_cmp(
                text(entry, "id").unwrap_or_default(),
                text(than, "id").unwrap_or_default(),
            ) == std::cmp::Ordering::Greater)
}

/// `assistModuleCardReplaced(db, conversation, comment, thread?)`: `"below"`, `"elsewhere"`, or
/// `None` while the card still describes the module the catalog holds.
pub fn assist_module_card_replaced(
    deps: Deps<'_>,
    conversation: &Value,
    comment: &Value,
    thread: Option<&ConversationThread<'_>>,
) -> Outcome<Option<&'static str>> {
    let conversation_id = id_of(conversation);
    let Some(mine) = assist_module_card_module(deps, &conversation_id, comment, thread)? else {
        return Ok(None);
    };
    let slug = field(&mine, "slug");
    let mut owned = None;
    let here = held(deps, &conversation_id, thread, &mut owned)?;
    for entry in here
        .comments
        .iter()
        .filter(|entry| text(entry, "authorType") == Some("agent") && posted_after(entry, comment))
    {
        let theirs = match assist_module_card_module(deps, &conversation_id, entry, Some(here))? {
            Some(module) => Some(module),
            None => draft_card_module(deps, &conversation_id, entry, slug, Some(here))?,
        };
        if let Some(theirs) = theirs
            && same(field(&theirs, "slug"), slug)
            && said(&theirs) != said(&mine)
        {
            return Ok(Some("below"));
        }
    }

    let Some(held_module) = get_module_by_slug(deps.store, &template(slug))? else {
        return Ok(None);
    };
    if field(&held_module, "archivedAt") != Some(&Value::Null) {
        return Ok(None);
    }
    let manifest =
        |module: &Value| canonical(field(module, "manifest").unwrap_or(&Value::Null), false);
    if !same(field(&held_module, "code"), field(&mine, "code"))
        || manifest(&held_module) != manifest(&mine)
    {
        return Ok(Some("elsewhere"));
    }
    Ok(
        corrected_in_another_chat(deps, &conversation_id, comment, &held_module, &mine)?
            .then_some("elsewhere"),
    )
}

/// `cases(tests)`: each case's canonical pair, sorted, as one canonical list.
fn cases(tests: &[Value]) -> String {
    let mut pairs: Vec<String> = tests
        .iter()
        .map(|test| {
            canonical(
                &json!([
                    field(test, "description").cloned().unwrap_or(Value::Null),
                    field(test, "source").cloned().unwrap_or(Value::Null)
                ]),
                false,
            )
        })
        .collect();
    pairs.sort_by(|a, b| utf16_cmp(a, b));
    canonical(&json!(pairs), false)
}

/// `correctedInAnotherChat(...)`: whether the newest card since, in another chat, for this slug
/// says something this card did not.
fn corrected_in_another_chat(
    deps: Deps<'_>,
    conversation_id: &str,
    comment: &Value,
    held_module: &Value,
    mine: &Value,
) -> Outcome<bool> {
    let held_tests = list_module_tests(deps.store, &id_of(held_module))?;
    if cases(&held_tests) == cases(listed(mine, "tests")) {
        return Ok(false);
    }
    let slug = field(mine, "slug");
    let mut newest: Option<(Value, Value)> = None;
    for other in item_ids_on_step(deps.store, ASSIST_STEP)? {
        if other == conversation_id {
            continue;
        }
        let their_thread = thread_of(deps.store, &other, None)?;
        for entry in &their_thread.comments {
            if text(entry, "authorType") != Some("agent")
                || text(entry, "kind") != Some(PROPOSAL_KIND)
                || !posted_after(entry, comment)
            {
                continue;
            }
            if let Some((card, _)) = &newest
                && !posted_after(entry, card)
            {
                continue;
            }
            let theirs = match assist_module_card_module(deps, &other, entry, Some(&their_thread))?
            {
                Some(module) => Some(module),
                None => draft_card_module(deps, &other, entry, slug, Some(&their_thread))?,
            };
            if let Some(theirs) = theirs
                && same(field(&theirs, "slug"), slug)
            {
                newest = Some((entry.clone(), theirs));
            }
        }
    }
    Ok(newest.is_some_and(|(_, module)| said(&module) != said(mine)))
}

/// `draftCardModule(db, conversation, comment, slug, thread?)`: the module of this slug a draft
/// card carries, the last listed.
fn draft_card_module(
    deps: Deps<'_>,
    conversation_id: &str,
    comment: &Value,
    slug: Option<&Value>,
    thread: Option<&ConversationThread<'_>>,
) -> Outcome<Option<Value>> {
    let mut owned = None;
    let here = held(deps, conversation_id, thread, &mut owned)?;
    let Some(run_id) = run_id_of(comment) else {
        return Ok(None);
    };
    if !is_assist_draft_card(deps, conversation_id, &id_of(comment), Some(here))? {
        return Ok(None);
    }
    Ok(here
        .output(Some(&run_id), ASSIST_OUTPUT)?
        .and_then(|output| {
            listed(&output, "modules")
                .iter()
                .rfind(|module| same(field(module, "slug"), slug))
                .cloned()
        }))
}

// ── A draft card (EO-381, EO-534) ───────────────────────────────────

/// `isAssistDraftCard(db, conversation, commentId, thread?)`.
pub fn is_assist_draft_card(
    deps: Deps<'_>,
    conversation_id: &str,
    comment_id: &str,
    thread: Option<&ConversationThread<'_>>,
) -> Outcome<bool> {
    let mut owned = None;
    let here = held(deps, conversation_id, thread, &mut owned)?;
    let Some(comment) = here.find(comment_id) else {
        return Ok(false);
    };
    if !is_assist_proposal(deps.store, comment, Some(here))? {
        return Ok(false);
    }
    Ok(assist_draft_slot(deps, conversation_id, comment, Some(here))?.is_some())
}

/// `assistDraftSlot(db, conversation, comment, thread?)`: `{ draft, index, output }`, which of
/// its turn's drafts a comment is the card for.
pub fn assist_draft_slot(
    deps: Deps<'_>,
    conversation_id: &str,
    comment: &Value,
    thread: Option<&ConversationThread<'_>>,
) -> Outcome<Option<Value>> {
    let Some(run_id) = run_id_of(comment) else {
        return Ok(None);
    };
    let Some(output) = output_of(deps.store, Some(&run_id), ASSIST_OUTPUT, thread)? else {
        return Ok(None);
    };
    let drafts = drafts_of(&output);
    if drafts.is_empty() {
        return Ok(None);
    }
    let mut owned = None;
    let here = held(deps, conversation_id, thread, &mut owned)?;
    let said = here.agent_comments_of(Some(&run_id));
    let before_cards: &[&Value] = if listed(&output, "cards").is_empty() {
        &said
    } else {
        &said[..said.len().saturating_sub(1)]
    };
    let slots = last_of(before_cards, drafts.len());
    if slots.len() != drafts.len() {
        return Ok(None);
    }
    let Some(index) = slots
        .iter()
        .position(|entry| same(field(entry, "id"), field(comment, "id")))
    else {
        return Ok(None);
    };
    Ok(drafts
        .get(index)
        .map(|draft| json!({ "draft": draft, "index": index, "output": output })))
}

/// `readAssistDraft(db, conversation, commentId)`: the structured graph behind a draft comment,
/// for a person to publish, or why there is none.
pub fn read_assist_draft(deps: Deps<'_>, conversation: &Value, comment_id: &str) -> Outcome<Value> {
    let comment = comment_on(deps, conversation, comment_id)?;
    let comment = match comment {
        Some(comment) if is_assist_proposal(deps.store, &comment, None)? => comment,
        _ => {
            return Ok(json!({
                "ok": false,
                "reason": "That is not a draft, so there is nothing to publish.",
            }));
        }
    };
    let run_id = text(&comment, "runId").filter(|id| !id.is_empty());
    let run = match run_id {
        Some(run_id) => runs::get_run(deps.store, run_id)?,
        None => None,
    };
    let result = run
        .as_ref()
        .and_then(|run| field(run, "result"))
        .cloned()
        .unwrap_or(Value::Null);
    let parsed = core_execution_rs::port::parsed_result_of(result).map_err(super::thrown)?;
    let output = assist_output(&parsed);
    let Some(output) =
        output.filter(|output| field(output, "draft").is_some_and(crate::ported::js::truthy))
    else {
        return Ok(json!({
            "ok": false,
            "reason": "The run behind this draft no longer has a readable result.",
        }));
    };
    let Some(slot) = assist_draft_slot(deps, &id_of(conversation), &comment, None)? else {
        return Ok(json!({
            "ok": false,
            "reason": "That card is a proposal rather than a pipeline draft.",
        }));
    };
    let draft = field(&slot, "draft").cloned().unwrap_or(Value::Null);
    read_draft_of_turn(
        deps,
        conversation,
        run_id_of(&comment).as_deref(),
        &output,
        &draft,
    )
}

/// `readDraftOfTurn(db, conversation, runId, output, draft)`: the draft as Publish reads it,
/// judged as a card already posted.
fn read_draft_of_turn(
    deps: Deps<'_>,
    conversation: &Value,
    run_id: Option<&str>,
    output: &Value,
    draft: &Value,
) -> Outcome<Value> {
    let modules = listed(output, "modules");
    let destination = draft_destination(deps, conversation, run_id, draft)?;
    match &destination {
        Destination::Refused(reason) => return Ok(json!({ "ok": false, "reason": reason })),
        Destination::Nowhere => {
            return Ok(json!({
                "ok": false,
                "reason": "That draft was not raised on a pipeline's board, so there is nothing here to publish it against.",
            }));
        }
        _ => {}
    }
    if let Some(refused) = draft_refusal(deps, conversation, &destination, draft, modules, true)? {
        return Ok(json!({ "ok": false, "reason": refused }));
    }
    let actions = action_drafts(output)?;
    let problems = deps.ask(
        "validateDraft",
        vec![
            json!(judged_against(&destination)),
            draft.clone(),
            Value::Array(modules.to_vec()),
            json!({ "unapprovedModulesAsPresent": true, "actions": actions }),
        ],
    )?;
    let errors: Vec<Value> = problems
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter(|problem| text(problem, "severity") == Some("error"))
        .map(|problem| field(problem, "message").cloned().unwrap_or(Value::Null))
        .collect();
    if !errors.is_empty() {
        return Ok(json!({
            "ok": false,
            "reason": format!("This draft no longer fits the pipeline as it stands: {}", joined(&errors, " ")),
        }));
    }
    let (pipeline_id, new_name) = match &destination {
        Destination::Existing(pipeline_id) => (json!(pipeline_id), Value::Null),
        Destination::New(name) => (Value::Null, json!(name)),
        _ => (Value::Null, Value::Null),
    };
    Ok(json!({
        "ok": true,
        "pipelineId": pipeline_id,
        "newPipelineName": new_name,
        "draft": draft,
        "modules": modules,
        "waiting": draft_waiting_modules(deps, draft, modules)?,
        "actions": actions,
    }))
}

/// `draftWaitingModules(db, draft, proposed)`: the modules a draft cannot be published without
/// yet, as `AssistWaitingModule`.
fn draft_waiting_modules(deps: Deps<'_>, draft: &Value, proposed: &[Value]) -> Outcome<Value> {
    let catalog = list_modules(deps.store)?;
    let mut by_slug: HashMap<String, &Value> = HashMap::new();
    let mut by_id: HashMap<String, &Value> = HashMap::new();
    for module in &catalog {
        by_slug.insert(template(field(module, "slug")), module);
        by_id.insert(id_of(module), module);
    }
    let mut waiting = Map::new();
    for module in proposed {
        let slug = template(field(module, "slug"));
        let saved = by_slug.get(&slug).copied();
        match saved {
            Some(saved) if field(saved, "archivedAt") == Some(&Value::Null) => {
                if field(saved, "approvedAt") == Some(&Value::Null) {
                    waiting.insert(
                        slug,
                        json!({
                            "id": field(saved, "id").cloned().unwrap_or(Value::Null),
                            "slug": field(saved, "slug").cloned().unwrap_or(Value::Null),
                            "name": field(saved, "name").cloned().unwrap_or(Value::Null),
                            "state": "unapproved",
                        }),
                    );
                }
            }
            saved => {
                let name = match saved.and_then(|saved| field(saved, "name")) {
                    None | Some(Value::Null) => field(module, "name").cloned(),
                    name => name.cloned(),
                };
                waiting.insert(
                    slug,
                    json!({
                        "id": saved.and_then(|saved| field(saved, "id")).cloned().unwrap_or(Value::Null),
                        "slug": field(module, "slug").cloned().unwrap_or(Value::Null),
                        "name": name.unwrap_or(Value::Null),
                        "state": "gone",
                    }),
                );
            }
        }
    }
    let proposed_slugs: Vec<String> = proposed
        .iter()
        .map(|module| template(field(module, "slug")))
        .collect();
    for step in listed(draft, "steps") {
        let entry_action = match field(step, "entryAction") {
            None | Some(Value::Null) => continue,
            action => template(action),
        };
        if text(step, "type") != Some("module") || proposed_slugs.contains(&entry_action) {
            continue;
        }
        let Some(named) = by_id.get(&entry_action).copied() else {
            continue;
        };
        if field(named, "archivedAt") != Some(&Value::Null)
            || field(named, "approvedAt") != Some(&Value::Null)
        {
            continue;
        }
        let versions = deps.ask("listModuleVersions", vec![json!(id_of(named))])?;
        if versions
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .any(|version| field(version, "approved").is_some_and(crate::ported::js::truthy))
        {
            continue;
        }
        waiting.insert(
            template(field(named, "slug")),
            json!({
                "id": field(named, "id").cloned().unwrap_or(Value::Null),
                "slug": field(named, "slug").cloned().unwrap_or(Value::Null),
                "name": field(named, "name").cloned().unwrap_or(Value::Null),
                "state": "unapproved",
            }),
        );
    }
    Ok(Value::Array(
        waiting.into_iter().map(|(_, entry)| entry).collect(),
    ))
}

// ── The graph a person publishes ────────────────────────────────────

/// `assistDraftForPublish(db, conversation, commentId)`: a draft raised here, as the graph
/// `pipeline:save` takes.
pub fn assist_draft_for_publish(
    deps: Deps<'_>,
    conversation: &Value,
    comment_id: &str,
) -> Outcome<Value> {
    let read = read_assist_draft(deps, conversation, comment_id)?;
    publishable_graph_of(deps, read)
}

/// `assistTurnDraftAsPosted(db, conversation, runId, output)`: the graph a turn's draft would be
/// published as once its card is posted, or `None` where posting would offer no card of it. It
/// asks the catalog's writes, as posting does.
pub fn assist_turn_draft_as_posted(
    deps: Deps<'_>,
    conversation: &Value,
    run_id: &str,
    output: &Value,
) -> Outcome<Option<Value>> {
    let Some(draft) = field(output, "draft") else {
        return Ok(None);
    };
    if render_assist_draft(deps, conversation, output, draft, run_id)?.is_err() {
        return Ok(None);
    }
    if save_proposed_modules(deps, listed(output, "modules"), "draft")?
        .0
        .is_some()
    {
        return Ok(None);
    }
    let read = read_draft_of_turn(deps, conversation, Some(run_id), output, draft)?;
    publishable_graph_of(deps, read).map(Some)
}

/// The value of a field an object spread carries over, `undefined` (absent) left out.
fn put(object: &mut Map<String, Value>, key: &str, value: Option<Value>) {
    match value {
        Some(value) => {
            object.insert(key.to_owned(), value);
        }
        None => {
            object.shift_remove(key);
        }
    }
}

/// An unported answer that may be `undefined`: absent.
fn answer(value: Value) -> Option<Value> {
    (!crate::core::unported::is_undefined(&value)).then_some(value)
}

/// `publishableGraphOf(db, read)`.
fn publishable_graph_of(deps: Deps<'_>, read: Value) -> Outcome<Value> {
    if field(&read, "ok") != Some(&Value::Bool(true)) {
        return Ok(read);
    }
    let store = deps.store;
    let catalog = list_modules(store)?;
    let mut by_slug: HashMap<String, &Value> = HashMap::new();
    for module in &catalog {
        by_slug.insert(template(field(module, "slug")), module);
    }
    let read_pipeline = text(&read, "pipelineId").map(str::to_owned);
    let pipeline_id = read_pipeline.clone().unwrap_or_default();
    let mut before: HashMap<String, Value> = HashMap::new();
    let mut limits: HashMap<String, Value> = HashMap::new();
    if let Some(read_pipeline) = &read_pipeline {
        for step in list_steps_for_pipeline(store, read_pipeline)? {
            before.insert(id_of(&step), step);
        }
        for (from, result, limit) in route_limits(store, read_pipeline)? {
            limits.insert(
                format!("{}\u{0}{}", template(Some(&from)), template(Some(&result))),
                limit,
            );
        }
    }
    let modules = listed(&read, "modules");
    let proposed_slugs: Vec<String> = modules
        .iter()
        .map(|module| template(field(module, "slug")))
        .collect();
    let draft = field(&read, "draft").cloned().unwrap_or(Value::Null);
    let routes = listed(&draft, "routes");

    deps.ask("draftAgentBinder", vec![json!(pipeline_id)])?;

    let mut steps = Vec::new();
    for draft_step in listed(&draft, "steps") {
        let stripped = deps.ask("withoutDraftSettings", vec![draft_step.clone()])?;
        let mut step = match stripped {
            Value::Object(fields) => fields,
            _ => Map::new(),
        };
        let agent = step.shift_remove("agent");
        let step_type = step.get("type").cloned();
        let entry_action = match step.get("entryAction") {
            Some(Value::String(action))
                if step_type.as_ref().and_then(Value::as_str) == Some("module")
                    && proposed_slugs.contains(action) =>
            {
                Some(
                    by_slug
                        .get(action)
                        .and_then(|module| field(module, "id"))
                        .cloned()
                        .unwrap_or_else(|| json!(action)),
                )
            }
            other => other.cloned(),
        };
        let existing = step
            .get("id")
            .and_then(|id| before.get(&template(Some(id))));
        let settled = deps.ask(
            "settledStepSettings",
            vec![draft_step.clone(), existing.cloned().unwrap_or(Value::Null)],
        )?;
        let mut bound = Map::new();
        bound.insert("type".into(), step_type.clone().unwrap_or(Value::Null));
        if let Some(agent) = agent {
            bound.insert("agent".into(), agent);
        }
        let agent_id = deps.ask("agentFor", vec![Value::Object(bound)])?;

        let mut published = step.clone();
        put(&mut published, "agentId", answer(agent_id));
        put(&mut published, "entryAction", entry_action.clone());
        published.insert("pipelineId".into(), json!(pipeline_id));
        if let Value::Object(settled) = &settled {
            for (key, value) in settled {
                published.insert(key.clone(), value.clone());
            }
        }
        let mut runs = Map::new();
        runs.insert("type".into(), step_type.unwrap_or(Value::Null));
        if let Some(entry_action) = &entry_action {
            runs.insert("entryAction".into(), entry_action.clone());
        }
        let inputs = deps.ask(
            "publishedStepInputs",
            vec![
                Value::Object(runs),
                field(&settled, "inputs").cloned().unwrap_or(Value::Null),
                Value::Array(catalog.clone()),
                json!([]),
            ],
        )?;
        put(&mut published, "inputs", answer(inputs));
        let declared = existing
            .and_then(|existing| field(existing, "results"))
            .filter(|results| !results.is_null())
            .cloned()
            .unwrap_or_else(|| json!([]));
        let results = deps.ask(
            "draftStepResults",
            vec![
                Value::Object(step.clone()),
                Value::Array(routes.to_vec()),
                declared,
            ],
        )?;
        put(&mut published, "results", answer(results));
        published.insert("moduleVersion".into(), Value::Null);
        let brief = deps.ask(
            "draftStepBrief",
            vec![draft_step.clone(), existing.cloned().unwrap_or(Value::Null)],
        )?;
        put(&mut published, "brief", answer(brief));
        steps.push(Value::Object(published));
    }

    let mut published_routes = Vec::new();
    for route in routes {
        let mut route = match route {
            Value::Object(fields) => fields.clone(),
            _ => Map::new(),
        };
        route.shift_remove("requiresComment");
        let key = format!(
            "{}\u{0}{}",
            template(route.get("fromStepId")),
            template(route.get("resultKey"))
        );
        let mut out = route.clone();
        out.insert("id".into(), json!(store.new_id()));
        out.insert("pipelineId".into(), json!(pipeline_id));
        let limit = deps.ask(
            "settledTraversalLimit",
            vec![
                Value::Object(route),
                limits.get(&key).cloned().unwrap_or(Value::Null),
            ],
        )?;
        put(&mut out, "traversalLimit", answer(limit));
        published_routes.push(Value::Object(out));
    }

    let rename = match (&read_pipeline, field(&draft, "name")) {
        (Some(read_pipeline), Some(name)) => {
            let current = get_pipeline(store, read_pipeline)?;
            if same(
                Some(name),
                current
                    .as_ref()
                    .and_then(|pipeline| field(pipeline, "name")),
            ) {
                Value::Null
            } else {
                name.clone()
            }
        }
        _ => Value::Null,
    };
    let mut graph = Map::new();
    graph.insert("ok".into(), Value::Bool(true));
    graph.insert(
        "pipelineId".into(),
        field(&read, "pipelineId").cloned().unwrap_or(Value::Null),
    );
    graph.insert(
        "newPipelineName".into(),
        field(&read, "newPipelineName")
            .cloned()
            .unwrap_or(Value::Null),
    );
    graph.insert("steps".into(), Value::Array(steps));
    graph.insert("routes".into(), Value::Array(published_routes));
    graph.insert(
        "entryStepId".into(),
        field(&draft, "entryStepId").cloned().unwrap_or(Value::Null),
    );
    graph.insert(
        "waiting".into(),
        field(&read, "waiting").cloned().unwrap_or(Value::Null),
    );
    graph.insert(
        "actions".into(),
        field(&read, "actions").cloned().unwrap_or(Value::Null),
    );
    graph.insert("rename".into(), rename);
    let or = |key: &str, fallback: Value| match field(&draft, key) {
        None | Some(Value::Null) => fallback,
        Some(value) => value.clone(),
    };
    graph.insert("icon".into(), or("icon", Value::Null));
    graph.insert("templateStepIds".into(), or("templateStepIds", json!({})));
    graph.insert("restoredFrom".into(), or("restoredFrom", Value::Null));
    if let Some(rules) = field(&draft, "entryRules") {
        graph.insert("entryRules".into(), rules.clone());
    }
    Ok(Value::Object(graph))
}

/// `modulesWaitingReason(waiting)`: why Publish is waiting on a draft's modules, naming each.
pub fn modules_waiting_reason(waiting: &[Value]) -> String {
    let named = |modules: &[&Value]| {
        modules
            .iter()
            .map(|module| format!("\"{}\"", template(field(module, "name"))))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let unapproved: Vec<&Value> = waiting
        .iter()
        .filter(|module| text(module, "state") == Some("unapproved"))
        .collect();
    let missing: Vec<&Value> = waiting
        .iter()
        .filter(|module| text(module, "state") == Some("gone"))
        .collect();
    let mut sentences = Vec::new();
    if !unapproved.is_empty() {
        let one = unapproved.len() == 1;
        sentences.push(format!(
            "Publish is waiting on {}, which {} not been approved. \
             A module runs only once a person has read it and approved it — approving runs its tests, and every one has to pass. \
             Approve {} in Settings → Modules, then publish.",
            named(&unapproved),
            if one { "has" } else { "have" },
            if one { "it" } else { "them" }
        ));
    }
    if !missing.is_empty() {
        sentences.push(format!(
            "{} {} no longer in the module catalog, so this draft cannot be published. Ask for it again.",
            named(&missing),
            if missing.len() == 1 { "is" } else { "are" }
        ));
    }
    sentences.join(" ")
}
