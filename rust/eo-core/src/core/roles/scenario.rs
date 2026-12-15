//! A module's scenario chat (`roles/scenario.ts`, EO-356): "+ Add scenario" on a module's page.
//!
//! The fourth conversation room, shaped as the other three: a conversation is an item on the
//! off-board `scenario` step, kept under `spec.scenario.moduleId`, and what a turn says comes back
//! as comments. What is this room's own, and ported here: which conversation a module has (one
//! live thread, archived by Clear, never deleted: invariant 3); what a turn is handed (the module,
//! its manifest and its code numbered by line); what EO adds to a reply, read from the stored test
//! run and the turn's own log rather than taken from the agent's account (invariant 5); the record
//! that a case the turn wrote withdrew the module's approval (EO-501); and a change to the module
//! as a card a person applies, never a save (`module_change`).
//!
//! Every write is the store's: comments through [`comments::post_comment`], the conversation's
//! spec and archive stamp through the store's connection, the conversation itself through
//! `createItem`'s port. Nothing here moves an item (invariant 1). A reply that cannot be read
//! posts nothing (it was validated upstream, and `scenario_result_problem` is how the supervisor
//! sends a turn back); a change that cannot be shown is a rejection saying why (invariant 8).
//!
//! What is not ported is asked through [`Unported`](crate::core::unported::Unported): the
//! module-change staging area (`drawReferencedModuleChange`, `resolveModuleChangeProposal`,
//! `moduleChangeProposals.ts`, W7d's files) and the module catalog's writes
//! (`module_change::apply_module_change`).

use std::collections::{HashSet, VecDeque};
use std::sync::Mutex;

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};

use crate::core::ids::Ids;
use crate::core::store::sql::{all, bound, first, json_text};
use crate::core::store::{Outcome, Store, comments, items, refuse, run_events, runs};
use crate::core::unported::Deps;

use super::module_change::{ChangeCases, apply_module_change, draw_module_change, fence};
use super::module_reads::{
    get_module, get_module_test, get_module_test_result, list_module_tests, module_test_fingerprint,
};
use super::prompts::{SCENARIO_ACTION, SCENARIO_SETTINGS_KEY, SCENARIO_STEP};
use super::proposal::PROPOSAL_KIND;
use super::reads::get_item;
use super::scenario_output::scenario_output;
use super::{agent_author, field, number, template, text};

/// `SCENARIO_KEY_PREFIX`: `SCN-3`.
pub const SCENARIO_KEY_PREFIX: &str = "SCN";
const SPEC_KEY: &str = SCENARIO_SETTINGS_KEY;
/// The seeded pipeline the off-board conversation steps belong to (migration 0064).
const DISCUSSIONS_PIPELINE: &str = "discussions";
const CHANGES_FIELD: &str = "changes";
const WITHDRAWN_FIELD: &str = "withdrawnBy";
/// `ADMIN_MCP_SERVER_NAME`.
// recorded-literal: the constant ADMIN_MCP_SERVER_NAME from @eo/core
const ADMIN_MCP_SERVER_NAME: &str = "eo_admin";
/// `MODULE_WRITES`: the `eo_admin` tools that change a module rather than its tests.
const MODULE_WRITES: [&str; 3] = ["module_save", "module_approve", "module_archive"];
/// `CASE_WRITES`: the `eo_admin` tools that write a module's test cases.
const CASE_WRITES: [&str; 2] = ["module_test_save", "module_test_delete"];
/// `EVIDENCE_OUTPUT_CHARS`.
const EVIDENCE_OUTPUT_CHARS: usize = 2000;

fn id_of(value: &Value) -> String {
    template(field(value, "id"))
}

/// An object's fields, or none (`fieldsOf`).
fn fields_of(value: Option<&Value>) -> Map<String, Value> {
    match value {
        Some(Value::Object(fields)) => fields.clone(),
        _ => Map::new(),
    }
}

/// `scopeOf(conversation)`: the room's own object in `items.spec`, or an empty one.
fn scope_of(conversation: &Value) -> Map<String, Value> {
    fields_of(field(conversation, "spec").and_then(|spec| field(spec, SPEC_KEY)))
}

/// `scenarioModuleIdOf(conversation)`.
pub fn scenario_module_id_of(conversation: &Value) -> Option<String> {
    match scope_of(conversation).get("moduleId") {
        Some(Value::String(id)) if !id.is_empty() => Some(id.clone()),
        _ => None,
    }
}

// ── Item writes on the store's connection ───────────────────────────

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

/// `updateItem(db, id, { spec: { ...(current.spec ?? {}), scenario: room } })`.
fn update_scope(store: &Store, current: &Value, room: Map<String, Value>) -> Outcome<()> {
    let spec = match field(current, "spec") {
        None | Some(Value::Null) => None,
        spec => spec,
    };
    let mut next = spread(spec);
    next.insert(SPEC_KEY.to_owned(), Value::Object(room));
    let id = id_of(current);
    let now = store.now();
    store.write(|transaction| {
        transaction.execute(
            "UPDATE items SET spec = ?1, updated_at = ?2 WHERE id = ?3",
            rusqlite::params![json_text(&Value::Object(next)), now, id],
        )?;
        items::get_item(transaction, &id)?
            .map(|_| ())
            .ok_or_else(|| refuse(format!("no item {id} to update")))
    })
}

// ── The conversation ────────────────────────────────────────────────

/// `scenarioModule(db, moduleId)`: `{ ok: true, module }` for a live module, else
/// `{ ok: false, reason }`.
pub fn scenario_module(store: &Store, module_id: &str) -> Outcome<Value> {
    Ok(match get_module(store, module_id)? {
        None => json!({ "ok": false, "reason": "That module no longer exists." }),
        Some(module) if field(&module, "archivedAt") != Some(&Value::Null) => json!({
            "ok": false,
            "reason": "That module has been deleted, so there is nothing to write scenarios for.",
        }),
        Some(module) => json!({ "ok": true, "module": module }),
    })
}

/// `uuidv7()` for the writes `createItem` makes through the jobs' ports, minted from the store
/// beforehand in the order the TypeScript mints them.
struct Minted(Mutex<VecDeque<String>>);

impl Ids for Minted {
    fn new_id(&self) -> String {
        self.0
            .lock()
            .ok()
            .and_then(|mut minted| minted.pop_front())
            .unwrap_or_else(crate::core::ids::uuidv7)
    }
}

