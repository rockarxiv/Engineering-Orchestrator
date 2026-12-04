//! The repo behind W7c's seams (rust/W7D.md, S3): the TypeScript functions W7c's and W7d's ports
//! ask through [`Unported`], answered from the database.
//!
//! W7c's roles, memory and trials, and W7d's supervisor helpers, reach what was not ported when
//! they were through `Unported::call(name, args)`, one question per call, named as the TypeScript
//! function is named, answered from a recording's table in their replays. Here each name that is a
//! database function is a port of it on W7a's [`Store`], and [`StoreUnported`] answers a question
//! from the store where a port exists, handing every other name on to what stands behind it: a
//! recording's table in a replay, [`Unwired`] (which panics with the name, as W7d's seams do in a
//! live run) until the slice that ports it lands.
//!
//! `db.transaction`'s boundaries, which the ports ask as `transaction` and `transaction.end`, are
//! real: the first is `BEGIN IMMEDIATE` (a savepoint inside one already open), the second its
//! `COMMIT` or `ROLLBACK`, so `applyModuleChange`'s post-write reads run inside the transaction
//! its writes made, as they do in the TypeScript.
//!
//! Each port is held two ways: every W7c and W7d recording is replayed a second time with its
//! questions answered here, from the replay's own rows, each answer equal to the recorded one
//! (`apps/shell/tests/ported/repo_parity.rs`); and `apps/desktop/src/main/shell/ported.repo.test.ts` records
//! each function directly, edge cases included, into `apps/shell/tests/fixtures/ported-repo.json`, which
//! `apps/shell/tests/ported/repo.rs` replays.
//!
//! The names that are not database functions stay tables until their own slice: see [`TABLES`].

pub mod agent_attachments;
pub mod agents;
pub mod attachments;
pub mod comments;
pub mod consolidations;
pub mod items;
pub mod memories;
pub mod modules;
pub mod pipelines;
pub mod projects;
pub mod record;
pub mod runs;
pub mod settings;
pub mod skills;
pub mod transitions;
pub mod trials;
pub mod versions;
pub mod watches;

use serde_json::Value;

use super::store::{Outcome, Store};
use super::unported::Unported;

