import { LOCAL_PERSON_ID, notADesktopRefusal } from "@eo/core";
import { sql } from "drizzle-orm";
import { afterAll, beforeAll, expect, it, vi } from "vitest";
import type { Db, DbHandle } from "../db/client.js";
import { onCommentPinned, onCommentPosted, onCommentsRemoved, onMentionSettled } from "../db/commentEvents.js";
import { onTransitionApplied } from "../db/transitionEvents.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import { createServerClient } from "../managed/serverClient.js";
import { MessageRefusal } from "../messages/messages.js";
import { drainToRecord, mirrorRecordComment, type DrainOptions } from "../record/drain.js";
import { createLocalRecord } from "../record/localRecord.js";
import { createRemoteRecord, type RemoteRecord } from "../record/remoteRecord.js";
import type { RecordAttachmentStore } from "../record/serveRecord.js";
import { holdTo } from "../testing/portedRecorder.js";
import { askedOf, beginRecording, endRecording, inUnported, json, recordTransactions, steadied, type Answer, type Asked } from "../testing/unportedRecorder.js";

/**
 * W7d S12a (rust/W7D.md): the record when it lives on somebody else's machine
 * (`record/remoteRecord.ts`), the HTTP client it reaches it through (`managed/serverClient.ts`)
 * and the drain (`record/drain.ts`), recorded function by function for
 * rust/eo-core/src/core/record (`remote_record.rs`, `drain.rs`) into `ported-remote-record.json`
 * and replayed by `apps/shell/tests/ported/remote_record.rs`.
 *
 * HTTP is a table. Each case answers the record's channels with canned replies through the
 * client's `fetch`, and every exchange is written down: the request as the client made it (its
 * method, URL, headers and body) and the reply (a status and the body's text, a socket that
 * failed, or a record that never answers, met by the client's own timeout under fake timers).
 * The Rust replay serves the same replies from a loopback server, in order, to its reqwest client,
 * and holds every request it receives to the recorded one.
 *
 * As the other per-function recordings: each call records its arguments, what it returned or
 * threw, every question it asked of a function not ported yet (`testing/unportedRecorder.ts`),
 * the callbacks it called (`onSyncChange`, `onSignedOut`, `onChange`, `onRunEvents`, the
 * attachment store) in the same list, what it pushed, and what the store's writes announced; and
 * the rows the store writes afterwards. The unported writers whose rows the store's own reads
 * would see (an item, an assignee, a run's agent or bookmark, a transcript line) are answered by
 * the cases, so the rows the store reads stay the same on both sides.
 */

const { wrap } = vi.hoisted(() => ({
  wrap: async (importOriginal: () => Promise<object>) => (await import("../testing/unportedRecorder.js")).wrapModule(await importOriginal()),
}));
vi.mock("../db/repos/index.js", async (importOriginal) => wrap(importOriginal));
vi.mock("../db/repos/agentsRepo.js", async (importOriginal) => wrap(importOriginal));
vi.mock("../db/repos/commentsRepo.js", async (importOriginal) => wrap(importOriginal));
vi.mock("../db/repos/itemsRepo.js", async (importOriginal) => wrap(importOriginal));
vi.mock("../db/repos/itemTypesRepo.js", async (importOriginal) => wrap(importOriginal));
vi.mock("../db/repos/replicaRepo.js", async (importOriginal) => wrap(importOriginal));
vi.mock("../db/repos/messagesRepo.js", async (importOriginal) => wrap(importOriginal));
vi.mock("../db/repos/runsRepo.js", async (importOriginal) => wrap(importOriginal));
vi.mock("../db/repos/runEventsRepo.js", async (importOriginal) => wrap(importOriginal));
vi.mock("../db/repos/transitionsRepo.js", async (importOriginal) => wrap(importOriginal));
vi.mock("../db/repos/settingsRepo.js", async (importOriginal) => wrap(importOriginal));
vi.mock("../db/repos/projectsRepo.js", async (importOriginal) => wrap(importOriginal));
vi.mock("../db/repos/projectMoveRepo.js", async (importOriginal) => wrap(importOriginal));
vi.mock("../db/repos/pipelineStepsRepo.js", async (importOriginal) => wrap(importOriginal));
vi.mock("../db/repos/publishedSectionsRepo.js", async (importOriginal) => wrap(importOriginal));
vi.mock("../db/repos/attachmentsRepo.js", async (importOriginal) => wrap(importOriginal));
vi.mock("../db/repos/recordPendingRepo.js", async (importOriginal) => wrap(importOriginal));
vi.mock("../db/repos/recordBackfillsRepo.js", async (importOriginal) => wrap(importOriginal));
vi.mock("../db/repos/recordCommandsRepo.js", async (importOriginal) => wrap(importOriginal));
vi.mock("../db/repos/agentAttachmentsRepo.js", async (importOriginal) => wrap(importOriginal));
vi.mock("../db/repos/itemWatchesRepo.js", async (importOriginal) => wrap(importOriginal));
vi.mock("../db/repos/memoriesRepo.js", async (importOriginal) => wrap(importOriginal));
vi.mock("../db/repos/skillsRepo.js", async (importOriginal) => wrap(importOriginal));
vi.mock("../ipc/itemTypeCommands.js", async (importOriginal) => wrap(importOriginal));
vi.mock("../roles/assist.js", async (importOriginal) => wrap(importOriginal));
vi.mock("../messages/messages.js", async (importOriginal) => wrap(importOriginal));
vi.mock("../record/stepAgentsHere.js", async (importOriginal) => wrap(importOriginal));
vi.mock("../record/syncStatus.js", async (importOriginal) => wrap(importOriginal));
vi.mock("../record/memoryReplica.js", async (importOriginal) => wrap(importOriginal));
vi.mock("../record/stepAuthority.js", async (importOriginal) => wrap(importOriginal));
vi.mock("../identity/viewer.js", async (importOriginal) => wrap(importOriginal));
vi.mock("../gallery/templateUpdates.js", async (importOriginal) => wrap(importOriginal));
vi.mock("../managed/configuration.js", async (importOriginal) => wrap(importOriginal));
vi.mock("../skills/heldSkills.js", async (importOriginal) => wrap(importOriginal));

/** What `emitPush` was asked while a call was being recorded (outside an unported function). */
const pushed = vi.hoisted(() => ({ on: false, list: [] as { channel: string; payload: unknown }[] }));
vi.mock("../ipc/push.js", async (importOriginal) => {
  const original = await importOriginal<typeof import("../ipc/push.js")>();
  return {
    ...original,
    emitPush: (channel: string, payload: unknown) => {
      if (pushed.on && !inUnported()) pushed.list.push({ channel, payload: JSON.parse(JSON.stringify(payload ?? null)) as unknown });
    },
  };
});

const NOW = 1_750_000_000_000;
const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;

/** The record's address in every case; the Rust replay serves it on a loopback port of its own. */
const ADDRESS = "http://127.0.0.1:4555";
const DEVICE = "device-laptop";
const TOKEN = "device-token-1";

const PROJECT = id(0x91);
const TYPE = id(0x71);
const PIPE = id(0x50);
const PIPE2 = id(0x55);
const S_ELSE = id(0x65);
const S_TODO = id(0x61);
const S_DOING = id(0x62);
const S_DONE = id(0x63);
const AGENT = id(0xe1);
const GONE_AGENT = id(0xe9);
const PERSON = id(0xd1);
const ITEM = (n: number): string => id(0x1000 + n);
const COMMENT = (n: number): string => id(0x2000 + n);
const RUN = (n: number): string => id(0x4000 + n);
const FILE = (n: number): string => id(0x6000 + n);
const MISSING = id(0xfff);

/** Every table the functions, and what they post through, read and write. */
const TABLES = [
  "app_settings",
  "people",
  "projects",
  "item_types",
  "agents",
  "pipelines",
  "pipeline_steps",
  "items",
  "transitions",
  "comments",
  "comment_mentions",
  "attachments",
  "runs",
  "run_events",
  "messages",
  "record_commands",
  "record_pending",
  "record_backfills",
];

/** What the functions write through the store, held to the TypeScript's rows. */
const WRITTEN = ["items", "transitions", "comments", "comment_mentions", "runs", "run_events"];

type Rows = ReturnType<typeof rows>;