/// `assigneeOnArrival(db, stepFor(db, SCENARIO_STEP))`: a person's step with no owner goes to the
/// local person on a solo installation, else to nobody.
fn assignee_on_arrival(connection: &Connection) -> rusqlite::Result<Option<String>> {
    let Some(step) = first(
        connection,
        "SELECT type, owner_person_id, owner_group_id FROM pipeline_steps WHERE id = ?1",
        &[bound(SCENARIO_STEP)],
    )?
    else {
        return Ok(None);
    };
    if crate::core::store::sql::text(&step[0]).as_deref() != Some("user") {
        return Ok(None);
    }
    if let Some(person) = crate::core::store::sql::text(&step[1]) {
        return Ok(Some(person));
    }
    if step[2] != Sql::Null {
        return Ok(None);
    }
    let people: i64 = connection.query_row("SELECT count(*) FROM people", [], |row| row.get(0))?;
    Ok((people <= 1).then(|| crate::core::jobs::rows::LOCAL_PERSON_ID.to_owned()))
}

/// `createItem(db, { type: developerType("feature"), title: "Scenarios: …", stepId:
/// SCENARIO_STEP, projectId, keyPrefix: SCENARIO_KEY_PREFIX, spec })` on the store's connection,
/// and the throw `openScenarioConversation` makes of a refusal.
fn open_conversation(
    store: &Store,
    connection: &Connection,
    module: &Value,
    project_id: Option<&Value>,
) -> rusqlite::Result<Value> {
    use crate::core::jobs::item::{DataRules, NewItem, data_rules, resolve_item_type};
    let project = project_id.and_then(Value::as_str);
    let ids = Minted(Mutex::new(
        (0..3).map(|_| store.new_id()).collect::<VecDeque<_>>(),
    ));
    let now = store.now();
    let item_type = match resolve_item_type(connection, project, "developer:feature")? {
        Ok(found) => found,
        Err(problem) => return Err(refuse(problem)),
    };
    let title = format!("Scenarios: {}", template(field(module, "name")));
    let mut scope = Map::new();
    scope.insert(
        "moduleId".into(),
        field(module, "id").cloned().unwrap_or(Value::Null),
    );
    let mut spec = Map::new();
    spec.insert(SPEC_KEY.into(), Value::Object(scope));
    let spec = Value::Object(spec);
    let input = NewItem {
        type_name: "developer:feature".into(),
        title: title.clone(),
        body: None,
        spec: Some(spec.clone()),
        project_id: project.map(str::to_owned),
        workspace_id: None,
        pipeline_id: DISCUSSIONS_PIPELINE.into(),
        step_id: SCENARIO_STEP.into(),
        created_by: crate::core::jobs::rows::LOCAL_PERSON_ID.into(),
        git: None,
    };
    // `creationRefusal`: the step's pipeline's entry rules (the discussions pipeline is hidden from
    // every editor, so it has none a person could have written).
    match data_rules(connection, &ids, now, &input, &item_type)? {
        DataRules::Refused(problem) => return Err(refuse(problem)),
        DataRules::Pass {
            rules,
            pipeline_name,
        } => {
            if let Some(arrival) = crate::core::jobs::entry::arrival(
                connection,
                &input,
                &item_type,
                rules,
                pipeline_name,
            )? && let Some(problem) = crate::core::jobs::entry::module_verdict(&arrival, None)
            {
                return Err(refuse(problem));
            }
        }
    }
    let next: i64 = connection.query_row(
        "INSERT INTO key_counters (prefix, next_value) VALUES (?1, 1) \
         ON CONFLICT (prefix) DO UPDATE SET next_value = key_counters.next_value + 1 RETURNING next_value",
        [SCENARIO_KEY_PREFIX],
        |row| row.get(0),
    )?;
    let key = format!("{SCENARIO_KEY_PREFIX}-{next}");
    let id = ids.new_id();
    let version = crate::core::jobs::versions::version_for_arrival(
        connection,
        &ids,
        now,
        DISCUSSIONS_PIPELINE,
        SCENARIO_STEP,
    )?
    .map_or(Sql::Null, |version| version.id);
    let assignee = assignee_on_arrival(connection)?;
    connection.execute(
        "INSERT INTO items (id, key, type_id, parent_id, workspace_id, project_id, title, body, spec, pipeline_id, step_id, \
         pipeline_version_id, priority, preview_at, trial_at, created_by, assignee_id, created_at, updated_at) \
         VALUES (?1, ?2, ?3, NULL, NULL, ?4, ?5, NULL, ?6, ?7, ?8, ?9, 0, NULL, NULL, ?10, ?11, ?12, ?12)",
        rusqlite::params![
            id,
            key,
            item_type.id,
            project,
            title,
            json_text(&spec),
            DISCUSSIONS_PIPELINE,
            SCENARIO_STEP,
            version,
            crate::core::jobs::rows::LOCAL_PERSON_ID,
            assignee,
            now
        ],
    )?;
    items::get_item(connection, &id)?.ok_or_else(|| refuse(format!("no item {id}")))
}

/// `openScenarioConversation(db, module, projectId)`: a new thread, or the throw a refusal is
/// (there is no thread to post a guard into: the thread is what is being created).
pub fn open_scenario_conversation(
    store: &Store,
    module: &Value,
    project_id: Option<&Value>,
) -> Outcome<Value> {
    store.write(|transaction| open_conversation(store, transaction, module, project_id))
}

/// The items on the `scenario` step, archived or not.
fn on_scenario_step(connection: &Connection) -> rusqlite::Result<Vec<Value>> {
    let mut found = Vec::new();
    for row in all(
        connection,
        "SELECT id FROM items WHERE items.step_id = ?1",
        &[bound(SCENARIO_STEP)],
    )? {
        if let Sql::Text(id) = &row[0]
            && let Some(item) = items::get_item(connection, id)?
        {
            found.push(item);
        }
    }
    Ok(found)
}

/// `liveScenarioConversation(db, moduleId)`: the module's live thread, newest first, ties to the
/// larger id.
pub fn live_scenario_conversation(store: &Store, module_id: &str) -> Outcome<Option<Value>> {
    let mut live: Vec<Value> = store
        .read(on_scenario_step)?
        .into_iter()
        .filter(|item| {
            field(item, "archivedAt") == Some(&Value::Null)
                && scenario_module_id_of(item).as_deref() == Some(module_id)
        })
        .collect();
    live.sort_by(|a, b| {
        let at = |item: &Value| {
            field(item, "createdAt")
                .and_then(Value::as_f64)
                .unwrap_or(f64::NAN)
        };
        let by_time = at(b) - at(a);
        if by_time != 0.0 && !by_time.is_nan() {
            return by_time
                .partial_cmp(&0.0)
                .unwrap_or(std::cmp::Ordering::Equal);
        }
        crate::ported::js::utf16_cmp(&id_of(b), &id_of(a))
    });
    Ok(live.into_iter().next())
}

