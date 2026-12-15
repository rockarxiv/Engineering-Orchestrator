import { LOCAL_PERSON_ID } from "@eo/core";
import { sql } from "drizzle-orm";
import { afterAll, beforeAll, expect, it, vi } from "vitest";
import type { Db, DbHandle } from "../db/client.js";
import { onCommentPinned, onCommentPosted, onCommentsRemoved, onMentionSettled } from "../db/commentEvents.js";
import { withEventsHeld } from "../db/heldEvents.js";
import { markReplica } from "../db/recordRole.js";
import {
  askAgentAbout,
  dismissOpenMentionForAgent,
  dismissOpenMentionsForComment,
  getComment,
  listMentionsForComment,
  listOpenAgentMentions,
  postComment,
  postOutputComment,
  resolveMentions,
  setCommentPinned,
  settleMention,
} from "../db/repos/commentsRepo.js";
import { grantLease, leaseFor, listExpiredLeases, listLeases, releaseDeviceLeases, releaseLease, renewLease } from "../db/repos/leasesRepo.js";
import {
  getMessage,
  hasMessageAbout,
  insertMessage,
  markMessageHandled,
  markMessagesAboutResolved,
  openMessageAbout,
  reviseOpenMessage,
  sweepHandledMessages,
} from "../db/repos/messagesRepo.js";
import { createRunEventBuffer, type RunEventBuffer } from "../db/repos/runEventBuffer.js";
import { appendRunEvent, appendRunEventAt, appendSyncedRunEvents, highestRunEventSeq, listRunEvents } from "../db/repos/runEventsRepo.js";
import { activeRunForItem, attributeMirroredRun, createRun, getRun, listActiveRuns, markRunSynced, runSyncBookmark, updateRun } from "../db/repos/runsRepo.js";
import { transitionItem } from "../db/repos/transitionsRepo.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import { onTransitionApplied } from "../db/transitionEvents.js";
import { readGuards } from "../ipc/configCommands.js";
import { onPush } from "../ipc/push.js";
import { observeShellEffects } from "../ipc/shellEffects.js";
import { resolveMessage, resolveMessagesAbout, reviseMessage, sendMessage, sendMessageHere, sendMessageToAdmins } from "../messages/messages.js";
import { holdTo } from "../testing/portedRecorder.js";

/**
 * W7a, `eo-store` (rust/CORE.md, "W7 is developed in four dark sub-steps"): the repo functions
 * the core calls, recorded function by function, for rust/eo-core/src/core/store.
 *
 * They are synchronous, so a recording is per function rather than per channel or per
 * scenario: each case arranges rows in an in-memory database, with fixed ids and times, then
 * calls one function after another with the clock stopped where the call says, and records
 * for each call its arguments, what it returned or threw, what it announced on the write buses
 * (`db/*Events.ts`, as their listeners are handed it, and as `observeShellEffects` spells the
 * link's effect for it), and what it pushed; and, once the case is over, every row of every
 * table the functions touch. apps/shell's `tests/ported/store.rs` replays each case through the
 * Rust store and must arrive at the same, byte for byte in every stored column.
 *
 * Ids the functions mint (`uuidv7()`) are renamed in order of first appearance, inside strings
 * too (a Jira outbox entry's payload names the comment it carries), so the recording is the
 * same on every run; the replay renames its own the same way.
 */

const NOW = 1_750_000_000_000;
const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;

const ANNA = id(0xa1);
const DANA = id(0xa2);
const PROJECT = id(0x91);
const MANAGED_PROJECT = id(0x92);
const WORKSPACE = id(0x81);
const TYPE = id(0x71);
const PIPE = id(0x51);
const PIPE_B = id(0x52);
const PIPE_EMPTY = id(0x53);
const GROUP = id(0x55);
const V1 = id(0x5a);
const V2 = id(0x5b);
const V_B = id(0x5c);
const V_BAD = id(0x5d);
const S_TODO = id(0x61);
const S_BUILD = id(0x62);
const S_REVIEW = id(0x63);
const S_ANNA = id(0x64);
const S_GROUP = id(0x65);
const S_NOBODY = id(0x66);
const S_NEW = id(0x67);
const S_B_IN = id(0x68);
const S_B_OLD = id(0x69);
const S_EMPTY = id(0x6a);
const ITEM = (n: number): string => id(0x1000 + n);
const COMMENT = (n: number): string => id(0x2000 + n);
const MESSAGE = (n: number): string => id(0x3000 + n);
const RUN = (n: number): string => id(0x4000 + n);
const FILE = (n: number): string => id(0x5000 + n);
const TRANSITION = (n: number): string => id(0x6000 + n);
const AGENT = id(0xe1);
const BUILDER = id(0xe2);
const RETIRED_AGENT = id(0xe3);
const DEVICE = "device-a";
const OTHER_DEVICE = "device-b";
const JOB = id(0xb1);
const MISSING = id(0xfff);

/** Every table the store's functions read or write. */
const TABLES = [
  "app_settings",
  "people",
  "groups",
  "group_members",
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
  "transitions",
  "comments",
  "comment_mentions",
  "jira_comment_links",
  "attachments",
  "jira_attachment_links",
  "outbox",
  "runs",
  "run_events",
  "dispatch_leases",
  "messages",
  "jobs",
  "job_occurrences",
];

/** One call, with `Date.now()` stopped at `now` (the case's unless given) while it runs. */
interface Call {
  fn: string;
  args?: unknown[];
  now?: number;
  /** Made inside `withEventsHeld`. */
  held?: boolean;
}

interface Case {
  what: string;
  /** `isReplica` answers yes for every item (organisation mode, EO-324). */
  replica?: boolean;
  arrange: (rows: Rows) => void;
  calls: Call[];
}

interface Recorded {
  fn: string;
  args: unknown[];
  now: number;
  held?: true;
  returned?: unknown;
  /** The function returned `undefined`. */
  undefined?: true;
  threw?: string;
  fired: unknown[];
  effects: unknown[];
  pushes: unknown[];
}

type Rows = ReturnType<typeof rows>;

