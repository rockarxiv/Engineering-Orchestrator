//! Rendering a conversation (`ipc/conversationView.ts`, rust/W8.md C8a): the assistant's chat and
//! a module's scenario chat, each an item on an off-board step whose comments are the transcript,
//! with question cards and one live run.
//!
//! What differs between the two rooms is [`Kind`]: who answers, what a proposal is, what a card's
//! button does, where the room keeps its settings, and whether it pages its history. The assistant's
//! answers are the room's readers `assistCommands.ts` hands `conversationView` (`ASSIST`): its cards
//! (`assist_cards`), drafts, module cards and change cards (`assist_drafts`), and the work proposal
//! a card files (`conversationTurns.ts`' `approvalOf`, `proposedTypeOf` and `proposalSummaryOf`,
//! ported here). The scenario chat's are `scenarioCommands.ts`' `SCENARIO`.
//!
//! Every question is asked of the thread the view read ([`ConversationThread`], EO-552), and every
//! read is the store's or [`Deps`]' (the repository functions `core::repo` ports). The drafts of a
//! running turn are the supervisor's, asked through [`Drafts`]. What a view holds between views is
//! [`Caches`]: the stored events of each live run it drew (only those after what it held are read
//! again, `run_events` being append-only), and each finished turn's line. Neither changes what a
//! view says, only what it reads.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};

use super::assist::is_assist_proposal;
use super::assist_cards::{assist_card_view, assist_cards_of};
use super::assist_drafts::{
    assist_module_card_replaced, assist_module_card_slug, assist_module_change_card,
    is_assist_draft_card, is_assist_module_change_card,
};
use super::conversation_thread::{ConversationThread, thread_of};
use super::discussion_cards::summarise_proposal;
use super::discussion_proposals::{handed_over, proposal_of_comment};
use super::prompts::{ASSIST_SETTINGS_KEY, SCENARIO_SETTINGS_KEY};
use super::proposal::PROPOSAL_KIND;
use super::scenario::{is_scenario_change_card, scenario_approval_withdrawn};
use super::{field, template, text};
use crate::core::store::sql::{all, bound, js as js_value, json_column};
use crate::core::store::{Outcome, Thrown, comments, runs};
use crate::core::unported::{Deps, is_undefined};

/// `TURN_STOPPED_NOTE` (`@eo/core`): what the engine posts under a turn a person stopped.
pub const TURN_STOPPED: &str = "Turn stopped.";

/// `HISTORY_PAGE`: how many of a long conversation's newest messages a paging room's view carries.
pub const HISTORY_PAGE: usize = 100;

/// `LIVE_EVENT_RUNS`: how many runs' events are held at most.
pub const LIVE_EVENT_RUNS: usize = 8;

/// `FINISHED_TURNS`: how many finished turns' lines are kept.
pub const FINISHED_TURNS: usize = 200;

/// Which room a conversation is (`ConversationKind`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// `ASSIST` (`ipc/assistCommands.ts`).
    Assist,
    /// `SCENARIO` (`ipc/scenarioCommands.ts`).
    Scenario,
}

impl Kind {
    fn fallback_name(self) -> &'static str {
        match self {
            Kind::Assist => "Assistant",
            Kind::Scenario => "System agent",
        }
    }

    fn settings_key(self) -> &'static str {
        match self {
            Kind::Assist => ASSIST_SETTINGS_KEY,
            Kind::Scenario => SCENARIO_SETTINGS_KEY,
        }
    }

    /// `pagesHistory`: the assistant's chat, the window's spine.
    fn pages_history(self) -> bool {
        self == Kind::Assist
    }
}

/// The supervisor's drafts of a running turn (`liveDrafts`).
pub trait Drafts {
    /// `liveDrafts.snapshot(runId, storedThrough)`.
    fn snapshot(&self, run_id: &str, stored_through: f64) -> Value;
    /// `liveDrafts.lastId(runId)`.
    fn last_id(&self, run_id: &str) -> u64;
}

/// No supervisor, so no drafts.
pub struct NoDrafts;

impl Drafts for NoDrafts {
    fn snapshot(&self, _: &str, _: f64) -> Value {
        json!([])
    }
    fn last_id(&self, _: &str) -> u64 {
        0
    }
}

/// What a view keeps between views: `liveEventsByDb` and `finishedTurns`, most recently used last.
#[derive(Default)]
pub struct Caches {
    live_events: RefCell<Vec<(String, Vec<Value>)>>,
    finished_turns: RefCell<Vec<(String, Value)>>,
}

/// What a view reads through: the store and the repository ports, the drafts and the caches.
#[derive(Clone, Copy)]
pub struct ViewDeps<'a> {
    pub deps: Deps<'a>,
    pub drafts: &'a dyn Drafts,
    pub caches: &'a Caches,
}

fn id_of(value: &Value) -> String {
    template(field(value, "id"))
}

fn is_null(value: Option<&Value>) -> bool {
    matches!(value, None | Some(Value::Null))
}

fn archived(conversation: &Value) -> bool {
    !is_null(field(conversation, "archivedAt"))
}

fn number(value: Option<&Value>) -> f64 {
    value.and_then(Value::as_f64).unwrap_or(f64::NAN)
}

/// `a.createdAt - b.createdAt || (a.id < b.id ? -1 : 1)`.
fn in_order(a: &Value, b: &Value) -> std::cmp::Ordering {
    let difference = number(field(a, "createdAt")) - number(field(b, "createdAt"));
    if difference != 0.0 && !difference.is_nan() {
        return if difference < 0.0 {
            std::cmp::Ordering::Less
        } else {
            std::cmp::Ordering::Greater
        };
    }
    if crate::ported::js::utf16_cmp(&id_of(a), &id_of(b)) == std::cmp::Ordering::Less {
        std::cmp::Ordering::Less
    } else {
        std::cmp::Ordering::Greater
    }
}