/// `openScenarioRoom(db, module, projectId)`: the live thread, or a new one.
pub fn open_scenario_room(
    store: &Store,
    module: &Value,
    project_id: Option<&Value>,
) -> Outcome<Value> {
    if let Some(live) = live_scenario_conversation(store, &id_of(module))? {
        return Ok(json!({ "conversation": live, "resumed": true }));
    }
    let conversation = open_scenario_conversation(store, module, project_id)?;
    Ok(json!({ "conversation": conversation, "resumed": false }))
}

/// `clearScenarioRoom(db, module, projectId)`: the live thread archived and an empty one opened,
/// in one transaction; an empty thread is cleared by doing nothing.
pub fn clear_scenario_room(
    store: &Store,
    module: &Value,
    project_id: Option<&Value>,
) -> Outcome<Value> {
    let Some(live) = live_scenario_conversation(store, &id_of(module))? else {
        let conversation = open_scenario_conversation(store, module, project_id)?;
        return Ok(json!({ "conversation": conversation, "resumed": false }));
    };
    let live_id = id_of(&live);
    if comments::list_comments_for_item(store, &live_id)?.is_empty() {
        return Ok(json!({ "conversation": live, "resumed": true }));
    }
    let now = store.now();
    let conversation = store.write(|transaction| {
        transaction.execute(
            "UPDATE items SET archived_at = ?1 WHERE id = ?2",
            rusqlite::params![now, live_id],
        )?;
        open_conversation(store, transaction, module, project_id)
    })?;
    let cleared = get_item(store, &live_id)?.unwrap_or(live);
    Ok(json!({ "conversation": conversation, "resumed": false, "cleared": cleared }))
}

// ── What a turn is handed ───────────────────────────────────────────

/// `String(n).padStart(width)`.
fn padded(n: usize, width: usize) -> String {
    format!("{n:>width$}")
}

/// `numberedCode(code)`: every line numbered, as `diagnosis.lines` names them.
pub fn numbered_code(code: &str) -> String {
    let lines: Vec<&str> = code.split('\n').collect();
    let width = lines.len().to_string().len();
    lines
        .iter()
        .enumerate()
        .map(|(index, line)| format!("{} | {line}", padded(index + 1, width)))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The stored run's cases.
fn cases_of(run: &Value) -> &[Value] {
    field(run, "cases")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// `run.coverage[kind]`.
fn coverage<'v>(run: &'v Value, kind: &str) -> Option<&'v Value> {
    field(run, "coverage").and_then(|coverage| field(coverage, kind))
}

/// `stored.fingerprint !== moduleTestFingerprint(module, listModuleTests(db, module.id))`.
fn stale(store: &Store, module: &Value, stored: &Value) -> Outcome<bool> {
    let tests = list_module_tests(store, &id_of(module))?;
    Ok(text(stored, "fingerprint") != Some(module_test_fingerprint(module, &tests).as_str()))
}

/// `latestRunLine(db, module)`.
fn latest_run_line(store: &Store, module: &Value) -> Outcome<String> {
    let Some(stored) = get_module_test_result(store, &id_of(module))? else {
        return Ok("Its tests have never been run.".to_owned());
    };
    let run = field(&stored, "run").unwrap_or(&Value::Null);
    let cases = cases_of(run);
    let passed = cases
        .iter()
        .filter(|each| field(each, "passed").is_some_and(crate::ported::js::truthy))
        .count();
    let stale = stale(store, module, &stored)?;
    let percent =
        |kind: &str| template(coverage(run, kind).and_then(|figure| field(figure, "percent")));
    Ok(format!(
        "Latest run: {passed} of {} passed, line coverage {}%, branch coverage {}%{}",
        cases.len(),
        percent("lines"),
        percent("branches"),
        if stale {
            " — taken before the code or the cases last changed, so a re-run is due."
        } else {
            "."
        }
    ))
}

/// `scenarioTaskAppendix(db, conversation)`: the task line of a `scenario` turn, with the module
/// as it stands right now.
pub fn scenario_task_appendix(store: &Store, conversation: &Value) -> Outcome<String> {
    let intro = "What you are working on is not work — it is a conversation about one custom module, and the comment thread below is the chat. \
                 Reply to the most recent thing the person said. Everything you need is in your `scenario` instructions.";
    let found = match scenario_module_id_of(conversation) {
        None => None,
        Some(module_id) => Some(scenario_module(store, &module_id)?),
    };
    let module = match found {
        Some(found) if field(&found, "ok") == Some(&Value::Bool(true)) => {
            field(&found, "module").cloned().unwrap_or(Value::Null)
        }
        _ => {
            return Ok(format!(
                "{intro}\n\nThe module this conversation is about no longer exists, so there is nothing to test. Say so, and write and run nothing."
            ));
        }
    };
    let tests = list_module_tests(store, &id_of(&module))?;
    let approval = if field(&module, "approvedAt") == Some(&Value::Null) {
        "not approved"
    } else {
        "approved"
    };
    Ok([
        intro.to_owned(),
        String::new(),
        "## The module".to_owned(),
        String::new(),
        format!(
            "**{}** (slug: `{}`, id: `{}`) — {approval}. {}",
            template(field(&module, "name")),
            template(field(&module, "slug")),
            template(field(&module, "id")),
            template(field(&module, "description")),
        ),
        String::new(),
        format!(
            "It has {} test case{}; read them with `module_tests_list` before writing another. {}",
            tests.len(),
            if tests.len() == 1 { "" } else { "s" },
            latest_run_line(store, &module)?
        ),
        String::new(),
        "Its manifest:".to_owned(),
        String::new(),
        fence(
            &crate::core::memory::js::stringify_pretty(
                field(&module, "manifest").unwrap_or(&Value::Null),
            ),
            "json",
        ),
        String::new(),
        "Its code, as saved now, each line numbered as `diagnosis.lines` names them:".to_owned(),
        String::new(),
        fence(&numbered_code(&template(field(&module, "code"))), "js"),
    ]
    .join("\n"))
}

// ── What the agent said ─────────────────────────────────────────────

/// `isScenarioChangeCard(db, comment)`: a decision a scenario turn posted.
pub fn is_scenario_change_card(store: &Store, comment: &Value) -> Outcome<bool> {
    if text(comment, "kind") != Some(PROPOSAL_KIND) {
        return Ok(false);
    }
    let run_id = match field(comment, "runId") {
        None | Some(Value::Null) => return Ok(false),
        run_id => template(run_id),
    };
    Ok(runs::get_run(store, &run_id)?
        .is_some_and(|run| text(&run, "action") == Some(SCENARIO_ACTION)))
}

/// `scenarioTurnsOn(db, moduleId, which)`: the scenario turns about this module under way.
fn scenario_turns_on(store: &Store, module_id: &str, running_only: bool) -> Outcome<Vec<Value>> {
    let active = runs::list_active_runs(store)?;
    let mut found = Vec::new();
    for run in active.as_array().map(Vec::as_slice).unwrap_or_default() {
        if text(run, "action") != Some(SCENARIO_ACTION) {
            continue;
        }
        if running_only && text(run, "status") != Some("running") {
            continue;
        }
        let Some(conversation) = get_item(store, &template(field(run, "itemId")))? else {
            continue;
        };
        if scenario_module_id_of(&conversation).as_deref() == Some(module_id) {
            found.push(run.clone());
        }
    }
    Ok(found)
}