function rows(db: Db) {
  return {
    base(): void {
      db.run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${LOCAL_PERSON_ID}, 'You', 1, 0)`);
      db.run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${PERSON}, 'Dana', 1, 0)`);
      db.run(sql`INSERT INTO projects (id, name, key_prefix, managed_at, created_at, updated_at) VALUES (${PROJECT}, 'Shop', 'SHOP', 10, 1, 1)`);
      db.run(
        sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at)
            VALUES (${TYPE}, ${PROJECT}, 'developer', 'story', 'Story', 'Stories', 0, '[]', '{}', 1)`,
      );
      db.run(sql`INSERT INTO pipelines (id, project_id, name, created_at, updated_at) VALUES (${PIPE}, ${PROJECT}, 'Delivery', 1, 1)`);
      for (const [stepId, position, name, type, terminal] of [
        [S_TODO, 0, "To do", "user", 0],
        [S_DOING, 1, "Doing", "agent", 0],
        [S_DONE, 2, "Done", "user", 1],
      ] as const) {
        db.run(sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, is_terminal) VALUES (${stepId}, ${PIPE}, ${position}, ${name}, ${type}, ${terminal})`);
      }
      db.run(sql`INSERT INTO pipelines (id, project_id, name, created_at, updated_at) VALUES (${PIPE2}, ${PROJECT}, 'Support', 1, 1)`);
      db.run(sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, is_terminal) VALUES (${S_ELSE}, ${PIPE2}, 0, 'Triage', 'user', 0)`);
      db.run(
        sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, updated_at) VALUES (${AGENT}, 'Implementer', 'implementer', 'test', 'm', 'x', '{}', 1, 0)`,
      );
      this.item(1, S_TODO);
      this.item(2, S_DOING);
    },
    item(n: number, stepId: string): void {
      db.run(
        sql`INSERT INTO items (id, key, type_id, title, body, project_id, spec, pipeline_id, step_id, created_at, updated_at)
            VALUES (${ITEM(n)}, ${`SHOP-${n}`}, ${TYPE}, ${`Fix the login ${n}`}, 'Body', ${PROJECT}, '{}', ${PIPE}, ${stepId}, 20, 20)`,
      );
    },
    comment(n: number, itemN: number, fields: { pinned?: boolean; authorType?: string } = {}): void {
      db.run(
        sql`INSERT INTO comments (id, item_id, author_type, author_id, run_id, body, kind, attachments, pinned, created_at)
            VALUES (${COMMENT(n)}, ${ITEM(itemN)}, ${fields.authorType ?? "human"}, ${null}, ${null},
                    ${`Comment ${n}`}, 'note', '[]', ${fields.pinned === true ? 1 : 0}, ${30 + n})`,
      );
    },
    run(n: number, itemN: number, fields: { status?: string; syncedSeq?: number; syncedStatus?: string | null; updatedAt?: number } = {}): void {
      db.run(
        sql`INSERT INTO runs (id, item_id, agent_id, action, step_id, status, started_at, ended_at, attempt, synced_seq, synced_status, updated_at)
            VALUES (${RUN(n)}, ${ITEM(itemN)}, ${AGENT}, 'implement', ${S_DOING}, ${fields.status ?? "succeeded"}, 40, 60, 1,
                    ${fields.syncedSeq ?? -1}, ${fields.syncedStatus === undefined ? null : fields.syncedStatus}, ${fields.updatedAt ?? 60})`,
      );
    },
    events(runN: number, count: number, deviceId: string | null = null): void {
      for (let seq = 0; seq < count; seq++) {
        db.run(sql`INSERT INTO run_events (run_id, seq, ts, type, payload, device_id) VALUES (${RUN(runN)}, ${seq}, ${50 + seq}, 'text', ${JSON.stringify({ text: `line ${seq}` })}, ${deviceId})`);
      }
    },
    attachment(n: number, itemN: number, commentN: number | null): void {
      db.run(
        sql`INSERT INTO attachments (id, item_id, comment_id, name, mime_type, size, storage_path, managed, created_at)
            VALUES (${FILE(n)}, ${ITEM(itemN)}, ${commentN === null ? null : COMMENT(commentN)}, ${`file-${n}.txt`}, 'text/plain', 5, ${`files/${n}`}, 1, 9)`,
      );
    },
    pending(kind: string, key: string, payload: unknown, waitingFor: string, attempts = 0): void {
      db.run(
        sql`INSERT INTO record_pending (id, kind, payload, waiting_for, created_at, attempts) VALUES (${`${kind}:${key}`}, ${kind}, ${JSON.stringify(payload)}, ${waitingFor}, 5, ${attempts})`,
      );
    },
    backfill(projectId: string, cursors: unknown): void {
      db.run(sql`INSERT INTO record_backfills (project_id, cursors, created_at, done_at) VALUES (${projectId}, ${JSON.stringify(cursors)}, 5, ${null})`);
    },
    setting(key: string, value: unknown): void {
      db.run(sql`INSERT OR REPLACE INTO app_settings (key, value, updated_at) VALUES (${key}, ${JSON.stringify(value)}, 0)`);
    },
  };
}

// ── The record's answers ────────────────────────────────────────────

/** A reply to one request: data in the contract's envelope, a refusal in it, a raw status and text, a socket that failed, or nothing at all. */
type Reply = { data: unknown } | { refuse: string } | { status: number; text: string } | { fails: true } | { hangs: true };
type Replies = (channel: string, payload: Record<string, unknown>) => Reply;

const START = {
  items: { ts: 0, id: "" },
  transitions: { ts: 0, id: "" },
  comments: { ts: 0, id: "" },
  runs: { ts: 0, id: "" },
  runEvents: { ts: 0, runId: "", seq: -1 },
  attachments: { ts: 0, id: "" },
  attachmentRemovals: { ts: 0, id: "" },
  projects: { ts: 0, id: "" },
  itemTypes: { ts: 0, id: "" },
  pipelines: { ts: 0, id: "" },
  agents: { ts: 0, id: "" },
  publishedSections: { ts: 0, id: "" },
  pins: { ts: 0, id: "" },
  mentions: { ts: 0, id: "" },
  watches: { ts: 0, id: "" },
  memories: { ts: 0, id: "" },
  skills: { ts: 0, id: "" },
};
const AFTER = { ...START, items: { ts: 900, id: ITEM(9) }, comments: { ts: 901, id: COMMENT(9) } };

const EMPTY_CHANGES = {
  cursors: AFTER,
  more: false,
  items: [],
  transitions: [],
  comments: [],
  runs: [],
  runEvents: [],
  attachments: [],
  attachmentRemovals: [],
  projects: [],
  itemTypes: [],
  pipelines: [],
  agents: [],
  publishedSections: [],
  pins: [],
  mentions: [],
  watches: [],
  memories: [],
  skills: [],
};

const applied = (commandId: unknown, fields: Record<string, unknown> = {}) => ({
  id: commandId,
  applied: true,
  superseded: null,
  notPermitted: null,
  heldBy: null,
  holder: null,
  problem: null,
  ...fields,
});

/** The record a drain talks to: every command applied, nothing to pull, no messages. */
function org(overrides: Record<string, (payload: Record<string, unknown>) => Reply> = {}): Replies {
  return (channel, payload) => {
    const own = overrides[channel];
    if (own !== undefined) return own(payload);
    if (channel === "record:apply") return { data: { results: (payload["commands"] as { id: string }[]).map((command) => applied(command.id)) } };
    if (channel === "record:changes") return { data: EMPTY_CHANGES };
    if (channel === "record:messages") return { data: { messages: [], cursor: { ts: 7, id: "m-7" }, more: false, open: [] } };
    return { refuse: `EO has no channel called "${channel}".` };
  };
}

/** One page after another, the last repeated. */
function pages(...replies: Reply[]): () => Reply {
  let at = 0;
  return () => replies[Math.min(at++, replies.length - 1)]!;
}

// ── The queue, as a case holds it ───────────────────────────────────

interface Queued {
  id: string;
  itemId: string;
  command: Record<string, unknown>;
}

/** `recordCommandsRepo`'s queue over a list the case gives, so a case need not write schema-valid rows. */
function queue(entries: Queued[], unreadable: { id: string; itemId: string | null }[] = []): Record<string, Answer> {
  const held = [...entries];
  const bad = [...unreadable];
  return {
    unreadableCommandIds: () => bad.map((one) => one.id),
    itemOfCommand: (commandId: string) => bad.find((one) => one.id === commandId)?.itemId ?? held.find((one) => one.id === commandId)?.itemId ?? null,
    pendingCommands: (limit: number) => held.slice(0, limit),
    forgetCommands: (ids: string[]) => {
      for (const one of ids) {
        const at = held.findIndex((entry) => entry.id === one);
        if (at !== -1) held.splice(at, 1);
        const unread = bad.findIndex((entry) => entry.id === one);
        if (unread !== -1) bad.splice(unread, 1);
      }
      return undefined;
    },
    recordSendFailure: () => undefined,
    hasQueuedWatch: (itemId: string, stepId: string) => held.some((entry) => entry.command["kind"] === "watch" && entry.itemId === itemId && entry.command["stepId"] === stepId),
  };
}

const transitionCommand = (n: number, itemN: number, toStepId: string, fields: Record<string, unknown> = {}) => ({
  kind: "transition",
  id: id(0xa000 + n),
  itemId: ITEM(itemN),
  toStepId,
  actor: "human",
  reason: null,
  runId: null,
  ...fields,
});
const commentCommand = (n: number, itemN: number, fields: Record<string, unknown> = {}) => ({
  kind: "comment",
  id: id(0xb000 + n),
  commentId: COMMENT(n),
  itemId: ITEM(itemN),
  authorType: "human",
  authorId: null,
  body: `Said ${n}`,
  kindOfComment: "note",
  options: null,
  runId: null,
  parentId: null,
  createdAt: 70 + n,
  mentions: [],
  pinned: false,
  attachments: [],
  ...fields,
});
const queued = (command: Record<string, unknown>, itemN: number): Queued => ({ id: `q-${String(command["id"])}`, itemId: ITEM(itemN), command });

// ── What the replica's unported writers answer ──────────────────────

/** The writers whose rows the store's own reads would see, answered so both sides read the same rows. */
const REPLICA: Record<string, Answer> = {
  upsertReplicaItem: () => "written",
  setReplicaAssignee: () => undefined,
  markRunSynced: () => undefined,
  attributeMirroredRun: () => true,
  appendSyncedRunEvents: (_runId: string, _deviceId: string, events: unknown[]) => events.length,
  upsertReplicaItemType: () => undefined,
  upsertReplicaPipeline: () => undefined,
  publishSection: () => undefined,
  applySectionDocument: () => 0,
  upsertReplicaProjectAgent: () => "written",
  insertAttachments: () => undefined,
  removeItemAttachment: () => undefined,
  noteAttachmentRemoved: () => undefined,
  forgetAttachmentRemoval: () => undefined,
  upsertReplicaSkill: () => ({ ok: true }),
  holdSkillCopy: () => undefined,
  getSkill: () => undefined,
  mirrorItemWatch: () => undefined,
  memoryWaitingFor: () => null,
  writeArrivedMemory: () => undefined,
  copyRecordMemories: () => undefined,
  upsertReplicaMessage: () => "written",
  attachArrivedTools: () => ({ missing: 0, missingMcpServerIds: [], missingSkillIds: [] }),
  retireObsoleteHold: () => undefined,
  noticeMissingStepAgents: () => false,
  recordAssistBoard: () => undefined,
  itemTypeViewOf: (typeId: string) => ({ id: typeId, label: "Case", fields: [] }),
};

// ── The cases ───────────────────────────────────────────────────────

interface Call {
  fn: string;
  args?: unknown[];
  now?: number;
  answers?: Record<string, Answer>;
  replies?: Replies;
}

interface Case {
  what: string;
  arrange: (rows: Rows) => void;
  /** False: the desktop is signed out, and the record's transport is null. */
  signedIn?: boolean;
  answers?: Record<string, Answer>;
  replies?: Replies;
  /** The attachment store's files, by path, as base64; null for one it does not hold. */
  files?: Record<string, string | null>;
  calls: Call[];
}

const ok = (data: unknown): Replies => () => ({ data });
const refuse = (message: string): Replies => () => ({ refuse: message });
const fails: Replies = () => ({ fails: true });
const hangsReply: Replies = () => ({ hangs: true });

