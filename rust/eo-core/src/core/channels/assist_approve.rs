//! The two presses that approve modules and publish in one act (rust/W8.md LC-1), answered where
//! the chat's view is (`assist_view`), so only where no backend is spawned, as C8b's, LA-3's and
//! LB-3's presses.
//!
//! - `assist:approveAndPublish` — `approveAndPublishAssistDraft` (EO-581): every unapproved module
//!   a draft card needs has its tests run and is held to `judgeModuleForApproval`; then, in one
//!   transaction, the draft read again, each module checked to be what its tests ran against and
//!   approved, and the pipeline published, its held template update resolved after the commit.
//! - `assist:publishTrial` — `publishTrialCommand` (EO-588): the same two halves for the draft a
//!   conversation has been testing, read from the trial (`trials::publish_card`): every module
//!   the published graph runs judged, a draft copy given the name of the module it replaces, each
//!   module step pinned to the version it tested; then what was proven filed under the card and
//!   the trial discarded through the item-delete path.
//!
//! A module's tests run in the core's one runner (`core.channels.runModuleTests`, W8 C5's queue
//! `modules:approve` uses) and the trial is discarded by the core's channels
//! (`core.channels.discardTrial`), both reached through [`Seams`], which a replay answers from
//! its recording. Nothing is approved unless everything is published (invariant 8: every refusal
//! is said on the card's answer).

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use serde_json::{Map, Value, json};

use super::assist_publish::{
    assist_draft_published, conversation_for_write, create_and_save_pipeline, errors_of,
    internal_error, metadata_locked_reason, on_the_record, read_draft, read_draft_with_record,
    save_with_removed, with_entry_rules,
};
use super::assist_view::AssistView;
use super::checks::{Checked, done, string};
use super::comments::with_deps;
use super::modules::{
    MODULE_COVERAGE_BAR, follow::follow_approved_module, judge_with, still_as_judged,
};
use crate::core::repo::module_writes::{approve_module, module_row};
use crate::core::roles::assist_cards::{assist_card_of, card_outcome, file_card_outcome};
use crate::core::roles::conversation_view::{Kind, approvable_ids};
use crate::core::roles::prompts::ASSIST_STEP;
use crate::core::store::sql::{all, bound, first, js};
use crate::core::store::{Outcome, Store, Thrown, comments, items};
use crate::core::supervisor::seams::LocalFuture;
use crate::core::trials::publish_card::{TrialPublishRead, read_trial_publish};
use crate::ported::{expected, object, ok, refused};

/// The presses answered here, where the view is installed.
pub const CHANNELS: [&str; 2] = ["assist:approveAndPublish", "assist:publishTrial"];

/// `TRIAL_PUBLISH_CARD_KIND`.
// recorded-literal: the constant TRIAL_PUBLISH_CARD_KIND from @eo/core
const TRIAL_PUBLISH_CARD_KIND: &str = "trialPublish";

