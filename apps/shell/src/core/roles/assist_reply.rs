//! What an `assist` turn came back with, posted (`roles/assist.ts`'s `postAssistReply`, EO-381,
//! EO-398, EO-418, EO-521, EO-534): the message, the questions, the work proposals, then the
//! cards, the module change, the proposed modules, or the drafts with what stops each.
//!
//! Every comment is the store's write ([`comments::post_comment`]), and so is the room's record of
//! a change card in `items.spec` (`updateItem`'s statement, as `scenario.rs` writes it). Nothing
//! here moves an item (invariant 1) or rewrites a run's events (invariant 3). A draft, a change, a
//! card or a module that cannot be offered is a rejection carrying the reason (invariant 8); a
//! draft over a pipeline this turn did not read is refused from the turn's own log, not its
//! account of itself (invariant 5).
//!
//! What is not ported is asked through [`Unported`](crate::core::unported::Unported):
//! `discussion.ts`'s `renderProposal` and `architect.ts`'s `renderDraft` (W7c's rest); the
//! staging area's `drawReferencedModuleChange` (W7d); the module catalog's writes (`saveModule`,
//! `addModuleTests`, `putModuleTests`) with `saveProposedModules`' own transaction, and
//! `moduleTestsWouldChange`; the pipeline reads with an organisation's or a version's rules in
//! them (`listPipelines`, `pipelineVersionByNumber`, `versionSnapshot`); the project a chat's
//! pipeline is judged on (`chatPipelineProjectId`, `activeProjectId`); a project's workspaces
//! (`projectWorkspaceList`, `getWorkspace`); and what the installation's registry declares a
//! builtin takes (`builtinInputs`).

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value, json};

use crate::core::store::{Outcome, Store, Thrown, comments, items, refuse, run_events, runs};
use crate::core::unported::Deps;

use super::architect::{holding_phrase, item_counts};
use super::assist::{assist_board_for, drafts_of};
use super::assist_cards::post_assist_cards;
use super::assist_output::{
    assist_output, get_module_by_slug, get_pipeline, get_step, list_modules,
    list_steps_for_pipeline, listed,
};
use super::module_change::{ChangeCases, canonical, draw_module_change};
use super::module_reads::{get_module, list_module_tests};
use super::pipeline_read::{
    PIPELINE_GRAPH_TOOL, PIPELINE_READ_SERVER, SCREEN_TOOL, pipeline_read_verdict,
};
use super::proposal::PROPOSAL_KIND;
use super::{field, number, same, template, text};

/// The room's own object in `items.spec` (`ASSIST_SETTINGS_KEY`).
const SPEC_KEY: &str = "assist";
/// Where a change card's record is kept, by card id (EO-418).
const MODULE_CHANGES_FIELD: &str = "moduleChanges";
/// `ITEM_WORKSPACE`.
// recorded-literal: the constant ITEM_WORKSPACE from @eo/core
pub(crate) const ITEM_WORKSPACE: &str = "item";
/// `NO_WORKSPACE` (`NONE_KIND`).
// recorded-literal: the constant NO_WORKSPACE from @eo/core
pub(crate) const NO_WORKSPACE: &str = "none";
/// `NOT_YET_CREATED`: the pipeline id a draft for a pipeline that does not exist yet is judged
/// against.
pub(crate) const NOT_YET_CREATED: &str = "";

fn id_of(value: &Value) -> String {
    template(field(value, "id"))
}

/// A field that is there and not `undefined` (`!== undefined`).
fn given<'v>(value: &'v Value, key: &str) -> Option<&'v Value> {
    field(value, key)
}

/// `{ ...value }`: an object's own enumerable properties, which for a string or an array are its
/// indices, and for anything else none.
fn spread(value: Option<&Value>) -> Map<String, Value> {
    match value {
        Some(Value::Object(object)) => object.clone(),
        Some(Value::Array(items)) => items
            .iter()
            .enumerate()
            .map(|(index, item)| (index.to_string(), item.clone()))
            .collect(),
        Some(Value::String(text)) => text
            .encode_utf16()
            .enumerate()
            .map(|(index, unit)| {
                (
                    index.to_string(),
                    Value::String(String::from_utf16_lossy(&[unit])),
                )
            })
            .collect(),
        _ => Map::new(),
    }
}

/// An object, as `stored && typeof stored === "object" && !Array.isArray(stored)` keeps one.
fn object_of(value: Option<&Value>) -> Map<String, Value> {
    match value {
        Some(Value::Object(object)) => object.clone(),
        _ => Map::new(),
    }
}

/// `array.join(separator)`: `null` written as nothing.
pub(crate) fn joined(items: &[Value], separator: &str) -> String {
    items
        .iter()
        .map(|item| match item {
            Value::Null => String::new(),
            other => template(Some(other)),
        })
        .collect::<Vec<_>>()
        .join(separator)
}

/// Whether a key is an array index, which JavaScript lists before an object's other keys.
fn is_array_index(key: &str) -> bool {
    key == "0"
        || (!key.starts_with('0')
            && key.bytes().all(|byte| byte.is_ascii_digit())
            && key
                .parse::<u64>()
                .is_ok_and(|index| index < u64::from(u32::MAX)))
}

/// `Object.keys(object)`, in JavaScript's order.
pub(crate) fn js_keys(object: &Map<String, Value>) -> Vec<String> {
    let mut indices: Vec<(u64, String)> = object
        .keys()
        .filter(|key| is_array_index(key))
        .map(|key| (key.parse::<u64>().unwrap_or_default(), key.clone()))
        .collect();
    indices.sort();
    let mut keys: Vec<String> = indices.into_iter().map(|(_, key)| key).collect();
    keys.extend(object.keys().filter(|key| !is_array_index(key)).cloned());
    keys
}

/// What `Object.prototype` holds, which `name in object` finds on any object.
const PROTOTYPE: [&str; 12] = [
    "constructor",
    "__defineGetter__",
    "__defineSetter__",
    "hasOwnProperty",
    "__lookupGetter__",
    "__lookupSetter__",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "toString",
    "valueOf",
    "__proto__",
    "toLocaleString",
];

