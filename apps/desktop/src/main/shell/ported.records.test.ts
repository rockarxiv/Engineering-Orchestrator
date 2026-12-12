import { LOCAL_PERSON_ID, type IpcChannel } from "@eo/core";
import { sql } from "drizzle-orm";
import { mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join, relative } from "node:path";
import { afterAll, beforeAll, it, vi } from "vitest";
import type { Db, DbHandle } from "../db/client.js";
import { onCommentPinned, onCommentPosted, onCommentsRemoved, onMentionSettled } from "../db/commentEvents.js";
import { onItemAttachmentsChanged } from "../db/itemAttachmentEvents.js";
import { markReplica } from "../db/recordRole.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import { onTransitionApplied } from "../db/transitionEvents.js";
import type { EngineHandle } from "../ipc/domainCommands.js";
import type { Platform } from "../ipc/platform.js";
import { bridgePushChannels } from "../ipc/push.js";
import { clearHandlerRegistry, dispatchIpc } from "../ipc/registry.js";
import { observeShellEffects } from "../ipc/shellEffects.js";
import { fakePlatform } from "../testing/platform.js";
import { holdTo } from "../testing/portedRecorder.js";
import { removeScratch } from "../testing/scratch.js";

/**
 * W8 C2 (rust/W8.md): records, memory and files, recorded for
 * `rust/eo-core/src/core/channels/records/`.
 *
 * Every channel of the slice the core answers: the reads (`items:earlierComments`,
 * `items:waitSteps`, `mentions:open`, `runs:summary`, `costs:getDaily`, `guards:runMemory`), a
 * person's memory writes and what is read around them, `skills:restoreVersion`,
 * `comments:delete` with its Jira half, and the files — staged, picked, previewed, opened, saved,
 * put on an item, taken off it and deleted — with the dialogs around them, `items:exportOutput`,
 * `dialog:pickDirectory` and `debug:window`. The real backend answers, through
 * `registerAllHandlers` and `dispatchIpc`, with the clock stopped at the call's `now` and the
 * machine's zone held to New York, so a day is a local day either side of a change of clocks.
 *
 * The machine is a stand-in answering each dialog from the call's script and keeping what it was
 * asked, as the shell's Platform asks over the link; Jira's half of a comment's delete answers
 * from the call's script too, which the Rust replay's pack answers `items.deleteJiraComment`
 * from. `guards:runMemory` reads the machine itself, so only its shape is held to.
 *
 * Paths name the platform's data directory as `<userData>`. Each call records its answer, what
 * the machine was asked, what it announced on the write buses and as the link's effects, its
 * pushes and the files under `<userData>`; each case its rows before and after. apps/shell's
 * `tests/ported/records.rs` replays every case and must arrive at the same.
 */

process.env.TZ = "America/New_York";

vi.mock("../packs/developer/jira/connection.js", async (importOriginal) => {
  const original = await importOriginal<Record<string, unknown>>();
  return {
    ...original,
    jiraFor: () => {
      const script = jiraScript;
      if (!Array.isArray(script)) return { ok: false, reason: script?.unconnected ?? "This project is not connected to Jira." };
      return {
        ok: true,
        client: {
          deleteComment: () => {
            const next = script.shift() ?? { outcome: "deleted" };
            return next.outcome === "deleted" ? Promise.resolve() : Promise.reject(new Error(next.problem));
          },
        },
      };
    },
  };
});

/** `2025-06-15T08:26:40Z`: a Sunday morning in New York, in summer time. */
const NOW = 1_750_000_000_000;
const HOUR = 3_600_000;
const DAY = 24 * HOUR;
const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;

const PROJECT = id(0x91);
const TYPE = id(0x71);
const PIPE = id(0x51);
const S_TODO = id(0x61);
const S_BUILD = id(0x62);
const S_WAIT = id(0x64);
const S_DONE = id(0x63);
const S_GROUP = id(0x66);
const GROUP = id(0xb1);
const ERIN = id(0xa2);
const AGENT = id(0xe1);
const ITEM = (n: number): string => id(0x1000 + n);
const COMMENT = (n: number): string => id(0x2000 + n);
const RUN = (n: number): string => id(0x4000 + n);
const FILE = (n: number): string => id(0x5000 + n);
const MEMORY = (n: number): string => id(0x6000 + n);
const CONSOLIDATION = (n: number): string => id(0x6800 + n);
const SKILL = (n: number): string => id(0x8000 + n);
const VERSION = (n: number): string => id(0x8800 + n);
const STAGED = (n: number): string => id(0x7000 + n);
const DEVICE = "laptop-1";
const DANA = id(0xa1);

/** Where the platform's data directory stands in payloads and recordings. */
const USER_DATA = "<userData>";

/** Every table the slice reads or writes. */
const TABLES = [
  "app_settings",
  "people",
  "devices",
  "projects",
  "item_types",
  "agents",
  "pipelines",
  "pipeline_steps",
  "items",
  "item_extensions",
  "comments",
  "comment_mentions",
  "jira_comment_links",
  "attachments",
  "jira_attachment_links",
  "attachment_removals",
  "outbox",
  "runs",
  "side_calls",
  "memories",
  "memory_consolidations",
  "skills",
  "skill_versions",
  "groups",
  "group_members",
  "record_commands",
] as const;

const CHANNELS: IpcChannel[] = [
  "items:earlierComments",
  "items:waitSteps",
  "mentions:open",
  "runs:summary",
  "costs:getDaily",
  "guards:runMemory",
  "memory:add",
  "memory:edit",
  "memory:retire",
  "memory:restore",
  "memory:get",
  "memory:restoreConsolidation",
  "skills:restoreVersion",
  "comments:delete",
  "attachments:stage",
  "attachments:discard",
  "attachments:pick",
  "attachments:preview",
  "attachments:open",
  "attachments:save",
  "attachments:delete",
  "items:addAttachments",
  "items:removeAttachment",
  "items:exportOutput",
  "dialog:pickDirectory",
  "debug:window",
];