// ── The room's answers ──────────────────────────────────────────────

/// `kind.agent(db)`: the system agent, enabled and not retired, for both rooms.
pub fn agent_of(deps: Deps<'_>) -> Outcome<Option<Value>> {
    super::architect::architect_agent(deps.store)
}

/// `capabilitiesFor(provider)`: whether a backend's models are live, and the efforts it offers.
fn capabilities(provider: &str) -> (bool, Vec<Value>) {
    let capabilities = crate::core::channels::backends::capabilities_for(provider);
    let efforts = field(&capabilities, "reasoningEfforts")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    (
        field(&capabilities, "modelsAreLive") == Some(&Value::Bool(true)),
        efforts,
    )
}

/// `settingsFor(db, conversation, kind)`.
pub fn settings_for(deps: Deps<'_>, conversation: &Value, kind: Kind) -> Outcome<Value> {
    let Some(agent) = agent_of(deps)? else {
        return Ok(json!({
            "agentId": "",
            "agentName": kind.fallback_name(),
            "provider": "unavailable",
            "model": null,
            "defaultModel": null,
            "reasoningEffort": null,
            "defaultReasoningEffort": null,
        }));
    };
    let empty = Map::new();
    let settings =
        match field(conversation, "spec").and_then(|spec| field(spec, kind.settings_key())) {
            Some(Value::Object(settings)) => settings,
            _ => &empty,
        };
    let provider = text(&agent, "provider").unwrap_or_default();
    let effort_key = if provider == "claude" {
        "effort"
    } else {
        "reasoningEffort"
    };
    let string = |value: Option<&Value>| match value {
        Some(Value::String(text)) => Value::String(text.clone()),
        _ => Value::Null,
    };
    let (live, efforts) = capabilities(provider);
    let mut out = Map::new();
    out.insert(
        "agentId".into(),
        field(&agent, "id").cloned().unwrap_or(Value::Null),
    );
    out.insert(
        "agentName".into(),
        field(&agent, "name").cloned().unwrap_or(Value::Null),
    );
    out.insert("provider".into(), json!(provider));
    out.insert("model".into(), string(settings.get("model")));
    out.insert(
        "defaultModel".into(),
        field(&agent, "model").cloned().unwrap_or(Value::Null),
    );
    out.insert(
        "reasoningEffort".into(),
        string(settings.get("reasoningEffort")),
    );
    out.insert(
        "defaultReasoningEffort".into(),
        string(field(&agent, "config").and_then(|config| field(config, effort_key))),
    );
    out.insert("reasoningEfforts".into(), Value::Array(efforts.clone()));
    out.insert(
        "showReasoning".into(),
        json!(settings.get("showReasoning") != Some(&Value::Bool(false))),
    );
    if kind == Kind::Assist {
        out.insert(
            "suggestReplies".into(),
            json!(settings.get("suggestReplies") != Some(&Value::Bool(false))),
        );
    }
    out.insert("configurable".into(), json!(live || !efforts.is_empty()));
    Ok(Value::Object(out))
}

/// `kind.isProposal(db, comment, thread)`.
fn is_proposal(
    deps: Deps<'_>,
    kind: Kind,
    comment: &Value,
    thread: &ConversationThread<'_>,
) -> Outcome<bool> {
    match kind {
        Kind::Assist => is_assist_proposal(deps.store, comment, Some(thread)),
        Kind::Scenario => is_scenario_change_card(deps.store, comment),
    }
}

/// `kind.card?.(db, conversation, comment, thread) ?? null`.
fn cards(
    deps: Deps<'_>,
    kind: Kind,
    conversation: &Value,
    comment: &Value,
    thread: &ConversationThread<'_>,
) -> Outcome<Option<Value>> {
    match kind {
        Kind::Assist => assist_card_view(deps, conversation, comment, Some(thread)),
        Kind::Scenario => Ok(None),
    }
}

/// `kind.proposal?.(db, conversation, comment, thread) ?? null`.
fn proposal_summary(
    deps: Deps<'_>,
    kind: Kind,
    conversation: &Value,
    comment: &Value,
    thread: &ConversationThread<'_>,
) -> Outcome<Option<Value>> {
    match kind {
        Kind::Assist => proposal_summary_of(deps, conversation, comment, Some(thread)),
        Kind::Scenario => Ok(None),
    }
}

/// `approvalOf(db, conversation, comment, thread?)` (`conversationTurns.ts`): what approving a
/// work card would do, read from the proposal behind it; `changes` where none can be read.
pub fn approval_of(
    deps: Deps<'_>,
    conversation: &Value,
    comment: &Value,
    thread: Option<&ConversationThread<'_>>,
) -> Outcome<&'static str> {
    let Some(proposal) = proposal_of_comment(deps.store, conversation, &id_of(comment), thread)?
    else {
        return Ok("changes");
    };
    Ok(match text(&proposal, "action") {
        Some("amend" | "reorder") => "changes",
        _ => "items",
    })
}

/// `proposedTypeOf(db, conversation, comment, thread?)` (`conversationTurns.ts`): the type a
/// card would file, qualified, or null where the question does not arise.
pub fn proposed_type_of(
    deps: Deps<'_>,
    conversation: &Value,
    comment: &Value,
    thread: Option<&ConversationThread<'_>>,
) -> Outcome<Value> {
    let Some(proposal) = proposal_of_comment(deps.store, conversation, &id_of(comment), thread)?
    else {
        return Ok(Value::Null);
    };
    if !matches!(text(&proposal, "action"), Some("new_story" | "new_bug")) {
        return Ok(Value::Null);
    }
    let handed = handed_over(&proposal);
    let kind = field(&handed, "type");
    Ok(json!(format!(
        "{}:{}",
        template(kind.and_then(|kind| field(kind, "packSlug"))),
        template(kind.and_then(|kind| field(kind, "slug")))
    )))
}