/// `name in object`, which throws where the object is not one.
fn has_in(object: Option<&Value>, name: &str) -> Outcome<bool> {
    match object {
        Some(Value::Object(fields)) => Ok(fields.contains_key(name) || PROTOTYPE.contains(&name)),
        Some(Value::Array(items)) => Ok(name == "length"
            || PROTOTYPE.contains(&name)
            || name.parse::<usize>().is_ok_and(|index| index < items.len())),
        other => Err(Thrown(format!(
            "Cannot use 'in' operator to search for '{name}' in {}",
            template(other)
        ))),
    }
}

/// `text.trim().toLowerCase()`.
fn folded(text: &str) -> String {
    text.trim_matches(eo_js::is_js_whitespace).to_lowercase()
}

// ── Posting ─────────────────────────────────────────────────────────

/// A comment input on this conversation and run, as the agent, mentioning nobody.
fn agent_comment(
    conversation: &Value,
    agent_id: &str,
    run_id: &str,
    kind: &str,
    body: String,
    initiation_id: Option<&Value>,
) -> Map<String, Value> {
    let mut input = Map::new();
    input.insert(
        "itemId".into(),
        field(conversation, "id").cloned().unwrap_or(Value::Null),
    );
    input.insert("runId".into(), json!(run_id));
    input.insert(
        "author".into(),
        json!({ "type": "agent", "agentId": agent_id }),
    );
    input.insert("kind".into(), json!(kind));
    input.insert("body".into(), Value::String(body));
    if let Some(initiation_id) = initiation_id {
        input.insert("parentId".into(), initiation_id.clone());
    }
    input.insert("parseBodyMentions".into(), Value::Bool(false));
    input
}

fn post(store: &Store, input: Map<String, Value>) -> Outcome<Value> {
    comments::post_comment(store, &Value::Object(input))
}

/// `postDiscussionQuestions(db, conversation, agentId, runId, questions)`: each a top-level
/// question, its `why` on its own line, its options the card's.
fn post_discussion_questions(
    store: &Store,
    conversation: &Value,
    agent_id: &str,
    run_id: &str,
    questions: &[Value],
) -> Outcome<()> {
    for question in questions {
        let mut input = Map::new();
        input.insert(
            "itemId".into(),
            field(conversation, "id").cloned().unwrap_or(Value::Null),
        );
        input.insert("runId".into(), json!(run_id));
        input.insert(
            "author".into(),
            json!({ "type": "agent", "agentId": agent_id }),
        );
        input.insert("kind".into(), json!("question"));
        input.insert("parseBodyMentions".into(), Value::Bool(false));
        input.insert("parentId".into(), Value::Null);
        input.insert(
            "body".into(),
            Value::String(format!(
                "{}\n\n_{}_",
                template(field(question, "question")),
                template(field(question, "why"))
            )),
        );
        let options = field(question, "options")
            .filter(|options| options.as_array().is_some_and(|listed| !listed.is_empty()))
            .cloned()
            .unwrap_or(Value::Null);
        input.insert("options".into(), options);
        post(store, input)?;
    }
    Ok(())
}

/// `postAssistReply(db, conversation, agentId, runId, parsedResult)`: `{ modulesSaved,
/// draftCardIds? }`.
pub fn post_assist_reply(
    deps: Deps<'_>,
    conversation: &Value,
    agent_id: &str,
    run_id: &str,
    parsed_result: &Value,
) -> Outcome<Value> {
    let store = deps.store;
    let Some(output) = assist_output(parsed_result) else {
        return Ok(json!({ "modulesSaved": false }));
    };
    // `getRun(db, runId)?.initiationId`: `undefined` where there is no run.
    let initiation = runs::get_run(store, run_id)?
        .map(|run| field(&run, "initiationId").cloned().unwrap_or(Value::Null));
    let initiation = initiation.as_ref();

    post(
        store,
        agent_comment(
            conversation,
            agent_id,
            run_id,
            "note",
            template(field(&output, "message")),
            initiation,
        ),
    )?;

    post_discussion_questions(
        store,
        conversation,
        agent_id,
        run_id,
        listed(&output, "questions"),
    )?;

    for proposal in listed(&output, "proposals") {
        let rendered = deps.ask(
            "renderProposal",
            vec![conversation.clone(), proposal.clone()],
        )?;
        let ok = field(&rendered, "ok").is_some_and(crate::ported::js::truthy);
        post(
            store,
            agent_comment(
                conversation,
                agent_id,
                run_id,
                if ok { PROPOSAL_KIND } else { "rejection" },
                template(field(&rendered, if ok { "body" } else { "reason" })),
                initiation,
            ),
        )?;
    }

    let drafts = drafts_of(&output);
    let cards = listed(&output, "cards");
    if !cards.is_empty() && drafts.is_empty() {
        post_assist_cards(deps, conversation, agent_id, run_id, initiation, cards)?;
        return Ok(json!({ "modulesSaved": false }));
    }

    if let Some(change) = given(&output, "change").filter(|change| change.is_object()) {
        let module = get_module(store, &template(field(change, "moduleId")))?;
        let mut cases = Map::new();
        if let Some(tests) = field(change, "tests") {
            cases.insert("tests".into(), tests.clone());
        }
        if let Some(remove) = field(change, "removeTests") {
            cases.insert("removeTests".into(), remove.clone());
        }
        cases.insert("requireCases".into(), Value::Bool(true));
        let drawn = draw_module_change(
            deps,
            module.as_ref(),
            change,
            &ChangeCases::of(Some(&Value::Object(cases))),
        )?;
        let mut record = Map::new();
        record.insert(
            "moduleId".into(),
            field(change, "moduleId").cloned().unwrap_or(Value::Null),
        );
        post_module_change(
            deps,
            conversation,
            agent_id,
            run_id,
            initiation,
            &drawn,
            record,
        )?;
        return Ok(json!({ "modulesSaved": false }));
    }
    if let Some(proposal_id) = given(&output, "changeProposalId").filter(|id| !id.is_null()) {
        let drawn = deps.ask(
            "drawReferencedModuleChange",
            vec![
                proposal_id.clone(),
                json!({ "itemId": field(conversation, "id").cloned().unwrap_or(Value::Null), "runId": run_id, "room": "assist" }),
            ],
        )?;
        let mut record = Map::new();
        if field(&drawn, "ok") == Some(&Value::Bool(true)) {
            record.insert(
                "moduleId".into(),
                field(&drawn, "module")
                    .and_then(|module| field(module, "id"))
                    .cloned()
                    .unwrap_or(Value::Null),
            );
            record.insert(
                "proposalId".into(),
                field(&drawn, "proposal")
                    .and_then(|proposal| field(proposal, "id"))
                    .cloned()
                    .unwrap_or(Value::Null),
            );
        }
        post_module_change(
            deps,
            conversation,
            agent_id,
            run_id,
            initiation,
            &drawn,
            record,
        )?;
        return Ok(json!({ "modulesSaved": false }));
    }

    let modules = listed(&output, "modules");
    if drafts.is_empty() {
        let saved =
            post_proposed_modules(deps, conversation, agent_id, run_id, initiation, modules)?;
        return Ok(json!({ "modulesSaved": saved }));
    }

    let mut modules_saved = false;
    let mut draft_card_ids = Vec::new();
    for (index, draft) in drafts.iter().enumerate() {
        let drawn = render_assist_draft(deps, conversation, &output, draft, run_id)?;
        let (refusal, saved) = if drawn.is_ok() && index == 0 {
            save_proposed_modules(deps, modules, "draft")?
        } else {
            (None, 0)
        };
        let rendered = match refusal {
            None => drawn,
            Some(refusal) => Err(refusal),
        };
        let (kind, body) = match &rendered {
            Ok(body) => (PROPOSAL_KIND, body.clone()),
            Err(reason) => ("rejection", reason.clone()),
        };
        let card = post(
            store,
            agent_comment(conversation, agent_id, run_id, kind, body, initiation),
        )?;
        if saved > 0 {
            modules_saved = true;
        }
        if rendered.is_ok() {
            draft_card_ids.push(field(&card, "id").cloned().unwrap_or(Value::Null));
        }
    }
    post_assist_cards(deps, conversation, agent_id, run_id, initiation, cards)?;
    Ok(json!({ "modulesSaved": modules_saved, "draftCardIds": draft_card_ids }))
}