fn s(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// A JavaScript number as a template literal writes it.
fn js_number(value: &Value) -> String {
    eo_js::Js::of(value).to_js_string()
}

/// What the two presses reach beyond the database: the module test runner and the trial's discard.
pub trait Seams {
    /// `runner.run(moduleId)`: `{ run, fingerprint, problem }`.
    fn run_tests(&self, module_id: &str) -> LocalFuture<Value>;
    /// `discardTrial(...)`'s answer, or `None` where nothing here can discard one (the
    /// TypeScript's handler without attachment storage).
    fn discard_trial(&self, trial_pipeline_id: &str) -> LocalFuture<Outcome<Option<Value>>>;
}

/// The core's own: its runner and its channels, asked over the actor.
struct CoreSeams(Rc<AssistView>);

impl Seams for CoreSeams {
    fn run_tests(&self, module_id: &str) -> LocalFuture<Value> {
        let core = self.0.core();
        let module_id = module_id.to_owned();
        Box::pin(async move {
            let Some(core) = core else {
                return json!({ "run": null, "problem": "The module host is not available in this build." });
            };
            core.call(
                "core.channels.runModuleTests",
                json!({ "moduleId": module_id }),
            )
            .await
            .unwrap_or_else(|error| json!({ "run": null, "problem": error }))
        })
    }
    fn discard_trial(&self, trial_pipeline_id: &str) -> LocalFuture<Outcome<Option<Value>>> {
        let core = self.0.core();
        let trial = trial_pipeline_id.to_owned();
        Box::pin(async move {
            let Some(core) = core else {
                return Ok(None);
            };
            core.call(
                "core.channels.discardTrial",
                json!({ "trialPipelineId": trial }),
            )
            .await
            .map(Some)
            .map_err(Thrown)
        })
    }
}

// ── Payloads ────────────────────────────────────────────────────────

/// What either press was sent.
pub struct Input {
    conversation: String,
    message: String,
    index: f64,
    acknowledged: Vec<String>,
}

/// `z.array(z.string()).default([])`.
fn acknowledged(fields: &Map<String, Value>, issues: &mut Vec<String>) -> Option<Vec<String>> {
    match fields.get("acknowledgeLowCoverage") {
        None => Some(Vec::new()),
        Some(Value::Array(items)) => super::checks::strings_of(items, issues),
        other => {
            issues.push(expected("array", other));
            None
        }
    }
}

/// `z.number().int().min(0).default(0)`.
fn index(fields: &Map<String, Value>, issues: &mut Vec<String>) -> Option<f64> {
    match fields.get("index") {
        None => Some(0.0),
        Some(Value::Number(number)) => {
            let number = number.as_f64().unwrap_or(f64::NAN);
            let before = issues.len();
            if number.fract() != 0.0 || !number.is_finite() {
                issues.push("Invalid input: expected int, received number".into());
            }
            if number < 0.0 {
                issues.push("Too small: expected number to be >=0".into());
            }
            (issues.len() == before).then_some(number)
        }
        other => {
            issues.push(expected("number", other));
            None
        }
    }
}

/// `assist:approveAndPublish`'s and `assist:publishTrial`'s request schemas.
fn input(channel: &str, payload: Option<&Value>) -> Checked<Input> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let conversation = string(fields, "conversationId", &mut issues);
    let message = string(fields, "messageId", &mut issues);
    let index = if channel == "assist:publishTrial" {
        index(fields, &mut issues)
    } else {
        Some(0.0)
    };
    let acknowledged = acknowledged(fields, &mut issues);
    done(
        match (conversation, message, index, acknowledged) {
            (Some(conversation), Some(message), Some(index), Some(acknowledged)) => Some(Input {
                conversation,
                message,
                index,
                acknowledged,
            }),
            _ => None,
        },
        issues,
    )
}

/// One of [`CHANNELS`], in the `IpcResult` envelope, with the core's runner and discard.
pub fn answer(view: &Rc<AssistView>, channel: &str, payload: Option<&Value>) -> LocalFuture<Value> {
    let seams = CoreSeams(Rc::clone(view));
    let view = Rc::clone(view);
    let channel = channel.to_owned();
    let payload = payload.cloned();
    Box::pin(async move { answer_with(&view, &seams, &channel, payload.as_ref()).await })
}

/// [`answer`] through `seams`: what a replay answers from its recording.
pub async fn answer_with(
    view: &Rc<AssistView>,
    seams: &dyn Seams,
    channel: &str,
    payload: Option<&Value>,
) -> Value {
    let input = match input(channel, payload) {
        Err(issues) => return refused(channel, issues),
        Ok(input) => input,
    };
    let answered = if channel == "assist:publishTrial" {
        publish_trial(view, seams, &input).await
    } else {
        approve_and_publish(view, seams, &input).await
    };
    match answered {
        Ok(answer) => {
            // Both handlers: a write to the configuration, and the chat it answers in.
            if answer["saved"] == true {
                view.store().push("config:changed", json!({}));
                view.store().push("items:changed", json!({}));
            }
            ok(answer)
        }
        Err(Thrown(error)) => internal_error(channel, &error),
    }
}

// ── What both presses share ─────────────────────────────────────────

/// A module whose tests passed: what was judged, and the fingerprint its run was taken against.
struct Judged {
    id: String,
    name: String,
    fingerprint: String,
}

/// Each module judged in the order given — `{ id, slug, name }` — with the outcomes the card shows.
async fn judge_all(
    store: &Store,
    seams: &dyn Seams,
    modules: &[Value],
    acknowledged: &[String],
) -> Outcome<(Vec<Judged>, Vec<Value>)> {
    let run = |module_id: &str| seams.run_tests(module_id);
    let mut judged = Vec::new();
    let mut outcomes = Vec::new();
    for module in modules {
        let id = s(&module["id"]);
        let ack = acknowledged.contains(&id);
        match judge_with(store, &run, &id, ack).await? {
            Ok((now, fingerprint, line_coverage)) => {
                judged.push(Judged {
                    id: id.clone(),
                    name: s(&now["name"]),
                    fingerprint,
                });
                outcomes.push(json!({
                    "id": id, "slug": module["slug"], "name": module["name"],
                    "outcome": "passed", "problem": null, "lineCoverage": line_coverage,
                }));
            }
            Err(answer) => {
                let outcome = if answer["coverageAcknowledgementNeeded"] == true {
                    "coverage"
                } else {
                    "refused"
                };
                outcomes.push(json!({
                    "id": id, "slug": module["slug"], "name": module["name"],
                    "outcome": outcome, "problem": answer["problem"], "lineCoverage": answer["lineCoverage"],
                }));
            }
        }
    }
    Ok((judged, outcomes))
}