/// `proposalSummaryOf(db, conversation, comment, thread?)` (`conversationTurns.ts`): the work a
/// card proposes, as rows, or null for a comment with no work proposal behind it (EO-407).
pub fn proposal_summary_of(
    deps: Deps<'_>,
    conversation: &Value,
    comment: &Value,
    thread: Option<&ConversationThread<'_>>,
) -> Outcome<Option<Value>> {
    if text(comment, "kind") != Some(PROPOSAL_KIND) {
        return Ok(None);
    }
    match proposal_of_comment(deps.store, conversation, &id_of(comment), thread)? {
        None => Ok(None),
        Some(proposal) => summarise_proposal(deps.store, conversation, &proposal).map(Some),
    }
}

/// `kind.approves(db, conversation, comment, thread)`.
fn approves(
    deps: Deps<'_>,
    kind: Kind,
    conversation: &Value,
    comment: &Value,
    thread: &ConversationThread<'_>,
) -> Outcome<&'static str> {
    if kind == Kind::Scenario {
        return Ok("changes");
    }
    let id = id_of(conversation);
    let comment_id = id_of(comment);
    if !assist_cards_of(deps, conversation, comment, Some(thread))?.is_empty() {
        return Ok("card");
    }
    if is_assist_draft_card(deps, &id, &comment_id, Some(thread))? {
        return Ok("pipeline");
    }
    if assist_module_card_slug(deps, conversation, comment, Some(thread))?.is_some() {
        return Ok("module");
    }
    if is_assist_module_change_card(deps, conversation, comment, Some(thread))? {
        return Ok("moduleChange");
    }
    approval_of(deps, conversation, comment, Some(thread))
}

/// `kind.proposedType(db, conversation, comment, thread)`.
fn proposed_type(
    deps: Deps<'_>,
    kind: Kind,
    conversation: &Value,
    comment: &Value,
    thread: &ConversationThread<'_>,
) -> Outcome<Value> {
    if kind == Kind::Scenario {
        return Ok(Value::Null);
    }
    if is_assist_draft_card(deps, &id_of(conversation), &id_of(comment), Some(thread))? {
        return Ok(Value::Null);
    }
    proposed_type_of(deps, conversation, comment, Some(thread))
}

// ── Which cards and questions are live ──────────────────────────────

/// `approvableIds(db, conversation, kind, thread?)`: the proposals of the newest run still open.
pub fn approvable_ids(
    deps: Deps<'_>,
    conversation: &Value,
    kind: Kind,
    thread: Option<&ConversationThread<'_>>,
) -> Outcome<HashSet<String>> {
    if archived(conversation) {
        return Ok(HashSet::new());
    }
    let owned;
    let here = match thread {
        Some(thread) => thread,
        None => {
            owned = thread_of(deps.store, &id_of(conversation), None)?;
            &owned
        }
    };
    let answered: HashSet<String> = here
        .comments
        .iter()
        .filter(|comment| !is_null(field(comment, "parentId")))
        .map(|comment| template(field(comment, "parentId")))
        .collect();
    let spent = |comment: &Value| -> Outcome<bool> {
        if let Some(Value::Array(cards)) = cards(deps, kind, conversation, comment, here)?
            && !cards.is_empty()
        {
            return Ok(cards.iter().all(|card| !is_null(field(card, "outcome"))));
        }
        if !answered.contains(&id_of(comment)) {
            return Ok(false);
        }
        if proposal_summary(deps, kind, conversation, comment, here)?.is_none() {
            return Ok(true);
        }
        Ok(here
            .under(&id_of(comment))
            .iter()
            .any(|entry| text(entry, "kind") != Some("rejection")))
    };
    let mut newest: Vec<&Value> = Vec::new();
    for comment in &here.comments {
        if is_proposal(deps, kind, comment, here)? && !spent(comment)? {
            newest.push(comment);
        }
    }
    // Newest first: by time, then by id, both descending.
    newest.sort_by(|a, b| in_order(b, a));
    let Some(first) = newest.first() else {
        return Ok(HashSet::new());
    };
    let newest_run = field(first, "runId").cloned().unwrap_or(Value::Null);
    Ok(newest
        .iter()
        .filter(|comment| field(comment, "runId").cloned().unwrap_or(Value::Null) == newest_run)
        .map(|comment| id_of(comment))
        .collect())
}

