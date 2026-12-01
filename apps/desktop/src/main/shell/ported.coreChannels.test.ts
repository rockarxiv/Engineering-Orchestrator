import { LOCAL_PERSON_ID, type IpcChannel } from "@eo/core";
import { sql } from "drizzle-orm";
import { afterAll, beforeAll, it, vi } from "vitest";
import type { Db, DbHandle } from "../db/client.js";
import { onCommentPinned, onCommentPosted, onCommentsRemoved, onMentionSettled } from "../db/commentEvents.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import { onTransitionApplied } from "../db/transitionEvents.js";
import type { EngineHandle } from "../ipc/domainCommands.js";
import { bridgePushChannels } from "../ipc/push.js";
import { clearHandlerRegistry, dispatchIpc } from "../ipc/registry.js";
import { observeShellEffects } from "../ipc/shellEffects.js";
import { fakePlatform } from "../testing/platform.js";
import { holdTo } from "../testing/portedRecorder.js";
import { removeScratch } from "../testing/scratch.js";

/**
 * W7d S13a (rust/W7D.md): the core's channel handlers, part 1, recorded channel by channel for
 * `apps/shell/src/core/channels`.
 *
 * The channels whose handlers name the engine: they answer from the database and from the
 * running supervisor (`EngineHandle`). The supervisor here is a stand-in answering from each
 * case's script, and every call a handler makes of it is recorded with its arguments and its
 * answer, in order, as the table the Rust replay answers its own `Supervisor` from and holds
 * its questions to. Everything else is the real backend: `registerAllHandlers` on a migrated
 * database, each request through `dispatchIpc` (the contract's zod parse of the payload and of
 * the answer, and `handleIpcRequest`'s envelope, in the packaged build's words), with the clock
 * stopped at the case's `now`.
 *
 * Each call records its answer, the pushes it made, what it announced on the write buses
 * (`fired`, as their listeners are handed it) and as the link's effects (`observeShellEffects`),
 * and the supervisor's table; each case records its rows before and after. apps/shell's
 * `tests/ported/core_channels.rs` replays every case through the Rust handlers and must arrive
 * at the same, byte for byte.
 */

const NOW = 1_750_000_000_000;
const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;

const PROJECT = id(0x91);
const OTHER_PROJECT = id(0x92);
const THIRD_PROJECT = id(0x93);
const TYPE = id(0x71);
const CONTAINER_TYPE = id(0x72);
const PIPE = id(0x51);
const V1 = id(0x5a);
const S_TODO = id(0x61);
const S_BUILD = id(0x62);
const S_DONE = id(0x63);
const AGENT = id(0xe1);
const ITEM = (n: number): string => id(0x1000 + n);
const COMMENT = (n: number): string => id(0x2000 + n);
const RUN = (n: number): string => id(0x4000 + n);
const HELPER = id(0xe2);
const OPS = id(0xe3);
const GONE = id(0xe4);
const SHELVED = id(0xe5);
const VERSIONED = id(0xe6);
const OTHER_OPS = id(0xe7);
const PIPE2 = id(0x52);
const S2_IN = id(0x68);
const S2_NEXT = id(0x69);
const V2 = id(0x5b);
const V3 = id(0x5c);
const MISSING = id(0xfff);

/** Every table the channels read or write, and every one `postComment` touches. */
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
  "outbox",
  "runs",
  "agent_mcp_servers",
  "agent_skills",
  "agent_cli_tools",
  "devices",
  "memory_consolidations",
  "memories",
] as const;

/** The channels this slice ports. */
const CHANNELS: IpcChannel[] = [
  "runs:cancel",
  "engine:pause",
  "engine:resume",
  "engine:status",
  "items:hold",
  "items:resume",
  "memory:consolidateNow",
  "projects:archive",
  "projects:restore",
  "agents:archive",
  "agents:delete",
  "items:move",
  "items:moveToVersion",
  "memory:consolidations",
];

/** What the stand-in supervisor answers, per method, in order; a method with no script answers its default. */
type Script = Partial<Record<string, unknown[]>>;

interface Call {
  channel: IpcChannel;
  /** Absent: no payload at all. */
  payload?: unknown;
  /** Absent: the case's own. */
  now?: number;
  supervisor?: Script;
}

interface Case {
  what: string;
  arrange: (rows: Rows) => void;
  calls: Call[];
}

type Rows = ReturnType<typeof rows>;