/// `postProposedModules(...)`: the modules a turn proposed on their own, one card each, or one
/// rejection; true when any was written to the catalog.
fn post_proposed_modules(
    deps: Deps<'_>,
    conversation: &Value,
    agent_id: &str,
    run_id: &str,
    initiation: Option<&Value>,
    modules: &[Value],
) -> Outcome<bool> {
    if modules.is_empty() {
        return Ok(false);
    }
    let (refusal, saved) = match module_collision(deps, modules, false)? {
        None => save_proposed_modules(deps, modules, "module")?,
        Some(collision) => (Some(standalone_collision(&collision)), 0),
    };
    if let Some(refusal) = refusal {
        post(
            deps.store,
            agent_comment(
                conversation,
                agent_id,
                run_id,
                "rejection",
                refusal,
                initiation,
            ),
        )?;
        return Ok(false);
    }
    for module in modules {
        post(
            deps.store,
            agent_comment(
                conversation,
                agent_id,
                run_id,
                PROPOSAL_KIND,
                module_card_body(module),
                initiation,
            ),
        )?;
    }
    Ok(saved > 0)
}

/// `updateItem(db, id, { spec })`: the spec, and `updatedAt` now.
fn update_spec(store: &Store, current: &Value, spec: Map<String, Value>) -> Outcome<()> {
    let id = id_of(current);
    let now = store.now();
    store.write(|transaction| {
        transaction.execute(
            "UPDATE items SET updated_at = ?1, spec = ?2 WHERE items.id = ?3",
            rusqlite::params![
                now,
                crate::core::store::sql::json_text(&Value::Object(spec)),
                id
            ],
        )?;
        items::get_item(transaction, &id)?
            .map(|_| ())
            .ok_or_else(|| refuse(format!("no item {id} to update")))
    })
}

/// `postModuleChange(...)`: the card for a change to a module the catalog holds, with what it was
/// drawn against recorded under the card's id, or the rejection saying why there is none.
fn post_module_change(
    deps: Deps<'_>,
    conversation: &Value,
    agent_id: &str,
    run_id: &str,
    initiation: Option<&Value>,
    drawn: &Value,
    record: Map<String, Value>,
) -> Outcome<()> {
    let store = deps.store;
    if field(drawn, "ok") != Some(&Value::Bool(true)) {
        post(
            store,
            agent_comment(
                conversation,
                agent_id,
                run_id,
                "rejection",
                template(field(drawn, "reason")),
                initiation,
            ),
        )?;
        return Ok(());
    }

    let id = store.new_id();
    let current = super::reads::get_item(store, &id_of(conversation))?
        .unwrap_or_else(|| conversation.clone());
    let spec = match field(&current, "spec") {
        None | Some(Value::Null) => None,
        spec => spec,
    };
    let mut scope = object_of(spec.and_then(|spec| field(spec, SPEC_KEY)));
    let mut changes = object_of(scope.get(MODULE_CHANGES_FIELD));
    let mut entry = record;
    for (key, value) in spread(field(drawn, "base")) {
        entry.insert(key, value);
    }
    changes.insert(id.clone(), Value::Object(entry));
    scope.insert(MODULE_CHANGES_FIELD.into(), Value::Object(changes));
    let mut next = spread(spec);
    next.insert(SPEC_KEY.into(), Value::Object(scope));
    update_spec(store, &current, next)?;

    let mut input = agent_comment(
        conversation,
        agent_id,
        run_id,
        PROPOSAL_KIND,
        template(field(drawn, "body")),
        initiation,
    );
    input.insert("id".into(), json!(id));
    post(store, input)?;
    Ok(())
}

/// `standaloneCollision(collision)`: `moduleCollision`'s reason, for a module that came without
/// a draft.
fn standalone_collision(collision: &str) -> String {
    [
        "No module was saved.",
        "",
        collision,
        "",
        "This module was proposed on its own, with no draft: where that says the draft is not offered, it is this module that is not, \
         and there is no step to rename anything in. To offer a different module, give it another slug and propose it again in `modules`.",
    ]
    .join("\n")
}