const offer = (itemN: number, agentId: string | null, fields: Record<string, unknown> = {}) => ({
  itemId: itemN === 0 ? MISSING : ITEM(itemN),
  stepId: S_DOING,
  action: "implement",
  agentId,
  ...(agentId === GONE_AGENT ? { agentName: "Reviewer", agentKind: "reviewer" } : {}),
  lease: { itemId: itemN === 0 ? MISSING : ITEM(itemN), deviceId: DEVICE, grantedAt: NOW, expiresAt: NOW + 300_000 },
  ...fields,
});

const recordComment = (n: number, itemN: number, fields: Record<string, unknown> = {}) => commentCommand(n, itemN, fields);

const CASES: Case[] = [
  {
    what: "the client: a request as fetch sends it, and each way it fails",
    arrange: (r) => r.base(),
    calls: [
      { fn: "request", args: [{ address: ADDRESS, token: TOKEN }, "record:spend", { personId: PERSON, since: 5 }], replies: ok({ spentCents: 12 }) },
      { fn: "request", args: [{ address: ` ${ADDRESS}// `, token: null }, "record:work", { deviceId: DEVICE, capacity: 1, blockedRuntimes: [] }], replies: ok({ offers: [] }) },
      { fn: "request", args: [{ address: ADDRESS, token: TOKEN }, "record:spend", { personId: PERSON, since: 5 }], replies: refuse("You may not ask that.") },
      {
        fn: "request",
        args: [{ address: ADDRESS, token: TOKEN }, "record:renew", { deviceId: DEVICE, itemIds: [], releaseOthers: false }],
        replies: () => ({ status: 401, text: JSON.stringify({ ok: false, error: { message: "Sign in again, or ask your admin whether this device was revoked." } }) }),
      },
      { fn: "request", args: [{ address: ADDRESS, token: null }, "record:renew", { deviceId: DEVICE, itemIds: [], releaseOthers: false }], replies: () => ({ status: 401, text: "{}" }) },
      { fn: "request", args: [{ address: ADDRESS, token: TOKEN }, "record:spend", { personId: PERSON, since: 5 }], replies: () => ({ status: 502, text: "<html>Bad gateway</html>" }) },
      { fn: "request", args: [{ address: ADDRESS, token: TOKEN }, "record:spend", { personId: PERSON, since: 5 }], replies: () => ({ status: 403, text: JSON.stringify({ ok: false, error: { message: "Not an admin." } }) }) },
      { fn: "request", args: [{ address: ADDRESS, token: TOKEN }, "record:spend", { personId: PERSON, since: 5 }], replies: () => ({ status: 500, text: JSON.stringify({ error: { message: "" } }) }) },
      { fn: "request", args: [{ address: ADDRESS, token: TOKEN }, "record:spend", { personId: PERSON, since: 5 }], replies: () => ({ status: 201, text: JSON.stringify({ ok: true, data: { spentCents: 3 } }) }) },
      { fn: "request", args: [{ address: ADDRESS, token: TOKEN }, "record:spend", { personId: PERSON, since: 5 }], replies: fails },
      { fn: "request", args: [{ address: ADDRESS, token: TOKEN }, "record:spend", { personId: PERSON, since: 5 }], replies: hangsReply },
      { fn: "request", args: [{ address: "http://record.example.com", token: TOKEN }, "record:spend", { personId: PERSON, since: 5 }] },
      { fn: "request", args: [{ address: "record.example.com", token: TOKEN }, "record:spend", { personId: PERSON, since: 5 }] },
      { fn: "request", args: [{ address: ADDRESS, token: TOKEN }, "session:status", {}] },
      { fn: "request", args: [{ address: ADDRESS, token: TOKEN }, "record:sendMessage", { deviceId: DEVICE, message: { subject: "Ünïcode — “quoted”   \u0007", body: "a\nb\t\\" } }], replies: ok({ problem: null, mine: [] }) },
    ],
  },
  {
    what: "asking marks the link: reached, refused, unreachable, and signed out",
    arrange: (r) => {
      r.base();
      r.setting("record.offlineSince", NOW - 60_000);
      r.setting("record.offlineProblem", "EO could not reach it.");
    },
    calls: [
      { fn: "ask", args: ["record:spend", { personId: PERSON, since: 5 }], replies: ok({ spentCents: 4 }) },
      { fn: "ask", args: ["record:spend", { personId: PERSON, since: 5 }], replies: ok({ spentCents: 4 }) },
      { fn: "ask", args: ["record:spend", { personId: PERSON, since: 5 }], replies: refuse("Not yours.") },
      { fn: "ask", args: ["record:spend", { personId: PERSON, since: 5 }], replies: fails },
      { fn: "ask", args: ["record:spend", { personId: PERSON, since: 5 }], replies: () => ({ status: 503, text: JSON.stringify({ ok: false, error: { message: "EO could not reach the database." } }) }) },
      { fn: "ask", args: ["record:spend", { personId: PERSON, since: 5 }], replies: () => ({ status: 200, text: JSON.stringify({ ok: true }) }) },
      { fn: "linked" },
      { fn: "sessionAsk", args: ["record:messages", { deviceId: DEVICE, cursor: { ts: 0, id: "" }, limit: 5 }], replies: ok({ messages: [], cursor: { ts: 0, id: "" }, more: false, open: [] }) },
      { fn: "ask", args: ["record:spend", { personId: PERSON, since: 5 }], replies: hangsReply },
    ],
  },
  {
    what: "a signed-out desktop asks nothing and is offered nothing",
    arrange: (r) => r.base(),
    signedIn: false,
    calls: [
      { fn: "ask", args: ["record:spend", { personId: PERSON, since: 5 }] },
      { fn: "linked" },
      { fn: "sessionAsk", args: ["record:messages", { deviceId: DEVICE, cursor: { ts: 0, id: "" }, limit: 5 }] },
      { fn: "offerWork", args: [{ deviceId: DEVICE, capacity: 1, tickInput: {} }] },
      { fn: "personSpendToday", args: [PERSON, 5] },
      { fn: "drainToRecord", args: [{}] },
    ],
  },
  {
    what: "offers resolved against the replica, and the leases asked of the record",
    arrange: (r) => r.base(),
    calls: [
      { fn: "offerWork", args: [{ deviceId: DEVICE, capacity: null, tickInput: {} }] },
      {
        fn: "offerWork",
        args: [{ deviceId: DEVICE, capacity: 0, tickInput: {}, blockedRuntimes: ["codex"] }],
        replies: ok({ offers: [offer(1, AGENT), offer(0, AGENT), offer(2, GONE_AGENT), offer(2, null, { action: "builtin", stepId: S_TODO })] }),
      },
      { fn: "offerWork", args: [{ deviceId: DEVICE, capacity: 2, tickInput: {} }], replies: ok({ offers: [offer(2, GONE_AGENT)] }) },
      { fn: "offerWork", args: [{ deviceId: DEVICE, capacity: 2, tickInput: {} }], replies: fails },
      { fn: "personSpendToday", args: [PERSON, NOW - 1000], replies: ok({ spentCents: 250 }) },
      { fn: "personSpendToday", args: [PERSON, NOW - 1000], replies: refuse("No.") },
      {
        fn: "renewClaims",
        args: [DEVICE, [ITEM(1), ITEM(2)]],
        replies: ok({ held: [{ itemId: ITEM(1), deviceId: DEVICE, grantedAt: NOW, expiresAt: NOW + 1, extra: true }], released: [] }),
      },
      { fn: "renewClaims", args: [DEVICE, [ITEM(1)]], replies: fails },
      { fn: "releaseLease", args: [{ itemId: ITEM(1), deviceId: DEVICE, grantedAt: NOW, expiresAt: NOW + 1 }], replies: ok({ released: true }) },
      { fn: "releaseLeasesOf", args: [DEVICE, [ITEM(2)]], replies: ok({ held: [], released: [{ itemId: ITEM(1), deviceId: DEVICE, grantedAt: NOW, expiresAt: NOW + 1 }] }) },
      { fn: "releaseLeasesOf", args: [DEVICE], replies: refuse("Unknown device.") },
    ],
  },
  {
    what: "a module's creation, asked of the record and never done here",
    arrange: (r) => {
      r.base();
      r.run(1, 1);
    },
    calls: [
      { fn: "createItemFromModule", args: [{ item: { id: ITEM(1), key: "SHOP-1" }, module: { id: "mod-1" }, runId: null, creation: { title: "New" }, atCap: false }] },
      { fn: "createItemFromModule", args: [{ item: { id: ITEM(1), key: "SHOP-1" }, module: { id: "mod-1" }, runId: MISSING, creation: { title: "New" }, atCap: false }] },
      {
        fn: "createItemFromModule",
        args: [{ item: { id: ITEM(1), key: "SHOP-1" }, module: { id: "mod-1" }, runId: RUN(1), creation: { title: "New" }, atCap: true }],
        replies: ok({ created: true, itemId: ITEM(7), key: "SHOP-7" }),
      },
      { fn: "createItemFromModule", args: [{ item: { id: ITEM(1), key: "SHOP-1" }, module: { id: "mod-1" }, runId: RUN(1), creation: { title: "New" }, atCap: false }], replies: fails },
      { fn: "createItemFromModule", args: [{ item: { id: ITEM(1), key: "SHOP-1" }, module: { id: "mod-1" }, runId: RUN(1), creation: { title: "New" }, atCap: false }], replies: refuse("At its cap.") },
    ],
  },
  {
    what: "what an item waits for, changed by the record and written here at once",
    arrange: (r) => r.base(),
    calls: [
      { fn: "changeDependencies", args: [{ itemId: ITEM(1), add: [{ itemId: ITEM(2) }], remove: [], by: "human" }], replies: fails },
      { fn: "changeDependencies", args: [{ itemId: MISSING, add: [], remove: [ITEM(2)], update: [], by: "human", why: "no longer" }], replies: refuse("A cycle.") },
      { fn: "changeDependencies", args: [{ itemId: ITEM(1), add: [], remove: [], by: "human" }], replies: ok({ changed: false, problem: null }) },
      { fn: "changeDependencies", args: [{ itemId: ITEM(1), add: [], remove: [], by: "human" }], replies: ok({ changed: false, problem: "That would be a cycle." }) },
      {
        fn: "changeDependencies",
        args: [{ itemId: ITEM(1), add: [{ itemId: ITEM(2) }], remove: [], by: "human" }],
        replies: ok({
          changed: true,
          item: { id: ITEM(1), key: "SHOP-1" },
          comment: recordComment(5, 1, { authorType: "engine", kindOfComment: "note", body: "Now waits for SHOP-2." }),
          dependencies: { added: ["SHOP-2"], removed: [], updated: [], stillWaitsFor: ["SHOP-2"], freed: false },
          problem: null,
        }),
      },
      {
        fn: "changeDependencies",
        args: [{ itemId: ITEM(1), add: [], remove: [ITEM(2)], by: "human" }],
        replies: ok({
          changed: true,
          item: null,
          comment: recordComment(5, 1, { authorType: "engine", body: "Said again." }),
          dependencies: { added: [], removed: ["SHOP-2"], stillWaitsFor: [], freed: true },
          problem: null,
        }),
      },
      { fn: "changeDependencies", args: [{ itemId: ITEM(1), add: [], remove: [], by: "human" }], replies: ok({ changed: true, item: null, comment: null, dependencies: null, problem: null }) },
    ],
  },
  {
    what: "an item type, judged and written by the record",
    arrange: (r) => r.base(),
    calls: [
      { fn: "updateItemType", args: [{ id: TYPE, label: "Case" }], replies: fails },
      { fn: "updateItemType", args: [{ id: MISSING, label: "Case" }], replies: refuse("Not yours.") },
      { fn: "updateItemType", args: [{ id: TYPE, label: "Case" }], replies: ok({ type: null, problem: "A slug is taken." }) },
      { fn: "updateItemType", args: [{ id: TYPE, label: "Case" }], replies: ok({ type: null }) },
      { fn: "updateItemType", args: [{ id: TYPE, label: "Case", deviceId: "spoofed" }], replies: ok({ type: { id: TYPE, label: "Case" }, problem: null }) },
    ],
  },
  {
    what: "messages sent and pressed on the record",
    arrange: (r) => r.base(),
    answers: {
      upsertReplicaMessage: (message: { id: string }) => (message.id === "m-2" ? "waiting" : "written"),
      openMessageOf: (messageId: string) => {
        if (messageId === "m-mine") return { id: "m-mine" };
        throw new MessageRefusal("That message is not one of yours, or it has been deleted.");
      },
      forgetMessage: (messageId: string) => messageId === "m-mine",
    },
    calls: [
      { fn: "sendMessage", args: [{ projectId: PROJECT, subject: "S" }], replies: fails },
      { fn: "sendMessage", args: [{ projectId: PROJECT, subject: "S" }], replies: refuse("No admins.") },
      { fn: "sendMessage", args: [{ projectId: PROJECT, subject: "S" }], replies: ok({ problem: "Nobody to tell.", mine: [] }) },
      { fn: "sendMessage", args: [{ projectId: PROJECT, subject: "S" }], replies: ok({ problem: null, mine: [{ id: "m-1" }, { id: "m-2" }] }) },
      { fn: "sendMessage", args: [{ projectId: PROJECT, subject: "S" }], replies: ok({ problem: null, mine: [{ id: "m-2" }] }) },
      { fn: "handleMessage", args: [{ messageId: "m-other", how: "answered", answer: "Yes" }] },
      { fn: "handleMessage", args: [{ messageId: "m-mine", how: "answered", answer: "Yes", actingDeviceId: DEVICE }], replies: ok({ message: { id: "m-mine", handledAt: NOW }, problem: null }) },
      { fn: "handleMessage", args: [{ messageId: "m-mine", how: "dismissed", by: { kind: "person" } }], replies: ok({ message: null, problem: null }) },
      { fn: "handleMessage", args: [{ messageId: "m-mine", how: "answered", answer: "No", by: { kind: "assistant", agentId: AGENT } }], replies: ok({ message: { id: "m-mine" }, problem: "Already handled." }) },
      { fn: "handleMessage", args: [{ messageId: "m-mine", how: "answered", answer: "No", by: { kind: "assistant", agentId: AGENT } }], replies: refuse('EO has no channel called "record:handleMessageFor".') },
      { fn: "handleMessage", args: [{ messageId: "m-mine", how: "answered", answer: "No", by: { kind: "mcpClient", name: "Cursor" } }], replies: refuse(notADesktopRefusal("record:handleMessageFor").error.message) },
      { fn: "handleMessage", args: [{ messageId: "m-mine", how: "answered", answer: "No", by: { kind: "assistant", agentId: AGENT } }], replies: refuse("The database is locked.") },
      { fn: "handleMessage", args: [{ messageId: "m-mine", how: "answered", answer: "No" }], replies: refuse('EO has no channel called "record:handleMessageFor".') },
      { fn: "handleMessage", args: [{ messageId: "m-mine", how: "answered", answer: "No" }], replies: fails },
      { fn: "handleMessage", args: [{ messageId: "m-gone", how: "answered" }], answers: { openMessageOf: () => ({ id: "m-gone" }) }, replies: ok({ message: null, problem: null }) },
    ],
  },
  {
    what: "a pipeline's template updates, held on the record",
    arrange: (r) => r.base(),
    calls: [
      { fn: "updateConflict", args: [{ pipelineId: PIPE, onTheRecord: true }], replies: ok({ conflict: { id: "c-1" }, authoritative: true, problem: null }) },
      { fn: "updateConflict", args: [{ pipelineId: PIPE, onTheRecord: true }], replies: fails },
      { fn: "updateConflict", args: [{ pipelineId: PIPE, onTheRecord: true }], replies: refuse("No.") },
      { fn: "templateStatus", args: [{ pipelineId: PIPE, onTheRecord: true, history: [] }], replies: ok({ origin: null, updated: null, waiting: null, problem: null }) },
      { fn: "templateStatus", args: [{ pipelineId: PIPE, onTheRecord: true, history: [] }], replies: fails },
      { fn: "templateStatus", args: [{ pipelineId: PIPE, onTheRecord: true, history: [] }], replies: refuse("No.") },
      { fn: "resolveUpdateConflict", args: [{ conflictId: "c-1", choice: "keep", onTheRecord: true, createdBy: PERSON }], replies: ok({ resolved: true, toVersion: 4, version: null, problem: null }) },
      { fn: "resolveUpdateConflict", args: [{ conflictId: "c-1", choice: "keep", onTheRecord: true, createdBy: null }], replies: fails },
      { fn: "resolveUpdateConflict", args: [{ conflictId: "c-1", choice: "take", onTheRecord: true, createdBy: null }], replies: refuse("Not an admin.") },
    ],
  },
  {
    what: "the chat about an update conflict, opened on the record and kept here",
    arrange: (r) => {
      r.base();
      r.item(3, S_TODO);
    },
    calls: [
      { fn: "updateConflictChat", args: [{ conflictId: "c-1", answeredBy: { kind: "here", agentId: AGENT } }], replies: fails },
      { fn: "updateConflictChat", args: [{ conflictId: "c-1" }], replies: refuse("No conflict.") },
      { fn: "updateConflictChat", args: [{ conflictId: "c-1", commentId: COMMENT(9) }], replies: ok({ item: null, problem: null }) },
      { fn: "updateConflictChat", args: [{ conflictId: "c-1" }], replies: ok({ item: { id: MISSING }, brief: null, pipelineId: null, started: false, firstTurn: false }) },
      {
        fn: "updateConflictChat",
        args: [{ conflictId: "c-1", answeredBy: { kind: "here", agentId: AGENT } }],
        replies: ok({ item: { id: ITEM(3) }, brief: recordComment(6, 3, { authorType: "engine", body: "@Implementer, look at this." }), pipelineId: PIPE, started: true, firstTurn: true }),
      },
      {
        fn: "updateConflictChat",
        args: [{ conflictId: "c-1", answeredBy: { kind: "here", agentId: AGENT } }],
        replies: ok({ item: { id: ITEM(3) }, brief: recordComment(6, 3, { authorType: "engine", body: "@Implementer, look at this." }), pipelineId: PIPE, started: false, firstTurn: true }),
      },
      {
        fn: "updateConflictChat",
        args: [{ conflictId: "c-1", answeredBy: { kind: "elsewhere" } }],
        replies: ok({ item: { id: ITEM(3) }, brief: recordComment(7, 3, { authorType: "engine", body: "Brief." }), pipelineId: null, started: false, firstTurn: true }),
      },
      { fn: "updateConflictChat", args: [{ conflictId: "c-1" }], replies: ok({ item: { id: ITEM(3) }, brief: null, pipelineId: PIPE, started: false }) },
    ],
  },
  {
    what: "a project's memory, written on the record, a note's run sent ahead of it",
    arrange: (r) => {
      r.base();
      r.run(1, 1);
      r.events(1, 3);
      r.run(2, 2, { syncedSeq: 1, syncedStatus: "succeeded" });
      r.events(2, 2);
    },
    answers: {
      memoryScopeProjectId: (scope: { kind: string }) => (scope.kind === "project" ? PROJECT : null),
      supersedeProblem: (replaces: string[]) => (replaces.includes("bad") ? "That entry is not in this run's workspaces." : null),
    },
    calls: [
      { fn: "writeMemory", args: [{ op: "add", scope: { kind: "workspace", workspaceId: "w" }, body: "A fact." }] },
      { fn: "writeMemory", args: [{ op: "add", scope: { kind: "project", projectId: PROJECT }, body: "A fact." }], replies: ok({ result: { ok: true, entryId: "e-1" }, changed: [] }) },
      { fn: "writeMemory", args: [{ op: "edit", id: "e-1", body: "Changed." }], replies: fails },
      { fn: "writeMemory", args: [{ op: "retire", id: "e-1" }], replies: refuse("Not yours.") },
      { fn: "writeMemory", args: [{ op: "note", item: { id: ITEM(1) }, runId: RUN(1), scope: { kind: "project" }, body: "B", replaces: ["bad"], scopes: [] }] },
      { fn: "writeMemory", args: [{ op: "note", item: { id: ITEM(1) }, runId: MISSING, scope: { kind: "project" }, body: "B" }] },
      {
        fn: "writeMemory",
        args: [{ op: "note", item: { id: ITEM(1) }, runId: RUN(1), scope: { kind: "project" }, body: "B", extracted: true, id: "e-9", replaces: ["e-2"], scopes: [] }],
        replies: org({ "record:memory": () => ({ data: { result: { ok: true, entryId: "e-9" }, changed: [{ id: "e-9" }] } }) }),
      },
      { fn: "writeMemory", args: [{ op: "note", item: { id: ITEM(2) }, runId: RUN(2), scope: { kind: "project" }, body: "C" }], replies: ok({ result: { ok: true, entryId: "e-10" }, changed: [] }) },
      { fn: "writeMemory", args: [{ op: "note", item: { id: ITEM(1) }, runId: RUN(1), scope: { kind: "project" }, body: "D" }], replies: fails },
      {
        fn: "writeMemory",
        args: [{ op: "note", item: { id: ITEM(1) }, runId: RUN(1), scope: { kind: "project" }, body: "D" }],
        replies: org({ "record:apply": (payload) => ({ data: { results: (payload["commands"] as { id: string }[]).map((command, at) => applied(command.id, at === 1 ? { applied: false, problem: "The run is somebody else's." } : {})) } }) }),
      },
      {
        fn: "writeMemory",
        args: [{ op: "note", item: { id: ITEM(1) }, runId: RUN(1), scope: { kind: "project" }, body: "D" }],
        replies: org({ "record:apply": () => ({ data: { results: [{ id: "x", applied: false, problem: null }] } }), "record:memory": () => ({ refuse: "unused" }) }),
      },
      {
        fn: "writeMemory",
        args: [{ op: "note", item: { id: ITEM(1) }, runId: RUN(1), scope: { kind: "project" }, body: "D" }],
        replies: org({ "record:memory": () => ({ refuse: "The note's run is not this device's." }) }),
      },
    ],
  },
  {
    what: "a scope's consolidations, every page of them, or this replica's",
    arrange: (r) => r.base(),
    answers: { listConsolidations: () => [{ id: "local-1" }] },
    calls: [
      {
        fn: "memoryConsolidations",
        args: [{ kind: "project", projectId: PROJECT }],
        replies: (() => {
          const next = pages(
            { data: { consolidations: [{ id: "c-1" }, { id: "c-2" }], next: { startedAt: 20, id: "c-2" } } },
            { data: { consolidations: [{ id: "c-3" }], next: null } },
          );
          return () => next();
        })(),
      },
      {
        fn: "memoryConsolidations",
        args: [{ kind: "project", projectId: PROJECT }],
        replies: (() => {
          const next = pages(
            { data: { consolidations: [{ id: "c-1" }], next: { startedAt: 20, id: "c-1" } } },
            { data: { consolidations: [{ id: "c-1" }], next: { startedAt: 20, id: "c-1" } } },
          );
          return () => next();
        })(),
      },
      { fn: "memoryConsolidations", args: [{ kind: "project", projectId: PROJECT }], replies: ok({ consolidations: [], next: { startedAt: 1, id: "x" } }) },
      {
        fn: "memoryConsolidations",
        args: [{ kind: "project", projectId: PROJECT }],
        replies: (() => {
          const next = pages({ data: { consolidations: [{ id: "c-1" }], next: { startedAt: 20, id: "c-1" } } }, { fails: true });
          return () => next();
        })(),
      },
      { fn: "restoreMemoryConsolidation", args: ["c-1"], replies: ok({ result: { ok: true }, changed: [{ id: "e-1" }] }) },
      { fn: "restoreMemoryConsolidation", args: ["c-1"], replies: fails },
      { fn: "restoreMemoryConsolidation", args: ["c-1"], replies: refuse("Already undone.") },
    ],
  },
  {
    what: "a skill version restored on the record and copied here",
    arrange: (r) => r.base(),
    answers: {
      skillVersionOf: (skillId: string, versionId: string) => (versionId === "v-1" ? { description: "D", body: "B", files: [], number: 1 } : undefined),
      getSkill: (skillId: string) => ({ id: skillId, slug: "review" }),
    },
    calls: [
      { fn: "restoreSkillVersion", args: [{ id: "s-1", versionId: "v-1", actingAgentId: AGENT }], replies: fails },
      { fn: "restoreSkillVersion", args: [{ id: "s-1", versionId: "v-2" }], replies: refuse("No such version.") },
      { fn: "restoreSkillVersion", args: [{ id: "s-1", versionId: "v-1" }], replies: ok({ skill: null, problem: null }) },
      { fn: "restoreSkillVersion", args: [{ id: "s-1", versionId: "v-1" }], replies: ok({ skill: { id: "s-1", projectId: PROJECT, slug: "review" }, problem: null }) },
      {
        fn: "restoreSkillVersion",
        args: [{ id: "s-1", versionId: "v-1" }],
        answers: { upsertReplicaSkill: () => ({ ok: false, problem: "a person's lock holds it" }) },
        replies: ok({ skill: { id: "s-1", projectId: null, slug: "review" }, problem: null }),
      },
    ],
  },
  {
    what: "the three writes are the local record's",
    arrange: (r) => {
      r.base();
      r.run(1, 1, { status: "running" });
    },
    calls: [
      { fn: "applyTransition", args: [{ itemId: ITEM(1), toStepId: S_DOING, actor: "human", reason: "dragged" }] },
      { fn: "appendRunEvent", args: [RUN(1), "text", { text: "hello" }] },
      { fn: "postComment", args: [{ itemId: ITEM(1), author: { type: "human" }, body: "Looks right." }] },
    ],
  },
  {
    what: "the queue replayed: applied, superseded, refused, held by another, carried runs and files",
    arrange: (r) => {
      r.base();
      r.run(1, 1);
      r.attachment(1, 1, null);
      r.attachment(2, 2, null);
    },
    files: { "files/1": Buffer.from("hello").toString("base64"), "files/2": null },
    answers: {
      ...queue(
        [
          queued(transitionCommand(1, 1, S_DOING), 1),
          queued(commentCommand(11, 1, { runId: RUN(1) }), 1),
          queued(transitionCommand(2, 1, S_DONE, { runId: RUN(1), reason: 'decided "Approve"' }), 1),
          queued(transitionCommand(3, 2, S_DONE, { runId: MISSING }), 2),
          queued({ kind: "claim", id: id(0xc001), itemId: ITEM(2), personId: LOCAL_PERSON_ID }, 2),
          queued({ kind: "attachment", id: id(0xc002), attachmentId: FILE(1), itemId: ITEM(1), commentId: null, name: "file-1.txt", mimeType: "text/plain", dataBase64: "" }, 1),
          queued({ kind: "assign", id: id(0xc003), itemId: ITEM(1), personId: PERSON }, 1),
          queued({ kind: "attachment", id: id(0xc004), attachmentId: FILE(2), itemId: ITEM(2), commentId: null, name: "file-2.txt", mimeType: "text/plain", dataBase64: "" }, 2),
          queued({ kind: "attachmentRemoval", id: id(0xc005), attachmentId: FILE(5), itemId: ITEM(2), name: "", mimeType: "text/plain" }, 2),
          queued({ kind: "takeover", id: id(0xc006), itemId: ITEM(1), personId: LOCAL_PERSON_ID }, 1),
          queued(transitionCommand(4, 2, S_TODO), 2),
        ],
        [{ id: "q-unreadable", itemId: ITEM(1) }, { id: "q-orphan", itemId: null }],
      ),
      removeItemAttachment: (attachmentId: string) => (attachmentId === FILE(1) ? { id: FILE(1), managed: true, path: "files/1" } : undefined),
    },
    calls: [
      {
        fn: "drainToRecord",
        args: [{ batchSize: 4, attachments: true, onChange: true }],
        replies: org({
          "record:apply": (payload) => ({
            data: {
              results: (payload["commands"] as { id: string; kind: string }[]).map((command) => {
                if (command.id === id(0xa002)) return applied(command.id, { applied: false, superseded: { by: "", stepId: S_TODO } });
                if (command.id === id(0xa003)) return applied(command.id, { applied: false, superseded: { by: "Dana", stepId: S_DONE } });
                if (command.id === id(0xc001)) return applied(command.id, { applied: false, heldBy: { personId: PERSON, name: "Dana" } });
                if (command.id === id(0xc002))
                  return applied(command.id, { applied: false, notPermitted: { why: "notInGroup", groupName: "Design", holder: null, sentence: null, stepId: null, pipelineId: null } });
                if (command.id === id(0xc003)) return applied(command.id, { applied: false, problem: "That person is not in this organisation.", holder: { person: { id: PERSON, name: "Dana" } } });
                if (command.id === id(0xc005))
                  return applied(command.id, { applied: false, notPermitted: { why: "heldBy", groupName: "Design", holder: { id: PERSON, name: "Dana" }, sentence: null, stepId: null, pipelineId: null } });
                if (command.id === id(0xc006)) return applied(command.id, { applied: false, problem: null, holder: null });
                if (command.id === id(0xa004))
                  return applied(command.id, {
                    applied: false,
                    notPermitted: { why: "stale", groupName: "Design", holder: { id: LOCAL_PERSON_ID, name: "You" }, sentence: null, stepId: S_DOING, pipelineId: PIPE },
                    holder: { person: { id: LOCAL_PERSON_ID, name: "You" } },
                  });
                if (command.kind === "run") return applied(command.id);
                if (command.id === id(0xb00b)) return applied(command.id);
                return applied(command.id);
              }),
            },
          }),
        }),
      },
    ],
  },
  {
    what: "a step refusal moves the item back, and an unanswered command stays",
    arrange: (r) => {
      r.base();
    },
    answers: {
      ...queue([queued(transitionCommand(5, 2, S_DONE, { reason: "dragged" }), 2), queued(transitionCommand(6, 1, S_DONE), 1)]),
    },
    calls: [
      {
        fn: "drainToRecord",
        args: [{ onChange: true }],
        replies: org({
          "record:apply": () => ({
            data: {
              results: [
                applied(id(0xa005), {
                  applied: false,
                  notPermitted: { why: "entryRules", groupName: null, holder: { id: PERSON, name: "Dana" }, sentence: "Triage takes no stories.", stepId: S_ELSE, pipelineId: PIPE2 },
                  holder: { person: { id: PERSON, name: "Dana" } },
                }),
              ],
            },
          }),
        }),
      },
    ],
  },
  {
    what: "the queue stops where the record does",
    arrange: (r) => r.base(),
    answers: { ...queue([queued(transitionCommand(7, 1, S_DOING), 1)], [{ id: "q-old", itemId: ITEM(2) }]) },
    calls: [
      { fn: "drainToRecord", args: [{ onChange: true }], replies: fails },
      { fn: "drainToRecord", args: [{ onChange: true }], replies: refuse("Unknown device.") },
      { fn: "drainToRecord", args: [{ onChange: true, queueOnly: true }], replies: org() },
      { fn: "drainToRecord", args: [{ onChange: true, queueOnly: true }], replies: org() },
      { fn: "drainToRecord", args: [{ onChange: true }], replies: org({ "record:apply": () => ({ data: { results: [] } }) }) },
    ],
  },
  {
    what: "runs and their transcripts shipped, both halves or neither",
    arrange: (r) => {
      r.base();
      r.run(1, 1);
      r.events(1, 4);
      r.run(2, 2, { status: "running", syncedSeq: 0, syncedStatus: "running" });
      r.events(2, 3);
      r.run(3, 1, { syncedSeq: -1, syncedStatus: "running" });
    },
    answers: { ...queue([]) },
    calls: [
      {
        fn: "drainToRecord",
        args: [{ onChange: true }],
        replies: org({
          "record:apply": (payload) => ({
            data: { results: (payload["commands"] as { id: string; runId: string }[]).map((command) => applied(command.id, command.runId === RUN(3) ? { applied: false, problem: "No." } : {})) },
          }),
        }),
      },
      {
        fn: "drainToRecord",
        args: [{}],
        answers: { listRunEventsFrom: (runId: string) => (runId === RUN(1) ? [{ seq: 0, ts: 50, type: "text", payload: { text: "line 0" } }] : []) },
        replies: org(),
      },
      { fn: "drainToRecord", args: [{}], replies: org({ "record:apply": () => ({ fails: true }) }) },
    ],
  },
  {
    what: "a page of the record's changes, written into the replica or held",
    arrange: (r) => {
      r.base();
      r.run(1, 1, { updatedAt: 500 });
      r.comment(1, 1);
      r.comment(2, 2, { pinned: true });
    },
    answers: {
      ...queue([]),
      upsertReplicaItem: (item: { id: string }) => (item.id === ITEM(8) ? "skipped" : item.id === ITEM(9) ? "skipped" : "written"),
      getItemType: (typeId: string) => (typeId === TYPE ? { id: TYPE, label: "Story" } : undefined),
      upsertReplicaProjectAgent: (agent: { id: string }) => (agent.id === id(0xe2) ? "waiting" : agent.id === id(0xe3) ? "kept" : agent.id === id(0xe4) ? "stale" : "written"),
      attachArrivedTools: (agentId: string) =>
        agentId === id(0xe5) ? { missing: 1, missingMcpServerIds: ["srv-2"], missingSkillIds: [] } : { missing: 0, missingMcpServerIds: [], missingSkillIds: [] },
      applySectionDocument: () => 2,
      recordStampOf: (agentId: string) => (agentId === id(0xe6) ? 3 : 1),
      getSkill: (skillId: string) => (skillId === "s-old" ? { id: "s-old", updatedAt: 999 } : undefined),
      upsertReplicaSkill: (row: { id: string }) => (row.id === "s-locked" ? { ok: false, problem: "locked here" } : { ok: true }),
      memoryWaitingFor: (entry: { id: string }) => (entry.id === "mem-2" ? `run ${RUN(7)}` : null),
      noticeMissingStepAgents: () => true,
      removeItemAttachment: (attachmentId: string) => (attachmentId === FILE(3) ? { id: FILE(3), managed: true, path: "files/3" } : undefined),
      heldByTheRecord: () => true,
    },
    calls: [
      {
        fn: "drainToRecord",
        args: [{ onChange: true, onRunEvents: true, attachments: true, pullPageSize: 2 }],
        replies: org({
          "record:changes": pages(
            {
              data: {
                ...EMPTY_CHANGES,
                more: true,
                cursors: { ...START, items: { ts: 100, id: ITEM(9) } },
                projects: [
                  { id: id(0x92), name: "Moved", keyPrefix: "MOV", managedAt: 10, ownerId: null, createdAt: 1, updatedAt: 2 },
                  { id: PROJECT, name: "Shop", keyPrefix: "SHOP", managedAt: 10, ownerId: PERSON, createdAt: 1, updatedAt: 0 },
                ],
                itemTypes: [{ id: id(0x72), projectId: id(0x92), slug: "case", label: "Case" }],
                publishedSections: [
                  {
                    section: "agents",
                    document: {
                      agents: [
                        { id: id(0xe6), deletedAt: null, revision: 3, mcpServerIds: ["srv-1"], skillIds: [] },
                        { id: id(0xe7), deletedAt: 5, revision: 1, mcpServerIds: [], skillIds: [] },
                      ],
                    },
                  },
                  { section: "pipelines", document: null },
                ],
                pipelines: [{ id: PIPE, steps: [] }],
                skills: [
                  { id: "s-old", projectId: PROJECT, updatedAt: 5 },
                  { id: "s-new", projectId: PROJECT, updatedAt: 5 },
                  { id: "s-locked", projectId: null, updatedAt: 5 },
                ],
                agents: [
                  { id: id(0xe2), projectId: id(0x93), deletedAt: null, revision: 1, mcpServerIds: [], skillIds: [] },
                  { id: id(0xe3), projectId: PROJECT, deletedAt: null, revision: 1, mcpServerIds: [], skillIds: [] },
                  { id: id(0xe4), projectId: PROJECT, deletedAt: null, revision: 1, mcpServerIds: [], skillIds: [] },
                  { id: id(0xe5), projectId: PROJECT, deletedAt: null, revision: 2, mcpServerIds: ["srv-2"], skillIds: [] },
                ],
                items: [
                  { id: ITEM(1), typeId: TYPE },
                  { id: ITEM(8), typeId: id(0x73) },
                  { id: ITEM(9), typeId: TYPE },
                ],
                runs: [
                  { ...runCommand(1, 1), updatedAt: 400 },
                  { ...runCommand(5, 2), agentId: GONE_AGENT, status: "running", startedAt: null },
                  { ...runCommand(6, 0) },
                ],
                transitions: [
                  { id: id(0xa101), itemId: ITEM(1), toStepId: S_DOING, actor: "human", reason: "dragged on another desktop" },
                  { id: id(0xa102), itemId: MISSING, toStepId: S_DOING, actor: "human", reason: null },
                ],
                comments: [
                  recordComment(1, 1),
                  recordComment(21, 0),
                  recordComment(22, 1, { runId: RUN(7) }),
                  recordComment(23, 2, {
                    authorType: "agent",
                    authorId: AGENT,
                    kindOfComment: "question",
                    body: "@human which one?",
                    runId: RUN(5),
                    mentions: [
                      { type: "human", personId: PERSON, status: "answered", addressedBy: COMMENT(1) },
                      { type: "human", personId: null, status: "open", addressedBy: null },
                      { type: "agent", agentId: AGENT, status: "dismissed", addressedBy: MISSING },
                    ],
                    attachments: [{ id: FILE(4), name: "shot.png", mimeType: "image/png" }],
                    pinned: true,
                  }),
                  recordComment(24, 2, { authorType: "robot", authorId: null }),
                ],
              },
            },
            {
              data: {
                ...EMPTY_CHANGES,
                more: false,
                attachments: [
                  { id: FILE(4), itemId: ITEM(2), commentId: COMMENT(23), name: "shot.png", mimeType: "image/png" },
                  { id: FILE(6), itemId: ITEM(2), commentId: null, name: "spec.pdf", mimeType: "application/pdf" },
                ],
                attachmentRemovals: [
                  { attachmentId: FILE(3), itemId: ITEM(1), ts: 300 },
                  { attachmentId: FILE(7), itemId: ITEM(1), ts: 301 },
                ],
                runEvents: [
                  { runId: RUN(5), deviceId: "device-desk", events: [{ seq: 0, ts: 90, type: "text", payload: { text: "hi" } }] },
                  { runId: RUN(7), deviceId: null, events: [{ seq: 4, ts: 91, type: "text", payload: { text: "later" } }] },
                  { runId: RUN(5), events: [] },
                ],
                pins: [
                  { commentId: COMMENT(1), pinned: true, ts: 310 },
                  { commentId: COMMENT(2), pinned: true, ts: 311 },
                  { commentId: MISSING, pinned: true, ts: 312 },
                ],
                mentions: [
                  { commentId: COMMENT(23), targetType: "human", targetId: null, status: "answered", addressedBy: COMMENT(24) },
                  { commentId: MISSING, targetType: "agent", targetId: AGENT, status: "dismissed", addressedBy: null },
                ],
                watches: [
                  { itemId: ITEM(1), stepId: S_TODO, checks: 2 },
                  { itemId: MISSING, stepId: S_TODO, checks: 1 },
                ],
                memories: [{ id: "mem-1" }, { id: "mem-2" }],
              },
            },
          ),
        }),
      },
    ],
  },
  {
    what: "held rows retried: placed now, or tried again",
    arrange: (r) => {
      r.base();
      r.run(1, 1);
      r.comment(1, 1);
      r.pending("comment", COMMENT(31), recordComment(31, 1), `item ${ITEM(1)}`);
      r.pending("comment", COMMENT(32), recordComment(32, 0), `item ${MISSING}`, 2);
      r.pending("transition", id(0xa201), { id: id(0xa201), itemId: ITEM(2), toStepId: S_DONE, actor: "engine", reason: "finished elsewhere" }, `item ${ITEM(2)}`);
      r.pending("agentTools", AGENT, { agentId: AGENT, mcpServerIds: ["srv-9"], skillIds: [], stamp: 4, surface: { mcpServerIds: [], skillIds: [] } }, "the servers and skills it is attached to");
      r.pending("agentTools", id(0xe2), { agentId: id(0xe2), mcpServerIds: ["srv-9"], skillIds: [], stamp: 4, surface: { mcpServerIds: [], skillIds: [] } }, "x");
      r.pending("agentTools", id(0xe3), { agentId: id(0xe3), mcpServerIds: ["srv-9"], skillIds: ["sk-1"], stamp: 4, surface: { mcpServerIds: ["b", "a"], skillIds: [] } }, "x");
      r.pending("runAgent", `${AGENT}:${RUN(1)}`, { runId: RUN(1), agentId: AGENT }, `agent ${AGENT}`);
      r.pending("message", "m-5", { id: "m-5", projectId: id(0x93), recipientId: LOCAL_PERSON_ID }, `project ${id(0x93)}`);
    },
    answers: {
      ...queue([]),
      recordStampOf: (agentId: string) => (agentId === id(0xe2) ? 3 : 4),
      getAgentAttachments: (agentId: string) => (agentId === id(0xe3) ? { mcpServerIds: ["a", "b"], skillIds: [] } : { mcpServerIds: [], skillIds: [] }),
      attachArrivedTools: (agentId: string) => (agentId === id(0xe3) ? { missing: 1, missingMcpServerIds: [], missingSkillIds: ["sk-1"] } : { missing: 0, missingMcpServerIds: [], missingSkillIds: [] }),
      upsertReplicaMessage: () => "waiting",
    },
    calls: [{ fn: "drainToRecord", args: [{}] }],
  },
  {
    what: "this person's messages, pulled on one sign-in",
    arrange: (r) => {
      r.base();
      r.setting("record.messagesCursor", { ts: 40, id: "m-40", deviceId: DEVICE, handledBy: 1 });
    },
    answers: { ...queue([]), upsertReplicaMessage: (message: { id: string }) => (message.id === "m-w" ? "waiting" : "written") },
    calls: [
      {
        fn: "drainToRecord",
        args: [{ onChange: true }],
        replies: org({
          "record:messages": pages(
            { data: { messages: [{ id: "m-1", projectId: PROJECT }, { id: "m-w", projectId: null }], cursor: { ts: 41, id: "m-1" }, more: true, open: ["m-1", "m-1"] } },
            { data: { messages: [], cursor: { ts: 42, id: "m-2" }, more: false, open: ["m-1", "m-3"] } },
          ),
        }),
      },
      { fn: "drainToRecord", args: [{}], replies: org({ "record:messages": () => ({ refuse: 'EO has no channel called "record:messages".' }) }) },
      { fn: "drainToRecord", args: [{ onChange: true }], replies: org({ "record:messages": () => ({ fails: true }) }) },
    ],
  },
  {
    what: "a desktop new to this person reads their messages from the beginning",
    arrange: (r) => {
      r.base();
      r.setting("record.messagesCursor", { ts: 40, id: "m-40", deviceId: "another-desktop", handledBy: 1 });
    },
    answers: { ...queue([]) },
    calls: [
      { fn: "drainToRecord", args: [{}], replies: org({ "record:messages": () => ({ data: { messages: [], cursor: { ts: 3, id: "m-3" }, more: false, open: [] } }) }) },
      { fn: "drainToRecord", args: [{}], answers: { getSetting: (key: string, fallback: unknown) => (key === "record.messagesCursor" ? { ts: -1, id: "x", deviceId: DEVICE, handledBy: 1 } : fallback) } },
      { fn: "drainToRecord", args: [{}], answers: { getSetting: (key: string, fallback: unknown) => (key === "record.messagesCursor" ? { ts: 5, id: "x", deviceId: DEVICE } : fallback) } },
    ],
  },
  {
    what: "the cursors as stored, read back or from the beginning",
    arrange: (r) => {
      r.base();
      r.setting("record.changesCursors", { ...START, runEvents: { ts: 5, runId: RUN(1), seq: 3 }, items: { ts: 9, id: ITEM(1), stray: true }, extra: 1 });
    },
    answers: { ...queue([]) },
    calls: [
      { fn: "drainToRecord", args: [{}] },
      { fn: "drainToRecord", args: [{}], answers: { getSetting: (key: string, fallback: unknown) => (key === "record.changesCursors" ? { items: { ts: 1 } } : fallback) } },
      { fn: "drainToRecord", args: [{}], answers: { getSetting: (key: string, fallback: unknown) => (key === "record.changesCursors" ? { items: { ts: -1, id: "" } } : fallback) } },
      { fn: "drainToRecord", args: [{}], answers: { getSetting: (key: string, fallback: unknown) => (key === "record.changesCursors" ? { runEvents: { seq: 1.5 } } : fallback) } },
      { fn: "drainToRecord", args: [{}], answers: { getSetting: (key: string, fallback: unknown) => (key === "record.changesCursors" ? [1] : fallback) } },
    ],
  },
  {
    what: "a moved project's history, paid off a page at a time",
    arrange: (r) => {
      r.base();
      r.backfill(PROJECT, { ...START, items: { ts: 3, id: ITEM(1) } });
    },
    answers: { ...queue([]) },
    calls: [
      {
        fn: "drainToRecord",
        args: [{}],
        replies: org({
          "record:changes": (payload) => ({ data: { ...EMPTY_CHANGES, more: payload["within"] === PROJECT && (payload["cursors"] as typeof START).items.ts === 3, cursors: { ...START, items: { ts: 4, id: ITEM(2) } } } }),
        }),
      },
      { fn: "drainToRecord", args: [{}], replies: org({ "record:changes": (payload) => (payload["within"] === null ? { data: EMPTY_CHANGES } : { fails: true }) }) },
    ],
  },
  {
    what: "the files the pulled comments named, a few at a time",
    arrange: (r) => {
      r.base();
      r.comment(1, 1);
      r.attachment(1, 1, 1);
      for (const [n, commentId] of [
        [11, COMMENT(1)],
        [12, null],
        [13, COMMENT(9)],
        [14, COMMENT(1)],
        [15, null],
        [16, null],
        [1, COMMENT(1)],
      ] as const) {
        r.pending("attachment", FILE(n), { id: FILE(n), itemId: n === 15 ? MISSING : ITEM(1), commentId, name: `f-${n}.txt`, mimeType: "text/plain" }, `the bytes of f-${n}.txt`);
      }
    },
    answers: { ...queue([]), attachmentWasRemoved: (attachmentId: string) => attachmentId === FILE(16) },
    calls: [
      {
        fn: "drainToRecord",
        args: [{ attachments: true, onChange: true }],
        replies: org({
          "record:attachment": (payload) =>
            payload["attachmentId"] === FILE(14)
              ? { data: { found: false } }
              : { data: { found: true, name: `got-${String(payload["attachmentId"]).slice(-2)}.txt`, mimeType: "text/plain", dataBase64: Buffer.from("bytes").toString("base64") } },
        }),
      },
      { fn: "drainToRecord", args: [{ attachments: true }], replies: org({ "record:attachment": () => ({ fails: true }) }) },
      { fn: "drainToRecord", args: [{ attachments: false }], replies: org() },
    ],
  },
  {
    what: "a comment the record holds, mirrored as the record has it",
    arrange: (r) => {
      r.base();
      r.comment(1, 1);
    },
    calls: [
      {
        fn: "mirrorRecordComment",
        args: [
          recordComment(41, 1, {
            authorType: "agent",
            authorId: AGENT,
            kindOfComment: "escalation",
            body: "Which one, @reviewer?",
            parentId: COMMENT(1),
            mentions: [
              { type: "human", personId: PERSON, status: "dismissed", addressedBy: null },
              { type: "agent", agentId: AGENT, status: "answered", addressedBy: COMMENT(1) },
            ],
          }),
        ],
      },
      { fn: "mirrorRecordComment", args: [recordComment(42, 2, { authorType: "module", authorId: "m-1", options: ["Yes", "No"] })] },
      { fn: "mirrorRecordComment", args: [recordComment(43, 2, { authorType: "agent", authorId: null })] },
    ],
  },
];