/// `answerableQuestionIds(db, conversation, thread?)`: the newest batch of questions nothing has
/// answered yet.
pub fn answerable_question_ids(
    deps: Deps<'_>,
    conversation: &Value,
    thread: Option<&ConversationThread<'_>>,
) -> Outcome<HashSet<String>> {
    if archived(conversation) {
        return Ok(HashSet::new());
    }
    let owned;
    let here = match thread {
        Some(thread) => thread,
        None => {
            owned = thread_of(deps.store, &id_of(conversation), None)?;
            &owned
        }
    };
    let in_order = &here.comments;
    let questions: Vec<(usize, &Value)> = in_order
        .iter()
        .enumerate()
        .filter(|(_, comment)| {
            text(comment, "kind") == Some("question")
                && text(comment, "authorType") == Some("agent")
        })
        .collect();
    let Some((at, newest)) = questions.last().copied() else {
        return Ok(HashSet::new());
    };
    let run = field(newest, "runId").cloned().unwrap_or(Value::Null);
    let moved_on = in_order[at + 1..].iter().any(|comment| {
        text(comment, "authorType") == Some("human") && is_null(field(comment, "parentId"))
    });
    if moved_on {
        return Ok(HashSet::new());
    }
    let answered: HashSet<String> = in_order
        .iter()
        .filter(|comment| {
            text(comment, "authorType") == Some("human")
                && crate::ported::js::truthy(field(comment, "parentId").unwrap_or(&Value::Null))
        })
        .map(|comment| template(field(comment, "parentId")))
        .collect();
    Ok(questions
        .iter()
        .filter(|(_, question)| field(question, "runId").cloned().unwrap_or(Value::Null) == run)
        .map(|(_, question)| id_of(question))
        .filter(|id| !answered.contains(id))
        .collect())
}

/// `answerableEngineIds(db, conversation, thread)`: EO's comments offering answers not yet given.
fn answerable_engine_ids(
    deps: Deps<'_>,
    conversation: &Value,
    thread: &ConversationThread<'_>,
) -> Outcome<HashSet<String>> {
    if archived(conversation) {
        return Ok(HashSet::new());
    }
    let answered: HashSet<String> = thread
        .comments
        .iter()
        .filter(|comment| {
            text(comment, "authorType") == Some("human") && !is_null(field(comment, "parentId"))
        })
        .map(|comment| template(field(comment, "parentId")))
        .collect();
    let mut open = HashSet::new();
    for comment in &thread.comments {
        if text(comment, "authorType") != Some("engine") {
            continue;
        }
        let offers = matches!(field(comment, "options"), Some(Value::Array(options)) if options.iter().any(Value::is_string));
        if !offers {
            continue;
        }
        let id = id_of(comment);
        let stop = deps.find("trialStopByComment", vec![json!(id)])?;
        let still = match stop {
            None => !answered.contains(&id),
            Some(stop) => is_null(field(&stop, "answeredAt")),
        };
        if still {
            open.insert(id);
        }
    }
    Ok(open)
}

/// `createdKeysIn(note)` (`ipc/approvalNote.ts`): the keys an approval says it created, in order.
pub fn created_keys_in(note: &str) -> Vec<String> {
    let Some(rest) = note.strip_prefix("Approved. Created ") else {
        return Vec::new();
    };
    let Some(end) = rest.find('.') else {
        return Vec::new();
    };
    if end == 0 {
        return Vec::new();
    }
    rest[..end]
        .split(", ")
        .filter(|key| !key.is_empty())
        .map(str::to_owned)
        .collect()
}

/// `withCreated(db, summary, approval)`: an approved card's rows, each naming the item it became.
fn with_created(deps: Deps<'_>, summary: &Value, approval: &Value) -> Outcome<Value> {
    let keys = created_keys_in(text(approval, "body").unwrap_or_default());
    let skip = usize::from(!is_null(field(summary, "container")));
    let keys: Vec<String> = keys.into_iter().skip(skip).collect();
    let mut next = 0;
    let mut rows = Vec::new();
    for row in field(summary, "rows")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice)
    {
        if text(row, "kind") != Some("new") {
            rows.push(row.clone());
            continue;
        }
        let key = keys.get(next);
        next += 1;
        let item = match key {
            None => None,
            Some(key) => deps.find("getItemByKey", vec![json!(key)])?,
        };
        let mut with = row.as_object().cloned().unwrap_or_default();
        with.insert(
            "created".into(),
            match item {
                Some(item) => json!({ "itemId": field(&item, "id"), "key": field(&item, "key") }),
                None => Value::Null,
            },
        );
        rows.push(Value::Object(with));
    }
    Ok(Value::Array(rows))
}

/// `proposalOf(db, conversation, kind, comment, thread, approvable)`: a work card's rows, with why
/// it offers no button when it does not (EO-407).
fn proposal_of(
    deps: Deps<'_>,
    conversation: &Value,
    kind: Kind,
    comment: &Value,
    thread: &ConversationThread<'_>,
    approvable: &HashSet<String>,
) -> Outcome<Value> {
    let Some(summary) = proposal_summary(deps, kind, conversation, comment, thread)? else {
        return Ok(Value::Null);
    };
    let mut summary = summary.as_object().cloned().unwrap_or_default();
    let id = id_of(comment);
    if approvable.contains(&id) {
        summary.insert("closed".into(), Value::Null);
        return Ok(Value::Object(summary));
    }
    let under = thread.under(&id);
    if let Some(approval) = under
        .iter()
        .find(|entry| text(entry, "kind") == Some("approval"))
    {
        let rows = with_created(deps, &Value::Object(summary.clone()), approval)?;
        summary.insert("rows".into(), rows);
        summary.insert("closed".into(), json!("applied"));
        return Ok(Value::Object(summary));
    }
    if archived(conversation) {
        summary.insert("closed".into(), Value::Null);
        return Ok(Value::Object(summary));
    }
    let refused = under
        .iter()
        .any(|entry| text(entry, "kind") == Some("rejection"));
    summary.insert(
        "closed".into(),
        json!(if refused { "refused" } else { "superseded" }),
    );
    Ok(Value::Object(summary))
}

// ── A run's events ──────────────────────────────────────────────────

