//! W7d S3's gate (rust/W7D.md): every W7c and W7d recording replayed a second time with the
//! questions its ports ask answered from the replay's own database rows, by
//! [`StoreUnported`](eo_shell::core::repo::StoreUnported)'s ports, rather than from the recording's
//! table.
//!
//! A question goes to the recording's table as before, so the replay still holds the questions
//! asked, in order, to the TypeScript's; where the name is ported, the port answers it too, from
//! the rows, and its answer must equal the recorded one (ids either side minted renamed by order
//! of first appearance). The port's answer is the one the replay goes on with, so every write it
//! makes stays in the rows the replay holds to the TypeScript's afterwards, and the replay must
//! still produce byte-identical results.
//!
//! A recorded case may have answered a dependency itself (`testing/unportedRecorder.ts`'s
//! `answer`), to reach a branch the rows would make awkward to arrange: such an answer did not
//! come from the rows, so it cannot be held this way, and the case keeps its table's answer for
//! that name. Each one is listed in [`ANSWERED_BY_CASE`], checked against the TypeScript case
//! that answers it, and the port is held instead by `tests/ported/repo.rs`'s direct recording.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashSet};

use eo_shell::core::repo;
use eo_shell::core::store::{Outcome, Store};
use eo_shell::core::unported::{Table, Unported, is_undefined};
use serde_json::{Map, Value};

use super::memory::{minted, strings, uuids_in};