/// `scenarioTurnOn(db, moduleId, which)`: whether a scenario turn about this module is under way
/// (`"active"`, queued or running) or running (`"running"`).
pub fn scenario_turn_on(store: &Store, module_id: &str, which: &str) -> Outcome<bool> {
    Ok(!scenario_turns_on(store, module_id, which == "running")?.is_empty())
}

/// `scenarioModuleWriteRefusal(db, tool, args)`: why `eo_admin` refuses this call, or `None`.
pub fn scenario_module_write_refusal(
    store: &Store,
    tool: &str,
    args: &Value,
) -> Outcome<Option<String>> {
    if !MODULE_WRITES.contains(&tool) {
        return Ok(None);
    }
    let Some(target) = text(args, "id").filter(|target| !target.is_empty()) else {
        return Ok(None);
    };
    if !scenario_turn_on(store, target, "active")? {
        return Ok(None);
    }
    Ok(Some(format!(
        "EO refused {tool}: a scenario chat about this module is running, and a scenario chat never changes the module itself. \
         Nothing has been written. To fix the module, return the whole fixed code as `change`, with its whole manifest when the fix \
         needs one — the person sees it as a diff and applies it themselves — and only when they asked for a fix. \
         Or prepare the fix with module_change_prepare, edit only what it changes with module_change_edit, freeze it with \
         module_change_freeze and name the proposal id it answers with as `changeProposalId`, with `change` null."
    )))
}

/// `scenarioResultProblem(db, conversation, result)`: why a scenario turn's result is not yet an
/// answer, as a sentence to the agent, or `None` when it is.
pub fn scenario_result_problem(
    store: &Store,
    conversation: &Value,
    result: &Value,
) -> Outcome<Option<String>> {
    let Some(output) = scenario_output(result) else {
        return Ok(None);
    };
    let Some(test_id) = text(&output, "testId") else {
        return Ok(None);
    };
    let module = match scenario_module_id_of(conversation) {
        None => None,
        Some(module_id) => get_module(store, &module_id)?,
    };
    let Some(module) = module else {
        return Ok(None);
    };
    let name = template(field(&module, "name"));
    let test = get_module_test(store, test_id)?
        .filter(|test| super::same(field(test, "moduleId"), field(&module, "id")));
    let Some(test) = test else {
        return Ok(Some(format!(
            "`testId` is \"{test_id}\", which is not one of {name}'s test cases. Name the case this turn wrote or ran, as module_tests_list gives its id, or leave `testId` null."
        )));
    };
    let description = template(field(&test, "description"));
    let stored = get_module_test_result(store, &id_of(&module))?;
    let found = stored.as_ref().and_then(|stored| {
        cases_of(field(stored, "run").unwrap_or(&Value::Null))
            .iter()
            .find(|each| super::same(field(each, "testId"), field(&test, "id")))
            .cloned()
    });
    let is_stale = match &stored {
        Some(stored) => stale(store, &module, stored)?,
        None => false,
    };
    let Some(found) = found.filter(|_| !is_stale) else {
        return Ok(Some(format!(
            "“{description}” has not been run against the module and cases as they are saved now, so there is no result to report. \
             Run the module's tests with module_tests_run and report what that run says — or, if they cannot be run, leave `testId` null and say why."
        )));
    };
    if field(&found, "passed").is_some_and(crate::ported::js::truthy) {
        return Ok(None);
    }
    let mut missing: Vec<&str> = Vec::new();
    if field(&output, "diagnosis") == Some(&Value::Null) {
        missing.push(
            "`diagnosis`: the `ctx.exec` calls the case scripted (`scripted`) and the ones the module made (`made`), each as a command line, and the module's lines involved (`lines`, by the numbers in your task line)",
        );
    }
    let asked = field(&output, "questions")
        .and_then(Value::as_array)
        .is_some_and(|questions| !questions.is_empty());
    if !asked
        && field(&output, "change") == Some(&Value::Null)
        && field(&output, "changeProposalId") == Some(&Value::Null)
    {
        missing.push(
            "a question asking the person how to resolve it — for example “The test is wrong — fix the case”, “The module is wrong — propose a fix”, “Leave it failing for now” — or, if they already asked for the module to be fixed, the fix as `change` (or as `changeProposalId`, once you have frozen it with module_change_freeze)",
        );
    }
    if missing.is_empty() {
        return Ok(None);
    }
    Ok(Some(format!(
        "“{description}” failed in the latest run, and a failure is reported with its evidence and put to the person to resolve. This reply is missing:\n\n{}",
        missing
            .iter()
            .map(|entry| format!("- {entry}"))
            .collect::<Vec<_>>()
            .join("\n")
    )))
}

/// One record of a withdrawn approval, as `withdrawnByOf` reads it back.
#[derive(Clone)]
struct Withdrawn {
    module_id: String,
    change: String,
    record_id: Option<String>,
}

impl Withdrawn {
    fn to_value(&self) -> Value {
        let mut entry = Map::new();
        entry.insert("moduleId".into(), json!(self.module_id));
        entry.insert("change".into(), json!(self.change));
        if let Some(record_id) = &self.record_id {
            entry.insert("recordId".into(), json!(record_id));
        }
        Value::Object(entry)
    }
}

/// `withdrawnByOf(conversation)`: what this conversation's records of a withdrawn approval say,
/// by run id, keeping only entries that say both things one has to.
fn withdrawn_by_of(conversation: &Value) -> Vec<(String, Withdrawn)> {
    let recorded = fields_of(scope_of(conversation).get(WITHDRAWN_FIELD));
    let mut entries = Vec::new();
    for (run_id, value) in crate::core::memory::js::js_keys(&recorded) {
        let entry = fields_of(Some(value));
        let Some(Value::String(module_id)) = entry.get("moduleId") else {
            continue;
        };
        let change = match entry.get("change") {
            Some(Value::String(change))
                if ["added", "edited", "deleted"].contains(&change.as_str()) =>
            {
                change.clone()
            }
            _ => continue,
        };
        let record_id = match entry.get("recordId") {
            Some(Value::String(record_id)) => Some(record_id.clone()),
            _ => None,
        };
        entries.push((
            run_id.clone(),
            Withdrawn {
                module_id: module_id.clone(),
                change,
                record_id,
            },
        ));
    }
    entries
}