/// The refusal a judging that did not pass answers with, if any: a module refused, else the
/// coverage the person has not confirmed.
fn judging_refusal(outcomes: &[Value], publish: &str) -> Option<(String, Vec<Value>)> {
    let refused: Vec<&Value> = outcomes
        .iter()
        .filter(|outcome| outcome["outcome"] == "refused")
        .collect();
    if !refused.is_empty() {
        let mut lines = vec!["Nothing was approved and nothing was published.".to_owned()];
        lines.extend(refused.iter().map(|outcome| match &outcome["problem"] {
            Value::Null => format!("\"{}\" was not approved.", s(&outcome["name"])),
            problem => s(problem),
        }));
        return Some((lines.join("\n"), Vec::new()));
    }
    let coverage: Vec<Value> = outcomes
        .iter()
        .filter(|outcome| outcome["outcome"] == "coverage")
        .map(|outcome| {
            let line = if outcome["lineCoverage"].is_null() {
                json!(0)
            } else {
                outcome["lineCoverage"].clone()
            };
            json!({ "id": outcome["id"], "name": outcome["name"], "lineCoverage": line })
        })
        .collect();
    if coverage.is_empty() {
        return None;
    }
    let named: Vec<String> = coverage
        .iter()
        .map(|module| {
            format!(
                "\"{}\" ({}%)",
                s(&module["name"]),
                js_number(&module["lineCoverage"])
            )
        })
        .collect();
    Some((
        format!(
            "Every test case passed, but line coverage of {} is under the {}% bar. Nothing has been approved or published: confirm the figure to {publish} anyway.",
            named.join(", "),
            js_number(&json!(MODULE_COVERAGE_BAR))
        ),
        coverage,
    ))
}

/// `PublishRefused`: a write that stopped, taking everything it wrote back with it.
enum Stop {
    Refused(String),
    Thrown(Thrown),
}

impl From<Thrown> for Stop {
    fn from(thrown: Thrown) -> Self {
        Stop::Thrown(thrown)
    }
}

/// `db.transaction(fn)` over store calls: committed when it answers, rolled back when it stops.
fn in_transaction<T>(
    store: &Store,
    work: impl FnOnce() -> Result<T, Stop>,
) -> Outcome<Result<T, String>> {
    store.begin()?;
    match work() {
        Ok(done) => {
            store.end(true)?;
            Ok(Ok(done))
        }
        Err(stop) => {
            let _ = store.end(false);
            match stop {
                Stop::Refused(problem) => Ok(Err(problem)),
                Stop::Thrown(thrown) => Err(thrown),
            }
        }
    }
}

fn module_now(store: &Store, id: &str) -> Outcome<Option<Value>> {
    store.read(|connection| module_row(connection, id))
}

/// `approveModule(db, id)`.
fn approve(store: &Store, id: &str) -> Outcome<()> {
    let at = store.now();
    store.write(|connection| approve_module(store, connection, id, at))
}

/// `updatePipelineCommand(db, { id, name?, icon? })` inside the caller's transaction: the card's
/// name and icon for the pipeline, by what `pipelines:update` writes.
fn rename_pipeline(store: &Store, pipeline_id: &str, rename: &Value, icon: &Value) -> Outcome<()> {
    let now = store.now();
    store.write(|connection| {
        if first(
            connection,
            "SELECT id FROM pipelines WHERE pipelines.id = ?1",
            &[bound(pipeline_id)],
        )?
        .is_none()
        {
            return Err(crate::core::store::refuse(format!(
                "no pipeline {pipeline_id}"
            )));
        }
        let mut sets = vec!["updated_at = ?2".to_owned()];
        let mut values: Vec<rusqlite::types::Value> = vec![
            rusqlite::types::Value::Text(pipeline_id.to_owned()),
            rusqlite::types::Value::Integer(now),
        ];
        if let Value::String(name) = rename {
            values.push(rusqlite::types::Value::Text(name.clone()));
            sets.push(format!("name = ?{}", values.len()));
        }
        if let Value::String(icon) = icon {
            values.push(rusqlite::types::Value::Text(icon.clone()));
            sets.push(format!("icon = ?{}", values.len()));
        }
        connection.execute(
            &format!("UPDATE pipelines SET {} WHERE id = ?1", sets.join(", ")),
            rusqlite::params_from_iter(values),
        )?;
        Ok(())
    })
}