/// The answers a recorded case gave itself, by recording, case (`"*"`: every case its harness
/// answers by default), the call's index in the case (`usize::MAX`: every call) and function. A
/// read is still asked of the port, and held where it happens to answer as the case did; a write
/// is not asked, so the rows stay the rows the case left.
///
/// Read from the TypeScript recorders (each case's `answers`, and the shared answer tables it
/// spreads), kept to the ported names the case asks; by case, every call of it.
#[rustfmt::skip]
const ANSWERED_BY_CASE: &[(&str, &str, usize, &str)] = &[
    ("ported-memory.json", "a container's scope, its end, and the item a scope names", ANY, "finishedItemIds"),
    ("ported-memory.json", "a container's scope, its end, and the item a scope names", ANY, "stepEntryTimes"),
    ("ported-memory.json", "a write to memory, each kind", 7, "retireMemory"),
    ("ported-memory.json", "skill proposals applied, held back and refused", ANY, "getMemory"),
    ("ported-memory.json", "skill proposals applied, held back and refused", ANY, "retireMemory"),
    ("ported-memory.json", "skill proposals: the scope, the evidence, and what a person discarded", ANY, "getMemory"),
    ("ported-memory.json", "the memory a dispatch is given: none, all, a selection, and a fallback", ANY, "activeMemoriesIn"),
    ("ported-memory.json", "the memory a dispatch is given: none, all, a selection, and a fallback", ANY, "lastDeliveredAt"),
    ("ported-memory.json", "a learning review creates a skill, and every refusal of one", 2, "getSkillBySlug"),
    ("ported-memory.json", "a learning review creates a skill, and every refusal of one", 3, "getSkillBySlug"),
    ("ported-memory.json", "a learning review creates a skill, and every refusal of one", 4, "getSkillBySlug"),
    ("ported-memory.json", "a learning review creates a skill, and every refusal of one", 8, "saveSkill"),
    ("ported-memory.json", "a learning review creates a skill, and every refusal of one", 9, "saveSkill"),
    ("ported-memory.json", "a learning review creates a skill, and every refusal of one", 9, "setAgentAttachment"),
    ("ported-memory.json", "a learning review creates a skill, and every refusal of one", 10, "saveSkill"),
    ("ported-memory.json", "a learning review creates a skill, and every refusal of one", 10, "setAgentAttachment"),
    ("ported-memory.json", "a learning review patches a skill it read, edit by edit", 16, "saveSkill"),
    ("ported-memory.json", "a learning review patches a skill it read, edit by edit", 17, "saveSkill"),
    ("ported-memory.json", "a learning review patches a skill it read, edit by edit", 18, "saveSkill"),
    ("ported-memory.json", "a body already over the limit may be made shorter", 5, "saveSkill"),
    ("ported-memory.json", "a learning review writes and removes a skill's files", ANY, "saveSkill"),
    ("ported-memory.json", "a quiet chat's review holds its writes, then saves what still can be", 12, "getSkill"),
    ("ported-memory.json", "a quiet chat's review holds its writes, then saves what still can be", 12, "saveSkill"),
    ("ported-memory.json", "a quiet chat's review holds its writes, then saves what still can be", 12, "setAgentAttachment"),
    ("ported-memory.json", "a held review whose writes can no longer be saved", 5, "saveSkill"),
    ("ported-memory.json", "a review that holds nothing has nothing to commit", 2, "saveSkill"),
    ("ported-memory.json", "a review that holds nothing has nothing to commit", 2, "setAgentAttachment"),
    ("ported-memory.json", "skill proposals: the scope, the evidence, and what a person discarded", 6, "listSkills"),
    ("ported-memory.json", "skill proposals: the scope, the evidence, and what a person discarded", 6, "listSkillVersions"),
    ("ported-memory.json", "skill proposals: the scope, the evidence, and what a person discarded", 6, "listDiscardedSkillProposals"),
    ("ported-memory.json", "skill proposals applied, held back and refused", ANY, "decideSkillProposal"),
    ("ported-memory.json", "skill proposals applied, held back and refused", ANY, "getSkill"),
    ("ported-memory.json", "skill proposals applied, held back and refused", ANY, "getSkillBySlug"),
    ("ported-memory.json", "skill proposals applied, held back and refused", ANY, "listSkillVersions"),
    ("ported-memory.json", "skill proposals applied, held back and refused", ANY, "recordSkillProposal"),
    ("ported-memory.json", "skill proposals applied, held back and refused", ANY, "saveSkill"),
    ("ported-memory.json", "skill proposals applied, held back and refused", ANY, "setAgentAttachment"),
    ("ported-memory.json", "skill proposals applied, held back and refused", ANY, "skillProposalDiscarded"),
    ("ported-trials.json", "how a step runs for a trial item, and whose values it reads", ANY, "readTrialPlan"),
    ("ported-trials.json", "how a step runs for a trial item, and whose values it reads", ANY, "readTrialStepSources"),
    ("ported-trials.json", "which module a trial runs, and its code's digest", ANY, "getModule"),
    ("ported-trials.json", "which module a trial runs, and its code's digest", ANY, "moduleForkedFrom"),
    ("ported-trials.json", "which module a trial runs, and its code's digest", ANY, "moduleInLiveUse"),
    ("ported-trials.json", "a trial item's moves wake the assistant, each result read its way", ANY, "assistAgent"),
    ("ported-trials.json", "a trial item's moves wake the assistant, each result read its way", ANY, "boundGraphForItem"),
    ("ported-trials.json", "a trial item's moves wake the assistant, each result read its way", ANY, "getStep"),
    ("ported-trials.json", "a trial item's moves wake the assistant, each result read its way", ANY, "getTrialPipeline"),
    ("ported-trials.json", "a trial item's moves wake the assistant, each result read its way", ANY, "listRoutesForPipeline"),
    ("ported-trials.json", "a trial item's moves wake the assistant, each result read its way", ANY, "newestTrialRound"),
    ("ported-trials.json", "a trial item's moves wake the assistant, each result read its way", ANY, "readTrialPlan"),
    ("ported-trials.json", "a trial item's moves wake the assistant, each result read its way", ANY, "recordTrialOutcome"),
    ("ported-trials.json", "the conversation a wake reaches: no system agent, closed, gone, and no round", ANY, "assistAgent"),
    ("ported-trials.json", "the conversation a wake reaches: no system agent, closed, gone, and no round", ANY, "boundGraphForItem"),
    ("ported-trials.json", "the conversation a wake reaches: no system agent, closed, gone, and no round", ANY, "getStep"),
    ("ported-trials.json", "the conversation a wake reaches: no system agent, closed, gone, and no round", ANY, "getTrialPipeline"),
    ("ported-trials.json", "the conversation a wake reaches: no system agent, closed, gone, and no round", ANY, "newestTrialRound"),
    ("ported-trials.json", "the conversation a wake reaches: no system agent, closed, gone, and no round", ANY, "readTrialPlan"),
    ("ported-trials.json", "the conversation a wake reaches: no system agent, closed, gone, and no round", ANY, "recordTrialOutcome"),
    ("ported-trials.json", "a trial item that parks wakes the assistant once", ANY, "assistAgent"),
    ("ported-trials.json", "a trial item that parks wakes the assistant once", ANY, "boundGraphForItem"),
    ("ported-trials.json", "a trial item that parks wakes the assistant once", ANY, "getStep"),
    ("ported-trials.json", "a trial item that parks wakes the assistant once", ANY, "getTrialPipeline"),
    ("ported-trials.json", "a trial item that parks wakes the assistant once", ANY, "newestTrialRound"),
    ("ported-trials.json", "a trial item that parks wakes the assistant once", ANY, "readTrialPlan"),
    ("ported-trials.json", "a trial item that parks wakes the assistant once", ANY, "recordTrialOutcome"),
    ("ported-trials.json", "a trial item that parks wakes the assistant once", ANY, "trialOutcomeForRun"),
    ("ported-trials.json", "a test item filed on a person's step as its trial's first", ANY, "assistAgent"),
    ("ported-trials.json", "a test item filed on a person's step as its trial's first", ANY, "boundGraphForItem"),
    ("ported-trials.json", "a test item filed on a person's step as its trial's first", ANY, "getStep"),
    ("ported-trials.json", "a test item filed on a person's step as its trial's first", ANY, "getTrialPipeline"),
    ("ported-trials.json", "a test item filed on a person's step as its trial's first", ANY, "newestTrialRound"),
    ("ported-trials.json", "a test item filed on a person's step as its trial's first", ANY, "readTrialPlan"),
    ("ported-trials.json", "a test item filed on a person's step as its trial's first", ANY, "recordTrialOutcome"),
    ("ported-trials.json", "a round starts, or a guardrail stops the loop and asks the person", ANY, "getPipeline"),
    ("ported-trials.json", "a round starts, or a guardrail stops the loop and asks the person", ANY, "getStep"),
    ("ported-trials.json", "a round starts, or a guardrail stops the loop and asks the person", ANY, "getTrialPipeline"),
    ("ported-trials.json", "a round starts, or a guardrail stops the loop and asks the person", ANY, "listTrialOutcomes"),
    ("ported-trials.json", "a round starts, or a guardrail stops the loop and asks the person", ANY, "listTrialRounds"),
    ("ported-trials.json", "a round starts, or a guardrail stops the loop and asks the person", ANY, "openTrialStop"),
    ("ported-trials.json", "a round starts, or a guardrail stops the loop and asks the person", ANY, "readTrialPlan"),
    ("ported-trials.json", "a round starts, or a guardrail stops the loop and asks the person", ANY, "recordTrialRound"),
    ("ported-trials.json", "a round starts, or a guardrail stops the loop and asks the person", ANY, "recordTrialStop"),
    ("ported-trials.json", "a round starts, or a guardrail stops the loop and asks the person", ANY, "trialKeptGoing"),
    ("ported-trials.json", "a round starts, or a guardrail stops the loop and asks the person", ANY, "trialSpendCentsSince"),
    ("ported-trials.json", "the guardrails as the settings hold them", ANY, "getPipeline"),
    ("ported-trials.json", "the guardrails as the settings hold them", ANY, "getTrialPipeline"),
    ("ported-trials.json", "the guardrails as the settings hold them", ANY, "listTrialOutcomes"),
    ("ported-trials.json", "the guardrails as the settings hold them", ANY, "listTrialRounds"),
    ("ported-trials.json", "the guardrails as the settings hold them", ANY, "openTrialStop"),
    ("ported-trials.json", "the guardrails as the settings hold them", ANY, "recordTrialStop"),
    ("ported-trials.json", "the guardrails as the settings hold them", ANY, "trialKeptGoing"),
    ("ported-trials.json", "the guardrails as the settings hold them", ANY, "trialSpendCentsSince"),
    ("ported-trials.json", "only the person answers a stop, and each answer", ANY, "answerTrialStops"),
    ("ported-trials.json", "only the person answers a stop, and each answer", ANY, "assistAgent"),
    ("ported-trials.json", "only the person answers a stop, and each answer", ANY, "getPipeline"),
    ("ported-trials.json", "only the person answers a stop, and each answer", ANY, "getTrialPipeline"),
    ("ported-trials.json", "only the person answers a stop, and each answer", ANY, "trialStopByComment"),
    ("ported-supervisor-parts.json", "where work is in flight, and the overlap hold it puts on others (EO-912)", ANY, "listLegacyDispatches"),
    ("ported-supervisor-parts.json", "where work is in flight, and the overlap hold it puts on others (EO-912)", ANY, "setInferredDispatch"),
    ("ported-supervisor-parts.json", "a route taken past its traversal limit holds the item and says so (route limits)", ANY, "getPipelineVersion"),
    ("ported-supervisor-parts.json", "a route taken past its traversal limit holds the item and says so (route limits)", ANY, "graphForItem"),
    ("ported-supervisor-parts.json", "a route taken past its traversal limit holds the item and says so (route limits)", ANY, "latestResultArrivals"),
    ("ported-supervisor-parts.json", "where a result sends its item, and the escalations that park it instead (invariant 8)", ANY, "boundGraphForItem"),
    ("ported-supervisor-parts.json", "a run stopped by hand: recorded, standing, overtaken and cleared", ANY, "getSetting"),
    ("ported-supervisor-parts.json", "a dependency that released its waiting items goes back, and they are told", ANY, "getStep"),
    ("ported-supervisor-parts.json", "a dependency that released its waiting items goes back, and they are told", ANY, "isFinishedOnItsVersion"),
    ("ported-supervisor-parts.json", "mentions and parked replies become dispatches, reruns refused or honoured (refusals)", ANY, "getAgent"),
    ("ported-supervisor-parts.json", "mentions and parked replies become dispatches, reruns refused or honoured (refusals)", ANY, "listRunsForItem"),
    ("ported-supervisor-parts.json", "mentions and parked replies become dispatches, reruns refused or honoured (refusals)", ANY, "stepForItem"),
    ("ported-supervisor-parts.json", "whether a thread is carried on, and the sentence when it is not", ANY, "listRunsForItem"),
    // The registry the core folds (rust/W8.md R1): a case's own builtins and refused definitions.
    ("ported-roles-architect.json", "a draft judged as Publish judges it: the board as it stands, one with errors, refused definitions, modules waiting, a hand-off kept and a webhook reaching a step that sends", 11, "withProposedActions"),
    ("ported-roles-assist-reply.json", "a draft over a board this turn read: offered with an alternative refused in its place, or refused for a rename to a name taken, a branch needing a reason out of an agent step, inputs nothing declares, a version not kept", 7, "builtinInputs"),
    ("ported-roles-assist-reply.json", "a draft over a board this turn read: offered with an alternative refused in its place, or refused for a rename to a name taken, a branch needing a reason out of an agent step, inputs nothing declares, a version not kept", 8, "builtinInputs"),
    ("ported-roles-assist-reply.json", "which card is which draft; read for Publish and published as the graph pipeline:save takes, waiting on unapproved and deleted modules", 15, "withProposedActions"),
    ("ported-roles-assist-reply.json", "a reply's several cards: every refusal in one rejection, then the offered ones in one comment, each headed with its place and with headings in their words escaped", ANY, "getAttachment"),
    ("ported-roles-assist-reply.json", "a reply's several cards: every refusal in one rejection, then the offered ones in one comment, each headed with its place and with headings in their words escaped", ANY, "pipelineHasWebhookEntry"),
    ("ported-roles-assist-reply.json", "a change card: found by its record and its run, what the panel draws, and Apply; a card from a frozen proposal; cards that are not change cards", 13, "resolveModuleChangeProposal"),
    ("ported-roles-assist-reply.json", "a draft for a new pipeline: offered, or refused for a name or step ids the project has, a version it cannot restore, or a step on a stranger's workspace", ANY, "activeProjectId"),
    ("ported-roles-assist-reply.json", "a draft for a new pipeline: offered, or refused for a name or step ids the project has, a version it cannot restore, or a step on a stranger's workspace", ANY, "chatPipelineProjectId"),
    ("ported-roles-assist-reply.json", "a draft for a new pipeline: offered, or refused for a name or step ids the project has, a version it cannot restore, or a step on a stranger's workspace", ANY, "getWorkspace"),
    ("ported-roles-assist-reply.json", "a draft for a new pipeline: offered, or refused for a name or step ids the project has, a version it cannot restore, or a step on a stranger's workspace", ANY, "listPipelines"),
    ("ported-roles-assist-reply.json", "why a card cannot be offered and what it says, card by card", 42, "isDiverged"),
    ("ported-roles-assist-reply.json", "a draft for a new pipeline: offered, or refused for a name or step ids the project has, a version it cannot restore, or a step on a stranger's workspace", ANY, "pipelineHasWebhookEntry"),
    ("ported-roles-assist-reply.json", "a draft for a new pipeline: offered, or refused for a name or step ids the project has, a version it cannot restore, or a step on a stranger's workspace", ANY, "projectWorkspaceList"),
    ("ported-roles-assist-reply.json", "a draft over a board this turn read: offered with an alternative refused in its place, or refused for a rename to a name taken, a branch needing a reason out of an agent step, inputs nothing declares, a version not kept", ANY, "activeProjectId"),
    ("ported-roles-assist-reply.json", "a draft over a board this turn read: offered with an alternative refused in its place, or refused for a rename to a name taken, a branch needing a reason out of an agent step, inputs nothing declares, a version not kept", ANY, "listPipelines"),
    ("ported-roles-assist-reply.json", "a draft over a board this turn read: offered with an alternative refused in its place, or refused for a rename to a name taken, a branch needing a reason out of an agent step, inputs nothing declares, a version not kept", ANY, "pipelineHasWebhookEntry"),
    ("ported-roles-assist-reply.json", "a draft over a board this turn read: offered with an alternative refused in its place, or refused for a rename to a name taken, a branch needing a reason out of an agent step, inputs nothing declares, a version not kept", ANY, "pipelineVersionByNumber"),
    ("ported-roles-assist-reply.json", "a draft over a board this turn read: offered with an alternative refused in its place, or refused for a rename to a name taken, a branch needing a reason out of an agent step, inputs nothing declares, a version not kept", ANY, "versionSnapshot"),
    ("ported-roles-assist-reply.json", "which card is which draft; read for Publish and published as the graph pipeline:save takes, waiting on unapproved and deleted modules", ANY, "activeProjectId"),
    ("ported-roles-assist-reply.json", "which card is which draft; read for Publish and published as the graph pipeline:save takes, waiting on unapproved and deleted modules", ANY, "chatPipelineProjectId"),
    ("ported-roles-assist-reply.json", "which card is which draft; read for Publish and published as the graph pipeline:save takes, waiting on unapproved and deleted modules", ANY, "listModuleVersions"),
    ("ported-roles-assist-reply.json", "which card is which draft; read for Publish and published as the graph pipeline:save takes, waiting on unapproved and deleted modules", ANY, "listPipelines"),
    ("ported-roles-assist-reply.json", "which card is which draft; read for Publish and published as the graph pipeline:save takes, waiting on unapproved and deleted modules", ANY, "pipelineHasWebhookEntry"),
    ("ported-roles-assist-reply.json", "a turn's draft as it would be published once posted: refused where posting would refuse it, else the graph, modules saved on the way", ANY, "activeProjectId"),
    ("ported-roles-assist-reply.json", "a turn's draft as it would be published once posted: refused where posting would refuse it, else the graph, modules saved on the way", ANY, "chatPipelineProjectId"),
    ("ported-roles-assist-reply.json", "a turn's draft as it would be published once posted: refused where posting would refuse it, else the graph, modules saved on the way", ANY, "listPipelines"),
    ("ported-roles-assist-reply.json", "a turn's draft as it would be published once posted: refused where posting would refuse it, else the graph, modules saved on the way", ANY, "pipelineHasWebhookEntry"),
    ("ported-roles-assist-reply.json", "why a card cannot be offered and what it says, card by card", ANY, "getAttachment"),
    ("ported-roles-assist-reply.json", "why a card cannot be offered and what it says, card by card", ANY, "pipelineHasWebhookEntry"),
    ("ported-roles-architect.json", "a draft judged as Publish judges it: the board as it stands, one with errors, refused definitions, modules waiting, a hand-off kept and a webhook reaching a step that sends", ANY, "pipelineHasWebhookEntry"),
    ("ported-roles-architect.json", "the card a draft is offered with: nothing proposed, a pipeline gone, untested modules, a refused definition, a graph Publish would refuse, and one identical to the board", ANY, "pipelineHasWebhookEntry"),
    ("ported-roles-architect.json", "a card's removals: a step dropped without being declared, holding work or nothing, and one declared and kept at once", ANY, "pipelineHasWebhookEntry"),
    ("ported-roles-architect.json", "a card's added and changed steps: what a new step sets for itself, and each setting an existing step changes, old → new", ANY, "getWorkspace"),
    ("ported-roles-architect.json", "a card's added and changed steps: what a new step sets for itself, and each setting an existing step changes, old → new", ANY, "pipelineHasWebhookEntry"),
    ("ported-roles-architect.json", "a card's pipeline-wide changes: where work enters, a rename, entry rules, the icon, a restore, new agents, runtimes and modules, actions new, the same and changed, and what is worth knowing", ANY, "pipelineHasWebhookEntry"),
    ("ported-roles-architect.json", "a card for a pipeline the draft creates, and for one with no project of its own", ANY, "pipelineHasWebhookEntry"),    // The module catalog's writes (W8 C5), which both chats' harnesses answer for every case so the
    // rows stay the rows; held by `repo.rs`'s recording and by `modules.rs`' channels.
    ("ported-roles-build.json", "*", ANY, "saveModule"),
    ("ported-roles-build.json", "*", ANY, "putModuleTests"),
    ("ported-roles-build.json", "*", ANY, "deleteModuleTest"),
    ("ported-roles-assist-reply.json", "*", ANY, "saveModule"),
    ("ported-roles-assist-reply.json", "*", ANY, "addModuleTests"),
    ("ported-roles-assist-reply.json", "*", ANY, "putModuleTests"),
    ("ported-roles-assist-reply.json", "*", ANY, "deleteModuleTest"),
    ("ported-roles-assist-reply.json", "*", ANY, "moduleTestsWouldChange"),
];