/// `storeWithdrawnBy(db, conversationId, update)`: the records written back over what is stored
/// now.
fn store_withdrawn_by(
    store: &Store,
    conversation_id: &str,
    update: impl FnOnce(Vec<(String, Withdrawn)>) -> Vec<(String, Withdrawn)>,
) -> Outcome<()> {
    let Some(current) = get_item(store, conversation_id)? else {
        return Ok(());
    };
    let mut scope = scope_of(&current);
    let entries: Map<String, Value> = update(withdrawn_by_of(&current))
        .into_iter()
        .map(|(run_id, entry)| (run_id, entry.to_value()))
        .collect();
    scope.insert(WITHDRAWN_FIELD.into(), Value::Object(entries));
    update_scope(store, &current, scope)
}

/// `recordScenarioApprovalWithdrawal(db, tool, args, data)`: that a scenario turn's case write
/// withdrew its module's approval (EO-501), from the data the call answered with.
pub fn record_scenario_approval_withdrawal(
    store: &Store,
    tool: &str,
    args: &Value,
    data: &Value,
) -> Outcome<()> {
    if !CASE_WRITES.contains(&tool) {
        return Ok(());
    }
    let answer = fields_of(Some(data));
    if answer.get("approvalWithdrawn") != Some(&Value::Bool(true)) {
        return Ok(());
    }
    let given = fields_of(Some(args));
    let deleting = tool == "module_test_delete";
    let module_id = if deleting {
        answer.get("moduleId")
    } else {
        given.get("moduleId")
    };
    let Some(Value::String(module_id)) = module_id.filter(|id| id.as_str() != Some("")) else {
        return Ok(());
    };
    let change = if deleting {
        "deleted"
    } else if matches!(given.get("id"), Some(Value::String(id)) if !id.is_empty()) {
        "edited"
    } else {
        "added"
    };
    for run in scenario_turns_on(store, module_id, true)? {
        let run_id = id_of(&run);
        let entry = Withdrawn {
            module_id: module_id.clone(),
            change: change.to_owned(),
            record_id: None,
        };
        store_withdrawn_by(store, &template(field(&run, "itemId")), |mut entries| {
            if !entries.iter().any(|(held, _)| *held == run_id) {
                entries.push((run_id.clone(), entry));
            }
            entries
        })?;
    }
    Ok(())
}

/// `payloadOf(event)`: a run event's payload as an object's fields, parsed where it is text.
fn payload_of(event: &Value) -> Map<String, Value> {
    match field(event, "payload") {
        Some(Value::String(payload)) => match serde_json::from_str::<Value>(payload) {
            Ok(parsed) => fields_of(Some(&parsed)),
            Err(_) => Map::new(),
        },
        other => fields_of(other),
    }
}

/// `adminCallsIn(events, tools)`: the calls this run made to these `eo_admin` tools, either
/// backend's spelling, less those its backend answered with an error.
fn admin_calls_in(events: &[Value], tools: &[&str]) -> Vec<String> {
    let mut failed: HashSet<String> = HashSet::new();
    for event in events {
        if text(event, "type") != Some("tool_result") {
            continue;
        }
        let payload = payload_of(event);
        if let Some(Value::String(call_id)) = payload.get("callId")
            && payload.get("ok") == Some(&Value::Bool(false))
        {
            failed.insert(call_id.clone());
        }
    }
    let mut writes = Vec::new();
    for event in events {
        if text(event, "type") != Some("tool_call") {
            continue;
        }
        let payload = payload_of(event);
        let Some(Value::String(name)) = payload.get("name") else {
            continue;
        };
        let id = core_agent_capabilities_rs::port::mcp_tool_id(
            name.clone(),
            Some(vec![ADMIN_MCP_SERVER_NAME.to_owned()]),
        )
        .ok()
        .flatten();
        let Some(id) = id else { continue };
        if text(&id, "server") != Some(ADMIN_MCP_SERVER_NAME) {
            continue;
        }
        let Some(tool) = text(&id, "tool").filter(|tool| tools.contains(tool)) else {
            continue;
        };
        if let Some(Value::String(call_id)) = payload.get("callId")
            && failed.contains(call_id)
        {
            continue;
        }
        writes.push(tool.to_owned());
    }
    writes
}

/// `moduleWritesIn(events)`: every module write this run made through `eo_admin`, by tool name.
pub fn module_writes_in(events: &[Value]) -> Vec<String> {
    admin_calls_in(events, &MODULE_WRITES)
}

/// `postComment(db, { itemId, runId, author, kind, body, parseBodyMentions: false, … })`.
fn post(store: &Store, mut input: Map<String, Value>) -> Outcome<()> {
    input.insert("parseBodyMentions".into(), Value::Bool(false));
    comments::post_comment(store, &Value::Object(input))?;
    Ok(())
}

fn comment_input(
    conversation: &Value,
    run_id: &str,
    author: Value,
    kind: &str,
    body: String,
) -> Map<String, Value> {
    let mut input = Map::new();
    input.insert(
        "itemId".into(),
        field(conversation, "id").cloned().unwrap_or(Value::Null),
    );
    input.insert("runId".into(), json!(run_id));
    input.insert("author".into(), author);
    input.insert("kind".into(), json!(kind));
    input.insert("body".into(), Value::String(body));
    input
}

fn engine() -> Value {
    json!({ "type": "engine" })
}