/// `savePipeline(db, engine, input, onStepsRemoved)` into the pipeline that exists: the graph's
/// steps, routes, entry, rules and definitions, the steps it left unreachable kept for after the
/// commit.
fn save_into(
    view: &AssistView,
    pipeline_id: &str,
    graph: &Value,
    removed: &RefCell<Vec<String>>,
) -> Result<(), Stop> {
    let mut input = json!({
        "pipelineId": pipeline_id,
        "steps": graph["steps"],
        "routes": graph["routes"],
        "entryStepId": graph["entryStepId"].as_str().unwrap_or(""),
    });
    input = with_entry_rules(input, graph);
    if graph["actions"]
        .as_array()
        .is_some_and(|actions| !actions.is_empty())
    {
        input["actions"] = graph["actions"].clone();
    }
    if !graph["restoredFrom"].is_null() {
        input["restoredFrom"] = graph["restoredFrom"].clone();
    }
    let saved = save_with_removed(view.store(), &input, &|step_ids| {
        removed.borrow_mut().extend(step_ids);
    })?;
    if saved["saved"] != true {
        return Err(Stop::Refused(errors_of(&saved)));
    }
    view.supervisor().notify_state_change(None);
    Ok(())
}

/// `onStepsRemoved`: the secrets of steps nothing can reach any more, after the commit.
fn clear_removed(removed: &RefCell<Vec<String>>) {
    let removed = removed.borrow();
    if removed.is_empty() {
        return;
    }
    if let Some(root) = super::pipelines::module_secrets() {
        super::pipelines::save::clear_step_secrets(&root, &removed);
    }
}

fn chat_project(store: &Store, conversation: &Value) -> Outcome<Value> {
    store.read(|connection| {
        crate::core::repo::projects::chat_pipeline_project_id(
            connection,
            &conversation["projectId"],
        )
    })
}

// ── assist:approveAndPublish ────────────────────────────────────────