/// Every call of a case.
const ANY: usize = usize::MAX;

/// Whether a case answered `function` itself at this call.
fn answered_by_case(recording: &str, what: &str, call: usize, function: &str) -> Option<usize> {
    ANSWERED_BY_CASE.iter().position(|entry| {
        entry.0 == recording
            && (entry.1 == "*" || entry.1 == what)
            && (entry.2 == usize::MAX || entry.2 == call)
            && entry.3 == function
    })
}

/// One recording's second replay: what it held, and what it could not.
pub struct Parity {
    recording: &'static str,
    tally: RefCell<Tally>,
}

#[derive(Default)]
struct Tally {
    /// Answers the port gave equal to the recorded ones, by function.
    held: BTreeMap<String, usize>,
    /// Answers a case gave itself, by function.
    by_case: BTreeMap<String, usize>,
    /// The allow-list entries used.
    used: HashSet<usize>,
    mismatches: Vec<String>,
}

/// A case of a recording, with what its rows and arguments name.
pub struct CaseParity<'a> {
    parity: &'a Parity,
    what: String,
    known: HashSet<String>,
    /// The calls of the case so far.
    calls: Cell<usize>,
    /// The ids a port minted where the recording minted others, as `(theirs, ours)`: a recorded
    /// answer the replay goes on with names the port's (S10d: a skill the port created, then
    /// named by a question still answered from the table).
    ids: RefCell<Vec<(String, String)>>,
}

