import { sql } from "drizzle-orm";
import { afterAll, beforeAll, expect, it, vi } from "vitest";
import type { Db, DbHandle } from "../db/client.js";
import { onCommentsRemoved } from "../db/commentEvents.js";
import { getAgent, listAgents } from "../db/repos/agentsRepo.js";
import { getAttachment, listAttachmentsForItem, listItemAttachments } from "../db/repos/attachmentsRepo.js";
import { deleteComment, listCommentsForItem } from "../db/repos/commentsRepo.js";
import { listAllDependencies, listDependencies, listDependents } from "../db/repos/itemDepsRepo.js";
import { getItemByKey, listChildItemsIncludingArchived, listHeldItemIds, listItemsIncludingArchived, listItemsOnStepIncludingArchived } from "../db/repos/itemsRepo.js";
import { getItemWatch, listItemWatches, listItemWatchesOnCurrentSteps, watchStayOf } from "../db/repos/itemWatchesRepo.js";
import { isDiverged } from "../db/repos/divergenceRepo.js";
import { pipelineHasWebhookEntry } from "../db/repos/jobsRepo.js";
import {
  forgetHandledRecordMessages,
  forgetMessage,
  forgetMessagesGoneFromTheRecord,
  isRecordCopy,
  listOpenMessageIds,
  upsertReplicaMessage,
} from "../db/repos/messagesRepo.js";
import {
  activeMemoriesIn,
  addMemory,
  containerScopeProjectId,
  countActiveMemories,
  editMemory,
  getMemory,
  listMemories,
  memoryEntryProjectId,
  memoryScopeProjectId,
  noteMemory,
  restoreMemory,
  retireMemory,
  supersedeProblem,
} from "../db/repos/memoriesRepo.js";
import { lastDeliveredAt } from "../db/repos/memoryUseRepo.js";
import { getModule, moduleForkedFrom, saveModule } from "../db/repos/modulesRepo.js";
import { addModuleTests, deleteModuleTest, listModuleTests, moduleTestsWouldChange, putModuleTests } from "../db/repos/moduleTestsRepo.js";
import { moduleInLiveUse } from "../db/repos/moduleTrialGrantsRepo.js";
import { listModuleVersions } from "../db/repos/moduleVersionsRepo.js";
import { changeBaseOf } from "../roles/moduleChange.js";
import { drawReferencedModuleChange, resolveModuleChangeProposal } from "../roles/moduleChangeProposals.js";
import { getPipeline, getStep, listPipelines, listPipelineSteps, listRoutesForPipeline, listStepsForPipeline, offBoardStepIds } from "../db/repos/pipelineStepsRepo.js";
import {
  boundGraphForItem,
  finishedItemIds,
  getPipelineVersion,
  graphForItem,
  isFinishedOnItsVersion,
  pipelineVersionByNumber,
  stepForItem,
  stepsByItemVersion,
  stepsOfVersion,
  versionHasStep,
  versionSnapshot,
} from "../db/repos/pipelineVersionsRepo.js";
import { archivedProjectOf, getProject, itemsMidAdoption, itemsOnArchivedProjects, projectWorkspaceList } from "../db/repos/projectsRepo.js";
import { listRunEventsSince } from "../db/repos/runEventsRepo.js";
import {
  dispatchOf,
  latestRunForItem,
  listAwaitingInputItemIds,
  listDispatches,
  listLegacyDispatches,
  listRunsFailedSince,
  listRunsForItem,
  resumableRunCwds,
  runsNeedingSync,
  setInferredDispatch,
} from "../db/repos/runsRepo.js";
import { clearSetting, getSetting, setSetting } from "../db/repos/settingsRepo.js";
import {
  gateArrivals,
  hasTransition,
  lastHumanCommentAt,
  lastMover,
  latestResultArrivals,
  listRouteTraversals,
  listTransitionsForItem,
  stepEntryTimes,
  stepEntryTransitionIds,
} from "../db/repos/transitionsRepo.js";
import {
  answerTrialStops,
  listTrialOutcomes,
  listTrialRounds,
  listTrialStops,
  newestTrialRound,
  openTrialStop,
  recordTrialOutcome,
  recordTrialRound,
  recordTrialStop,
  trialKeptGoing,
  trialOutcomeForRun,
  trialSpendCentsSince,
  trialStopByComment,
} from "../db/repos/trialLoopsRepo.js";
import { getTrialPipeline, readTrialPlan, readTrialStepSources, trialItemsInRunningLoops } from "../db/repos/trialsRepo.js";
import { getWorkspace, workspaceLabel } from "../db/repos/workspacesRepo.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import { chatPipelineProjectId } from "../ipc/pipelineHome.js";
import { activeProjectId } from "../ipc/repositoryCommands.js";
import { ownerOfItem } from "../policy/personBudget.js";
import { assistAgent } from "../roles/assist.js";
import { holdTo } from "../testing/portedRecorder.js";
import { json, steadied } from "../testing/unportedRecorder.js";

/**
 * W7d S3 (rust/W7D.md): the repo functions W7c's and W7d's ports ask through `Unported`, ported
 * natively in rust/eo-core/src/core/repo, recorded function by function.
 *
 * Every port is also held by replaying the W7c and W7d recordings with their questions answered
 * from the database (`tests/ported/repo_parity.rs`); this recording holds each one directly,
 * edge cases included, and the ones those recordings could not hold from rows because a case
 * answered them itself. Each case arranges rows with fixed ids and times, calls one function after
 * another with the clock stopped, and records each call's arguments, what it returned (a `Map` and
 * a `Set` as rust/RULES.md's markers) or threw, and what it announced; then every row of every
 * table. `tests/ported/repo.rs` replays it through `core::repo::answer`.
 */

const NOW = 1_780_000_000_000;
const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;

const PERSON = id(0xa1);
const OWNER = id(0xa2);
const P1 = id(0x91);
const P2 = id(0x92);
const P_ARCHIVED = id(0x93);
const P_ADOPTING = id(0x94);
const WS_GIT = id(0x81);
const WS_FOLDER = id(0x82);
const WS_NONE = id(0x83);
const TYPE = id(0x71);
const PIPE = id(0x51);
const PIPE_B = id(0x52);
const SHARED = id(0x53);
const SUGGESTIONS = id(0x54);
const ARCHIVED_PIPE = id(0x55);
const TRIAL = id(0x56);
const OTHER = id(0x57);
const UNSPLIT = id(0x58);
const V1 = id(0x5a);
const V2 = id(0x5b);
const V_BAD = id(0x5c);
const S_TODO = id(0x61);
const S_BUILD = id(0x62);
const S_DONE = id(0x63);
const S_OLD = id(0x64);
const S_ODD = id(0x65);
const S_CHAT = id(0x66);
const S_B = id(0x67);
const S_TRIAL = id(0x68);
const S_OTHER = id(0x69);
const S_NEW = id(0x6a);
const ITEM = (n: number): string => id(0x1000 + n);
const COMMENT = (n: number): string => id(0x2000 + n);
const MESSAGE = (n: number): string => id(0x3000 + n);
const RUN = (n: number): string => id(0x4000 + n);
const FILE = (n: number): string => id(0x5000 + n);
const TRANSITION = (n: number): string => id(0x6000 + n);
const WATCH = (n: number): string => id(0x6800 + n);
const MODULE = (n: number): string => id(0x7000 + n);
const ROUND = (n: number): string => id(0x7200 + n);
const STOP = (n: number): string => id(0x7300 + n);
const OUTCOME = (n: number): string => id(0x7400 + n);
const AGENT = id(0xe1);
const ARCHIVED_AGENT = id(0xe2);
const JOB = (n: number): string => id(0xb0 + n);
const MISSING = id(0xfff);
const MEMORY = (n: number): string => id(0x8000 + n);
const CONTAINER_TYPE = id(0x72);
const WS_ELSEWHERE = id(0x84);

/** Every table a ported function reads or writes. */
const TABLES = [
  "app_settings",
  "people",
  "projects",
  "workspaces",
  "item_types",
  "agents",
  "pipelines",
  "pipeline_steps",
  "step_routes",
  "pipeline_versions",
  "items",
  "item_extensions",
  "item_deps",
  "transitions",
  "comments",
  "comment_mentions",
  "attachments",
  "jira_attachment_links",
  "outbox",
  "runs",
  "run_events",
  "side_calls",
  "item_watches",
  "jobs",
  "modules",
  "module_tests",
  "module_versions",
  "module_trial_grants",
  "module_change_proposals",
  "trial_rounds",
  "trial_outcomes",
  "trial_stops",
  "messages",
  "memories",
];

/** A row, written raw: an object or array column as its JSON, a boolean as 0 or 1. */
type Put = (table: string, row: Record<string, unknown>) => void;

interface Call {
  fn: string;
  args?: unknown[];
  now?: number;
}

interface Case {
  what: string;
  arrange: (put: Put) => void;
  calls: Call[];
}

interface Recorded {
  fn: string;
  args: unknown[];
  now: number;
  returned?: unknown;
  undefined?: true;
  threw?: string;
  fired: unknown[];
}

const step = (stepId: string, pipelineId: string, position: number, fields: Record<string, unknown> = {}): Record<string, unknown> => ({
  id: stepId,
  pipeline_id: pipelineId,
  position,
  name: `Step ${stepId.slice(-2)}`,
  type: "agent",
  ...fields,
});

/** A step as a version's document holds it. */
const frozen = (stepId: string, pipelineId: string, position: number, fields: Record<string, unknown> = {}): Record<string, unknown> => ({
  id: stepId,
  pipelineId,
  position,
  name: `Step ${stepId.slice(-2)} (v1)`,
  type: "agent",
  agentId: null,
  entryAction: null,
  instructionsSummary: null,
  isTerminal: false,
  planMode: false,
  ...fields,
});

const item = (n: number, fields: Record<string, unknown> = {}): Record<string, unknown> => ({
  id: ITEM(n),
  key: `SHOP-${n}`,
  type_id: TYPE,
  title: `Item ${n}`,
  body: "Body",
  project_id: P1,
  spec: "{}",
  pipeline_id: PIPE,
  step_id: S_TODO,
  created_at: 20 + n,
  updated_at: 20 + n,
  ...fields,
});