/** What the machine answers, per dialog, in order; one with no script answers the shell's fallback. */
type Script = Partial<Record<"pickDirectory" | "pickFile" | "saveFile" | "openPath", unknown[]>>;

/** Jira's half of a comment's delete: each delete's outcome in order, or a project with no connection. */
type JiraScript = { outcome: "deleted" | "failed"; problem?: string }[] | { unconnected: string };

interface Call {
  channel: IpcChannel;
  /** Absent: no payload at all. */
  payload?: unknown;
  now?: number;
  machine?: Script;
  jira?: JiraScript;
  /** Files staged as `attachments:stage` stages them, before the call. */
  stage?: { id: string; name: string; data: string }[];
  /** Files written under `<userData>`, before the call. */
  files?: Record<string, string>;
}

interface Case {
  what: string;
  arrange: (rows: Rows) => void;
  /** The items the organisation's record holds in this case. */
  replicas?: string[];
  calls: Call[];
}

type Rows = ReturnType<typeof rows>;

function rows(db: Db) {
  return {
    board(): void {
      db.run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${LOCAL_PERSON_ID}, 'You', 1, 0)`);
      db.run(sql`INSERT INTO projects (id, name, key_prefix, created_at, updated_at) VALUES (${PROJECT}, 'Shop', 'SHOP', 1, 1)`);
      db.run(
        sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at)
            VALUES (${TYPE}, ${PROJECT}, 'developer', 'story', 'Story', 'Stories', 0, '[]', '{}', 1)`,
      );
      db.run(
        sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, updated_at, archived_at)
            VALUES (${AGENT}, 'Builder', 'implementer', 'claude', 'm', 'x', '{}', 1, 0, ${null})`,
      );
      db.run(
        sql`INSERT INTO pipelines (id, project_id, name, entry_step_id, created_at, updated_at, current_version_id)
            VALUES (${PIPE}, ${PROJECT}, 'Delivery', ${S_TODO}, 1, 1, ${null})`,
      );
      const step = (stepId: string, position: number, name: string, type: string, terminal: boolean): void => {
        db.run(
          sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, agent_id, is_terminal)
              VALUES (${stepId}, ${PIPE}, ${position}, ${name}, ${type}, ${type === "agent" ? AGENT : null}, ${terminal ? 1 : 0})`,
        );
      };
      step(S_TODO, 0, "To do", "user", false);
      step(S_BUILD, 1, "Build", "agent", false);
      step(S_WAIT, 2, "Waiting on legal", "user", false);
      step(S_DONE, 3, "Done", "user", true);
    },
    device(): void {
      db.run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${DANA}, 'Dana', 2, 0)`);
      db.run(sql`INSERT INTO devices (id, person_id, name, token_hash, created_at) VALUES (${DEVICE}, ${DANA}, 'Laptop', 'hash', 2)`);
    },
    item(n: number, fields: { jira?: { key: string; sync: boolean }; stepId?: string; assigneeId?: string } = {}): void {
      db.run(
        sql`INSERT INTO items (id, key, type_id, title, body, project_id, spec, pipeline_id, step_id, assignee_id, created_at, updated_at)
            VALUES (${ITEM(n)}, ${`SHOP-${n}`}, ${TYPE}, ${`Item ${n}`}, 'Body', ${PROJECT}, '{}', ${PIPE}, ${fields.stepId ?? S_BUILD}, ${fields.assigneeId ?? null}, 20, 20)`,
      );
      if (fields.jira !== undefined) {
        db.run(
          sql`INSERT INTO item_extensions (item_id, extension, data, updated_at)
              VALUES (${ITEM(n)}, 'jira', ${JSON.stringify({ key: fields.jira.key, id: "10001", sync: fields.jira.sync, pullPending: false })}, 20)`,
        );
      }
    },
    comment(n: number, itemN: number, fields: { author?: "agent" | "human"; kind?: string; parentN?: number; at?: number; asks?: boolean; jiraId?: string; runN?: number } = {}): void {
      const author = fields.author ?? "agent";
      db.run(
        sql`INSERT INTO comments (id, item_id, author_type, author_id, run_id, parent_id, body, kind, options, attachments, pinned, pinned_at, created_at)
            VALUES (${COMMENT(n)}, ${ITEM(itemN)}, ${author}, ${author === "agent" ? AGENT : LOCAL_PERSON_ID}, ${fields.runN === undefined ? null : RUN(fields.runN)},
                    ${fields.parentN === undefined ? null : COMMENT(fields.parentN)}, ${`Comment ${n}`}, ${fields.kind ?? (fields.asks === true ? "question" : "note")},
                    ${null}, '[]', 0, ${null}, ${fields.at ?? 30 + n})`,
      );
      if (fields.asks === true) {
        db.run(sql`INSERT INTO comment_mentions (comment_id, target_type, target_id, status) VALUES (${COMMENT(n)}, 'human', ${LOCAL_PERSON_ID}, 'open')`);
      }
      if (fields.jiraId !== undefined) {
        db.run(sql`INSERT INTO jira_comment_links (comment_id, jira_comment_id) VALUES (${COMMENT(n)}, ${fields.jiraId})`);
      }
    },
    /** A file EO keeps, its bytes written where `AttachmentStorage` keeps them. */
    file(n: number, itemN: number, commentN: number | null, name: string, data: string, fields: { managed?: boolean } = {}): void {
      const path = join(userData, "attachments", "files", `${FILE(n)}${name.slice(name.lastIndexOf("."))}`);
      mkdirSync(join(path, ".."), { recursive: true });
      writeFileSync(path, Buffer.from(data, "latin1"));
      const mimeType = name.endsWith(".png") ? "image/png" : "text/plain";
      db.run(
        sql`INSERT INTO attachments (id, item_id, comment_id, storage_path, name, mime_type, size, managed, created_at)
            VALUES (${FILE(n)}, ${ITEM(itemN)}, ${commentN === null ? null : COMMENT(commentN)}, ${path}, ${name}, ${mimeType}, ${data.length}, ${fields.managed === false ? 0 : 1}, ${40 + n})`,
      );
    },
    run(n: number, itemN: number, fields: { action?: string; provider?: string | null; cost?: number | null; startedAt?: number | null; status?: string } = {}): void {
      const startedAt = fields.startedAt === undefined ? NOW - HOUR : fields.startedAt;
      db.run(
        sql`INSERT INTO runs (id, item_id, agent_id, action, step_id, status, provider, cost_cents, tokens_in, tokens_out, started_at, ended_at, synced_seq, updated_at, dry_run)
            VALUES (${RUN(n)}, ${ITEM(itemN)}, ${AGENT}, ${fields.action ?? "implement"}, ${S_BUILD}, ${fields.status ?? "succeeded"}, ${fields.provider === undefined ? "claude" : fields.provider},
                    ${fields.cost === undefined ? 100 + n : fields.cost}, ${1000 * n}, ${100 * n}, ${startedAt}, ${startedAt === null ? null : startedAt + 90_000 * n}, -1, 50, 0)`,
      );
    },
    sideCall(n: number, itemN: number | null, purpose: string, microcents: number, startedAt: number): void {
      db.run(
        sql`INSERT INTO side_calls (id, purpose, project_id, item_id, backend, cost_microcents, started_at, duration_ms, outcome)
            VALUES (${id(0x6f00 + n)}, ${purpose}, ${PROJECT}, ${itemN === null ? null : ITEM(itemN)}, 'claude', ${microcents}, ${startedAt}, 5, 'succeeded')`,
      );
    },
    memory(n: number, fields: { body?: string; retiredAt?: number | null; retiredReason?: string | null; consolidationN?: number; sourceKind?: string; replacesN?: number } = {}): void {
      db.run(
        sql`INSERT INTO memories (id, scope_kind, scope_id, body, source_kind, source_person_id, source_run_id, source_item_id, created_at, updated_at,
              retired_at, retired_reason, consolidation_id, extracted, contradicts_repository_file, project_id, replaces_id, superseded_ids)
            VALUES (${MEMORY(n)}, 'project', ${PROJECT}, ${fields.body ?? `Remember ${n}.`}, ${fields.sourceKind ?? "person"}, ${null}, ${null}, ${null}, ${100 + n}, ${100 + n},
                    ${fields.retiredAt ?? null}, ${fields.retiredReason ?? null}, ${fields.consolidationN === undefined ? null : CONSOLIDATION(fields.consolidationN)}, 0, 0, ${PROJECT},
                    ${fields.replacesN === undefined ? null : MEMORY(fields.replacesN)}, '[]')`,
      );
    },
    consolidation(n: number, retired: number[], written: number[], fields: { restoredAt?: number | null } = {}): void {
      db.run(
        sql`INSERT INTO memory_consolidations (id, scope_kind, scope_id, "trigger", status, started_at, finished_at, restored_at, retired_ids, written_ids, note)
            VALUES (${CONSOLIDATION(n)}, 'project', ${PROJECT}, 'manual', 'succeeded', 200, 210, ${fields.restoredAt ?? null},
                    ${JSON.stringify(retired.map(MEMORY))}, ${JSON.stringify(written.map(MEMORY))}, 'Merged two.')`,
      );
    },
    skill(n: number, fields: { locked?: boolean } = {}): void {
      db.run(
        sql`INSERT INTO skills (id, slug, name, description, body, files, disable_model_invocation, enabled, scope, scope_id, project_id, created_at, updated_at, local_changed_at, archived_at, created_by, locked)
            VALUES (${SKILL(n)}, ${`skill-${n}`}, ${`Skill ${n}`}, 'Now.', 'Is.', '[]', 0, 1, 'global', ${null}, ${null}, 1000, 2000, 2000, 1500, 'person', ${fields.locked === true ? 1 : 0})`,
      );
    },
    version(n: number, skillN: number, action: string, createdAt: number): void {
      db.run(
        sql`INSERT INTO skill_versions (id, skill_id, action, description, body, files, author_kind, author_id, restored_from, report, created_at)
            VALUES (${VERSION(n)}, ${SKILL(skillN)}, ${action}, ${`Then ${n}.`}, ${`Was ${n}.`}, ${JSON.stringify([{ path: `notes-${n}.md`, content: "x" }])}, 'person', ${null}, ${null}, ${null}, ${createdAt})`,
      );
    },
    /**
     * An organisation: Erin beside Dana (`device()`), the group Design with Dana in it, a step
     * that waits on it, and this machine signed in as Dana.
     */
    organisation(): void {
      db.run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${ERIN}, 'Erin', 3, 0)`);
      db.run(sql`INSERT INTO groups (id, name, created_at) VALUES (${GROUP}, 'Design', 4)`);
      db.run(sql`INSERT INTO group_members (group_id, person_id) VALUES (${GROUP}, ${DANA})`);
      db.run(
        sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, agent_id, is_terminal, owner_group_id)
            VALUES (${S_GROUP}, ${PIPE}, 4, 'Design sign-off', 'user', ${null}, 0, ${GROUP})`,
      );
      db.run(sql`INSERT INTO app_settings (key, value, updated_at) VALUES ('managed.personId', ${JSON.stringify(DANA)}, 5)`);
      db.run(sql`INSERT INTO app_settings (key, value, updated_at) VALUES ('managed.personName', '"Dana"', 5)`);
    },
    /** A claim this machine has queued for the record and not yet heard back about. */
    queuedClaim(itemN: number): void {
      db.run(
        sql`INSERT INTO record_commands (id, kind, item_id, payload, created_at, attempts, last_error)
            VALUES (${id(0x9000 + itemN)}, 'claim', ${ITEM(itemN)}, '{}', 6, 0, ${null})`,
      );
    },
    debugMode(on: boolean): void {
      db.run(sql`INSERT INTO app_settings (key, value, updated_at) VALUES ('engine.debugMode', ${JSON.stringify(on)}, 1)`);
    },
  };
}

// ---------------------------------------------------------------------------------------------
// The stand-in machine and Jira.

/** What the shell answers where nobody does (`platform/shell.ts`'s `ask` fallbacks). */
const FALLBACKS: Record<string, unknown> = { pickDirectory: null, pickFile: [], saveFile: null, openPath: "EO's shell could not open it." };

let script: Script = {};
let asked: { method: string; args: unknown; returned?: unknown }[] = [];
let jiraScript: JiraScript | undefined;

function ask<T>(method: keyof Script, args: unknown): Promise<T> {
  const queue = script[method];
  const answer = queue !== undefined && queue.length > 0 ? placed(queue.shift()) : FALLBACKS[method];
  asked.push({ method, args: JSON.parse(JSON.stringify(args)) as unknown, returned: answer });
  return Promise.resolve(answer as T);
}

const unexpected = (fn: string) => (): never => {
  throw new Error(`the stand-in engine was asked ${fn}`);
};

const engine: EngineHandle = {
  resumeItem: unexpected("resumeItem"),
  steerRun: unexpected("steerRun"),
  notifyStateChange: () => {},
  cancelRun: unexpected("cancelRun"),
  pause: unexpected("pause"),
  resume: unexpected("resume"),
  isPaused: unexpected("isPaused"),
  dispatchBlockerFor: unexpected("dispatchBlockerFor"),
  activeRunCount: unexpected("activeRunCount"),
  finishingRunCount: unexpected("finishingRunCount"),
  itemLock: { isHeld: unexpected("itemLock.isHeld"), acquire: unexpected("itemLock.acquire") } as unknown as EngineHandle["itemLock"],
  offerWork: unexpected("offerWork"),
};

// ---------------------------------------------------------------------------------------------
// The cases.

const call = (channel: IpcChannel, payload?: unknown, more: Omit<Call, "channel" | "payload"> = {}): Call =>
  payload === undefined ? { channel, ...more } : { channel, payload, ...more };

const CASES: Case[] = [
  {
    what: "refused payloads, in zod's words",
    arrange: (r) => r.board(),
    calls: [
      call("items:earlierComments", { itemId: 3, before: null, limit: 0 }),
      call("items:earlierComments", { itemId: "x", before: "y", limit: 501 }),
      call("items:waitSteps", {}),
      call("mentions:open", { actingDeviceId: 5 }),
      call("runs:summary", { groupBy: "week" }),
      call("runs:summary", {}),
      call("costs:getDaily", { date: 4 }),
      call("costs:getDaily"),
      call("guards:runMemory", {}),
      call("memory:add", {}),
      call("memory:add", { scope: { kind: "team", id: "" }, body: "   " }),
      call("memory:add", { scope: { kind: "project", id: PROJECT }, body: "x".repeat(4001) }),
      call("memory:edit", { id: 3 }),
      call("memory:retire", {}),
      call("memory:restore", { id: null }),
      call("memory:get", {}),
      call("memory:restoreConsolidation", { id: "x" }),
      call("skills:restoreVersion", { id: 1, actingAgentId: "a".repeat(101) }),
      call("comments:delete", { commentId: 2, deleteInJira: "no" }),
      call("attachments:stage", { name: "", dataBase64: 3 }),
      call("attachments:discard", {}),
      call("attachments:pick", {}),
      call("attachments:preview", { attachmentId: 9 }),
      call("attachments:open"),
      call("attachments:save", {}),
      call("attachments:delete", { attachmentId: "x", actingDeviceId: 3 }),
      call("items:addAttachments", { itemId: ITEM(1), attachmentIds: [] }),
      call("items:addAttachments", { itemId: 1, attachmentIds: ["1", "2", "3", "4", "5", "6", "7", "8", "9"] }),
      call("items:removeAttachment", { attachmentId: 4 }),
      call("items:exportOutput", {}),
      call("dialog:pickDirectory", { title: 4 }),
      call("debug:window", { open: true }),
    ],
  },
  {
    what: "the reads",
    arrange: (r) => {
      r.board();
      r.device();
      r.item(1);
      r.item(2);
      r.item(10);
      for (let n = 1; n <= 6; n += 1) r.comment(n, 1);
      r.comment(7, 2, { asks: true, author: "agent" });
      r.comment(8, 10, { asks: true, author: "agent" });
      r.run(1, 1);
      r.run(2, 2, { provider: "codex", startedAt: NOW - DAY });
      r.run(3, 1, { action: "review", provider: null, cost: null, startedAt: NOW - 2 * DAY });
      r.run(4, 10, { startedAt: null, status: "queued", cost: null });
      r.run(5, 2, { startedAt: Date.UTC(2025, 2, 9, 12) });
      r.sideCall(1, 1, "memory_extract", 25_400_000, NOW - 2 * HOUR);
      r.sideCall(2, null, "learning_review", 120_600_000, NOW - 3 * HOUR);
      r.sideCall(3, 2, "memory_extract", 9_000_000, Date.UTC(2025, 2, 9, 14));
    },
    calls: [
      call("items:earlierComments", { itemId: ITEM(1), before: COMMENT(5) }),
      call("items:earlierComments", { itemId: ITEM(1), before: COMMENT(5), limit: 2 }),
      call("items:earlierComments", { itemId: ITEM(1), before: "nothing" }),
      call("items:waitSteps", { itemId: ITEM(1) }),
      call("items:waitSteps", { itemId: "nothing" }),
      call("mentions:open"),
      call("mentions:open", { actingDeviceId: DEVICE }),
      call("runs:summary", { groupBy: "item" }),
      call("runs:summary", { groupBy: "action", itemId: ITEM(1) }),
      call("runs:summary", { groupBy: "backend" }),
      call("runs:summary", { groupBy: "day" }),
      call("costs:getDaily", {}),
      call("costs:getDaily", { date: "2025-06-14" }),
      call("costs:getDaily", { date: "2025-03-09" }),
      call("costs:getDaily", { date: "someday" }),
      call("guards:runMemory"),
    ],
  },
  {
    what: "memory written and read on this database",
    arrange: (r) => {
      r.board();
      r.memory(1);
      r.memory(2, { retiredAt: 150, retiredReason: "retired" });
      r.memory(3, { sourceKind: "consolidation", consolidationN: 1 });
      r.memory(4, { retiredAt: 210, retiredReason: "consolidated" });
      r.memory(5, { replacesN: 1, retiredAt: 160, retiredReason: "replaced" });
      r.consolidation(1, [4], [3]);
    },
    calls: [
      call("memory:add", { scope: { kind: "project", id: PROJECT }, body: "  Use pnpm, never npm.  " }),
      call("memory:add", { scope: { kind: "project", id: "nowhere" }, body: "Lost." }),
      call("memory:edit", { id: MEMORY(1), body: "Remember one, better." }),
      call("memory:edit", { id: "nothing", body: "No." }),
      call("memory:retire", { id: MEMORY(3) }),
      call("memory:retire", { id: MEMORY(2) }),
      call("memory:restore", { id: MEMORY(2) }),
      call("memory:get", { id: MEMORY(1) }),
      call("memory:get", { id: MEMORY(3) }),
      call("memory:get", { id: MEMORY(4) }),
      call("memory:get", { id: "nothing" }),
      call("memory:restoreConsolidation", { consolidationId: CONSOLIDATION(1) }),
      call("memory:restoreConsolidation", { consolidationId: CONSOLIDATION(1) }),
      call("memory:restoreConsolidation", { consolidationId: "nothing" }),
    ],
  },
  {
    what: "a skill's earlier version put back",
    arrange: (r) => {
      r.board();
      r.skill(1);
      r.version(1, 1, "create", 1000);
      r.version(2, 1, "edit", 2000);
      r.skill(2, { locked: true });
      r.version(3, 2, "create", 1000);
    },
    calls: [
      call("skills:restoreVersion", { id: SKILL(1), versionId: VERSION(1) }),
      call("skills:restoreVersion", { id: SKILL(1), versionId: VERSION(2), actingAgentId: AGENT }),
      call("skills:restoreVersion", { id: SKILL(1), versionId: VERSION(3) }),
      call("skills:restoreVersion", { id: SKILL(2), versionId: VERSION(3), actingAgentId: AGENT }),
      call("skills:restoreVersion", { id: SKILL(2), versionId: VERSION(3) }),
      call("skills:restoreVersion", { id: "nothing", versionId: VERSION(1) }),
    ],
  },
  {
    what: "a comment deleted with its replies, its files and its Jira copies",
    arrange: (r) => {
      r.board();
      r.item(1, { jira: { key: "ACME-1", sync: true } });
      r.item(2, { jira: { key: "ACME-2", sync: false } });
      r.item(3);
      r.item(4, { jira: { key: "ACME-4", sync: true } });
      r.comment(1, 1, { jiraId: "10041", asks: true });
      r.comment(2, 1, { parentN: 1, jiraId: "10042", author: "human" });
      r.comment(3, 1, { parentN: 2 });
      r.comment(4, 1, { jiraId: "10044" });
      r.comment(5, 1, { jiraId: "10045" });
      r.comment(6, 2, { jiraId: "10046" });
      r.comment(7, 3);
      r.comment(8, 4);
      r.comment(9, 4, { jiraId: "10049" });
      r.file(1, 1, 2, "notes.txt", "kept here");
      r.file(2, 1, 3, "outside.txt", "not ours", { managed: false });
    },
    calls: [
      call("comments:delete", { commentId: COMMENT(1) }, { jira: [{ outcome: "deleted" }, { outcome: "failed", problem: "Jira answered 403: You may not delete it." }] }),
      call("comments:delete", { commentId: COMMENT(4), deleteInJira: false }),
      call("comments:delete", { commentId: COMMENT(5) }, { jira: { unconnected: "This project is not connected to Jira." } }),
      call("comments:delete", { commentId: COMMENT(6) }),
      call("comments:delete", { commentId: COMMENT(7) }),
      call("comments:delete", { commentId: COMMENT(8) }),
      call("comments:delete", { commentId: COMMENT(9) }, { jira: [{ outcome: "deleted" }] }),
      call("comments:delete", { commentId: COMMENT(1) }),
    ],
  },
  {
    what: "files staged, picked, discarded, previewed, opened and saved",
    arrange: (r) => {
      r.board();
      r.item(1);
      r.comment(1, 1);
      r.file(1, 1, 1, "shot.png", "\x89PNG pixels");
      r.file(2, 1, 1, "notes.txt", "some notes");
    },
    calls: [
      call("attachments:stage", { name: "a note.txt", dataBase64: "aGVs bG8=\n" }),
      call("attachments:stage", { name: "../../evil.png", dataBase64: "iVBORw0K" }),
      call("attachments:stage", { name: "bad.txt", dataBase64: "a=b" }),
      call("attachments:discard", { attachmentId: STAGED(1) }, { stage: [{ id: STAGED(1), name: "draft.txt", data: "draft" }] }),
      call("attachments:discard", { attachmentId: STAGED(1) }),
      call("attachments:discard", { attachmentId: "../escape" }),
      call("attachments:pick", undefined, {
        machine: { pickFile: [["<userData>/outside/one.txt", "<userData>/outside/two.png"]] },
        files: { "outside/one.txt": "one", "outside/two.png": "two" },
      }),
      call("attachments:pick", undefined, {
        machine: { pickFile: [["<userData>/outside/1.txt", "<userData>/outside/2.txt", "<userData>/outside/3.txt", "<userData>/outside/4.txt", "<userData>/outside/5.txt", "<userData>/outside/6.txt", "<userData>/outside/7.txt", "<userData>/outside/8.txt", "<userData>/outside/9.txt"]] },
        files: Object.fromEntries([1, 2, 3, 4, 5, 6, 7, 8, 9].map((n) => [`outside/${n}.txt`, `${n}`])),
      }),
      call("attachments:pick", undefined, { machine: { pickFile: [["<userData>/outside/missing.txt"]] } }),
      call("attachments:pick"),
      call("attachments:preview", { attachmentId: FILE(1) }),
      call("attachments:preview", { attachmentId: FILE(2) }),
      call("attachments:preview", { attachmentId: "nothing" }),
      call("attachments:open", { attachmentId: FILE(2) }, { machine: { openPath: [""] } }),
      call("attachments:open", { attachmentId: FILE(2) }, { machine: { openPath: ["No application knows this file."] } }),
      call("attachments:open", { attachmentId: FILE(2) }),
      call("attachments:open", { attachmentId: "nothing" }),
      call("attachments:save", { attachmentId: FILE(2) }, { machine: { saveFile: ["<userData>/out/notes copy.txt"] }, files: { "out/.keep": "" } }),
      call("attachments:save", { attachmentId: FILE(2) }),
      call("attachments:save", { attachmentId: FILE(2) }, { machine: { saveFile: ["<userData>/nowhere/at/all.txt"] } }),
      call("attachments:save", { attachmentId: "nothing" }),
    ],
  },
  {
    what: "an item's own files, put on it, taken off it and deleted",
    arrange: (r) => {
      r.board();
      r.device();
      r.item(1, { jira: { key: "ACME-1", sync: true } });
      r.item(2);
      r.comment(1, 1);
      r.file(1, 1, null, "spec.txt", "the spec");
      r.file(2, 1, 1, "said.txt", "on a comment");
      r.file(3, 2, null, "plain.txt", "plain");
      r.file(4, 2, null, "linked.txt", "linked", { managed: false });
    },
    calls: [
      call(
        "items:addAttachments",
        { itemId: ITEM(1), attachmentIds: [STAGED(1), STAGED(2)] },
        { stage: [{ id: STAGED(1), name: "one.txt", data: "one" }, { id: STAGED(2), name: "two.png", data: "two" }] },
      ),
      call("items:addAttachments", { itemId: ITEM(2), attachmentIds: [STAGED(3)] }),
      call("items:addAttachments", { itemId: "nothing", attachmentIds: [STAGED(3)] }),
      call("items:addAttachments", { itemId: ITEM(2), attachmentIds: [STAGED(4)], actingDeviceId: DEVICE }, { stage: [{ id: STAGED(4), name: "four.txt", data: "4" }] }),
      call("items:removeAttachment", { attachmentId: FILE(1) }),
      call("items:removeAttachment", { attachmentId: FILE(1) }),
      call("items:removeAttachment", { attachmentId: FILE(2) }),
      call("attachments:delete", { attachmentId: FILE(3) }),
      call("attachments:delete", { attachmentId: FILE(2) }),
      call("attachments:delete", { attachmentId: FILE(4) }),
      call("attachments:delete", { attachmentId: "nothing" }),
    ],
  },
  {
    what: "an item's own files on an item the organisation's record holds: the edit rule of a group's step",
    arrange: (r) => {
      r.board();
      r.device();
      r.organisation();
      r.item(1, { stepId: S_GROUP });
      r.item(2, { stepId: S_GROUP, assigneeId: ERIN });
      r.item(3, { stepId: S_GROUP, assigneeId: DANA });
      r.queuedClaim(3);
      r.item(4, { stepId: S_GROUP, assigneeId: DANA });
      r.item(5);
      r.file(1, 1, null, "one.txt", "one");
      r.file(2, 2, null, "two.txt", "two");
      r.file(3, 3, null, "three.txt", "three");
      r.file(4, 4, null, "four.txt", "four");
      r.file(5, 5, null, "five.txt", "five");
    },
    replicas: [ITEM(1), ITEM(2), ITEM(3), ITEM(4), ITEM(5)],
    calls: [
      call("items:addAttachments", { itemId: ITEM(1), attachmentIds: [STAGED(1)] }, { stage: [{ id: STAGED(1), name: "a.txt", data: "a" }] }),
      call("items:addAttachments", { itemId: ITEM(2), attachmentIds: [STAGED(1)] }),
      call("items:addAttachments", { itemId: ITEM(3), attachmentIds: [STAGED(1)] }),
      call("items:addAttachments", { itemId: ITEM(4), attachmentIds: [STAGED(1)] }),
      call("items:addAttachments", { itemId: ITEM(5), attachmentIds: [STAGED(2)] }, { stage: [{ id: STAGED(2), name: "b.txt", data: "b" }] }),
      call("items:removeAttachment", { attachmentId: FILE(1) }),
      call("items:removeAttachment", { attachmentId: FILE(2) }),
      call("items:removeAttachment", { attachmentId: FILE(3) }),
      call("items:removeAttachment", { attachmentId: FILE(4) }),
      call("items:removeAttachment", { attachmentId: FILE(5) }),
    ],
  },
  {
    what: "an output exported, a folder picked and the debug window opened",
    arrange: (r) => {
      r.board();
      r.item(1);
      r.item(2);
      r.comment(1, 1, { kind: "output", at: 40 });
      r.comment(2, 1, { kind: "output", at: 50 });
      r.comment(3, 1, { kind: "note", at: 60 });
    },
    calls: [
      call("items:exportOutput", { itemId: ITEM(1) }, { machine: { saveFile: ["<userData>/out/SHOP-1.md"] }, files: { "out/.keep": "" } }),
      call("items:exportOutput", { itemId: ITEM(1) }),
      call("items:exportOutput", { itemId: ITEM(1) }, { machine: { saveFile: ["<userData>/nowhere/SHOP-1.md"] } }),
      call("items:exportOutput", { itemId: ITEM(2) }),
      call("items:exportOutput", { itemId: "nothing" }),
      call("dialog:pickDirectory", {}, { machine: { pickDirectory: ["<userData>/repos/shop"] } }),
      call("dialog:pickDirectory", { title: "Where is the repository?" }),
      call("debug:window"),
    ],
  },
  {
    what: "the debug window, with debug mode on",
    arrange: (r) => {
      r.board();
      r.debugMode(true);
    },
    calls: [call("debug:window")],
  },
];

// ---------------------------------------------------------------------------------------------
// Recording.

let handle: DbHandle;
let userData: string;

const shellPlatform = (): Partial<Platform> => ({
  pickDirectory: ({ title }) => ask("pickDirectory", { title }),
  pickFile: (options) => ask("pickFile", { ...options }),
  saveFile: (options) => ask("saveFile", { ...options }),
  openPath: (path) => ask("openPath", { path }),
  openDebug: () => {
    asked.push({ method: "openDebug", args: {} });
    return true;
  },
});

beforeAll(async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  handle = openMigratedTestDb();
  const platform = fakePlatform(shellPlatform());
  userData = platform.userDataPath;
  const { registerAllHandlers } = await import("../ipc/handlers.js");
  registerAllHandlers(handle.db, engine, { platform });
});

afterAll(() => {
  clearHandlerRegistry();
  handle.close();
  removeScratch(userData);
});

/** `<userData>` made the real directory, everywhere in a payload. */
function placed(value: unknown): unknown {
  if (typeof value === "string") return value.split(USER_DATA).join(userData);
  if (Array.isArray(value)) return value.map(placed);
  if (typeof value === "object" && value !== null) return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, placed(item)]));
  return value;
}

/** The real directory made `<userData>` again, everywhere in what was recorded. */
function unplaced(value: unknown): unknown {
  if (typeof value === "string") return value.split(userData).join(USER_DATA);
  if (Array.isArray(value)) return value.map(unplaced);
  if (typeof value === "object" && value !== null) return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, unplaced(item)]));
  return value;
}

/** Every file under `<userData>/attachments` and `<userData>/out`, relative to `<userData>` and in order, with what it holds. */
function storedFiles(): [string, string][] {
  const found: Record<string, string> = {};
  const walk = (directory: string): void => {
    let entries;
    try {
      entries = readdirSync(directory, { withFileTypes: true });
    } catch {
      return;
    }
    for (const entry of entries) {
      const path = join(directory, entry.name);
      if (entry.isDirectory()) walk(path);
      else found[relative(userData, path).split("\\").join("/")] = readFileSync(path).toString("latin1");
    }
  };
  walk(join(userData, "attachments"));
  walk(join(userData, "out"));
  return Object.entries(found).sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0));
}

function stage(staged: NonNullable<Call["stage"]>): void {
  const directory = join(userData, "attachments", "staging");
  mkdirSync(directory, { recursive: true });
  for (const file of staged) {
    const data = Buffer.from(file.data, "latin1");
    writeFileSync(join(directory, `${file.id}.bin`), data);
    const mimeType = file.name.endsWith(".png") ? "image/png" : "text/plain";
    writeFileSync(
      join(directory, `${file.id}.json`),
      JSON.stringify({ id: file.id, name: file.name, mimeType, size: data.byteLength, kind: mimeType.startsWith("image/") ? "image" : "file", stagedAt: 1 }),
    );
  }
}

function write(files: NonNullable<Call["files"]>): void {
  for (const [path, text] of Object.entries(files)) {
    const target = join(userData, path);
    mkdirSync(join(target, ".."), { recursive: true });
    writeFileSync(target, text);
  }
}

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;
const UUIDS = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/g;

/** The ids a case minted renamed in order of first appearance, as `ported.commentsPost.test.ts` does. */
function steadied(recorded: { tables: unknown; calls: Record<string, unknown>[]; after: unknown }): { calls: unknown[]; after: unknown } {
  const known = new Set<string>();
  const collect = (value: unknown): void => {
    if (typeof value === "string") known.add(value);
    else if (Array.isArray(value)) value.forEach(collect);
    else if (typeof value === "object" && value !== null) Object.values(value).forEach(collect);
  };
  collect(recorded.tables);
  for (const each of recorded.calls) {
    collect(each.payload);
    collect(each.stage);
  }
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
    calls: recorded.calls.map(({ channel, payload, now, machine, jira, stage: staged, files, ...made }) => ({
      channel,
      ...(payload === undefined ? {} : { payload }),
      now,
      ...(machine === undefined ? {} : { machine }),
      ...(jira === undefined ? {} : { jira }),
      ...(staged === undefined ? {} : { stage: staged }),
      ...(files === undefined ? {} : { files }),
      ...(rename(made) as object),
    })),
    after: rename(recorded.after),
  };
}

function snapshot(db: Db): Record<string, unknown[]> {
  return Object.fromEntries(TABLES.map((table) => [table, db.all(sql.raw(`SELECT * FROM "${table}" ORDER BY rowid`))]));
}

/**
 * `guards:runMemory` reads the machine: its shape, not its figures. Its `reason` is why the cap
 * does not apply, so it is text where the machine cannot contain a run and null where it can:
 * which is the machine's too, and is held as either.
 */
function shapeOf(value: unknown, key?: string): unknown {
  if (Array.isArray(value)) return value.map((item) => shapeOf(item));
  if (typeof value === "object" && value !== null) return Object.fromEntries(Object.entries(value).map(([name, item]) => [name, shapeOf(item, name)]));
  if (key === "reason" && (value === null || typeof value === "string")) return "string or null";
  return value === null ? "null" : typeof value;
}

async function record(db: Db, recordedCase: Case): Promise<unknown> {
  db.run(sql`PRAGMA foreign_keys = OFF`);
  for (const table of [...TABLES].reverse()) db.run(sql.raw(`DELETE FROM "${table}"`));
  removeScratch(join(userData, "attachments"));
  removeScratch(join(userData, "outside"));
  removeScratch(join(userData, "out"));
  recordedCase.arrange(rows(db));
  db.run(sql`PRAGMA foreign_keys = ON`);
  const tables = unplaced(snapshot(db));
  // The files the case starts with, which the replay writes before its first call.
  const stored = storedFiles();
  const replicas = new Set(recordedCase.replicas ?? []);
  const unmark = markReplica(db, (itemId) => itemId !== undefined && replicas.has(itemId));

  const heard: { fired: unknown[]; effects: unknown[]; pushes: unknown[] } = { fired: [], effects: [], pushes: [] };
  const listening = [
    onCommentPosted(db, (comment, context) => heard.fired.push({ bus: "commentPosted", comment, context })),
    onCommentPinned(db, (pinned) => heard.fired.push({ bus: "commentPinned", pinned })),
    onCommentsRemoved(db, (itemId) => heard.fired.push({ bus: "commentsRemoved", itemId })),
    onMentionSettled(db, (settled) => heard.fired.push({ bus: "mentionSettled", settled })),
    onTransitionApplied(db, (transition) => heard.fired.push({ bus: "transitionApplied", transition })),
    onItemAttachmentsChanged(db, {
      added: (itemId, attachments) => heard.fired.push({ bus: "itemAttachmentsAdded", itemId, attachments }),
      removed: (attachment) => heard.fired.push({ bus: "itemAttachmentRemoved", attachment }),
    }),
    observeShellEffects(db, new Set(), (effect) => heard.effects.push(effect)),
    bridgePushChannels({ send: (wireChannel, payload) => heard.pushes.push({ channel: wireChannel.replace(/^push:/, ""), payload }) }),
  ];

  const calls: Record<string, unknown>[] = [];
  try {
    for (const each of recordedCase.calls) {
      const now = each.now ?? NOW;
      if (each.stage !== undefined) stage(each.stage);
      if (each.files !== undefined) write(each.files);
      script = structuredClone(each.machine ?? {});
      jiraScript = structuredClone(each.jira);
      asked = [];
      heard.fired = [];
      heard.effects = [];
      heard.pushes = [];
      vi.useFakeTimers({ toFake: ["Date"], now });
      let result: unknown;
      try {
        result = await dispatchIpc(each.channel, each.payload === undefined ? undefined : placed(structuredClone(each.payload)));
        await new Promise((resolve) => setImmediate(resolve));
      } finally {
        vi.useRealTimers();
      }
      const answered = JSON.parse(JSON.stringify(result)) as unknown;
      calls.push({
        channel: each.channel,
        ...(each.payload === undefined ? {} : { payload: each.payload }),
        now,
        ...(each.machine === undefined ? {} : { machine: each.machine }),
        ...(each.jira === undefined ? {} : { jira: each.jira }),
        ...(each.stage === undefined ? {} : { stage: each.stage }),
        ...(each.files === undefined ? {} : { files: each.files }),
        result: each.channel === "guards:runMemory" ? { shape: shapeOf(answered) } : unplaced(answered),
        machineAsked: unplaced(asked),
        fired: unplaced(JSON.parse(JSON.stringify(heard.fired))),
        effects: unplaced(JSON.parse(JSON.stringify(heard.effects))),
        pushes: unplaced(JSON.parse(JSON.stringify(heard.pushes))),
        stored: unplaced(storedFiles()),
      });
    }
  } finally {
    for (const stop of listening) stop();
    unmark();
  }
  return { what: recordedCase.what, replicas: recordedCase.replicas ?? [], tables, stored, ...steadied({ tables, calls, after: unplaced(snapshot(db)) }) };
}

it("records what the records, memory and files channels answer, write, store and ask of the machine, as the Rust must", async () => {
  const cases: unknown[] = [];
  for (const recordedCase of CASES) cases.push(await record(handle.db, recordedCase));
  holdTo("ported-records.json", { channels: CHANNELS, tables: TABLES, zone: process.env.TZ, cases });
});