/// `moduleCardBody(module)`: what a module card says in prose (EO-398).
fn module_card_body(module: &Value) -> String {
    let manifest = field(module, "manifest").unwrap_or(&Value::Null);
    let needs = field(manifest, "needs").unwrap_or(&Value::Null);
    let mut needed: Vec<Value> = listed(needs, "bin").to_vec();
    needed.extend(listed(needs, "env").iter().cloned());
    if field(needs, "network").is_some_and(crate::ported::js::truthy) {
        needed.push(json!("network"));
    }
    let tests: Vec<Value> = listed(module, "tests")
        .iter()
        .map(|test| field(test, "description").cloned().unwrap_or(Value::Null))
        .collect();
    [
        format!(
            "**New module** {} (`{}`) — {}",
            template(field(module, "name")),
            template(field(module, "slug")),
            template(field(module, "description"))
        ),
        String::new(),
        format!(
            "Needs: {} · returns {}",
            if needed.is_empty() {
                "nothing outside the worktree".to_owned()
            } else {
                joined(&needed, ", ")
            },
            joined(listed(manifest, "results"), ", ")
        ),
        String::new(),
        format!("Why a module: {}", template(field(module, "why"))),
        String::new(),
        format!("Tests: {}", joined(&tests, "; ")),
        String::new(),
        "Saved, and not approved: no step runs it until a person has read its code and approved it, which runs these tests. \
         It is approved on its card in the chat, or in Settings → Modules."
            .to_owned(),
    ]
    .join("\n")
}

// ── Where a draft goes, and what stops it ───────────────────────────

/// `DraftDestination`, and the refusal `draftDestination` answers with.
#[derive(Debug, Clone)]
pub(crate) enum Destination {
    Existing(String),
    New(String),
    Nowhere,
    Refused(String),
}

/// `draftDestination(db, conversation, runId, draft)`: the pipeline the draft names, or else the
/// board its turn was started from.
pub(crate) fn draft_destination(
    deps: Deps<'_>,
    conversation: &Value,
    run_id: Option<&str>,
    draft: &Value,
) -> Outcome<Destination> {
    let target = field(draft, "target");
    if let Some(name) = target.and_then(|target| given(target, "newPipeline")) {
        return Ok(Destination::New(template(Some(name))));
    }
    if let Some(pipeline_id) = target.and_then(|target| given(target, "pipelineId")) {
        let pipeline_id = template(Some(pipeline_id));
        let named = get_pipeline(deps.store, &pipeline_id)?;
        return Ok(match named {
            Some(named) if field(&named, "archivedAt") == Some(&Value::Null) => {
                Destination::Existing(id_of(&named))
            }
            named => Destination::Refused(format!(
                "That graph names pipeline `{pipeline_id}` as its target, and there is {}. \
                 Read the pipelines that exist with `pipelines_list`, then propose the graph again naming one of them by its id — or name a new one with `newPipeline`.",
                if named.is_some() {
                    "no live pipeline by that id — it has been deleted"
                } else {
                    "no pipeline by that id"
                }
            )),
        });
    }
    Ok(match assist_board_for(deps.store, conversation, run_id)? {
        None => Destination::Nowhere,
        Some(board) => Destination::Existing(board),
    })
}

/// `judgedAgainst(destination)`: its own id, or the placeholder no row holds.
pub(crate) fn judged_against(destination: &Destination) -> String {
    match destination {
        Destination::Existing(pipeline_id) => pipeline_id.clone(),
        _ => NOT_YET_CREATED.to_owned(),
    }
}

/// `chatPipelineProjectId(db, conversation.projectId)`.
fn chat_pipeline_project_id(deps: Deps<'_>, conversation: &Value) -> Outcome<Value> {
    let answer = deps.ask(
        "chatPipelineProjectId",
        vec![
            field(conversation, "projectId")
                .cloned()
                .unwrap_or(Value::Null),
        ],
    )?;
    Ok(if crate::core::unported::is_undefined(&answer) {
        Value::Null
    } else {
        answer
    })
}

/// `pipelineNamed(db, projectId, name)`: a live pipeline the project can see with this name.
fn pipeline_named(deps: Deps<'_>, project_id: &Value, name: &str) -> Outcome<Option<Value>> {
    let wanted = folded(name);
    let listed = deps.ask("listPipelines", vec![project_id.clone()])?;
    Ok(listed.as_array().and_then(|pipelines| {
        pipelines
            .iter()
            .find(|pipeline| folded(&template(field(pipeline, "name"))) == wanted)
            .cloned()
    }))
}