/// `postScenarioReply(db, conversation, agentId, runId, parsedResult)`: what a `scenario` turn
/// came back with, in the order the turn went — what the agent said; anything it did to the
/// module that it must not have; EO's record of the case it reports on and, when that failed, the
/// evidence; EO's record of a withdrawn approval; the questions; and last a proposed change.
pub fn post_scenario_reply(
    deps: Deps<'_>,
    conversation: &Value,
    agent_id: &str,
    run_id: &str,
    parsed_result: &Value,
) -> Outcome<()> {
    let store = deps.store;
    let Some(output) = scenario_output(parsed_result) else {
        return Ok(());
    };
    let initiation_id = runs::get_run(store, run_id)?
        .and_then(|run| field(&run, "initiationId").cloned())
        .unwrap_or(Value::Null);
    let as_agent = agent_author(agent_id);

    let mut said = comment_input(
        conversation,
        run_id,
        as_agent.clone(),
        "note",
        template(field(&output, "message")),
    );
    said.insert("parentId".into(), initiation_id.clone());
    post(store, said)?;

    let module_id = scenario_module_id_of(conversation);
    let module = match &module_id {
        None => None,
        Some(module_id) => get_module(store, module_id)?,
    };

    // Invariant 5: the turn's own log, not its account of itself.
    let events = run_events::list_run_events(store, run_id)?;
    let events = events.as_array().map(Vec::as_slice).unwrap_or_default();
    let writes = module_writes_in(events);
    if !writes.is_empty() {
        let mut seen: Vec<&String> = Vec::new();
        for write in &writes {
            if !seen.contains(&write) {
                seen.push(write);
            }
        }
        let named = seen
            .iter()
            .map(|tool| format!("`{tool}`"))
            .collect::<Vec<_>>()
            .join(", ");
        post(
            store,
            comment_input(
                conversation,
                run_id,
                engine(),
                "rejection",
                format!(
                    "This turn called {named} on `{ADMIN_MCP_SERVER_NAME}`. \
                     A scenario chat must never change a module on its own — a fix is proposed as a card and saved only when you apply it. \
                     Check the module's code and approval in Settings before relying on it."
                ),
            ),
        )?;
    }

    if let (Some(test_id), Some(module)) = (text(&output, "testId"), &module) {
        let (body, failed) = case_record(store, module, test_id)?;
        post(
            store,
            comment_input(conversation, run_id, engine(), "note", body),
        )?;
        if let Some(failed) = failed {
            post(
                store,
                comment_input(
                    conversation,
                    run_id,
                    as_agent.clone(),
                    "note",
                    render_evidence(module, &failed, field(&output, "diagnosis")),
                ),
            )?;
        }
    }

    if let Some(module) = &module {
        post_approval_withdrawn(store, conversation, module, run_id, events)?;
    }

    post_discussion_questions(
        store,
        conversation,
        agent_id,
        run_id,
        super::assist_output::listed(&output, "questions"),
    )?;

    let change = field(&output, "change").unwrap_or(&Value::Null);
    if !change.is_null() {
        let drawn = draw_module_change(deps, module.as_ref(), change, &ChangeCases::default())?;
        post_change_card(
            store,
            conversation,
            agent_id,
            run_id,
            &initiation_id,
            &drawn,
            Map::new(),
        )?;
    } else if let Some(proposal_id) = text(&output, "changeProposalId") {
        // The same card, from a proposal this turn froze (EO-814), recorded with its id so Apply
        // reads that row rather than the run's answer.
        let drawn = match &module_id {
            None => json!({
                "ok": false,
                "reason": "This conversation is not about a module, so there is nothing to apply a change to.",
            }),
            Some(module_id) => deps.ask(
                "drawReferencedModuleChange",
                vec![
                    json!(proposal_id),
                    json!({
                        "itemId": field(conversation, "id").cloned().unwrap_or(Value::Null),
                        "runId": run_id,
                        "room": "scenario",
                        "moduleId": module_id,
                    }),
                ],
            )?,
        };
        let mut record = Map::new();
        if field(&drawn, "ok") == Some(&Value::Bool(true)) {
            record.insert(
                "proposalId".into(),
                field(&drawn, "proposal")
                    .and_then(|proposal| field(proposal, "id"))
                    .cloned()
                    .unwrap_or(Value::Null),
            );
        }
        post_change_card(
            store,
            conversation,
            agent_id,
            run_id,
            &initiation_id,
            &drawn,
            record,
        )?;
    }
    Ok(())
}

/// `postDiscussionQuestions(db, conversation, agentId, runId, questions)`: each a top-level
/// question, its `why` on its own line, its options the card's. The one copy: the assistant's
/// reply (`assist_reply.rs`) posts its questions through it too.
pub fn post_discussion_questions(
    store: &Store,
    conversation: &Value,
    agent_id: &str,
    run_id: &str,
    questions: &[Value],
) -> Outcome<()> {
    for question in questions {
        let mut input = comment_input(
            conversation,
            run_id,
            agent_author(agent_id),
            "question",
            format!(
                "{}\n\n_{}_",
                template(field(question, "question")),
                template(field(question, "why"))
            ),
        );
        input.insert("parentId".into(), Value::Null);
        let options = field(question, "options")
            .filter(|options| options.as_array().is_some_and(|listed| !listed.is_empty()))
            .cloned()
            .unwrap_or(Value::Null);
        input.insert("options".into(), options);
        post(store, input)?;
    }
    Ok(())
}

/// `caseRecord(db, module, testId)`: what the stored run says about one case, in EO's words, and
/// the case's result where it failed.
fn case_record(store: &Store, module: &Value, test_id: &str) -> Outcome<(String, Option<Value>)> {
    let name = template(field(module, "name"));
    let test = get_module_test(store, test_id)?
        .filter(|test| super::same(field(test, "moduleId"), field(module, "id")));
    let Some(test) = test else {
        return Ok((
            format!("EO has no result to show: `{test_id}` is not one of {name}'s test cases."),
            None,
        ));
    };
    let description = template(field(&test, "description"));
    let stored = get_module_test_result(store, &id_of(module))?;
    let result = stored.as_ref().and_then(|stored| {
        cases_of(field(stored, "run").unwrap_or(&Value::Null))
            .iter()
            .find(|each| super::same(field(each, "testId"), field(&test, "id")))
            .cloned()
    });
    let (Some(stored), Some(result)) = (stored, result) else {
        return Ok((
            format!(
                "“{description}” has not been run yet, so EO has no result for it. Its tests re-run in the background after every save."
            ),
            None,
        ));
    };
    let is_stale = stale(store, module, &stored)?;
    let run = field(&stored, "run").unwrap_or(&Value::Null);
    let figure =
        |kind: &str, key: &str| template(coverage(run, kind).and_then(|figure| field(figure, key)));
    let passed = field(&result, "passed").is_some_and(crate::ported::js::truthy);
    let mut body = vec![
        format!(
            "**{}:** “{description}”, in the latest run of {name}'s tests.",
            if passed { "Passed" } else { "Failed" }
        ),
        format!(
            "Coverage: {}% of lines ({} of {}), {}% of branches ({} of {}).",
            figure("lines", "percent"),
            figure("lines", "covered"),
            figure("lines", "total"),
            figure("branches", "percent"),
            figure("branches", "covered"),
            figure("branches", "total"),
        ),
    ];
    if is_stale {
        body.push(
            "That run was taken before the module's code or cases last changed, so these figures may not hold any more."
                .to_owned(),
        );
    }
    Ok((body.join(" "), (!passed).then_some(result)))
}

/// `CHANGED[change]`: the sentence's verb for each kind of case write.
fn changed_verb(change: &str) -> &'static str {
    match change {
        "added" => "added",
        "edited" => "changed",
        _ => "deleted",
    }
}