/// `approveAndPublishAssistDraft(db, engine, runner, record, input, { place, onStepsRemoved })`.
async fn approve_and_publish(
    view: &Rc<AssistView>,
    seams: &dyn Seams,
    input: &Input,
) -> Outcome<Value> {
    let store = view.store();
    let place = on_the_record();
    let refuse = |problem: String, modules: Vec<Value>, coverage: Vec<Value>| {
        json!({
            "saved": false, "pipelineId": null, "created": false, "renamed": false,
            "problem": problem, "modules": modules, "coverage": coverage,
        })
    };
    let conversation = conversation_for_write(store, &input.conversation)?;

    let read = read_draft_with_record(view, &input.conversation, &input.message).await?;
    if !read["problem"].is_null() {
        return Ok(refuse(s(&read["problem"]), Vec::new(), Vec::new()));
    }
    if read["updateConflictOnRecord"] == true {
        return Ok(refuse(
            "This draft resolves a template update your organisation's record holds, which is published on the record rather than here, so its modules cannot be approved in the same step. \
             Nothing was approved or published. Approve the modules in Settings → Modules, then publish the draft."
                .into(),
            Vec::new(),
            Vec::new(),
        ));
    }
    let waiting = read["waiting"].as_array().cloned().unwrap_or_default();
    let gone: Vec<Value> = waiting
        .iter()
        .filter(|module| module["state"] == "gone" || module["id"].is_null())
        .cloned()
        .collect();
    if !gone.is_empty() {
        return Ok(refuse(
            crate::core::roles::assist_drafts::modules_waiting_reason(&gone),
            Vec::new(),
            Vec::new(),
        ));
    }

    // 1. Judge every module, in the order the card lists them.
    let (judged, outcomes) = judge_all(store, seams, &waiting, &input.acknowledged).await?;
    if let Some((problem, coverage)) = judging_refusal(&outcomes, "approve and publish") {
        return Ok(refuse(problem, outcomes, coverage));
    }

    // 2. Write, all of it or none of it.
    let removed = RefCell::new(Vec::new());
    let written = in_transaction(store, || {
        let mut approved_here = Vec::new();
        let again = read_draft(view, &input.conversation, &input.message, place)?;
        if !again["problem"].is_null() {
            return Err(Stop::Refused(s(&again["problem"])));
        }
        let judged_ids: HashSet<&str> = judged
            .iter()
            .map(|judgement| judgement.id.as_str())
            .collect();
        let unjudged: Vec<String> = again["waiting"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|module| {
                module["state"] == "gone"
                    || module["id"].is_null()
                    || !judged_ids.contains(s(&module["id"]).as_str())
            })
            .map(|module| format!("\"{}\"", s(&module["name"])))
            .collect();
        if !unjudged.is_empty() {
            return Err(Stop::Refused(format!(
                "The draft now needs {}, whose tests did not run with the others. Press Approve and publish again.",
                unjudged.join(", ")
            )));
        }
        for judgement in &judged {
            if !still_as_judged(store, &judgement.id, &judgement.fingerprint)? {
                return Err(Stop::Refused(format!(
                    "\"{}\" changed while the tests were running, so that run is not about what is saved now. Press Approve and publish again to test what is saved.",
                    judgement.name
                )));
            }
            if module_now(store, &judgement.id)?
                .is_some_and(|module| module["approvedAt"].is_null())
            {
                approve(store, &judgement.id)?;
                approved_here.push(judgement.id.clone());
            }
        }
        let follow = || -> Outcome<()> {
            for module_id in &approved_here {
                follow_approved_module(store, module_id, place)?;
            }
            Ok(())
        };
        if !again["newPipelineName"].is_null() {
            let project = chat_project(store, &conversation)?;
            let pipeline_id = create_and_save_pipeline(
                store,
                view.supervisor(),
                &project,
                &again["newPipelineName"],
                &again,
            )?
            .map_err(Stop::Refused)?;
            follow()?;
            return Ok((pipeline_id, true, false, false));
        }
        let Value::String(pipeline_id) = &again["pipelineId"] else {
            return Err(Stop::Refused(
                "That draft names no pipeline to publish into.".into(),
            ));
        };
        save_into(view, pipeline_id, &again, &removed)?;
        let renamed = !again["rename"].is_null() || !again["icon"].is_null();
        if renamed {
            rename_pipeline(store, pipeline_id, &again["rename"], &again["icon"])?;
        }
        follow()?;
        Ok((
            pipeline_id.clone(),
            false,
            renamed,
            !again["updateConflictId"].is_null(),
        ))
    })?;
    let (pipeline_id, created, renamed, resolve_conflict) = match written {
        Ok(written) => written,
        Err(problem) => {
            return Ok(refuse(
                format!("Nothing was approved and nothing was published: {problem}"),
                outcomes,
                Vec::new(),
            ));
        }
    };
    clear_removed(&removed);
    let problem = if resolve_conflict {
        assist_draft_published(view, &input.conversation, &input.message)?["problem"].clone()
    } else {
        Value::Null
    };
    Ok(json!({
        "saved": true, "pipelineId": pipeline_id, "created": created, "renamed": renamed,
        "problem": problem, "modules": outcomes, "coverage": [],
    }))
}

// ── assist:publishTrial ─────────────────────────────────────────────

thread_local! {
    /// `pressing`: the cards being pressed now, so a second press of one waits for none.
    static PRESSING: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
}

/// Holds `pressingKey(messageId, index)` while it lives.
struct Pressing(String);

impl Pressing {
    fn claim(message_id: &str, index: f64) -> Option<Self> {
        let key = format!("{message_id}#{}", js_number(&json!(index)));
        PRESSING
            .with(|pressing| pressing.borrow_mut().insert(key.clone()))
            .then_some(Pressing(key))
    }
}

impl Drop for Pressing {
    fn drop(&mut self) {
        PRESSING.with(|pressing| pressing.borrow_mut().remove(&self.0));
    }
}

/// `cardClosed(db, conversation, messageId, index)`: why the card can no longer be pressed.
fn card_closed(
    view: &AssistView,
    conversation: &Value,
    message_id: &str,
    index: f64,
) -> Outcome<Option<String>> {
    let pressed = with_deps(view.store(), view.supervisor(), |deps| {
        card_outcome(deps, conversation, message_id, index, None)
    })?;
    if !pressed.is_null() {
        return Ok(Some("That card has already been pressed.".into()));
    }
    let open = with_deps(view.store(), view.supervisor(), |deps| {
        approvable_ids(deps, conversation, Kind::Assist, None)
    })?;
    if !open.contains(message_id) {
        return Ok(Some(
            "That card has been superseded by a newer reply. Read the latest and press that one instead.".into(),
        ));
    }
    Ok(None)
}

fn read_publish(view: &AssistView, conversation: &Value) -> Outcome<TrialPublishRead> {
    with_deps(view.store(), view.supervisor(), |deps| {
        read_trial_publish(deps, conversation)
    })
}