/// `draftRefusal(db, conversation, destination, draft, modules, posted)`: what stops a draft
/// raised here beyond what `validateDraft` judges, or `None`.
pub(crate) fn draft_refusal(
    deps: Deps<'_>,
    conversation: &Value,
    destination: &Destination,
    draft: &Value,
    modules: &[Value],
    posted: bool,
) -> Outcome<Option<String>> {
    let store = deps.store;
    let steps = listed(draft, "steps");
    if let Destination::New(name) = destination {
        let project_id = chat_pipeline_project_id(deps, conversation)?;
        if let Some(clash) = pipeline_named(deps, &project_id, name)? {
            let clash_id = template(field(&clash, "id"));
            return Ok(Some(format!(
                "Nothing would be created: this project already has a pipeline called \"{}\" (id: {clash_id}), and work is placed on a \
                 pipeline by name. Pick another name for `newPipeline`, or name that pipeline with `pipelineId: \"{clash_id}\"` to change it.",
                template(field(&clash, "name"))
            )));
        }
        let mut taken = Vec::new();
        for step in steps {
            let step_id = template(field(step, "id"));
            if get_step(store, &step_id)?.is_some() {
                taken.push(format!("`{step_id}`"));
            }
        }
        if !taken.is_empty() {
            return Ok(Some(format!(
                "A new pipeline cannot reuse step ids another pipeline already has: {}. A step id is unique across every \
                 pipeline in EO, so mint fresh ones for this graph — `release_build`, say, rather than `build` — and propose it again.",
                taken.join(", ")
            )));
        }
    }

    if let Some(collision) = module_collision(deps, modules, posted)? {
        return Ok(Some(collision));
    }

    if let (Destination::Existing(pipeline_id), Some(new_name)) =
        (destination, given(draft, "name"))
    {
        let pipeline = get_pipeline(store, pipeline_id)?;
        let clash = match &pipeline {
            Some(pipeline) if !same(Some(new_name), field(pipeline, "name")) => {
                let project_id = match field(pipeline, "projectId") {
                    None | Some(Value::Null) => chat_pipeline_project_id(deps, conversation)?,
                    Some(project_id) => project_id.clone(),
                };
                pipeline_named(deps, &project_id, &template(Some(new_name)))?
            }
            _ => None,
        };
        if let Some(clash) = clash
            && text(&clash, "id") != Some(pipeline_id.as_str())
        {
            return Ok(Some(format!(
                "This draft renames the pipeline to \"{}\", and this project already has a pipeline called \"{}\" (id: {}). \
                 Work is placed on a pipeline by name, so two of the same name make that ambiguous. Pick another `name`, or leave it out to keep the name it has, and propose the graph again.",
                template(Some(new_name)),
                template(field(&clash, "name")),
                template(field(&clash, "id"))
            )));
        }
    }

    if let Some(restored) = given(draft, "restoredFrom")
        && let Some(refused) = restore_refusal(deps, destination, restored)?
    {
        return Ok(Some(refused));
    }

    if let Some(refused) = workspace_refusal(deps, conversation, destination, draft)? {
        return Ok(Some(refused));
    }

    let mut steps_by_id: HashMap<String, &Value> = HashMap::new();
    for step in steps {
        steps_by_id.insert(template(field(step, "id")), step);
    }
    let mut names: Vec<String> = Vec::new();
    for route in listed(draft, "routes") {
        if given(route, "requiresComment").is_none() {
            continue;
        }
        let from = template(field(route, "fromStepId"));
        let step = steps_by_id.get(&from);
        if step.and_then(|step| text(step, "type")) == Some("user") {
            continue;
        }
        let name = match step.and_then(|step| field(step, "name")) {
            None | Some(Value::Null) => from,
            name => template(name),
        };
        if !names.contains(&name) {
            names.push(name);
        }
    }
    if !names.is_empty() {
        let one = names.len() == 1;
        return Ok(Some(format!(
            "{} {}, so a branch out of {} \
             has nobody to ask for a reason: `requiresComment` (\"Needs a reason\") is set only on a branch out of a `user` step. Leave it off the others and propose the graph again.",
            names
                .iter()
                .map(|name| format!("**{name}**"))
                .collect::<Vec<_>>()
                .join(", "),
            if one {
                "is not a person's step"
            } else {
                "are not people's steps"
            },
            if one { "it" } else { "them" }
        )));
    }

    let catalog = module_catalog_for(store, modules)?;
    for step in steps {
        let Some(Value::Object(inputs)) = given(step, "inputs") else {
            continue;
        };
        if inputs.is_empty() {
            continue;
        }
        let step_name = template(field(step, "name"));
        let set = js_keys(inputs);
        let entry_action = field(step, "entryAction").cloned().unwrap_or(Value::Null);
        let kind = text(step, "type");
        if kind == Some("builtin") {
            let declares = deps.ask("builtinInputs", vec![entry_action.clone()])?;
            if declares.is_null() || crate::core::unported::is_undefined(&declares) {
                continue;
            }
            let mut undeclared = Vec::new();
            for name in &set {
                if !has_in(Some(&declares), name)? {
                    undeclared.push(name.clone());
                }
            }
            if !undeclared.is_empty() {
                let declared = declares.as_object().map(js_keys).unwrap_or_default();
                return Ok(Some(format!(
                    "**{step_name}** sets {}, which `{}` does not declare, so nothing would read \
                     {}. It declares {}. \
                     Set only what the function declares, and propose the graph again.",
                    ticked(&undeclared),
                    template(Some(&entry_action)),
                    if undeclared.len() == 1 { "it" } else { "them" },
                    if declared.is_empty() {
                        "no inputs at all".to_owned()
                    } else {
                        ticked(&declared)
                    }
                )));
            }
            continue;
        }
        if kind != Some("module") {
            return Ok(Some(format!(
                "**{step_name}** sets `inputs`, which only a module or builtin step has: inputs are what a module declares in its manifest, or a builtin in EO's registry. Leave them off and propose the graph again."
            )));
        }
        let Some((module_name, manifest)) = (match &entry_action {
            Value::Null => None,
            action => catalog.get(&template(Some(action))),
        }) else {
            continue;
        };
        let declares = field(manifest, "inputs");
        let mut undeclared = Vec::new();
        for name in &set {
            if !has_in(declares, name)? {
                undeclared.push(name.clone());
            }
        }
        if !undeclared.is_empty() {
            let declared = declares
                .and_then(Value::as_object)
                .map(js_keys)
                .unwrap_or_default();
            return Ok(Some(format!(
                "**{step_name}** sets {}, which \"{module_name}\" does not declare, so nothing would read \
                 {}. It declares {}. \
                 Set only what the module declares, or declare the input in the module's manifest, and propose the graph again.",
                ticked(&undeclared),
                if undeclared.len() == 1 { "it" } else { "them" },
                if declared.is_empty() {
                    "no inputs at all".to_owned()
                } else {
                    ticked(&declared)
                }
            )));
        }
    }
    Ok(None)
}