function runCommand(n: number, itemN: number) {
  return {
    kind: "run",
    id: `${RUN(n)}:row:succeeded`,
    runId: RUN(n),
    itemId: itemN === 0 ? MISSING : ITEM(itemN),
    agentId: AGENT,
    stepId: S_DOING,
    action: "implement",
    status: "succeeded",
    startedAt: 40,
    endedAt: 60,
    error: null,
    result: { summary: "done" },
    checks: null,
    verification: null,
    tokensIn: 10,
    tokensOut: 20,
    cacheReadTokens: null,
    cacheWriteTokens: null,
    turns: 2,
    turnsScope: "run",
    costCents: 3,
    attempt: 1,
    initiationId: null,
    interruption: null,
    dryRun: false,
    updatedAt: 450,
  };
}

// ── The recording ───────────────────────────────────────────────────

interface Exchange {
  request: { method: string; url: string; headers: Record<string, string>; body: string };
  response: { status: number; text: string } | { fails: true } | { hangs: true };
}

interface Recorded {
  fn: string;
  args: unknown[];
  now: number;
  returned?: unknown;
  undefined?: true;
  threw?: string;
  asked: Asked[];
  fired: unknown[];
  pushes: unknown[];
  http: Exchange[];
}

/** The client's `fetch`, answering from the replies and writing down each exchange. */
function fakeFetch(replies: () => Replies | undefined, http: Exchange[]): typeof fetch {
  return ((url: string, init: RequestInit) => {
    const headers = { ...(init.headers as Record<string, string>) };
    const body = String(init.body);
    const channel = decodeURIComponent(String(url).split("/ipc/")[1] ?? "");
    const payload = (JSON.parse(body) as { payload: Record<string, unknown> }).payload;
    const answering = replies();
    if (answering === undefined) throw new Error(`nothing answers ${channel}`);
    const reply = answering(channel, payload);
    const request = { method: String(init.method), url: String(url), headers, body };
    if ("fails" in reply) {
      http.push({ request, response: { fails: true } });
      return Promise.reject(new TypeError("fetch failed"));
    }
    if ("hangs" in reply) {
      http.push({ request, response: { hangs: true } });
      return new Promise((_resolve, reject) => init.signal?.addEventListener("abort", () => reject(new DOMException("This operation was aborted", "AbortError"))));
    }
    const status = "status" in reply ? reply.status : 200;
    const text = "status" in reply ? reply.text : JSON.stringify("data" in reply ? { ok: true, data: reply.data } : { ok: false, error: { message: reply.refuse } });
    http.push({ request, response: { status, text } });
    return Promise.resolve(new Response(text, { status, headers: { "content-type": "application/json" } }));
  }) as typeof fetch;
}

