import { sql } from "drizzle-orm";
import { afterAll, beforeAll, expect, it, vi } from "vitest";
import { LOCAL_PERSON_ID, type Uuid } from "@eo/core";
import type { Db, DbHandle } from "../db/client.js";
import { markReplica } from "../db/recordRole.js";
import { setReplicaAssignee, upsertReplicaItem } from "../db/repos/replicaRepo.js";
import { upsertReplicaProject, movedToTheRecord, onTheRecord } from "../db/repos/projectsRepo.js";
import { upsertReplicaItemType } from "../db/repos/itemTypesRepo.js";
import { upsertReplicaPipeline } from "../db/repos/projectMoveRepo.js";
import { recordStampOf } from "../db/repos/agentsRepo.js";
import { mirrorItemWatch } from "../db/repos/itemWatchesRepo.js";
import { attachmentWasRemoved, forgetAttachmentRemoval, insertAttachments, noteAttachmentRemoved, removeItemAttachment } from "../db/repos/attachmentsRepo.js";
import { forgetCommands, hasQueuedWatch, itemOfCommand, pendingCommands, recordSendFailure, unreadableCommandIds } from "../db/repos/recordCommandsRepo.js";
import { forgetPendingMessagesOf, pending, pendingWithKeyPrefix, remember, rememberLatest, settled, triedAgain } from "../db/repos/recordPendingRepo.js";
import { backfillDone, backfillsOutstanding, rememberBackfill, wantBackfill } from "../db/repos/recordBackfillsRepo.js";
import { hasOwnRunEventsAfter, listRunEventsFrom } from "../db/repos/runEventsRepo.js";
import { heldByTheRecord, retireObsoleteHold } from "../gallery/templateUpdates.js";
import { signedInPersonId } from "../identity/viewer.js";
import { memoryWaitingFor } from "../record/memoryReplica.js";
import { writeArrivedMemory } from "../db/repos/memoriesRepo.js";
import { listConsolidations } from "../db/repos/memoryConsolidationsRepo.js";
import { openMessageOf } from "../messages/messages.js";
import { isDecision } from "../record/stepAuthority.js";
import { noticeMissingStepAgents, noticeOfferedAgentMissing, settleMissingStepAgents } from "../record/stepAgentsHere.js";
import { markOffline, markOnline } from "../record/syncStatus.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import { holdTo } from "../testing/portedRecorder.js";
import { json, steadied } from "../testing/unportedRecorder.js";

/**
 * W7d S12b (rust/W7D.md): the device record's writers and readers — the queue, what waits, the
 * history owed, the replica's writers, the link's state and the missing step agents — ported in
 * rust/eo-core/src/core/record and answered there by `answers::RecordAnswers` when the remote record
 * and the drain ask them by name. Recorded function by function, edge cases included, for what
 * the organisation scenarios do not reach: each case arranges rows with fixed ids and times,
 * calls one function after another with the clock stopped, and records each call's arguments and
 * what it returned or threw; then every row of every table. `tests/ported/device_record.rs`
 * replays it through `RecordAnswers`, with this database's record elsewhere (`linked`).
 */

const NOW = 1_790_000_000_000;
const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;

const PERSON = id(0xa1);
const OWNER = id(0xa2);
const MOVED = id(0x91);
const KEPT = id(0x92);
const TYPE = id(0x71);
const GLOBAL_TYPE = id(0x72);
const PIPE = id(0x51);
const S_TODO = id(0x61);
const S_BUILD = id(0x62);
const S_DONE = id(0x63);
const AGENT = id(0xe1);
const ABSENT_AGENT = id(0xe9);
const ITEM = (n: number): string => id(0x1000 + n);
const RUN = (n: number): string => id(0x4000 + n);
const FILE = (n: number): string => id(0x5000 + n);
const COMMAND = (n: number): string => id(0x8000 + n);
const VERSION = (n: number): string => id(0x5a + n);
const MISSING = id(0xfff);
const DEVICE = id(0xd1);

/** Every table a ported function reads or writes. */
const TABLES = [
  "app_settings",
  "people",
  "projects",
  "item_types",
  "agents",
  "pipelines",
  "pipeline_steps",
  "step_routes",
  "pipeline_versions",
  "pipeline_update_conflicts",
  "published_sections",
  "items",
  "item_deps",
  "item_origins",
  "attachments",
  "attachment_removals",
  "jira_attachment_links",
  "runs",
  "run_events",
  "item_watches",
  "devices",
  "messages",
  "memories",
  "memory_consolidations",
  "record_commands",
  "record_pending",
  "record_backfills",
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
}

const step = (stepId: string, position: number, fields: Record<string, unknown> = {}): Record<string, unknown> => ({
  id: stepId,
  pipeline_id: PIPE,
  position,
  name: `Step ${stepId.slice(-2)}`,
  type: "agent",
  ...fields,
});

const item = (n: number, fields: Record<string, unknown> = {}): Record<string, unknown> => ({
  id: ITEM(n),
  key: `SC-${n}`,
  type_id: TYPE,
  title: `Item ${n}`,
  body: "Body",
  project_id: MOVED,
  pipeline_id: PIPE,
  step_id: S_TODO,
  created_at: 20 + n,
  updated_at: 20 + n,
  ...fields,
});