/// Names in backticks, joined by commas.
fn ticked(names: &[String]) -> String {
    names
        .iter()
        .map(|name| format!("`{name}`"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// `restoreRefusal(db, destination, number)`: why a draft cannot restore that version.
fn restore_refusal(
    deps: Deps<'_>,
    destination: &Destination,
    restored: &Value,
) -> Outcome<Option<String>> {
    let pipeline_id = match destination {
        Destination::Existing(pipeline_id) => pipeline_id,
        _ => {
            return Ok(Some(
                "This draft restores a version of a pipeline that does not exist yet, and a new pipeline has no versions. Leave `restoredFrom` out, or name the pipeline it is a version of in `target`."
                    .to_owned(),
            ));
        }
    };
    let version = deps.find(
        "pipelineVersionByNumber",
        vec![json!(pipeline_id), restored.clone()],
    )?;
    let kept = match &version {
        None => false,
        Some(version) => deps
            .find(
                "versionSnapshot",
                vec![field(version, "id").cloned().unwrap_or(Value::Null)],
            )?
            .is_some(),
    };
    if kept {
        return Ok(None);
    }
    Ok(Some(format!(
        "This draft restores v{}, which this pipeline {}, so who its person steps waited on cannot be put back. \
         Read the versions it keeps with `pipeline_versions`, and propose the graph of one of those.",
        template(Some(restored)),
        if version.is_none() {
            "has never had"
        } else {
            "no longer keeps"
        }
    )))
}

/// `workspaceRefusal(db, conversation, destination, draft)`: a step pointed at a workspace the
/// pipeline's project does not hold.
fn workspace_refusal(
    deps: Deps<'_>,
    conversation: &Value,
    destination: &Destination,
    draft: &Value,
) -> Outcome<Option<String>> {
    let named: Vec<&Value> = listed(draft, "steps")
        .iter()
        .filter(|step| {
            given(step, "workspaceId").is_some_and(|workspace| {
                !same(Some(workspace), Some(&json!(ITEM_WORKSPACE)))
                    && !same(Some(workspace), Some(&json!(NO_WORKSPACE)))
            })
        })
        .collect();
    if named.is_empty() {
        return Ok(None);
    }
    let project_id = match destination {
        Destination::Existing(pipeline_id) => {
            match get_pipeline(deps.store, pipeline_id)?
                .as_ref()
                .and_then(|pipeline| field(pipeline, "projectId"))
            {
                None | Some(Value::Null) => deps
                    .find("activeProjectId", Vec::new())?
                    .unwrap_or(Value::Null),
                Some(project_id) => project_id.clone(),
            }
        }
        _ => chat_pipeline_project_id(deps, conversation)?,
    };
    let held = if project_id.is_null() {
        Vec::new()
    } else {
        deps.ask("projectWorkspaceList", vec![project_id])?
            .as_array()
            .cloned()
            .unwrap_or_default()
    };
    let Some(stranger) = named.into_iter().find(|step| {
        !held
            .iter()
            .any(|workspace| same(field(workspace, "id"), field(step, "workspaceId")))
    }) else {
        return Ok(None);
    };
    let workspace_id = field(stranger, "workspaceId")
        .cloned()
        .unwrap_or(Value::Null);
    let known = deps.find("getWorkspace", vec![workspace_id.clone()])?;
    Ok(Some(format!(
        "**{}** is set to work on `{}`, {}Set `workspaceId` to one of this project's workspaces from `workspace_list`, `\"{NO_WORKSPACE}\"` for no disk, or `\"{ITEM_WORKSPACE}\"` for the item's own, and propose the graph again.",
        template(field(stranger, "name")),
        template(Some(&workspace_id)),
        if known.is_some() {
            "which belongs to another project — work on this pipeline would happen on a disk nobody looking at it can see. "
        } else {
            "which is not a workspace EO has. "
        }
    )))
}

/// `isReplaceable(held)`: unapproved, written by the assistant, not deleted (EO-401).
fn is_replaceable(held: &Value) -> bool {
    field(held, "approvedAt") == Some(&Value::Null)
        && field(held, "archivedAt") == Some(&Value::Null)
        && text(held, "source") == Some("architect")
}

fn manifest_key(value: &Value) -> String {
    canonical(field(value, "manifest").unwrap_or(&Value::Null), false)
}

/// `keyOf(test)`: `canonical([description, source])`.
fn case_key(test: &Value) -> String {
    canonical(
        &json!([
            field(test, "description").cloned().unwrap_or(Value::Null),
            field(test, "source").cloned().unwrap_or(Value::Null)
        ]),
        false,
    )
}

/// `"a", "b"`: each case's description in quotes.
fn quoted_descriptions(tests: &[&Value]) -> String {
    tests
        .iter()
        .map(|test| format!("\"{}\"", template(field(test, "description"))))
        .collect::<Vec<_>>()
        .join(", ")
}

/// `moduleCollision(db, modules, posted)`: a proposed module whose slug the catalog already holds
/// as something else, as the reason; `None` when none does.
pub(crate) fn module_collision(
    deps: Deps<'_>,
    modules: &[Value],
    posted: bool,
) -> Outcome<Option<String>> {
    for proposed in modules {
        let name = template(field(proposed, "name"));
        let slug = template(field(proposed, "slug"));
        let Some(held) = get_module_by_slug(deps.store, &slug)? else {
            continue;
        };
        let held_name = template(field(&held, "name"));
        let held_id = template(field(&held, "id"));
        if field(&held, "archivedAt") != Some(&Value::Null) {
            if posted {
                continue;
            }
            return Ok(Some(format!(
                "\"{name}\" is proposed under the slug `{slug}`, which a deleted module (\"{held_name}\") still holds, so it cannot \
                 be saved under it. Give the module another slug, use that slug in the step's `entryAction`, and propose the draft again."
            )));
        }
        if !posted && is_replaceable(&held) {
            continue;
        }
        if !same(field(&held, "code"), field(proposed, "code"))
            || manifest_key(&held) != manifest_key(proposed)
        {
            return Ok(Some(format!(
                "\"{name}\" is proposed under the slug `{slug}`, which the module \"{held_name}\" (id: {held_id}) already holds \
                 with different code or a different manifest. Publishing would run the catalog's module rather than the one this card \
                 describes, so the draft is not offered. To use the module that exists, leave it out of `modules` and name it in the step's \
                 `entryAction` by its id; to propose a different one, give it another slug. If it should replace \"{held_name}\", that is a \
                 change to a module that exists, and it has its own route: in a reply of its own, with no `draft` and no `modules`, return \
                 `change` with `moduleId` \"{held_id}\", the module's whole `code` and its whole `manifest`. The person sees it as a diff and \
                 applies it on the card."
            )));
        }
        let mut has: HashMap<String, f64> = HashMap::new();
        for test in list_module_tests(deps.store, &held_id)? {
            let key = case_key(&test);
            let at = field(&test, "updatedAt")
                .and_then(Value::as_f64)
                .unwrap_or(f64::NAN);
            let before = has.get(&key).copied().unwrap_or(0.0);
            has.insert(key, before.max(at));
        }
        let tests = listed(proposed, "tests");
        let absent: Vec<&Value> = tests
            .iter()
            .filter(|test| !has.contains_key(&case_key(test)))
            .collect();
        if !absent.is_empty() {
            let one = absent.len() == 1;
            return Ok(Some(format!(
                "\"{name}\" is proposed under the slug `{slug}`, which the module \"{held_name}\" (id: {held_id}) already holds \
                 with the same code, but without {}: {}. \
                 The card would show tests that were never run to approve that module, so the draft is not offered. To use the module as \
                 it is, leave it out of `modules` and name it in the step's `entryAction` by its id. To add the cases, return them as a change \
                 to that module, in a reply of its own with no `draft` and no `modules`: `change` with `moduleId` \"{held_id}\", its code exactly \
                 as it is saved and the cases in `tests` — the person applies it on the card and approves the module again with them — or \
                 propose the module under another slug.",
                if one {
                    "this test case"
                } else {
                    "these test cases"
                },
                quoted_descriptions(&absent)
            )));
        }
        let unrun: Vec<&Value> = match field(&held, "approvedAt") {
            None | Some(Value::Null) => Vec::new(),
            Some(approved_at) => {
                let approved_at = approved_at.as_f64().unwrap_or(f64::NAN);
                tests
                    .iter()
                    .filter(|test| has.get(&case_key(test)).copied().unwrap_or(0.0) >= approved_at)
                    .collect()
            }
        };
        if !unrun.is_empty() {
            let one = unrun.len() == 1;
            return Ok(Some(format!(
                "\"{name}\" is proposed under the slug `{slug}`, which the module \"{held_name}\" (id: {held_id}) already holds, \
                 approved — but {} added or changed after it was approved, so that approval \
                 cannot be shown to have run {}: {}. The draft is not offered on an approval \
                 that does not cover the tests the card shows. The person approves the module again in Settings → Modules, which runs every \
                 case; or leave it out of `modules` and name it in the step's `entryAction` by its id, to use it as approved.",
                if one {
                    "this test case was"
                } else {
                    "these test cases were"
                },
                if one { "it" } else { "them" },
                quoted_descriptions(&unrun)
            )));
        }
    }
    Ok(None)
}

/// `moduleCatalogFor(db, proposed)`: what a draft's steps can name, `(name, manifest)` by what
/// they would name it by — an existing module by id, a proposed one by slug.
fn module_catalog_for(
    store: &Store,
    proposed: &[Value],
) -> Outcome<HashMap<String, (String, Value)>> {
    let mut catalog = HashMap::new();
    let entry = |module: &Value| {
        (
            template(field(module, "name")),
            field(module, "manifest").cloned().unwrap_or(Value::Null),
        )
    };
    for module in list_modules(store)? {
        catalog.insert(template(field(&module, "id")), entry(&module));
    }
    for module in proposed {
        catalog.insert(template(field(module, "slug")), entry(module));
    }
    Ok(catalog)
}

/// Why `saveProposedModules`' transaction ended: a module the catalog would not take, or a throw.
enum Unsaved {
    Refused(String),
    Thrown(Thrown),
}

impl From<Thrown> for Unsaved {
    fn from(thrown: Thrown) -> Self {
        Self::Thrown(thrown)
    }
}

/// `{ ok: true }` or the reason a write answered with.
fn refused_with(answer: &Value) -> Option<String> {
    (!field(answer, "ok").is_some_and(crate::ported::js::truthy))
        .then(|| template(field(answer, "reason")))
}

/// `saveProposedModules(db, modules, proposed)`: the modules saved unapproved with their tests,
/// all or none, as `(refusal, saved)`.
pub(crate) fn save_proposed_modules(
    deps: Deps<'_>,
    modules: &[Value],
    proposed_as: &str,
) -> Outcome<(Option<String>, usize)> {
    if modules.is_empty() {
        return Ok((None, 0));
    }
    deps.ask("transaction", Vec::new())?;
    let written = (|| -> Result<usize, Unsaved> {
        let mut written = 0;
        for proposed in modules {
            let name = template(field(proposed, "name"));
            let slug = template(field(proposed, "slug"));
            let mut input = Map::new();
            let held = get_module_by_slug(deps.store, &slug)?;
            if let Some(held) = &held {
                let differs = !same(field(held, "code"), field(proposed, "code"))
                    || manifest_key(held) != manifest_key(proposed)
                    || (is_replaceable(held)
                        && crate::ported::js::truthy(&deps.ask(
                            "moduleTestsWouldChange",
                            vec![
                                field(held, "id").cloned().unwrap_or(Value::Null),
                                field(proposed, "tests").cloned().unwrap_or(Value::Null),
                            ],
                        )?));
                if !is_replaceable(held) || !differs {
                    continue;
                }
                input.insert(
                    "id".into(),
                    field(held, "id").cloned().unwrap_or(Value::Null),
                );
                input.insert(
                    "slug".into(),
                    field(held, "slug").cloned().unwrap_or(Value::Null),
                );
            } else {
                input.insert(
                    "slug".into(),
                    field(proposed, "slug").cloned().unwrap_or(Value::Null),
                );
            }
            for key in ["name", "description", "code", "manifest", "originalScript"] {
                if let Some(value) = field(proposed, key) {
                    input.insert(key.into(), value.clone());
                }
            }
            input.insert("source".into(), json!("architect"));
            let saved = deps.ask("saveModule", vec![Value::Object(input)])?;
            if let Some(reason) = refused_with(&saved) {
                return Err(Unsaved::Refused(format!(
                    "\"{name}\" could not be saved: {reason}"
                )));
            }
            let tests = field(proposed, "tests").cloned().unwrap_or(Value::Null);
            let (write, module_id) = match &held {
                Some(held) => (
                    "putModuleTests",
                    field(held, "id").cloned().unwrap_or(Value::Null),
                ),
                None => (
                    "addModuleTests",
                    field(&saved, "module")
                        .and_then(|module| field(module, "id"))
                        .cloned()
                        .unwrap_or(Value::Null),
                ),
            };
            let answered = deps.ask(write, vec![module_id, tests])?;
            for each in answered.as_array().map(Vec::as_slice).unwrap_or_default() {
                if let Some(reason) = refused_with(each) {
                    return Err(Unsaved::Refused(format!(
                        "a test case for \"{name}\" could not be saved: {reason}"
                    )));
                }
            }
            written += 1;
        }
        Ok(written)
    })();
    match written {
        Ok(written) => {
            deps.ask("transaction.end", vec![json!("committed")])?;
            Ok((None, written))
        }
        Err(unsaved) => {
            deps.ask("transaction.end", vec![json!("rolledBack")])?;
            match unsaved {
                Unsaved::Thrown(thrown) => Err(thrown),
                Unsaved::Refused(message) => Ok((
                    Some(if proposed_as == "draft" {
                        format!(
                            "This draft was not offered, because {message}. No module was saved. Fix it and propose the draft again."
                        )
                    } else {
                        format!(
                            "Nothing was offered, because {message}. No module was saved. Fix it and propose it again in `modules`."
                        )
                    }),
                    0,
                )),
            }
        }
    }
}

// ── The draft card ──────────────────────────────────────────────────

/// `proposedActionDraft(proposed)` for each of a turn's proposed actions.
pub(crate) fn action_drafts(output: &Value) -> Outcome<Vec<Value>> {
    listed(output, "actions")
        .iter()
        .map(|proposed| {
            core_schemas_actiondefinition_rs::port::proposed_action_draft(proposed.clone())
                .map(|draft| super::assist_output::defined(&draft))
                .map_err(super::thrown)
        })
        .collect()
}

/// `renderAssistDraft(db, conversation, output, draft, runId)`: the card a person reads before
/// publishing a draft raised here (`Ok(body)`), or why there is none (`Err(reason)`).
pub(crate) fn render_assist_draft(
    deps: Deps<'_>,
    conversation: &Value,
    output: &Value,
    draft: &Value,
    run_id: &str,
) -> Outcome<Result<String, String>> {
    let destination = draft_destination(deps, conversation, Some(run_id), draft)?;
    match &destination {
        Destination::Refused(reason) => return Ok(Err(reason.clone())),
        Destination::Nowhere => {
            return Ok(Err(
                "That graph was not raised on a pipeline's board, and it names no pipeline, so there is nothing here to publish it against. \
                 Name the pipeline in the draft's `target` — an existing one by `pipelineId`, or `newPipeline` with a name to create one — \
                 and propose it again."
                    .to_owned(),
            ));
        }
        Destination::Existing(pipeline_id) => {
            let events = run_events::list_run_events(deps.store, run_id)?;
            let verdict = pipeline_read_verdict(&events, pipeline_id)?;
            if text(&verdict, "kind") != Some("read") {
                return Ok(Err(underived_draft_refusal(
                    deps.store,
                    pipeline_id,
                    draft,
                    &verdict,
                )?));
            }
        }
        Destination::New(_) => {}
    }

    let modules = listed(output, "modules");
    if let Some(refused) = draft_refusal(deps, conversation, &destination, draft, modules, false)? {
        return Ok(Err(refused));
    }

    let mut rendering = Map::new();
    for key in ["message", "questions"] {
        if let Some(value) = field(output, key) {
            rendering.insert(key.into(), value.clone());
        }
    }
    rendering.insert("draft".into(), draft.clone());
    rendering.insert("agents".into(), json!([]));
    rendering.insert("runtimes".into(), json!([]));
    rendering.insert("modules".into(), Value::Array(modules.to_vec()));
    rendering.insert("actions".into(), Value::Array(action_drafts(output)?));
    let mut options = Map::new();
    if let Destination::New(name) = &destination {
        options.insert("newPipelineName".into(), json!(name));
    }
    options.insert("unapprovedModulesAsPresent".into(), Value::Bool(true));
    let rendered = deps.ask(
        "renderDraft",
        vec![
            json!(judged_against(&destination)),
            Value::Object(rendering),
            Value::Object(options),
        ],
    )?;
    Ok(
        if field(&rendered, "ok").is_some_and(crate::ported::js::truthy) {
            Ok(template(field(&rendered, "body")))
        } else {
            Err(template(field(&rendered, "reason")))
        },
    )
}

/// `underivedDraftRefusal(db, pipelineId, draft, verdict)`: what a draft derived from nothing is
/// refused with — what went wrong, why it matters, and what to read instead.
fn underived_draft_refusal(
    store: &Store,
    pipeline_id: &str,
    draft: &Value,
    verdict: &Value,
) -> Outcome<String> {
    let steps = listed(draft, "steps");
    let proposed: HashSet<String> = steps
        .iter()
        .map(|step| template(field(step, "id")))
        .collect();
    let counts = item_counts(store)?;
    let dropped: Vec<Value> = list_steps_for_pipeline(store, pipeline_id)?
        .into_iter()
        .filter(|step| {
            !field(step, "offBoard").is_some_and(crate::ported::js::truthy)
                && !proposed.contains(&template(field(step, "id")))
        })
        .collect();

    let opening = match text(verdict, "kind") {
        Some("nothing") => "That graph was thrown away rather than offered, because nothing in this turn read the pipeline it would replace. \
             Remembering it from earlier in this conversation is not the same thing: this room is one thread now, so you may \
             well be holding a graph from a previous turn — and the person can have published a draft or moved a step since, \
             which is exactly what a stale graph would propose deleting."
            .to_owned(),
        Some("elsewhere") => format!(
            "That graph was thrown away rather than offered: this turn read `{}`, which is not the board the graph would replace.",
            template(field(verdict, "what"))
        ),
        _ => format!(
            "That graph was thrown away rather than offered. Reading the screen is not enough to publish a graph over a board: \
             `{SCREEN_TOOL}` answers about wherever the person is at the moment you call it, and they can walk to another \
             pipeline while you are working — so it cannot establish which board you were shown."
        ),
    };
    let removed = if dropped.is_empty() {
        format!(
            "As written it drops no step of that board, but nothing here established that: {} step{} were proposed against a board whose graph this turn did not read.",
            number(steps.len() as f64),
            if steps.len() == 1 { "" } else { "s" }
        )
    } else {
        format!(
            "It would have removed {}.",
            dropped
                .iter()
                .map(|step| format!(
                    "**{}**{}",
                    template(field(step, "name")),
                    holding_phrase(&counts, &template(field(step, "id")))
                ))
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    Ok([
        opening,
        String::new(),
        "A draft is the whole board: every step it does not name is a step it removes. So a graph written without reading \
         the current one is a proposal to delete whatever it happened not to think of — which reads exactly like a \
         considered decision to delete it, and is not one."
            .to_owned(),
        String::new(),
        removed,
        String::new(),
        format!(
            "Read **this** graph first: `{PIPELINE_GRAPH_TOOL}` for `{pipeline_id}`. It takes the board's id, so what comes \
             back cannot be about anywhere else — which is why it is the read EO accepts here. It is on the MCP server EO \
             registers as `{PIPELINE_READ_SERVER}`; every backend spells a tool id its own way, so find it by that server \
             name rather than by any punctuation around it. Then propose the graph again from what it says."
        ),
    ]
    .join("\n"))
}