/// `listRunEventsAfter(db, runId, afterSeq)`: oldest first, exclusive of `afterSeq`.
fn list_run_events_after(deps: Deps<'_>, run_id: &str, after: f64) -> Outcome<Vec<Value>> {
    deps.store.read(|connection| {
        all(
            connection,
            "SELECT run_id, seq, ts, type, payload FROM run_events WHERE run_events.run_id = ?1 AND run_events.seq > ?2 ORDER BY run_events.seq ASC",
            &[bound(run_id), Sql::Real(after)],
        )?
        .iter()
        .map(|row| {
            Ok(json!({
                "runId": js_value(&row[0]),
                "seq": js_value(&row[1]),
                "ts": js_value(&row[2]),
                "type": js_value(&row[3]),
                "payload": json_column(&row[4], "run_events.payload")?,
            }))
        })
        .collect()
    })
}

/// `liveRunEvents(db, runId)`: every stored event of this live run, reading only those after what
/// was already held, holding only an unbroken run of sequences from 0.
fn live_run_events(view: ViewDeps<'_>, run_id: &str) -> Outcome<Vec<Value>> {
    let held = view
        .caches
        .live_events
        .borrow()
        .iter()
        .find(|(id, _)| id == run_id)
        .map(|(_, events)| events.clone())
        .unwrap_or_default();
    let fresh = list_run_events_after(view.deps, run_id, held.len() as f64 - 1.0)?;
    let mut contiguous = 0;
    while contiguous < fresh.len()
        && number(field(&fresh[contiguous], "seq")) == (held.len() + contiguous) as f64
    {
        contiguous += 1;
    }
    let mut kept = held;
    kept.extend(fresh[..contiguous].iter().cloned());
    {
        let mut live = view.caches.live_events.borrow_mut();
        live.retain(|(id, _)| id != run_id);
        live.push((run_id.to_owned(), kept.clone()));
        while live.len() > LIVE_EVENT_RUNS {
            live.remove(0);
        }
    }
    if contiguous == fresh.len() {
        return Ok(kept);
    }
    kept.extend(fresh[contiguous..].iter().cloned());
    Ok(kept)
}

/// `forgetEndedRuns(db, active)`.
fn forget_ended_runs(caches: &Caches, active: &[Value]) {
    let running: HashSet<String> = active.iter().map(id_of).collect();
    caches
        .live_events
        .borrow_mut()
        .retain(|(id, _)| running.contains(id));
}

/// How many runs' events are held, for a test (`heldLiveRuns`).
pub fn held_live_runs(caches: &Caches) -> usize {
    caches.live_events.borrow().len()
}

/// `liveMessageOf(chunks)` (`@eo/core`).
fn live_message_of(chunks: Vec<String>) -> Outcome<String> {
    core_live_output_rs::port::live_message_of(chunks).map_err(Thrown)
}

/// `turnStepsOf(events)` (`@eo/core`).
fn turn_steps_of(events: &[Value]) -> Outcome<Value> {
    core_turn_steps_rs::port::turn_steps_of(Value::Array(events.to_vec())).map_err(Thrown)
}

/// `storedAnswer(events)`: the answer's message as far as it is stored, on either backend.
fn stored_answer(events: &[Value]) -> Outcome<String> {
    let args =
        core_turn_steps_rs::port::answer_args_of(Value::Array(events.to_vec())).map_err(Thrown)?;
    if !is_undefined(&args) {
        return live_message_of(vec![crate::core::memory::js::stringify(&args)]);
    }
    for event in events.iter().rev() {
        if text(event, "type") != Some("output") {
            continue;
        }
        let Some(text) = field(event, "payload").and_then(|payload| text(payload, "text")) else {
            continue;
        };
        let body = unfenced(crate::ported::js_trim(text));
        return if body.starts_with('{') {
            live_message_of(vec![text.to_owned()])
        } else {
            Ok(String::new())
        };
    }
    Ok(String::new())
}

/// `text.trim().replace(/^```(?:json)?\s*/i, "")`.
fn unfenced(trimmed: &str) -> &str {
    let Some(rest) = trimmed.strip_prefix("```") else {
        return trimmed;
    };
    let rest = match rest.get(..4) {
        Some(word) if word.eq_ignore_ascii_case("json") => &rest[4..],
        _ => rest,
    };
    rest.trim_start_matches(crate::ported::is_js_space)
}

/// `liveTurnOf(runId, startedAt, events)`: the running turn as Claude Desktop draws it.
fn live_turn_of(
    view: ViewDeps<'_>,
    run_id: &str,
    started_at: Value,
    events: &[Value],
) -> Outcome<Value> {
    let last_seq = events
        .last()
        .map_or(-1.0, |event| number(field(event, "seq")));
    Ok(json!({
        "runId": run_id,
        "startedAt": started_at,
        "steps": turn_steps_of(events)?,
        "drafts": view.drafts.snapshot(run_id, last_seq),
        "lastDraftId": view.drafts.last_id(run_id),
        "answer": stored_answer(events)?,
    }))
}

/// `runSteps(db, runId)`: the steps one run took (`runs:steps`).
pub fn run_steps(store: &crate::core::store::Store, run_id: &str) -> Outcome<Value> {
    let events = crate::core::store::run_events::list_run_events(store, run_id)?;
    turn_steps_of(events.as_array().map_or(&[][..], Vec::as_slice))
}

/// `runLiveTurn(db, runId)`: a running run's words not yet stored (`runs:live`); null once it has
/// ended.
pub fn run_live_turn(
    store: &crate::core::store::Store,
    drafts: &dyn Drafts,
    run_id: &str,
) -> Outcome<Value> {
    let Some(run) = runs::get_run(store, run_id)? else {
        return Ok(Value::Null);
    };
    if text(&run, "status") != Some("running") {
        return Ok(Value::Null);
    }
    let id = id_of(&run);
    let highest = number(Some(
        &crate::core::store::run_events::highest_run_event_seq(store, &id)?,
    ));
    Ok(json!({
        "runId": field(&run, "id"),
        "startedAt": field(&run, "startedAt").cloned().unwrap_or(Value::Null),
        "steps": [],
        "drafts": drafts.snapshot(&id, highest),
        "lastDraftId": drafts.last_id(&id),
        "answer": "",
    }))
}

