import { LOCAL_PACK, LOCAL_PERSON_ID, type IpcChannel } from "@eo/core";
import { sql } from "drizzle-orm";
import { mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join, relative } from "node:path";
import { afterAll, beforeAll, it, vi } from "vitest";
import type { Db, DbHandle } from "../db/client.js";
import { onCommentPinned, onCommentPosted, onMentionSettled } from "../db/commentEvents.js";
import { onItemAttachmentsChanged } from "../db/itemAttachmentEvents.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import { onTransitionApplied } from "../db/transitionEvents.js";
import type { EngineHandle } from "../ipc/domainCommands.js";
import { bridgePushChannels } from "../ipc/push.js";
import { clearHandlerRegistry, dispatchIpc } from "../ipc/registry.js";
import { fakePlatform } from "../testing/platform.js";
import { holdTo } from "../testing/portedRecorder.js";
import { removeScratch } from "../testing/scratch.js";

/**
 * W8 C9 (rust/W8.md): the record answering a device, recorded channel by channel for
 * `rust/eo-core/src/core/channels/record/` and replayed by `apps/shell/tests/ported/record.rs`.
 *
 * The record is this process: `registerAllHandlers` on a migrated database, which is what a
 * headless record server registers (`server/start.ts` runs the same `startMain`), each request
 * through `dispatchIpc` with the device id the server's door would have stamped on it, the clock
 * stopped at each call's `now`. The first cases are what a signed-in desktop asks its record in
 * the `org-*` scenarios, in their order: the first pull, its person's messages, the lease renewed,
 * a run with its lines, its comment and its move, the next pull from where the first ended, the
 * lease given back; and a move the record refuses as superseded because a person moved the item
 * there first. The rest are every other command and channel of the slice.
 *
 * Every table is emptied before a case and arranged by it, so nothing a migration stamped with
 * the hour it ran is in the recording; an id a handler mints is renamed by order of first
 * appearance. Each call records its answer, what it announced on the write buses, its pushes and
 * the files under `<userData>/attachments`; each case its rows before and after, every table.
 */

/** `2025-06-15T15:26:40Z`. */
const NOW = 1_750_000_000_000;
const MINUTE = 60_000;
const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;

const PROJECT = id(0x91);
const OTHER_PROJECT = id(0x92);
const ARRIVING = id(0x93);
const TYPE = id(0x71);
const PIPE = id(0x51);
const S_TODO = "c9-todo";
const S_REVIEW = "c9-review";
const S_APPROVAL = "c9-approval";
const S_DONE = "c9-done";
const AGENT = id(0xe1);
const REVIEWER = id(0xe2);
const ITEM = (n: number): string => id(0x1000 + n);
const COMMENT = (n: number): string => id(0x2000 + n);
const MOVE = (n: number): string => id(0x3000 + n);
const RUN = (n: number): string => id(0x4000 + n);
const FILE = (n: number): string => id(0x5000 + n);
const MEMORY = (n: number): string => id(0x6000 + n);
const CONSOLIDATION = (n: number): string => id(0x6800 + n);
const SIDE_CALL = (n: number): string => id(0x6f00 + n);
const WATCH = (n: number): string => id(0x6e00 + n);
const MESSAGE = (n: number): string => id(0x7000 + n);
const SKILL = (n: number): string => id(0x8000 + n);
const VERSION = (n: number): string => id(0x8800 + n);
const COMMAND = (n: number): string => id(0x9000 + n);
const PIPE_VERSION = (n: number): string => id(0x5800 + n);
const LOCAL_AGENT = id(0xe3);
const SERVER = id(0xc1);
const ADA = id(0xa5);
const DANA = id(0xa1);
const EVE = id(0xa2);
const GROUP = id(0xb1);
/** Ada's desktop, Dana's, and one the record has no row for. */
const DEVICE = "desktop-ada";
const DEVICE_DANA = "desktop-dana";
const DEVICE_EVE = "desktop-eve";
const NOBODY = "desktop-unknown";
/** W8 LB-1: a module that may create work, one that may not, and a type made on the project. */
const MODULE = id(0xd1);
const MODULE_NO_CREATE = id(0xd2);
const MODULE_ARCHIVED = id(0xd3);
const OWN_TYPE = id(0x72);
const ARRIVING_TYPE = id(0x73);

/** Where the platform's data directory stands in payloads and recordings. */
const USER_DATA = "<userData>";

/** The channels this slice ports: every `record:*` the core answers, less `record:work` (S12). */
const CHANNELS: IpcChannel[] = [
  "record:renew",
  "record:release",
  "record:spend",
  "record:apply",
  "record:changes",
  "record:messages",
  "record:attachment",
  "record:sendMessage",
  "record:memoryConsolidations",
  "record:restoreSkillVersion",
  // W8 LB-1: the record's half of the item rest, and the desktop's own `itemTypes:update`.
  "record:createItem",
  "record:changeDependencies",
  "record:updateItemType",
  "itemTypes:update",
];

type Answers = unknown[];
type Payload = unknown | ((answers: Answers) => unknown);

interface Call {
  channel: IpcChannel;
  /** Absent: no payload at all. */
  payload?: Payload;
  now?: number;
}

interface Case {
  what: string;
  arrange: (rows: Rows) => void;
  calls: Call[];
}

type Rows = ReturnType<typeof rows>;

/** A field of an earlier answer's data, by index and path. */
const from =
  (index: number, ...path: (string | number)[]) =>
  (answers: Answers): unknown =>
    path.reduce<unknown>((at, key) => (at as Record<string | number, unknown> | null | undefined)?.[key], answers[index]);

const at = (minutes: number): number => NOW + minutes * MINUTE;

let userData = "";