/// The questions this module answers from the database, each named as the TypeScript function it
/// ports (the transaction's boundaries as the ports ask them).
pub const PORTED: &[&str] = &[
    "transaction",
    "transaction.end",
    // registry.ts and @eo/core's registry, from the fold the core installs (rust/W8.md R1)
    "builtinInputs",
    "withProposedActions",
    // settingsRepo.ts
    "getSetting",
    "setSetting",
    "clearSetting",
    // agentsRepo.ts
    "getAgent",
    "listAgents",
    "assistAgent",
    // pipelineStepsRepo.ts, jobsRepo.ts
    "getPipeline",
    "getStep",
    "listPipelineSteps",
    "listStepsForPipeline",
    "listRoutesForPipeline",
    "listPipelines",
    "offBoardStepIds",
    "pipelineHasWebhookEntry",
    // divergenceRepo.ts (W8 C4a)
    "isDiverged",
    // pipelineVersionsRepo.ts
    "getPipelineVersion",
    "pipelineVersionByNumber",
    "versionSnapshot",
    "boundGraphForItem",
    "graphForItem",
    "stepForItem",
    "stepsOfVersion",
    "versionHasStep",
    "stepsByItemVersion",
    "finishedItemIds",
    "isFinishedOnItsVersion",
    // projectsRepo.ts, workspacesRepo.ts, ipc/repositoryCommands.ts, ipc/pipelineHome.ts
    "getProject",
    "archivedProjectOf",
    "itemsOnArchivedProjects",
    "itemsMidAdoption",
    "getWorkspace",
    "workspaceLabel",
    "projectWorkspaceList",
    "activeProjectId",
    "chatPipelineProjectId",
    // itemsRepo.ts, itemDepsRepo.ts
    "getItemByKey",
    "listChildItemsIncludingArchived",
    "listItemsOnStepIncludingArchived",
    "listItemsIncludingArchived",
    "listHeldItemIds",
    "listAllDependencies",
    "listDependents",
    "listDependencies",
    // transitionsRepo.ts
    "listTransitionsForItem",
    "lastMover",
    "hasTransition",
    "latestResultArrivals",
    "lastHumanCommentAt",
    "listRouteTraversals",
    "stepEntryTransitionIds",
    "stepEntryTimes",
    "gateArrivals",
    // runsRepo.ts, runEventsRepo.ts
    "listRunsForItem",
    "latestRunForItem",
    "listRunsFailedSince",
    "listDispatches",
    "dispatchOf",
    "listLegacyDispatches",
    "setInferredDispatch",
    "listAwaitingInputItemIds",
    "resumableRunCwds",
    "runsNeedingSync",
    "listRunEventsSince",
    // commentsRepo.ts (the whole thread; a window is not ported), attachmentsRepo.ts
    "listCommentsForItem",
    "deleteComment",
    "getAttachment",
    "listItemAttachments",
    "listAttachmentsForItem",
    // itemWatchesRepo.ts, policy/personBudget.ts
    "getItemWatch",
    "listItemWatches",
    "listItemWatchesOnCurrentSteps",
    "watchStayOf",
    "ownerOfItem",
    // trialsRepo.ts, trialLoopsRepo.ts
    "getTrialPipeline",
    "readTrialPlan",
    "readTrialStepSources",
    "trialItemsInRunningLoops",
    "recordTrialRound",
    "listTrialRounds",
    "newestTrialRound",
    "recordTrialOutcome",
    "listTrialOutcomes",
    "trialOutcomeForRun",
    "recordTrialStop",
    "trialStopByComment",
    "listTrialStops",
    "openTrialStop",
    "answerTrialStops",
    "trialKeptGoing",
    "trialSpendCentsSince",
    // modulesRepo.ts, moduleTestsRepo.ts, moduleVersionsRepo.ts, moduleTrialGrantsRepo.ts (reads)
    "getModule",
    "listModuleTests",
    "moduleForkedFrom",
    "listModuleVersions",
    "moduleInLiveUse",
    // messagesRepo.ts, the record's copies on a replica
    "upsertReplicaMessage",
    "listOpenMessageIds",
    "isRecordCopy",
    "forgetMessagesGoneFromTheRecord",
    "forgetHandledRecordMessages",
    "forgetMessage",
    // roles/moduleChangeProposals.ts (S6): a frozen proposal read back, and its card
    "resolveModuleChangeProposal",
    "drawReferencedModuleChange",
    // memoriesRepo.ts and memoryUseRepo.ts's `lastDeliveredAt` (S10a)
    "getMemory",
    "listMemories",
    "activeMemoriesIn",
    "countActiveMemories",
    "containerScopeProjectId",
    "memoryScopeProjectId",
    "memoryEntryProjectId",
    "addMemory",
    "supersedeProblem",
    "noteMemory",
    "editMemory",
    "retireMemory",
    "restoreMemory",
    "lastDeliveredAt",
    // skillsRepo.ts, agentAttachmentsRepo.ts's write, skillProposalsRepo.ts, skills/heldSkills.ts
    // and skills/archival.ts (S10d): see `skills::PORTED`
    "getSkill",
    "getSkillBySlug",
    "listSkills",
    "listSkillVersions",
    "skillVersionOf",
    "skillOwner",
    "saveSkill",
    "archiveSkill",
    "upsertReplicaSkill",
    "holdSkillCopy",
    "releaseHeldSkillCopies",
    "setAgentAttachment",
    "tellHeldSkillCopies",
    "archiveUnusedSkills",
    "recordSkillProposal",
    "decideSkillProposal",
    "listDiscardedSkillProposals",
    "skillProposalDiscarded",
];

/// The names in [`PORTED`] that are the registry's rather than a repo file's (`registry.ts` and
/// `@eo/core`'s `builtinInputs`), answered from the fold the core installs and the roles' own
/// definitions (rust/W8.md R1).
pub const REGISTRY: &[&str] = &["builtinInputs", "withProposedActions"];