/** A record item as the pull carries one. */
const recordItem = (n: number, fields: Record<string, unknown> = {}): Record<string, unknown> => ({
  id: ITEM(n),
  key: `SC-${n}`,
  typeId: TYPE,
  typeSlug: "story",
  parentId: null,
  projectId: MOVED,
  workspaceId: null,
  title: `Item ${n} from the record`,
  body: "Record body",
  pipelineId: PIPE,
  stepId: S_TODO,
  priority: 2,
  archivedAt: null,
  heldAt: null,
  previewAt: null,
  trialAt: null,
  assigneeId: null,
  assigneeName: null,
  pipelineVersionId: null,
  createdAt: 100,
  updatedAt: 200,
  ...fields,
});

/** A moved project and a kept one, the moved one's type and pipeline, and its agent. */
function base(put: Put): void {
  put("people", { id: PERSON, name: "Ada", created_at: 1 });
  put("projects", { id: MOVED, name: "Scenarios", key_prefix: "SC", created_at: 1, updated_at: 1, managed_at: 5 });
  put("projects", { id: KEPT, name: "Mine", key_prefix: "MINE", created_at: 2, updated_at: 2 });
  put("item_types", { id: TYPE, project_id: MOVED, pack_slug: "developer", slug: "story", label: "Story", plural: "Stories", created_at: 1 });
  put("item_types", { id: GLOBAL_TYPE, project_id: null, pack_slug: "developer", slug: "bug", label: "Bug", plural: "Bugs", created_at: 1 });
  put("agents", { id: AGENT, name: "Builder", role: "implementer", provider: "claude", model: "m", instructions: "Build.", config: "{}", updated_at: 1, record_stamp: 4 });
  put("pipelines", { id: PIPE, project_id: MOVED, name: "Delivery", entry_step_id: S_TODO, position: 1, created_at: 1, updated_at: 1 });
  put("pipeline_steps", step(S_TODO, 0, { type: "user" }));
  put("pipeline_steps", step(S_BUILD, 1, { agent_id: AGENT, entry_action: "implement" }));
  put("pipeline_steps", step(S_DONE, 2, { type: "user", is_terminal: 1 }));
}

const command = (n: number, payload: Record<string, unknown>, fields: Record<string, unknown> = {}): Record<string, unknown> => ({
  id: COMMAND(n),
  kind: payload["kind"] ?? "transition",
  item_id: ITEM(1),
  payload: JSON.stringify(payload),
  created_at: 10 + n,
  attempts: 0,
  ...fields,
});

const transitionCommand = (n: number): Record<string, unknown> => ({
  kind: "transition",
  id: COMMAND(n),
  transitionId: id(0x6000 + n),
  itemId: ITEM(1),
  fromStepId: S_TODO,
  toStepId: S_BUILD,
  toPipelineId: PIPE,
  actor: "human",
  runId: null,
  reason: null,
  resultKey: null,
});