/** What most cases stand on: two projects and their workspaces, a type, an agent, and the Delivery pipeline. */
function base(put: Put): void {
  put("people", { id: PERSON, name: "Ada", created_at: 1 });
  put("people", { id: OWNER, name: "Owen", created_at: 2 });
  put("projects", { id: P1, name: "Shop", key_prefix: "SHOP", created_at: 1, updated_at: 1, owner_id: OWNER });
  put("projects", { id: P2, name: "Ops", key_prefix: "OPS", created_at: 2, updated_at: 2, managed_at: 5 });
  put("workspaces", { id: WS_GIT, project_id: P1, kind: "git-worktree", config: '{"name":"shop","repoPath":"/repos/shop"}', position: 1, created_at: 10, updated_at: 11 });
  put("workspaces", { id: WS_FOLDER, project_id: P1, kind: "folder", config: '{"path":"/notes"}', position: 0, created_at: 12, updated_at: 12 });
  put("workspaces", { id: WS_NONE, project_id: P2, kind: "none", config: '{"anything":[1]}', position: 0, created_at: 13, updated_at: 13 });
  put("item_types", { id: TYPE, project_id: P1, pack_slug: "developer", slug: "story", label: "Story", plural: "Stories", created_at: 1 });
  put("agents", { id: AGENT, name: "Builder", role: "implementer", provider: "claude", model: "m", instructions: "Build.", config: '{"allowedTools":["Read"]}', updated_at: 1 });
  put("pipelines", { id: PIPE, project_id: P1, name: "Delivery", entry_step_id: S_TODO, position: 1, created_at: 1, updated_at: 1, current_version_id: V2 });
  put("pipeline_steps", step(S_TODO, PIPE, 0, { type: "user" }));
  put("pipeline_steps", step(S_BUILD, PIPE, 1, { agent_id: AGENT, entry_action: "implement" }));
  put("pipeline_steps", step(S_DONE, PIPE, 2, { type: "user", is_terminal: 1 }));
  put("step_routes", { id: id(0x9001), pipeline_id: PIPE, from_step_id: S_TODO, result_key: "go", label: "Go", target: S_BUILD, position: 1 });
  put("step_routes", { id: id(0x9002), pipeline_id: PIPE, from_step_id: S_BUILD, result_key: "done", label: "Done", target: S_DONE, position: 0, traversal_limit: 2 });
}