function rows(db: Db) {
  return {
    setting(key: string, value: unknown): void {
      db.run(sql`INSERT OR REPLACE INTO app_settings (key, value, updated_at) VALUES (${key}, ${JSON.stringify(value)}, 0)`);
    },
    local(): void {
      db.run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${LOCAL_PERSON_ID}, 'You', 1, 0)`);
    },
    project(
      projectId: string,
      name: string,
      fields: { managedAt?: number | null; adoptingAt?: number | null; archivedAt?: number | null; createdAt?: number } = {},
    ): void {
      db.run(
        sql`INSERT INTO projects (id, name, key_prefix, managed_at, adopting_at, archived_at, created_at, updated_at)
            VALUES (${projectId}, ${name}, ${name.slice(0, 4).toUpperCase()}, ${fields.managedAt ?? null}, ${fields.adoptingAt ?? null},
                    ${fields.archivedAt ?? null}, ${fields.createdAt ?? 1}, 1)`,
      );
    },
    types(): void {
      db.run(
        sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at)
            VALUES (${TYPE}, ${PROJECT}, 'developer', 'story', 'Story', 'Stories', 0, '[]', '{}', 1)`,
      );
      db.run(
        sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at)
            VALUES (${CONTAINER_TYPE}, ${PROJECT}, 'developer', 'feature', 'Feature', 'Features', 1, '[]', '{}', 1)`,
      );
    },
    agent(): void {
      db.run(
        sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, updated_at)
            VALUES (${AGENT}, 'Builder', 'implementer', 'test', 'm', 'x', '{}', 1, 0)`,
      );
    },
    /** Another agent, with what the delete clears. */
    another(
      agentId: string,
      name: string,
      role: string,
      fields: { enabled?: boolean; archivedAt?: number | null; deletedAt?: number | null; config?: unknown; attached?: boolean } = {},
    ): void {
      db.run(
        sql`INSERT INTO agents (id, name, role, provider, model, instructions, prompt_hash, config, enabled, updated_at, archived_at, deleted_at, revision)
            VALUES (${agentId}, ${name}, ${role}, 'claude', 'm', 'Be helpful.', 'hash', ${JSON.stringify(fields.config ?? {})}, ${fields.enabled === false ? 0 : 1}, 0,
                    ${fields.archivedAt ?? null}, ${fields.deletedAt ?? null}, 3)`,
      );
      if (fields.attached === true) {
        db.run(sql`INSERT INTO agent_mcp_servers (agent_id, server_id, created_at) VALUES (${agentId}, 'server-1', 1)`);
        db.run(sql`INSERT INTO agent_skills (agent_id, skill_id, created_at) VALUES (${agentId}, 'skill-1', 1)`);
        db.run(sql`INSERT INTO agent_cli_tools (agent_id, cli_tool_id, created_at) VALUES (${agentId}, 'tool-1', 1)`);
        db.run(sql`INSERT INTO agent_skills (agent_id, skill_id, created_at) VALUES (${AGENT}, 'skill-1', 1)`);
      }
    },
    /** A run by a given agent. */
    runBy(n: number, itemN: number, agentId: string, status: string): void {
      db.run(
        sql`INSERT INTO runs (id, item_id, agent_id, action, step_id, status, started_at, synced_seq, updated_at)
            VALUES (${RUN(n)}, ${ITEM(itemN)}, ${agentId}, 'implement', ${S_BUILD}, ${status}, 40, -1, 50)`,
      );
    },
    /** A version of the pipeline whose agent step names `agentId`, and an unfinished item on it. */
    olderVersion(agentId: string, itemN: number): void {
      const steps = [
        { id: S_TODO, pipelineId: PIPE, position: 0, name: "To do", type: "user", agentId: null, entryAction: null, instructionsSummary: null, isTerminal: false, planMode: false },
        { id: id(0x6f), pipelineId: PIPE, position: 1, name: "Old build", type: "agent", agentId, entryAction: null, instructionsSummary: null, isTerminal: false, planMode: false },
        { id: id(0x6e), pipelineId: PIPE, position: 2, name: "Old check", type: "agent", agentId: AGENT, entryAction: null, instructionsSummary: null, isTerminal: false, planMode: false },
      ];
      db.run(
        sql`INSERT INTO pipeline_versions (id, pipeline_id, number, steps, routes, entry_step_id, created_at, entry_rules)
            VALUES (${id(0x5e)}, ${PIPE}, 1, ${JSON.stringify(steps)}, '[]', ${S_TODO}, 1, '[]')`,
      );
      db.run(sql`UPDATE pipelines SET current_version_id = ${id(0x5f)} WHERE id = ${PIPE}`);
      db.run(
        sql`INSERT INTO pipeline_versions (id, pipeline_id, number, steps, routes, entry_step_id, created_at, entry_rules)
            VALUES (${id(0x5f)}, ${PIPE}, 2, '[]', '[]', ${S_TODO}, 2, '[]')`,
      );
      this.item(itemN, { stepId: id(0x6f), versionId: id(0x5e) });
    },
    /** A second pipeline, whose way in asks for a `customer` field when `ruled`. */
    secondPipeline(ruled: boolean): void {
      db.run(
        sql`INSERT INTO pipelines (id, project_id, name, entry_step_id, entry_rules, created_at, updated_at, current_version_id)
            VALUES (${PIPE2}, ${PROJECT}, 'Support', ${S2_IN}, ${ruled ? JSON.stringify([{ kind: "field", field: "customer" }]) : "[]"}, 1, 1, ${null})`,
      );
      db.run(sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, is_terminal) VALUES (${S2_IN}, ${PIPE2}, 0, 'Triage', 'user', 0)`);
      db.run(sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, is_terminal) VALUES (${S2_NEXT}, ${PIPE2}, 1, 'Fix', 'user', 0)`);
    },
    /** Versions 1 and 2 of the board's pipeline (2 current, without "Build"), and 3 when asked. */
    versions(third = false): void {
      const step = (stepId: string, position: number, name: string, type: string) => ({
        id: stepId, pipelineId: PIPE, position, name, type, agentId: type === "agent" ? AGENT : null, entryAction: null, instructionsSummary: null, isTerminal: stepId === S_DONE, planMode: false,
      });
      const v1 = [step(S_TODO, 0, "To do", "user"), step(S_BUILD, 1, "Build", "agent"), step(S_DONE, 2, "Done", "user")];
      const v2 = [step(S_TODO, 0, "To do", "user"), step(S_DONE, 1, "Done", "user")];
      const version = (versionId: string, number: number, steps: unknown[]): void => {
        db.run(
          sql`INSERT INTO pipeline_versions (id, pipeline_id, number, steps, routes, entry_step_id, created_at, entry_rules)
              VALUES (${versionId}, ${PIPE}, ${number}, ${JSON.stringify(steps)}, '[]', ${S_TODO}, ${number}, '[]')`,
        );
      };
      version(V1, 1, v1);
      version(V2, 2, v2);
      if (third) version(V3, 3, v1);
      db.run(sql`UPDATE pipelines SET current_version_id = ${third ? V3 : V2} WHERE id = ${PIPE}`);
    },
    spec(n: number, spec: unknown): void {
      db.run(sql`UPDATE items SET spec = ${JSON.stringify(spec)} WHERE id = ${ITEM(n)}`);
    },
    consolidation(
      n: number,
      scopeKind: string,
      scopeId: string,
      startedAt: number,
      fields: { restoredAt?: number; retired?: string[]; written?: string[]; note?: string; status?: string } = {},
    ): void {
      db.run(
        sql`INSERT INTO memory_consolidations (id, scope_kind, scope_id, "trigger", status, started_at, finished_at, restored_at, retired_ids, written_ids, note)
            VALUES (${id(0x8000 + n)}, ${scopeKind}, ${scopeId}, 'schedule', ${fields.status ?? "succeeded"}, ${startedAt}, ${startedAt + 5}, ${fields.restoredAt ?? null},
                    ${JSON.stringify(fields.retired ?? [])}, ${JSON.stringify(fields.written ?? [])}, ${fields.note ?? null})`,
      );
    },
    workspace(workspaceId: string): void {
      db.run(
        sql`INSERT INTO workspaces (id, project_id, kind, config, position, created_at, updated_at)
            VALUES (${workspaceId}, ${PROJECT}, 'folder', '{"name":"docs","path":"/docs"}', 0, 1, 1)`,
      );
    },
    device(deviceId: string, personId: string): void {
      db.run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${personId}, 'Dana', 2, 0)`);
      db.run(sql`INSERT INTO devices (id, person_id, name, token_hash, created_at) VALUES (${deviceId}, ${personId}, 'Laptop', 'hash', 2)`);
    },
    pipeline(): void {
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
      step(S_DONE, 2, "Done", "user", true);
    },
    /** A version whose graph calls `Build` terminal, where the live row does not. */
    version(): void {
      const steps = [
        { id: S_TODO, name: "To do", isTerminal: false },
        { id: S_BUILD, name: "Built (v1)", isTerminal: true },
        { id: S_DONE, name: "Done", isTerminal: true },
      ];
      db.run(
        sql`INSERT INTO pipeline_versions (id, pipeline_id, number, steps, routes, entry_step_id, created_at, entry_rules)
            VALUES (${V1}, ${PIPE}, 1, ${JSON.stringify(steps)}, '[]', ${S_TODO}, 1, '[]')`,
      );
    },
    item(
      n: number,
      fields: {
        stepId?: string | null;
        pipelineId?: string | null;
        projectId?: string | null;
        typeId?: string;
        parentId?: string | null;
        versionId?: string | null;
        archivedAt?: number | null;
        heldAt?: number | null;
      } = {},
    ): void {
      const stepId = fields.stepId === undefined ? S_BUILD : fields.stepId;
      db.run(
        sql`INSERT INTO items (id, key, type_id, parent_id, title, body, project_id, spec, pipeline_id, step_id, pipeline_version_id, archived_at, held_at, created_at, updated_at)
            VALUES (${ITEM(n)}, ${`SHOP-${n}`}, ${fields.typeId ?? TYPE}, ${fields.parentId ?? null}, ${`Item ${n}`}, 'Body',
                    ${fields.projectId === undefined ? PROJECT : fields.projectId}, '{}',
                    ${fields.pipelineId === undefined ? (stepId === null ? null : PIPE) : fields.pipelineId}, ${stepId}, ${fields.versionId ?? null},
                    ${fields.archivedAt ?? null}, ${fields.heldAt ?? null}, 20, 20)`,
      );
    },
    run(n: number, itemN: number, status = "running"): void {
      db.run(
        sql`INSERT INTO runs (id, item_id, agent_id, action, step_id, status, started_at, synced_seq, updated_at)
            VALUES (${RUN(n)}, ${ITEM(itemN)}, ${AGENT}, 'implement', ${S_BUILD}, ${status}, 40, -1, 50)`,
      );
    },
    comment(n: number, itemN: number): void {
      db.run(
        sql`INSERT INTO comments (id, item_id, author_type, author_id, run_id, parent_id, body, kind, options, attachments, pinned, pinned_at, created_at)
            VALUES (${COMMENT(n)}, ${ITEM(itemN)}, 'agent', ${AGENT}, ${null}, ${null}, ${`Comment ${n}`}, 'note', ${null}, '[]', 0, ${null}, ${30 + n})`,
      );
    },
    /** The board every case starts from: one project, its pipeline, and the people and agent. */
    board(): void {
      this.local();
      this.project(PROJECT, "Shop");
      this.types();
      this.agent();
      this.pipeline();
    },
  };
}

// ---------------------------------------------------------------------------------------------
// The stand-in supervisor.

interface Asked {
  fn: string;
  args: unknown[];
  /** Absent where the method returns nothing. */
  returned?: unknown;
}

const DEFAULTS: Record<string, unknown> = {
  isPaused: false,
  activeRunCount: 0,
  finishingRunCount: 0,
  "itemLock.isHeld": false,
  dispatchBlockerFor: null,
  consolidateMemoryNow: { outcome: "started", message: "Consolidating now." },
  memoryConsolidationPending: null,
};

const VOID = new Set(["cancelRun", "pause", "resume", "notifyStateChange"]);

let script: Script = {};
let asked: Asked[] = [];

function ask(fn: string, args: unknown[]): unknown {
  const queue = script[fn];
  const answer = queue !== undefined && queue.length > 0 ? queue.shift() : DEFAULTS[fn];
  const entry: Asked = { fn, args: JSON.parse(JSON.stringify(args)) as unknown[] };
  if (!VOID.has(fn)) entry.returned = JSON.parse(JSON.stringify(answer ?? null)) as unknown;
  asked.push(entry);
  return VOID.has(fn) ? undefined : answer;
}

/** Only what these channels reach; anything else is a call this slice did not expect, and throws. */
const unexpected = (fn: string) => (): never => {
  throw new Error(`the stand-in supervisor was asked ${fn}`);
};

const engine: EngineHandle = {
  resumeItem: unexpected("resumeItem"),
  cancelRun: (...args: unknown[]) => void ask("cancelRun", args),
  steerRun: unexpected("steerRun"),
  pause: (...args: unknown[]) => void ask("pause", args),
  resume: (...args: unknown[]) => void ask("resume", args),
  isPaused: (...args: unknown[]) => ask("isPaused", args) as boolean,
  dispatchBlockerFor: (...args: unknown[]) => ask("dispatchBlockerFor", args) as ReturnType<EngineHandle["dispatchBlockerFor"]>,
  activeRunCount: (...args: unknown[]) => ask("activeRunCount", args) as number,
  finishingRunCount: (...args: unknown[]) => ask("finishingRunCount", args) as number,
  notifyStateChange: (...args: unknown[]) => void ask("notifyStateChange", args),
  itemLock: {
    isHeld: (...args: unknown[]) => ask("itemLock.isHeld", args) as boolean,
  } as unknown as EngineHandle["itemLock"],
  offerWork: unexpected("offerWork"),
  consolidateMemoryNow: (...args: unknown[]) => ask("consolidateMemoryNow", args) as ReturnType<NonNullable<EngineHandle["consolidateMemoryNow"]>>,
  memoryConsolidationPending: (...args: unknown[]) => ask("memoryConsolidationPending", args) as ReturnType<NonNullable<EngineHandle["memoryConsolidationPending"]>>,
};

// ---------------------------------------------------------------------------------------------
// The cases.

const stops = (...ids: string[]): { itemId: string; initiationId: string }[] => ids.map((itemId) => ({ itemId, initiationId: id(0x7000) }));

const CASES: Case[] = [
  {
    what: "runs:cancel: refused payloads, then a run stopped by hand",
    arrange: (r) => r.board(),
    calls: [
      { channel: "runs:cancel" },
      { channel: "runs:cancel", payload: null },
      { channel: "runs:cancel", payload: {} },
      { channel: "runs:cancel", payload: { runId: 7 } },
      { channel: "runs:cancel", payload: { runId: RUN(1), extra: true } },
      { channel: "runs:cancel", payload: { runId: "" } },
    ],
  },
  {
    what: "engine:pause, engine:resume and engine:status, as the supervisor answers",
    arrange: (r) => {
      r.board();
      r.setting("ui.activeProjectId", PROJECT);
    },
    calls: [
      { channel: "engine:pause" },
      { channel: "engine:pause", payload: null },
      { channel: "engine:pause", payload: { cancelRunning: "yes" } },
      { channel: "engine:pause", payload: {}, supervisor: { isPaused: [true], activeRunCount: [2], finishingRunCount: [1] } },
      { channel: "engine:status", supervisor: { isPaused: [true], activeRunCount: [1], finishingRunCount: [1] } },
      { channel: "engine:status", payload: {} },
      { channel: "engine:status", payload: null },
      { channel: "engine:pause", payload: { cancelRunning: true }, now: NOW + 5, supervisor: { isPaused: [true] } },
      { channel: "engine:resume", payload: {} },
      { channel: "engine:resume", supervisor: { isPaused: [false], activeRunCount: [3], finishingRunCount: [0] } },
      { channel: "engine:resume" },
      { channel: "engine:status" },
    ],
  },
  {
    what: "engine:pause on a pause already preferred, and a supervisor answering a count the contract refuses",
    arrange: (r) => {
      r.board();
      r.setting("engine.paused", true);
    },
    calls: [
      { channel: "engine:pause", payload: { cancelRunning: false }, supervisor: { isPaused: [false] } },
      { channel: "engine:status", supervisor: { activeRunCount: [-1] } },
      { channel: "engine:status", supervisor: { finishingRunCount: [1.5] } },
    ],
  },
  {
    what: "items:hold: refused payloads, a missing item, and holds with and without words",
    arrange: (r) => {
      r.board();
      r.item(1);
      r.item(2, { stepId: null });
      r.item(3, { stepId: MISSING });
      r.comment(1, 1);
    },
    calls: [
      { channel: "items:hold" },
      { channel: "items:hold", payload: null },
      { channel: "items:hold", payload: {} },
      { channel: "items:hold", payload: { itemId: ITEM(1), cancelActiveRun: "no", comment: 4 } },
      { channel: "items:hold", payload: { itemId: MISSING } },
      { channel: "items:hold", payload: { itemId: ITEM(1) } },
      { channel: "items:hold", payload: { itemId: ITEM(2), comment: "  Parking this until Monday.  " }, now: NOW + 10 },
      { channel: "items:hold", payload: { itemId: ITEM(3), comment: "@user have a look first" }, now: NOW + 20 },
      { channel: "items:hold", payload: { itemId: ITEM(1), comment: "   " }, now: NOW + 30 },
    ],
  },
  {
    what: "items:hold with a run in flight: refused unless the person confirms, and the lock alone",
    arrange: (r) => {
      r.board();
      r.item(1);
      r.item(2);
      r.item(3);
      r.run(1, 1, "running");
      r.run(2, 2, "queued");
      r.run(3, 3, "completed");
    },
    calls: [
      { channel: "items:hold", payload: { itemId: ITEM(1), comment: "Stop for now" } },
      { channel: "items:hold", payload: { itemId: ITEM(3) }, supervisor: { "itemLock.isHeld": [true] } },
      { channel: "items:hold", payload: { itemId: ITEM(3), cancelActiveRun: true }, supervisor: { "itemLock.isHeld": [true] } },
      { channel: "items:hold", payload: { itemId: ITEM(1), cancelActiveRun: true, comment: "Stop for now" }, now: NOW + 1 },
      { channel: "items:hold", payload: { itemId: ITEM(2), cancelActiveRun: true }, now: NOW + 2, supervisor: { "itemLock.isHeld": [true] } },
    ],
  },
  {
    what: "items:resume: refused payloads, a missing item, and what the supervisor says still holds",
    arrange: (r) => {
      r.board();
      r.item(1, { heldAt: 5 });
      r.item(2, { stepId: null, heldAt: 5 });
      r.item(3, { stepId: MISSING, heldAt: 5 });
      r.item(4, { heldAt: 5 });
      r.setting("engine.stopped-by-hand", stops(ITEM(1), ITEM(4)));
    },
    calls: [
      { channel: "items:resume" },
      { channel: "items:resume", payload: null },
      { channel: "items:resume", payload: { cancelActiveRun: 1 } },
      { channel: "items:resume", payload: { itemId: MISSING, cancelActiveRun: false } },
      { channel: "items:resume", payload: { itemId: ITEM(1) } },
      { channel: "items:resume", payload: { itemId: ITEM(2) }, now: NOW + 1, supervisor: { dispatchBlockerFor: [{ kind: "paused" }] } },
      {
        channel: "items:resume",
        payload: { itemId: ITEM(3) },
        now: NOW + 2,
        supervisor: { dispatchBlockerFor: [{ kind: "project_archived", projectId: PROJECT, projectName: "Shop" }] },
      },
      { channel: "items:resume", payload: { itemId: ITEM(4) }, now: NOW + 3, supervisor: { dispatchBlockerFor: [{ kind: "run_active", runId: RUN(9) }] } },
    ],
  },
  {
    what: "items:resume with a run in flight: refused, then cancelled when confirmed, the last stop cleared",
    arrange: (r) => {
      r.board();
      r.item(1, { heldAt: 5 });
      r.item(2, { heldAt: 5 });
      r.run(1, 1, "queued");
      r.run(2, 2, "failed");
      r.setting("engine.stopped-by-hand", stops(ITEM(1)));
    },
    calls: [
      { channel: "items:resume", payload: { itemId: ITEM(1) } },
      { channel: "items:resume", payload: { itemId: ITEM(2) }, supervisor: { "itemLock.isHeld": [true] } },
      { channel: "items:resume", payload: { itemId: ITEM(1), cancelActiveRun: true }, now: NOW + 4, supervisor: { dispatchBlockerFor: [{ kind: "held" }] } },
    ],
  },
  {
    what: "memory:consolidateNow: refused payloads, then each answer the supervisor gives",
    arrange: (r) => r.board(),
    calls: [
      { channel: "memory:consolidateNow" },
      { channel: "memory:consolidateNow", payload: {} },
      { channel: "memory:consolidateNow", payload: { scope: null } },
      { channel: "memory:consolidateNow", payload: { scope: { kind: "repository", id: "" } } },
      { channel: "memory:consolidateNow", payload: { scope: { kind: "project" } } },
      { channel: "memory:consolidateNow", payload: { scope: { kind: 3, id: 4 } } },
      { channel: "memory:consolidateNow", payload: { scope: { kind: "project", id: PROJECT, extra: 1 } } },
      {
        channel: "memory:consolidateNow",
        payload: { scope: { kind: "workspace", id: "w" } },
        supervisor: { consolidateMemoryNow: [{ outcome: "queued", behind: "pipeline", message: "Queued behind a run.", extra: true }] },
      },
      {
        channel: "memory:consolidateNow",
        payload: { scope: { kind: "container", id: ITEM(1) } },
        supervisor: { consolidateMemoryNow: [{ outcome: "already", state: "running", message: "Already running." }] },
      },
      {
        channel: "memory:consolidateNow",
        payload: { scope: { kind: "project", id: MISSING } },
        supervisor: { consolidateMemoryNow: [{ outcome: "refused", reason: "unknown_scope", message: "No such scope." }] },
      },
      {
        channel: "memory:consolidateNow",
        payload: { scope: { kind: "project", id: PROJECT } },
        supervisor: { consolidateMemoryNow: [{ outcome: "refused", reason: "sleeping", message: "Not a reason the contract has." }] },
      },
      {
        channel: "memory:consolidateNow",
        payload: { scope: { kind: "project", id: PROJECT } },
        supervisor: { consolidateMemoryNow: [{ outcome: "finished", message: "Not an outcome the contract has." }] },
      },
    ],
  },
  {
    what: "projects:archive: refused payloads, and each project that cannot be archived",
    arrange: (r) => {
      r.board();
      r.project(OTHER_PROJECT, "Managed", { managedAt: 9 });
      r.project(THIRD_PROJECT, "Moving", { adoptingAt: 9 });
      r.project(id(0x94), "Shelved", { archivedAt: 9 });
    },
    calls: [
      { channel: "projects:archive" },
      { channel: "projects:archive", payload: null },
      { channel: "projects:archive", payload: { projectId: 1, confirm: "yes" } },
      { channel: "projects:archive", payload: { projectId: MISSING } },
      { channel: "projects:archive", payload: { projectId: OTHER_PROJECT, confirm: true } },
      { channel: "projects:archive", payload: { projectId: THIRD_PROJECT } },
      { channel: "projects:archive", payload: { projectId: id(0x94) } },
    ],
  },
  {
    what: "projects:archive: the preview, then the archive, stopping each run and moving the window",
    arrange: (r) => {
      r.board();
      r.project(OTHER_PROJECT, "Garden", { createdAt: 2 });
      r.project(THIRD_PROJECT, "Old", { createdAt: 0, archivedAt: 3 });
      r.version();
      r.setting("ui.activeProjectId", PROJECT);
      r.setting("engine.stopped-by-hand", stops(ITEM(1), ITEM(6)));
      r.item(1);
      r.item(2, { stepId: S_DONE });
      r.item(3, { stepId: S_TODO, archivedAt: 9 });
      r.item(4, { stepId: null, typeId: CONTAINER_TYPE });
      r.item(5, { stepId: S_DONE, parentId: ITEM(4) });
      r.item(6, { stepId: S_TODO });
      r.item(7, { stepId: S_BUILD, versionId: V1 });
      r.item(8, { stepId: null, typeId: CONTAINER_TYPE });
      r.item(9, { stepId: MISSING, versionId: V1 });
      r.item(10, { projectId: OTHER_PROJECT });
      r.run(1, 1, "running");
      r.run(2, 6, "queued");
      r.run(3, 6, "running");
      r.run(4, 2, "completed");
      r.run(5, 10, "running");
      r.run(6, 9, "running");
    },
    calls: [
      { channel: "projects:archive", payload: { projectId: PROJECT } },
      { channel: "projects:archive", payload: { projectId: PROJECT, confirm: true, extra: 1 } },
      { channel: "projects:archive", payload: { projectId: PROJECT, confirm: true }, now: NOW + 1 },
    ],
  },
  {
    what: "projects:archive: the last live project, and a window that was on another one",
    arrange: (r) => {
      r.board();
      r.project(OTHER_PROJECT, "Garden", { createdAt: 2, archivedAt: 4 });
      r.setting("ui.activeProjectId", OTHER_PROJECT);
      r.item(1, { stepId: S_TODO });
    },
    calls: [{ channel: "projects:archive", payload: { projectId: PROJECT, confirm: true } }],
  },
  {
    what: "projects:archive: the window's project archived, the only other one already put away",
    arrange: (r) => {
      r.board();
      r.project(OTHER_PROJECT, "Garden", { createdAt: 0, archivedAt: 4 });
      r.setting("ui.activeProjectId", PROJECT);
    },
    calls: [{ channel: "projects:archive", payload: { projectId: PROJECT, confirm: true } }],
  },
  {
    what: "projects:archive: another project archived while the window shows this one",
    arrange: (r) => {
      r.board();
      r.project(OTHER_PROJECT, "Garden", { createdAt: 2 });
      r.setting("ui.activeProjectId", PROJECT);
    },
    calls: [{ channel: "projects:archive", payload: { projectId: OTHER_PROJECT, confirm: true } }],
  },
  {
    what: "agents:archive and agents:delete: refused payloads, agents that are gone, and agents a step still names",
    arrange: (r) => {
      r.board();
      r.another(GONE, "Gone", "implementer", { deletedAt: 7, archivedAt: 7 });
      r.another(VERSIONED, "Veteran", "reviewer");
      r.olderVersion(VERSIONED, 7);
    },
    calls: [
      { channel: "agents:archive" },
      { channel: "agents:archive", payload: null },
      { channel: "agents:archive", payload: { id: 1, confirm: "yes" } },
      { channel: "agents:delete", payload: {} },
      { channel: "agents:archive", payload: { id: MISSING } },
      { channel: "agents:delete", payload: { id: GONE, confirm: true } },
      { channel: "agents:archive", payload: { id: GONE } },
      { channel: "agents:archive", payload: { id: AGENT, confirm: true } },
      { channel: "agents:delete", payload: { id: AGENT } },
      { channel: "agents:archive", payload: { id: VERSIONED, confirm: true } },
      { channel: "agents:delete", payload: { id: VERSIONED, confirm: true } },
    ],
  },
  {
    what: "agents:archive: the preview, then the archive, each run in flight stopped",
    arrange: (r) => {
      r.board();
      r.another(HELPER, "Helper", "implementer", { attached: true });
      r.another(OPS, "Ops", "system", { config: { eoPreviewAgent: true } });
      r.item(1);
      r.item(2);
      r.runBy(1, 1, HELPER, "running");
      r.runBy(2, 2, HELPER, "queued");
      r.runBy(3, 2, HELPER, "running");
      r.runBy(4, 1, HELPER, "completed");
      r.runBy(5, 1, AGENT, "running");
      r.runBy(6, 9, HELPER, "running");
    },
    calls: [
      { channel: "agents:archive", payload: { id: HELPER } },
      { channel: "agents:archive", payload: { id: OPS } },
      { channel: "agents:archive", payload: { id: HELPER, confirm: true, extra: 1 }, now: NOW + 3 },
      { channel: "agents:archive", payload: { id: HELPER, confirm: true }, now: NOW + 4 },
    ],
  },
  {
    what: "agents:delete: the last system agent, an archived one, and the tombstone",
    arrange: (r) => {
      r.board();
      r.another(OPS, "Ops", "system", { attached: true });
      r.another(OTHER_OPS, "Ops two", "system", { enabled: false });
      r.another(SHELVED, "Shelved", "reviewer", { archivedAt: 6 });
      r.item(1);
      r.runBy(1, 1, OPS, "running");
    },
    calls: [
      { channel: "agents:delete", payload: { id: OPS } },
      { channel: "agents:delete", payload: { id: OPS, confirm: true }, now: NOW + 8 },
      { channel: "agents:delete", payload: { id: SHELVED, confirm: true }, now: NOW + 9 },
      { channel: "agents:archive", payload: { id: SHELVED, confirm: true } },
    ],
  },
  {
    what: "items:move: refused payloads, a missing item, and moves within the pipeline",
    arrange: (r) => {
      r.board();
      r.item(1, { stepId: S_TODO });
      r.item(2, { stepId: null, pipelineId: null });
      r.item(3);
      r.item(4);
      r.run(1, 3, "running");
    },
    calls: [
      { channel: "items:move" },
      { channel: "items:move", payload: {} },
      { channel: "items:move", payload: { actingDeviceId: 7, itemId: 1, toStepId: 2, toPipelineId: 3, cancelActiveRun: "x", comment: 5 } },
      { channel: "items:move", payload: { actingDeviceId: "d".repeat(101), itemId: ITEM(1), toStepId: S_BUILD } },
      { channel: "items:move", payload: { itemId: MISSING, toStepId: S_BUILD } },
      { channel: "items:move", payload: { itemId: ITEM(1), toStepId: S_BUILD, comment: "  Ready for the build.  " }, now: NOW + 1 },
      { channel: "items:move", payload: { itemId: ITEM(2), toStepId: S_TODO }, now: NOW + 2 },
      { channel: "items:move", payload: { itemId: ITEM(3), toStepId: S_DONE } },
      { channel: "items:move", payload: { itemId: ITEM(4), toStepId: S_DONE }, supervisor: { "itemLock.isHeld": [true] } },
      { channel: "items:move", payload: { itemId: ITEM(3), toStepId: S_DONE, cancelActiveRun: true, comment: "Done by hand" }, now: NOW + 3 },
      { channel: "items:move", payload: { itemId: ITEM(4), toStepId: S_TODO, cancelActiveRun: true }, now: NOW + 4, supervisor: { "itemLock.isHeld": [true] } },
      { channel: "items:move", payload: { itemId: ITEM(1), toStepId: MISSING }, now: NOW + 5 },
    ],
  },
  {
    what: "items:move to another pipeline: mismatched pairs, a way in that refuses, and one that lets in",
    arrange: (r) => {
      r.board();
      r.secondPipeline(true);
      r.item(1, { stepId: S_TODO });
      r.item(2, { stepId: S_TODO });
      r.spec(2, { customer: "Acme" });
    },
    calls: [
      { channel: "items:move", payload: { itemId: ITEM(1), toStepId: S_BUILD, toPipelineId: PIPE2 } },
      { channel: "items:move", payload: { itemId: ITEM(1), toStepId: MISSING, toPipelineId: PIPE2 } },
      { channel: "items:move", payload: { itemId: ITEM(1), toStepId: S2_IN, toPipelineId: MISSING } },
      { channel: "items:move", payload: { itemId: ITEM(1), toStepId: S2_IN, toPipelineId: PIPE2 } },
      { channel: "items:move", payload: { itemId: ITEM(1), toStepId: S_BUILD, toPipelineId: PIPE }, now: NOW + 1 },
      { channel: "items:move", payload: { itemId: ITEM(2), toStepId: S2_IN, toPipelineId: PIPE2 }, now: NOW + 2 },
    ],
  },
  {
    what: "items:move into an unruled pipeline, and a step the item's own version lacks",
    arrange: (r) => {
      r.board();
      r.secondPipeline(false);
      r.versions(true);
      r.item(1, { stepId: S_TODO, versionId: V2 });
      r.item(2, { stepId: S_TODO, versionId: V1 });
      r.item(3, { stepId: S_TODO });
    },
    calls: [
      { channel: "items:move", payload: { itemId: ITEM(1), toStepId: S_BUILD } },
      { channel: "items:move", payload: { itemId: ITEM(1), toStepId: MISSING } },
      { channel: "items:move", payload: { itemId: ITEM(1), toStepId: S_DONE, toPipelineId: PIPE }, now: NOW + 1 },
      { channel: "items:move", payload: { itemId: ITEM(2), toStepId: S_BUILD }, now: NOW + 1 },
      { channel: "items:move", payload: { itemId: ITEM(3), toStepId: S2_NEXT, toPipelineId: PIPE2, comment: "Over to support" }, now: NOW + 2 },
    ],
  },
  {
    what: "items:move with no local person",
    arrange: (r) => {
      r.project(PROJECT, "Shop");
      r.types();
      r.agent();
      r.pipeline();
      r.item(1, { stepId: S_TODO });
    },
    calls: [{ channel: "items:move", payload: { itemId: ITEM(1), toStepId: S_BUILD } }],
  },
  {
    what: "items:moveToVersion: refused payloads, items with nowhere to go, and a pipeline that files its first version",
    arrange: (r) => {
      r.board();
      r.item(1, { stepId: S_TODO });
      r.item(2, { archivedAt: 9 });
      r.item(3, { stepId: null, pipelineId: null });
    },
    calls: [
      { channel: "items:moveToVersion" },
      { channel: "items:moveToVersion", payload: { itemId: ITEM(1), version: 0 } },
      { channel: "items:moveToVersion", payload: { itemId: ITEM(1), version: 1.5, comment: 3 } },
      { channel: "items:moveToVersion", payload: { itemId: ITEM(1), version: 1e16 } },
      { channel: "items:moveToVersion", payload: { actingDeviceId: false, itemId: 4, version: "2" } },
      { channel: "items:moveToVersion", payload: { itemId: MISSING, version: 1 } },
      { channel: "items:moveToVersion", payload: { itemId: ITEM(2), version: 1 } },
      { channel: "items:moveToVersion", payload: { itemId: ITEM(3), version: 1 } },
      { channel: "items:moveToVersion", payload: { itemId: ITEM(1), version: 2 }, now: NOW + 1 },
      { channel: "items:moveToVersion", payload: { itemId: ITEM(1), version: 1 }, now: NOW + 2 },
    ],
  },
  {
    what: "items:moveToVersion between kept versions: refusals, a run in the way, and moves by whoever asked",
    arrange: (r) => {
      r.board();
      r.versions(true);
      r.device("device-1", id(0xa2));
      r.item(1, { stepId: S_TODO, versionId: V1 });
      r.item(2, { stepId: S_BUILD, versionId: V1 });
      r.item(3, { stepId: S_TODO, versionId: V1 });
      r.item(4, { stepId: S_TODO, versionId: V1 });
      r.item(5, { stepId: S_TODO, versionId: V1 });
      r.run(1, 3, "queued");
    },
    calls: [
      { channel: "items:moveToVersion", payload: { itemId: ITEM(1), version: 7 } },
      { channel: "items:moveToVersion", payload: { itemId: ITEM(2), version: 2 } },
      { channel: "items:moveToVersion", payload: { itemId: ITEM(3), version: 2 } },
      { channel: "items:moveToVersion", payload: { itemId: ITEM(4), version: 2 }, supervisor: { "itemLock.isHeld": [true] } },
      { channel: "items:moveToVersion", payload: { itemId: ITEM(1), version: 2, comment: "  The new rules apply.  " }, now: NOW + 1 },
      { channel: "items:moveToVersion", payload: { itemId: ITEM(4), version: 3, actingDeviceId: null }, now: NOW + 2 },
      { channel: "items:moveToVersion", payload: { itemId: ITEM(5), version: 3, actingDeviceId: "device-1" }, now: NOW + 3 },
      { channel: "items:moveToVersion", payload: { itemId: ITEM(2), version: 3, actingDeviceId: "unknown-device" }, now: NOW + 4 },
    ],
  },
  {
    what: "items:moveToVersion: already on the version asked for",
    arrange: (r) => {
      r.board();
      r.versions();
      r.run(9, 1, "completed");
      r.item(1, { stepId: S_TODO, versionId: V2 });
    },
    calls: [{ channel: "items:moveToVersion", payload: { itemId: ITEM(1), version: 2 } }],
  },
  {
    what: "memory:consolidations: refused payloads, and each kind of scope with the supervisor's queue",
    arrange: (r) => {
      r.board();
      r.workspace(id(0x81));
      r.item(1, { stepId: null, typeId: CONTAINER_TYPE });
      r.consolidation(1, "project", PROJECT, 100, { retired: ["a", "b"], written: ["c"], note: "Merged two." });
      r.consolidation(2, "project", PROJECT, 200, { restoredAt: 250 });
      r.consolidation(4, "project", PROJECT, 200);
      r.consolidation(3, "workspace", id(0x81), 150, { written: ["d"] });
      r.consolidation(5, "container", ITEM(1), 160);
      r.consolidation(6, "project", OTHER_PROJECT, 170, { status: "done" });
    },
    calls: [
      { channel: "memory:consolidations" },
      { channel: "memory:consolidations", payload: { scope: { kind: "team", id: "" } } },
      { channel: "memory:consolidations", payload: { scope: { kind: "project", id: PROJECT, extra: 1 } } },
      { channel: "memory:consolidations", payload: { scope: { kind: "workspace", id: id(0x81) } }, supervisor: { memoryConsolidationPending: ["queued"] } },
      { channel: "memory:consolidations", payload: { scope: { kind: "container", id: ITEM(1) } }, supervisor: { memoryConsolidationPending: ["running"] } },
      { channel: "memory:consolidations", payload: { scope: { kind: "workspace", id: MISSING } } },
      { channel: "memory:consolidations", payload: { scope: { kind: "project", id: PROJECT } }, supervisor: { memoryConsolidationPending: ["sleeping"] } },
      { channel: "memory:consolidations", payload: { scope: { kind: "project", id: OTHER_PROJECT } } },
    ],
  },
  {
    what: "projects:restore: refused payloads, a missing project, one not archived, and a restore",
    arrange: (r) => {
      r.board();
      r.project(OTHER_PROJECT, "Garden", { archivedAt: 9 });
      r.version();
      r.item(1, { projectId: OTHER_PROJECT, stepId: S_TODO });
      r.item(2, { projectId: OTHER_PROJECT, stepId: S_DONE });
      r.item(3, { projectId: OTHER_PROJECT, stepId: S_TODO, heldAt: 4 });
      r.item(4, { projectId: OTHER_PROJECT, stepId: S_BUILD, versionId: V1 });
      r.item(5, { projectId: OTHER_PROJECT, stepId: null, typeId: CONTAINER_TYPE });
    },
    calls: [
      { channel: "projects:restore" },
      { channel: "projects:restore", payload: { projectId: null } },
      { channel: "projects:restore", payload: { projectId: MISSING } },
      { channel: "projects:restore", payload: { projectId: PROJECT } },
      { channel: "projects:restore", payload: { projectId: OTHER_PROJECT, extra: 1 } },
      { channel: "projects:restore", payload: { projectId: OTHER_PROJECT } },
    ],
  },
];

// ---------------------------------------------------------------------------------------------
// Recording.

let handle: DbHandle;
let scratch: string;

beforeAll(async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  handle = openMigratedTestDb();
  const platform = fakePlatform();
  scratch = platform.userDataPath;
  const { registerAllHandlers } = await import("../ipc/handlers.js");
  registerAllHandlers(handle.db, engine, { platform });
});

afterAll(() => {
  clearHandlerRegistry();
  handle.close();
  removeScratch(scratch);
});

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;
const UUIDS = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/g;

/**
 * The ids a case minted (`uuidv7()`: comment ids, inside strings too) renamed in order of first
 * appearance, so the recording is the same on every run; what the rows or the payloads held is
 * kept. The replay renames both sides alike, as `ported.store.test.ts`'s does.
 */
function steadied(recorded: { tables: unknown; calls: Record<string, unknown>[]; after: unknown }): { calls: unknown[]; after: unknown } {
  const known = new Set<string>();
  const collect = (value: unknown): void => {
    if (typeof value === "string") known.add(value);
    else if (Array.isArray(value)) value.forEach(collect);
    else if (typeof value === "object" && value !== null) Object.values(value).forEach(collect);
  };
  collect(recorded.tables);
  for (const call of recorded.calls) collect(call.payload);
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
    calls: recorded.calls.map(({ channel, payload, now, ...made }) => ({ channel, ...(payload === undefined ? {} : { payload }), now, ...(rename(made) as object) })),
    after: rename(recorded.after),
  };
}

function snapshot(db: Db): Record<string, unknown[]> {
  return Object.fromEntries(TABLES.map((table) => [table, db.all(sql.raw(`SELECT * FROM "${table}" ORDER BY rowid`))]));
}

async function record(db: Db, recordedCase: Case): Promise<unknown> {
  db.run(sql`PRAGMA foreign_keys = OFF`);
  for (const table of [...TABLES].reverse()) db.run(sql.raw(`DELETE FROM "${table}"`));
  recordedCase.arrange(rows(db));
  // Enforced while the channels write, as `openDb` has it.
  db.run(sql`PRAGMA foreign_keys = ON`);
  const tables = snapshot(db);

  const heard: { fired: unknown[]; effects: unknown[]; pushes: unknown[] } = { fired: [], effects: [], pushes: [] };
  const listening = [
    onCommentPosted(db, (comment, context) => heard.fired.push({ bus: "commentPosted", comment, context })),
    onCommentPinned(db, (pinned) => heard.fired.push({ bus: "commentPinned", pinned })),
    onCommentsRemoved(db, (itemId) => heard.fired.push({ bus: "commentsRemoved", itemId })),
    onMentionSettled(db, (settled) => heard.fired.push({ bus: "mentionSettled", settled })),
    onTransitionApplied(db, (transition) => heard.fired.push({ bus: "transitionApplied", transition })),
    observeShellEffects(db, new Set(), (effect) => heard.effects.push(effect)),
    bridgePushChannels({ send: (wireChannel, payload) => heard.pushes.push({ channel: wireChannel.replace(/^push:/, ""), payload }) }),
  ];

  const calls: Record<string, unknown>[] = [];
  try {
    for (const call of recordedCase.calls) {
      const now = call.now ?? NOW;
      script = structuredClone(call.supervisor ?? {});
      asked = [];
      heard.fired = [];
      heard.effects = [];
      heard.pushes = [];
      vi.useFakeTimers({ toFake: ["Date"], now });
      let result: unknown;
      try {
        result = await dispatchIpc(call.channel, call.payload === undefined ? undefined : structuredClone(call.payload));
      } finally {
        vi.useRealTimers();
      }
      calls.push({
        channel: call.channel,
        ...(call.payload === undefined ? {} : { payload: call.payload }),
        now,
        result: JSON.parse(JSON.stringify(result)) as unknown,
        supervisor: asked,
        fired: JSON.parse(JSON.stringify(heard.fired)) as unknown,
        effects: JSON.parse(JSON.stringify(heard.effects)) as unknown,
        pushes: JSON.parse(JSON.stringify(heard.pushes)) as unknown,
      });
    }
  } finally {
    for (const stop of listening) stop();
  }
  return { what: recordedCase.what, tables, ...steadied({ tables, calls, after: snapshot(db) }) };
}

it("records what the core's channels answer, write, push and ask of the supervisor, as the Rust must", async () => {
  const cases: unknown[] = [];
  for (const recordedCase of CASES) cases.push(await record(handle.db, recordedCase));
  const called = new Set(CASES.flatMap((recordedCase) => recordedCase.calls.map((call) => call.channel)));
  if ([...called].sort().join() !== [...CHANNELS].sort().join()) throw new Error("every channel this slice ports must be recorded, and only those");
  holdTo("ported-core-channels.json", { channels: CHANNELS, tables: TABLES, cases });
});
