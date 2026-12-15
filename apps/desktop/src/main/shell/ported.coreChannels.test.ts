import { LOCAL_PERSON_ID, type IpcChannel } from "@eo/core";
import { sql } from "drizzle-orm";
import { afterAll, beforeAll, it, vi } from "vitest";
import type { Db, DbHandle } from "../db/client.js";
import { onCommentPinned, onCommentPosted, onCommentsRemoved, onMentionSettled } from "../db/commentEvents.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import { onTransitionApplied } from "../db/transitionEvents.js";
import type { ItemWorkDoors } from "../ipc/deleteItemCommand.js";
import type { RepositoryIndexDoors } from "../ipc/repositoryIntelligenceCommands.js";
import type { SuggestionDoors } from "../ipc/suggestionCommands.js";
import type { EngineHandle } from "../ipc/domainCommands.js";
import { bridgePushChannels } from "../ipc/push.js";
import { clearHandlerRegistry, dispatchIpc } from "../ipc/registry.js";
import { observeShellEffects } from "../ipc/shellEffects.js";
import { fakePlatform } from "../testing/platform.js";
import { holdTo } from "../testing/portedRecorder.js";
import { removeScratch } from "../testing/scratch.js";

/**
 * A module entry rule's verdict at a door the core runs (`items:move`, `items:decide`) is the
 * backend's `moduleEntryRefusal`, which the core asks over `call pack.modules.entryRefusal` (F1b):
 * `withModuleEntryChecks` is run here as the TypeScript runs it, each verdict kept in the pack's
 * table (a case's script may answer one in its place).
 */
const entryChecks = vi.hoisted(() => ({
  judged: (_args: Record<string, unknown>, verdict: string | null): string | null => verdict,
}));

vi.mock("../modules/entryChecks.js", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../modules/entryChecks.js")>();
  const { runWithEntryVerdicts } = await import("../db/repos/entryRulesRepo.js");
  const withModuleEntryChecks: typeof actual.withModuleEntryChecks = async (db, door, body, verdicts = new Map<string, string | null>()) => {
    for (let round = 0; round < 64; round += 1) {
      const { result, pending } = runWithEntryVerdicts(door, verdicts, body);
      const fresh = pending.filter((check) => !verdicts.has(check.fingerprint));
      if (fresh.length === 0) return result;
      for (const check of fresh) {
        const verdict = await actual.moduleEntryRefusal(db, check);
        verdicts.set(check.fingerprint, entryChecks.judged({ door: check.door, item: check.item, fromStepId: check.fromStepId, checks: check.checks }, verdict));
      }
    }
    return runWithEntryVerdicts(door, verdicts, body, { final: true }).result;
  };
  return { ...actual, withModuleEntryChecks };
});