/// `postApprovalWithdrawn(db, conversation, module, runId, events)`: EO's record that a case this
/// turn wrote withdrew the module's approval, when both of EO's own records agree.
fn post_approval_withdrawn(
    store: &Store,
    conversation: &Value,
    module: &Value,
    run_id: &str,
    events: &[Value],
) -> Outcome<()> {
    let current = get_item(store, &id_of(conversation))?.unwrap_or_else(|| conversation.clone());
    let Some(withdrawn) = withdrawn_by_of(&current)
        .into_iter()
        .rev()
        .find(|(held, _)| held == run_id)
        .map(|(_, entry)| entry)
    else {
        return Ok(());
    };
    if Some(withdrawn.module_id.as_str()) != text(module, "id") || withdrawn.record_id.is_some() {
        return Ok(());
    }
    if admin_calls_in(events, &CASE_WRITES).is_empty() {
        return Ok(());
    }
    let id = store.new_id();
    let run = run_id.to_owned();
    let recorded = Withdrawn {
        record_id: Some(id.clone()),
        ..withdrawn.clone()
    };
    store_withdrawn_by(store, &id_of(conversation), |mut entries| {
        match entries.iter_mut().find(|(held, _)| *held == run) {
            Some((_, entry)) => *entry = recorded,
            None => entries.push((run, recorded)),
        }
        entries
    })?;
    let mut input = comment_input(
        conversation,
        run_id,
        engine(),
        "note",
        format!(
            "**{} is no longer approved.** This turn {} one of its test cases, and any change to an \
             approved module's test cases withdraws its approval — the cases are no longer the ones that were approved. Steps that run it \
             stop, and no pipeline naming it publishes, until it is approved again. Approving runs every case and names any that fail.",
            template(field(module, "name")),
            changed_verb(&withdrawn.change)
        ),
    );
    input.insert("id".into(), json!(id));
    post(store, input)
}

/// `scenarioApprovalWithdrawn(conversation, comment)`: the module whose approval this comment
/// records as withdrawn by the turn's case write, or `None`.
pub fn scenario_approval_withdrawn(conversation: &Value, comment: &Value) -> Option<Value> {
    if text(comment, "authorType") != Some("engine") {
        return None;
    }
    let run_id = match field(comment, "runId") {
        None | Some(Value::Null) => return None,
        run_id => template(run_id),
    };
    let (_, withdrawn) = withdrawn_by_of(conversation)
        .into_iter()
        .rev()
        .find(|(held, _)| *held == run_id)?;
    (withdrawn.record_id.as_deref() == text(comment, "id"))
        .then(|| json!({ "moduleId": withdrawn.module_id }))
}