function rows(db: Db) {
  return {
    /** The organisation: its admin Ada and her desktop, Dana and hers, and the record's own "you". */
    people(): void {
      db.run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${LOCAL_PERSON_ID}, 'You', 1, 1)`);
      db.run(sql`INSERT INTO people (id, name, email, created_at, is_admin, accepted_at) VALUES (${ADA}, 'Ada', 'ada@example.com', 2, 1, 2)`);
      db.run(sql`INSERT INTO people (id, name, email, created_at, is_admin, accepted_at) VALUES (${DANA}, 'Dana', 'dana@example.com', 3, 0, 3)`);
      db.run(sql`INSERT INTO people (id, name, email, created_at, is_admin, accepted_at) VALUES (${EVE}, 'Eve', 'eve@example.com', 4, 0, 4)`);
      db.run(sql`INSERT INTO devices (id, person_id, name, token_hash, created_at) VALUES (${DEVICE}, ${ADA}, 'ada-laptop', 'hash-a', 2)`);
      db.run(sql`INSERT INTO devices (id, person_id, name, token_hash, created_at) VALUES (${DEVICE_DANA}, ${DANA}, 'dana-laptop', 'hash-d', 3)`);
      db.run(sql`INSERT INTO devices (id, person_id, name, token_hash, created_at) VALUES (${DEVICE_EVE}, ${EVE}, 'eve-laptop', 'hash-e', 4)`);
    },
    /** The project on Delivery: To Do (the Implementer's), Review (the Reviewer's), Approval (a group's) and Done. */
    board(): void {
      this.people();
      db.run(sql`INSERT INTO projects (id, name, key_prefix, owner_id, created_at, updated_at) VALUES (${PROJECT}, 'Scenarios', 'SC', ${ADA}, 10, 10)`);
      db.run(
        sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at, updated_at)
            VALUES (${TYPE}, ${PROJECT}, 'developer', 'story', 'Story', 'Stories', 0, '[]', '{}', 11, 11)`,
      );
      db.run(
        sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, updated_at, archived_at)
            VALUES (${AGENT}, 'Implementer', 'implementer', 'claude', 'm', 'Build it.', '{}', 1, 12, ${null})`,
      );
      db.run(
        sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, updated_at, archived_at)
            VALUES (${REVIEWER}, 'Reviewer', 'reviewer', 'claude', 'm', 'Review it.', '{}', 1, 12, ${null})`,
      );
      db.run(sql`INSERT INTO groups (id, name, created_at) VALUES (${GROUP}, 'Approvers', 13)`);
      db.run(sql`INSERT INTO group_members (group_id, person_id) VALUES (${GROUP}, ${ADA})`);
      db.run(sql`INSERT INTO group_members (group_id, person_id) VALUES (${GROUP}, ${DANA})`);
      db.run(
        sql`INSERT INTO pipelines (id, project_id, name, entry_step_id, created_at, updated_at, current_version_id)
            VALUES (${PIPE}, ${PROJECT}, 'Delivery', ${S_TODO}, 14, 14, ${null})`,
      );
      const step = (stepId: string, position: number, name: string, type: string, fields: { agent?: string; terminal?: boolean; group?: string } = {}): void => {
        db.run(
          sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, agent_id, entry_action, is_terminal, owner_group_id, results)
              VALUES (${stepId}, ${PIPE}, ${position}, ${name}, ${type}, ${fields.agent ?? null}, ${fields.agent === AGENT ? "implement" : fields.agent === REVIEWER ? "review" : null},
                      ${fields.terminal === true ? 1 : 0}, ${fields.group ?? null}, '[]')`,
        );
      };
      step(S_TODO, 0, "To Do", "agent", { agent: AGENT });
      step(S_REVIEW, 1, "Review", "agent", { agent: REVIEWER });
      step(S_APPROVAL, 2, "Approval", "user", { group: GROUP });
      step(S_DONE, 3, "Done", "user", { terminal: true });
      const route = (n: number, fromStep: string, key: string, label: string, target: string): void => {
        db.run(
          sql`INSERT INTO step_routes (id, pipeline_id, from_step_id, result_key, label, tone, target, position)
              VALUES (${`c9-route-${String(n)}`}, ${PIPE}, ${fromStep}, ${key}, ${label}, 'info', ${target}, ${n})`,
        );
      };
      route(0, S_TODO, "done", "Implemented", S_REVIEW);
      route(1, S_REVIEW, "approved", "Approved", S_APPROVAL);
      route(2, S_REVIEW, "changes_requested", "Changes requested", S_TODO);
      route(3, S_APPROVAL, "approve", "Approve", S_DONE);
      db.run(sql`INSERT INTO key_counters (prefix, next_value) VALUES ('SC', 50)`);
    },
    item(n: number, fields: { step?: string; assignee?: string | null; updatedAt?: number; project?: string | null } = {}): void {
      db.run(
        sql`INSERT INTO items (id, key, type_id, title, body, project_id, spec, pipeline_id, step_id, assignee_id, created_at, updated_at)
            VALUES (${ITEM(n)}, ${`SC-${String(n)}`}, ${TYPE}, ${`Item ${String(n)}`}, 'Scenario work.', ${fields.project === undefined ? PROJECT : fields.project}, '{"acceptance_criteria":["It is done."]}',
                    ${PIPE}, ${fields.step ?? S_TODO}, ${fields.assignee ?? null}, ${20 + n}, ${fields.updatedAt ?? 20 + n})`,
      );
    },
    lease(itemN: number, deviceId: string, grantedAt: number, expiresAt: number): void {
      db.run(sql`INSERT INTO dispatch_leases (item_id, device_id, granted_at, expires_at) VALUES (${ITEM(itemN)}, ${deviceId}, ${grantedAt}, ${expiresAt})`);
    },
    move(n: number, itemN: number, fromStep: string | null, toStep: string, fields: { actor?: string; deviceId?: string | null; ts?: number; reason?: string | null } = {}): void {
      db.run(
        sql`INSERT INTO transitions (id, device_id, item_id, from_step_id, to_step_id, actor, run_id, reason, ts)
            VALUES (${MOVE(n)}, ${fields.deviceId ?? null}, ${ITEM(itemN)}, ${fromStep}, ${toStep}, ${fields.actor ?? "human"}, ${null}, ${fields.reason ?? null}, ${fields.ts ?? 60 + n})`,
      );
    },
    comment(n: number, itemN: number, fields: { author?: "agent" | "human" | "engine"; kind?: string; at?: number; asks?: string | null; status?: string; pinnedAt?: number; runN?: number } = {}): void {
      const author = fields.author ?? "agent";
      db.run(
        sql`INSERT INTO comments (id, item_id, author_type, author_id, run_id, parent_id, body, kind, options, attachments, pinned, pinned_at, created_at)
            VALUES (${COMMENT(n)}, ${ITEM(itemN)}, ${author}, ${author === "agent" ? AGENT : author === "human" ? ADA : null}, ${fields.runN === undefined ? null : RUN(fields.runN)},
                    ${null}, ${`Comment ${String(n)}`}, ${fields.kind ?? "note"}, ${null}, '[]', ${fields.pinnedAt === undefined ? 0 : 1}, ${fields.pinnedAt ?? null}, ${fields.at ?? 30 + n})`,
      );
      if (fields.asks !== undefined) {
        db.run(
          sql`INSERT INTO comment_mentions (comment_id, target_type, target_id, status, settled_at)
              VALUES (${COMMENT(n)}, 'human', ${fields.asks}, ${fields.status ?? "open"}, ${fields.status === undefined || fields.status === "open" ? null : 90 + n})`,
        );
      }
    },
    /** A file the record keeps, its bytes where `AttachmentStorage` keeps them. */
    file(n: number, itemN: number, commentN: number | null, name: string, data: string): void {
      const path = join(userData, "attachments", "files", `${FILE(n)}${name.slice(name.lastIndexOf("."))}`);
      mkdirSync(join(path, ".."), { recursive: true });
      writeFileSync(path, Buffer.from(data, "latin1"));
      db.run(
        sql`INSERT INTO attachments (id, item_id, comment_id, storage_path, name, mime_type, size, managed, created_at)
            VALUES (${FILE(n)}, ${ITEM(itemN)}, ${commentN === null ? null : COMMENT(commentN)}, ${path}, ${name}, 'text/plain', ${data.length}, 1, ${40 + n})`,
      );
    },
    run(n: number, itemN: number, fields: { status?: string; cost?: number | null; startedAt?: number | null; updatedAt?: number } = {}): void {
      const startedAt = fields.startedAt === undefined ? NOW - 60 * MINUTE : fields.startedAt;
      db.run(
        sql`INSERT INTO runs (id, item_id, agent_id, action, step_id, status, provider, cost_cents, tokens_in, tokens_out, started_at, ended_at, synced_seq, updated_at, dry_run)
            VALUES (${RUN(n)}, ${ITEM(itemN)}, ${AGENT}, 'implement', ${S_TODO}, ${fields.status ?? "succeeded"}, 'claude', ${fields.cost === undefined ? 100 + n : fields.cost}, ${1000 * n}, ${100 * n},
                    ${startedAt}, ${startedAt === null ? null : startedAt + 90_000}, -1, ${fields.updatedAt ?? 50 + n}, 0)`,
      );
    },
    sideCall(n: number, itemN: number, microcents: number, startedAt: number): void {
      db.run(
        sql`INSERT INTO side_calls (id, purpose, project_id, item_id, backend, cost_microcents, started_at, duration_ms, outcome)
            VALUES (${SIDE_CALL(n)}, 'memory_extraction', ${PROJECT}, ${ITEM(itemN)}, 'claude', ${microcents}, ${startedAt}, 5, 'succeeded')`,
      );
    },
    /** A second project on the same pipeline, and what a project still arriving has landed so far. */
    project(projectId: string, name: string, prefix: string, fields: { adoptingAt?: number; updatedAt?: number } = {}): void {
      db.run(
        sql`INSERT INTO projects (id, name, key_prefix, owner_id, created_at, updated_at, adopting_at)
            VALUES (${projectId}, ${name}, ${prefix}, ${DANA}, 15, ${fields.updatedAt ?? 15}, ${fields.adoptingAt ?? null})`,
      );
    },
    dep(itemN: number, dependsOnN: number, wait: string, waitStep: string | null): void {
      db.run(sql`INSERT INTO item_deps (item_id, depends_on_id, wait, wait_step_id) VALUES (${ITEM(itemN)}, ${ITEM(dependsOnN)}, ${wait}, ${waitStep})`);
    },
    origin(itemN: number, originN: number | null): void {
      db.run(
        sql`INSERT INTO item_origins (item_id, origin_item_id, run_id, module_id, idempotency_key, generation, created_at)
            VALUES (${ITEM(itemN)}, ${originN === null ? null : ITEM(originN)}, ${null}, 'module-split', ${`key-${String(itemN)}`}, 2, ${25 + itemN})`,
      );
    },
    event(runN: number, seq: number, ts: number, type: string, payload: unknown, fields: { deviceId?: string | null; arrival?: number | null } = {}): void {
      db.run(
        sql`INSERT INTO run_events (run_id, seq, ts, type, payload, device_id, arrival)
            VALUES (${RUN(runN)}, ${seq}, ${ts}, ${type}, ${JSON.stringify(payload)}, ${fields.deviceId ?? null}, ${fields.arrival ?? null})`,
      );
    },
    watch(n: number, itemN: number, stepId: string, initiationId: string, fields: { checks?: number; updatedAt?: number } = {}): void {
      db.run(
        sql`INSERT INTO item_watches (id, item_id, step_id, initiation_id, started_at, last_checked_at, next_check_at, checks, consecutive_failures, last_error, posted_news_ids, updated_at)
            VALUES (${WATCH(n)}, ${ITEM(itemN)}, ${stepId}, ${initiationId}, 61, 62, 63, ${fields.checks ?? 2}, 0, ${null}, '["news-1"]', ${fields.updatedAt ?? 64})`,
      );
    },
    removal(n: number, itemN: number, removedAt: number): void {
      db.run(sql`INSERT INTO attachment_removals (attachment_id, item_id, removed_at) VALUES (${FILE(n)}, ${ITEM(itemN)}, ${removedAt})`);
    },
    memory(n: number, projectId: string | null, fields: { updatedAt?: number; run?: boolean; replaces?: string | null; superseded?: string[] } = {}): void {
      db.run(
        sql`INSERT INTO memories (id, scope_kind, scope_id, body, source_kind, source_person_id, source_run_id, source_item_id, created_at, updated_at, retired_at, retired_reason,
                                  consolidation_id, extracted, contradicts_repository_file, project_id, replaces_id, superseded_ids)
            VALUES (${MEMORY(n)}, 'project', ${projectId ?? PROJECT}, ${`Memory ${String(n)}.`}, ${fields.run === true ? "run" : "person"}, ${fields.run === true ? null : ADA},
                    ${fields.run === true ? RUN(1) : null}, ${fields.run === true ? ITEM(1) : null}, ${80 + n}, ${fields.updatedAt ?? 80 + n}, ${null}, ${null}, ${null}, ${fields.run === true ? 1 : 0}, 0,
                    ${projectId}, ${fields.replaces ?? null}, ${JSON.stringify(fields.superseded ?? [])})`,
      );
    },
    /** A project's own agent, with a connector and a skill attached. */
    projectAgent(agentId: string, projectId: string, name: string, updatedAt: number): void {
      db.run(
        sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, updated_at, archived_at, project_id, revision)
            VALUES (${agentId}, ${name}, 'implementer', 'claude', 'm', 'Build it here.', '{"allowedTools":["Read"]}', 1, ${updatedAt}, ${null}, ${projectId}, 3)`,
      );
    },
    skill(n: number, projectId: string, slug: string, changedAt: number, createdBy = "person", fields: { locked?: boolean; archivedAt?: number } = {}): void {
      db.run(
        sql`INSERT INTO skills (id, slug, name, description, body, files, disable_model_invocation, enabled, created_at, updated_at, archived_at, scope, scope_id, project_id, local_changed_at, created_by, locked)
            VALUES (${SKILL(n)}, ${slug}, ${`Skill ${String(n)}`}, 'What it is for.', 'How to do it.', '[]', 0, 1, ${85 + n}, ${86 + n}, ${fields.archivedAt ?? null}, 'project', ${projectId}, ${projectId}, ${changedAt}, ${createdBy},
                    ${fields.locked === true ? 1 : 0})`,
      );
      db.run(
        sql`INSERT INTO skill_versions (id, skill_id, action, description, body, files, author_kind, author_id, restored_from, created_at, report)
            VALUES (${VERSION(n)}, ${SKILL(n)}, 'create', 'What it is for.', 'How to do it.', '[]', 'person', ${null}, ${null}, ${85 + n}, ${null})`,
      );
    },
    /** A connector and a skill attached to an agent, as its tool surface's rows hold them. */
    attach(agentId: string, serverId: string, skillN: number): void {
      db.run(
        sql`INSERT INTO mcp_servers (id, name, transport, command, args, enabled, created_at, updated_at)
            VALUES (${serverId}, 'tracker', 'stdio', 'tracker-mcp', '[]', 1, 16, 16)`,
      );
      db.run(sql`INSERT INTO agent_mcp_servers (agent_id, server_id, created_at) VALUES (${agentId}, ${serverId}, 17)`);
      db.run(sql`INSERT INTO agent_skills (agent_id, skill_id, created_at) VALUES (${agentId}, ${SKILL(skillN)}, 17)`);
    },
    /** A version an agent's review reported, after the one the skill was made with. */
    reported(n: number, skillN: number, createdAt: number): void {
      const report = { kind: "consolidation", evidence: [{ entryId: "entry-1", body: "It kept failing the same way.", itemKey: "SC-1" }], itemKeys: ["SC-1"], diff: null };
      db.run(
        sql`INSERT INTO skill_versions (id, skill_id, action, description, body, files, author_kind, author_id, restored_from, created_at, report)
            VALUES (${VERSION(n)}, ${SKILL(skillN)}, 'edit', 'What it is for.', 'How to do it, better.', '[]', 'agent', ${AGENT}, ${null}, ${createdAt}, ${JSON.stringify(report)})`,
      );
    },
    /** A saved version of Delivery: its steps and routes as they stand, optionally the current one. */
    version(n: number, fields: { current?: boolean; names?: string } = {}): void {
      const step = (stepId: string, position: number, name: string, type: string, agentId: string | null, isTerminal: boolean): unknown => ({
        id: stepId,
        position,
        name: `${name}${fields.names ?? ""}`,
        type,
        agentId,
        entryAction: agentId === AGENT ? "implement" : agentId === REVIEWER ? "review" : null,
        instructionsSummary: null,
        isTerminal,
        planMode: false,
        offBoard: false,
        results: [],
        watch: null,
        moduleVersion: null,
        brief: null,
      });
      const steps = [step(S_TODO, 0, "To Do", "agent", AGENT, false), step(S_REVIEW, 1, "Review", "agent", REVIEWER, false), step(S_APPROVAL, 2, "Approval", "user", null, false), step(S_DONE, 3, "Done", "user", null, true)];
      const route = (fromStepId: string, resultKey: string, label: string, target: string, position: number): unknown => ({ fromStepId, resultKey, label, target, tone: "info", position, traversalLimit: null });
      const routes = [route(S_TODO, "done", "Implemented", S_REVIEW, 0), route(S_REVIEW, "approved", "Approved", S_APPROVAL, 1), route(S_REVIEW, "changes_requested", "Changes requested", S_TODO, 2), route(S_APPROVAL, "approve", "Approve", S_DONE, 3)];
      db.run(
        sql`INSERT INTO pipeline_versions (id, pipeline_id, number, steps, routes, entry_step_id, created_at, created_by, entry_rules, release_notes)
            VALUES (${PIPE_VERSION(n)}, ${PIPE}, ${n}, ${JSON.stringify(steps)}, ${JSON.stringify(routes)}, ${S_TODO}, ${18 + n}, ${ADA}, '[]', ${`Version ${String(n)}.`})`,
      );
      if (fields.current === true) db.run(sql`UPDATE pipelines SET current_version_id = ${PIPE_VERSION(n)} WHERE id = ${PIPE}`);
    },
    bind(itemN: number, versionN: number): void {
      db.run(sql`UPDATE items SET pipeline_version_id = ${PIPE_VERSION(versionN)} WHERE id = ${ITEM(itemN)}`);
    },
    consolidation(n: number, scopeKind: string, scopeId: string, startedAt: number, fields: { status?: string; trigger?: string; retired?: string[]; written?: string[]; note?: string | null } = {}): void {
      const status = fields.status ?? "succeeded";
      db.run(
        sql`INSERT INTO memory_consolidations (id, scope_kind, scope_id, "trigger", status, started_at, finished_at, restored_at, retired_ids, written_ids, failure_reason, note)
            VALUES (${CONSOLIDATION(n)}, ${scopeKind}, ${scopeId}, ${fields.trigger ?? "schedule"}, ${status}, ${startedAt}, ${status === "running" ? null : startedAt + 5}, ${status === "restored" ? startedAt + 9 : null},
                    ${JSON.stringify(fields.retired ?? [])}, ${JSON.stringify(fields.written ?? [])}, ${status === "failed" ? "timeout" : null}, ${fields.note ?? null})`,
      );
    },
    section(section: string, subjectId: string, publishedAt: number, document: unknown = null): void {
      db.run(
        sql`INSERT INTO published_sections (section, subject_id, version_id, version_number, published_at, published_by, published_by_name, document)
            VALUES (${section}, ${subjectId}, ${null}, ${null}, ${publishedAt}, ${ADA}, 'Ada', ${document === null ? null : JSON.stringify(document)})`,
      );
    },
    /** W8 LB-1: a module the record holds, with what its manifest says it needs. */
    module(moduleId: string, name: string, needs: Record<string, unknown>, fields: { approvedAt?: number | null; archivedAt?: number | null } = {}): void {
      const manifest = { name, description: "Splits work.", version: 1, needs, inputs: [] };
      db.run(
        sql`INSERT INTO modules (id, slug, name, description, code, manifest, original_script, source, approved_at, created_at, updated_at, archived_at)
            VALUES (${moduleId}, ${name.toLowerCase().replace(/ /g, "-")}, ${name}, 'Splits work.', 'export default () => {}', ${JSON.stringify(manifest)}, ${null}, 'user',
                    ${fields.approvedAt === undefined ? 16 : fields.approvedAt}, 16, 16, ${fields.archivedAt ?? null})`,
      );
    },
    /** W8 LB-1: an item type of the project's own, with the fields its shape declares. */
    ownType(typeId: string, projectId: string, slug: string, fields: { name: string; kind: string; required: boolean }[]): void {
      const shape = {
        type: "object",
        properties: Object.fromEntries(fields.map((field) => [field.name, field.kind === "number" ? { type: "number" } : { type: "string" }])),
        required: fields.filter((field) => field.required).map((field) => field.name),
      };
      db.run(
        sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at, updated_at)
            VALUES (${typeId}, ${projectId}, ${LOCAL_PACK}, ${slug}, ${slug.charAt(0).toUpperCase() + slug.slice(1)}, ${`${slug.charAt(0).toUpperCase() + slug.slice(1)}s`}, 0, ${JSON.stringify(shape)}, '{}', 12, 12)`,
      );
    },
    message(n: number, recipient: string, fields: { handledAt?: number | null; how?: string | null; createdAt?: number; source?: string; project?: string | null } = {}): void {
      db.run(
        sql`INSERT INTO messages (id, recipient_id, project_id, job_id, source, body, options, created_at, handled_at, handled_how, answer, handled_by, subject, from_record)
            VALUES (${MESSAGE(n)}, ${recipient}, ${fields.project === undefined ? PROJECT : fields.project}, ${null}, ${fields.source ?? "test"}, ${`Message ${String(n)}`}, ${null}, ${fields.createdAt ?? 70 + n},
                    ${fields.handledAt ?? null}, ${fields.how ?? null}, ${null}, ${null}, ${null}, 0)`,
      );
    },
  };
}

// ---------------------------------------------------------------------------------------------
// What a device sends.

const cursor = (ts: number, cursorId = ""): { ts: number; id: string } => ({ ts, id: cursorId });

const runCommand = (n: number, itemN: number, fields: Record<string, unknown> = {}): Record<string, unknown> => ({
  kind: "run",
  id: COMMAND(0x100 + n),
  runId: RUN(n),
  itemId: ITEM(itemN),
  agentId: AGENT,
  stepId: S_TODO,
  action: "implement",
  status: "running",
  startedAt: NOW - 30 * MINUTE,
  attempt: 1,
  initiationId: RUN(n),
  ...fields,
});

const eventsCommand = (n: number, runN: number, itemN: number, events: { seq: number; ts: number; type: string; payload: unknown }[]): Record<string, unknown> => ({
  kind: "runEvents",
  id: COMMAND(0x200 + n),
  runId: RUN(runN),
  itemId: ITEM(itemN),
  events,
});

const commentCommand = (n: number, itemN: number, fields: Record<string, unknown> = {}): Record<string, unknown> => ({
  kind: "comment",
  id: COMMAND(0x300 + n),
  itemId: ITEM(itemN),
  commentId: COMMENT(n),
  authorType: "agent",
  authorId: AGENT,
  body: `Comment ${String(n)}, from a desktop.`,
  options: null,
  createdAt: NOW - 5 * MINUTE,
  ...fields,
});

const moveCommand = (n: number, itemN: number, fromStepId: string | null, toStepId: string, fields: Record<string, unknown> = {}): Record<string, unknown> => ({
  kind: "transition",
  id: COMMAND(0x400 + n),
  transitionId: MOVE(n),
  itemId: ITEM(itemN),
  fromStepId,
  toStepId,
  actor: AGENT,
  ...fields,
});

/** A command of `kind` about an item, its id from the kind's own range. */
const command = (kind: string, n: number, itemN: number, fields: Record<string, unknown> = {}): Record<string, unknown> => ({ kind, id: COMMAND(0x500 + n), itemId: ITEM(itemN), ...fields });

const fileCommand = (n: number, itemN: number, commentN: number | null, name: string, data: string): Record<string, unknown> =>
  command("attachment", 0x40 + n, itemN, {
    commentId: commentN === null ? null : COMMENT(commentN),
    attachmentId: FILE(n),
    name,
    mimeType: "text/plain",
    size: data.length,
    dataBase64: Buffer.from(data, "latin1").toString("base64"),
  });

const watchCommand = (n: number, itemN: number, stepId: string, initiationId: string | null, checks: number): Record<string, unknown> =>
  command("watch", 0x60 + n, itemN, { stepId, initiationId, startedAt: at(1), lastCheckedAt: at(2), nextCheckAt: at(12), checks, consecutiveFailures: 0, lastError: null, postedNewsIds: ["news-9"], updatedAt: at(2) });

const sideCallCommand = (n: number, itemN: number, runN: number | null): Record<string, unknown> =>
  command("sideCall", 0x70 + n, itemN, {
    sideCallId: SIDE_CALL(n),
    purpose: "memory_extract",
    runId: runN === null ? null : RUN(runN),
    backend: "claude",
    model: null,
    tokensIn: 120,
    tokensOut: 30,
    costMicrocents: 2_500_000,
    startedAt: at(1),
    durationMs: 800,
    outcome: "succeeded",
    reason: null,
  });

const apply = (deviceId: string, commands: unknown[], now?: number): Call => ({ channel: "record:apply", payload: { deviceId, commands }, ...(now === undefined ? {} : { now }) });

const call = (channel: IpcChannel, payload?: Payload, now?: number): Call => ({ channel, ...(payload === undefined ? {} : { payload }), ...(now === undefined ? {} : { now }) });

/** W8 LB-1: a module's creation from a run on item `itemN`, as a device asks the record for it. */
const createItem = (deviceId: string, itemN: number, creation: Record<string, unknown>, fields: { module?: string; run?: Record<string, unknown>; atCap?: boolean } = {}): Call =>
  call("record:createItem", {
    deviceId,
    originItemId: ITEM(itemN),
    moduleId: fields.module ?? MODULE,
    run: fields.run ?? runCommand(7, itemN, { agentId: null, action: "module", status: "succeeded", endedAt: NOW - MINUTE }),
    creation: { idempotencyKey: "split-1", type: "story", title: "Split part", body: "A part of it.", spec: {}, ...creation },
    ...(fields.atCap === undefined ? {} : { atCap: fields.atCap }),
  });

/** W8 LB-1: a change to what item `itemN` waits for, as a device asks the record for it. */
const changeDependencies = (deviceId: string, itemN: number, change: Record<string, unknown>, now?: number): Call =>
  call("record:changeDependencies", { deviceId, itemId: ITEM(itemN), ...change }, now);

// ---------------------------------------------------------------------------------------------
// The cases.

const CASES: Case[] = [
  {
    what: "org-arrival, org-lease-and-renew, org-offline-queue: a desktop pulls, works SC-1 under the record's lease, and gives it back",
    arrange: (r) => {
      r.board();
      r.item(1);
      r.item(2, { step: S_DONE });
      r.message(1, ADA);
      r.message(2, DANA);
      r.lease(1, DEVICE, at(0), at(5));
    },
    calls: [
      /* 0 */ call("record:changes", { limit: 200 }),
      /* 1 */ call("record:messages", { deviceId: DEVICE }),
      /* 2 */ call("record:renew", { deviceId: DEVICE, itemIds: [ITEM(1), ITEM(2)], releaseOthers: true }, at(1)),
      /* 3 */ call("record:spend", { personId: ADA, since: NOW - 24 * 60 * MINUTE }),
      /* 4 */ apply(DEVICE, [runCommand(1, 1), eventsCommand(1, 1, 1, [{ seq: 0, ts: at(1), type: "started", payload: { at: at(1) } }, { seq: 1, ts: at(1) + 5, type: "text", payload: { text: "Reading the gateway." } }])], at(2)),
      // The lines a device could not send for a while keep the time they were written (EO-618).
      /* 5 */ apply(DEVICE, [eventsCommand(2, 1, 1, [{ seq: 2, ts: at(2), type: "text", payload: { text: "The limiter goes in the middleware." } }, { seq: 3, ts: at(2) + 7, type: "text", payload: { text: "Counting per key." } }])], at(4)),
      /* 6 */ call("record:renew", { deviceId: DEVICE, itemIds: [ITEM(1)] }, at(4)),
      /* 7 */ apply(
        DEVICE,
        [
          runCommand(1, 1, { status: "succeeded", endedAt: at(5), result: { status: "success", result: "done", summary: "Implemented." }, tokensIn: 1200, tokensOut: 340, turns: 3, costCents: 42 }),
          eventsCommand(3, 1, 1, [{ seq: 4, ts: at(5), type: "result", payload: { status: "success" } }]),
          commentCommand(1, 1, { runId: RUN(1), kindOfComment: "result", mentions: [{ type: "human", personId: ADA }], pinned: true }),
          moveCommand(1, 1, S_TODO, S_REVIEW, { runId: RUN(1), reason: "done", resultKey: "done" }),
        ],
        at(6),
      ),
      /* 8 */ call("record:changes", (answers: Answers) => ({ cursors: from(0, "cursors")(answers), limit: 200 }), at(7)),
      /* 9 */ call("record:release", { deviceId: DEVICE, itemId: ITEM(1) }, at(7)),
      /* 10 */ call("record:release", { deviceId: DEVICE, itemId: ITEM(1) }, at(7)),
      /* 11 */ call("record:renew", { deviceId: DEVICE, itemIds: [ITEM(1)] }, at(8)),
      /* 12 */ call("record:spend", { personId: ADA, since: NOW - 24 * 60 * MINUTE }, at(8)),
      /* 13 */ call("record:messages", (answers: Answers) => ({ deviceId: DEVICE, cursor: from(1, "cursor")(answers), limit: 1 }), at(8)),
      /* 14 */ call("record:messages", { deviceId: NOBODY, cursor: cursor(5, "x") }),
      /* 15 */ call("record:attachment", { attachmentId: FILE(1) }),
    ],
  },
  {
    what: "org-superseded-move: a person moved SC-1 on the record while a desktop's run held it, so the desktop's move is refused as superseded",
    arrange: (r) => {
      r.board();
      r.item(1, { step: S_DONE, updatedAt: 80 });
      r.move(9, 1, S_TODO, S_DONE, { deviceId: DEVICE_DANA, ts: 80, reason: "moved by a person" });
      r.lease(1, DEVICE, at(0), at(5));
    },
    calls: [
      /* 0 */ apply(
        DEVICE,
        [
          runCommand(1, 1, { status: "cancelled", endedAt: at(1), error: "cancelled" }),
          commentCommand(1, 1, { runId: RUN(1), kindOfComment: "result" }),
          moveCommand(1, 1, S_TODO, S_REVIEW, { runId: RUN(1), reason: "done", resultKey: "done" }),
        ],
        at(2),
      ),
      /* 1 */ call("record:changes", { limit: 200 }, at(3)),
      // The same batch again, as a queue replayed after a lost acknowledgement.
      /* 2 */ apply(
        DEVICE,
        [
          runCommand(1, 1, { status: "cancelled", endedAt: at(1), error: "cancelled" }),
          commentCommand(1, 1, { runId: RUN(1), kindOfComment: "result" }),
          moveCommand(1, 1, S_TODO, S_REVIEW, { runId: RUN(1), reason: "done", resultKey: "done" }),
        ],
        at(4),
      ),
    ],
  },
  {
    what: "a pull with every list in it: three projects, one of them still arriving, scoped and paged",
    arrange: (r) => {
      r.board();
      r.project(OTHER_PROJECT, "Other", "OT", { updatedAt: 16 });
      r.project(ARRIVING, "Arriving", "AR", { adoptingAt: 99 });
      r.version(1, { names: " (old)" });
      r.version(2, { current: true });
      r.item(1, { assignee: DANA });
      r.item(2);
      r.item(3, { step: S_REVIEW });
      r.item(4, { project: OTHER_PROJECT });
      r.item(5, { project: ARRIVING });
      r.bind(1, 2);
      r.bind(2, 1);
      r.dep(2, 1, "reached", S_REVIEW);
      r.dep(3, 1, "finished", null);
      r.dep(3, 2, "none", null);
      r.origin(2, 1);
      r.origin(3, null);
      r.move(1, 1, null, S_TODO, { actor: "engine" });
      r.move(2, 4, null, S_TODO);
      r.move(3, 5, null, S_TODO);
      r.move(4, 3, S_TODO, S_REVIEW, { actor: AGENT, deviceId: DEVICE, reason: "done" });
      r.run(1, 1);
      r.run(2, 4, { status: "failed", cost: null });
      r.run(3, 5);
      r.event(1, 0, 51, "started", { at: 51 });
      r.event(1, 1, 52, "text", { text: "Working." }, { deviceId: DEVICE, arrival: 53 });
      r.event(2, 0, 54, "started", { at: 54 });
      r.event(3, 0, 55, "started", { at: 55 });
      r.comment(1, 1, { asks: ADA, kind: "question", runN: 1 });
      r.comment(2, 1, { author: "human", pinnedAt: 95 });
      r.comment(3, 1, { asks: DANA, status: "addressed" });
      r.comment(4, 4, { author: "engine" });
      r.comment(5, 5);
      r.file(1, 1, 2, "notes.txt", "the notes");
      r.file(2, 1, null, "spec.txt", "the spec");
      r.file(3, 4, null, "other.txt", "elsewhere");
      r.removal(4, 1, 97);
      r.removal(5, 4, 98);
      r.watch(1, 1, S_TODO, RUN(1));
      r.watch(2, 4, S_TODO, RUN(2), { checks: 0, updatedAt: 65 });
      r.memory(1, PROJECT);
      r.memory(2, PROJECT, { run: true, replaces: MEMORY(1), superseded: [MEMORY(1)] });
      r.memory(3, null);
      r.memory(4, OTHER_PROJECT);
      r.memory(5, ARRIVING);
      r.skill(1, PROJECT, "c9-skill", 96);
      r.reported(2, 1, 88);
      r.skill(3, ARRIVING, "c9-arriving", 96);
      r.projectAgent(LOCAL_AGENT, PROJECT, "Local builder", 98);
      r.attach(LOCAL_AGENT, SERVER, 1);
      r.projectAgent(id(0xe4), ARRIVING, "Arriving builder", 98);
      r.section("agents", AGENT, 94);
      r.section("policy", "", 93, { agents: [], skills: [], modules: [] });
    },
    calls: [
      /* 0 */ call("record:changes", {}),
      /* 1 */ call("record:changes", { within: PROJECT }),
      /* 2 */ call("record:changes", { within: OTHER_PROJECT, limit: 50 }),
      /* 3 */ call("record:changes", { within: ARRIVING }),
      /* 4 */ call("record:changes", { limit: 1 }),
      /* 5 */ call("record:changes", (answers: Answers) => ({ cursors: from(4, "cursors")(answers), limit: 2 })),
      /* 6 */ call("record:changes", (answers: Answers) => ({ cursors: from(5, "cursors")(answers), limit: 2, within: PROJECT })),
      /* 7 */ call("record:changes", (answers: Answers) => ({ cursors: from(0, "cursors")(answers) })),
      /* 8 */ call("record:attachment", { attachmentId: FILE(1) }),
      /* 9 */ call("record:attachment", { attachmentId: FILE(2) }),
      /* 10 */ call("record:spend", { personId: DANA, since: 0 }),
    ],
  },
  {
    what: "every other command a desktop queues: pins, asks settled, files, claims on a group's step, watches, side calls, versions and messages",
    arrange: (r) => {
      r.board();
      r.version(1, { names: " (old)" });
      r.version(2, { current: true });
      r.item(1);
      r.item(2, { step: S_APPROVAL });
      r.item(3, { step: S_APPROVAL, assignee: ADA });
      r.item(4, { step: S_REVIEW });
      r.bind(1, 1);
      r.bind(4, 1);
      r.run(1, 1);
      r.comment(1, 1, { asks: ADA, kind: "question" });
      r.comment(2, 1);
      r.file(1, 1, 2, "notes.txt", "old notes");
      r.lease(4, DEVICE_DANA, at(0), at(30));
      r.skill(1, PROJECT, "c9-agent-skill", 96, "agent");
      r.message(1, ADA, { handledAt: 75, how: "dismissed" });
      r.message(2, ADA);
    },
    calls: [
      /* 0 */ apply(
        DEVICE,
        [
          command("pin", 1, 1, { commentId: COMMENT(2), pinned: true }),
          command("pin", 2, 1, { commentId: COMMENT(99), pinned: true }),
          command("mention", 3, 1, { commentId: COMMENT(1), targetType: "human", targetId: ADA, status: "addressed", addressedBy: ADA }),
          command("mention", 4, 1, { commentId: COMMENT(2), targetType: "agent", targetId: AGENT, status: "dismissed", addressedBy: null }),
        ],
        at(1),
      ),
      /* 1 */ apply(DEVICE, [command("pin", 5, 1, { commentId: COMMENT(2), pinned: false }), command("pin", 1, 1, { commentId: COMMENT(2), pinned: true })], at(2)),
      /* 2 */ apply(
        DEVICE,
        [
          fileCommand(2, 1, null, "spec.txt", "the spec"),
          fileCommand(3, 1, 2, "more.txt", "more of it"),
          command("attachment", 0x4f, 1, { commentId: null, attachmentId: FILE(4), name: "empty.txt", mimeType: "text/plain", size: 0 }),
          fileCommand(5, 9, null, "nowhere.txt", "no item"),
          command("attachmentRemoval", 0x50, 1, { attachmentId: FILE(1), name: "notes.txt", mimeType: "text/plain" }),
          command("attachmentRemoval", 0x51, 1, { attachmentId: FILE(77) }),
        ],
        at(3),
      ),
      /* 3 */ call("record:attachment", { attachmentId: FILE(2) }, at(3)),
      /* 4 */ apply(DEVICE_EVE, [command("claim", 0x10, 2, { commentId: COMMENT(10) }), command("claim", 0x11, 1, { commentId: COMMENT(11) })], at(4)),
      /* 5 */ apply(
        DEVICE_DANA,
        [
          command("claim", 0x12, 2, { commentId: COMMENT(12) }),
          command("claim", 0x13, 3, { commentId: COMMENT(13) }),
          command("takeover", 0x14, 3, { commentId: COMMENT(14), fromPersonId: EVE }),
          command("takeover", 0x15, 3, { commentId: COMMENT(15), fromPersonId: ADA }),
          command("assign", 0x16, 2, { commentId: COMMENT(16), personId: EVE }),
          command("assign", 0x17, 2, { commentId: COMMENT(17), personId: ADA }),
          command("claim", 0x18, 9, { commentId: COMMENT(18) }),
        ],
        at(5),
      ),
      /* 6 */ apply(NOBODY, [command("claim", 0x19, 1, { commentId: COMMENT(19) })], at(5)),
      /* 7 */ apply(
        DEVICE,
        [
          watchCommand(1, 1, S_TODO, RUN(1), 1),
          { ...watchCommand(2, 1, S_TODO, RUN(1), 0), updatedAt: at(1) },
          { ...watchCommand(3, 1, S_TODO, RUN(1), 3), updatedAt: at(3) },
          watchCommand(4, 9, S_TODO, null, 1),
          sideCallCommand(1, 1, 1),
          { ...sideCallCommand(1, 1, 1), id: COMMAND(0x5ff), costMicrocents: 9 },
          { ...sideCallCommand(2, 1, null), outcome: "failed", reason: "timeout", cacheReadTokens: 4, cacheWriteTokens: null, forkMode: "plain", forkFallbackReason: "no fork" },
        ],
        at(6),
      ),
      /* 8 */ apply(
        DEVICE,
        [
          command("rebind", 0x20, 1, { version: 2, commentId: COMMENT(20), note: "Moved to the current version." }),
          command("rebind", 0x21, 4, { version: 2, commentId: COMMENT(21) }),
          command("rebind", 0x22, 2, { version: 9, commentId: COMMENT(22) }),
          command("rebind", 0x23, 1, { version: 2, commentId: COMMENT(23) }),
        ],
        at(7),
      ),
      /* 9 */ apply(
        DEVICE,
        [
          command("sendMessage", 0x30, 1, { messageId: MESSAGE(10), message: { recipientId: ADA, projectId: PROJECT, source: "skills", body: "A skill was archived.", subject: "Skills" } }),
          command("sendMessage", 0x31, 1, { messageId: MESSAGE(10), message: { recipientId: ADA, projectId: PROJECT, source: "skills", body: "A skill was archived.", subject: "Skills" } }),
          command("sendMessage", 0x32, 1, { messageId: MESSAGE(11), message: { recipientId: DANA, source: "ask", body: "Which one?", options: ["This", { kind: "open", label: "Sign in", opens: { type: "runtimeSignIn", runtime: "codex" } }], jobId: null } }),
        ],
        at(8),
      ),
      /* 10 */ call("record:messages", { deviceId: DEVICE }, at(8)),
      /* 11 */ call("record:messages", { deviceId: DEVICE, cursor: cursor(76), limit: 5 }, at(8)),
      /* 12 */ apply(
        DEVICE,
        [
          commentCommand(30, 9),
          commentCommand(31, 1, { authorType: "human", authorId: ADA, parentId: COMMENT(1), mentions: [{ type: "agent", agentId: REVIEWER }, { type: "human", personId: null, status: "addressed", addressedBy: DANA }], attachments: [{ id: FILE(3), name: "more.txt", mimeType: "text/plain", size: 10 }], options: ["Yes", "No"] }),
          commentCommand(31, 1, { authorType: "human", authorId: ADA, id: COMMAND(0x3ff) }),
          runCommand(7, 9),
          runCommand(8, 1, { agentId: null, stepId: null, startedAt: null, status: "queued", dryRun: true, attempt: 2, interruption: "sleep", turnsScope: "attempt", updatedAt: at(1) }),
          eventsCommand(7, 9, 1, [{ seq: 0, ts: at(1), type: "text", payload: { text: "A run the record has not got." } }]),
          eventsCommand(8, 1, 1, [{ seq: 0, ts: at(1), type: "skills_settled", payload: { loaded: [] } }]),
          moveCommand(5, 1, S_TODO, "c9-nowhere"),
          moveCommand(6, 9, S_TODO, S_REVIEW),
          moveCommand(7, 1, S_REVIEW, S_APPROVAL, { runId: RUN(1), resultKey: "approved" }),
        ],
        at(9),
      ),
      /* 13 */ apply(DEVICE_EVE, [moveCommand(8, 2, S_APPROVAL, S_DONE, { actor: "human", resultKey: "approve" })], at(10)),
      /* 14 */ apply(DEVICE_DANA, [moveCommand(9, 3, S_APPROVAL, S_DONE, { actor: "human", resultKey: "approve" }), moveCommand(10, 2, S_APPROVAL, S_DONE, { actor: "human", reason: "approved" })], at(11)),
      /* 15 */ apply(DEVICE, [{ kind: "transition", id: COMMAND(0x4ff), transitionId: MOVE(9), itemId: ITEM(3), fromStepId: S_APPROVAL, toStepId: S_DONE, actor: "human" }], at(12)),
      /* 16 */ call("record:changes", {}, at(13)),
      /* 17 */ call("record:renew", { deviceId: DEVICE_DANA, itemIds: [], releaseOthers: true }, at(13)),
      /* 18 */ call("record:renew", { deviceId: DEVICE_DANA, itemIds: [ITEM(4)] }, at(40)),
      /* 19 */ apply(DEVICE, [], at(41)),
    ],
  },
  {
    what: "what the record refuses before it reads a row: each channel's payload, said in the contract's words",
    arrange: (r) => {
      r.board();
      r.item(1);
    },
    calls: [
      call("record:renew"),
      call("record:renew", {}),
      call("record:renew", { deviceId: "", itemIds: "SC-1", releaseOthers: "yes" }),
      call("record:renew", { deviceId: DEVICE, itemIds: [ITEM(1), 7] }),
      call("record:release", { deviceId: 1 }),
      call("record:release", { deviceId: DEVICE, itemId: "" }),
      call("record:spend", { personId: ADA, since: -1 }),
      call("record:spend", { personId: "", since: "yesterday" }),
      call("record:spend", { personId: ADA, since: 1.5 }),
      call("record:attachment", {}),
      call("record:attachment", { attachmentId: "" }),
      call("record:attachment", null),
      call("record:messages", {}),
      call("record:messages", { deviceId: DEVICE, limit: 0 }),
      call("record:messages", { deviceId: DEVICE, limit: 501, cursor: { ts: -1, id: 4 } }),
      call("record:messages", { deviceId: DEVICE, cursor: null }),
      call("record:changes"),
      call("record:changes", { limit: 0 }),
      call("record:changes", { limit: 1001 }),
      call("record:changes", { limit: 1.5, within: 5 }),
      call("record:changes", { cursors: { items: { ts: "then" }, runs: 4, nothing: { ts: 1, id: "a" } } }),
      call("record:changes", { cursors: { items: { ts: 21, id: ITEM(1) } }, within: null, more: true }),
      call("record:apply", {}),
      call("record:apply", { deviceId: DEVICE, commands: [{ kind: "nope", id: COMMAND(1) }] }),
      call("record:apply", { deviceId: DEVICE, commands: [{ id: COMMAND(1) }, 4] }),
      call("record:apply", { deviceId: DEVICE, commands: Array.from({ length: 201 }, (_, n) => command("claim", n, 1, { commentId: COMMENT(n) })) }),
      call("record:apply", { deviceId: DEVICE, commands: [runCommand(1, 1, { attempt: 0 }), runCommand(2, 1, { attempt: 1.5, interruption: "nap", dryRun: "no" }), runCommand(3, 1, { status: 4, startedAt: "now" })] }),
      call("record:apply", { deviceId: DEVICE, commands: [eventsCommand(1, 1, 1, [{ seq: -1, ts: 1, type: "text", payload: null }]), { kind: "runEvents", id: COMMAND(2), runId: RUN(1), itemId: ITEM(1), events: [{ seq: 0, ts: 1, type: "text" }] }] }),
      call("record:apply", { deviceId: DEVICE, commands: [commentCommand(1, 1, { authorType: "robot" }), commentCommand(2, 1, { options: [{ label: "", value: "x" }] }), commentCommand(3, 1, { options: "none" }), commentCommand(4, 1, { mentions: [{ type: "cat" }, { type: "agent" }, { type: "human", personId: 3 }] })] }),
      call("record:apply", { deviceId: DEVICE, commands: [commentCommand(5, 1, { attachments: [{ id: FILE(1), name: "a.txt", mimeType: "text/plain", size: -1 }], createdAt: "then", pinned: 1 })] }),
      call("record:apply", { deviceId: DEVICE, commands: [{ ...sideCallCommand(1, 1, null), purpose: "guessing", outcome: "fine", reason: "tired", durationMs: -1, forkMode: "fast" }, { ...watchCommand(1, 1, S_TODO, null, 1.5), postedNewsIds: [1] }] }),
      call("record:apply", { deviceId: DEVICE, commands: [command("sendMessage", 1, 1, { messageId: MESSAGE(1), message: { recipientId: "", source: "", body: "" } }), command("sendMessage", 2, 1, { messageId: MESSAGE(2) }), command("rebind", 3, 1, { version: 0, commentId: COMMENT(1) })] }),
      call("record:apply", { deviceId: DEVICE, commands: [command("mention", 1, 1, { commentId: COMMENT(1), targetType: "team", targetId: null, status: "addressed", addressedBy: null }), command("pin", 2, 1, { commentId: COMMENT(1) }), command("assign", 3, 1, { commentId: COMMENT(1) }), command("takeover", 4, 1, {}), moveCommand(1, 1, S_TODO, S_REVIEW, { actor: null })] }),
      call("record:apply", { deviceId: DEVICE, commands: [command("sendMessage", 5, 1, { messageId: MESSAGE(5), message: { recipientId: ADA, source: "ask", body: "Which?", options: [{ label: "Only a label" }] } })] }),
      call("record:sendMessage", {}),
      call("record:restoreSkillVersion", {}),
      call("record:restoreSkillVersion", { deviceId: DEVICE, skillId: "", versionId: VERSION(1), agentId: "", content: { description: 1, files: [{ path: "a.md" }] } }),
      call("record:restoreSkillVersion", { deviceId: DEVICE, skillId: SKILL(1), versionId: VERSION(1), agentId: "a".repeat(101), content: "the same" }),
      call("record:memoryConsolidations", {}),
      call("record:memoryConsolidations", { scope: { kind: "team", id: "" }, before: { startedAt: "then" }, limit: 201 }),
      call("record:memoryConsolidations", { scope: { kind: "project", id: PROJECT }, before: null, limit: 0 }),
      call("record:sendMessage", { deviceId: "", message: { recipientId: ADA, source: "ask", body: "", options: "none", subject: "" } }),
    ],
  },
  {
    what: "a device's message about a project the record holds, written to each administrator, and the ones the record sends nothing for",
    arrange: (r) => {
      r.board();
      r.project(ARRIVING, "Arriving", "AR", { adoptingAt: 99 });
      r.message(1, DANA);
    },
    calls: [
      /* 0 */ call("record:sendMessage", { deviceId: DEVICE, message: { recipientId: DANA, projectId: PROJECT, source: "budget", body: "The job went over its budget.", subject: "job-1" } }, at(1)),
      /* 1 */ call("record:sendMessage", { deviceId: DEVICE_DANA, message: { recipientId: DANA, projectId: PROJECT, jobId: "job-unknown", source: "ask", body: "Which one?", options: ["This", "That"], subject: null } }, at(2)),
      /* 2 */ call("record:sendMessage", { deviceId: NOBODY, message: { recipientId: DANA, projectId: PROJECT, source: "ask", body: "From nobody." } }, at(3)),
      /* 3 */ call("record:sendMessage", { deviceId: DEVICE, message: { recipientId: DANA, source: "ask", body: "About no project." } }, at(3)),
      /* 4 */ call("record:sendMessage", { deviceId: DEVICE, message: { recipientId: DANA, projectId: id(0x9f), source: "ask", body: "About a project that is not here." } }, at(3)),
      /* 5 */ call("record:sendMessage", { deviceId: DEVICE, message: { recipientId: DANA, projectId: ARRIVING, source: "ask", body: "About a project still arriving." } }, at(3)),
      /* 6 */ call("record:messages", { deviceId: DEVICE }, at(4)),
      /* 7 */ call("record:messages", { deviceId: DEVICE_DANA }, at(4)),
    ],
  },
  {
    what: "a version of a skill put back on the record, by its id or by what it held, and what the record restores nothing for",
    arrange: (r) => {
      r.board();
      r.project(ARRIVING, "Arriving", "AR", { adoptingAt: 99 });
      r.skill(1, PROJECT, "c9-skill", 96);
      r.reported(2, 1, 88);
      r.skill(3, ARRIVING, "c9-arriving", 96);
      r.skill(4, PROJECT, "c9-locked", 96, "agent", { locked: true, archivedAt: 97 });
      r.skill(6, PROJECT, "c9-other", 96);
    },
    calls: [
      /* 0 */ call("record:restoreSkillVersion", { deviceId: DEVICE_DANA, skillId: SKILL(1), versionId: VERSION(2) }, at(1)),
      /* 1 */ call("record:restoreSkillVersion", { deviceId: DEVICE_DANA, skillId: SKILL(1), versionId: VERSION(77), content: { description: "What it is for.", body: "How to do it.", files: [] } }, at(2)),
      /* 2 */ call("record:restoreSkillVersion", { deviceId: DEVICE_DANA, skillId: SKILL(1), versionId: VERSION(77), content: { description: "What it is for.", body: "Something the record never held.", files: [] } }, at(3)),
      /* 3 */ call("record:restoreSkillVersion", { deviceId: DEVICE_DANA, skillId: SKILL(1), versionId: VERSION(6) }, at(3)),
      /* 4 */ call("record:restoreSkillVersion", { deviceId: DEVICE_DANA, skillId: SKILL(9), versionId: VERSION(1) }, at(3)),
      /* 5 */ call("record:restoreSkillVersion", { deviceId: DEVICE_DANA, skillId: SKILL(3), versionId: VERSION(3) }, at(3)),
      /* 6 */ call("record:restoreSkillVersion", { deviceId: DEVICE_DANA, skillId: SKILL(4), versionId: VERSION(4), agentId: AGENT }, at(4)),
      /* 7 */ call("record:restoreSkillVersion", { deviceId: NOBODY, skillId: SKILL(4), versionId: VERSION(4), agentId: null, content: null }, at(5)),
      /* 8 */ call("record:changes", {}, at(6)),
    ],
  },
  {
    what: "a skill restored under a published packs section: only an administrator's device may",
    arrange: (r) => {
      r.board();
      r.skill(1, PROJECT, "c9-skill", 96);
      r.reported(2, 1, 88);
      r.section("packs", "", 93);
    },
    calls: [
      /* 0 */ call("record:restoreSkillVersion", { deviceId: DEVICE_DANA, skillId: SKILL(1), versionId: VERSION(2) }, at(1)),
      /* 1 */ call("record:restoreSkillVersion", { deviceId: NOBODY, skillId: SKILL(1), versionId: VERSION(2) }, at(1)),
      /* 2 */ call("record:restoreSkillVersion", { deviceId: DEVICE, skillId: SKILL(1), versionId: VERSION(2), agentId: AGENT }, at(2)),
    ],
  },
  {
    what: "a scope's consolidations, newest first and a page at a time",
    arrange: (r) => {
      r.board();
      r.memory(1, PROJECT);
      r.memory(2, PROJECT);
      r.consolidation(1, "project", PROJECT, 100, { retired: [MEMORY(1)], written: [MEMORY(2)], note: "Two notes said the same thing." });
      r.consolidation(2, "project", PROJECT, 200, { status: "failed", trigger: "cap" });
      r.consolidation(3, "project", PROJECT, 200, { status: "restored", trigger: "manual", retired: [MEMORY(2)] });
      r.consolidation(4, "project", PROJECT, 300, { status: "running", trigger: "container_done" });
      r.consolidation(5, "project", OTHER_PROJECT, 400, { status: "skipped" });
      r.consolidation(6, "container", ITEM(1), 500);
    },
    calls: [
      /* 0 */ call("record:memoryConsolidations", { scope: { kind: "project", id: PROJECT } }),
      /* 1 */ call("record:memoryConsolidations", { scope: { kind: "project", id: PROJECT }, limit: 2 }),
      /* 2 */ call("record:memoryConsolidations", (answers: Answers) => ({ scope: { kind: "project", id: PROJECT }, before: from(1, "next")(answers), limit: 1 })),
      /* 3 */ call("record:memoryConsolidations", (answers: Answers) => ({ scope: { kind: "project", id: PROJECT }, before: from(2, "next")(answers), limit: 2 })),
      /* 4 */ call("record:memoryConsolidations", { scope: { kind: "project", id: PROJECT }, limit: 4 }),
      /* 5 */ call("record:memoryConsolidations", { scope: { kind: "container", id: ITEM(1) }, before: { startedAt: 500, id: CONSOLIDATION(7) } }),
      /* 6 */ call("record:memoryConsolidations", { scope: { kind: "workspace", id: "nowhere" }, limit: 200 }),
    ],
  },
  {
    what: "W8 LB-1: a module's run on a device asking the record for a work item, and what the record refuses it for",
    arrange: (r) => {
      r.board();
      r.item(1);
      r.item(2);
      r.item(3);
      r.lease(1, DEVICE, NOW - 10 * MINUTE, NOW + 10 * MINUTE);
      r.lease(2, DEVICE_DANA, NOW - 10 * MINUTE, NOW + 10 * MINUTE);
      r.lease(3, DEVICE, NOW - 10 * MINUTE, NOW + 10 * MINUTE);
      r.run(1, 3);
      r.module(MODULE, "Split", { create: true });
      r.module(MODULE_NO_CREATE, "Read only", { create: false });
      r.module(MODULE_ARCHIVED, "Retired", { create: true }, { archivedAt: 17 });
    },
    calls: [
      /* 0 */ createItem(DEVICE, 9, {}),
      /* 1 */ createItem(DEVICE, 2, {}),
      /* 2 */ createItem(DEVICE, 1, {}, { module: id(0xdf) }),
      /* 3 */ createItem(DEVICE, 1, {}, { module: MODULE_ARCHIVED }),
      /* 4 */ createItem(DEVICE, 1, {}, { module: MODULE_NO_CREATE }),
      /* 5 */ createItem(DEVICE, 1, {}, { run: runCommand(7, 3, { agentId: null, action: "module" }) }),
      /* 6 */ createItem(DEVICE, 1, {}, { run: runCommand(1, 1, { agentId: null, action: "module" }) }),
      /* 7 */ createItem(DEVICE, 1, { wait: "created_waits" }),
      /* 8 */ createItem(DEVICE, 1, { wait: "created_waits" }),
      /* 9 */ createItem(DEVICE, 1, { idempotencyKey: "split-2", dependsOn: ["SC-3", "SC-404"] }),
      /* 10 */ createItem(DEVICE, 1, { idempotencyKey: "split-3", dependsOn: ["SC-3"], wait: "this_waits", parent: "SC-2" }),
      /* 11 */ createItem(DEVICE, 3, { idempotencyKey: "split-4" }, { run: runCommand(1, 3, { agentId: AGENT }) }),
      /* 12 */ call("record:createItem", {}),
      /* 13 */
      call("record:createItem", {
        deviceId: DEVICE,
        originItemId: ITEM(1),
        moduleId: MODULE,
        run: { kind: "run" },
        creation: { idempotencyKey: "", wait: "later", dependsOn: [7], spec: [] },
        atCap: "yes",
      }),
    ],
  },
  {
    what: "W8 LB-1: what an item waits for, changed on the record, and what the record refuses a change for",
    arrange: (r) => {
      r.board();
      r.item(1);
      r.item(2);
      r.item(3, { step: S_APPROVAL, assignee: DANA });
      r.item(4);
      r.dep(2, 1, "finished", null);
      r.project(ARRIVING, "Arriving", "AR", { adoptingAt: 15 });
      r.item(5, { project: ARRIVING });
    },
    calls: [
      /* 0 */ changeDependencies(NOBODY, 1, { add: ["SC-4"] }),
      /* 1 */ changeDependencies(DEVICE, 9, { add: ["SC-4"] }),
      /* 2 */ changeDependencies(DEVICE, 5, { add: ["SC-4"] }),
      /* 3 */ changeDependencies(DEVICE_EVE, 3, { add: ["SC-4"] }, at(1)),
      /* 4 */ changeDependencies(DEVICE, 3, { add: ["SC-4"] }, at(2)),
      /* 5 */ changeDependencies(DEVICE, 1, { add: ["SC-3", ITEM(4)], why: "The reorder card said so." }, at(3)),
      /* 6 */ changeDependencies(DEVICE_DANA, 2, { remove: ["SC-1"] }, at(4)),
      /* 7 */ changeDependencies(DEVICE_DANA, 3, { add: ["SC-1"] }, at(5)),
      /* 8 */ changeDependencies(DEVICE, 1, {}, at(6)),
      /* 9 */ changeDependencies(DEVICE, 1, { update: [{ item: "SC-4", wait: "none" }] }, at(7)),
      /* 10 */ changeDependencies(DEVICE, 4, { add: [{ item: "SC-2", wait: "finished" }], remove: ["SC-9"] }, at(8)),
      /* 11 */ call("record:changeDependencies", {}),
      /* 12 */ call("record:changeDependencies", { deviceId: DEVICE, itemId: ITEM(1), add: ["", { item: "SC-2", wait: "soon" }], remove: [""], update: [{ item: "SC-2" }], why: 4 }),
    ],
  },
  {
    what: "W8 LB-1: an item type changed on the record by an administrator's device, and here by the desktop's own itemTypes:update",
    arrange: (r) => {
      r.board();
      r.ownType(OWN_TYPE, PROJECT, "bug", [
        { name: "severity", kind: "string", required: true },
        { name: "steps", kind: "string", required: false },
      ]);
      r.project(ARRIVING, "Arriving", "AR", { adoptingAt: 15 });
      r.ownType(ARRIVING_TYPE, ARRIVING, "chore", []);
      r.item(1);
    },
    calls: [
      /* 0 */ call("record:updateItemType", { deviceId: NOBODY, id: OWN_TYPE, label: "Defect" }),
      /* 1 */ call("record:updateItemType", { deviceId: DEVICE_DANA, id: OWN_TYPE, label: "Defect" }),
      /* 2 */ call("record:updateItemType", { deviceId: DEVICE, id: id(0x7f), label: "Defect" }),
      /* 3 */ call("record:updateItemType", { deviceId: DEVICE, id: ARRIVING_TYPE, label: "Task" }),
      /* 4 */ call("record:updateItemType", { deviceId: DEVICE, id: OWN_TYPE, label: "  Defect  ", plural: "Defects" }, at(1)),
      /* 5 */ call("record:updateItemType", { deviceId: DEVICE, id: TYPE, container: true }, at(2)),
      /* 6 */ call("record:updateItemType", { deviceId: DEVICE, id: TYPE, actionOverrides: { implement: "build" } }, at(3)),
      /* 7 */ call("record:updateItemType", { deviceId: DEVICE, id: TYPE, fields: [{ name: "Customer name", kind: "string", required: false }] }, at(4)),
      /* 8 */
      call(
        "record:updateItemType",
        {
          deviceId: DEVICE,
          id: OWN_TYPE,
          fields: [
            { name: "severity", kind: "number", required: true },
            { name: "Found in", kind: "string list", required: false },
          ],
        },
        at(5),
      ),
      /* 9 */ call("itemTypes:update", { id: OWN_TYPE, label: "Bug", fields: [{ name: "severity", kind: "string", required: false }] }, at(6)),
      /* 10 */ call("itemTypes:update", { id: id(0x7f), label: "Gone" }),
      /* 11 */ call("itemTypes:update", { id: TYPE, container: true }),
      /* 12 */ call("itemTypes:update", { id: TYPE, label: "Story", plural: "Stories", fields: [{ name: "Size", kind: "number", required: true }] }, at(7)),
      /* 13 */ call("record:updateItemType", {}),
      /* 14 */ call("record:updateItemType", { deviceId: DEVICE, id: "", label: "", fields: [{ name: "", kind: "date" }], container: 1 }),
      /* 15 */ call("itemTypes:update", { label: "" }),
    ],
  },
];

// ---------------------------------------------------------------------------------------------
// The record, and the recording.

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

let handle: DbHandle;
/** Every table of the schema, in the order a case's rows are loaded. */
let TABLES: string[] = [];

beforeAll(async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  vi.spyOn(console, "warn").mockImplementation(() => {});
  handle = openMigratedTestDb();
  const platform = fakePlatform();
  userData = platform.userDataPath;
  const { registerAllHandlers } = await import("../ipc/handlers.js");
  registerAllHandlers(handle.db, engine, { platform });
  TABLES = handle.db
    .all<{ name: string }>(sql`SELECT name FROM sqlite_master WHERE type = 'table' AND sql NOT LIKE 'CREATE VIRTUAL%' ORDER BY name`)
    .map((row) => row.name)
    .filter((name) => !name.startsWith("sqlite_") && !name.startsWith("__drizzle") && !name.startsWith("memories_fts"));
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

/** Every file under `<userData>/attachments`, relative to `<userData>` and in order, with what it holds. */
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
  return Object.entries(found).sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0));
}

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;
const UUIDS = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/g;

/** The ids a case minted renamed in order of first appearance, so the recording is the same on every run. */
function steadied(recorded: { tables: unknown; calls: Record<string, unknown>[]; after: unknown }): { calls: unknown[]; after: unknown } {
  const known = new Set<string>();
  const collect = (value: unknown): void => {
    if (typeof value === "string") known.add(value);
    else if (Array.isArray(value)) value.forEach(collect);
    else if (typeof value === "object" && value !== null) Object.values(value).forEach(collect);
  };
  collect(recorded.tables);
  for (const each of recorded.calls) collect(each.payload);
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
  for (const table of TABLES) db.run(sql.raw(`DELETE FROM "${table}"`));
  removeScratch(join(userData, "attachments"));
  recordedCase.arrange(rows(db));
  db.run(sql`PRAGMA foreign_keys = ON`);
  const tables = unplaced(snapshot(db));
  // The files the case starts with, which the replay writes before its first call.
  const stored = unplaced(storedFiles());

  const heard: { fired: unknown[]; pushes: unknown[] } = { fired: [], pushes: [] };
  const listening = [
    onCommentPosted(db, (comment, context) => heard.fired.push({ bus: "commentPosted", comment, context })),
    onCommentPinned(db, (pinned) => heard.fired.push({ bus: "commentPinned", pinned })),
    onMentionSettled(db, (settled) => heard.fired.push({ bus: "mentionSettled", settled })),
    onTransitionApplied(db, (transition) => heard.fired.push({ bus: "transitionApplied", transition })),
    onItemAttachmentsChanged(db, {
      added: (itemId, attachments) => heard.fired.push({ bus: "itemAttachmentsAdded", itemId, attachments }),
      removed: (attachment) => heard.fired.push({ bus: "itemAttachmentRemoved", attachment }),
    }),
    bridgePushChannels({ send: (wireChannel, payload) => heard.pushes.push({ channel: wireChannel.replace(/^push:/, ""), payload }) }),
  ];

  const answers: Answers = [];
  const calls: Record<string, unknown>[] = [];
  try {
    for (const each of recordedCase.calls) {
      const now = each.now ?? NOW;
      const given = typeof each.payload === "function" ? (each.payload as (answers: Answers) => unknown)(answers) : each.payload;
      const payload = given === undefined ? undefined : (JSON.parse(JSON.stringify(given)) as unknown);
      heard.fired = [];
      heard.pushes = [];
      vi.useFakeTimers({ toFake: ["Date"], now });
      let result: unknown;
      try {
        result = await dispatchIpc(each.channel, payload === undefined ? undefined : placed(structuredClone(payload)));
        await new Promise((resolve) => setImmediate(resolve));
      } finally {
        vi.useRealTimers();
      }
      const answered = JSON.parse(JSON.stringify(result)) as { ok?: boolean; data?: unknown };
      answers.push(answered.ok === true ? answered.data : answered);
      calls.push({
        channel: each.channel,
        ...(payload === undefined ? {} : { payload }),
        now,
        result: unplaced(answered),
        fired: unplaced(JSON.parse(JSON.stringify(heard.fired))),
        pushes: unplaced(JSON.parse(JSON.stringify(heard.pushes))),
        stored: unplaced(storedFiles()),
      });
    }
  } finally {
    for (const stop of listening) stop();
  }
  return { what: recordedCase.what, tables, stored, ...steadied({ tables, calls, after: unplaced(snapshot(db)) }) };
}

it("records what the record answers a device, writes, announces and pushes, as the Rust must", async () => {
  const cases: unknown[] = [];
  for (const recordedCase of CASES) cases.push(await record(handle.db, recordedCase));
  const called = new Set(CASES.flatMap((recordedCase) => recordedCase.calls.map((each) => each.channel)));
  if ([...called].sort().join() !== [...CHANNELS].sort().join()) throw new Error("every channel this slice ports must be recorded, and only those");
  holdTo("ported-record.json", { channels: CHANNELS, tables: TABLES, cases });
});