const CASES: Case[] = [
  {
    what: "a preference read, its fallback, written over and forgotten",
    arrange: (put) => {
      put("app_settings", { key: "a", value: '{"x":1.5,"y":[true,null]}', updated_at: 0 });
      put("app_settings", { key: "n", value: "null", updated_at: 0 });
    },
    calls: [
      { fn: "getSetting", args: ["a", null] },
      { fn: "getSetting", args: ["n", "fallback"] },
      { fn: "getSetting", args: ["missing", [1, 2]] },
      { fn: "setSetting", args: ["a", [1, "two"]] },
      { fn: "setSetting", args: ["b", "text"], now: NOW + 5 },
      { fn: "setSetting", args: ["c", null] },
      { fn: "getSetting", args: ["a", null] },
      { fn: "clearSetting", args: ["a"] },
      { fn: "clearSetting", args: ["never"] },
      { fn: "getSetting", args: ["a", "gone"] },
    ],
  },
  {
    what: "agents, archived ones included, in the table's order",
    arrange: (put) => {
      base(put);
      put("agents", { id: ARCHIVED_AGENT, name: "Old", role: "system", provider: "codex", instructions: "x", prompt_hash: "h", config: "{}", enabled: 1, archived_at: 9, project_id: P1, updated_at: 2 });
      put("agents", { id: id(0xe3), name: "Off", role: "system", provider: "claude", instructions: "x", config: "{}", enabled: 0, updated_at: 3 });
      put("agents", { id: id(0xe4), name: "Assistant", role: "system", provider: "claude", instructions: "x", config: '{"allowedTools":["mcp__eo_admin"]}', enabled: 1, updated_at: 4 });
    },
    calls: [
      { fn: "getAgent", args: [AGENT] },
      { fn: "getAgent", args: [ARCHIVED_AGENT] },
      { fn: "getAgent", args: [MISSING] },
      { fn: "listAgents" },
      { fn: "assistAgent" },
    ],
  },
  {
    what: "pipelines, their steps and routes, and which a project sees",
    arrange: (put) => {
      base(put);
      put("app_settings", { key: "pipelines.sharedUntilSplit", value: JSON.stringify([UNSPLIT]), updated_at: 0 });
      put("pipelines", {
        id: PIPE_B,
        project_id: P1,
        name: "Board B",
        icon: "star",
        position: 1,
        created_at: 1,
        updated_at: 1,
        webhook_unattended: 1,
        preview_item: '{"title":"Example","type":"developer:story","extra":1}',
        entry_rules: '[{"kind":"field","field":"customer"}]',
      });
      put("pipelines", { id: SHARED, name: "Discussions", position: 2, created_at: 1, updated_at: 1, preview_item: '{"title":""}', entry_rules: '{"not":"rules"}' });
      put("pipelines", { id: SUGGESTIONS, name: "Pipeline changes", position: 3, created_at: 1, updated_at: 1 });
      put("pipelines", { id: ARCHIVED_PIPE, project_id: P1, name: "Gone", position: 0, created_at: 1, updated_at: 1, archived_at: 9 });
      put("pipelines", { id: TRIAL, project_id: P1, name: "Trial", position: 0, created_at: 1, updated_at: 1, trial_at: 5 });
      put("pipelines", { id: OTHER, project_id: P2, name: "Ops board", position: 0, created_at: 1, updated_at: 1 });
      put("pipelines", { id: UNSPLIT, name: "Unsplit", position: 4, created_at: 1, updated_at: 1 });
      put("pipeline_steps", step(S_B, PIPE_B, 0, { workspace_mode: "sideways", inputs: '{"n":3,"bad":{"x":1}}', results: '[{"key":"done","label":"Done","requiresComment":false}]' }));
      put("pipeline_steps", step(S_ODD, PIPE_B, 1, { workspace_mode: "read", inputs: '{"at":"2026-01-01T09:00Z"}', results: '"nope"', brief: '[{"show":"output","step":"b"}]', watch_every_minutes: 5, watch_give_up_hours: 2, watch_never_gives_up: 1, timeout_ms: 1000, module_version: 3 }));
      put("pipeline_steps", step(S_OLD, PIPE_B, 2, { retired_version: 1, brief: "[]", watch_every_minutes: 5 }));
      put("pipeline_steps", step(S_CHAT, SHARED, 0, { off_board: 1, owner_person_id: PERSON, owner_group_id: "g" }));
      put("pipeline_steps", step(S_OTHER, OTHER, 0));
      put("pipeline_steps", step(S_NEW, UNSPLIT, 0));
      put("step_routes", { id: id(0x9003), pipeline_id: PIPE_B, from_step_id: S_B, result_key: "done", label: "Done", tone: "good", target: S_ODD, position: 0 });
      put("items", item(1, { project_id: P2, pipeline_id: PIPE, step_id: S_TODO }));
      put("jobs", { id: JOB(1), name: "Hook", trigger: '{"kind":"webhook","path":"orders-in","secret":"ssssssssssssssssssssssssssssssss"}', pipeline_id: PIPE, owner_id: PERSON, created_at: 1, updated_at: 1 });
      put("jobs", { id: JOB(2), name: "Gone hook", trigger: '{"kind":"webhook","path":"old","secret":"ssssssssssssssssssssssssssssssss"}', pipeline_id: PIPE_B, owner_id: PERSON, created_at: 1, updated_at: 1, deleted_at: 3 });
      put("jobs", { id: JOB(3), name: "By hand", trigger: '{"kind":"manual"}', pipeline_id: PIPE_B, owner_id: PERSON, created_at: 1, updated_at: 1 });
    },
    calls: [
      { fn: "getPipeline", args: [PIPE] },
      { fn: "getPipeline", args: [PIPE_B] },
      { fn: "getPipeline", args: [SHARED] },
      { fn: "getPipeline", args: [MISSING] },
      { fn: "getStep", args: [S_B] },
      { fn: "getStep", args: [S_ODD] },
      { fn: "getStep", args: [S_OLD] },
      { fn: "getStep", args: [S_CHAT] },
      { fn: "getStep", args: [MISSING] },
      { fn: "listPipelineSteps" },
      { fn: "listStepsForPipeline", args: [PIPE_B] },
      { fn: "listStepsForPipeline", args: [MISSING] },
      { fn: "listRoutesForPipeline", args: [PIPE] },
      { fn: "listRoutesForPipeline", args: [MISSING] },
      { fn: "listPipelines" },
      { fn: "listPipelines", args: [null] },
      { fn: "listPipelines", args: [P1] },
      { fn: "listPipelines", args: [P1, true] },
      { fn: "listPipelines", args: [P2] },
      { fn: "listPipelines", args: [MISSING] },
      { fn: "offBoardStepIds" },
      { fn: "pipelineHasWebhookEntry", args: [PIPE] },
      { fn: "pipelineHasWebhookEntry", args: [PIPE_B] },
      { fn: "pipelineHasWebhookEntry", args: [MISSING] },
    ],
  },
  {
    what: "versions: by id and number, the graph a version froze, and the step an item stands on as its own version defines it",
    arrange: (put) => {
      base(put);
      put("pipeline_versions", {
        id: V1,
        pipeline_id: PIPE,
        number: 1,
        steps: JSON.stringify([frozen(S_TODO, PIPE, 0, { type: "user" }), frozen(S_OLD, PIPE, 1, { isTerminal: true, offBoard: true })]),
        routes: JSON.stringify([{ id: id(0x9101), pipelineId: PIPE, fromStepId: S_TODO, resultKey: "go", label: "Go", tone: "info", target: S_OLD, position: 0, traversalLimit: null }]),
        entry_step_id: S_TODO,
        entry_rules: '[{"kind":"field","field":"customer"}]',
        created_at: 3,
        created_by: PERSON,
        release_notes: "First.",
      });
      put("pipeline_versions", { id: V2, pipeline_id: PIPE, number: 2, steps: "[]", routes: "[]", created_at: 4 });
      // A copy of its own (EO-331): diverged from v1, and one diverged from nothing it names.
      put("pipelines", { id: id(0x5d), project_id: P1, name: "Mine", position: 4, created_at: 1, updated_at: 1, diverged_from_version_id: V1, diverged_at: 7 });
      put("pipelines", { id: id(0x5e), project_id: P1, name: "Also mine", position: 5, created_at: 1, updated_at: 1, diverged_at: 8 });
      put("pipeline_versions", { id: V_BAD, pipeline_id: PIPE, number: 3, steps: '[{"id":1}]', routes: "[]", created_at: 5 });
      put("items", item(1, { pipeline_version_id: V1, step_id: S_OLD }));
      put("items", item(2, { pipeline_version_id: V1, step_id: S_BUILD }));
      put("items", item(3, { pipeline_version_id: V2, step_id: S_DONE }));
      put("items", item(4, { pipeline_version_id: null, step_id: S_DONE }));
      put("items", item(5, { pipeline_version_id: V_BAD, step_id: S_BUILD }));
      put("items", item(6, { pipeline_version_id: V1, step_id: null }));
    },
    calls: [
      { fn: "getPipelineVersion", args: [V1] },
      { fn: "getPipelineVersion", args: [MISSING] },
      { fn: "pipelineVersionByNumber", args: [PIPE, 1] },
      { fn: "pipelineVersionByNumber", args: [PIPE, 9] },
      { fn: "isDiverged", args: [PIPE] },
      { fn: "isDiverged", args: [id(0x5d)] },
      { fn: "isDiverged", args: [id(0x5e)] },
      { fn: "isDiverged", args: [MISSING] },
      { fn: "versionSnapshot", args: [V1] },
      { fn: "versionSnapshot", args: [V_BAD] },
      { fn: "versionSnapshot", args: [MISSING] },
      { fn: "boundGraphForItem", args: [{ pipelineId: PIPE, pipelineVersionId: V1 }] },
      { fn: "boundGraphForItem", args: [{ pipelineId: PIPE, pipelineVersionId: V2 }] },
      { fn: "boundGraphForItem", args: [{ pipelineId: PIPE, pipelineVersionId: V_BAD }] },
      { fn: "boundGraphForItem", args: [{ pipelineId: PIPE, pipelineVersionId: MISSING }] },
      { fn: "boundGraphForItem", args: [{ pipelineId: null, pipelineVersionId: V1 }] },
      { fn: "boundGraphForItem", args: [{ pipelineId: MISSING, pipelineVersionId: V1 }] },
      { fn: "graphForItem", args: [{ pipelineId: PIPE, pipelineVersionId: V1 }] },
      { fn: "graphForItem", args: [{ pipelineId: PIPE, pipelineVersionId: null }] },
      { fn: "graphForItem", args: [{ pipelineId: null, pipelineVersionId: null }] },
      { fn: "stepForItem", args: [{ pipelineId: PIPE, pipelineVersionId: V1, stepId: S_OLD }] },
      { fn: "stepForItem", args: [{ pipelineId: PIPE, pipelineVersionId: V1, stepId: S_BUILD }] },
      { fn: "stepForItem", args: [{ pipelineId: PIPE, pipelineVersionId: V2, stepId: S_DONE }] },
      { fn: "stepForItem", args: [{ pipelineId: PIPE, pipelineVersionId: V1, stepId: null }] },
      { fn: "stepForItem", args: [{ pipelineId: PIPE, pipelineVersionId: V1, stepId: MISSING }] },
      { fn: "stepsOfVersion", args: [PIPE, V1] },
      { fn: "stepsOfVersion", args: [PIPE, V2] },
      { fn: "versionHasStep", args: [{ pipelineId: PIPE, pipelineVersionId: V1 }, S_OLD] },
      { fn: "versionHasStep", args: [{ pipelineId: PIPE, pipelineVersionId: V1 }, S_BUILD] },
      { fn: "versionHasStep", args: [{ pipelineId: PIPE, pipelineVersionId: V2 }, MISSING] },
      {
        fn: "stepsByItemVersion",
        args: [
          [
            { id: ITEM(1), pipelineId: PIPE, pipelineVersionId: V1, stepId: S_OLD },
            { id: ITEM(2), pipelineId: PIPE, pipelineVersionId: V1, stepId: S_BUILD },
            { id: ITEM(3), pipelineId: PIPE, pipelineVersionId: V2, stepId: S_DONE },
            { id: ITEM(6), pipelineId: PIPE, pipelineVersionId: V1, stepId: null },
            { id: ITEM(1), pipelineId: PIPE, pipelineVersionId: V1, stepId: S_TODO },
          ],
        ],
      },
      {
        fn: "finishedItemIds",
        args: [
          [
            { id: ITEM(1), pipelineId: PIPE, pipelineVersionId: V1, stepId: S_OLD },
            { id: ITEM(2), pipelineId: PIPE, pipelineVersionId: V1, stepId: S_BUILD },
            { id: ITEM(3), pipelineId: PIPE, pipelineVersionId: V2, stepId: S_DONE },
            { id: ITEM(4), pipelineId: PIPE, pipelineVersionId: null, stepId: S_DONE },
            { id: ITEM(6), pipelineId: PIPE, pipelineVersionId: V1, stepId: null },
          ],
        ],
      },
      { fn: "finishedItemIds", args: [[]] },
      { fn: "isFinishedOnItsVersion", args: [{ id: ITEM(1), pipelineId: PIPE, pipelineVersionId: V1, stepId: S_OLD }] },
      { fn: "isFinishedOnItsVersion", args: [{ id: ITEM(5), pipelineId: PIPE, pipelineVersionId: V_BAD, stepId: S_BUILD }] },
      { fn: "isFinishedOnItsVersion", args: [{ id: ITEM(4), pipelineId: PIPE, pipelineVersionId: null, stepId: S_DONE }] },
    ],
  },
  {
    what: "projects and workspaces: the archived and adopting projects' items, what a workspace is called, the active project",
    arrange: (put) => {
      base(put);
      put("app_settings", { key: "ui.activeProjectId", value: JSON.stringify(P_ARCHIVED), updated_at: 0 });
      put("projects", { id: P_ARCHIVED, name: "Old", key_prefix: "OLD", created_at: 0, updated_at: 0, archived_at: 7 });
      put("projects", { id: P_ADOPTING, name: "Coming", key_prefix: "NEW", created_at: 3, updated_at: 3, adopting_at: 8, kept_local_at: 2 });
      put("items", item(1, { project_id: P_ARCHIVED }));
      put("items", item(2, { project_id: P_ADOPTING }));
      put("items", item(3));
      put("items", item(4, { project_id: null }));
    },
    calls: [
      { fn: "getProject", args: [P1] },
      { fn: "getProject", args: [P_ADOPTING] },
      { fn: "getProject", args: [MISSING] },
      { fn: "archivedProjectOf", args: [ITEM(1)] },
      { fn: "archivedProjectOf", args: [ITEM(3)] },
      { fn: "archivedProjectOf", args: [ITEM(4)] },
      { fn: "itemsOnArchivedProjects" },
      { fn: "itemsMidAdoption" },
      { fn: "getWorkspace", args: [WS_GIT] },
      { fn: "getWorkspace", args: [WS_FOLDER] },
      { fn: "getWorkspace", args: [WS_NONE] },
      { fn: "getWorkspace", args: [MISSING] },
      { fn: "projectWorkspaceList", args: [P1] },
      { fn: "projectWorkspaceList", args: [MISSING] },
      { fn: "workspaceLabel", args: [{ id: WS_GIT, kind: "git-worktree", config: { name: "shop", repoPath: "/r" } }] },
      { fn: "workspaceLabel", args: [{ id: WS_FOLDER, kind: "folder", config: { path: "/notes" } }] },
      { fn: "workspaceLabel", args: [{ id: WS_NONE, kind: "none", config: {} }] },
      { fn: "activeProjectId" },
      { fn: "chatPipelineProjectId", args: [P2] },
      { fn: "chatPipelineProjectId", args: [null] },
    ],
  },
  {
    what: "no project at all: none active and none for a chat",
    arrange: () => {},
    calls: [
      { fn: "activeProjectId" },
      { fn: "chatPipelineProjectId", args: [null] },
      { fn: "itemsOnArchivedProjects" },
      { fn: "listAgents" },
      { fn: "assistAgent" },
    ],
  },
  {
    what: "items by key, a container's children, every item, the held ones, and their dependencies",
    arrange: (put) => {
      base(put);
      put("items", item(1, { workspace_id: WS_GIT }));
      put("items", item(2, { parent_id: ITEM(1), archived_at: 5, step_id: S_BUILD }));
      put("items", item(3, { parent_id: ITEM(1), held_at: 6 }));
      put("items", item(4, { held_at: 7, archived_at: 8 }));
      put("items", item(5, { type_id: MISSING }));
      put("item_extensions", { item_id: ITEM(1), extension: "jira", data: '{"key":"J-1"}', updated_at: 1 });
      put("item_deps", { item_id: ITEM(2), depends_on_id: ITEM(1), wait: "reached", wait_step_id: S_BUILD });
      put("item_deps", { item_id: ITEM(3), depends_on_id: ITEM(1), wait: "sideways", wait_step_id: S_BUILD });
      put("item_deps", { item_id: ITEM(3), depends_on_id: ITEM(2), wait: "none" });
    },
    calls: [
      { fn: "getItemByKey", args: ["SHOP-1"] },
      { fn: "getItemByKey", args: ["SHOP-5"] },
      { fn: "getItemByKey", args: ["NOPE-1"] },
      { fn: "listChildItemsIncludingArchived", args: [ITEM(1)] },
      { fn: "listChildItemsIncludingArchived", args: [ITEM(3)] },
      { fn: "listItemsOnStepIncludingArchived", args: [S_BUILD] },
      { fn: "listItemsIncludingArchived" },
      { fn: "listItemsIncludingArchived", args: [WS_GIT] },
      { fn: "listItemsIncludingArchived", args: [null] },
      { fn: "listHeldItemIds" },
      { fn: "listAllDependencies" },
      { fn: "listDependents", args: [ITEM(1)] },
      { fn: "listDependencies", args: [ITEM(3)] },
      { fn: "listDependencies", args: [MISSING] },
    ],
  },
  {
    what: "an item's moves: in order, who made the last, the arrivals a traversal limit counts, and the gates reached",
    arrange: (put) => {
      base(put);
      put("items", item(1, { step_id: S_BUILD }));
      put("items", item(2, { step_id: S_DONE }));
      put("items", item(3, { step_id: S_TODO, archived_at: 9 }));
      put("items", item(4, { step_id: S_TODO }));
      put("transitions", { id: TRANSITION(2), item_id: ITEM(1), from_step_id: S_TODO, to_step_id: S_BUILD, actor: "engine", ts: 50, result_key: "go", device_id: "dev-a" });
      put("transitions", { id: TRANSITION(1), item_id: ITEM(1), from_step_id: S_BUILD, to_step_id: S_TODO, actor: "human", ts: 50, reason: "back", run_id: RUN(1) });
      put("transitions", { id: TRANSITION(3), item_id: ITEM(1), from_step_id: S_TODO, to_step_id: S_BUILD, actor: "engine", ts: 60, result_key: "go", from_pipeline_version_id: V1 });
      put("transitions", { id: TRANSITION(4), item_id: ITEM(2), from_step_id: S_BUILD, to_step_id: S_DONE, actor: "engine", ts: 70 });
      put("transitions", { id: TRANSITION(0), item_id: ITEM(2), from_step_id: S_TODO, to_step_id: S_DONE, actor: "human", ts: 70, device_id: "dev-b" });
      put("transitions", { id: TRANSITION(5), item_id: ITEM(3), from_step_id: S_BUILD, to_step_id: S_TODO, actor: "engine", ts: 80, result_key: "x" });
      put("transitions", { id: TRANSITION(6), item_id: ITEM(4), from_step_id: S_BUILD, to_step_id: S_DONE, actor: "engine", ts: 90, result_key: "x" });
      put("comments", { id: COMMENT(1), item_id: ITEM(1), author_type: "human", body: "Hi", created_at: 55 });
      put("comments", { id: COMMENT(2), item_id: ITEM(1), author_type: "agent", body: "Hey", created_at: 65 });
    },
    calls: [
      { fn: "listTransitionsForItem", args: [ITEM(1)] },
      { fn: "listTransitionsForItem", args: [MISSING] },
      { fn: "lastMover", args: [ITEM(1)] },
      { fn: "lastMover", args: [ITEM(2)] },
      { fn: "lastMover", args: [MISSING] },
      { fn: "hasTransition", args: [TRANSITION(4)] },
      { fn: "hasTransition", args: [MISSING] },
      { fn: "latestResultArrivals" },
      { fn: "lastHumanCommentAt", args: [ITEM(1)] },
      { fn: "lastHumanCommentAt", args: [ITEM(2)] },
      { fn: "listRouteTraversals", args: [ITEM(1), S_TODO, "go", null] },
      { fn: "listRouteTraversals", args: [ITEM(1), S_TODO, "go", 50] },
      { fn: "listRouteTraversals", args: [ITEM(1), S_TODO, "nope", null] },
      { fn: "stepEntryTransitionIds", args: [[ITEM(1), ITEM(2), ITEM(4), MISSING]] },
      { fn: "stepEntryTransitionIds", args: [[]] },
      { fn: "stepEntryTimes", args: [[ITEM(1), ITEM(2), ITEM(4)]] },
      { fn: "stepEntryTimes", args: [[]] },
      {
        fn: "gateArrivals",
        args: [
          [
            { itemId: ITEM(9), dependsOnId: ITEM(1), wait: "reached", waitStepId: S_BUILD },
            { itemId: ITEM(9), dependsOnId: ITEM(1), wait: "reached", waitStepId: S_TODO },
            { itemId: ITEM(8), dependsOnId: ITEM(1), wait: "reached", waitStepId: S_BUILD },
            { itemId: ITEM(9), dependsOnId: ITEM(2), wait: "reached", waitStepId: S_DONE },
            { itemId: ITEM(9), dependsOnId: ITEM(4), wait: "reached", waitStepId: S_TODO },
            { itemId: ITEM(9), dependsOnId: ITEM(3), wait: "finished", waitStepId: null },
            { itemId: ITEM(9), dependsOnId: ITEM(3), wait: "reached", waitStepId: null },
            { itemId: ITEM(9), dependsOnId: MISSING, wait: "reached", waitStepId: S_DONE },
          ],
        ],
      },
      { fn: "gateArrivals", args: [[{ itemId: ITEM(9), dependsOnId: ITEM(1), wait: "finished", waitStepId: null }]] },
    ],
  },
  {
    what: "runs: an item's, the failed ones, the dispatches, the parked items, the resumable directories and the record's backlog",
    arrange: (put) => {
      base(put);
      put("projects", { id: P_ADOPTING, name: "Managed", key_prefix: "MAN", created_at: 3, updated_at: 3, managed_at: 4 });
      put("items", item(1));
      put("items", item(2, { project_id: null }));
      put("items", item(3, { project_id: P_ADOPTING }));
      put("runs", { id: RUN(1), item_id: ITEM(1), agent_id: AGENT, action: "implement", step_id: S_BUILD, status: "failed", started_at: 10, ended_at: 30, thread_id: "t1", cwd: "/w/1", dispatched_in: '["repo:x"]', dispatch_basis: "stamped", cost_cents: 2.5, updated_at: 30 });
      put("runs", { id: RUN(2), item_id: ITEM(1), agent_id: AGENT, action: "implement", step_id: S_BUILD, status: "awaiting_input", started_at: 40, thread_id: "t2", cwd: "", dispatch_basis: "legacy", updated_at: 40, synced_status: "awaiting_input", synced_seq: 0 });
      put("runs", { id: RUN(3), item_id: ITEM(1), agent_id: AGENT, action: "interpret", step_id: S_BUILD, status: "succeeded", started_at: 50, ended_at: 55, updated_at: 55 });
      put("runs", { id: RUN(4), item_id: ITEM(2), agent_id: null, action: "builtin", step_id: S_TODO, status: "running", started_at: 60, cwd: "/w/4", dispatched_in: '{"not":"places"}', updated_at: 60 });
      put("runs", { id: RUN(5), item_id: ITEM(2), agent_id: AGENT, action: "implement", step_id: S_BUILD, status: "failed", started_at: 61, ended_at: 70, updated_at: 70, synced_status: "failed", synced_seq: 3 });
      put("runs", { id: RUN(6), item_id: ITEM(3), agent_id: AGENT, action: "implement", step_id: S_BUILD, status: "queued", dry_run: 0, updated_at: 80 });
      put("runs", { id: RUN(7), item_id: ITEM(3), agent_id: AGENT, action: "implement", step_id: S_BUILD, status: "awaiting_input", started_at: 81, updated_at: 81, dispatch_basis: "legacy" });
      put("runs", { id: RUN(8), item_id: ITEM(3), agent_id: AGENT, action: "implement", step_id: null, status: "running", started_at: 82, dry_run: 1, updated_at: 82 });
      put("run_events", { run_id: RUN(5), seq: 0, ts: 100, type: "stdout", payload: '{"text":"a"}' });
      put("run_events", { run_id: RUN(5), seq: 1, ts: 100, type: "stdout", payload: '{"text":"b"}', arrival: 90, device_id: "dev-a" });
      put("run_events", { run_id: RUN(5), seq: 2, ts: 101, type: "stdout", payload: '{"text":"c"}' });
      put("run_events", { run_id: RUN(5), seq: 3, ts: 101, type: "stdout", payload: "[1,2]" });
      put("run_events", { run_id: RUN(1), seq: 0, ts: 101, type: "result", payload: '{"ok":true}' });
      put("run_events", { run_id: RUN(6), seq: 0, ts: 102, type: "stdout", payload: '"x"' });
    },
    calls: [
      { fn: "listRunsForItem", args: [ITEM(1)] },
      { fn: "listRunsForItem", args: [ITEM(1), 2] },
      { fn: "listRunsForItem", args: [MISSING] },
      { fn: "latestRunForItem", args: [ITEM(1)] },
      { fn: "latestRunForItem", args: [ITEM(3)] },
      { fn: "latestRunForItem", args: [MISSING] },
      { fn: "listRunsFailedSince", args: [30] },
      { fn: "listRunsFailedSince", args: [31] },
      { fn: "listDispatches", args: [[ITEM(1), ITEM(2), ITEM(3)]] },
      { fn: "listDispatches", args: [[]] },
      { fn: "dispatchOf", args: [RUN(1)] },
      { fn: "dispatchOf", args: [MISSING] },
      { fn: "listLegacyDispatches" },
      { fn: "setInferredDispatch", args: [RUN(2), ["repo:y", "folder:z"]] },
      { fn: "setInferredDispatch", args: [RUN(7), null] },
      { fn: "setInferredDispatch", args: [MISSING, []] },
      { fn: "listLegacyDispatches" },
      { fn: "listAwaitingInputItemIds" },
      { fn: "resumableRunCwds" },
      { fn: "runsNeedingSync" },
      { fn: "runsNeedingSync", args: [1] },
      { fn: "listRunEventsSince", args: [{ ts: 0, runId: "", seq: 0 }, 50] },
      { fn: "listRunEventsSince", args: [{ ts: 100, runId: RUN(5), seq: 0 }, 2] },
      { fn: "listRunEventsSince", args: [{ ts: 0, runId: "", seq: 0 }, 50, P_ADOPTING] },
    ],
  },
  {
    what: "a thread read whole, and a comment deleted with its replies, files, mentions and Jira pushes",
    arrange: (put) => {
      base(put);
      put("items", item(1, { workspace_id: WS_GIT }));
      put("items", item(2));
      put("item_extensions", { item_id: ITEM(1), extension: "jira", data: '{"key":"SHOP-1","id":"1","sync":true,"pullPending":false}', updated_at: 1 });
      put("comments", { id: COMMENT(1), item_id: ITEM(1), author_type: "human", author_id: PERSON, body: "Question @Builder", created_at: 31 });
      put("comments", { id: COMMENT(2), item_id: ITEM(1), author_type: "agent", author_id: AGENT, parent_id: COMMENT(1), body: "Answer", created_at: 32, options: '[{"label":"Yes"}]' });
      put("comments", { id: COMMENT(3), item_id: ITEM(1), author_type: "human", parent_id: COMMENT(2), body: "Deeper", created_at: 32 });
      put("comments", { id: COMMENT(4), item_id: ITEM(1), author_type: "agent", body: "Elsewhere @Builder", created_at: 30, pinned: 1 });
      put("comments", { id: COMMENT(5), item_id: ITEM(2), author_type: "human", body: "Other", created_at: 33 });
      put("comment_mentions", { comment_id: COMMENT(4), target_type: "agent", target_id: AGENT, status: "addressed", addressed_by: COMMENT(2), settled_at: 5 });
      put("comment_mentions", { comment_id: COMMENT(1), target_type: "agent", target_id: AGENT, status: "open" });
      put("attachments", { id: FILE(1), item_id: ITEM(1), comment_id: COMMENT(2), storage_path: "/f/1", name: "a.png", mime_type: "image/png", size: 3, managed: 1, created_at: 32 });
      put("attachments", { id: FILE(2), item_id: ITEM(1), comment_id: COMMENT(3), storage_path: "/f/2", name: "b.txt", mime_type: "text/plain", size: 4, managed: 0, created_at: 33 });
      put("attachments", { id: FILE(3), item_id: ITEM(1), comment_id: null, storage_path: "/f/3", name: "c.txt", mime_type: "text/plain", size: 5, managed: 1, created_at: 1, jira_sync_error: "boom" });
      put("attachments", { id: FILE(4), item_id: ITEM(1), comment_id: COMMENT(4), storage_path: "/f/4", name: "d.txt", mime_type: "text/plain", size: 6, managed: 1, created_at: 2 });
      put("jira_attachment_links", { attachment_id: FILE(2), jira_attachment_id: "9002" });
      put("outbox", { id: id(0x8801), item_id: ITEM(1), workspace_id: WS_GIT, channel: "jira", kind: "comment", payload: JSON.stringify({ commentId: COMMENT(2) }), next_attempt_at: 0, created_at: 0 });
      put("outbox", { id: id(0x8802), item_id: ITEM(1), workspace_id: WS_GIT, channel: "jira", kind: "attachment_upload", payload: JSON.stringify({ attachmentId: FILE(1) }), next_attempt_at: 0, created_at: 0 });
      put("outbox", { id: id(0x8803), item_id: ITEM(1), workspace_id: WS_GIT, channel: "jira", kind: "comment", payload: JSON.stringify({ commentId: COMMENT(4) }), next_attempt_at: 0, created_at: 0 });
    },
    calls: [
      { fn: "listCommentsForItem", args: [ITEM(1)] },
      { fn: "listCommentsForItem", args: [ITEM(1), {}] },
      { fn: "getAttachment", args: [FILE(2)] },
      { fn: "getAttachment", args: [MISSING] },
      { fn: "listItemAttachments", args: [ITEM(1)] },
      { fn: "listAttachmentsForItem", args: [ITEM(1)] },
      { fn: "deleteComment", args: [COMMENT(2)] },
      { fn: "listCommentsForItem", args: [ITEM(1)] },
      { fn: "deleteComment", args: [MISSING] },
      { fn: "deleteComment", args: [COMMENT(5)] },
    ],
  },
  {
    what: "watches on items' steps, the stay a watch belongs to, and who owns an item's project",
    arrange: (put) => {
      base(put);
      put("items", item(1, { step_id: S_BUILD }));
      put("items", item(2, { step_id: S_TODO, project_id: P2 }));
      put("items", item(3, { step_id: null, project_id: null }));
      put("transitions", { id: TRANSITION(1), item_id: ITEM(1), from_step_id: S_TODO, to_step_id: S_BUILD, actor: "engine", ts: 50 });
      put("transitions", { id: TRANSITION(2), item_id: ITEM(1), from_step_id: S_BUILD, to_step_id: S_TODO, actor: "engine", ts: 51 });
      put("transitions", { id: TRANSITION(3), item_id: ITEM(1), from_step_id: S_TODO, to_step_id: S_BUILD, actor: "engine", ts: 52 });
      put("item_watches", { id: WATCH(1), item_id: ITEM(1), step_id: S_BUILD, initiation_id: TRANSITION(3), started_at: 52, next_check_at: 60, checks: 2, consecutive_failures: 1, last_error: "late", posted_news_ids: '["a",1,"b"]', updated_at: 55, last_checked_at: 54 });
      put("item_watches", { id: WATCH(2), item_id: ITEM(1), step_id: S_TODO, started_at: 40, next_check_at: 45, posted_news_ids: '{"no":1}' });
      put("item_watches", { id: WATCH(3), item_id: ITEM(2), step_id: S_TODO, started_at: 41, next_check_at: 46 });
    },
    calls: [
      { fn: "getItemWatch", args: [ITEM(1), S_BUILD] },
      { fn: "getItemWatch", args: [ITEM(1), MISSING] },
      { fn: "listItemWatches" },
      { fn: "listItemWatchesOnCurrentSteps", args: [[ITEM(1), ITEM(2)]] },
      { fn: "listItemWatchesOnCurrentSteps", args: [[]] },
      { fn: "watchStayOf", args: [{ id: ITEM(1), stepId: S_BUILD }] },
      { fn: "watchStayOf", args: [{ id: ITEM(2), stepId: S_TODO }] },
      { fn: "watchStayOf", args: [{ id: ITEM(3), stepId: null }] },
      { fn: "ownerOfItem", args: [ITEM(1)] },
      { fn: "ownerOfItem", args: [ITEM(2)] },
      { fn: "ownerOfItem", args: [ITEM(3)] },
      { fn: "ownerOfItem", args: [MISSING] },
    ],
  },
  {
    what: "a trial: its own columns, its plan and step sources, and the items of loops still running",
    arrange: (put) => {
      base(put);
      put("items", item(1, { step_id: S_TODO }));
      put("items", item(2, { step_id: S_TODO, archived_at: 3 }));
      put("pipelines", {
        id: TRIAL,
        project_id: P1,
        name: "Trial",
        position: 0,
        created_at: 1,
        updated_at: 1,
        trial_at: 5,
        trial_conversation_id: ITEM(1),
        trial_target_pipeline_id: PIPE,
        trial_plan: JSON.stringify({ steps: [{ stepId: S_TRIAL, mode: "mocked", mocks: [{ itemId: ITEM(3), resultKey: "done", output: "ok", extra: 1 }] }, { stepId: S_TRIAL, mode: "real" }], expected: [{ itemId: ITEM(3), stepId: S_TRIAL }] }),
        trial_step_sources: JSON.stringify({ [S_TRIAL]: S_BUILD }),
      });
      put("pipelines", { id: id(0x59), project_id: P1, name: "Bad trial", position: 0, created_at: 1, updated_at: 1, trial_at: 6, trial_conversation_id: ITEM(2), trial_plan: '{"steps":[{"stepId":"","mode":"real"}]}', trial_step_sources: '{"a":1}' });
      put("pipelines", { id: OTHER, project_id: P1, name: "Plain trial", position: 0, created_at: 1, updated_at: 1, trial_at: 7 });
      put("pipeline_steps", step(S_TRIAL, TRIAL, 0));
      put("items", item(3, { pipeline_id: TRIAL, step_id: S_TRIAL, trial_at: 5 }));
      put("items", item(4, { pipeline_id: id(0x59), step_id: S_TRIAL, trial_at: 6 }));
      put("items", item(5, { pipeline_id: TRIAL, step_id: S_TRIAL, trial_at: 5, archived_at: 9 }));
    },
    calls: [
      { fn: "getTrialPipeline", args: [TRIAL] },
      { fn: "getTrialPipeline", args: [OTHER] },
      { fn: "getTrialPipeline", args: [PIPE] },
      { fn: "getTrialPipeline", args: [MISSING] },
      { fn: "readTrialPlan", args: [TRIAL] },
      { fn: "readTrialPlan", args: [id(0x59)] },
      { fn: "readTrialPlan", args: [OTHER] },
      { fn: "readTrialPlan", args: [PIPE] },
      { fn: "readTrialStepSources", args: [TRIAL] },
      { fn: "readTrialStepSources", args: [id(0x59)] },
      { fn: "readTrialStepSources", args: [PIPE] },
      { fn: "trialItemsInRunningLoops" },
    ],
  },
  {
    what: "the test-fix loop's rounds, outcomes and stops, and what a trial has spent",
    arrange: (put) => {
      base(put);
      put("pipelines", { id: TRIAL, project_id: P1, name: "Trial", position: 0, created_at: 1, updated_at: 1, trial_at: 5 });
      put("items", item(1, { pipeline_id: TRIAL, step_id: null, trial_at: 5 }));
      put("trial_rounds", { id: ROUND(1), trial_pipeline_id: TRIAL, number: 1, started_at: 10, started_by: "human" });
      put("trial_outcomes", { id: OUTCOME(1), trial_pipeline_id: TRIAL, round_id: ROUND(1), item_id: ITEM(1), event: "terminal", step_id: S_DONE, result: "approve", failed: 0, run_id: RUN(1), created_at: 20 });
      put("trial_stops", { id: STOP(1), trial_pipeline_id: TRIAL, guard: "rounds", comment_id: COMMENT(1), created_at: 30, choice: "Keep going", answered_at: 35, answered_after_round: 1 });
      put("runs", { id: RUN(1), item_id: ITEM(1), action: "implement", status: "succeeded", started_at: 100, cost_cents: 12.5 });
      put("runs", { id: RUN(2), item_id: ITEM(1), action: "implement", status: "succeeded", started_at: 50, cost_cents: 100 });
      put("side_calls", { id: id(0x8901), purpose: "memory_select", backend: "claude", started_at: 120, duration_ms: 1, outcome: "ok", item_id: ITEM(1), cost_microcents: 2_600_000 });
    },
    calls: [
      { fn: "listTrialRounds", args: [TRIAL] },
      { fn: "newestTrialRound", args: [MISSING] },
      { fn: "recordTrialRound", args: [{ trialPipelineId: TRIAL, startedBy: "assistant" }] },
      { fn: "recordTrialRound", args: [{ trialPipelineId: TRIAL, startedBy: "human", at: 77 }] },
      { fn: "newestTrialRound", args: [TRIAL] },
      { fn: "listTrialRounds", args: [TRIAL] },
      { fn: "recordTrialOutcome", args: [{ trialPipelineId: TRIAL, roundId: null, itemId: ITEM(1), event: "parked", stepId: S_BUILD, result: "parked", failed: true, runId: null, commentId: COMMENT(2) }] },
      { fn: "recordTrialOutcome", args: [{ trialPipelineId: TRIAL, roundId: ROUND(1), itemId: ITEM(1), event: "terminal", stepId: S_DONE, result: "approve", failed: false, runId: RUN(2), commentId: null, createdAt: 15 }] },
      { fn: "listTrialOutcomes", args: [TRIAL] },
      { fn: "trialOutcomeForRun", args: [ITEM(1), RUN(2)] },
      { fn: "trialOutcomeForRun", args: [ITEM(1), MISSING] },
      { fn: "openTrialStop", args: [TRIAL] },
      { fn: "trialKeptGoing", args: [TRIAL] },
      { fn: "trialKeptGoing", args: [MISSING] },
      { fn: "recordTrialStop", args: [{ trialPipelineId: TRIAL, guard: "budget", commentId: COMMENT(3) }] },
      { fn: "recordTrialStop", args: [{ trialPipelineId: TRIAL, guard: "repeated_failure", commentId: COMMENT(4), at: 31 }] },
      { fn: "openTrialStop", args: [TRIAL] },
      { fn: "trialStopByComment", args: [COMMENT(4)] },
      { fn: "trialStopByComment", args: [MISSING] },
      { fn: "listTrialStops", args: [TRIAL] },
      { fn: "answerTrialStops", args: [TRIAL, "Stop"] },
      { fn: "answerTrialStops", args: [TRIAL, "Keep going", 99] },
      { fn: "openTrialStop", args: [TRIAL] },
      { fn: "listTrialStops", args: [TRIAL] },
      { fn: "trialKeptGoing", args: [TRIAL] },
      { fn: "trialSpendCentsSince", args: [TRIAL, 0] },
      { fn: "trialSpendCentsSince", args: [TRIAL, 60] },
      { fn: "trialSpendCentsSince", args: [TRIAL, 1000] },
      { fn: "trialSpendCentsSince", args: [MISSING, 0] },
    ],
  },
  {
    what: "a module, the one a copy was forked from, its tests and versions, and whether live work runs it",
    arrange: (put) => {
      base(put);
      const manifest = '{"name":"Check","inputs":{},"results":[]}';
      put("modules", { id: MODULE(1), slug: "check", name: "Check", description: "Checks", code: "export default 1", manifest, source: "user", approved_at: 5, created_at: 1, updated_at: 2 });
      put("modules", { id: MODULE(2), slug: "check-copy", name: "Check copy", description: "Copy", code: "export default 2", manifest, source: "architect", created_at: 3, updated_at: 3, forked_from_module_id: MODULE(1), archived_at: 9 });
      put("modules", { id: MODULE(3), slug: "unused", name: "Unused", description: "Nobody", code: "x", manifest, created_at: 4, updated_at: 4 });
      put("module_tests", { id: id(0x7101), module_id: MODULE(1), description: "green", source: "t1", created_at: 2, updated_at: 2 });
      put("module_tests", { id: id(0x7102), module_id: MODULE(1), description: "red", source: "t2", created_at: 1, updated_at: 3 });
      put("module_versions", { id: id(0x7201), module_id: MODULE(1), number: 1, name: "Check", description: "Checks", code: "v1", manifest, tests: '[{"description":"a","source":"s"}]', created_at: 1 });
      put("module_versions", { id: id(0x7202), module_id: MODULE(1), number: 2, name: "Check", description: "Checks", code: "v2", manifest, tests: "[]", created_at: 2, approved_at: 5 });
      put("pipeline_steps", step(S_ODD, PIPE, 3, { type: "module", entry_action: MODULE(2), module_version: 2 }));
      put("pipelines", { id: TRIAL, project_id: P1, name: "Trial", position: 0, created_at: 1, updated_at: 1, trial_at: 5 });
      put("pipeline_steps", step(S_TRIAL, TRIAL, 0, { type: "module", entry_action: MODULE(3) }));
      put("pipeline_versions", { id: V1, pipeline_id: PIPE, number: 1, steps: JSON.stringify([frozen(S_OLD, PIPE, 0, { type: "module", entryAction: MODULE(1) })]), routes: "[]", created_at: 3 });
    },
    calls: [
      { fn: "getModule", args: [MODULE(1)] },
      { fn: "getModule", args: [MISSING] },
      { fn: "listModuleTests", args: [MODULE(1)] },
      { fn: "moduleForkedFrom", args: [MODULE(2)] },
      { fn: "moduleForkedFrom", args: [MODULE(1)] },
      { fn: "moduleForkedFrom", args: [MISSING] },
      { fn: "listModuleVersions", args: [MODULE(1)] },
      { fn: "listModuleVersions", args: [MISSING] },
      { fn: "moduleInLiveUse", args: [MODULE(1)] },
      { fn: "moduleInLiveUse", args: [MODULE(2)] },
      { fn: "moduleInLiveUse", args: [MODULE(3)] },
    ],
  },
  {
    what: "the module catalog's writes (W8 C5): saved new, refused, saved over an approval and a trial grant; cases added, replaced, weighed and deleted",
    arrange: (put) => {
      base(put);
      const needs = { bin: [], env: [], network: false, item: false, comment: false, attach: false, create: false };
      const manifest = { name: "Check", description: "Checks", inputs: {}, needs, results: ["done"] };
      put("modules", { id: MODULE(1), slug: "check", name: "Check", description: "Checks", code: "export default 1", manifest, source: "user", approved_at: 5, created_at: 1, updated_at: 2 });
      put("modules", { id: MODULE(2), slug: "gone", name: "Gone", description: "Archived", code: "export default 2", manifest, source: "user", created_at: 1, updated_at: 2, archived_at: 3 });
      put("modules", { id: MODULE(3), slug: "kept", name: "Kept", description: "Approved", code: "export default 3", manifest, source: "user", approved_at: 6, created_at: 1, updated_at: 2 });
      put("module_tests", { id: id(0x7101), module_id: MODULE(1), description: "green", source: "t1", created_at: 2, updated_at: 2 });
      put("module_tests", { id: id(0x7103), module_id: MODULE(3), description: "kept", source: "t3", created_at: 2, updated_at: 2 });
      put("module_versions", { id: id(0x7201), module_id: MODULE(1), number: 1, name: "Check", description: "Checks", code: "export default 1", manifest, tests: "[]", created_at: 1, approved_at: 5 });
      put("module_trial_grants", { id: id(0x7301), module_id: MODULE(1), trial_pipeline_id: PIPE, granted_by: PERSON, granted_at: 4, needs: { ...needs, comment: true } });
    },
    calls: [
      { fn: "saveModule", args: [{ slug: "fresh", name: "Fresh", description: "New", code: "export default 4", manifest: { name: "Fresh", inputs: {}, results: [] }, originalScript: null, source: "architect" }] },
      { fn: "saveModule", args: [{ slug: "check", name: "Clash", description: "Taken", code: "x", manifest: { name: "Clash", inputs: {}, results: [] }, originalScript: null }] },
      { fn: "saveModule", args: [{ id: MISSING, slug: "nowhere", name: "Nowhere", description: "None", code: "x", manifest: { name: "Nowhere", inputs: {}, results: [] }, originalScript: null }] },
      {
        fn: "saveModule",
        args: [{ id: MODULE(1), slug: "check", name: "Check", description: "Checks", code: "export default 11", manifest: { name: "Check", description: "Checks", inputs: {}, needs: { bin: [], env: [], network: true, item: false, comment: false, attach: false, create: false }, results: ["done"] }, originalScript: null, source: "user" }, NOW + 1],
      },
      { fn: "addModuleTests", args: [MODULE(1), [{ description: "green", source: "t1" }, { description: "blue", source: "b" }]] },
      { fn: "addModuleTests", args: [MODULE(1), [{ description: "green", source: "t1" }], { skipExisting: false, now: NOW + 2 }] },
      { fn: "addModuleTests", args: [MODULE(2), [{ description: "gone", source: "g" }]] },
      { fn: "moduleTestsWouldChange", args: [MODULE(1), [{ description: "blue", source: "b" }]] },
      { fn: "moduleTestsWouldChange", args: [MODULE(1), [{ description: "blue", source: "b2" }]] },
      { fn: "putModuleTests", args: [MODULE(1), [{ description: "blue", source: "b2" }, { description: "red", source: "r" }], NOW + 3] },
      { fn: "putModuleTests", args: [MODULE(2), [{ description: "gone", source: "g" }]] },
      { fn: "deleteModuleTest", args: [id(0x7103), NOW + 4] },
      { fn: "deleteModuleTest", args: [MISSING] },
    ],
  },
  {
    what: "a frozen module-change proposal read back for the conversation and run that may use it, and the card drawn from it (S6)",
    arrange: (put) => {
      base(put);
      const manifest = { name: "Check", inputs: {}, results: [] };
      const module = { code: "export default 1", manifest };
      put("modules", { id: MODULE(1), slug: "check", name: "Check", description: "Checks", code: module.code, manifest, source: "user", approved_at: 5, created_at: 1, updated_at: 2 });
      put("modules", { id: MODULE(2), slug: "gone", name: "Gone", description: "Archived", code: module.code, manifest, source: "user", created_at: 1, updated_at: 2, archived_at: 3 });
      put("module_tests", { id: id(0x7101), module_id: MODULE(1), description: "green", source: "t1", created_at: 2, updated_at: 2 });
      put("items", item(1, { step_id: "scenario" }));
      put("items", item(2, { step_id: "assist" }));
      put("runs", { id: RUN(1), item_id: ITEM(1), agent_id: AGENT, action: "scenario", step_id: "scenario", status: "succeeded", synced_seq: -1, updated_at: 1 });
      put("runs", { id: RUN(2), item_id: ITEM(2), agent_id: AGENT, action: "assist", step_id: "assist", status: "succeeded", synced_seq: -1, updated_at: 1 });
      const now = changeBaseOf(module as never);
      const proposal = (n: number, fields: Record<string, unknown>) =>
        put("module_change_proposals", {
          id: id(0x7500 + n),
          item_id: ITEM(1),
          run_id: RUN(1),
          module_id: MODULE(1),
          room: "scenario",
          summary: "Answer two.",
          code: "export default 2",
          manifest: null,
          tests: [],
          remove_tests: [],
          base: now,
          created_at: 10 + n,
          ...fields,
        });
      proposal(1, {});
      proposal(2, { base: { code: "stale", manifest: "stale" } });
      proposal(3, { item_id: ITEM(2), run_id: RUN(2), room: "assist", tests: [{ description: "two", source: "t2" }] });
      proposal(4, { summary: "" });
      proposal(5, { module_id: MODULE(2) });
      proposal(6, { room: "elsewhere" });
    },
    calls: [
      { fn: "resolveModuleChangeProposal", args: [id(0x7501), { itemId: ITEM(1) }] },
      { fn: "resolveModuleChangeProposal", args: [id(0x7501), { itemId: ITEM(1), runId: RUN(1), moduleId: MODULE(1) }] },
      { fn: "resolveModuleChangeProposal", args: [id(0x7501), { itemId: ITEM(2) }] },
      { fn: "resolveModuleChangeProposal", args: [id(0x7501), { itemId: ITEM(1), runId: RUN(2) }] },
      { fn: "resolveModuleChangeProposal", args: [id(0x7501), { itemId: ITEM(1), moduleId: MODULE(2) }] },
      { fn: "resolveModuleChangeProposal", args: [MISSING, { itemId: ITEM(1) }] },
      { fn: "resolveModuleChangeProposal", args: [id(0x7504), { itemId: ITEM(1) }] },
      { fn: "resolveModuleChangeProposal", args: [id(0x7506), { itemId: ITEM(1) }] },
      { fn: "drawReferencedModuleChange", args: [id(0x7501), { itemId: ITEM(1), runId: RUN(1), room: "scenario", moduleId: MODULE(1) }] },
      { fn: "drawReferencedModuleChange", args: [id(0x7501), { itemId: ITEM(1), runId: RUN(1), room: "assist" }] },
      { fn: "drawReferencedModuleChange", args: [id(0x7502), { itemId: ITEM(1), runId: RUN(1), room: "scenario" }] },
      { fn: "drawReferencedModuleChange", args: [id(0x7503), { itemId: ITEM(2), runId: RUN(2), room: "assist" }] },
      { fn: "drawReferencedModuleChange", args: [id(0x7505), { itemId: ITEM(1), runId: RUN(1), room: "scenario" }] },
      { fn: "drawReferencedModuleChange", args: [MISSING, { itemId: ITEM(1), runId: RUN(1), room: "scenario" }] },
      { fn: "drawReferencedModuleChange", args: [id(0x7501), { itemId: ITEM(1), runId: RUN(2), room: "scenario" }] },
    ],
  },
  {
    what: "the record's messages on a replica: written over, waiting for their project, forgotten",
    arrange: (put) => {
      base(put);
      put("jobs", { id: JOB(1), name: "Nightly", trigger: '{"kind":"manual"}', owner_id: PERSON, created_at: 1, updated_at: 1 });
      put("messages", { id: MESSAGE(1), recipient_id: PERSON, source: "job", body: "Old", created_at: 1, from_record: 1 });
      put("messages", { id: MESSAGE(2), recipient_id: PERSON, source: "job", body: "Kept", created_at: 2, from_record: 1 });
      put("messages", { id: MESSAGE(3), recipient_id: PERSON, source: "job", body: "Handled", created_at: 3, handled_at: 4, handled_how: "answered", from_record: 1 });
      put("messages", { id: MESSAGE(4), recipient_id: PERSON, source: "job", body: "Mine", created_at: 4, from_record: 0 });
      put("messages", { id: MESSAGE(5), recipient_id: OWNER, source: "job", body: "Theirs", created_at: 5, from_record: 1 });
    },
    calls: [
      { fn: "listOpenMessageIds", args: [PERSON] },
      { fn: "isRecordCopy", args: [MESSAGE(1)] },
      { fn: "isRecordCopy", args: [MESSAGE(4)] },
      { fn: "isRecordCopy", args: [MISSING] },
      {
        fn: "upsertReplicaMessage",
        args: [{ id: MESSAGE(1), recipientId: PERSON, projectId: P1, jobId: JOB(1), source: "job", body: "New", options: [{ label: "Yes" }], createdAt: 6, handledAt: 7, handledHow: "dismissed", answer: null, handledBy: null }],
      },
      {
        fn: "upsertReplicaMessage",
        args: [{ id: MESSAGE(6), recipientId: PERSON, projectId: null, jobId: MISSING, source: "assist", body: "Fresh", options: null, createdAt: 8, handledAt: 9, handledHow: "answered", answer: "Yes", handledBy: { kind: "assistant" } }],
      },
      {
        fn: "upsertReplicaMessage",
        args: [{ id: MESSAGE(7), recipientId: PERSON, projectId: MISSING, jobId: null, source: "job", body: "Later", options: null, createdAt: 10, handledAt: null, handledHow: null, answer: null, handledBy: null }],
      },
      {
        fn: "upsertReplicaMessage",
        args: [{ id: MESSAGE(8), recipientId: PERSON, projectId: P2, jobId: null, source: "job", body: "Open", options: null, createdAt: 11, handledAt: null, handledHow: null, answer: null, handledBy: null }],
      },
      { fn: "forgetMessagesGoneFromTheRecord", args: [PERSON, [MESSAGE(2)]] },
      { fn: "forgetMessagesGoneFromTheRecord", args: [OWNER, [MESSAGE(5)]] },
      { fn: "forgetHandledRecordMessages", args: [PERSON] },
      { fn: "forgetMessage", args: [MESSAGE(4)] },
      { fn: "forgetMessage", args: [MESSAGE(4)] },
      { fn: "listOpenMessageIds", args: [PERSON] },
    ],
  },
  {
    what: "memory entries: read by scope, written, noted over, edited, retired and restored, and when each was last given",
    arrange: (put) => {
      base(put);
      put("item_types", { id: CONTAINER_TYPE, project_id: P1, pack_slug: "developer", slug: "epic", label: "Epic", plural: "Epics", container: 1, created_at: 1 });
      put("items", item(1));
      put("items", item(9, { type_id: CONTAINER_TYPE }));
      put("items", item(10, { type_id: CONTAINER_TYPE, project_id: null }));
      put("runs", { id: RUN(1), item_id: ITEM(1), agent_id: AGENT, action: "implement", status: "succeeded", synced_seq: -1, updated_at: 1 });
      put("runs", { id: RUN(2), item_id: ITEM(1), agent_id: AGENT, action: "implement", status: "succeeded", synced_seq: -1, updated_at: 2 });
      const memory = (n: number, fields: Record<string, unknown>) =>
        put("memories", { id: MEMORY(n), scope_kind: "project", scope_id: P1, body: `Entry ${n}.`, source_kind: "run", source_run_id: RUN(1), source_item_id: ITEM(1), created_at: 30 + n, updated_at: 30 + n, project_id: P1, ...fields });
      memory(1, {});
      memory(2, { source_kind: "person", source_person_id: PERSON, source_run_id: null, source_item_id: null });
      memory(3, { scope_kind: "workspace", scope_id: WS_GIT, retired_at: 50, retired_reason: "retired" });
      memory(4, { scope_kind: "container", scope_id: ITEM(9), extracted: 1, contradicts_repository_file: 1 });
      memory(5, { scope_kind: "workspace", scope_id: WS_ELSEWHERE, project_id: P2 });
      memory(6, { scope_kind: "workspace", scope_id: WS_GIT, created_at: 36, consolidation_id: "c1" });
      memory(7, { scope_kind: "container", scope_id: ITEM(10), project_id: P2 });
      put("run_events", { run_id: RUN(1), seq: 1, ts: 40, type: "memory_delivered", payload: { type: "memory_delivered", entryIds: [MEMORY(1), MEMORY(2)] } });
      put("run_events", { run_id: RUN(2), seq: 1, ts: 45, type: "memory_delivered", payload: { type: "memory_delivered", entryIds: [MEMORY(1)] } });
    },
    calls: [
      { fn: "getMemory", args: [MEMORY(4)] },
      { fn: "getMemory", args: [MISSING] },
      { fn: "listMemories", args: [{ kind: "project", id: P1 }] },
      { fn: "listMemories", args: [{ kind: "workspace", id: WS_GIT }, { includeRetired: true }] },
      { fn: "activeMemoriesIn", args: [[]] },
      { fn: "activeMemoriesIn", args: [[{ kind: "project", id: P1 }, { kind: "workspace", id: WS_GIT }, { kind: "container", id: ITEM(9) }, { kind: "workspace", id: WS_ELSEWHERE }]] },
      { fn: "countActiveMemories", args: [{ kind: "workspace", id: WS_GIT }] },
      { fn: "containerScopeProjectId", args: [ITEM(9)] },
      { fn: "containerScopeProjectId", args: [ITEM(10)] },
      { fn: "containerScopeProjectId", args: [ITEM(1)] },
      { fn: "containerScopeProjectId", args: [MISSING] },
      { fn: "memoryScopeProjectId", args: [{ kind: "project", id: P2 }] },
      { fn: "memoryScopeProjectId", args: [{ kind: "workspace", id: WS_GIT }] },
      { fn: "memoryScopeProjectId", args: [{ kind: "workspace", id: WS_ELSEWHERE }] },
      { fn: "memoryScopeProjectId", args: [{ kind: "workspace", id: MISSING }] },
      { fn: "memoryScopeProjectId", args: [{ kind: "container", id: ITEM(9) }] },
      { fn: "memoryEntryProjectId", args: [MEMORY(1)] },
      { fn: "memoryEntryProjectId", args: [MEMORY(5)] },
      { fn: "memoryEntryProjectId", args: [MEMORY(6)] },
      { fn: "memoryEntryProjectId", args: [MEMORY(7)] },
      { fn: "memoryEntryProjectId", args: [MISSING] },
      { fn: "addMemory", args: [{ scope: { kind: "project", id: P1 }, body: "   ", source: { type: "person", personId: null } }] },
      { fn: "addMemory", args: [{ scope: { kind: "project", id: MISSING }, body: "x", source: { type: "person", personId: null } }] },
      { fn: "addMemory", args: [{ scope: { kind: "project", id: P1 }, body: "x", source: { type: "person", personId: null }, id: MEMORY(1) }] },
      { fn: "addMemory", args: [{ scope: { kind: "workspace", id: MISSING }, body: " Elsewhere. ", source: { type: "run", runId: RUN(1), itemId: ITEM(1), extracted: true }, projectId: P2, id: MEMORY(20), createdAt: NOW + 99, contradictsRepositoryFile: true, consolidationId: "c2" }] },
      { fn: "addMemory", args: [{ scope: { kind: "container", id: ITEM(9) }, body: "Minted.", source: { type: "person", personId: PERSON }, now: NOW - 5, createdAt: NOW - 10 }] },
      { fn: "supersedeProblem", args: [[MEMORY(1)], [{ kind: "project", id: P1 }]] },
      { fn: "supersedeProblem", args: [[MISSING], [{ kind: "project", id: P1 }]] },
      { fn: "supersedeProblem", args: [[MEMORY(3)], [{ kind: "workspace", id: WS_GIT }]] },
      { fn: "supersedeProblem", args: [[MEMORY(2)], [{ kind: "project", id: P1 }]] },
      { fn: "supersedeProblem", args: [[MEMORY(1)], [{ kind: "workspace", id: WS_GIT }]] },
      { fn: "noteMemory", args: [{ scope: { kind: "project", id: P1 }, body: "Corrected.", source: { type: "run", runId: RUN(2), itemId: ITEM(1) }, replaces: [MEMORY(2)], scopes: [{ kind: "project", id: P1 }], id: MEMORY(21) }] },
      { fn: "noteMemory", args: [{ scope: { kind: "project", id: P1 }, body: "Corrected.", source: { type: "run", runId: RUN(2), itemId: ITEM(1) }, replaces: [MEMORY(1)], scopes: [{ kind: "project", id: P1 }], id: MEMORY(22) }] },
      { fn: "noteMemory", args: [{ scope: { kind: "workspace", id: WS_GIT }, body: "Plain.", source: { type: "run", runId: RUN(2), itemId: ITEM(1) }, replaces: [], scopes: [], id: MEMORY(23), now: NOW + 1 }] },
      { fn: "editMemory", args: [MEMORY(6), "  Edited.  ", { type: "person", personId: PERSON }, NOW + 2] },
      { fn: "editMemory", args: [MEMORY(3), "x", { type: "person", personId: null }] },
      { fn: "editMemory", args: [MISSING, "x", { type: "person", personId: null }] },
      { fn: "editMemory", args: [MEMORY(4), " ", { type: "person", personId: null }] },
      { fn: "retireMemory", args: [MEMORY(4), { reason: "consolidated", consolidationId: "c3", now: NOW + 3 }] },
      { fn: "retireMemory", args: [MEMORY(5), {}] },
      { fn: "retireMemory", args: [MEMORY(5)] },
      { fn: "retireMemory", args: [MISSING] },
      { fn: "restoreMemory", args: [MEMORY(3), NOW + 4] },
      { fn: "restoreMemory", args: [MEMORY(3)] },
      { fn: "restoreMemory", args: [MISSING] },
      { fn: "lastDeliveredAt", args: [[MEMORY(1), MEMORY(2), MEMORY(3)], RUN(2)] },
      { fn: "lastDeliveredAt", args: [[], RUN(2)] },
    ],
  },
];