/// `quotedLines(code, ranges)`: the module's own lines, quoted from its code as saved now.
fn quoted_lines(code: &str, ranges: &[Value]) -> String {
    let lines: Vec<&str> = code.split('\n').collect();
    let count = lines.len();
    let width = count.to_string().len();
    ranges
        .iter()
        .map(|range| {
            let from = field(range, "from")
                .and_then(Value::as_f64)
                .unwrap_or(f64::NAN);
            let to = field(range, "to")
                .and_then(Value::as_f64)
                .unwrap_or(f64::NAN);
            let start = from.min(to);
            let end = from.max(to).min(count as f64);
            if start > count as f64 {
                return format!(
                    "_Lines {}–{} are past the end of the module, which has {count}._",
                    number(from),
                    number(to)
                );
            }
            // `lines.slice(start - 1, end)`: both whole numbers of at least one here.
            let first = (start as usize).saturating_sub(1);
            let last = (end as usize).max(first);
            let quoted: Vec<String> = lines[first..last]
                .iter()
                .enumerate()
                .map(|(index, line)| format!("{} | {line}", padded(start as usize + index, width)))
                .collect();
            fence(&quoted.join("\n"), "js")
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// `cell(text)`: one cell of a markdown table, as code, nothing in it able to break the row.
fn cell(value: Option<&Value>) -> String {
    let Some(value) = value else {
        return "—".to_owned();
    };
    let raw = template(Some(value)).replace('|', "\\|").replace('`', "'");
    let mut collapsed = String::with_capacity(raw.len());
    let mut in_space = false;
    for character in raw.chars() {
        if eo_js::is_js_whitespace(character) {
            if !in_space {
                collapsed.push(' ');
            }
            in_space = true;
        } else {
            collapsed.push(character);
            in_space = false;
        }
    }
    format!("`{collapsed}`")
}

/// The last `count` UTF-16 code units of a text (`text.slice(-count)`).
fn tail(text: &str, count: usize) -> String {
    let units: Vec<u16> = text.encode_utf16().collect();
    if units.len() <= count {
        return text.to_owned();
    }
    String::from_utf16_lossy(&units[units.len() - count..])
}

/// `renderEvidence(module, failed, diagnosis)`: the evidence for a failing case.
fn render_evidence(module: &Value, failed: &Value, diagnosis: Option<&Value>) -> String {
    let failure = match field(failed, "failure") {
        None | Some(Value::Null) => "(no message)".to_owned(),
        failure => template(failure),
    };
    let mut parts = vec![
        format!(
            "**Why “{}” failed**",
            template(field(failed, "description"))
        ),
        String::new(),
        "The failing assertion:".to_owned(),
        String::new(),
        fence(&failure, ""),
    ];
    let diagnosis = diagnosis.filter(|diagnosis| !diagnosis.is_null());
    if let Some(diagnosis) = diagnosis {
        let calls = |key: &str| {
            field(diagnosis, key)
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or_default()
        };
        let (scripted, made) = (calls("scripted"), calls("made"));
        let rows = scripted.len().max(made.len());
        parts.extend([
            String::new(),
            "The `ctx.exec` calls the case scripted, against the ones the module made:".to_owned(),
            String::new(),
        ]);
        if rows == 0 {
            parts.push("_The case scripted none, and the module made none._".to_owned());
        } else {
            parts.push("| # | Scripted by the case | Made by the module | |".to_owned());
            parts.push("| --- | --- | --- | --- |".to_owned());
            for index in 0..rows {
                let (one, other) = (scripted.get(index), made.get(index));
                parts.push(format!(
                    "| {} | {} | {} | {} |",
                    index + 1,
                    cell(one),
                    cell(other),
                    if super::same(one, other) { "" } else { "≠" }
                ));
            }
        }
    } else {
        parts.extend([
            String::new(),
            "_This turn did not say which `ctx.exec` calls or which lines of the module are involved._"
                .to_owned(),
        ]);
    }
    let output = template(field(failed, "output"));
    let output = crate::ported::js_trim(&output);
    parts.extend([
        String::new(),
        "What the module printed during the case:".to_owned(),
        String::new(),
        if output.is_empty() {
            "_Nothing._".to_owned()
        } else {
            fence(&tail(output, EVIDENCE_OUTPUT_CHARS), "")
        },
    ]);
    if let Some(diagnosis) = diagnosis {
        parts.extend([
            String::new(),
            format!("The lines of {} involved:", template(field(module, "name"))),
            String::new(),
            quoted_lines(
                &template(field(module, "code")),
                field(diagnosis, "lines")
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or_default(),
            ),
        ]);
    }
    parts.join("\n")
}

// ── A proposed change ───────────────────────────────────────────────

/// `postChangeCard(db, conversation, agentId, runId, initiationId, drawn, record)`: the card a
/// person reads before applying a change, with what it was drawn against kept under its id; or,
/// for a change that cannot be shown, a rejection carrying the reason.
fn post_change_card(
    store: &Store,
    conversation: &Value,
    agent_id: &str,
    run_id: &str,
    initiation_id: &Value,
    drawn: &Value,
    record: Map<String, Value>,
) -> Outcome<()> {
    if field(drawn, "ok") != Some(&Value::Bool(true)) {
        let mut input = comment_input(
            conversation,
            run_id,
            agent_author(agent_id),
            "rejection",
            template(field(drawn, "reason")),
        );
        input.insert("parentId".into(), initiation_id.clone());
        return post(store, input);
    }
    let id = store.new_id();
    let current = get_item(store, &id_of(conversation))?.unwrap_or_else(|| conversation.clone());
    let mut scope = scope_of(&current);
    let mut changes = fields_of(scope.get(CHANGES_FIELD));
    let mut entry = record;
    for (key, value) in spread(field(drawn, "base")) {
        entry.insert(key, value);
    }
    changes.insert(id.clone(), Value::Object(entry));
    scope.insert(CHANGES_FIELD.into(), Value::Object(changes));
    update_scope(store, &current, scope)?;

    let mut input = comment_input(
        conversation,
        run_id,
        agent_author(agent_id),
        PROPOSAL_KIND,
        template(field(drawn, "body")),
    );
    input.insert("id".into(), json!(id));
    input.insert("parentId".into(), initiation_id.clone());
    post(store, input)
}

/// `scenarioCardChange(db, conversation, commentId)`: the change a scenario card proposes and what
/// it was drawn against (`Ok((change, base))`), or why there is none to read.
fn scenario_card_change(
    deps: Deps<'_>,
    conversation: &Value,
    comment_id: &str,
) -> Outcome<Result<(Value, Option<Value>), String>> {
    let store = deps.store;
    let comment = comments::list_comments_for_item(store, &id_of(conversation))?
        .into_iter()
        .find(|entry| text(entry, "id") == Some(comment_id));
    let Some(comment) = comment else {
        return Ok(Err("That card is not a change to the module.".to_owned()));
    };
    if !is_scenario_change_card(store, &comment)? {
        return Ok(Err("That card is not a change to the module.".to_owned()));
    }
    let base = scope_of(conversation)
        .get(CHANGES_FIELD)
        .filter(|recorded| recorded.is_object())
        .and_then(|recorded| field(recorded, comment_id))
        .cloned();
    let run = match field(&comment, "runId") {
        Some(Value::String(run_id)) if !run_id.is_empty() => runs::get_run(store, run_id)?,
        _ => None,
    };
    let result = run
        .as_ref()
        .and_then(|run| field(run, "result"))
        .cloned()
        .unwrap_or(Value::Null);
    let parsed = core_execution_rs::port::parsed_result_of(result)
        .map_err(crate::core::memory::js::thrown)?;
    let parsed = scenario_output(&parsed);

    let proposal_id = base
        .as_ref()
        .filter(|base| base.is_object())
        .and_then(|base| text(base, "proposalId"))
        .filter(|id| !id.is_empty());
    if let Some(proposal_id) = proposal_id {
        let module_id = scenario_module_id_of(conversation);
        let named = parsed
            .as_ref()
            .is_some_and(|parsed| text(parsed, "changeProposalId") == Some(proposal_id));
        let (Some(run), Some(module_id), true) = (&run, module_id, named) else {
            return Ok(Err(
                "The run behind this card no longer names the proposal it was drawn from."
                    .to_owned(),
            ));
        };
        let resolved = deps.ask(
            "resolveModuleChangeProposal",
            vec![
                json!(proposal_id),
                json!({
                    "itemId": field(conversation, "id").cloned().unwrap_or(Value::Null),
                    "runId": field(run, "id").cloned().unwrap_or(Value::Null),
                    "moduleId": module_id,
                }),
            ],
        )?;
        if field(&resolved, "ok") == Some(&Value::Bool(true)) {
            let change = field(&resolved, "proposal")
                .and_then(|proposal| field(proposal, "change"))
                .cloned()
                .unwrap_or(Value::Null);
            return Ok(Ok((change, base)));
        }
        return Ok(Err(template(field(&resolved, "reason"))));
    }

    match parsed
        .as_ref()
        .and_then(|parsed| field(parsed, "change"))
        .filter(|change| !change.is_null())
    {
        Some(change) => Ok(Ok((change.clone(), base))),
        None => Ok(Err(
            "The run behind this card no longer has a readable change.".to_owned(),
        )),
    }
}

/// `scenarioChangeFor(db, conversation, commentId)`: the change a scenario card proposes, or
/// `None` for a message that is not one. Read only.
pub fn scenario_change_for(
    deps: Deps<'_>,
    conversation: &Value,
    comment_id: &str,
) -> Outcome<Option<Value>> {
    Ok(scenario_card_change(deps, conversation, comment_id)?
        .ok()
        .map(|(change, _)| change))
}

/// `applyScenarioChange(db, conversation, commentId)`: what a change card proposed, saved — the
/// person having pressed Apply — or why not.
pub fn apply_scenario_change(
    deps: Deps<'_>,
    conversation: &Value,
    comment_id: &str,
) -> Outcome<Value> {
    let store = deps.store;
    let not_a_card =
        || json!({ "ok": false, "reason": "That card is not a change to the module." });
    let comment = comments::list_comments_for_item(store, &id_of(conversation))?
        .into_iter()
        .find(|entry| text(entry, "id") == Some(comment_id));
    let Some(comment) = comment else {
        return Ok(not_a_card());
    };
    if !is_scenario_change_card(store, &comment)? {
        return Ok(not_a_card());
    }
    let found = match scenario_module_id_of(conversation) {
        None => None,
        Some(module_id) => Some(scenario_module(store, &module_id)?),
    };
    let module = match &found {
        Some(found) if field(found, "ok") == Some(&Value::Bool(true)) => {
            field(found, "module").cloned().unwrap_or(Value::Null)
        }
        _ => {
            let reason = found
                .as_ref()
                .and_then(|found| field(found, "reason"))
                .filter(|reason| !reason.is_null())
                .map_or_else(
                    || "This conversation is not about a module.".to_owned(),
                    |reason| template(Some(reason)),
                );
            return Ok(json!({ "ok": false, "reason": reason }));
        }
    };
    match scenario_card_change(deps, conversation, comment_id)? {
        Err(reason) => Ok(json!({ "ok": false, "reason": reason })),
        Ok((change, base)) => apply_module_change(
            deps,
            &module,
            &change,
            base.as_ref(),
            &ChangeCases::default(),
        ),
    }
}