const CASES: Case[] = [
  {
    what: "the queue read oldest first, a row this version cannot read told apart, a failure counted and a batch forgotten",
    arrange: (put) => {
      base(put);
      put("items", item(1));
      put("record_commands", command(1, transitionCommand(1)));
      put("record_commands", command(2, { kind: "teleport", id: COMMAND(2), itemId: ITEM(1) }));
      put(
        "record_commands",
        command(
          3,
          { kind: "watch", id: COMMAND(3), itemId: ITEM(1), stepId: S_BUILD, initiationId: null, startedAt: 1, lastCheckedAt: null, nextCheckAt: 2, checks: 0, consecutiveFailures: 0, lastError: null, postedNewsIds: [], updatedAt: 0 },
          { kind: "watch" },
        ),
      );
      put("record_commands", command(4, transitionCommand(4), { attempts: 2, last_error: "down" }));
    },
    calls: [
      { fn: "unreadableCommandIds" },
      { fn: "unreadableCommandIds", args: [1] },
      { fn: "pendingCommands" },
      { fn: "pendingCommands", args: [2] },
      { fn: "itemOfCommand", args: [COMMAND(4)] },
      { fn: "itemOfCommand", args: [MISSING] },
      { fn: "hasQueuedWatch", args: [ITEM(1), S_BUILD] },
      { fn: "hasQueuedWatch", args: [ITEM(1), S_TODO] },
      { fn: "recordSendFailure", args: [[COMMAND(1), COMMAND(4)], "EO could not reach it"] },
      { fn: "recordSendFailure", args: [[], "nothing"] },
      { fn: "forgetCommands", args: [[COMMAND(2), MISSING]] },
      { fn: "forgetCommands", args: [[]] },
      { fn: "pendingCommands" },
    ],
  },
  {
    what: "what waits for something, kept once or kept newest, retried least-tried first, and settled",
    arrange: (put) => {
      put("record_pending", { id: "item:a", kind: "item", payload: '{"id":"a"}', waiting_for: "type t", created_at: 1, attempts: 3 });
      put("record_pending", { id: "message:m1", kind: "message", payload: '{"id":"m1","recipientId":"ada"}', waiting_for: "project p", created_at: 1, attempts: 0 });
      put("record_pending", { id: "message:m2", kind: "message", payload: '{"id":"m2","recipientId":"bo"}', waiting_for: "project p", created_at: 1, attempts: 0 });
      put("record_pending", { id: "runAgent:x:r1", kind: "runAgent", payload: '{"runId":"r1","agentId":"x"}', waiting_for: "agent x", created_at: 1, attempts: 0 });
      put("record_pending", { id: "runAgent:xy:r2", kind: "runAgent", payload: '{"runId":"r2","agentId":"xy"}', waiting_for: "agent xy", created_at: 1, attempts: 0 });
    },
    calls: [
      { fn: "remember", args: ["item", "b", { id: "b", n: 1.5 }, "type t", 5] },
      { fn: "remember", args: ["item", "b", { id: "b", n: 2 }, "type u", 6] },
      { fn: "rememberLatest", args: ["agent", "g", { id: "g", v: 1 }, "project p", 7] },
      { fn: "rememberLatest", args: ["agent", "g", { id: "g", v: 2 }, "project q", 8] },
      { fn: "pending", args: ["item"] },
      { fn: "pending", args: ["item", 1] },
      { fn: "pendingWithKeyPrefix", args: ["runAgent", "x:"] },
      { fn: "triedAgain", args: [["item:b", "item:a"]] },
      { fn: "triedAgain", args: [[]] },
      { fn: "pending", args: ["item"] },
      { fn: "forgetPendingMessagesOf", args: ["ada"] },
      { fn: "forgetPendingMessagesOf", args: ["nobody"] },
      { fn: "settled", args: [["item:a", "agent:g"]] },
      { fn: "settled", args: [[]] },
      { fn: "pending", args: ["message"] },
    ],
  },
  {
    what: "the history owed for a project only just heard of, paged and paid off",
    arrange: (put) => {
      base(put);
      put("record_backfills", { project_id: KEPT, cursors: '{"items":{"ts":1,"id":"z"}}', created_at: 3 });
    },
    calls: [
      { fn: "wantBackfill", args: [MOVED, { items: { ts: 0, id: "" } }, 2] },
      { fn: "wantBackfill", args: [MOVED, { items: { ts: 9, id: "q" } }, 9] },
      { fn: "backfillsOutstanding" },
      { fn: "backfillsOutstanding", args: [1] },
      { fn: "rememberBackfill", args: [MOVED, { items: { ts: 4, id: "i" } }] },
      { fn: "backfillDone", args: [KEPT, 10] },
      { fn: "backfillDone", args: [KEPT, 11] },
      { fn: "backfillsOutstanding" },
    ],
  },
  {
    what: "the link going and coming back, who is signed in, and what a decision is",
    arrange: (put) => {
      put("app_settings", { key: "managed.personId", value: JSON.stringify(PERSON), updated_at: 0 });
    },
    calls: [
      { fn: "markOnline" },
      { fn: "markOffline", args: [NOW - 5, "EO could not reach it"] },
      { fn: "markOffline", args: [NOW, "still down"], now: NOW + 3 },
      { fn: "markOnline" },
      { fn: "markOnline" },
      { fn: "signedInPersonId" },
      { fn: "isDecision", args: ["decided Approve"] },
      { fn: "isDecision", args: ["run succeeded"] },
      { fn: "isDecision", args: [null] },
    ],
  },
  {
    what: "projects and item types arriving from the record",
    arrange: (put) => {
      base(put);
      put("projects", { id: id(0x93), name: "Clash", key_prefix: "CL", created_at: 3, updated_at: 3 });
    },
    calls: [
      { fn: "upsertReplicaProject", args: [{ id: id(0x94), name: "New", keyPrefix: "NEW", managedAt: null, keptLocalAt: null, adoptingAt: null, archivedAt: null, ownerId: PERSON, createdAt: 50, updatedAt: 60 }] },
      { fn: "upsertReplicaProject", args: [{ id: id(0x95), name: "Taken", keyPrefix: "CL", managedAt: 7, keptLocalAt: null, adoptingAt: null, archivedAt: null, ownerId: null, createdAt: 50, updatedAt: 60 }] },
      { fn: "upsertReplicaProject", args: [{ id: MOVED, name: "Renamed", keyPrefix: "SC", managedAt: 8, keptLocalAt: null, adoptingAt: null, archivedAt: null, ownerId: MISSING, createdAt: 1, updatedAt: 90 }] },
      { fn: "upsertReplicaProject", args: [{ id: MOVED, name: "Older", keyPrefix: "SC", managedAt: 8, keptLocalAt: null, adoptingAt: null, archivedAt: null, ownerId: null, createdAt: 1, updatedAt: 2 }] },
      {
        fn: "upsertReplicaItemType",
        args: [{ id: id(0x73), projectId: MISSING, packSlug: "developer", slug: "epic", label: "Epic", plural: "Epics", container: true, specShape: { fields: [] }, actionOverrides: {}, createdAt: 3, updatedAt: null }],
      },
      {
        fn: "upsertReplicaItemType",
        args: [{ id: id(0x74), projectId: MOVED, packSlug: "developer", slug: "task", label: "Task", plural: "Tasks", container: false, specShape: { fields: [{ name: "x" }] }, actionOverrides: { implement: { schema: 1 } }, createdAt: 3, updatedAt: null }],
      },
      {
        fn: "upsertReplicaItemType",
        args: [{ id: TYPE, projectId: MOVED, packSlug: "developer", slug: "story", label: "User story", plural: "User stories", container: false, specShape: {}, actionOverrides: {}, createdAt: 1, updatedAt: 40 }],
      },
      {
        fn: "upsertReplicaItemType",
        args: [{ id: TYPE, projectId: MOVED, packSlug: "developer", slug: "story", label: "Stale", plural: "Stale", container: false, specShape: {}, actionOverrides: {}, createdAt: 1, updatedAt: 30 }],
      },
      {
        fn: "upsertReplicaItemType",
        args: [{ id: id(0x75), projectId: MOVED, packSlug: "developer", slug: "story", label: "Twin", plural: "Twins", container: false, specShape: {}, actionOverrides: {}, createdAt: 1, updatedAt: null }],
      },
    ],
  },
  {
    what: "items arriving from the record: their type by id or by word, their edges and origin, a newer copy kept, an assignee named",
    arrange: (put) => {
      base(put);
      put("items", item(1, { updated_at: 500 }));
      put("items", item(2));
      put("items", item(3, { project_id: KEPT }));
      put("item_deps", { item_id: ITEM(1), depends_on_id: ITEM(2), wait: "finished" });
      put("item_deps", { item_id: ITEM(1), depends_on_id: ITEM(3), wait: "finished" });
    },
    calls: [
      {
        fn: "upsertReplicaItem",
        args: [
          recordItem(5, {
            typeId: MISSING,
            assigneeId: OWNER,
            assigneeName: "Owen",
            parentId: ITEM(1),
            origin: { originItemId: ITEM(1), runId: null, moduleId: id(0x7001), idempotencyKey: "k", generation: 1, createdAt: 90 },
            waits: { dependsOn: [ITEM(2), MISSING], blocks: [ITEM(1)], gates: [{ itemId: ITEM(5), dependsOnId: ITEM(2), wait: "reached", step: { id: S_BUILD, name: "Build" } }] },
          }),
        ],
      },
      { fn: "upsertReplicaItem", args: [recordItem(6, { stepId: MISSING })] },
      { fn: "upsertReplicaItem", args: [recordItem(7, { typeId: MISSING, typeSlug: "nothing" })] },
      { fn: "upsertReplicaItem", args: [recordItem(1, { updatedAt: 400, title: "Older" })] },
      { fn: "upsertReplicaItem", args: [recordItem(2, { updatedAt: 900, title: "Newer", stepId: S_DONE, waits: { dependsOn: [], blocks: [], gates: [] } })] },
      { fn: "upsertReplicaItem", args: [recordItem(1, { updatedAt: 950, waits: { dependsOn: [ITEM(2)], blocks: [], gates: [] } })] },
      { fn: "setReplicaAssignee", args: [ITEM(2), { id: id(0xa3), name: "Cleo" }] },
      { fn: "setReplicaAssignee", args: [ITEM(1), null] },
    ],
  },
  {
    what: "a record-held pipeline arriving, added to and not rewritten while no pipelines section is published, and held by the record",
    arrange: (put) => {
      base(put);
      put("pipelines", { id: id(0x52), project_id: KEPT, name: "Mine", position: 2, created_at: 1, updated_at: 1 });
      put("pipeline_update_conflicts", {
        id: id(0x7700),
        pipeline_id: PIPE,
        template_slug: "delivery",
        from_version: "1.0.0",
        to_version: "1.1.0",
        base_id: "b",
        template_id: "t",
        notes: "",
        conflicts: "[]",
        problems: "[]",
        created_at: 1,
        notice_comment_ids: "[]",
      });
    },
    calls: [
      {
        fn: "upsertReplicaPipeline",
        args: [
          {
            id: id(0x53),
            projectId: MOVED,
            name: "Arrived",
            icon: "star",
            entryStepId: id(0x6b),
            position: 4,
            previewItem: null,
            webhookUnattended: true,
            entryRules: [],
            trial: null,
            archivedAt: null,
            updatedAt: 70,
            steps: [
              {
                id: id(0x6b),
                position: 0,
                name: "Intake",
                type: "agent",
                agentId: ABSENT_AGENT,
                entryAction: "implement",
                instructionsSummary: null,
                isTerminal: false,
                planMode: true,
                workspaceMode: "isolated",
                offBoard: false,
                inputs: { a: 1 },
                timeoutMs: 1000,
                watch: { everyMinutes: 5, giveUpAfterHours: 2, neverGivesUp: false },
                ownerPersonId: MISSING,
                ownerGroupId: null,
                results: [{ key: "done", label: "Done", tone: "positive" }],
                moduleVersion: null,
                brief: null,
              },
              {
                id: id(0x6c),
                position: 1,
                name: "Done",
                type: "user",
                agentId: null,
                entryAction: null,
                instructionsSummary: "End",
                isTerminal: true,
                planMode: false,
                workspaceMode: "isolated",
                offBoard: false,
                inputs: {},
                timeoutMs: null,
                ownerPersonId: PERSON,
                ownerGroupId: "g1",
                results: [],
                moduleVersion: 3,
                brief: { text: "b" },
              },
            ],
            routes: [{ id: id(0x9005), fromStepId: id(0x6b), resultKey: "done", label: "Done", tone: "positive", target: id(0x6c), position: 0, traversalLimit: null }],
            versions: [],
            currentVersionId: null,
            stepAgents: {},
            origin: null,
          },
        ],
      },
      {
        fn: "upsertReplicaPipeline",
        args: [
          {
            id: PIPE,
            projectId: MOVED,
            name: "Not this",
            icon: null,
            entryStepId: MISSING,
            position: 9,
            previewItem: null,
            webhookUnattended: false,
            entryRules: [],
            trial: { at: 3, conversationId: "c", targetPipelineId: null, plan: { steps: [] }, stepSources: {}, actions: ["a"] },
            archivedAt: null,
            updatedAt: 80,
            steps: [{ id: S_TODO, position: 5, name: "Renamed", type: "user", agentId: null, entryAction: null, instructionsSummary: null, isTerminal: false, planMode: false, workspaceMode: "isolated", offBoard: false, inputs: {}, timeoutMs: null, ownerPersonId: null, ownerGroupId: null, results: [], moduleVersion: null }],
            routes: [{ id: id(0x9006), fromStepId: S_TODO, resultKey: "go", label: "Go", tone: "neutral", target: S_BUILD, position: 0, traversalLimit: 3 }],
            versions: [{ id: VERSION(1), number: 1, steps: [], routes: [], entryStepId: null, entryRules: [], createdAt: 1, createdBy: null, releaseNotes: null }],
            currentVersionId: VERSION(1),
            stepAgents: {},
            origin: null,
          },
        ],
      },
      { fn: "heldByTheRecord", args: [PIPE] },
      { fn: "heldByTheRecord", args: [id(0x52)] },
      { fn: "heldByTheRecord", args: [MISSING] },
      { fn: "retireObsoleteHold", args: [PIPE, NOW] },
      { fn: "retireObsoleteHold", args: [PIPE, NOW] },
      { fn: "recordStampOf", args: [AGENT] },
      { fn: "recordStampOf", args: [MISSING] },
    ],
  },
  {
    what: "a watch, files and their removals, a run's transcript and memory waiting on what has not arrived",
    arrange: (put) => {
      base(put);
      put("items", item(1));
      put("runs", { id: RUN(1), item_id: ITEM(1), agent_id: AGENT, action: "implement", status: "running", started_at: 1, updated_at: 1, synced_seq: 0 });
      put("run_events", { run_id: RUN(1), seq: 0, ts: 1, type: "output", payload: '{"type":"output","text":"a"}', device_id: "other" });
      put("run_events", { run_id: RUN(1), seq: 1, ts: 2, type: "output", payload: '{"type":"output","text":"b"}', device_id: "other" });
      put("run_events", { run_id: RUN(1), seq: 2, ts: 3, type: "output", payload: '{"type":"output","text":"c"}' });
      put("attachments", { id: FILE(1), item_id: ITEM(1), comment_id: null, storage_path: "/f/1", name: "a.txt", mime_type: "text/plain", size: 3, managed: 1, created_at: 4 });
      put("attachment_removals", { attachment_id: FILE(9), item_id: ITEM(1), removed_at: 5 });
    },
    calls: [
      {
        fn: "mirrorItemWatch",
        args: [{ itemId: ITEM(1), stepId: S_BUILD, initiationId: "i", startedAt: 1, lastCheckedAt: 2, nextCheckAt: 3, checks: 4, consecutiveFailures: 0, lastError: null, postedNewsIds: ["n1"], updatedAt: 9 }],
      },
      {
        fn: "mirrorItemWatch",
        args: [{ itemId: ITEM(1), stepId: S_BUILD, initiationId: "i", startedAt: 1, lastCheckedAt: 5, nextCheckAt: 6, checks: 5, consecutiveFailures: 1, lastError: "no", postedNewsIds: [], updatedAt: 10 }],
      },
      { fn: "attachmentWasRemoved", args: [FILE(9)] },
      { fn: "attachmentWasRemoved", args: [FILE(1)] },
      { fn: "forgetAttachmentRemoval", args: [FILE(9)] },
      { fn: "noteAttachmentRemoved", args: [FILE(8), ITEM(1), 6] },
      { fn: "noteAttachmentRemoved", args: [FILE(8), ITEM(1), 7] },
      { fn: "removeItemAttachment", args: [FILE(1), { announce: false, tellJira: false, now: 8 }] },
      { fn: "removeItemAttachment", args: [FILE(1), { announce: false, tellJira: false }] },
      {
        fn: "insertAttachments",
        args: [[{ id: FILE(2), itemId: ITEM(1), commentId: null, storagePath: "/f/2", name: "b.png", mimeType: "image/png", size: 4, managed: true, createdAt: 9 }, { id: FILE(3), itemId: ITEM(1), commentId: null, storagePath: "/f/3", name: "c", mimeType: "x/y", size: 1, jiraAttachmentId: "J-1" }]],
      },
      { fn: "insertAttachments", args: [[]] },
      { fn: "listRunEventsFrom", args: [RUN(1), 1, 500] },
      { fn: "listRunEventsFrom", args: [RUN(1), 0, 1] },
      { fn: "hasOwnRunEventsAfter", args: [RUN(1), 0] },
      { fn: "hasOwnRunEventsAfter", args: [RUN(1), 2] },
      { fn: "memoryWaitingFor", args: [{ id: "m", source: { type: "person" } }] },
      { fn: "memoryWaitingFor", args: [{ id: "m", source: { type: "run", itemId: MISSING, runId: null } }] },
      { fn: "memoryWaitingFor", args: [{ id: "m", source: { type: "run", itemId: ITEM(1), runId: MISSING } }] },
      { fn: "memoryWaitingFor", args: [{ id: "m", source: { type: "run", itemId: ITEM(1), runId: RUN(1) } }] },
    ],
  },
  {
    what: "a step naming an agent this machine does not have, told once, and settled when the step no longer names it",
    arrange: (put) => {
      base(put);
      put("app_settings", { key: "managed.personId", value: JSON.stringify(PERSON), updated_at: 0 });
      put("pipeline_steps", step(id(0x6d), 3, { agent_id: ABSENT_AGENT, entry_action: "review" }));
      put("items", item(1, { pipeline_id: PIPE, step_id: id(0x6d) }));
      put("messages", { id: id(0x3001), recipient_id: PERSON, source: "step_agent_missing_here", subject: `${PIPE}|${S_DONE}|${ABSENT_AGENT}`, body: "old", created_at: 1 });
      put("messages", { id: id(0x3002), recipient_id: PERSON, source: "step_agent_missing_here", subject: `${PIPE}|${S_BUILD}|${AGENT}`, body: "here now", created_at: 1 });
    },
    calls: [
      { fn: "noticeMissingStepAgents", args: [{ id: PIPE, name: "Delivery (record)", stepAgents: { [ABSENT_AGENT]: { name: "Reviewer", kind: "reviewer" } } }, NOW] },
      { fn: "noticeMissingStepAgents", args: [{ id: PIPE, name: "Delivery (record)" }, NOW + 1] },
      { fn: "noticeOfferedAgentMissing", args: [{ pipelineId: PIPE }, { stepId: S_BUILD, agentId: MISSING, agentName: "Ghost" }, NOW + 2] },
      { fn: "noticeOfferedAgentMissing", args: [{ pipelineId: PIPE }, { stepId: S_BUILD, agentId: MISSING, agentName: "Ghost" }, NOW + 3] },
      { fn: "noticeOfferedAgentMissing", args: [{ pipelineId: PIPE }, { stepId: MISSING, agentId: id(0xea) }, NOW + 4] },
      { fn: "noticeOfferedAgentMissing", args: [{ pipelineId: null }, { stepId: S_BUILD, agentId: id(0xeb) }, NOW + 4] },
      { fn: "noticeOfferedAgentMissing", args: [{ pipelineId: PIPE }, { stepId: S_BUILD, agentId: AGENT }, NOW + 4] },
      { fn: "settleMissingStepAgents", args: [NOW + 5] },
      { fn: "settleMissingStepAgents", args: [NOW + 6] },
    ],
  },
  {
    what: "W8 C1: a press held to being the caller's and open, the record's consolidations paged here, and memory arriving newer-wins",
    arrange: (put) => {
      base(put);
      put("people", { id: LOCAL_PERSON_ID, name: "You", created_at: 0 });
      put("app_settings", { key: "managed.personId", value: JSON.stringify(PERSON), updated_at: 0 });
      put("devices", { id: DEVICE, person_id: PERSON, name: "Laptop", token_hash: "h", created_at: 1 });
      put("items", item(1));
      put("runs", { id: RUN(1), item_id: ITEM(1), agent_id: AGENT, action: "implement", status: "succeeded", started_at: 1, updated_at: 1, synced_seq: 0 });
      const message = (n: number, recipient: string, fields: Record<string, unknown> = {}): void =>
        put("messages", { id: id(0x3100 + n), recipient_id: recipient, source: "consolidation_stuck", body: `Message ${n}`, created_at: n, ...fields });
      message(1, PERSON);
      message(2, LOCAL_PERSON_ID);
      message(3, PERSON, { handled_at: 5, handled_how: "answered", answer: "Yes", options: ["Yes"], handled_by: { kind: "assistant", agentId: AGENT } });
      message(4, PERSON, { handled_at: 5, handled_how: "dismissed", handled_by: { kind: "mcp_client" } });
      message(5, PERSON, { handled_at: 5, handled_how: "dismissed", handled_by: { kind: "person" } });
      message(6, PERSON, { handled_at: 5 });
      message(7, id(0xa9));
      const consolidation = (n: number, startedAt: number, scopeId: string = MOVED): void =>
        put("memory_consolidations", { id: id(0x6100 + n), scope_kind: "project", scope_id: scopeId, trigger: "cap", status: "succeeded", started_at: startedAt, finished_at: startedAt + 1, retired_ids: [], written_ids: [`w${n}`], note: n === 2 ? "noted" : null });
      consolidation(1, 10);
      consolidation(2, 20);
      consolidation(3, 20);
      consolidation(4, 30, KEPT);
      put("memories", { id: id(0x7001), scope_kind: "project", scope_id: MOVED, body: "Kept", source_kind: "person", source_person_id: PERSON, created_at: 1, updated_at: 10, replaces_id: id(0x7000), superseded_ids: [id(0x70ff)] });
    },
    calls: [
      { fn: "openMessageOf", args: [id(0x3101)] },
      { fn: "openMessageOf", args: [id(0x3102)] },
      { fn: "openMessageOf", args: [id(0x3101), DEVICE] },
      { fn: "openMessageOf", args: [id(0x3102), DEVICE] },
      { fn: "openMessageOf", args: [id(0x3101), null] },
      { fn: "openMessageOf", args: [id(0x3101), MISSING] },
      { fn: "openMessageOf", args: [id(0x3103)] },
      { fn: "openMessageOf", args: [id(0x3104)] },
      { fn: "openMessageOf", args: [id(0x3105)] },
      { fn: "openMessageOf", args: [id(0x3106)] },
      { fn: "openMessageOf", args: [id(0x3107)] },
      { fn: "openMessageOf", args: [MISSING] },
      { fn: "listConsolidations", args: [{ kind: "project", id: MOVED }] },
      { fn: "listConsolidations", args: [{ kind: "project", id: MOVED }, { limit: 2 }] },
      { fn: "listConsolidations", args: [{ kind: "project", id: MOVED }, { before: { startedAt: 20, id: id(0x6103) }, limit: 5 }] },
      { fn: "listConsolidations", args: [{ kind: "workspace", id: "nowhere" }] },
      {
        fn: "writeArrivedMemory",
        args: [{ id: id(0x7002), scope: { kind: "project", id: MOVED }, body: "Arrived", source: { type: "person", personId: PERSON }, createdAt: 2, updatedAt: 2, retiredAt: null, retiredReason: null, consolidationId: null, contradictsRepositoryFile: false, projectId: MOVED }],
      },
      {
        fn: "writeArrivedMemory",
        args: [{ id: id(0x7001), scope: { kind: "project", id: MOVED }, body: "Kept, edited", source: { type: "person", personId: PERSON }, createdAt: 1, updatedAt: 11, retiredAt: null, retiredReason: null, consolidationId: null, contradictsRepositoryFile: false, projectId: MOVED, supersededIds: [] }],
      },
      {
        fn: "writeArrivedMemory",
        args: [{ id: id(0x7001), scope: { kind: "project", id: MOVED }, body: "Stale", source: { type: "person", personId: PERSON }, createdAt: 1, updatedAt: 5, retiredAt: null, retiredReason: null, consolidationId: null, contradictsRepositoryFile: false, projectId: MOVED, replacesId: id(0x7003) }],
      },
      {
        fn: "writeArrivedMemory",
        args: [{ id: id(0x7004), scope: { kind: "project", id: MOVED }, body: "From a run", source: { type: "run", runId: RUN(1), itemId: ITEM(1), extracted: true }, createdAt: 3, updatedAt: 3, retiredAt: 4, retiredReason: "consolidated", consolidationId: id(0x6101), contradictsRepositoryFile: true, projectId: null, replacesId: id(0x7001), supersededIds: [id(0x70fe), id(0x70fd)] }],
      },
    ],
  },
];