impl Parity {
    pub fn new(recording: &'static str) -> Self {
        Self {
            recording,
            tally: RefCell::new(Tally::default()),
        }
    }

    /// A recorded case's parity: its rows and every call's arguments are what it names.
    pub fn case(&self, case: &Value) -> CaseParity<'_> {
        let mut known = HashSet::new();
        strings(&case["tables"], &mut known);
        for call in case["calls"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
        {
            strings(&call["args"], &mut known);
        }
        CaseParity {
            parity: self,
            what: case["what"].as_str().unwrap_or_default().to_owned(),
            known,
            calls: Cell::new(0),
            ids: RefCell::new(Vec::new()),
        }
    }

    /// The tally, printed, and the gate: no port answered unlike the TypeScript, every
    /// allow-listed case answered by itself, and something held.
    pub fn finish(&self) -> (usize, usize) {
        let tally = self.tally.borrow();
        let held: usize = tally.held.values().sum();
        let by_case: usize = tally.by_case.values().sum();
        eprintln!(
            "{}: {held} answers held through the store {:?}; {by_case} answered by their case {:?}",
            self.recording, tally.held, tally.by_case
        );
        assert!(
            tally.mismatches.is_empty(),
            "{}: {} answers unlike the recording:\n{}",
            self.recording,
            tally.mismatches.len(),
            tally
                .mismatches
                .iter()
                .enumerate()
                .map(|(index, mismatch)| {
                    if index < 3 || std::env::var_os("EO_PARITY_ALL").is_some() {
                        mismatch.clone()
                    } else {
                        mismatch.lines().next().unwrap_or_default().to_owned()
                    }
                })
                .collect::<Vec<_>>()
                .join("\n")
        );
        let stale: Vec<_> = ANSWERED_BY_CASE
            .iter()
            .enumerate()
            .filter(|(index, entry)| {
                entry.0 == self.recording && entry.1 != "*" && !tally.used.contains(index)
            })
            .collect();
        assert!(stale.is_empty(), "allow-listed but never asked: {stale:?}");
        (held, by_case)
    }
}