let handle: DbHandle;

beforeAll(() => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  vi.spyOn(console, "warn").mockImplementation(() => {});
  handle = openMigratedTestDb();
});

afterAll(() => {
  handle.close();
});

function snapshot(db: Db, tables: readonly string[]): Record<string, unknown[]> {
  return Object.fromEntries(tables.map((table) => [table, db.all(sql.raw(`SELECT * FROM "${table}" ORDER BY rowid`))]));
}

async function record(db: Db, recordedCase: Case): Promise<unknown> {
  db.run(sql`PRAGMA foreign_keys = OFF`);
  for (const table of [...TABLES].reverse()) db.run(sql.raw(`DELETE FROM "${table}"`));
  recordedCase.arrange(rows(db));
  db.run(sql`PRAGMA foreign_keys = ON`);
  const tables = snapshot(db, TABLES);
  const fired: unknown[] = [];
  const keep = (entry: unknown) => (inUnported() ? undefined : fired.push(entry));
  const heard = [
    onCommentPosted(db, (posted, context) => keep({ bus: "commentPosted", comment: posted, context: { staysHere: context.staysHere, endsRun: context.endsRun === true } })),
    onCommentPinned(db, (pinned) => keep({ bus: "commentPinned", pinned })),
    onCommentsRemoved(db, (itemId) => keep({ bus: "commentsRemoved", itemId })),
    onMentionSettled(db, (settled) => keep({ bus: "mentionSettled", settled })),
    onTransitionApplied(db, (moved) => keep({ bus: "transitionApplied", transition: moved })),
  ];
  const restore = recordTransactions(db);
  const calls: Recorded[] = [];
  let replies: Replies | undefined;
  let callNow = NOW;
  const local = createLocalRecord(db);
  const http: Exchange[] = [];
  const fetch = fakeFetch(() => replies, http);
  const client = createServerClient({ address: ADDRESS, token: TOKEN, fetch, onSignedOut: () => askedOf("onSignedOut", () => undefined)() });
  const remote: RemoteRecord = createRemoteRecord({
    db,
    local,
    transport: () => (recordedCase.signedIn === false ? null : client),
    deviceId: DEVICE,
    now: () => callNow,
    onSyncChange: () => askedOf("onSyncChange", () => undefined)(),
  });
  const attachments: RecordAttachmentStore = {
    storeImported: (input) =>
      Promise.resolve(
        askedOf("attachments.storeImported", (arg: { name: string; mimeType?: string; dataBase64: string }) => ({
          name: arg.name,
          mimeType: arg.mimeType ?? "application/octet-stream",
          size: Buffer.from(arg.dataBase64, "base64").length,
          path: `files/imported-${arg.name}`,
          managed: true,
        }))({ name: input.name, ...(input.mimeType === undefined ? {} : { mimeType: input.mimeType }), dataBase64: Buffer.from(input.data).toString("base64") }) as never,
      ),
    read: (path) => {
      const held = askedOf("attachments.read", (at: string) => (recordedCase.files?.[at] === undefined || recordedCase.files[at] === null ? null : { base64: recordedCase.files[at] }))(path);
      return Promise.resolve(held === null ? null : Buffer.from(held.base64, "base64"));
    },
    removeManaged: (attachment) => Promise.resolve(askedOf("attachments.removeManaged", (_attachment: { managed: boolean; path: string }) => undefined)({ managed: attachment.managed, path: attachment.path })),
  };
  vi.useFakeTimers({ toFake: ["Date"], now: NOW });
  try {
    for (const call of recordedCase.calls) {
      callNow = call.now ?? NOW;
      vi.setSystemTime(callNow);
      replies = call.replies ?? recordedCase.replies ?? (call.fn === "drainToRecord" ? org() : undefined);
      const args = call.args ?? [];
      fired.length = 0;
      pushed.list.length = 0;
      http.length = 0;
      const recorded: Recorded = { fn: call.fn, args: json(args) as unknown[], now: callNow, asked: [], fired: [], pushes: [], http: [] };
      const hangs = replies === hangsReply;
      if (hangs) vi.useFakeTimers({ toFake: ["Date", "setTimeout", "clearTimeout"], now: callNow });
      beginRecording(db, { ...REPLICA, ...recordedCase.answers, ...call.answers });
      pushed.on = true;
      try {
        const running = FUNCTIONS[call.fn]!({ db, remote, local, attachments, fetch }, structuredClone(args));
        if (hangs) await vi.advanceTimersByTimeAsync(15_000);
        const returned = await running;
        if (returned === undefined) recorded.undefined = true;
        else recorded.returned = json(returned);
      } catch (error) {
        recorded.threw = error instanceof Error ? error.message : String(error);
      } finally {
        pushed.on = false;
        recorded.asked = endRecording();
        if (hangs) vi.useFakeTimers({ toFake: ["Date"], now: callNow });
      }
      recorded.fired = JSON.parse(JSON.stringify(fired)) as unknown[];
      recorded.pushes = JSON.parse(JSON.stringify(pushed.list)) as unknown[];
      recorded.http = JSON.parse(JSON.stringify(http)) as Exchange[];
      calls.push(recorded);
    }
  } finally {
    vi.useRealTimers();
    restore();
    for (const stop of heard) stop();
  }
  const steady = steadied(JSON.parse(JSON.stringify(calls)) as Recorded[], tables, snapshot(db, WRITTEN));
  return { what: recordedCase.what, signedIn: recordedCase.signedIn !== false, tables, calls: steady.calls, after: steady.after };
}