/** Each function as the replay names it, the database put in. */
function functions(db: Db): Record<string, (...args: never[]) => unknown> {
  return {
    markOnline: () => markOnline(db),
    markOffline: (now: number, problem: string) => markOffline(db, now, problem),
    noticeOfferedAgentMissing: (item: never, offer: never, now: number) => noticeOfferedAgentMissing(db, item, offer, now),
    noticeMissingStepAgents: (pipeline: never, now: number) => noticeMissingStepAgents(db, pipeline, now),
    settleMissingStepAgents: (now: number) => settleMissingStepAgents(db, now),
    isDecision: (reason: string | null) => isDecision(reason),
    signedInPersonId: () => signedInPersonId(db),
    unreadableCommandIds: (...args: [number?]) => (args.length === 0 ? unreadableCommandIds(db) : unreadableCommandIds(db, args[0])),
    itemOfCommand: (commandId: string) => itemOfCommand(db, commandId),
    forgetCommands: (ids: string[]) => forgetCommands(db, ids),
    pendingCommands: (...args: [number?]) => (args.length === 0 ? pendingCommands(db) : pendingCommands(db, args[0])),
    recordSendFailure: (ids: string[], error: string) => recordSendFailure(db, ids, error),
    hasQueuedWatch: (itemId: string, stepId: string) => hasQueuedWatch(db, itemId as Uuid, stepId),
    remember: (kind: never, key: string, payload: unknown, waitingFor: string, now: number) => remember(db, kind, key, payload, waitingFor, now),
    rememberLatest: (kind: never, key: string, payload: unknown, waitingFor: string, now: number) => rememberLatest(db, kind, key, payload, waitingFor, now),
    pending: (...args: [never, number?]) => (args.length === 1 ? pending(db, args[0]) : pending(db, args[0], args[1])),
    pendingWithKeyPrefix: (kind: never, prefix: string) => pendingWithKeyPrefix(db, kind, prefix),
    settled: (ids: string[]) => settled(db, ids),
    triedAgain: (ids: string[]) => triedAgain(db, ids),
    forgetPendingMessagesOf: (recipientId: string) => forgetPendingMessagesOf(db, recipientId),
    wantBackfill: (projectId: string, cursors: never, now: number) => wantBackfill(db, projectId as Uuid, cursors, now),
    backfillsOutstanding: (...args: [number?]) => (args.length === 0 ? backfillsOutstanding(db) : backfillsOutstanding(db, args[0])),
    rememberBackfill: (projectId: string, cursors: never) => rememberBackfill(db, projectId as Uuid, cursors),
    backfillDone: (projectId: string, now: number) => backfillDone(db, projectId as Uuid, now),
    listRunEventsFrom: (runId: string, from: number, limit: number) => listRunEventsFrom(db, runId as Uuid, from, limit),
    hasOwnRunEventsAfter: (runId: string, after: number) => hasOwnRunEventsAfter(db, runId as Uuid, after),
    upsertReplicaProject: (project: never) => upsertReplicaProject(db, project),
    upsertReplicaItemType: (type: never) => upsertReplicaItemType(db, type),
    upsertReplicaItem: (item: never) => upsertReplicaItem(db, item),
    setReplicaAssignee: (itemId: string, person: never) => setReplicaAssignee(db, itemId as Uuid, person),
    upsertReplicaPipeline: (pipeline: never) => upsertReplicaPipeline(db, pipeline),
    heldByTheRecord: (pipelineId: string) => heldByTheRecord(db, pipelineId),
    retireObsoleteHold: (pipelineId: string, now: number) => retireObsoleteHold(db, pipelineId, now),
    recordStampOf: (agentId: string) => recordStampOf(db, agentId),
    mirrorItemWatch: (watch: never) => mirrorItemWatch(db, watch),
    attachmentWasRemoved: (attachmentId: string) => attachmentWasRemoved(db, attachmentId as Uuid),
    forgetAttachmentRemoval: (attachmentId: string) => forgetAttachmentRemoval(db, attachmentId as Uuid),
    noteAttachmentRemoved: (attachmentId: string, itemId: string, at: number) => noteAttachmentRemoved(db, attachmentId as Uuid, itemId as Uuid, at),
    removeItemAttachment: (attachmentId: string, options: never) => removeItemAttachment(db, attachmentId as Uuid, options),
    insertAttachments: (records: never) => insertAttachments(db, records),
    memoryWaitingFor: (entry: never) => memoryWaitingFor(db, entry),
    openMessageOf: (...args: [string, (string | null)?]) => (args.length === 1 ? openMessageOf(db, args[0], undefined) : openMessageOf(db, args[0], args[1])),
    listConsolidations: (...args: [never, never?]) => (args.length === 1 ? listConsolidations(db, args[0]) : listConsolidations(db, args[0], args[1])),
    writeArrivedMemory: (entry: never) => writeArrivedMemory(db, entry),
  };
}