/**
 * W7d S13a (rust/W7D.md): the core's channel handlers, part 1, recorded channel by channel for
 * `rust/eo-core/src/core/channels`.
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
const S_REVIEW = id(0x64);
const SUGGESTION_TYPE = id(0x73);
const AUTHOR = id(0xa1);
const OTHER_TYPE = id(0x74);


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
  "run_events",
  "side_calls",
  "item_deps",
  "attachment_removals",
  "jobs",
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
  "items:decide",
  "items:delete",
  "projects:delete",
  "repositoryIntelligence:initializeRepositoryIndex",
  "repositoryIntelligence:syncRepositoryIndex",
  "repositoryIntelligence:rebuildRepositoryIndex",
  "record:work",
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
  /** What the pack and Jira answer a delete (`ItemWorkDoors`, the core's `call pack.items.*`). */
  pack?: Script;
  /** `setTimeout` faked too and run out, for a handler that polls (Rebuild waiting for a run to let go). */
  timers?: boolean;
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
    /** The second pipeline's way in held to a module this installation does not have. */
    moduleRuled(): void {
      db.run(sql`UPDATE pipelines SET entry_rules = ${JSON.stringify([{ kind: "module", module: "gatekeeper", message: "A gatekeeper's pass" }])} WHERE id = ${PIPE2}`);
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
    versionWith(versionId: string, number: number, steps: unknown[], routes: unknown[]): void {
      db.run(
        sql`INSERT INTO pipeline_versions (id, pipeline_id, number, steps, routes, entry_step_id, created_at, entry_rules)
            VALUES (${versionId}, ${PIPE}, ${number}, ${JSON.stringify(steps)}, ${JSON.stringify(routes)}, ${S_TODO}, ${number}, '[]')`,
      );
    },
    current(versionId: string): void {
      db.run(sql`UPDATE pipelines SET current_version_id = ${versionId} WHERE id = ${PIPE}`);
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
    /**
     * A human step, "Review", deciding between four results: approving to Done, sending back to
     * Build (a reason required), asking for a person's attention, and one with no route out;
     * `handOff` adds a fifth routed into the second pipeline's way in.
     */
    review(handOff = false): void {
      const results = [
        { key: "approved", label: "Approve", tone: "success", requiresComment: false },
        { key: "send_back", label: "Send back", tone: "danger", requiresComment: true },
        { key: "ask", label: "Ask", tone: "info", requiresComment: false },
        { key: "lost", label: "Lost", tone: "warning", requiresComment: false },
        ...(handOff ? [{ key: "escalate", label: "Escalate", tone: "warning", requiresComment: false }] : []),
      ];
      db.run(
        sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, is_terminal, results)
            VALUES (${S_REVIEW}, ${PIPE}, 3, 'Review', 'user', 0, ${JSON.stringify(results)})`,
      );
      const route = (n: number, key: string, label: string, tone: string, target: string): void => {
        db.run(
          sql`INSERT INTO step_routes (id, pipeline_id, from_step_id, result_key, label, tone, target, position)
              VALUES (${id(0x3000 + n)}, ${PIPE}, ${S_REVIEW}, ${key}, ${label}, ${tone}, ${target}, ${n})`,
        );
      };
      route(1, "approved", "Approve", "success", S_DONE);
      route(2, "send_back", "Send back", "danger", S_BUILD);
      route(3, "ask", "Ask", "info", "user_attention");
      if (handOff) route(4, "escalate", "Escalate", "warning", S2_IN);
    },
    /** The record's suggestion type (`eo:pipeline_change`), and an author who is not the local person. */
    suggestions(): void {
      db.run(
        sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at)
            VALUES (${SUGGESTION_TYPE}, ${PROJECT}, 'eo', 'pipeline_change', 'Suggestion', 'Suggestions', 0, '[]', '{}', 1)`,
      );
      db.run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${AUTHOR}, 'Ari', 2, 0)`);
    },
    otherType(): void {
      db.run(
        sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at)
            VALUES (${OTHER_TYPE}, ${OTHER_PROJECT}, 'developer', 'story', 'Story', 'Stories', 0, '[]', '{}', 1)`,
      );
    },
    createdBy(n: number, personId: string): void {
      db.run(sql`UPDATE items SET created_by = ${personId} WHERE id = ${ITEM(n)}`);
    },
    trial(n: number): void {
      db.run(sql`UPDATE items SET trial_at = 5 WHERE id = ${ITEM(n)}`);
    },
    /** What a run leaves behind: its events, a side call in it, and a comment it wrote on `onItemN`. */
    trail(runN: number, itemN: number, onItemN: number): void {
      db.run(sql`INSERT INTO run_events (run_id, seq, ts, type, payload) VALUES (${RUN(runN)}, 1, 41, 'text', '{"text":"Working."}')`);
      db.run(sql`INSERT INTO run_events (run_id, seq, ts, type, payload) VALUES (${RUN(runN)}, 2, 42, 'text', '{"text":"Still."}')`);
      db.run(
        sql`INSERT INTO side_calls (id, purpose, project_id, item_id, run_id, backend, started_at, duration_ms, outcome)
            VALUES (${id(0x6000 + runN)}, 'memory_extract', ${PROJECT}, ${null}, ${RUN(runN)}, 'claude', 43, 5, 'succeeded')`,
      );
      db.run(
        sql`INSERT INTO comments (id, item_id, author_type, author_id, run_id, parent_id, body, kind, options, attachments, pinned, pinned_at, created_at)
            VALUES (${COMMENT(0x100 + runN)}, ${ITEM(onItemN)}, 'agent', ${AGENT}, ${RUN(runN)}, ${null}, 'Left on another item.', 'note', ${null}, '[]', 0, ${null}, 44)`,
      );
      void itemN;
    },
    /** A file on a comment of the item, and one on the item itself, neither on disk. */
    files(itemN: number, commentN: number): void {
      db.run(
        sql`INSERT INTO attachments (id, item_id, comment_id, storage_path, name, mime_type, size, managed, created_at)
            VALUES (${id(0x7100 + itemN)}, ${ITEM(itemN)}, ${COMMENT(commentN)}, ${`/nonexistent/eo-ported/${itemN}-a.png`}, 'a.png', 'image/png', 3, 1, 45)`,
      );
      db.run(
        sql`INSERT INTO attachments (id, item_id, comment_id, storage_path, name, mime_type, size, managed, created_at)
            VALUES (${id(0x7200 + itemN)}, ${ITEM(itemN)}, ${null}, ${`/nonexistent/eo-ported/${itemN}-b.txt`}, 'b.txt', 'text/plain', 3, 0, 46)`,
      );
      db.run(sql`INSERT INTO attachment_removals (attachment_id, item_id, removed_at) VALUES (${id(0x7300 + itemN)}, ${ITEM(itemN)}, 47)`);
    },
    mention(commentN: number): void {
      db.run(
        sql`INSERT INTO comment_mentions (comment_id, target_type, target_id, status)
            VALUES (${COMMENT(commentN)}, 'human', ${LOCAL_PERSON_ID}, 'open')`,
      );
    },
    dep(itemN: number, onN: number): void {
      db.run(sql`INSERT INTO item_deps (item_id, depends_on_id) VALUES (${ITEM(itemN)}, ${ITEM(onN)})`);
    },
    jira(itemN: number, key: string, sync = true): void {
      db.run(
        sql`INSERT INTO item_extensions (item_id, extension, data, updated_at)
            VALUES (${ITEM(itemN)}, 'jira', ${JSON.stringify({ key, id: null, sync, pullPending: false })}, 1)`,
      );
    },
    /** A job the conversation `itemN` made, and a webhook waiver on the pipeline with no webhook job left. */
    discussionJob(itemN: number): void {
      db.run(
        sql`INSERT INTO jobs (id, project_id, name, "trigger", pipeline_id, owner_id, created_at, updated_at)
            VALUES (${id(0x9100)}, ${PROJECT}, 'From the chat', ${JSON.stringify({ kind: "from-discussion", conversationId: ITEM(itemN) })}, ${PIPE}, ${LOCAL_PERSON_ID}, 1, 1)`,
      );
      db.run(sql`UPDATE pipelines SET webhook_unattended = 1 WHERE id = ${PIPE}`);
    },
    projectAgent(agentId: string, projectId: string, archivedAt: number | null = null): void {
      db.run(
        sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, updated_at, project_id, archived_at, revision)
            VALUES (${agentId}, 'Helper', 'implementer', 'claude', 'm', 'x', '{}', 1, 0, ${projectId}, ${archivedAt}, 2)`,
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
  "itemLock.acquire": true,
  dispatchBlockerFor: null,
  offerWork: [],
  consolidateMemoryNow: { outcome: "started", message: "Consolidating now." },
  memoryConsolidationPending: null,
};

const VOID = new Set(["cancelRun", "pause", "resume", "notifyStateChange", "itemLock.release"]);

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
    // The claim the repository index channels hold (F1b): its release kept as a call of its own.
    acquire: (itemId: string) => (ask("itemLock.acquire", [itemId]) === true ? () => void ask("itemLock.release", [itemId]) : null),
  } as unknown as EngineHandle["itemLock"],
  offerWork: (...args: unknown[]) => Promise.resolve(ask("offerWork", args)) as ReturnType<EngineHandle["offerWork"]>,
  consolidateMemoryNow: (...args: unknown[]) => ask("consolidateMemoryNow", args) as ReturnType<NonNullable<EngineHandle["consolidateMemoryNow"]>>,
  memoryConsolidationPending: (...args: unknown[]) => ask("memoryConsolidationPending", args) as ReturnType<NonNullable<EngineHandle["memoryConsolidationPending"]>>,
};

// ---------------------------------------------------------------------------------------------
// The stand-in pack: what a delete asks of git and Jira, kept as the table the Rust replay answers
// its own `call pack.items.*` from, each method with the argument object the core sends.

let packScript: Script = {};
let packAsked: Asked[] = [];

const PACK_DEFAULTS: Record<string, unknown> = {
  heldWorktrees: [],
  removeWorktree: { removed: true },
  releaseReferenceCheckouts: null,
  deleteJiraIssue: { outcome: "deleted" },
  prepare: { ok: false, problem: "EO has no note of that repository index. It may have been removed since this screen was loaded." },
  finish: { ok: true, index: null, problem: null },
  refusal: null,
  settle: null,
};

function askPack(fn: string, args: Record<string, unknown>): unknown {
  const queue = packScript[fn];
  const answer = queue !== undefined && queue.length > 0 ? queue.shift() : PACK_DEFAULTS[fn];
  packAsked.push({ fn, args: [JSON.parse(JSON.stringify(args)) as unknown], returned: JSON.parse(JSON.stringify(answer ?? null)) as unknown });
  return answer;
}

const itemWorkDoors: ItemWorkDoors = {
  heldWorktrees: (doomed) =>
    Promise.resolve(askPack("heldWorktrees", { doomed: doomed.map((item) => ({ key: item.key, workspaceId: item.workspaceId })) }) as never),
  removeWorktree: (entry, force) => Promise.resolve(askPack("removeWorktree", { entry, force }) as never),
  releaseReferenceCheckouts: (item) => {
    askPack("releaseReferenceCheckouts", { item: { id: item.id, key: item.key } });
    return Promise.resolve();
  },
  deleteJiraIssue: (projectId, jiraKey) => Promise.resolve(askPack("deleteJiraIssue", { projectId, jiraKey }) as never),
  deleteJiraComment: (projectId, jiraKey, jiraCommentId) =>
    Promise.resolve(askPack("deleteJiraComment", { projectId, jiraKey, jiraCommentId }) as never),
};

/** The developer pack's indexer either side of the claim (the core's `call pack.repositoryIndex.*`, F1b). */
const repositoryIndexDoors: RepositoryIndexDoors = {
  prepare: (id, verb) => Promise.resolve(askPack("prepare", { id, verb }) as never),
  finish: (id, verb, refused) => Promise.resolve(askPack("finish", { id, verb, refused }) as never),
};

/** What approving a suggestion asks (the core's `call pack.suggestions.*`, F1b). */
const suggestionDoors: SuggestionDoors = {
  refusal: (itemId, resultKey) => askPack("refusal", { itemId, resultKey }) as string | null,
  settle: (itemId, resultKey, actingDeviceId) => {
    askPack("settle", { itemId, resultKey, ...(actingDeviceId === undefined ? {} : { actingDeviceId }) });
  },
};

entryChecks.judged = (args, verdict) => {
  const scripted = packScript["entryRefusal"];
  const answer = scripted !== undefined && scripted.length > 0 ? (scripted.shift() as string | null) : verdict;
  packAsked.push({ fn: "entryRefusal", args: [JSON.parse(JSON.stringify(args)) as unknown], returned: answer });
  return answer;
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
    what: "items:decide: refused payloads, a missing item, and each refusal before anything is written",
    arrange: (r) => {
      r.board();
      r.review();
      r.item(1, { stepId: S_REVIEW });
      r.item(2, { stepId: S_BUILD });
      r.item(3, { stepId: null, typeId: CONTAINER_TYPE });
      r.item(4, { stepId: S_REVIEW });
      r.run(1, 4, "running");
      r.item(5, { stepId: S_REVIEW });
    },
    calls: [
      { channel: "items:decide" },
      { channel: "items:decide", payload: { itemId: ITEM(1) } },
      { channel: "items:decide", payload: { itemId: 7, resultKey: null, comment: 3 } },
      { channel: "items:decide", payload: { itemId: ITEM(1), resultKey: "approved", actingAgentId: "x".repeat(101) } },
      { channel: "items:decide", payload: { itemId: MISSING, resultKey: "approved" } },
      { channel: "items:decide", payload: { itemId: ITEM(2), resultKey: "approved" } },
      { channel: "items:decide", payload: { itemId: ITEM(3), resultKey: "approved" } },
      { channel: "items:decide", payload: { itemId: ITEM(1), resultKey: "nope" } },
      { channel: "items:decide", payload: { itemId: ITEM(1), resultKey: "send_back", comment: "   " } },
      { channel: "items:decide", payload: { itemId: ITEM(4), resultKey: "approved" } },
      { channel: "items:decide", payload: { itemId: ITEM(5), resultKey: "approved" }, supervisor: { "itemLock.isHeld": [true] } },
      { channel: "items:decide", payload: { itemId: ITEM(1), resultKey: "ask" } },
      { channel: "items:decide", payload: { itemId: ITEM(1), resultKey: "lost" } },
      { channel: "items:decide", payload: { itemId: ITEM(1), resultKey: "approved", actingAgentId: MISSING } },
    ],
  },
  {
    what: "items:decide: approving and sending back, each with its comment before the move",
    arrange: (r) => {
      r.board();
      r.review();
      r.item(1, { stepId: S_REVIEW });
      r.item(2, { stepId: S_REVIEW });
      r.item(3, { stepId: S_REVIEW });
      r.run(1, 3, "completed");
    },
    calls: [
      { channel: "items:decide", payload: { itemId: ITEM(1), resultKey: "approved" } },
      { channel: "items:decide", payload: { itemId: ITEM(2), resultKey: "send_back", comment: "  The Q3 number is wrong. " }, now: NOW + 7 },
      { channel: "items:decide", payload: { itemId: ITEM(3), resultKey: "approved", comment: "Looks right.", extra: true }, now: NOW + 9 },
    ],
  },
  {
    what: "items:decide: a hand-off into another pipeline, refused by its way in and then let through",
    arrange: (r) => {
      r.board();
      r.secondPipeline(true);
      r.review(true);
      r.item(1, { stepId: S_REVIEW });
      r.item(2, { stepId: S_REVIEW });
      r.spec(2, { customer: "Acme" });
    },
    calls: [
      { channel: "items:decide", payload: { itemId: ITEM(1), resultKey: "escalate" } },
      { channel: "items:decide", payload: { itemId: ITEM(2), resultKey: "escalate", comment: "Theirs now." } },
    ],
  },
  {
    what: "items:decide: a hand-off into another pipeline whose way in asks nothing",
    arrange: (r) => {
      r.board();
      r.secondPipeline(false);
      r.review(true);
      r.item(1, { stepId: S_REVIEW });
    },
    calls: [{ channel: "items:decide", payload: { itemId: ITEM(1), resultKey: "escalate", comment: "Theirs now." } }],
  },
  {
    what: "items:decide: the system agent pressing it, on a trial item and on live work",
    arrange: (r) => {
      r.board();
      r.review();
      r.another(OPS, "System", "system", { config: { adminTools: true } });
      r.item(1, { stepId: S_REVIEW });
      r.trial(1);
      r.item(2, { stepId: S_REVIEW });
      r.item(3, { stepId: S_REVIEW });
      r.trial(3);
    },
    calls: [
      { channel: "items:decide", payload: { itemId: ITEM(1), resultKey: "approved", actingAgentId: OPS } },
      { channel: "items:decide", payload: { itemId: ITEM(2), resultKey: "send_back", comment: "Wrong figure.", actingAgentId: OPS } },
      { channel: "items:decide", payload: { itemId: ITEM(3), resultKey: "send_back", comment: "", actingAgentId: OPS } },
    ],
  },
  {
    what: "items:decide: sending a suggestion back reaches its author, and nobody when the author decides",
    arrange: (r) => {
      r.board();
      r.review();
      r.suggestions();
      r.item(1, { stepId: S_REVIEW, typeId: SUGGESTION_TYPE });
      r.createdBy(1, AUTHOR);
      r.item(2, { stepId: S_REVIEW, typeId: SUGGESTION_TYPE });
      r.createdBy(2, LOCAL_PERSON_ID);
    },
    calls: [
      { channel: "items:decide", payload: { itemId: ITEM(1), resultKey: "send_back", comment: "Why drop the review step?" } },
      { channel: "items:decide", payload: { itemId: ITEM(2), resultKey: "send_back", comment: "Not yet." } },
    ],
  },
  {
    what: "items:decide: an item on an older version decides by that version's routes",
    arrange: (r) => {
      r.board();
      r.review();
      const steps = [
        { id: S_TODO, pipelineId: PIPE, position: 0, name: "To do", type: "user", agentId: null, entryAction: null, instructionsSummary: null, isTerminal: false, planMode: false },
        { id: S_DONE, pipelineId: PIPE, position: 1, name: "Done", type: "user", agentId: null, entryAction: null, instructionsSummary: null, isTerminal: true, planMode: false },
        {
          id: S_REVIEW, pipelineId: PIPE, position: 2, name: "Review (v1)", type: "user", agentId: null, entryAction: null, instructionsSummary: null, isTerminal: false, planMode: false,
          results: [{ key: "approved", label: "Ship it", tone: "success", requiresComment: false }],
        },
      ];
      const routes = [{ id: id(0x3100), pipelineId: PIPE, fromStepId: S_REVIEW, resultKey: "approved", label: "Ship it", tone: "success", target: S_TODO, position: 0 }];
      r.versionWith(V1, 1, steps, routes);
      r.versionWith(V2, 2, [], []);
      r.current(V2);
      r.item(1, { stepId: S_REVIEW, versionId: V1 });
    },
    calls: [{ channel: "items:decide", payload: { itemId: ITEM(1), resultKey: "approved" } }],
  },
  {
    what: "items:delete: refused payloads, a missing item, and a run in flight refused",
    arrange: (r) => {
      r.board();
      r.item(1, { stepId: S_BUILD });
      r.run(1, 1, "running");
      r.item(2, { stepId: null, typeId: CONTAINER_TYPE });
      r.item(3, { stepId: S_BUILD, parentId: ITEM(2) });
      r.item(4, { stepId: S_BUILD, parentId: ITEM(2) });
      r.run(2, 3, "queued");
      r.run(3, 4, "running");
    },
    calls: [
      { channel: "items:delete" },
      { channel: "items:delete", payload: { itemId: 3, cancelActiveRun: "yes" } },
      { channel: "items:delete", payload: { itemId: MISSING } },
      { channel: "items:delete", payload: { itemId: ITEM(1) } },
      { channel: "items:delete", payload: { itemId: ITEM(2), deleteInJira: true } },
      { channel: "items:delete", payload: { itemId: ITEM(4) } },
    ],
  },
  {
    what: "items:delete: a feature with its stories, a run stopped, and everything written about them gone",
    arrange: (r) => {
      r.board();
      r.item(1, { stepId: null, typeId: CONTAINER_TYPE });
      r.item(2, { stepId: S_BUILD, parentId: ITEM(1) });
      r.item(3, { stepId: S_DONE, parentId: ITEM(1), archivedAt: 9 });
      r.item(4, { stepId: S_TODO });
      r.run(1, 2, "running");
      r.run(2, 3, "completed");
      r.trail(1, 2, 4);
      r.comment(1, 2);
      r.mention(1);
      r.comment(2, 4);
      r.files(2, 1);
      r.dep(4, 2);
      r.dep(2, 4);
      r.discussionJob(1);
      r.setting("ui.activeProjectId", PROJECT);
    },
    calls: [
      {
        channel: "items:delete",
        payload: { itemId: ITEM(1), cancelActiveRun: true },
        pack: { heldWorktrees: [[{ key: "SHOP-2", path: "/work/SHOP-2", config: { repoPath: "/repo", baseBranch: "main" }, uncommittedChanges: 0 }]] },
      },
    ],
  },
  {
    what: "items:delete: uncommitted work refused, then discarded, one checkout left behind",
    arrange: (r) => {
      r.board();
      r.item(1, { stepId: null, typeId: CONTAINER_TYPE });
      r.item(2, { stepId: S_BUILD, parentId: ITEM(1) });
      r.item(3, { stepId: S_BUILD, parentId: ITEM(1) });
    },
    calls: [
      {
        channel: "items:delete",
        payload: { itemId: ITEM(1) },
        pack: { heldWorktrees: [[{ key: "SHOP-2", path: "/work/SHOP-2", config: { repoPath: "/repo", baseBranch: "main" }, uncommittedChanges: 1 }, { key: "SHOP-3", path: "/work/SHOP-3", config: { repoPath: "/repo", baseBranch: "main" }, uncommittedChanges: 4 }]] },
      },
      {
        channel: "items:delete",
        payload: { itemId: ITEM(1), discardUncommitted: true },
        pack: {
          heldWorktrees: [[{ key: "SHOP-2", path: "/work/SHOP-2", config: { repoPath: "/repo", baseBranch: "main" }, uncommittedChanges: 1 }, { key: "SHOP-3", path: "/work/SHOP-3", config: { repoPath: "/repo", baseBranch: "main" }, uncommittedChanges: 0 }]],
          removeWorktree: [{ removed: true }, { removed: false, reason: "git worktree remove failed: locked" }],
        },
      },
    ],
  },
  {
    what: "items:delete: the mirrored issues deleted children first, one silenced, one unconnected, one refused",
    arrange: (r) => {
      r.board();
      r.item(1, { stepId: null, typeId: CONTAINER_TYPE });
      r.item(2, { stepId: S_BUILD, parentId: ITEM(1) });
      r.item(3, { stepId: S_BUILD, parentId: ITEM(1) });
      r.item(4, { stepId: S_BUILD, parentId: ITEM(1) });
      r.jira(1, "JIRA-1");
      r.jira(2, "JIRA-2", false);
      r.jira(3, "JIRA-3");
      r.jira(4, "JIRA-4");
      r.item(5, { stepId: S_TODO });
      r.jira(5, "JIRA-5", false);
      r.item(6, { stepId: S_TODO });
    },
    calls: [
      {
        channel: "items:delete",
        payload: { itemId: ITEM(1), deleteInJira: true },
        pack: {
          deleteJiraIssue: [
            { outcome: "unconnected", problem: "This project is not connected to Jira." },
            { outcome: "deleted" },
            { outcome: "failed", problem: "Jira answered 403: You do not have permission to delete issues." },
          ],
        },
      },
      { channel: "items:delete", payload: { itemId: ITEM(5), deleteInJira: true } },
      { channel: "items:delete", payload: { itemId: ITEM(6), deleteInJira: true } },
    ],
  },
  {
    what: "projects:delete: refused payloads, a missing project, one on the record and one moving there",
    arrange: (r) => {
      r.board();
      r.project(OTHER_PROJECT, "Garden", { managedAt: 5 });
      r.project(THIRD_PROJECT, "Annex", { adoptingAt: 6 });
    },
    calls: [
      { channel: "projects:delete" },
      { channel: "projects:delete", payload: { projectId: PROJECT, confirm: 1 } },
      { channel: "projects:delete", payload: { projectId: MISSING } },
      { channel: "projects:delete", payload: { projectId: OTHER_PROJECT, confirm: true } },
      { channel: "projects:delete", payload: { projectId: THIRD_PROJECT } },
    ],
  },
  {
    what: "projects:delete: a delete the database refuses (an item elsewhere is of one of the project's types), rolled back whole",
    arrange: (r) => {
      r.board();
      r.project(OTHER_PROJECT, "Garden", { createdAt: 2 });
      r.version();
      r.item(1, { stepId: null, typeId: CONTAINER_TYPE });
      r.item(2, { stepId: S_BUILD, parentId: ITEM(1) });
      r.item(3, { stepId: S_DONE, parentId: ITEM(1) });
      r.item(4, { stepId: S_TODO, archivedAt: 8 });
      r.item(5, { stepId: S_BUILD, versionId: V1 });
      r.item(6, { stepId: S_TODO, projectId: OTHER_PROJECT, pipelineId: null });
      r.run(1, 2, "running");
      r.run(2, 2, "queued");
      r.run(3, 5, "running");
      r.trail(1, 2, 6);
      r.projectAgent(HELPER, PROJECT);
      r.projectAgent(VERSIONED, PROJECT, 3);
      r.setting("ui.activeProjectId", PROJECT);
    },
    calls: [
      {
        channel: "projects:delete",
        payload: { projectId: PROJECT },
        pack: { heldWorktrees: [[{ key: "SHOP-2", path: "/work/SHOP-2", config: { repoPath: "/repo", baseBranch: "main" }, uncommittedChanges: 2 }, { key: "SHOP-5", path: "/work/SHOP-5", config: { repoPath: "/repo", baseBranch: "main" }, uncommittedChanges: 0 }]] },
      },
      {
        channel: "projects:delete",
        payload: { projectId: PROJECT, confirm: true },
        now: NOW + 11,
        pack: {
          heldWorktrees: [[{ key: "SHOP-2", path: "/work/SHOP-2", config: { repoPath: "/repo", baseBranch: "main" }, uncommittedChanges: 2 }]],
          removeWorktree: [{ removed: false, reason: "The checkout is in use." }],
        },
      },
    ],
  },
  {
    what: "projects:delete: the preview, then the project, its items, archived ones too, and its agents put away",
    arrange: (r) => {
      r.board();
      r.project(OTHER_PROJECT, "Garden", { createdAt: 2 });
      r.otherType();
      r.version();
      r.item(1, { stepId: null, typeId: CONTAINER_TYPE });
      r.item(2, { stepId: S_BUILD, parentId: ITEM(1) });
      r.item(3, { stepId: S_DONE, parentId: ITEM(1) });
      r.item(4, { stepId: S_TODO, archivedAt: 8 });
      r.item(5, { stepId: S_BUILD, versionId: V1 });
      r.item(6, { stepId: null, projectId: OTHER_PROJECT, pipelineId: null, typeId: OTHER_TYPE });
      r.run(1, 2, "running");
      r.run(3, 5, "running");
      r.trail(1, 2, 6);
      r.files(5, 9);
      r.comment(9, 5);
      r.projectAgent(HELPER, PROJECT);
      r.projectAgent(VERSIONED, PROJECT, 3);
      r.setting("ui.activeProjectId", PROJECT);
    },
    calls: [
      {
        channel: "projects:delete",
        payload: { projectId: PROJECT },
        pack: { heldWorktrees: [[{ key: "SHOP-2", path: "/work/SHOP-2", config: { repoPath: "/repo", baseBranch: "main" }, uncommittedChanges: 2 }]] },
      },
      {
        channel: "projects:delete",
        payload: { projectId: PROJECT, confirm: true },
        now: NOW + 11,
        pack: {
          heldWorktrees: [[{ key: "SHOP-2", path: "/work/SHOP-2", config: { repoPath: "/repo", baseBranch: "main" }, uncommittedChanges: 2 }]],
          removeWorktree: [{ removed: false, reason: "The checkout is in use." }],
        },
      },
    ],
  },
  {
    what: "projects:delete: the last project, empty, and the window left on none",
    arrange: (r) => {
      r.local();
      r.project(PROJECT, "Shop");
      r.setting("ui.activeProjectId", PROJECT);
    },
    calls: [{ channel: "projects:delete", payload: { projectId: PROJECT, confirm: true } }],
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
  {
    what: "items:decide: approving a suggestion asks whether it can be published, and publishes it after the comment and before the move",
    arrange: (r) => {
      r.board();
      r.review();
      r.suggestions();
      r.item(1, { stepId: S_REVIEW, typeId: SUGGESTION_TYPE });
      r.createdBy(1, AUTHOR);
    },
    calls: [
      {
        channel: "items:decide",
        payload: { itemId: ITEM(1), resultKey: "approved" },
        pack: { refusal: ["The pipeline this changes is not on this server any more, so there is nothing to publish it to."] },
      },
      { channel: "items:decide", payload: { itemId: ITEM(1), resultKey: "approved", comment: "Ship it." }, now: NOW + 3 },
    ],
  },
  {
    what: "items:move and items:decide into a pipeline held by a module entry rule: the check asked, and its verdict",
    arrange: (r) => {
      r.board();
      r.secondPipeline(false);
      r.moduleRuled();
      r.review(true);
      r.item(1, { stepId: S_TODO });
      r.item(2, { stepId: S_REVIEW });
      r.item(3, { stepId: S_TODO });
    },
    calls: [
      { channel: "items:move", payload: { itemId: ITEM(1), toStepId: S2_IN, toPipelineId: PIPE2 } },
      { channel: "items:decide", payload: { itemId: ITEM(2), resultKey: "escalate" } },
      { channel: "items:move", payload: { itemId: ITEM(3), toStepId: S2_IN, toPipelineId: PIPE2 }, pack: { entryRefusal: [null] } },
    ],
  },
  {
    what: "repositoryIntelligence's index channels: refused payloads, a refusal before the claim, the claim taken, one waited for, and a baseline",
    arrange: (r) => {
      r.board();
      r.item(1);
      r.run(1, 1, "running");
    },
    calls: [
      { channel: "repositoryIntelligence:initializeRepositoryIndex" },
      { channel: "repositoryIntelligence:initializeRepositoryIndex", payload: { id: "" } },
      { channel: "repositoryIntelligence:syncRepositoryIndex", payload: { id: 5, extra: true } },
      {
        channel: "repositoryIntelligence:initializeRepositoryIndex",
        payload: { id: "index-1" },
        pack: { prepare: [{ ok: false, problem: "Repository intelligence is switched off, so EO is not indexing anything. Turn it on above to use it." }] },
      },
      {
        channel: "repositoryIntelligence:initializeRepositoryIndex",
        payload: { id: "index-1", extra: 1 },
        pack: { prepare: [{ ok: true, itemId: ITEM(1) }], finish: [{ ok: true, index: null, problem: null }] },
      },
      {
        channel: "repositoryIntelligence:syncRepositoryIndex",
        payload: { id: "index-1" },
        supervisor: { "itemLock.acquire": [false] },
        pack: {
          prepare: [{ ok: true, itemId: ITEM(1) }],
          finish: [{ ok: false, index: null, problem: "A run is working in that checkout. EO will not touch its index until the run has finished." }],
        },
      },
      {
        channel: "repositoryIntelligence:rebuildRepositoryIndex",
        payload: { id: "baseline" },
        pack: { prepare: [{ ok: true, itemId: null }], finish: [{ ok: false, index: null, problem: "EO could not rebuild the index for this checkout. What the indexer said about it is on this index under Advanced." }] },
      },
    ],
  },
  {
    what: "repositoryIntelligence:rebuildRepositoryIndex stops what holds the checkout, says so on the item, and waits for the claim",
    arrange: (r) => {
      r.board();
      r.item(1);
      r.item(2);
      r.run(1, 1, "running");
      r.run(2, 1, "queued");
      r.run(3, 2, "running");
    },
    calls: [
      {
        channel: "repositoryIntelligence:rebuildRepositoryIndex",
        payload: { id: "index-1" },
        timers: true,
        supervisor: { "itemLock.acquire": [false, false, true] },
        pack: { prepare: [{ ok: true, itemId: ITEM(1) }], finish: [{ ok: true, index: null, problem: null }] },
      },
      {
        channel: "repositoryIntelligence:rebuildRepositoryIndex",
        payload: { id: "index-2" },
        now: NOW + 20,
        timers: true,
        supervisor: { "itemLock.acquire": Array.from({ length: 205 }, () => false) },
        pack: {
          prepare: [{ ok: true, itemId: ITEM(2) }],
          finish: [{ ok: false, index: null, problem: "EO asked the run working in that checkout to stop and it has not yet. Nothing was deleted. Try again in a moment." }],
        },
      },
    ],
  },
  {
    what: "record:work: refused payloads, and the offers as the record hands them to a device",
    arrange: (r) => {
      r.board();
    },
    calls: [
      { channel: "record:work" },
      { channel: "record:work", payload: { deviceId: "" } },
      { channel: "record:work", payload: { deviceId: "laptop", capacity: -1 } },
      { channel: "record:work", payload: { deviceId: "laptop", capacity: 1.5, blockedRuntimes: ["claude", "x", 2] } },
      { channel: "record:work", payload: { deviceId: 7, capacity: "two", blockedRuntimes: "codex" } },
      { channel: "record:work", payload: { deviceId: "laptop" } },
      {
        channel: "record:work",
        payload: { deviceId: "laptop", capacity: 2, blockedRuntimes: ["codex"], extra: true },
        supervisor: {
          offerWork: [
            [
              {
                dispatch: { item: { id: ITEM(1), key: "SHOP-1" }, stepId: S_BUILD, action: "implement", agent: { id: AGENT, name: "Builder", role: "implementer", provider: "claude" } },
                lease: { itemId: ITEM(1), deviceId: "laptop", grantedAt: NOW, expiresAt: NOW + 60_000, renewedAt: NOW },
              },
              {
                dispatch: { item: { id: ITEM(2), key: "SHOP-2" }, stepId: S_TODO, action: "triage", agent: null },
                lease: { itemId: ITEM(2), deviceId: "laptop", grantedAt: NOW, expiresAt: NOW + 60_000 },
              },
            ],
          ],
        },
      },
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
  registerAllHandlers(handle.db, engine, { platform, itemWorkDoors, repositoryIndexDoors, suggestionDoors });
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
      packScript = structuredClone(call.pack ?? {});
      packAsked = [];
      heard.fired = [];
      heard.effects = [];
      heard.pushes = [];
      vi.useFakeTimers({ toFake: call.timers === true ? ["Date", "setTimeout"] : ["Date"], now });
      let result: unknown;
      try {
        const answering = dispatchIpc(call.channel, call.payload === undefined ? undefined : structuredClone(call.payload));
        if (call.timers === true) await vi.runAllTimersAsync();
        result = await answering;
      } finally {
        vi.useRealTimers();
      }
      calls.push({
        channel: call.channel,
        ...(call.payload === undefined ? {} : { payload: call.payload }),
        now,
        result: JSON.parse(JSON.stringify(result)) as unknown,
        supervisor: asked,
        pack: packAsked,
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