interface Context {
  db: Db;
  remote: RemoteRecord;
  local: ReturnType<typeof createLocalRecord>;
  attachments: RecordAttachmentStore;
  fetch: typeof fetch;
}
type Fn = (context: Context, args: unknown[]) => unknown;

/** Every function the port holds, called as the recording calls it. */
const FUNCTIONS: Record<string, Fn> = {
  request: ({ fetch }, [config, channel, payload]) => {
    const { address, token } = config as { address: string; token: string | null };
    const client = createServerClient({ address, token, fetch, onSignedOut: () => askedOf("onSignedOut", () => undefined)() });
    return client.request(channel as never, payload as never);
  },
  ask: ({ remote }, [channel, payload]) => remote.ask(channel as never, payload as never),
  linked: ({ remote }) => remote.linked(),
  sessionAsk: ({ remote }, [channel, payload]) => remote.session()?.ask(channel as never, payload as never) ?? null,
  offerWork: ({ remote }, [input]) => remote.offerWork(input as never),
  personSpendToday: ({ remote }, [personId, since]) => remote.personSpendToday(personId as string, since as number),
  renewClaims: ({ remote }, [who, itemIds]) => remote.renewClaims(who as string, itemIds as never),
  releaseLease: ({ remote }, [lease]) => remote.releaseLease(lease as never),
  releaseLeasesOf: ({ remote }, args) => (args.length > 1 ? remote.releaseLeasesOf(args[0] as string, args[1] as never) : remote.releaseLeasesOf(args[0] as string)),
  createItemFromModule: ({ remote }, [request]) => remote.createItemFromModule(request as never),
  changeDependencies: ({ remote }, [request]) => remote.changeDependencies(request as never),
  updateItemType: ({ remote }, [request]) => remote.updateItemType(request as never),
  sendMessage: ({ remote }, [input]) => remote.sendMessage(input as never),
  handleMessage: ({ remote }, [request]) => remote.handleMessage(request as never),
  updateConflict: ({ remote }, [request]) => remote.updateConflict(request as never),
  templateStatus: ({ remote }, [request]) => remote.templateStatus(request as never),
  resolveUpdateConflict: ({ remote }, [request]) => remote.resolveUpdateConflict(request as never),
  updateConflictChat: ({ remote }, [request]) => remote.updateConflictChat(request as never),
  writeMemory: ({ remote }, [request]) => remote.writeMemory(request as never),
  memoryConsolidations: ({ remote }, [scope]) => remote.memoryConsolidations(scope as never),
  restoreSkillVersion: ({ remote }, [request]) => remote.restoreSkillVersion(request as never),
  restoreMemoryConsolidation: ({ remote }, [consolidationId]) => remote.restoreMemoryConsolidation(consolidationId as string),
  applyTransition: ({ remote }, [command]) => remote.applyTransition(command as never),
  appendRunEvent: ({ remote }, [runId, type, payload]) => remote.appendRunEvent(runId as never, type as string, payload),
  postComment: ({ remote }, [input]) => remote.postComment(input as never),
  mirrorRecordComment: ({ db, local }, [comment]) => mirrorRecordComment(db, local, comment as never),
  drainToRecord: ({ db, remote, local, attachments }, [config]) => {
    const own = config as { batchSize?: number; pullPageSize?: number; queueOnly?: boolean; attachments?: boolean; onChange?: boolean; onRunEvents?: boolean };
    const options: DrainOptions = {
      db,
      record: remote,
      local,
      deviceId: DEVICE,
      ...(own.batchSize === undefined ? {} : { batchSize: own.batchSize }),
      ...(own.pullPageSize === undefined ? {} : { pullPageSize: own.pullPageSize }),
      ...(own.queueOnly === undefined ? {} : { queueOnly: own.queueOnly }),
      ...(own.attachments === true ? { attachments } : {}),
      ...(own.onChange === true ? { onChange: () => askedOf("onChange", () => undefined)() } : {}),
      ...(own.onRunEvents === true ? { onRunEvents: (runId: string) => askedOf("onRunEvents", (_runId: string) => undefined)(runId) } : {}),
    };
    return drainToRecord(options);
  },
};

it("records what the remote record, its client and the drain do, as apps/shell's core/record must", async () => {
  const cases = [];
  for (const recordedCase of CASES) cases.push(await record(handle.db, recordedCase));
  // Every function the port holds is called by some case, and nothing else is.
  const called = new Set(CASES.flatMap((recordedCase) => recordedCase.calls.map((call) => call.fn)));
  expect([...called].sort()).toEqual(Object.keys(FUNCTIONS).sort());
  holdTo("ported-remote-record.json", { functions: Object.keys(FUNCTIONS), tables: TABLES, written: WRITTEN, address: ADDRESS, deviceId: DEVICE, token: TOKEN, cases });
});