let handle: DbHandle;

beforeAll(() => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  vi.spyOn(console, "log").mockImplementation(() => {});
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

  // This database is a replica of a record it is linked to: a moved project's items, and any on
  // none, are the record's (`theRecordOwns`, linked).
  const stop = markReplica(db, (itemId) => itemId === undefined || movedToTheRecord(db, itemId) || onTheRecord(db, itemId));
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
      const recorded: Recorded = { fn: call.fn, args, now };
      try {
        const returned = (fn as (...rest: unknown[]) => unknown)(...(structuredClone(args) as unknown[]));
        if (returned === undefined) recorded.undefined = true;
        else recorded.returned = json(returned);
      } catch (error) {
        recorded.threw = error instanceof Error ? error.message : String(error);
      }
      calls.push(recorded);
    }
  } finally {
    vi.useRealTimers();
    stop();
  }
  const steady = steadied(JSON.parse(JSON.stringify(calls)) as Recorded[], tables, snapshot(db));
  return { what: recordedCase.what, tables, calls: steady.calls, after: steady.after };
}

it("records what each device record writer and reader W7d S12b ports does, as core::record must", () => {
  const cases = CASES.map((recordedCase) => record(handle.db, recordedCase));
  const names = Object.keys(functions(handle.db));
  const called = new Set(CASES.flatMap((recordedCase) => recordedCase.calls.map((call) => call.fn)));
  expect([...called].sort()).toEqual([...names].sort());
  holdTo("ported-device-record.json", { functions: names, tables: TABLES, cases });
});