// ── A finished turn's line ──────────────────────────────────────────

/// `countRunActivity(db, runIds)`: per run, its tool calls (the answer tool not among them), the
/// distinct files it edited, and whether it reasoned.
fn count_run_activity(deps: Deps<'_>, run_ids: &[String]) -> Outcome<HashMap<String, Value>> {
    let mut counts = HashMap::new();
    if run_ids.is_empty() {
        return Ok(counts);
    }
    let marks = (1..=run_ids.len())
        .map(|index| format!("?{index}"))
        .collect::<Vec<_>>()
        .join(", ");
    let rows = deps.store.read(|connection| {
        all(
            connection,
            &format!(
                "SELECT run_id, \
                 sum(case when type = 'tool_call' and coalesce(json_extract(payload, '$.name'), '') <> 'StructuredOutput' then 1 else 0 end), \
                 count(distinct case when type = 'file_edit' then json_extract(payload, '$.path') end), \
                 sum(case when type = 'reasoning' then 1 else 0 end) \
                 FROM run_events WHERE run_id in ({marks}) GROUP BY run_id"
            ),
            &run_ids.iter().map(|id| bound(id)).collect::<Vec<_>>(),
        )
    })?;
    let count = |value: &Sql| match value {
        Sql::Integer(count) => *count as f64,
        Sql::Real(count) => *count,
        _ => 0.0,
    };
    for row in rows {
        counts.insert(
            text(&json!({ "id": js_value(&row[0]) }), "id")
                .unwrap_or_default()
                .to_owned(),
            json!({
                "toolCalls": eo_js::number_value(count(&row[1])),
                "filesEdited": eo_js::number_value(count(&row[2])),
                "reasoned": count(&row[3]) > 0.0,
            }),
        );
    }
    Ok(counts)
}

/// `finishedTurn(runId)`: a kept line, marked as the most recently used.
fn finished_turn(caches: &Caches, run_id: &str) -> Option<Value> {
    let mut kept = caches.finished_turns.borrow_mut();
    let at = kept.iter().position(|(id, _)| id == run_id)?;
    let entry = kept.remove(at);
    let line = entry.1.clone();
    kept.push(entry);
    Some(line)
}

/// `keepFinishedTurn(runId, line)`.
fn keep_finished_turn(caches: &Caches, run_id: &str, line: Value) {
    let mut kept = caches.finished_turns.borrow_mut();
    kept.retain(|(id, _)| id != run_id);
    kept.push((run_id.to_owned(), line));
    while kept.len() > FINISHED_TURNS {
        kept.remove(0);
    }
}

/// `keptFinishedTurns()`, for a test.
pub fn kept_finished_turns(caches: &Caches) -> usize {
    caches.finished_turns.borrow().len()
}

/// `turnSummaries(db, conversationId, comments, onPage)`: the line each finished turn is folded
/// behind, keyed by the message it is drawn above.
fn turn_summaries(
    view: ViewDeps<'_>,
    conversation_id: &str,
    comments: &[Value],
    on_page: &HashSet<String>,
) -> Outcome<HashMap<String, Value>> {
    let mut sorted: Vec<&Value> = comments.iter().collect();
    sorted.sort_by(|a, b| in_order(a, b));
    let mut reply_by_run: Vec<(String, &Value)> = Vec::new();
    let mut stopped_by_run: Vec<(String, &Value)> = Vec::new();
    for comment in sorted {
        if is_null(field(comment, "runId")) {
            continue;
        }
        let run_id = template(field(comment, "runId"));
        let author = text(comment, "authorType");
        if author == Some("agent") && !reply_by_run.iter().any(|(id, _)| *id == run_id) {
            reply_by_run.push((run_id.clone(), comment));
        }
        if author == Some("engine")
            && text(comment, "body")
                .unwrap_or_default()
                .starts_with(TURN_STOPPED)
            && !stopped_by_run.iter().any(|(id, _)| *id == run_id)
        {
            stopped_by_run.push((run_id, comment));
        }
    }
    let mut anchors = stopped_by_run;
    for (run_id, reply) in reply_by_run {
        match anchors.iter_mut().find(|(id, _)| *id == run_id) {
            Some(entry) => entry.1 = reply,
            None => anchors.push((run_id, reply)),
        }
    }
    anchors.retain(|(_, anchor)| on_page.contains(&id_of(anchor)));
    if anchors.is_empty() {
        return Ok(HashMap::new());
    }
    let mut kept: HashMap<String, Value> = HashMap::new();
    for (run_id, _) in &anchors {
        if let Some(line) = finished_turn(view.caches, run_id) {
            kept.insert(run_id.clone(), line);
        }
    }
    let uncounted: Vec<String> = anchors
        .iter()
        .map(|(run_id, _)| run_id.clone())
        .filter(|run_id| !kept.contains_key(run_id))
        .collect();
    let runs: HashMap<String, Value> = if uncounted.is_empty() {
        HashMap::new()
    } else {
        let listed = view
            .deps
            .ask("listRunsForItem", vec![json!(conversation_id)])?;
        listed
            .as_array()
            .map_or(&[][..], Vec::as_slice)
            .iter()
            .map(|run| (id_of(run), run.clone()))
            .collect()
    };
    let counts = count_run_activity(view.deps, &uncounted)?;
    let mut summaries = HashMap::new();
    for (run_id, comment) in anchors {
        let line = match kept.get(&run_id) {
            Some(line) => line.clone(),
            None => {
                let count = counts.get(&run_id).cloned().unwrap_or_else(
                    || json!({ "toolCalls": 0, "filesEdited": 0, "reasoned": false }),
                );
                let run = runs.get(&run_id);
                let started = run.and_then(|run| field(run, "startedAt"));
                let ended = run.and_then(|run| field(run, "endedAt"));
                let duration = if !is_null(started) && !is_null(ended) {
                    eo_js::number_value((number(ended) - number(started)).max(0.0))
                } else {
                    Value::Null
                };
                let mut line = Map::new();
                line.insert("durationMs".into(), duration);
                if let Value::Object(count) = count {
                    line.extend(count);
                }
                let line = Value::Object(line);
                if !is_null(ended) {
                    keep_finished_turn(view.caches, &run_id, line.clone());
                }
                line
            }
        };
        let quiet = number(field(&line, "toolCalls")) == 0.0
            && number(field(&line, "filesEdited")) == 0.0
            && field(&line, "reasoned") != Some(&Value::Bool(true));
        if quiet
            && !text(comment, "body")
                .unwrap_or_default()
                .starts_with(TURN_STOPPED)
        {
            continue;
        }
        let mut summary = Map::new();
        summary.insert("runId".into(), json!(run_id));
        if let Value::Object(line) = line {
            summary.extend(line);
        }
        summaries.insert(id_of(comment), Value::Object(summary));
    }
    Ok(summaries)
}