/// The names asked through [`Unported`] that this slice does not answer from the database, and
/// stay recorded tables until the slice that owns them: what each is, and why it is not here.
/// The first group are not database functions at all; the second are, and are left for the slice
/// named (`apps/shell/tests/ported/repo_parity.rs` holds every name a recording asks to one list or the
/// other).
pub const TABLES: &[(&str, &str)] = &[
    // In memory, not in the database.
    (
        "sectionLockFor",
        "the record's section locks, in the device record's memory (S12)",
    ),
    (
        "watchesHeld",
        "the supervisor's checks in flight, in memory (S2, S8)",
    ),
    (
        "watchingUntil",
        "the supervisor's checks in flight, in memory (S2, S8)",
    ),
    // Callbacks a caller hands in.
    ("packMeaningInForce", "the pack's callback"),
    ("reachedGateWarning", "the pack's callback"),
    ("capacityKeyOf", "the pack's callback (W7b's closures)"),
    ("dispatchGate", "the pack's callback (W7b's closures)"),
    (
        "dispatchBlockers",
        "the engine's composite, asked as a callback",
    ),
    (
        "engine.notifyStateChange",
        "the engine's callback; the spine (S5) owns it",
    ),
    ("stepFor", "the caller's callback"),
    ("hasActiveRun", "the caller's callback"),
    ("ensureRun", "the caller's callback"),
    (
        "reviewFor",
        "the supervisor's callback to the quiet-chat review",
    ),
    (
        "newEntries",
        "the consolidator's callback (S10c: `supervisor::consolidator` answers it from the rows)",
    ),
    (
        "runsDeliveredSince",
        "the consolidator's callback (S10c: `supervisor::consolidator` answers it from the rows)",
    ),
    // Files, processes and side calls.
    (
        "filesUnder",
        "the file system (`supervisor/workspaceFiles.ts`)",
    ),
    (
        "readTrialPublish",
        "a trial's publish, read from its files (`trials/publish.ts`)",
    ),
    (
        "workspaceFor",
        "the pack's workspace kinds, async (`supervisor/workspaceResolution.ts`, S4)",
    ),
    (
        "skillRunScope",
        "the pack's workspace resolution (`supervisor/workspaceResolution.ts`, S4)",
    ),
    (
        "deliverableSkills",
        "what a worktree is handed, the agent attachments' writers (S4)",
    ),
    (
        "toolSurfaceVerdict",
        "the agent attachments' fingerprints (S4)",
    ),
    ("sideCall", "a side call to a model (S10a)"),
    // W7c's own functions, ported in `roles/`, that the assistant's reply asks as seams.
    (
        "renderProposal",
        "W7c's `discussion.ts`, ported in roles; a seam of the reply's recording",
    ),
    (
        "itemTypeCardBody",
        "W7c's `itemTypeCards.ts`, ported in roles; a seam of the reply's recording",
    ),
    (
        "itemTypeCardRefusal",
        "W7c's `itemTypeCards.ts`, ported in roles; a seam of the reply's recording",
    ),
    (
        "jobCardBody",
        "W7c's `jobCards.ts`, ported in roles; a seam of the reply's recording",
    ),
    (
        "jobCardRefusal",
        "W7c's `jobCards.ts`, ported in roles; a seam of the reply's recording",
    ),
    // The gallery's template updates.
    (
        "heldByTheRecord",
        "the gallery's template updates and the record (`gallery/templateUpdates.ts`, S12)",
    ),
    (
        "noUpdateConflict",
        "the gallery's update conflicts (`gallery/updateConflictDetail.ts`, S12)",
    ),
    // Database functions left for a later slice.
    (
        "saveModule",
        "the module catalog's writes: a version filed, trial grants withdrawn (S6)",
    ),
    ("addModuleTests", "the module catalog's writes (S6)"),
    ("putModuleTests", "the module catalog's writes (S6)"),
    ("deleteModuleTest", "the module catalog's writes (S6)"),
    ("moduleTestsWouldChange", "the module catalog's writes (S6)"),
    (
        "getConsolidation",
        "the consolidations' repository: `repo::consolidations` answers it (S10c), kept a table for W7c's skill-proposal recordings",
    ),
    (
        "resolveAgentAttachmentsForRun",
        "the agent attachments' resolver (S4)",
    ),
    (
        "itemEntryRefusal",
        "the entry rules' judgement over a module's answer (S8)",
    ),
    (
        "openUpdateConflict",
        "the gallery's held template updates (S12)",
    ),
];

/// What stands behind the repo where a name is not ported: a live run's seam, which fails loudly
/// with the name so a scenario that reaches it stays listed (rust/W7D.md).
pub struct Unwired;

impl Unported for Unwired {
    fn call(&self, function: &str, _: Vec<Value>) -> Outcome<Value> {
        panic!("{function} is not ported yet, and nothing answers it")
    }
}

/// [`Unported`] answered from the database: each name in [`PORTED`] by its port on `store`, every
/// other name by `rest`.
pub struct StoreUnported<'a> {
    store: &'a Store,
    rest: &'a dyn Unported,
}

impl<'a> StoreUnported<'a> {
    pub fn new(store: &'a Store, rest: &'a dyn Unported) -> Self {
        Self { store, rest }
    }
}

impl Unported for StoreUnported<'_> {
    fn call(&self, function: &str, args: Vec<Value>) -> Outcome<Value> {
        match answer(self.store, function, &args) {
            Some(answered) => answered,
            None => self.rest.call(function, args),
        }
    }
}