/** Rows, written raw with fixed ids and times. */
function rows(db: Db) {
  const json = (value: unknown): string | null => (value === null ? null : JSON.stringify(value));
  return {
    setting(key: string, value: unknown): void {
      db.run(sql`INSERT OR REPLACE INTO app_settings (key, value, updated_at) VALUES (${key}, ${JSON.stringify(value)}, 0)`);
    },
    settingText(key: string, text: string): void {
      db.run(sql`INSERT OR REPLACE INTO app_settings (key, value, updated_at) VALUES (${key}, ${text}, 0)`);
    },
    person(personId: string, name: string, admin = false, createdAt = 10): void {
      db.run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${personId}, ${name}, ${createdAt}, ${admin ? 1 : 0})`);
    },
    local(): void {
      db.run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${LOCAL_PERSON_ID}, 'You', 1, 0)`);
    },
    group(groupId: string, members: string[]): void {
      db.run(sql`INSERT INTO groups (id, name, created_at) VALUES (${groupId}, 'Support', 1)`);
      for (const member of members) db.run(sql`INSERT INTO group_members (group_id, person_id) VALUES (${groupId}, ${member})`);
    },
    project(projectId = PROJECT, managedAt: number | null = null): void {
      db.run(sql`INSERT INTO projects (id, name, key_prefix, managed_at, created_at, updated_at) VALUES (${projectId}, 'Shop', ${projectId === PROJECT ? "SHOP" : "ORG"}, ${managedAt}, 1, 1)`);
    },
    workspace(): void {
      db.run(sql`INSERT INTO workspaces (id, project_id, kind, config, position, created_at, updated_at) VALUES (${WORKSPACE}, ${PROJECT}, 'git-worktree', '{"name":"shop","repoPath":"/repos/shop"}', 0, 10, 10)`);
    },
    type(): void {
      db.run(
        sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at)
            VALUES (${TYPE}, ${PROJECT}, 'developer', 'story', 'Story', 'Stories', 0, '[]', '{}', 1)`,
      );
    },
    agent(agentId: string, name: string, role: string, archivedAt: number | null = null): void {
      db.run(
        sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, updated_at, archived_at)
            VALUES (${agentId}, ${name}, ${role}, 'test', 'm', 'x', '{}', 1, 0, ${archivedAt})`,
      );
    },
    pipeline(pipelineId: string, currentVersionId: string | null, entryStepId: string | null = null): void {
      db.run(
        sql`INSERT INTO pipelines (id, project_id, name, entry_step_id, created_at, updated_at, current_version_id)
            VALUES (${pipelineId}, ${PROJECT}, ${`Pipeline ${pipelineId.slice(-2)}`}, ${entryStepId}, 1, 1, ${currentVersionId})`,
      );
    },
    step(
      stepId: string,
      pipelineId: string,
      position: number,
      type: string,
      fields: { ownerPersonId?: string | null; ownerGroupId?: string | null; retiredVersion?: number | null; agentId?: string | null } = {},
    ): void {
      db.run(
        sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, agent_id, owner_person_id, owner_group_id, retired_version)
            VALUES (${stepId}, ${pipelineId}, ${position}, ${`Step ${stepId.slice(-2)}`}, ${type}, ${fields.agentId ?? null}, ${fields.ownerPersonId ?? null},
                    ${fields.ownerGroupId ?? null}, ${fields.retiredVersion ?? null})`,
      );
    },
    route(routeId: string, pipelineId: string, from: string, resultKey: string, target: string): void {
      db.run(
        sql`INSERT INTO step_routes (id, pipeline_id, from_step_id, result_key, target, position)
            VALUES (${routeId}, ${pipelineId}, ${from}, ${resultKey}, ${target}, 0)`,
      );
    },
    version(versionId: string, pipelineId: string, number: number, steps: unknown[], routes: unknown[] = []): void {
      db.run(
        sql`INSERT INTO pipeline_versions (id, pipeline_id, number, steps, routes, entry_step_id, created_at, entry_rules)
            VALUES (${versionId}, ${pipelineId}, ${number}, ${JSON.stringify(steps)}, ${JSON.stringify(routes)}, ${null}, 1, '[]')`,
      );
    },
    item(
      n: number,
      fields: {
        pipelineId?: string | null;
        stepId?: string | null;
        versionId?: string | null;
        workspaceId?: string | null;
        projectId?: string | null;
        assigneeId?: string | null;
        spec?: string | null;
      } = {},
    ): void {
      db.run(
        sql`INSERT INTO items (id, key, type_id, title, body, project_id, workspace_id, spec, pipeline_id, step_id, pipeline_version_id, assignee_id, created_at, updated_at)
            VALUES (${ITEM(n)}, ${`SHOP-${n}`}, ${TYPE}, ${`Item ${n}`}, ${"Body"}, ${fields.projectId === undefined ? PROJECT : fields.projectId},
                    ${fields.workspaceId ?? null}, ${fields.spec === undefined ? '{"a":1}' : fields.spec}, ${fields.pipelineId === undefined ? PIPE : fields.pipelineId},
                    ${fields.stepId === undefined ? S_TODO : fields.stepId}, ${fields.versionId ?? null}, ${fields.assigneeId ?? null}, 20, 20)`,
      );
    },
    /** The item's type row is not there any more. */
    retype(n: number): void {
      db.run(sql`UPDATE items SET type_id = ${MISSING} WHERE id = ${ITEM(n)}`);
    },
    extension(n: number, extension: string, data: unknown): void {
      db.run(sql`INSERT INTO item_extensions (item_id, extension, data, updated_at) VALUES (${ITEM(n)}, ${extension}, ${JSON.stringify(data)}, 20)`);
    },
    /** An item Jira mirrors: a key, sync on, and a workspace. */
    jira(n: number, sync = true): void {
      db.run(sql`UPDATE items SET workspace_id = ${WORKSPACE} WHERE id = ${ITEM(n)}`);
      db.run(
        sql`INSERT INTO item_extensions (item_id, extension, data, updated_at)
            VALUES (${ITEM(n)}, 'jira', ${JSON.stringify({ key: `SHOP-${n}`, id: "10001", sync, pullPending: false })}, 20)`,
      );
    },
    comment(
      n: number,
      itemN: number,
      fields: { kind?: string; createdAt?: number; options?: unknown; authorType?: string; authorId?: string | null; parentId?: string | null; body?: string; runId?: string | null } = {},
    ): void {
      db.run(
        sql`INSERT INTO comments (id, item_id, author_type, author_id, run_id, parent_id, body, kind, options, attachments, pinned, pinned_at, created_at)
            VALUES (${COMMENT(n)}, ${ITEM(itemN)}, ${fields.authorType ?? "agent"}, ${fields.authorId ?? null}, ${fields.runId ?? null}, ${fields.parentId ?? null},
                    ${fields.body ?? `Comment ${n}`}, ${fields.kind ?? "note"}, ${fields.options === undefined ? null : json(fields.options)}, '[]', 0, ${null}, ${fields.createdAt ?? 30 + n})`,
      );
    },
    mention(commentN: number, targetType: string, targetId: string | null, status = "open", addressedBy: string | null = null): void {
      db.run(
        sql`INSERT INTO comment_mentions (comment_id, target_type, target_id, status, addressed_by, settled_at)
            VALUES (${COMMENT(commentN)}, ${targetType}, ${targetId}, ${status}, ${addressedBy}, ${status === "open" ? null : 5})`,
      );
    },
    jiraLink(commentN: number, jiraId = "10042"): void {
      db.run(sql`INSERT INTO jira_comment_links (comment_id, jira_comment_id) VALUES (${COMMENT(commentN)}, ${jiraId})`);
    },
    file(n: number, itemN: number, commentN: number | null, fields: { mimeType?: string; managed?: number; createdAt?: number } = {}): void {
      db.run(
        sql`INSERT INTO attachments (id, item_id, comment_id, storage_path, name, mime_type, size, managed, created_at)
            VALUES (${FILE(n)}, ${ITEM(itemN)}, ${commentN === null ? null : COMMENT(commentN)}, ${`/files/${n}`}, ${`f${n}`}, ${fields.mimeType ?? "image/png"}, 12,
                    ${fields.managed ?? 1}, ${fields.createdAt ?? 31})`,
      );
    },
    run(
      n: number,
      itemN: number,
      fields: { status?: string; agentId?: string | null; startedAt?: number | null; syncedSeq?: number; syncedStatus?: string | null; result?: unknown; stepId?: string | null } = {},
    ): void {
      db.run(
        sql`INSERT INTO runs (id, item_id, agent_id, action, step_id, status, result, started_at, synced_seq, synced_status, updated_at)
            VALUES (${RUN(n)}, ${ITEM(itemN)}, ${fields.agentId === undefined ? AGENT : fields.agentId}, 'implement', ${fields.stepId === undefined ? S_BUILD : fields.stepId},
                    ${fields.status ?? "running"}, ${fields.result === undefined ? null : json(fields.result)}, ${fields.startedAt ?? null}, ${fields.syncedSeq ?? -1},
                    ${fields.syncedStatus ?? null}, 50)`,
      );
    },
    event(runN: number, seq: number, fields: { ts?: number; type?: string; payload?: unknown; deviceId?: string | null; arrival?: number | null } = {}): void {
      db.run(
        sql`INSERT INTO run_events (run_id, seq, ts, type, payload, device_id, arrival)
            VALUES (${RUN(runN)}, ${seq}, ${fields.ts ?? 100 + seq}, ${fields.type ?? "stdout"}, ${JSON.stringify(fields.payload ?? { text: `line ${seq}` })},
                    ${fields.deviceId ?? null}, ${fields.arrival ?? null})`,
      );
    },
    lease(itemN: number, deviceId: string, grantedAt: number, expiresAt: number): void {
      db.run(sql`INSERT INTO dispatch_leases (item_id, device_id, granted_at, expires_at) VALUES (${ITEM(itemN)}, ${deviceId}, ${grantedAt}, ${expiresAt})`);
    },
    message(
      n: number,
      fields: {
        recipientId?: string;
        source?: string;
        subject?: string | null;
        options?: string | null;
        handledAt?: number | null;
        handledHow?: string | null;
        answer?: string | null;
        handledBy?: string | null;
        fromRecord?: number;
        createdAt?: number;
      } = {},
    ): void {
      db.run(
        sql`INSERT INTO messages (id, recipient_id, project_id, job_id, source, body, options, created_at, handled_at, handled_how, answer, subject, handled_by, from_record)
            VALUES (${MESSAGE(n)}, ${fields.recipientId ?? LOCAL_PERSON_ID}, ${null}, ${null}, ${fields.source ?? "template_conflict"}, ${`Message ${n}`},
                    ${fields.options === undefined ? '["Keep mine","Take theirs"]' : fields.options}, ${fields.createdAt ?? 40}, ${fields.handledAt ?? null}, ${fields.handledHow ?? null},
                    ${fields.answer ?? null}, ${fields.subject ?? null}, ${fields.handledBy ?? null}, ${fields.fromRecord ?? 0})`,
      );
    },
    job(ownerId: string): void {
      db.run(
        sql`INSERT INTO jobs (id, project_id, name, owner_id, trigger, template, created_at, updated_at)
            VALUES (${JOB}, ${PROJECT}, 'Nightly', ${ownerId}, ${JSON.stringify({ kind: "schedule", schedule: { kind: "daily", hour: 8, minute: 30 }, timeZone: "Europe/Berlin" })},
                    ${JSON.stringify({ type: "task", title: "Check {{date}}" })}, 1, 1)`,
      );
    },
    /** A pipeline of five live steps and three versions of it, for the moves. */
    delivery(): void {
      this.pipeline(PIPE, V2);
      this.step(S_TODO, PIPE, 0, "agent");
      this.step(S_BUILD, PIPE, 1, "agent");
      this.step(S_REVIEW, PIPE, 2, "agent");
      this.step(S_ANNA, PIPE, 3, "user", { ownerPersonId: ANNA });
      this.step(S_GROUP, PIPE, 4, "user", { ownerGroupId: GROUP });
      this.step(S_NOBODY, PIPE, 5, "user");
      this.step(S_NEW, PIPE, 6, "agent");
      // v1 had no `new` step and gave the review to Dana; v2 is the live graph.
      this.version(V1, PIPE, 1, [snapshotStep(S_TODO, PIPE, 0, "agent"), snapshotStep(S_BUILD, PIPE, 1, "agent"), snapshotStep(S_ANNA, PIPE, 3, "user", { ownerPersonId: DANA })]);
      this.version(V2, PIPE, 2, [snapshotStep(S_TODO, PIPE, 0, "agent"), snapshotStep(S_BUILD, PIPE, 1, "agent"), snapshotStep(S_NEW, PIPE, 6, "agent")]);
      // A second pipeline, on one version, with a step it has since retired.
      this.pipeline(PIPE_B, V_B);
      this.step(S_B_IN, PIPE_B, 0, "user", { ownerPersonId: DANA });
      this.step(S_B_OLD, PIPE_B, 1, "agent", { retiredVersion: 1 });
      this.version(V_B, PIPE_B, 1, [snapshotStep(S_B_IN, PIPE_B, 0, "user", { ownerPersonId: DANA }), snapshotStep(S_B_OLD, PIPE_B, 1, "agent")]);
      // A third, never versioned: arriving on it files its v1.
      this.pipeline(PIPE_EMPTY, null, S_EMPTY);
      this.step(S_EMPTY, PIPE_EMPTY, 0, "user");
    },
    base(): void {
      this.local();
      this.project();
      this.type();
    },
  };
}

/** A step as a version's document holds it (`PipelineGraphSnapshotSchema`). */
function snapshotStep(stepId: string, pipelineId: string, position: number, type: string, owners: { ownerPersonId?: string; ownerGroupId?: string } = {}): Record<string, unknown> {
  return {
    id: stepId,
    pipelineId,
    position,
    name: `Step ${stepId.slice(-2)}`,
    type,
    agentId: null,
    entryAction: null,
    instructionsSummary: null,
    planMode: false,
    isTerminal: false,
    ownerPersonId: owners.ownerPersonId ?? null,
    ownerGroupId: owners.ownerGroupId ?? null,
  };
}

const human = { type: "human" } as const;
const agent = (agentId = AGENT) => ({ type: "agent", agentId }) as const;

const CASES: Case[] = [
  // ── transitionItem ────────────────────────────────────────────────
  {
    what: "a move within the pipeline, on the current version",
    arrange: (r) => {
      r.base();
      r.delivery();
      r.item(1, { versionId: V2 });
    },
    calls: [{ fn: "transitionItem", args: [{ itemId: ITEM(1), toStepId: S_BUILD, actor: AGENT, runId: null, reason: "result: done", resultKey: "done" }] }],
  },
  {
    what: "a move naming its pipeline, a device, a run and an id of its own",
    arrange: (r) => {
      r.base();
      r.delivery();
      r.item(1, { versionId: V2 });
      r.run(1, 1);
    },
    calls: [
      {
        fn: "transitionItem",
        args: [{ id: TRANSITION(1), itemId: ITEM(1), toStepId: S_NEW, toPipelineId: PIPE, actor: "human", deviceId: DEVICE, runId: RUN(1), reason: null }],
      },
    ],
  },
  {
    what: "a move to a step another pipeline owns is refused",
    arrange: (r) => {
      r.base();
      r.delivery();
      r.item(1, { versionId: V2 });
    },
    calls: [{ fn: "transitionItem", args: [{ itemId: ITEM(1), toStepId: S_B_IN, toPipelineId: PIPE, actor: "human" }] }],
  },
  {
    what: "a move naming a step that does not exist under a pipeline is refused",
    arrange: (r) => {
      r.base();
      r.delivery();
      r.item(1, { versionId: V2 });
    },
    calls: [{ fn: "transitionItem", args: [{ itemId: ITEM(1), toStepId: MISSING, toPipelineId: PIPE, actor: "human" }] }],
  },
  {
    what: "a move of an item that does not exist is refused",
    arrange: (r) => {
      r.base();
      r.delivery();
    },
    calls: [{ fn: "transitionItem", args: [{ itemId: MISSING, toStepId: S_BUILD, actor: "human" }] }],
  },
  {
    what: "an item on an older version cannot be put on a step its version lacks",
    arrange: (r) => {
      r.base();
      r.delivery();
      r.item(1, { versionId: V1 });
    },
    calls: [
      { fn: "transitionItem", args: [{ itemId: ITEM(1), toStepId: S_NEW, actor: "human" }] },
      { fn: "transitionItem", args: [{ itemId: ITEM(1), toStepId: S_NEW, toPipelineId: PIPE, actor: "human" }] },
    ],
  },
  {
    what: "a mirrored move skips the version check and announces nothing",
    arrange: (r) => {
      r.base();
      r.delivery();
      r.item(1, { versionId: V1 });
    },
    calls: [{ fn: "transitionItem", args: [{ id: TRANSITION(2), itemId: ITEM(1), toStepId: S_NEW, actor: AGENT, mirrored: true, deviceId: OTHER_DEVICE }] }],
  },
  {
    what: "arriving on a person's step on an older version gives it to whoever that version named",
    arrange: (r) => {
      r.base();
      r.person(ANNA, "Anna");
      r.person(DANA, "Dana");
      r.delivery();
      r.item(1, { versionId: V1, stepId: S_BUILD });
      // A version EO cannot read binds nothing: the live graph answers.
      r.version(V_BAD, PIPE, 0, [{ id: S_TODO }]);
      r.item(2, { versionId: V_BAD, stepId: S_BUILD });
    },
    calls: [
      { fn: "transitionItem", args: [{ itemId: ITEM(1), toStepId: S_ANNA, actor: AGENT }] },
      { fn: "transitionItem", args: [{ itemId: ITEM(2), toStepId: S_ANNA, actor: AGENT }] },
      { fn: "transitionItem", args: [{ itemId: ITEM(2), toStepId: S_NEW, actor: AGENT }], now: NOW + 1 },
    ],
  },
  {
    what: "arriving on human steps: a person's, a team's, nobody's (with others and solo), and back to an agent's",
    arrange: (r) => {
      r.base();
      r.person(ANNA, "Anna");
      r.delivery();
      r.item(1, { versionId: V2 });
      r.item(2, { versionId: null, assigneeId: ANNA });
    },
    calls: [
      { fn: "transitionItem", args: [{ itemId: ITEM(1), toStepId: S_ANNA, actor: AGENT }] },
      { fn: "transitionItem", args: [{ itemId: ITEM(1), toStepId: S_GROUP, actor: AGENT }], now: NOW + 1 },
      { fn: "transitionItem", args: [{ itemId: ITEM(1), toStepId: S_NOBODY, actor: AGENT }], now: NOW + 2 },
      { fn: "transitionItem", args: [{ itemId: ITEM(1), toStepId: S_REVIEW, actor: "human" }], now: NOW + 3 },
      { fn: "transitionItem", args: [{ itemId: ITEM(2), toStepId: S_NOBODY, actor: "human" }], now: NOW + 4 },
    ],
  },
  {
    what: "solo, arriving on nobody's step is the local person's",
    arrange: (r) => {
      r.base();
      r.delivery();
      r.item(1, { versionId: null });
    },
    calls: [{ fn: "transitionItem", args: [{ itemId: ITEM(1), toStepId: S_NOBODY, actor: "human" }] }],
  },
  {
    what: "a hand-off to another pipeline binds the item to its version, and its entry step's owner",
    arrange: (r) => {
      r.base();
      r.person(DANA, "Dana");
      r.delivery();
      r.item(1, { versionId: V2, stepId: S_BUILD });
    },
    calls: [{ fn: "transitionItem", args: [{ itemId: ITEM(1), toStepId: S_B_IN, toPipelineId: PIPE_B, actor: AGENT, resultKey: "ready" }] }],
  },
  {
    what: "a hand-off to a retired step binds to the version that still has it",
    arrange: (r) => {
      r.base();
      r.delivery();
      r.item(1, { versionId: V2, stepId: S_BUILD });
    },
    calls: [{ fn: "transitionItem", args: [{ itemId: ITEM(1), toStepId: S_B_OLD, toPipelineId: PIPE_B, actor: AGENT }] }],
  },
  {
    what: "a hand-off to a pipeline that has never had a version files its first",
    arrange: (r) => {
      r.base();
      r.delivery();
      r.item(1, { versionId: V2, stepId: S_BUILD });
      r.item(2, { pipelineId: PIPE_EMPTY, stepId: S_EMPTY, versionId: null });
    },
    calls: [{ fn: "transitionItem", args: [{ itemId: ITEM(1), toStepId: S_EMPTY, toPipelineId: PIPE_EMPTY, actor: AGENT }] }],
  },
  {
    what: "a move of an item Jira mirrors queues the status; staying put queues nothing",
    arrange: (r) => {
      r.base();
      r.workspace();
      r.delivery();
      r.item(1, { versionId: V2 });
      r.jira(1);
      r.item(2, { versionId: V2 });
      r.jira(2, false);
    },
    calls: [
      { fn: "transitionItem", args: [{ itemId: ITEM(1), toStepId: S_BUILD, actor: "human" }] },
      { fn: "transitionItem", args: [{ itemId: ITEM(1), toStepId: S_BUILD, actor: "human" }], now: NOW + 5 },
      { fn: "transitionItem", args: [{ itemId: ITEM(2), toStepId: S_BUILD, actor: "human" }], now: NOW + 6 },
    ],
  },
  {
    what: "a move of an item whose type is gone is written, cannot be read back, and so is rolled back",
    arrange: (r) => {
      r.base();
      r.workspace();
      r.delivery();
      r.item(1, { versionId: V2 });
      r.jira(1);
      r.item(2, { versionId: V2 });
      r.retype(2);
    },
    calls: [
      { fn: "transitionItem", args: [{ itemId: ITEM(2), toStepId: S_BUILD, actor: "human" }] },
      { fn: "transitionItem", args: [{ itemId: ITEM(1), toStepId: S_BUILD, actor: "human", reason: "after" }] },
    ],
  },
  {
    what: "a replica's move queues nothing for Jira",
    replica: true,
    arrange: (r) => {
      r.base();
      r.workspace();
      r.delivery();
      r.item(1, { versionId: V2 });
      r.jira(1);
    },
    calls: [{ fn: "transitionItem", args: [{ itemId: ITEM(1), toStepId: S_BUILD, actor: "human" }] }],
  },
  {
    what: "a move made while announcements are held is written and told to nobody",
    arrange: (r) => {
      r.base();
      r.delivery();
      r.item(1, { versionId: V2, spec: null });
      r.extension(1, "git", { branch: "b" });
    },
    calls: [{ fn: "transitionItem", args: [{ itemId: ITEM(1), toStepId: S_BUILD, actor: "human" }], held: true }],
  },

  // ── postComment and mentions ──────────────────────────────────────
  {
    what: "a person's note, and the mentions in its body",
    arrange: (r) => {
      r.base();
      r.delivery();
      r.agent(AGENT, "Reviewer", "reviewer");
      r.agent(BUILDER, "Builder Bob", "implementer");
      r.agent(RETIRED_AGENT, "Old Hand", "old", 5);
      r.item(1);
    },
    calls: [
      { fn: "postComment", args: [{ itemId: ITEM(1), author: human, body: "@reviewer please look, @Builder-Bob too, @old and @nobody and @user, @reviewer again" }] },
      { fn: "postComment", args: [{ itemId: ITEM(1), author: human, body: "@user @human @HUMAN", mentions: [{ type: "human", personId: ANNA }, { type: "agent", agentId: AGENT }] }], now: NOW + 1 },
      { fn: "postComment", args: [{ itemId: ITEM(1), author: human, body: "no tokens @ here, @-, email@x", parseBodyMentions: false, mentions: [{ type: "human" }, { type: "human" }] }], now: NOW + 2 },
    ],
  },
  {
    what: "an agent's comment answers the mentions waiting on it, a person's those waiting on them",
    arrange: (r) => {
      r.base();
      r.delivery();
      r.agent(AGENT, "Reviewer", "reviewer");
      r.item(1);
      r.item(2);
      r.comment(1, 1, { authorType: "human", body: "@reviewer ?" });
      r.mention(1, "agent", AGENT);
      r.mention(1, "human", LOCAL_PERSON_ID);
      r.comment(2, 1, { authorType: "agent", authorId: AGENT, body: "@user ?" });
      r.mention(2, "human", LOCAL_PERSON_ID);
      r.mention(2, "agent", BUILDER);
      r.comment(3, 2, { authorType: "agent", body: "elsewhere" });
      r.mention(3, "human", LOCAL_PERSON_ID);
      r.mention(3, "agent", AGENT);
    },
    calls: [
      { fn: "postComment", args: [{ itemId: ITEM(1), author: agent(), body: "Done.", runId: null }] },
      { fn: "postComment", args: [{ itemId: ITEM(1), author: human, body: "Thanks" }], now: NOW + 1 },
      { fn: "listMentionsForComment", args: [COMMENT(1)] },
      { fn: "listMentionsForComment", args: [COMMENT(2)] },
      { fn: "listMentionsForComment", args: [COMMENT(3)] },
    ],
  },
  {
    what: "a reply answers only the comment it replies to; an output, an action and Jira answer nothing",
    arrange: (r) => {
      r.base();
      r.delivery();
      r.item(1);
      r.comment(1, 1, { body: "first?" });
      r.mention(1, "human", LOCAL_PERSON_ID);
      r.comment(2, 1, { body: "second?" });
      r.mention(2, "human", LOCAL_PERSON_ID);
      r.comment(3, 1, { body: "sign in", options: [{ kind: "open", label: "Sign in", opens: { type: "runtimeSignIn", runtime: "claude" } }] });
      r.mention(3, "human", LOCAL_PERSON_ID);
    },
    calls: [
      { fn: "postComment", args: [{ itemId: ITEM(1), author: human, body: "output", kind: "output" }] },
      { fn: "postComment", args: [{ itemId: ITEM(1), author: human, body: "from Jira", jiraCommentId: "10077" }], now: NOW + 1 },
      { fn: "postComment", args: [{ itemId: ITEM(1), author: human, body: "not now", resolveMentions: false }], now: NOW + 2 },
      { fn: "postComment", args: [{ itemId: ITEM(1), author: human, body: "answer", parentId: COMMENT(2) }], now: NOW + 3 },
      { fn: "postComment", args: [{ itemId: ITEM(1), author: { type: "human", personId: DANA }, body: "not mine to answer" }], now: NOW + 4 },
      { fn: "postComment", args: [{ itemId: ITEM(1), author: human, body: "the rest" }], now: NOW + 5 },
      { fn: "getComment", args: [COMMENT(3)] },
      { fn: "getComment", args: [MISSING] },
    ],
  },
  {
    what: "a signed-in desktop's comment on the organisation's item mentions and answers as its person",
    arrange: (r) => {
      r.base();
      r.project(MANAGED_PROJECT, 7);
      r.setting("managed.personId", ANNA);
      r.delivery();
      r.item(1, { projectId: MANAGED_PROJECT });
      r.item(2);
      r.comment(1, 1, { body: "for Anna?" });
      r.mention(1, "human", ANNA);
    },
    calls: [
      { fn: "postComment", args: [{ itemId: ITEM(1), author: human, body: "yes @user" }] },
      { fn: "postComment", args: [{ itemId: ITEM(2), author: human, body: "local @user" }], now: NOW + 1 },
    ],
  },
  {
    what: "comments Jira mirrors: queued, unless EO's own, from Jira, staying here, or Jira's sync is off",
    arrange: (r) => {
      r.base();
      r.workspace();
      r.delivery();
      r.agent(AGENT, "Reviewer", "reviewer");
      r.item(1);
      r.jira(1);
      r.item(2);
      r.jira(2, false);
    },
    calls: [
      { fn: "postComment", args: [{ itemId: ITEM(1), author: human, body: "to Jira" }] },
      { fn: "postComment", args: [{ itemId: ITEM(1), author: agent(), body: "agent to Jira", kind: "decision" }], now: NOW + 1 },
      { fn: "postComment", args: [{ itemId: ITEM(1), author: { type: "engine" }, body: "EO's own" }], now: NOW + 2 },
      { fn: "postComment", args: [{ itemId: ITEM(1), author: { type: "module" }, body: "[Module] said" }], now: NOW + 3 },
      { fn: "postComment", args: [{ itemId: ITEM(1), author: human, body: "pulled", jiraCommentId: "10099", createdAt: 77 }], now: NOW + 4 },
      { fn: "postComment", args: [{ itemId: ITEM(1), author: human, body: "superseded", staysHere: true }], now: NOW + 5 },
      { fn: "postComment", args: [{ itemId: ITEM(2), author: human, body: "sync off" }], now: NOW + 6 },
    ],
  },
  {
    what: "a replica's comment is not mirrored",
    replica: true,
    arrange: (r) => {
      r.base();
      r.workspace();
      r.delivery();
      r.item(1);
      r.jira(1);
    },
    calls: [{ fn: "postComment", args: [{ itemId: ITEM(1), author: human, body: "here only" }] }],
  },
  {
    what: "a comment with files, options, a pin, a run, an id and an end to its run",
    arrange: (r) => {
      r.base();
      r.workspace();
      r.delivery();
      r.agent(AGENT, "Reviewer", "reviewer");
      r.item(1);
      r.jira(1);
      r.run(1, 1);
    },
    calls: [
      {
        fn: "postComment",
        args: [
          {
            id: COMMENT(9),
            itemId: ITEM(1),
            author: agent(),
            body: "Blocked @user",
            kind: "escalation",
            options: ["Yes", "No", { kind: "open", label: "Sign in", opens: { type: "runtimeSignIn", runtime: "codex" } }, { kind: "bogus" }],
            pinned: true,
            runId: RUN(1),
            endsRun: true,
            attachmentRecords: [
              { id: FILE(1), storagePath: "/files/1", name: "shot.png", mimeType: "image/png", size: 100 },
              { id: FILE(2), storagePath: "/files/2", name: "log.txt", mimeType: "text/plain", size: 7, managed: false, jiraSyncError: "too big", createdAt: 5 },
              { id: FILE(3), storagePath: "/files/3", name: "from-jira.pdf", mimeType: "application/pdf", size: 9, jiraAttachmentId: "att-1" },
            ],
          },
        ],
      },
      { fn: "postComment", args: [{ itemId: ITEM(1), author: human, body: "files staying", staysHere: true, attachmentRecords: [{ id: FILE(4), storagePath: "/files/4", name: "x", mimeType: "image/jpeg", size: 1 }] }], now: NOW + 1 },
    ],
  },
  {
    what: "a comment on an item that is not there fails its foreign key",
    arrange: (r) => {
      r.base();
      r.delivery();
    },
    calls: [{ fn: "postComment", args: [{ itemId: MISSING, author: human, body: "lost" }] }],
  },
  {
    what: "an output, and a comment made while announcements are held",
    arrange: (r) => {
      r.base();
      r.delivery();
      r.item(1);
    },
    calls: [
      { fn: "postOutputComment", args: [{ itemId: ITEM(1), author: agent(), body: "## Output", runId: null }] },
      { fn: "postComment", args: [{ itemId: ITEM(1), author: human, body: "quiet @user" }], held: true, now: NOW + 1 },
    ],
  },
  {
    what: "resolving, settling, asking about and dismissing mentions",
    arrange: (r) => {
      r.base();
      r.delivery();
      r.item(1);
      r.comment(1, 1, { authorType: "agent", body: "@user?" });
      r.mention(1, "human", LOCAL_PERSON_ID);
      r.comment(2, 1, { authorType: "human", body: "answer" });
      r.comment(3, 1, { authorType: "human", body: "@reviewer @builder @user rerun" });
      r.mention(3, "agent", AGENT);
      r.mention(3, "agent", BUILDER);
      r.mention(3, "human", LOCAL_PERSON_ID);
      r.comment(4, 1, { authorType: "engine", body: "engine" });
      r.mention(4, "human", null);
    },
    calls: [
      { fn: "resolveMentions", args: [COMMENT(2)] },
      { fn: "resolveMentions", args: [MISSING] },
      { fn: "dismissOpenMentionForAgent", args: [COMMENT(3), AGENT], now: NOW + 1 },
      { fn: "dismissOpenMentionForAgent", args: [COMMENT(3), AGENT], now: NOW + 2 },
      { fn: "listOpenAgentMentions" },
      { fn: "dismissOpenMentionsForComment", args: [COMMENT(3)], now: NOW + 3 },
      { fn: "dismissOpenMentionsForComment", args: [MISSING], now: NOW + 3 },
      { fn: "askAgentAbout", args: [COMMENT(2), AGENT], now: NOW + 4 },
      { fn: "askAgentAbout", args: [COMMENT(2), AGENT], now: NOW + 4 },
      { fn: "askAgentAbout", args: [COMMENT(3), AGENT], now: NOW + 4 },
      { fn: "listOpenAgentMentions" },
      { fn: "settleMention", args: [{ commentId: COMMENT(4), targetType: "human", targetId: null, status: "dismissed", addressedBy: null }], now: NOW + 5 },
      { fn: "settleMention", args: [{ commentId: COMMENT(1), targetType: "human", targetId: LOCAL_PERSON_ID, status: "open", addressedBy: null }], now: NOW + 6 },
      { fn: "settleMention", args: [{ commentId: COMMENT(2), targetType: "agent", targetId: AGENT, status: "addressed", addressedBy: COMMENT(1) }], now: NOW + 7 },
      { fn: "settleMention", args: [{ commentId: MISSING, targetType: "agent", targetId: AGENT, status: "addressed", addressedBy: null }], now: NOW + 7 },
    ],
  },
  {
    what: "pinning, unpinning, quietly, at a time, and nothing to pin",
    arrange: (r) => {
      r.base();
      r.delivery();
      r.item(1);
      r.comment(1, 1);
    },
    calls: [
      { fn: "setCommentPinned", args: [COMMENT(1), true] },
      { fn: "setCommentPinned", args: [COMMENT(1), false, { staysHere: true }], now: NOW + 1 },
      { fn: "setCommentPinned", args: [COMMENT(1), true, { at: 12 }], now: NOW + 2 },
      { fn: "setCommentPinned", args: [MISSING, true], now: NOW + 3 },
      { fn: "setCommentPinned", args: [COMMENT(1), true], held: true, now: NOW + 4 },
    ],
  },

  // ── runs ──────────────────────────────────────────────────────────
  {
    what: "creating runs: the item's step by default, every field, and a stamped dispatch",
    arrange: (r) => {
      r.base();
      r.delivery();
      r.agent(AGENT, "Reviewer", "reviewer");
      r.item(1, { stepId: S_REVIEW });
    },
    calls: [
      { fn: "createRun", args: [{ itemId: ITEM(1), agentId: AGENT, action: "review" }] },
      {
        fn: "createRun",
        args: [
          {
            id: RUN(2),
            itemId: ITEM(1),
            agentId: null,
            action: "implement",
            stepId: null,
            status: "running",
            threadId: "thread-1",
            provider: "claude",
            runtimeSource: "managed",
            instructionsHash: "ih",
            agentAttachmentsHash: "ah",
            itemFilesHash: "fh",
            cwd: "/work/1",
            dispatchedIn: ["/work/1", "/repos/shop"],
            pid: 4242,
            initiationId: TRANSITION(1),
            attempt: 2,
            dryRun: true,
            updatedAt: 12,
          },
        ],
        now: NOW + 1,
      },
      { fn: "createRun", args: [{ itemId: ITEM(1), agentId: AGENT, action: "review", dispatchedIn: null }], now: NOW + 2 },
      { fn: "createRun", args: [{ itemId: ITEM(1), agentId: AGENT, action: "review", dispatchedIn: ["/a"], dispatchBasis: "inferred" }], now: NOW + 3 },
      { fn: "createRun", args: [{ itemId: ITEM(1), agentId: AGENT, action: "review", dispatchBasis: null, stepId: S_BUILD }], now: NOW + 4 },
      { fn: "createRun", args: [{ itemId: MISSING, agentId: AGENT, action: "review" }], now: NOW + 5 },
      { fn: "getRun", args: [RUN(2)] },
      { fn: "getRun", args: [MISSING] },
      { fn: "listActiveRuns" },
      { fn: "activeRunForItem", args: [ITEM(1)] },
      { fn: "activeRunForItem", args: [MISSING] },
    ],
  },
  {
    what: "updating runs, attributing mirrored ones, and their sync bookmark",
    arrange: (r) => {
      r.base();
      r.delivery();
      r.agent(AGENT, "Reviewer", "reviewer");
      r.agent(BUILDER, "Builder", "implementer");
      r.item(1);
      r.run(1, 1, { result: { kept: true } });
      r.run(2, 1, { agentId: null, status: "succeeded" });
    },
    calls: [
      {
        fn: "updateRun",
        args: [
          RUN(1),
          {
            status: "succeeded",
            threadId: null,
            threadLost: true,
            interruption: "crash",
            result: { result: "done", nested: { list: [1, 2.5, "x"], "2": "two", "1": "one" } },
            verification: null,
            checks: [{ name: "lint", ok: true }],
            error: "boom",
            tokensIn: 10,
            tokensOut: 20,
            cacheReadTokens: 0,
            cacheWriteTokens: 3,
            turns: 4,
            turnsScope: "run",
            costCents: 1.5,
            sessionTokensIn: 100,
            sessionCostCents: 9,
            startedAt: 60,
            endedAt: 70,
          },
        ],
      },
      { fn: "updateRun", args: [RUN(1), { pid: null, cwd: "/x", updatedAt: 99 }], now: NOW + 1 },
      { fn: "updateRun", args: [RUN(1), {}], now: NOW + 2 },
      { fn: "updateRun", args: [MISSING, { status: "failed" }], now: NOW + 3 },
      { fn: "attributeMirroredRun", args: [RUN(2), AGENT] },
      { fn: "attributeMirroredRun", args: [RUN(2), BUILDER] },
      { fn: "attributeMirroredRun", args: [MISSING, AGENT] },
      { fn: "markRunSynced", args: [RUN(1), 7, "succeeded"] },
      { fn: "runSyncBookmark", args: [RUN(1)] },
      { fn: "runSyncBookmark", args: [RUN(2)] },
      { fn: "runSyncBookmark", args: [MISSING] },
      { fn: "getRun", args: [RUN(1)] },
      { fn: "activeRunForItem", args: [ITEM(1)] },
    ],
  },

  // ── run_events ────────────────────────────────────────────────────
  {
    what: "appending a run's events: the next seq, a given position, and every kind of payload",
    arrange: (r) => {
      r.base();
      r.delivery();
      r.item(1);
      r.run(1, 1);
      r.run(2, 1);
      r.event(2, 0);
      r.event(2, 4);
    },
    calls: [
      { fn: "highestRunEventSeq", args: [RUN(1)] },
      { fn: "appendRunEvent", args: [RUN(1), "stdout", { text: "hello", n: 1e21, small: 1e-7, neg: -0.5, keys: { b: 1, a: 2, "10": 3, "2": 4 } }] },
      { fn: "appendRunEvent", args: [RUN(1), "tool_call", "a string"], now: NOW + 1 },
      { fn: "appendRunEvent", args: [RUN(1), "nothing", null], now: NOW + 2 },
      { fn: "appendRunEvent", args: [RUN(1), "list", [1, "two", { three: 3 }, [" ", "é\n\t\"\\"]]], now: NOW + 3 },
      { fn: "appendRunEvent", args: [RUN(2), "number", 42], now: NOW + 4 },
      { fn: "appendRunEventAt", args: [RUN(2), { seq: 2, ts: 77 }, "late", { at: 2 }] },
      { fn: "appendRunEventAt", args: [RUN(2), { seq: 9, ts: 78 }, "ahead", { at: 9 }] },
      { fn: "appendRunEventAt", args: [RUN(1), { seq: 0, ts: 79 }, "behind", true] },
      { fn: "highestRunEventSeq", args: [RUN(2)] },
      { fn: "listRunEvents", args: [RUN(1)] },
      { fn: "listRunEvents", args: [MISSING] },
      { fn: "appendRunEvent", args: [MISSING, "stdout", {}] },
    ],
  },
  {
    what: "events synced from another device take an arrival after everything already in the feed",
    arrange: (r) => {
      r.base();
      r.delivery();
      r.item(1);
      r.run(1, 1);
      r.run(2, 1);
      r.event(1, 0, { ts: 10 });
      r.event(1, 1, { ts: NOW + 500, deviceId: OTHER_DEVICE, arrival: NOW + 1000 });
      r.event(2, 3, { ts: 30 });
    },
    calls: [
      { fn: "appendSyncedRunEvents", args: [RUN(2), DEVICE, []] },
      {
        fn: "appendSyncedRunEvents",
        args: [
          RUN(2),
          DEVICE,
          [
            { seq: 3, ts: 1, type: "dup", payload: { dup: true } },
            { seq: 4, ts: 2, type: "stdout", payload: { text: "four" } },
            { seq: 6, ts: 3, type: "stdout", payload: "six" },
          ],
        ],
      },
      { fn: "appendSyncedRunEvents", args: [RUN(1), DEVICE, [{ seq: 2, ts: 4, type: "x", payload: null }]], now: NOW + 5000 },
      { fn: "highestRunEventSeq", args: [RUN(2)] },
    ],
  },
  {
    what: "the run event buffer: seqs in memory, flushed on a full batch, on its timer and on dispose",
    arrange: (r) => {
      r.base();
      r.delivery();
      r.item(1);
      r.run(1, 1);
      r.run(2, 1);
      r.event(1, 0);
      r.event(1, 1);
    },
    calls: [
      { fn: "createRunEventBuffer", args: [{ maxBatchSize: 3 }] },
      { fn: "buffer.append", args: [RUN(1), "stdout", { text: "a" }] },
      { fn: "buffer.append", args: [RUN(2), "stdout", { text: "b" }], now: NOW + 1 },
      { fn: "buffer.flush" },
      { fn: "buffer.flush" },
      { fn: "buffer.append", args: [RUN(1), "stdout", { text: "c" }], now: NOW + 2 },
      { fn: "buffer.append", args: [RUN(1), "tool", "d"], now: NOW + 3 },
      { fn: "buffer.append", args: [RUN(2), "stdout", null], now: NOW + 4 },
      { fn: "listRunEvents", args: [RUN(1)] },
      { fn: "buffer.append", args: [RUN(2), "stdout", [1]], now: NOW + 5 },
      { fn: "buffer.tick" },
      { fn: "buffer.append", args: [RUN(1), "stdout", { text: "e" }], now: NOW + 6 },
      { fn: "buffer.dispose" },
      { fn: "highestRunEventSeq", args: [RUN(1)] },
    ],
  },
  {
    what: "a buffer whose run was written behind its back fails its flush, and the batch is gone",
    arrange: (r) => {
      r.base();
      r.delivery();
      r.item(1);
      r.run(1, 1);
    },
    calls: [
      { fn: "createRunEventBuffer" },
      { fn: "buffer.append", args: [RUN(1), "stdout", { text: "a" }] },
      { fn: "appendRunEvent", args: [RUN(1), "steer", { text: "now" }], now: NOW + 1 },
      { fn: "buffer.append", args: [RUN(1), "stdout", { text: "b" }], now: NOW + 2 },
      { fn: "buffer.flush" },
      { fn: "buffer.flush" },
      { fn: "buffer.append", args: [RUN(1), "stdout", { text: "c" }], now: NOW + 3 },
      { fn: "buffer.dispose" },
    ],
  },

  // ── leases ────────────────────────────────────────────────────────
  {
    what: "leases: granted, renewed, refused while another device holds one, taken once it expires, and released",
    arrange: (r) => {
      r.base();
      r.delivery();
      r.item(1);
      r.item(2);
      r.item(3);
      r.lease(2, OTHER_DEVICE, NOW - 100, NOW + 100);
      r.lease(3, OTHER_DEVICE, NOW - 100, NOW);
    },
    calls: [
      { fn: "grantLease", args: [{ itemId: ITEM(1), deviceId: DEVICE, now: NOW, ttlMs: 60_000 }] },
      { fn: "grantLease", args: [{ itemId: ITEM(1), deviceId: DEVICE, now: NOW + 10, ttlMs: 60_000 }] },
      { fn: "grantLease", args: [{ itemId: ITEM(2), deviceId: DEVICE, now: NOW, ttlMs: 60_000 }] },
      { fn: "grantLease", args: [{ itemId: ITEM(3), deviceId: DEVICE, now: NOW, ttlMs: 60_000 }] },
      { fn: "renewLease", args: [{ itemId: ITEM(1), deviceId: DEVICE, now: NOW + 20, ttlMs: 1000 }] },
      { fn: "renewLease", args: [{ itemId: ITEM(2), deviceId: DEVICE, now: NOW, ttlMs: 1000 }] },
      { fn: "renewLease", args: [{ itemId: ITEM(1), deviceId: DEVICE, now: NOW + 1020, ttlMs: 1000 }] },
      { fn: "renewLease", args: [{ itemId: MISSING, deviceId: DEVICE, now: NOW, ttlMs: 1000 }] },
      { fn: "leaseFor", args: [ITEM(2)] },
      { fn: "leaseFor", args: [MISSING] },
      { fn: "listLeases" },
      { fn: "listExpiredLeases", args: [NOW + 100] },
      { fn: "listExpiredLeases", args: [NOW + 99] },
      { fn: "releaseLease", args: [ITEM(2), DEVICE] },
      { fn: "releaseLease", args: [ITEM(2), OTHER_DEVICE] },
      { fn: "releaseLease", args: [ITEM(2), OTHER_DEVICE] },
      { fn: "grantLease", args: [{ itemId: MISSING, deviceId: DEVICE, now: NOW, ttlMs: 1 }] },
    ],
  },
  {
    what: "a device's leases released, all of them or all but some",
    arrange: (r) => {
      r.base();
      r.delivery();
      r.item(1);
      r.item(2);
      r.item(3);
      r.item(4);
      r.lease(1, DEVICE, 1, 2);
      r.lease(2, DEVICE, 1, 2);
      r.lease(3, DEVICE, 1, 2);
      r.lease(4, OTHER_DEVICE, 1, 2);
    },
    calls: [
      { fn: "releaseDeviceLeases", args: [DEVICE, [ITEM(2), MISSING]] },
      { fn: "releaseDeviceLeases", args: [DEVICE] },
      { fn: "releaseDeviceLeases", args: [DEVICE, []] },
      { fn: "listLeases" },
    ],
  },

  // ── messages ──────────────────────────────────────────────────────
  {
    what: "inserting messages, and the ones the schema refuses",
    arrange: (r) => {
      r.base();
    },
    calls: [
      { fn: "insertMessage", args: [{ recipientId: LOCAL_PERSON_ID, source: "runtime_blocked", body: "Sign in" }] },
      {
        fn: "insertMessage",
        args: [
          {
            recipientId: ANNA,
            projectId: PROJECT,
            jobId: null,
            source: "template_conflict",
            body: "Which?",
            options: ["Keep mine", { kind: "open", label: "Open", opens: { type: "updateConflictChat", conflictId: "c1" } }],
            subject: "conflict-1",
            extra: "dropped",
          },
          NOW + 1,
          MESSAGE(7),
        ],
      },
      { fn: "insertMessage", args: [{ recipientId: LOCAL_PERSON_ID, source: "s", body: "" }] },
      { fn: "insertMessage", args: [{ recipientId: "", source: 3, body: "b", subject: "" }] },
      { fn: "insertMessage", args: [{ source: "s", body: "b" }] },
      { fn: "getMessage", args: [MESSAGE(7)] },
      { fn: "getMessage", args: [MISSING] },
    ],
  },
  {
    what: "handling, revising and resolving messages",
    arrange: (r) => {
      r.base();
      r.message(1);
      r.message(2);
      r.message(3);
      r.message(4, { source: "memory_scope", subject: "scope-a", createdAt: 41 });
      r.message(5, { source: "memory_scope", subject: "scope-a", createdAt: 39 });
      r.message(6, { source: "memory_scope", subject: "scope-b" });
      r.message(7, { handledAt: 5, handledHow: "answered", answer: "Keep mine", handledBy: '{"kind":"bogus"}', fromRecord: 1 });
      r.message(8, { handledAt: 5, handledHow: "dismissed", handledBy: '{"kind":"bogus"}' });
      r.message(9, { handledAt: 5, handledHow: "weird", options: "{}" });
    },
    calls: [
      { fn: "markMessageHandled", args: [MESSAGE(1), "answered", "Keep mine"] },
      { fn: "markMessageHandled", args: [MESSAGE(1), "dismissed"] },
      { fn: "markMessageHandled", args: [MESSAGE(2), "dismissed", "ignored", NOW + 2, { kind: "assistant", agentId: AGENT }] },
      { fn: "markMessageHandled", args: [MESSAGE(3), "resolved", "x", NOW + 3, { kind: "mcp_client" }] },
      { fn: "getMessage", args: [MESSAGE(7)] },
      { fn: "getMessage", args: [MESSAGE(8)] },
      { fn: "getMessage", args: [MESSAGE(9)] },
      { fn: "reviseOpenMessage", args: [MESSAGE(4), { body: "Revised" }] },
      { fn: "reviseOpenMessage", args: [MESSAGE(4), { body: "Again", options: null }, NOW + 4] },
      { fn: "reviseOpenMessage", args: [MESSAGE(6), { body: "With", options: ["A", "B"] }, NOW + 5] },
      { fn: "reviseOpenMessage", args: [MESSAGE(1), { body: "Too late" }] },
      { fn: "reviseOpenMessage", args: [MESSAGE(6), { body: "" }] },
      { fn: "hasMessageAbout", args: ["memory_scope", "scope-a"] },
      { fn: "hasMessageAbout", args: ["memory_scope", "scope-z"] },
      { fn: "openMessageAbout", args: ["memory_scope", "scope-a"] },
      { fn: "openMessageAbout", args: ["memory_scope", "scope-z"] },
      { fn: "markMessagesAboutResolved", args: ["memory_scope", "scope-a"], now: NOW + 6 },
      { fn: "markMessagesAboutResolved", args: ["memory_scope", "scope-a", NOW + 7] },
      { fn: "openMessageAbout", args: ["memory_scope", "scope-a"] },
    ],
  },
  {
    what: "sending messages here, to admins, to a job's owner, and their pushes",
    arrange: (r) => {
      r.base();
      r.person(ANNA, "Anna", true, 20);
      r.person(DANA, "Dana", true, 15);
      r.message(1, { source: "memory_scope", subject: "s" });
    },
    calls: [
      { fn: "sendMessage", args: [{ recipientId: LOCAL_PERSON_ID, source: "runtime_blocked", body: "Sign in" }] },
      { fn: "sendMessageHere", args: [{ source: "runtime_blocked", body: "Here" }, false], now: NOW + 1 },
      { fn: "sendMessageHere", args: [{ source: "runtime_blocked", body: "Record" }, true], now: NOW + 2 },
      { fn: "sendMessageToAdmins", args: [{ recipientId: LOCAL_PERSON_ID, source: "x", body: "To admins" }, NOW + 3, MESSAGE(8)] },
      { fn: "reviseMessage", args: [MESSAGE(1), { body: "Revised" }], now: NOW + 4 },
      { fn: "reviseMessage", args: [MISSING, { body: "Revised" }], now: NOW + 4 },
      { fn: "resolveMessage", args: [MESSAGE(1)], now: NOW + 5 },
      { fn: "resolveMessage", args: [MESSAGE(1)], now: NOW + 5 },
      { fn: "resolveMessagesAbout", args: ["memory_scope", "s"], now: NOW + 6 },
    ],
  },
  {
    what: "a job's messages go to its owner; with no admin, to the recipient",
    arrange: (r) => {
      r.base();
      r.person(ANNA, "Anna", false, 20);
      r.job(ANNA);
    },
    calls: [
      { fn: "sendMessageToAdmins", args: [{ recipientId: LOCAL_PERSON_ID, jobId: JOB, source: "job_skipped", body: "Skipped" }] },
      { fn: "sendMessageToAdmins", args: [{ recipientId: LOCAL_PERSON_ID, jobId: MISSING, source: "job_skipped", body: "No job" }], now: NOW + 1 },
      { fn: "sendMessageToAdmins", args: [{ recipientId: DANA, source: "x", body: "Nobody" }], now: NOW + 2 },
    ],
  },
  {
    what: "the sweep of handled messages: past their week, and past a hundred a person",
    arrange: (r) => {
      r.base();
      const week = 7 * 24 * 60 * 60 * 1000;
      r.message(1, { handledAt: NOW - week, handledHow: "dismissed" });
      r.message(2, { handledAt: NOW - week + 1, handledHow: "dismissed" });
      r.message(3);
      for (let n = 0; n < 102; n += 1) r.message(100 + n, { recipientId: ANNA, handledAt: NOW - 1000 + (n % 50), handledHow: "answered", answer: "x" });
      r.message(300, { recipientId: DANA, handledAt: NOW - 5, handledHow: "resolved" });
    },
    calls: [{ fn: "sweepHandledMessages", args: [] }, { fn: "sweepHandledMessages", args: [NOW + 1] }],
  },

  // ── guards ────────────────────────────────────────────────────────
  {
    what: "the guardrails with nothing saved",
    arrange: (r) => r.base(),
    calls: [{ fn: "readGuards" }],
  },
  {
    what: "the guardrails saved, with retired and unknown keys",
    arrange: (r) => {
      r.base();
      r.setting("engine.guards", { perItemAttemptLimit: 5, dailyBudgetCents: null, memoryScopeMaxEntries: 3, memoryScopeMaxChars: 4, extra: "kept", "3": "index" });
    },
    calls: [{ fn: "readGuards" }],
  },
  ...[
    ["a string", '"ab"'],
    ["an array", "[7,8]"],
    ["null", "null"],
    ["a number", "12"],
  ].map(
    ([what, text]): Case => ({
      what: `the guardrails saved as ${what}`,
      arrange: (r) => {
        r.base();
        r.settingText("engine.guards", text!);
      },
      calls: [{ fn: "readGuards" }],
    }),
  ),
];

/** Each function, as the recording names it. */
function functions(db: Db, buffer: { current: RunEventBuffer | undefined }): Record<string, (...args: never[]) => unknown> {
  const held = (): RunEventBuffer => {
    if (buffer.current === undefined) throw new Error("no buffer");
    return buffer.current;
  };
  const table: Record<string, (...args: never[]) => unknown> = {
    transitionItem: (input: Parameters<typeof transitionItem>[1]) => transitionItem(db, input),
    postComment: (input: Parameters<typeof postComment>[1]) => postComment(db, input),
    postOutputComment: (input: Parameters<typeof postOutputComment>[1]) => postOutputComment(db, input),
    getComment: (commentId: string) => getComment(db, commentId as never),
    listMentionsForComment: (commentId: string) => listMentionsForComment(db, commentId as never),
    listOpenAgentMentions: () => listOpenAgentMentions(db),
    resolveMentions: (commentId: string) => resolveMentions(db, commentId as never),
    settleMention: (input: Parameters<typeof settleMention>[1]) => settleMention(db, input),
    askAgentAbout: (commentId: string, agentId: string) => askAgentAbout(db, commentId as never, agentId as never),
    dismissOpenMentionsForComment: (commentId: string) => dismissOpenMentionsForComment(db, commentId as never),
    dismissOpenMentionForAgent: (commentId: string, agentId: string) => dismissOpenMentionForAgent(db, commentId as never, agentId as never),
    setCommentPinned: (commentId: string, pinned: boolean, options?: { staysHere?: boolean; at?: number }) => setCommentPinned(db, commentId as never, pinned, options),
    createRun: (input: Parameters<typeof createRun>[1]) => createRun(db, input),
    getRun: (runId: string) => getRun(db, runId as never),
    updateRun: (runId: string, patch: Parameters<typeof updateRun>[2]) => updateRun(db, runId as never, patch),
    attributeMirroredRun: (runId: string, agentId: string) => attributeMirroredRun(db, runId as never, agentId as never),
    activeRunForItem: (itemId: string) => activeRunForItem(db, itemId as never),
    listActiveRuns: () => listActiveRuns(db),
    markRunSynced: (runId: string, seq: number, status: string) => markRunSynced(db, runId as never, seq, status),
    runSyncBookmark: (runId: string) => runSyncBookmark(db, runId as never),
    appendRunEvent: (runId: string, type: string, payload: unknown) => appendRunEvent(db, runId as never, type, payload),
    appendRunEventAt: (runId: string, at: { seq: number; ts: number }, type: string, payload: unknown) => appendRunEventAt(db, runId as never, at, type, payload),
    appendSyncedRunEvents: (runId: string, deviceId: string, events: Parameters<typeof appendSyncedRunEvents>[3]) => appendSyncedRunEvents(db, runId as never, deviceId, events),
    highestRunEventSeq: (runId: string) => highestRunEventSeq(db, runId as never),
    listRunEvents: (runId: string) => listRunEvents(db, runId as never),
    createRunEventBuffer: (options?: Parameters<typeof createRunEventBuffer>[1]) => {
      buffer.current = createRunEventBuffer(db, options);
      return undefined;
    },
    "buffer.append": (runId: string, type: string, payload: unknown) => held().append(runId as never, type, payload),
    "buffer.flush": () => held().flush(),
    // The buffer's own interval firing once.
    "buffer.tick": () => {
      vi.runOnlyPendingTimers();
    },
    "buffer.dispose": () => {
      held().dispose();
      buffer.current = undefined;
    },
    grantLease: (input: Parameters<typeof grantLease>[1]) => grantLease(db, input),
    renewLease: (input: Parameters<typeof renewLease>[1]) => renewLease(db, input),
    releaseLease: (itemId: string, deviceId: string) => releaseLease(db, itemId as never, deviceId),
    releaseDeviceLeases: (deviceId: string, stillHeld?: string[]) => releaseDeviceLeases(db, deviceId, stillHeld as never),
    leaseFor: (itemId: string) => leaseFor(db, itemId as never),
    listLeases: () => listLeases(db),
    listExpiredLeases: (now: number) => listExpiredLeases(db, now),
    insertMessage: (input: Parameters<typeof insertMessage>[1], now?: number, messageId?: string) => insertMessage(db, input, now, messageId),
    getMessage: (messageId: string) => getMessage(db, messageId),
    markMessageHandled: (...args: Parameters<typeof markMessageHandled> extends [Db, ...infer Rest] ? Rest : never) => markMessageHandled(db, ...args),
    reviseOpenMessage: (...args: Parameters<typeof reviseOpenMessage> extends [Db, ...infer Rest] ? Rest : never) => reviseOpenMessage(db, ...args),
    hasMessageAbout: (source: string, subject: string) => hasMessageAbout(db, source, subject),
    openMessageAbout: (source: string, subject: string) => openMessageAbout(db, source, subject),
    markMessagesAboutResolved: (source: string, subject: string, now?: number) => markMessagesAboutResolved(db, source, subject, now),
    sweepHandledMessages: (now?: number) => sweepHandledMessages(db, now),
    sendMessage: (input: Parameters<typeof sendMessage>[1], now?: number) => sendMessage(db, input, now),
    sendMessageHere: (input: Parameters<typeof sendMessageHere>[1], isTheRecord: boolean, now?: number) => sendMessageHere(db, input, isTheRecord, now),
    sendMessageToAdmins: (input: Parameters<typeof sendMessageToAdmins>[1], now?: number, firstId?: string) => sendMessageToAdmins(db, input, now, firstId),
    resolveMessage: (messageId: string, now?: number) => resolveMessage(db, messageId, now),
    reviseMessage: (messageId: string, revision: Parameters<typeof reviseMessage>[2], now?: number) => reviseMessage(db, messageId, revision, now),
    resolveMessagesAbout: (source: string, subject: string, now?: number) => resolveMessagesAbout(db, source, subject, now),
    readGuards: () => readGuards(db),
  };
  return table;
}

/** Every function the store ports, each of which some case calls. */
const STORE_FUNCTIONS = [
  "transitionItem",
  "postComment",
  "postOutputComment",
  "getComment",
  "listMentionsForComment",
  "listOpenAgentMentions",
  "resolveMentions",
  "settleMention",
  "askAgentAbout",
  "dismissOpenMentionsForComment",
  "dismissOpenMentionForAgent",
  "setCommentPinned",
  "createRun",
  "getRun",
  "updateRun",
  "attributeMirroredRun",
  "activeRunForItem",
  "listActiveRuns",
  "markRunSynced",
  "runSyncBookmark",
  "appendRunEvent",
  "appendRunEventAt",
  "appendSyncedRunEvents",
  "highestRunEventSeq",
  "listRunEvents",
  "createRunEventBuffer",
  "buffer.append",
  "buffer.flush",
  "buffer.tick",
  "buffer.dispose",
  "grantLease",
  "renewLease",
  "releaseLease",
  "releaseDeviceLeases",
  "leaseFor",
  "listLeases",
  "listExpiredLeases",
  "insertMessage",
  "getMessage",
  "markMessageHandled",
  "reviseOpenMessage",
  "hasMessageAbout",
  "openMessageAbout",
  "markMessagesAboutResolved",
  "sweepHandledMessages",
  "sendMessage",
  "sendMessageHere",
  "sendMessageToAdmins",
  "resolveMessage",
  "reviseMessage",
  "resolveMessagesAbout",
  "readGuards",
];

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
const UUIDS = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/gi;

/**
 * The ids a case's calls minted renamed, in the order they first appear, to fixed ids of the same
 * shape, inside strings too, so the recording is the same on every run. An id the case arranged
 * or asked with is kept. apps/shell's replay renames on both sides alike.
 */
function steadied(calls: Recorded[], tables: Record<string, unknown[]>, after: Record<string, unknown[]>): { calls: Recorded[]; after: Record<string, unknown[]> } {
  const known = new Set<string>();
  const collect = (value: unknown): void => {
    if (typeof value === "string") known.add(value);
    else if (Array.isArray(value)) value.forEach(collect);
    else if (typeof value === "object" && value !== null) Object.values(value).forEach(collect);
  };
  collect(tables);
  for (const call of calls) collect(call.args);
  for (const text of [...known]) for (const inside of text.match(UUIDS) ?? []) known.add(inside);
  const names = new Map<string, string>();
  const name = (minted: string): string => {
    const named = names.get(minted) ?? `0000ffff-0000-7000-8000-${String(names.size + 1).padStart(12, "0")}`;
    names.set(minted, named);
    return named;
  };
  const rename = (value: unknown): unknown => {
    if (typeof value === "string") {
      if (known.has(value)) return value;
      if (UUID.test(value)) return name(value);
      return value.replace(UUIDS, (inside) => (known.has(inside) ? inside : name(inside)));
    }
    if (Array.isArray(value)) return value.map(rename);
    if (typeof value === "object" && value !== null) return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, rename(item)]));
    return value;
  };
  return {
    calls: calls.map((call) => ({ ...call, ...rename({ returned: call.returned, fired: call.fired, effects: call.effects, pushes: call.pushes }) as object }) as Recorded),
    after: rename(after) as Record<string, unknown[]>,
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
  recordedCase.arrange(rows(db));
  db.run(sql`PRAGMA foreign_keys = ON`);
  const tables = snapshot(db);

  const heard: { fired: unknown[]; effects: unknown[]; pushes: unknown[] } = { fired: [], effects: [], pushes: [] };
  const stops = [
    onCommentPosted(db, (comment, context) => heard.fired.push({ bus: "commentPosted", comment, context })),
    onCommentPinned(db, (pinned) => heard.fired.push({ bus: "commentPinned", pinned })),
    onCommentsRemoved(db, (itemId) => heard.fired.push({ bus: "commentsRemoved", itemId })),
    onMentionSettled(db, (settled) => heard.fired.push({ bus: "mentionSettled", settled })),
    onTransitionApplied(db, (transition) => heard.fired.push({ bus: "transitionApplied", transition })),
    observeShellEffects(db, new Set(), (effect) => heard.effects.push(effect)),
    onPush("messages:changed", (payload) => heard.pushes.push({ channel: "messages:changed", payload })),
    ...(recordedCase.replica === true ? [markReplica(db, () => true)] : []),
  ];

  const buffer: { current: RunEventBuffer | undefined } = { current: undefined };
  const table = functions(db, buffer);
  const calls: Recorded[] = [];
  vi.useFakeTimers({ toFake: ["Date", "setInterval", "clearInterval"], now: NOW });
  try {
    for (const call of recordedCase.calls) {
      const now = call.now ?? NOW;
      vi.setSystemTime(now);
      const args = call.args ?? [];
      const fn = table[call.fn];
      if (fn === undefined) throw new Error(`no function ${call.fn}`);
      heard.fired = [];
      heard.effects = [];
      heard.pushes = [];
      const recorded: Recorded = { fn: call.fn, args, now, fired: [], effects: [], pushes: [] };
      if (call.held === true) recorded.held = true;
      try {
        const invoke = (): unknown => (fn as (...rest: unknown[]) => unknown)(...(structuredClone(args) as unknown[]));
        const returned = call.held === true ? withEventsHeld(db, invoke) : invoke();
        if (returned === undefined) recorded.undefined = true;
        else recorded.returned = JSON.parse(JSON.stringify(returned)) as unknown;
      } catch (error) {
        recorded.threw = error instanceof Error ? error.message : String(error);
      }
      recorded.fired = heard.fired;
      recorded.effects = heard.effects;
      recorded.pushes = heard.pushes;
      calls.push(recorded);
    }
  } finally {
    vi.clearAllTimers();
    vi.useRealTimers();
    for (const stop of stops) stop();
  }
  const steady = steadied(calls, tables, snapshot(db));
  return {
    what: recordedCase.what,
    ...(recordedCase.replica === true ? { replica: true } : {}),
    tables,
    calls: steady.calls,
    after: steady.after,
  };
}

it("records what each of the store's functions does, as eo-store must", () => {
  const cases = CASES.map((recordedCase) => record(handle.db, recordedCase));
  // Every function the store ports is called by some case, and nothing else is.
  const called = new Set(CASES.flatMap((recordedCase) => recordedCase.calls.map((call) => call.fn)));
  expect([...called].sort()).toEqual([...STORE_FUNCTIONS].sort());
  holdTo("ported-store.json", { functions: STORE_FUNCTIONS, tables: TABLES, cases });
});