impl<'a> CaseParity<'a> {
    /// The questions of the case's next call, asked of `table` and answered by the ports on
    /// `store`.
    pub fn checked(&'a self, store: &'a Store, table: &'a Table) -> Checked<'a> {
        let call = self.calls.get();
        self.calls.set(call + 1);
        Checked {
            case: self,
            call,
            store,
            table,
        }
    }
}

/// [`Unported`] for a replay's second pass.
pub struct Checked<'a> {
    case: &'a CaseParity<'a>,
    call: usize,
    store: &'a Store,
    table: &'a Table,
}

/// An answer as the recording writes it.
fn written(answer: &Outcome<Value>) -> Value {
    let mut out = Map::new();
    match answer {
        Ok(value) if is_undefined(value) => {
            out.insert("undefined".into(), Value::Bool(true));
        }
        Ok(value) => {
            out.insert("returned".into(), value.clone());
        }
        Err(thrown) => {
            out.insert("threw".into(), Value::String(thrown.0.clone()));
        }
    }
    Value::Object(out)
}

impl Unported for Checked<'_> {
    fn call(&self, function: &str, args: Vec<Value>) -> Outcome<Value> {
        let untranslated = self.table.call(function, args.clone());
        let recorded = translated(untranslated.clone(), &self.case.ids.borrow());
        if !repo::ports(function) {
            return recorded;
        }
        let parity = self.case.parity;
        let by_case = answered_by_case(parity.recording, &self.case.what, self.call, function);
        if let Some(entry) = by_case {
            let mut tally = parity.tally.borrow_mut();
            tally.used.insert(entry);
            if repo::writes(function) {
                *tally.by_case.entry(function.to_owned()).or_default() += 1;
                return recorded;
            }
        }
        let Some(ours) = repo::answer(self.store, function, &args) else {
            return recorded;
        };
        let mut our_names = Vec::new();
        let mut their_names = Vec::new();
        let mine = minted(&written(&ours), &self.case.known, &mut our_names);
        let theirs = minted(&written(&recorded), &self.case.known, &mut Vec::new());
        let mut tally = parity.tally.borrow_mut();
        if mine == theirs {
            *tally.held.entry(function.to_owned()).or_default() += 1;
            minted(&written(&untranslated), &self.case.known, &mut their_names);
            let mut ids = self.case.ids.borrow_mut();
            for (theirs, ours) in their_names.into_iter().zip(our_names) {
                if theirs != ours && !ids.iter().any(|(held, _)| *held == theirs) {
                    ids.push((theirs, ours));
                }
            }
            ours
        } else if by_case.is_some() {
            *tally.by_case.entry(function.to_owned()).or_default() += 1;
            recorded
        } else {
            let mismatch = format!(
                "(\"{}\", {:?}, {}, \"{function}\") ({}):\n  ours   {}\n  theirs {}",
                parity.recording,
                self.case.what,
                self.call,
                Value::Array(args),
                cut(&mine),
                cut(&theirs)
            );
            tally.mismatches.push(mismatch);
            recorded
        }
    }
}