/// The ported names that write: a replay whose case answered one of them itself does not ask the
/// port, so the rows stay what the case left.
pub const WRITES: &[&str] = &[
    "transaction",
    "transaction.end",
    "setSetting",
    "clearSetting",
    "setInferredDispatch",
    "deleteComment",
    "recordTrialRound",
    "recordTrialOutcome",
    "recordTrialStop",
    "answerTrialStops",
    "upsertReplicaMessage",
    "forgetMessagesGoneFromTheRecord",
    "forgetHandledRecordMessages",
    "forgetMessage",
    "addMemory",
    "noteMemory",
    "editMemory",
    "retireMemory",
    "restoreMemory",
    "saveSkill",
    "archiveSkill",
    "upsertReplicaSkill",
    "holdSkillCopy",
    "releaseHeldSkillCopies",
    "setAgentAttachment",
    "tellHeldSkillCopies",
    "archiveUnusedSkills",
    "recordSkillProposal",
    "decideSkillProposal",
];

/// Whether `function` writes.
pub fn writes(function: &str) -> bool {
    WRITES.contains(&function)
}

/// Whether `function` is answered here.
pub fn ports(function: &str) -> bool {
    PORTED.contains(&function)
}

/// `function(...args)` on `store`, where it is ported: what it returned (eo-js's `undefined` for
/// `undefined`) or threw. `None` for a name not ported, or a form of one that is not (a windowed
/// `listCommentsForItem`).
pub fn answer(store: &Store, function: &str, args: &[Value]) -> Option<Outcome<Value>> {
    match function {
        "transaction" => Some(store.begin().map(|()| eo_js::undefined_value())),
        "transaction.end" => Some(
            store
                .end(arg(args, 0).as_str() == Some("committed"))
                .map(|()| eo_js::undefined_value()),
        ),
        // The registry the core folds (rust/W8.md R1): the builtins in force, and the proposals
        // laid over the roles' own definitions where the core can vouch for what ajv compiles.
        "builtinInputs" => Some(Ok(crate::ported::registry::builtin_inputs(
            arg(args, 0).as_str(),
        ))),
        "withProposedActions" => {
            let proposed = arg(args, 0).as_array().cloned().unwrap_or_default();
            match store.read(|connection| {
                Ok(crate::ported::agents_writes::with_proposed_actions(
                    connection, &proposed,
                ))
            }) {
                Err(thrown) => Some(Err(thrown)),
                Ok(Err(message)) => Some(Err(crate::core::store::Thrown(message))),
                Ok(Ok(answered)) => answered.map(Ok),
            }
        }
        // `isDiverged(db, pipelineId)` (W8 C4a).
        "isDiverged" => Some(
            store
                .read(|connection| {
                    crate::core::channels::pipelines::suggestions::is_diverged(
                        connection,
                        text(args, 0),
                    )
                })
                .map(Value::Bool),
        ),
        _ => settings::answer(store, function, args)
            .or_else(|| agents::answer(store, function, args))
            .or_else(|| pipelines::answer(store, function, args))
            .or_else(|| versions::answer(store, function, args))
            .or_else(|| projects::answer(store, function, args))
            .or_else(|| items::answer(store, function, args))
            .or_else(|| transitions::answer(store, function, args))
            .or_else(|| runs::answer(store, function, args))
            .or_else(|| comments::answer(store, function, args))
            .or_else(|| attachments::answer(store, function, args))
            .or_else(|| watches::answer(store, function, args))
            .or_else(|| modules::answer(store, function, args))
            .or_else(|| trials::answer(store, function, args))
            .or_else(|| record::answer(store, function, args))
            .or_else(|| memories::answer(store, function, args))
            .or_else(|| skills::answer(store, function, args))
            .or_else(|| crate::core::roles::module_change_proposals::answer(store, function, args)),
    }
}

/// The argument at `index`, `null` where it was not given (the recorder writes `undefined` so).
pub(crate) fn arg(args: &[Value], index: usize) -> &Value {
    args.get(index).unwrap_or(&Value::Null)
}

/// The argument at `index` where it is a string.
pub(crate) fn text(args: &[Value], index: usize) -> &str {
    arg(args, index).as_str().unwrap_or_default()
}

/// A value the TypeScript returns where it may be `undefined`.
pub(crate) fn or_undefined(found: Option<Value>) -> Value {
    found.unwrap_or_else(eo_js::undefined_value)
}

/// `undefined`, for a function that returns nothing.
pub(crate) fn nothing(done: Outcome<()>) -> Outcome<Value> {
    done.map(|()| eo_js::undefined_value())
}

#[cfg(test)]
mod tests;