// ── The view ────────────────────────────────────────────────────────

/// Which page of a paging room's thread a view carries (`{ before?, limit? }`).
#[derive(Clone, Debug, Default)]
pub struct Page {
    pub before: Option<String>,
    pub limit: Option<f64>,
}

/// `conversationView(db, conversation, kind, page?)`: the conversation as every room's handlers
/// answer with it, unnumbered.
pub fn conversation_view(
    view: ViewDeps<'_>,
    conversation: &Value,
    kind: Kind,
    page: Option<&Page>,
) -> Outcome<Value> {
    let deps = view.deps;
    let agents = super::reads::list_agents(deps.store)?;
    let conversation_id = id_of(conversation);
    let thread = thread_of(deps.store, &conversation_id, None)?;
    let approvable = approvable_ids(deps, conversation, kind, Some(&thread))?;
    let mut answerable = answerable_question_ids(deps, conversation, Some(&thread))?;
    answerable.extend(answerable_engine_ids(deps, conversation, &thread)?);
    let active_runs = runs::list_active_runs(deps.store)?;
    let active_runs = active_runs.as_array().cloned().unwrap_or_default();
    let active_run = active_runs
        .iter()
        .find(|run| text(run, "itemId") == Some(conversation_id.as_str()))
        .cloned();
    forget_ended_runs(view.caches, &active_runs);
    let active_events = match &active_run {
        Some(run) => live_run_events(view, &id_of(run))?,
        None => Vec::new(),
    };
    let already_posted = active_run
        .as_ref()
        .is_some_and(|run| !thread.agent_comments_of(Some(&id_of(run))).is_empty());
    let live_output = if already_posted {
        String::new()
    } else {
        live_message_of(
            active_events
                .iter()
                .filter(|event| text(event, "type") == Some("output"))
                .filter_map(|event| {
                    field(event, "payload")
                        .and_then(|payload| text(payload, "text"))
                        .map(str::to_owned)
                })
                .collect(),
        )?
    };
    let activity: Vec<String> = active_events
        .iter()
        .filter_map(|event| {
            let payload = field(event, "payload");
            match text(event, "type") {
                Some("file_edit") => payload
                    .and_then(|payload| text(payload, "path"))
                    .map(|path| format!("Edited {path}")),
                Some("tool_call") => payload
                    .and_then(|payload| text(payload, "name"))
                    .map(|name| format!("Used {name}")),
                _ => None,
            }
        })
        .collect();
    let live_activity: Vec<String> = activity[activity.len().saturating_sub(4)..].to_vec();

    let in_order = &thread.comments;
    let before = page.and_then(|page| page.before.as_deref());
    let up_to: &[Value] = match before {
        None => in_order,
        Some(before) => match in_order
            .iter()
            .position(|comment| text(comment, "id") == Some(before))
        {
            None => &[],
            Some(cut) => &in_order[..cut],
        },
    };
    let limit = page
        .and_then(|page| page.limit)
        .unwrap_or(if kind.pages_history() {
            HISTORY_PAGE as f64
        } else {
            f64::INFINITY
        });
    let shown: &[Value] = if (up_to.len() as f64) > limit {
        &up_to[up_to.len() - limit as usize..]
    } else {
        up_to
    };
    let on_page: HashSet<String> = shown.iter().map(id_of).collect();
    let turns = turn_summaries(view, &conversation_id, in_order, &on_page)?;

    let live_turn = match &active_run {
        Some(run) if !already_posted => live_turn_of(
            view,
            &id_of(run),
            field(run, "startedAt").cloned().unwrap_or(Value::Null),
            &active_events,
        )?,
        _ => Value::Null,
    };
    let settings = settings_for(deps, conversation, kind)?;
    let mut messages = Vec::new();
    for comment in shown {
        messages.push(message_of(
            deps,
            conversation,
            kind,
            comment,
            &thread,
            &agents,
            &approvable,
            &answerable,
            active_run.as_ref(),
            &turns,
        )?);
    }
    Ok(json!({
        "id": field(conversation, "id"),
        "key": field(conversation, "key"),
        "startedAt": field(conversation, "createdAt"),
        "closedAt": field(conversation, "archivedAt").cloned().unwrap_or(Value::Null),
        "thinking": active_run.is_some(),
        "thinkingSince": active_run.as_ref().and_then(|run| field(run, "startedAt")).cloned().unwrap_or(Value::Null),
        "activeRunId": active_run.as_ref().and_then(|run| field(run, "id")).cloned().unwrap_or(Value::Null),
        "liveOutput": live_output,
        "liveActivity": live_activity,
        "liveTurn": live_turn,
        "settings": settings,
        "messages": messages,
        "earlier": up_to.len() - shown.len(),
    }))
}