/** Each function as the replay names it, the database put in. */
function functions(db: Db): Record<string, (...args: never[]) => unknown> {
  return {
    getSetting: (key: string, fallback: unknown) => getSetting(db, key, fallback),
    setSetting: (key: string, value: unknown) => setSetting(db, key, value),
    clearSetting: (key: string) => clearSetting(db, key),
    getAgent: (agentId: string) => getAgent(db, agentId as never),
    listAgents: () => listAgents(db),
    assistAgent: () => assistAgent(db),
    getPipeline: (pipelineId: string) => getPipeline(db, pipelineId),
    getStep: (stepId: string) => getStep(db, stepId),
    listPipelineSteps: () => listPipelineSteps(db),
    listStepsForPipeline: (pipelineId: string) => listStepsForPipeline(db, pipelineId),
    listRoutesForPipeline: (pipelineId: string) => listRoutesForPipeline(db, pipelineId),
    listPipelines: (...args: [(string | null)?, boolean?]) => (args.length === 0 ? listPipelines(db) : listPipelines(db, args[0] as never, args[1])),
    offBoardStepIds: () => offBoardStepIds(db),
    pipelineHasWebhookEntry: (pipelineId: string) => pipelineHasWebhookEntry(db, pipelineId),
    getPipelineVersion: (versionId: string) => getPipelineVersion(db, versionId),
    pipelineVersionByNumber: (pipelineId: string, number: number) => pipelineVersionByNumber(db, pipelineId, number),
    isDiverged: (pipelineId: string) => isDiverged(db, pipelineId),
    versionSnapshot: (versionId: string) => versionSnapshot(db, versionId),
    boundGraphForItem: (bound: never) => boundGraphForItem(db, bound),
    graphForItem: (bound: never) => graphForItem(db, bound),
    stepForItem: (bound: never) => stepForItem(db, bound),
    stepsOfVersion: (pipelineId: string, versionId: string) => stepsOfVersion(db, pipelineId, versionId),
    versionHasStep: (bound: never, stepId: string) => versionHasStep(db, bound, stepId),
    stepsByItemVersion: (rows: never) => stepsByItemVersion(db, rows),
    finishedItemIds: (rows: never) => finishedItemIds(db, rows),
    isFinishedOnItsVersion: (bound: never) => isFinishedOnItsVersion(db, bound),
    getProject: (projectId: string) => getProject(db, projectId as never),
    archivedProjectOf: (itemId: string) => archivedProjectOf(db, itemId as never),
    itemsOnArchivedProjects: () => itemsOnArchivedProjects(db),
    itemsMidAdoption: () => itemsMidAdoption(db),
    getWorkspace: (workspaceId: string) => getWorkspace(db, workspaceId as never),
    workspaceLabel: (workspace: never) => workspaceLabel(workspace),
    projectWorkspaceList: (projectId: string) => projectWorkspaceList(db, projectId as never),
    activeProjectId: () => activeProjectId(db),
    chatPipelineProjectId: (projectId: string | null) => chatPipelineProjectId(db, projectId as never),
    getItemByKey: (key: string) => getItemByKey(db, key),
    listChildItemsIncludingArchived: (parentId: string) => listChildItemsIncludingArchived(db, parentId),
    listItemsOnStepIncludingArchived: (stepId: string) => listItemsOnStepIncludingArchived(db, stepId),
    listItemsIncludingArchived: (...args: [(string | null)?]) => (args.length === 0 ? listItemsIncludingArchived(db) : listItemsIncludingArchived(db, args[0] as never)),
    listHeldItemIds: () => listHeldItemIds(db),
    listAllDependencies: () => listAllDependencies(db),
    listDependents: (itemId: string) => listDependents(db, itemId as never),
    listDependencies: (itemId: string) => listDependencies(db, itemId as never),
    listTransitionsForItem: (itemId: string) => listTransitionsForItem(db, itemId as never),
    lastMover: (itemId: string) => lastMover(db, itemId as never),
    hasTransition: (transitionId: string) => hasTransition(db, transitionId),
    latestResultArrivals: () => latestResultArrivals(db),
    lastHumanCommentAt: (itemId: string) => lastHumanCommentAt(db, itemId as never),
    listRouteTraversals: (itemId: string, fromStepId: string, resultKey: string, after: number | null) => listRouteTraversals(db, itemId as never, fromStepId, resultKey, after),
    stepEntryTransitionIds: (itemIds: string[]) => stepEntryTransitionIds(db, itemIds),
    stepEntryTimes: (itemIds: string[]) => stepEntryTimes(db, itemIds),
    gateArrivals: (edges: never) => gateArrivals(db, edges),
    listRunsForItem: (...args: [string, number?]) => (args.length === 1 ? listRunsForItem(db, args[0] as never) : listRunsForItem(db, args[0] as never, args[1])),
    latestRunForItem: (itemId: string) => latestRunForItem(db, itemId as never),
    listRunsFailedSince: (since: number) => listRunsFailedSince(db, since),
    listDispatches: (itemIds: string[]) => listDispatches(db, itemIds),
    dispatchOf: (runId: string) => dispatchOf(db, runId as never),
    listLegacyDispatches: () => listLegacyDispatches(db),
    setInferredDispatch: (runId: string, places: string[] | null) => setInferredDispatch(db, runId as never, places),
    listAwaitingInputItemIds: () => listAwaitingInputItemIds(db),
    resumableRunCwds: () => resumableRunCwds(db),
    runsNeedingSync: (...args: [number?]) => (args.length === 0 ? runsNeedingSync(db) : runsNeedingSync(db, args[0])),
    listRunEventsSince: (...args: [never, number, string?]) => (args.length === 2 ? listRunEventsSince(db, args[0], args[1]) : listRunEventsSince(db, args[0], args[1], args[2])),
    listCommentsForItem: (...args: [string, never?]) => (args.length === 1 ? listCommentsForItem(db, args[0] as never) : listCommentsForItem(db, args[0] as never, args[1])),
    deleteComment: (commentId: string) => deleteComment(db, commentId as never),
    getAttachment: (attachmentId: string) => getAttachment(db, attachmentId as never),
    listItemAttachments: (itemId: string) => listItemAttachments(db, itemId as never),
    listAttachmentsForItem: (itemId: string) => listAttachmentsForItem(db, itemId as never),
    getItemWatch: (itemId: string, stepId: string) => getItemWatch(db, itemId as never, stepId),
    listItemWatches: () => listItemWatches(db),
    listItemWatchesOnCurrentSteps: (itemIds: string[]) => listItemWatchesOnCurrentSteps(db, itemIds),
    watchStayOf: (watched: never) => watchStayOf(db, watched),
    ownerOfItem: (itemId: string) => ownerOfItem(db, itemId as never),
    getTrialPipeline: (pipelineId: string) => getTrialPipeline(db, pipelineId),
    readTrialPlan: (pipelineId: string) => readTrialPlan(db, pipelineId),
    readTrialStepSources: (pipelineId: string) => readTrialStepSources(db, pipelineId),
    trialItemsInRunningLoops: () => trialItemsInRunningLoops(db),
    recordTrialRound: (input: never) => recordTrialRound(db, input),
    listTrialRounds: (pipelineId: string) => listTrialRounds(db, pipelineId),
    newestTrialRound: (pipelineId: string) => newestTrialRound(db, pipelineId),
    recordTrialOutcome: (input: never) => recordTrialOutcome(db, input),
    listTrialOutcomes: (pipelineId: string) => listTrialOutcomes(db, pipelineId),
    trialOutcomeForRun: (itemId: string, runId: string) => trialOutcomeForRun(db, itemId, runId),
    recordTrialStop: (input: never) => recordTrialStop(db, input),
    trialStopByComment: (commentId: string) => trialStopByComment(db, commentId),
    listTrialStops: (pipelineId: string) => listTrialStops(db, pipelineId),
    openTrialStop: (pipelineId: string) => openTrialStop(db, pipelineId),
    answerTrialStops: (...args: [string, never, number?]) => (args.length === 2 ? answerTrialStops(db, args[0], args[1]) : answerTrialStops(db, args[0], args[1], args[2])),
    trialKeptGoing: (pipelineId: string) => trialKeptGoing(db, pipelineId),
    trialSpendCentsSince: (pipelineId: string, since: number) => trialSpendCentsSince(db, pipelineId, since),
    getModule: (moduleId: string) => getModule(db, moduleId),
    listModuleTests: (moduleId: string) => listModuleTests(db, moduleId),
    moduleForkedFrom: (moduleId: string) => moduleForkedFrom(db, moduleId),
    listModuleVersions: (moduleId: string) => listModuleVersions(db, moduleId),
    moduleInLiveUse: (moduleId: string) => moduleInLiveUse(db, moduleId),
    saveModule: (...args: [never, number?]) => (args.length === 1 ? saveModule(db, args[0]) : saveModule(db, args[0], args[1])),
    addModuleTests: (...args: [string, never, never?]) => (args.length === 2 ? addModuleTests(db, args[0], args[1]) : addModuleTests(db, args[0], args[1], args[2])),
    putModuleTests: (...args: [string, never, number?]) => (args.length === 2 ? putModuleTests(db, args[0], args[1]) : putModuleTests(db, args[0], args[1], args[2])),
    moduleTestsWouldChange: (moduleId: string, cases: never) => moduleTestsWouldChange(db, moduleId, cases),
    deleteModuleTest: (...args: [string, number?]) => (args.length === 1 ? deleteModuleTest(db, args[0]) : deleteModuleTest(db, args[0], args[1])),
    resolveModuleChangeProposal: (proposalId: string, expected: never) => resolveModuleChangeProposal(db, proposalId, expected),
    drawReferencedModuleChange: (proposalId: string, expected: never) => drawReferencedModuleChange(db, proposalId, expected),
    upsertReplicaMessage: (message: never) => upsertReplicaMessage(db, message),
    listOpenMessageIds: (recipientId: string) => listOpenMessageIds(db, recipientId),
    isRecordCopy: (messageId: string) => isRecordCopy(db, messageId),
    forgetMessagesGoneFromTheRecord: (recipientId: string, stillOpen: string[]) => forgetMessagesGoneFromTheRecord(db, recipientId, new Set(stillOpen)),
    forgetHandledRecordMessages: (recipientId: string) => forgetHandledRecordMessages(db, recipientId),
    forgetMessage: (messageId: string) => forgetMessage(db, messageId),
    getMemory: (entryId: string) => getMemory(db, entryId),
    listMemories: (...args: [never, never?]) => (args.length === 1 ? listMemories(db, args[0]) : listMemories(db, args[0], args[1])),
    activeMemoriesIn: (scopes: never) => activeMemoriesIn(db, scopes),
    countActiveMemories: (scope: never) => countActiveMemories(db, scope),
    containerScopeProjectId: (containerId: string) => containerScopeProjectId(db, containerId),
    memoryScopeProjectId: (scope: never) => memoryScopeProjectId(db, scope),
    memoryEntryProjectId: (entryId: string) => memoryEntryProjectId(db, entryId),
    addMemory: (input: never) => addMemory(db, input),
    supersedeProblem: (ids: string[], scopes: never) => supersedeProblem(db, ids, scopes),
    noteMemory: (input: never) => noteMemory(db, input),
    editMemory: (...args: [string, string, never, number?]) => (args.length === 3 ? editMemory(db, args[0], args[1], args[2]) : editMemory(db, args[0], args[1], args[2], args[3])),
    retireMemory: (...args: [string, never?]) => (args.length === 1 ? retireMemory(db, args[0]) : retireMemory(db, args[0], args[1])),
    restoreMemory: (...args: [string, number?]) => (args.length === 1 ? restoreMemory(db, args[0]) : restoreMemory(db, args[0], args[1])),
    lastDeliveredAt: (entryIds: string[], runId: string) => lastDeliveredAt(db, entryIds, runId as never),
  };
}