/// A recorded answer with each id the recording minted where a port minted another renamed to
/// the port's.
fn translated(answer: Outcome<Value>, ids: &[(String, String)]) -> Outcome<Value> {
    fn walk(value: &Value, ids: &[(String, String)]) -> Value {
        match value {
            Value::String(text) => {
                let mut out = String::new();
                let mut last = 0;
                for (start, end) in uuids_in(text) {
                    let id = &text[start..end];
                    out.push_str(&text[last..start]);
                    match ids.iter().find(|(theirs, _)| theirs == id) {
                        Some((_, ours)) => out.push_str(ours),
                        None => out.push_str(id),
                    }
                    last = end;
                }
                out.push_str(&text[last..]);
                Value::String(out)
            }
            Value::Array(items) => Value::Array(items.iter().map(|item| walk(item, ids)).collect()),
            Value::Object(fields) => Value::Object(
                fields
                    .iter()
                    .map(|(key, item)| (key.clone(), walk(item, ids)))
                    .collect(),
            ),
            other => other.clone(),
        }
    }
    if ids.is_empty() {
        return answer;
    }
    answer.map(|value| walk(&value, ids))
}

fn cut(value: &Value) -> String {
    let text = value.to_string();
    if text.len() > 700 {
        let mut end = 700;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        format!("{}…", &text[..end])
    } else {
        text
    }
}

#[test]
fn every_name_a_recording_asks_is_ported_or_a_table_that_says_why() {
    let mut unlisted = std::collections::BTreeSet::new();
    for recording in [
        "ported-memory.json",
        "ported-trials.json",
        "ported-supervisor-parts.json",
        "ported-supervisor-state.json",
        "ported-roles-assist-reply.json",
        "ported-roles-discussion.json",
        "ported-roles-architect.json",
        "ported-roles-build.json",
    ] {
        let recorded = super::common::fixture(recording);
        for case in recorded["cases"].as_array().expect("cases") {
            for call in case["calls"].as_array().expect("calls") {
                for asked in call["asked"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_default()
                {
                    let name = asked["fn"].as_str().unwrap_or_default();
                    if !repo::ports(name) && !repo::TABLES.iter().any(|(table, _)| *table == name) {
                        unlisted.insert(name.to_owned());
                    }
                }
            }
        }
    }
    assert!(
        unlisted.is_empty(),
        "asked, neither ported nor a table: {unlisted:?}"
    );
}