/// `toMessage(comment)`: one comment as the room draws it.
#[allow(clippy::too_many_arguments)]
fn message_of(
    deps: Deps<'_>,
    conversation: &Value,
    kind: Kind,
    comment: &Value,
    thread: &ConversationThread<'_>,
    agents: &[Value],
    approvable: &HashSet<String>,
    answerable: &HashSet<String>,
    active_run: Option<&Value>,
    turns: &HashMap<String, Value>,
) -> Outcome<Value> {
    let id = id_of(comment);
    let author = text(comment, "authorType").unwrap_or_default();
    let author_name = match author {
        "human" => json!("You"),
        "engine" => json!("EO"),
        "module" => json!("A module"),
        _ => {
            let named = match field(comment, "authorId") {
                Some(Value::String(author_id)) if !author_id.is_empty() => agents
                    .iter()
                    .find(|agent| text(agent, "id") == Some(author_id.as_str()))
                    .and_then(|agent| field(agent, "name"))
                    .filter(|name| !is_null(Some(name)))
                    .cloned(),
                _ => None,
            };
            named.unwrap_or_else(|| json!(kind.fallback_name()))
        }
    };
    let attachments: Vec<Value> = field(comment, "attachments")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice)
        .iter()
        .filter(|attachment| {
            ["id", "itemId", "commentId"].iter().all(|key| {
                crate::ported::js::truthy(field(attachment, key).unwrap_or(&Value::Null))
            })
        })
        .map(|attachment| {
            let get = |key: &str| field(attachment, key).cloned().unwrap_or(Value::Null);
            json!({
                "id": get("id"),
                "itemId": get("itemId"),
                "commentId": get("commentId"),
                "kind": get("kind"),
                "name": get("name"),
                "mimeType": get("mimeType"),
                "size": get("size"),
            })
        })
        .collect();
    let can_approve = approvable.contains(&id);
    let module_slug = match kind {
        Kind::Assist => assist_module_card_slug(deps, conversation, comment, Some(thread))?,
        Kind::Scenario => None,
    };
    let module_replaced = match (&module_slug, kind) {
        (Some(_), Kind::Assist) => {
            assist_module_card_replaced(deps, conversation, comment, Some(thread))?
                .map_or(Value::Null, |replaced| json!(replaced))
        }
        _ => Value::Null,
    };
    let module_change = match kind {
        Kind::Assist => assist_module_change_card(deps, conversation, comment, Some(thread))?
            .unwrap_or(Value::Null),
        Kind::Scenario => Value::Null,
    };
    let card_views = cards(deps, kind, conversation, comment, thread)?.unwrap_or(Value::Null);
    let approval_withdrawn = match kind {
        Kind::Scenario => scenario_approval_withdrawn(conversation, comment).unwrap_or(Value::Null),
        Kind::Assist => Value::Null,
    };
    let status = if author == "human" {
        let mentions = comments::list_mentions_for_comment(deps.store, &id)?;
        let open = mentions.as_array().is_some_and(|mentions| {
            mentions
                .iter()
                .any(|mention| text(mention, "status") == Some("open"))
        });
        if open {
            if active_run.and_then(|run| text(run, "initiationId")) == Some(id.as_str()) {
                json!("processing")
            } else {
                json!("queued")
            }
        } else {
            Value::Null
        }
    } else {
        Value::Null
    };
    let get = |key: &str| field(comment, key).cloned().unwrap_or(Value::Null);
    Ok(json!({
        "id": get("id"),
        "authorType": get("authorType"),
        "authorName": author_name,
        "body": get("body"),
        "attachments": attachments,
        "kind": get("kind"),
        "parentId": get("parentId"),
        "runId": get("runId"),
        "options": get("options"),
        "canAnswer": answerable.contains(&id),
        "createdAt": get("createdAt"),
        "canApprove": can_approve,
        "approves": if can_approve { json!(approves(deps, kind, conversation, comment, thread)?) } else { Value::Null },
        "proposedType": if can_approve { proposed_type(deps, kind, conversation, comment, thread)? } else { Value::Null },
        "moduleSlug": module_slug.unwrap_or(Value::Null),
        "moduleReplaced": module_replaced,
        "moduleChange": module_change,
        "cards": card_views,
        "approvalWithdrawn": approval_withdrawn,
        "proposal": proposal_of(deps, conversation, kind, comment, thread, approvable)?,
        "status": status,
        "turn": turns.get(&id).cloned().unwrap_or(Value::Null),
    }))
}

#[cfg(test)]
mod tests {
    use super::created_keys_in;

    #[test]
    fn an_approval_names_the_keys_it_created_in_order() {
        assert_eq!(
            created_keys_in("Approved. Created EO-1, EO-2. Updated EO-3."),
            ["EO-1", "EO-2"]
        );
        assert!(created_keys_in("Approved.").is_empty());
        assert!(created_keys_in("Approved. Updated EO-3.").is_empty());
        assert!(created_keys_in(" Approved. Created EO-1.").is_empty());
    }
}