let handle: DbHandle;

beforeAll(() => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  handle = openMigratedTestDb();
});

afterAll(() => {
  handle.close();
});

/** Every row of each table, raw, in rowid order. */
function snapshot(db: Db): Record<string, unknown[]> {
  return Object.fromEntries(TABLES.map((table) => [table, db.all(sql.raw(`SELECT * FROM "${table}" ORDER BY rowid`))]));
}

function record(db: Db, recordedCase: Case): unknown {
  db.run(sql`PRAGMA foreign_keys = OFF`);
  for (const table of [...TABLES].reverse()) db.run(sql.raw(`DELETE FROM "${table}"`));
  recordedCase.arrange((table, row) => {
    const columns = Object.keys(row);
    const values = Object.values(row).map((value) =>
      typeof value === "boolean" ? (value ? 1 : 0) : typeof value === "object" && value !== null ? JSON.stringify(value) : (value as string | number | null),
    );
    db.run(
      sql`INSERT INTO ${sql.identifier(table)} (${sql.join(
        columns.map((column) => sql.identifier(column)),
        sql`, `,
      )}) VALUES (${sql.join(
        values.map((value) => sql`${value}`),
        sql`, `,
      )})`,
    );
  });
  db.run(sql`PRAGMA foreign_keys = ON`);
  const tables = snapshot(db);

  const fired: unknown[] = [];
  const stop = onCommentsRemoved(db, (itemId) => fired.push({ bus: "commentsRemoved", itemId }));
  const table = functions(db);
  const calls: Recorded[] = [];
  vi.useFakeTimers({ toFake: ["Date"], now: NOW });
  try {
    for (const call of recordedCase.calls) {
      const now = call.now ?? NOW;
      vi.setSystemTime(now);
      const args = call.args ?? [];
      const fn = table[call.fn];
      if (fn === undefined) throw new Error(`no function ${call.fn}`);
      fired.length = 0;
      const recorded: Recorded = { fn: call.fn, args, now, fired: [] };
      try {
        const returned = (fn as (...rest: unknown[]) => unknown)(...(structuredClone(args) as unknown[]));
        if (returned === undefined) recorded.undefined = true;
        else recorded.returned = json(returned);
      } catch (error) {
        recorded.threw = error instanceof Error ? error.message : String(error);
      }
      recorded.fired = [...fired];
      calls.push(recorded);
    }
  } finally {
    vi.useRealTimers();
    stop();
  }
  const steady = steadied(JSON.parse(JSON.stringify(calls)) as Recorded[], tables, snapshot(db));
  return { what: recordedCase.what, tables, calls: steady.calls, after: steady.after };
}

it("records what each repo function W7d S3 ports does, as core::repo must", () => {
  const cases = CASES.map((recordedCase) => record(handle.db, recordedCase));
  const names = Object.keys(functions(handle.db));
  const called = new Set(CASES.flatMap((recordedCase) => recordedCase.calls.map((call) => call.fn)));
  expect([...called].sort()).toEqual([...names].sort());
  holdTo("ported-repo.json", { functions: names, tables: TABLES, cases });
});