/// `defaultModuleVersion(db, moduleId)`: its newest approved version, else its newest.
fn default_module_version(store: &Store, module_id: &str) -> Outcome<Value> {
    store.read(|connection| {
        let rows = all(
            connection,
            "SELECT number, approved_at FROM module_versions WHERE module_versions.module_id = ?1 \
             ORDER BY module_versions.number ASC",
            &[bound(module_id)],
        )?;
        let chosen = rows
            .iter()
            .rev()
            .find(|row| row[1] != rusqlite::types::Value::Null)
            .or_else(|| rows.last());
        Ok(chosen.map_or(Value::Null, |row| js(&row[0])))
    })
}

/// `currentVersion(db, pipelineId)?.number`.
fn current_version_number(store: &Store, pipeline_id: &str) -> Outcome<Value> {
    store.read(|connection| {
        Ok(first(
            connection,
            "SELECT pipeline_versions.number FROM pipelines JOIN pipeline_versions \
             ON pipeline_versions.id = pipelines.current_version_id WHERE pipelines.id = ?1",
            &[bound(pipeline_id)],
        )?
        .map_or(Value::Null, |row| js(&row[0])))
    })
}

/// What the write of a trial's publish came to.
struct Published {
    pipeline_id: String,
    created: bool,
    name: String,
    replaced: Vec<(String, String)>,
    approved: Vec<String>,
}

/// `publishTrialCommand(db, engine, runner, deps, input, { onStepsRemoved, isTheRecord })`.
async fn publish_trial(view: &Rc<AssistView>, seams: &dyn Seams, input: &Input) -> Outcome<Value> {
    let store = view.store();
    let place = on_the_record();
    let refuse = |problem: String, modules: Vec<Value>, coverage: Vec<Value>| {
        json!({
            "saved": false, "pipelineId": null, "created": false,
            "problem": problem, "modules": modules, "coverage": coverage,
        })
    };
    let conversation = conversation_for_write(store, &input.conversation)?;
    let message_id = input.message.as_str();
    let index = input.index;
    let comment = comments::get_comment(store, message_id)?;
    let is_card = match &comment {
        Some(comment) if comment["itemId"] == conversation["id"] => {
            with_deps(store, view.supervisor(), |deps| {
                assist_card_of(deps, &conversation, comment, index, None)
            })?
            .is_some_and(|card| card["kind"] == TRIAL_PUBLISH_CARD_KIND)
        }
        _ => false,
    };
    let Some(comment) = comment.filter(|_| is_card) else {
        return Ok(refuse(
            "That message is not a publish card.".into(),
            Vec::new(),
            Vec::new(),
        ));
    };
    if let Some(closed) = card_closed(view, &conversation, message_id, index)? {
        return Ok(refuse(closed, Vec::new(), Vec::new()));
    }

    let (card, trial_id, graph) = match read_publish(view, &conversation)? {
        TrialPublishRead::Problem(problem) => return Ok(refuse(problem, Vec::new(), Vec::new())),
        TrialPublishRead::Read {
            view: card,
            live,
            graph,
        } => (card, s(&live.trial["id"]), graph),
    };
    if !card["problem"].is_null() {
        return Ok(refuse(
            format!(
                "Nothing was approved and nothing was published: {}",
                s(&card["problem"])
            ),
            Vec::new(),
            Vec::new(),
        ));
    }
    if let Value::String(pipeline_id) = &graph["pipelineId"]
        && (!graph["rename"].is_null() || !graph["icon"].is_null())
    {
        let lock = crate::core::door::section_lock_for(
            store,
            "pipelines:update",
            Some(&json!({ "id": pipeline_id })),
        )?;
        if !lock.is_null() {
            return Ok(refuse(
                metadata_locked_reason(&lock, &graph["rename"], &graph["icon"]),
                Vec::new(),
                Vec::new(),
            ));
        }
    }

    let Some(_pressing) = Pressing::claim(message_id, index) else {
        return Ok(refuse(
            "That card is already being pressed.".into(),
            Vec::new(),
            Vec::new(),
        ));
    };

    // 1. Judge every module the published graph runs, one approved before included.
    let modules = card["modules"].as_array().cloned().unwrap_or_default();
    let (judged, outcomes) = judge_all(store, seams, &modules, &input.acknowledged).await?;
    if let Some((problem, coverage)) = judging_refusal(&outcomes, "approve and publish") {
        return Ok(refuse(problem, outcomes, coverage));
    }

    // 2. Write, all of it or none of it.
    let removed = RefCell::new(Vec::new());
    let written = in_transaction(store, || {
        let still = store
            .read(|connection| items::get_item(connection, &input.conversation))?
            .filter(|still| still["archivedAt"].is_null() && still["stepId"] == ASSIST_STEP);
        let Some(still) = still else {
            return Err(Stop::Refused(
                "The conversation was closed while the tests were running.".into(),
            ));
        };
        if card_closed(view, &still, message_id, index)?.is_some() {
            let pressed = with_deps(store, view.supervisor(), |deps| {
                card_outcome(deps, &still, message_id, index, None)
            })?;
            return Err(Stop::Refused(if pressed.is_null() {
                "That card was superseded by a newer reply while the tests were running. Read the latest and press that one instead.".into()
            } else {
                "That card was pressed elsewhere while the tests were running.".into()
            }));
        }
        let (again, again_trial, again_graph) = match read_publish(view, &still)? {
            TrialPublishRead::Problem(problem) => return Err(Stop::Refused(problem)),
            TrialPublishRead::Read {
                view: card,
                live,
                graph,
            } => (card, s(&live.trial["id"]), graph),
        };
        if again_trial != trial_id {
            return Err(Stop::Refused(
                "The draft under test changed while the tests were running. Read the card again."
                    .into(),
            ));
        }
        if !again["problem"].is_null() {
            return Err(Stop::Refused(s(&again["problem"])));
        }
        let again_modules = again["modules"].as_array().cloned().unwrap_or_default();
        let judged_ids: HashSet<&str> = judged
            .iter()
            .map(|judgement| judgement.id.as_str())
            .collect();
        let unjudged: Vec<String> = again_modules
            .iter()
            .filter(|module| !judged_ids.contains(s(&module["id"]).as_str()))
            .map(|module| format!("\"{}\"", s(&module["name"])))
            .collect();
        if !unjudged.is_empty() {
            return Err(Stop::Refused(format!(
                "The draft now runs {}, whose tests did not run with the others. Press Publish again.",
                unjudged.join(", ")
            )));
        }
        for judgement in &judged {
            if !still_as_judged(store, &judgement.id, &judgement.fingerprint)? {
                return Err(Stop::Refused(format!(
                    "\"{}\" changed while the tests were running, so that run is not about what is saved now. Press Publish again to test what is saved.",
                    judgement.name
                )));
            }
        }
        // A draft copy takes the place of the module it copied, under that module's name.
        let mut replaced = Vec::new();
        for module in &again_modules {
            let Value::Object(replaces) = &module["replaces"] else {
                continue;
            };
            let original = s(&replaces["name"]);
            if s(&module["name"]) != original {
                let at = store.now();
                store.write(|connection| {
                    connection.execute(
                        "UPDATE modules SET name = ?2, updated_at = ?3 WHERE id = ?1",
                        rusqlite::params![s(&module["id"]), original, at],
                    )?;
                    Ok(())
                })?;
            }
            replaced.push((s(&module["name"]), original));
        }
        let mut approved = Vec::new();
        let mut approved_ids = Vec::new();
        for judgement in &judged {
            if module_now(store, &judgement.id)?
                .is_none_or(|module| !module["approvedAt"].is_null())
            {
                continue;
            }
            approve(store, &judgement.id)?;
            approved.push(
                module_now(store, &judgement.id)?
                    .map_or_else(|| judgement.name.clone(), |module| s(&module["name"])),
            );
            approved_ids.push(judgement.id.clone());
        }
        let follow = || -> Outcome<()> {
            for module_id in &approved_ids {
                follow_approved_module(store, module_id, place)?;
            }
            Ok(())
        };

        // Each module step pinned to the version it tested, now approved (EO-770).
        let mut published = again_graph;
        let mut steps = Vec::new();
        for step in published["steps"].as_array().cloned().unwrap_or_default() {
            let mut step = step;
            if step["type"] == "module"
                && let Value::String(module_id) = &step["entryAction"]
            {
                let version = default_module_version(store, module_id)?;
                step["moduleVersion"] = version;
            }
            steps.push(step);
        }
        published["steps"] = Value::Array(steps);
        if !published["newPipelineName"].is_null() {
            let project = chat_project(store, &conversation)?;
            let pipeline_id = create_and_save_pipeline(
                store,
                view.supervisor(),
                &project,
                &published["newPipelineName"],
                &published,
            )?
            .map_err(Stop::Refused)?;
            follow()?;
            return Ok(Published {
                pipeline_id,
                created: true,
                name: s(&published["newPipelineName"]),
                replaced,
                approved,
            });
        }
        let Value::String(pipeline_id) = &published["pipelineId"] else {
            return Err(Stop::Refused(
                "That draft names no pipeline to publish into.".into(),
            ));
        };
        save_into(view, pipeline_id, &published, &removed)?;
        if !published["rename"].is_null() || !published["icon"].is_null() {
            rename_pipeline(store, pipeline_id, &published["rename"], &published["icon"])?;
        }
        follow()?;
        Ok(Published {
            pipeline_id: pipeline_id.clone(),
            created: false,
            name: s(&again["pipelineName"]),
            replaced,
            approved,
        })
    })?;
    let written = match written {
        Ok(written) => written,
        Err(problem) => {
            return Ok(refuse(
                format!("Nothing was approved and nothing was published: {problem}"),
                outcomes,
                Vec::new(),
            ));
        }
    };
    clear_removed(&removed);

    // What was proven, said under the card before the trial it was read from goes.
    let version = current_version_number(store, &written.pipeline_id)?;
    let not_passed: Vec<&Value> = card["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item["verdict"] != "passed")
        .collect();
    let round = match &card["round"] {
        Value::Null => "?".to_owned(),
        round => js_number(round),
    };
    let how = if written.created {
        " as a new pipeline".to_owned()
    } else if version.is_null() {
        String::new()
    } else {
        format!(" as version {}", js_number(&version))
    };
    let mut lines = vec![format!(
        "**Published {}**{how}, as it was tested in round {round}.",
        written.name
    )];
    if !judged.is_empty() {
        let mut names = Vec::new();
        for judgement in &judged {
            let name = module_now(store, &judgement.id)?
                .map_or_else(|| judgement.name.clone(), |module| s(&module["name"]));
            names.push(format!("\"{name}\""));
        }
        lines.push(format!(
            "Every module's tests passed: {}.",
            names.join(", ")
        ));
    }
    if !written.approved.is_empty() {
        let names: Vec<String> = written
            .approved
            .iter()
            .map(|name| format!("\"{name}\""))
            .collect();
        lines.push(format!("Approved for live work: {}.", names.join(", ")));
    }
    for (_, original) in &written.replaced {
        lines.push(format!(
            "The tested copy of \"{original}\" takes its place on this pipeline; \"{original}\" itself is unchanged."
        ));
    }
    if !written.created {
        lines.push("Items already on it finish on the version they entered on.".into());
    }
    if !not_passed.is_empty() {
        let named: Vec<String> = not_passed
            .iter()
            .map(|item| format!("{} \"{}\"", s(&item["itemKey"]), s(&item["title"])))
            .collect();
        let were = if not_passed.len() == 1 {
            "it was"
        } else {
            "they were"
        };
        lines.push(format!(
            "Published anyway: {} did not end where {were} expected to.",
            named.join(", ")
        ));
    }
    let problem = match seams.discard_trial(&trial_id).await? {
        None => Some(
            "The trial could not be discarded here. Discard it from the conversation.".to_owned(),
        ),
        Some(discarded) if discarded["ok"] != true => Some(format!(
            "The trial could not be discarded: {}",
            s(&discarded["problem"])
        )),
        Some(discarded) => {
            let count = discarded["deletedItemIds"].as_array().map_or(0, Vec::len);
            lines.push(if count == 1 {
                "The trial and its test item have been deleted.".to_owned()
            } else {
                format!("The trial and its {count} test items have been deleted.")
            });
            None
        }
    };
    if let Some(problem) = &problem {
        lines.push(problem.clone());
    }
    with_deps(store, view.supervisor(), |deps| {
        file_card_outcome(
            deps,
            &conversation,
            &comment,
            index,
            &json!({ "done": true, "said": lines.join("\n") }),
        )
    })?;
    view.supervisor().notify_state_change(None);
    Ok(json!({
        "saved": true, "pipelineId": written.pipeline_id, "created": written.created,
        "problem": problem, "modules": outcomes, "coverage": [],
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_publish_trial_payload_is_held_to_the_contract() {
        let payload = json!({ "conversationId": "c", "messageId": "m", "index": -1 });
        assert_eq!(
            input("assist:publishTrial", Some(&payload)).err(),
            Some(vec!["Too small: expected number to be >=0".to_owned()])
        );
        let payload = json!({ "conversationId": "c", "messageId": "m" });
        let read = input("assist:approveAndPublish", Some(&payload)).expect("a payload");
        assert_eq!((read.index, read.acknowledged.len()), (0.0, 0));
    }

    #[test]
    fn a_card_is_pressed_once_at_a_time() {
        let held = Pressing::claim("m", 0.0).expect("free");
        assert!(Pressing::claim("m", 0.0).is_none());
        assert!(Pressing::claim("m", 1.0).is_some());
        drop(held);
        assert!(Pressing::claim("m", 0.0).is_some());
    }
}
