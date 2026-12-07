import { LOCAL_PERSON_ID, type IpcChannel, type PipelineExport } from "@eo/core";
import { sql } from "drizzle-orm";
import { afterAll, beforeAll, it, vi } from "vitest";
import type { Db, DbHandle } from "../db/client.js";
import { markReplica } from "../db/recordRole.js";
import { ensureCurrentVersion } from "../db/repos/index.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import type { EngineHandle } from "../ipc/domainCommands.js";
import { bridgePushChannels } from "../ipc/push.js";
import { clearHandlerRegistry, dispatchIpc } from "../ipc/registry.js";
import { observeShellEffects } from "../ipc/shellEffects.js";
import { suggestionDoors } from "../ipc/suggestionCommands.js";
import { exportPipeline } from "../modules/pipelineTransfer.js";
import { fakePlatform } from "../testing/platform.js";
import { holdTo } from "../testing/portedRecorder.js";
import { removeScratch } from "../testing/scratch.js";

/**
 * W8 C4a (rust/W8.md): the pipelines, sections and suggestions channels the core answers
 * (`rust/eo-core/src/core/channels/pipelines/`), and what approving a suggestion asks of the
 * process that holds the record (`suggestionDoors(db)`: `suggestionRefusal`, `settleSuggestion`),
 * which the core's own pack answers now (`call pack.suggestions.*`, F1b).
 *
 * Each case is a record's rows (a pipeline with a version, the suggestions pipeline, suggestions
 * whose output is a pipeline document exported from those rows and changed) and calls in turn
 * with the clock stopped: a channel through the real handlers (`registerAllHandlers`,
 * `dispatchIpc`), a door of `suggestionDoors(db)` as the core's `items:decide` asks it (no device
 * stamped), or a statement that moves the rows between calls as work would. Each call records its
 * answer, its pushes and its shell effects; each case its rows before and after. A case may make
 * the database a replica (`markReplica`), as a signed-in desktop's is.
 *
 * Ids the backend minted, while arranging or answering, are renamed in order of first
 * appearance (whole or inside a JSON column), so the file is the same on every run. The replay
 * is `apps/shell/tests/ported/pipeline_sections.rs`.
 */
vi.mock("electron", () => {
  throw new Error("The shell's backend loaded Electron.");
});

const NOW = 1_750_000_000_000;
const PREFIX = "01900000-0000-7000-8000-";
const id = (n: number): string => `${PREFIX}${n.toString(16).padStart(12, "0")}`;

const PROJECT = id(0x91);
const STORY = id(0x71);
const SUGGESTION_TYPE = id(0x72);
const PIPE = id(0x51);
const PIPE2 = id(0x52);
const SPIPE = id(0x53);
const ARCHIVED_PIPE = id(0x54);
const S_TODO = id(0x61);
const S_BUILD = id(0x62);
const S_LINT = id(0x63);
const S_DONE = id(0x64);
const S_CHAT = id(0x65);
const S_NEW = id(0x66);
const S2_IN = id(0x67);
const S_REVIEW = id(0x68);
const S_SETTLED = id(0x69);
const AGENT = id(0xe1);
const MODULE = id(0xd1);
const OLD_MODULE = id(0xd2);
const AUTHOR = id(0xa1);
const DANA = id(0xa2);
const ITEM = (n: number): string => id(0x1000 + n);
const DEVICE = "laptop-1";

/** Every table the channels and the doors read or write, parents first. */
const TABLES = [
  "app_settings",
  "people",
  "devices",
  "projects",
  "item_types",
  "agents",
  "mcp_servers",
  "skills",
  "skill_versions",
  "agent_mcp_servers",
  "agent_skills",
  "modules",
  "module_tests",
  "module_versions",
  "pipelines",
  "pipeline_steps",
  "step_routes",
  "pipeline_versions",
  "published_sections",
  "items",
  "comments",
  "comment_mentions",
  "outbox",
] as const;

const CHANNELS: IpcChannel[] = ["pipelines:divergence", "sections:list", "sections:publishPreflight", "sections:publish"];

type Call =
  | { channel: IpcChannel; payload?: unknown; now?: number }
  | { door: "refusal" | "settle"; itemId: string; resultKey: string; now?: number }
  | { sql: string };

interface Case {
  what: string;
  replica?: true;
  arrange: (rows: Rows) => void;
  calls: Call[];
}

type Rows = ReturnType<typeof rows>;

const MANIFEST = JSON.stringify({ name: "Lint", description: "Lints.", inputs: {}, results: ["done"] });
/** An older version's cases as it froze them, one with a field a version does not keep. */
const OLD_TESTS = JSON.stringify([{ id: id(0x4001), description: "Old", source: "s0", createdAt: 1, updatedAt: 1, extra: true }]);

function rows(db: Db) {
  const run = (statement: ReturnType<typeof sql>): void => {
    db.run(statement);
  };
  return {
    people(): void {
      run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${LOCAL_PERSON_ID}, 'You', 1, 1)`);
      run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${AUTHOR}, 'Ari', 2, 0)`);
      run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${DANA}, 'Dana', 3, 1)`);
    },
    devices(): void {
      run(sql`INSERT INTO devices (id, person_id, name, token_hash, created_at) VALUES (${DEVICE}, ${DANA}, 'Laptop', 'hash', 2)`);
      run(sql`INSERT INTO devices (id, person_id, name, token_hash, created_at) VALUES ('desk-2', ${AUTHOR}, 'Desk', 'hash-2', 3)`);
      run(sql`INSERT INTO devices (id, person_id, name, token_hash, created_at, revoked_at) VALUES ('old-3', ${AUTHOR}, 'Old', 'hash-3', 3, 9)`);
      // A device whose person has gone: not on the list a publish reaches.
      run(sql`INSERT INTO devices (id, person_id, name, token_hash, created_at) VALUES ('orphan-4', ${id(0xaf)}, 'Orphan', 'hash-4', 4)`);
    },
    /** The project, its story type and the suggestion type, an agent, and two modules. */
    catalogue(): void {
      run(sql`INSERT INTO projects (id, name, key_prefix, created_at, updated_at) VALUES (${PROJECT}, 'Shop', 'SHOP', 1, 1)`);
      run(
        sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at)
            VALUES (${STORY}, ${PROJECT}, 'developer', 'story', 'Story', 'Stories', 0,
                    '{"type":"object","properties":{"size":{"type":"string"}},"required":[]}', '{}', 1)`,
      );
      run(
        sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at)
            VALUES (${SUGGESTION_TYPE}, ${PROJECT}, 'eo', 'pipeline_change', 'Pipeline change', 'Pipeline changes', 0,
                    '{"type":"object","properties":{},"required":[]}', '{}', 1)`,
      );
      run(
        sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, updated_at)
            VALUES (${AGENT}, 'Builder', 'implementer', 'claude', 'm', 'Build it.', '{}', 1, 0)`,
      );
      run(
        sql`INSERT INTO modules (id, slug, name, description, code, manifest, source, approved_at, created_at, updated_at)
            VALUES (${MODULE}, 'lint', 'Lint', 'Lints.', 'export default 2', ${MANIFEST}, 'user', 30, 10, 20)`,
      );
      run(
        sql`INSERT INTO module_tests (id, module_id, description, source, created_at, updated_at)
            VALUES (${id(0x4002)}, ${MODULE}, 'Two', 's2', 2, 6), (${id(0x4001)}, ${MODULE}, 'One', 's1', 1, 5)`,
      );
      run(
        sql`INSERT INTO module_versions (id, module_id, number, name, description, code, manifest, tests, approved_at, created_at)
            VALUES (${id(0x3001)}, ${MODULE}, 1, 'Lint', 'Lints.', 'export default 1', ${MANIFEST},
                    ${OLD_TESTS}, 11, 11),
                   (${id(0x3002)}, ${MODULE}, 2, 'Lint', 'Lints.', 'export default 2', ${MANIFEST}, '[]', 30, 20)`,
      );
      run(
        sql`INSERT INTO modules (id, slug, name, description, code, manifest, source, created_at, updated_at, archived_at)
            VALUES (${OLD_MODULE}, 'aa-old', 'Old', 'Gone.', 'export default 0', ${MANIFEST}, 'architect', 1, 2, 3)`,
      );
    },
    /**
     * The installation's tool surface for the agents and packs sections (W8 LD-3): a project's own
     * agent and a deleted one beside the global, an MCP server and two skills attached, a skill's
     * reported and unreported versions, and an archived skill.
     */
    toolSurface(): void {
      run(
        sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, archived_at, deleted_at, project_id, revision, updated_at)
            VALUES (${id(0xe2)}, 'Shop reviewer', 'reviewer', 'codex', NULL, 'Review it.', '{"allowedTools":["Read"]}', 1, NULL, NULL, ${PROJECT}, 4, 0),
                   (${id(0xe3)}, 'Gone', 'qa', 'claude', NULL, 'Was here.', '{}', 0, 5, 6, NULL, 2, 0)`,
      );
      run(sql`UPDATE agents SET revision = 3, config = '{"allowedTools":["Read","mcp__slack__post"],"x":{"b":1,"a":2}}' WHERE id = ${AGENT}`);
      run(
        sql`INSERT INTO mcp_servers (id, name, description, transport, command, args, url, headers, auth_kind, bearer_token_env_name, env_names, enabled, created_at, updated_at, archived_at, connector)
            VALUES (${id(0xc1)}, 'slack', '', 'stdio', 'slack', '[]', NULL, '{}', 'header', NULL, '[]', 1, 1000, 2000, NULL, NULL)`,
      );
      run(
        sql`INSERT INTO skills (id, slug, name, description, body, files, disable_model_invocation, enabled, scope, scope_id, project_id, created_at, updated_at, local_changed_at, archived_at, created_by, locked)
            VALUES (${id(0xb1)}, 'tidy', 'Tidy', 'When to tidy.', '# Tidy', '[{"path":"a.md","content":"A"}]', 0, 1, 'global', NULL, NULL, 1000, 2000, 2500, NULL, 'agent', 1),
                   (${id(0xb2)}, 'aa-old', 'Old', 'When.', '# Old', '[]', 1, 0, 'project', ${PROJECT}, ${PROJECT}, 1000, 2000, 2000, 3000, 'person', 0)`,
      );
      run(
        sql`INSERT INTO skill_versions (id, skill_id, action, description, body, files, author_kind, author_id, restored_from, report, created_at)
            VALUES (${id(0xb11)}, ${id(0xb1)}, 'created', 'When to tidy.', '# Tidy v1', '[]', 'person', NULL, NULL, NULL, 1000),
                   (${id(0xb12)}, ${id(0xb1)}, 'patched', 'When to tidy.', '# Tidy', '[]', 'agent', ${AGENT}, NULL, '{"kind":"consolidation","evidence":[],"itemKeys":["SHOP-1"],"diff":null}', 2000),
                   (${id(0xb13)}, ${id(0xb1)}, 'patched', 'When.', '# Tidy?', '[]', 'agent', ${AGENT}, NULL, '{"kind":"unused","runsWithoutLoad":3}', 2000)`,
      );
      run(sql`INSERT INTO agent_mcp_servers (agent_id, server_id, created_at) VALUES (${AGENT}, ${id(0xc1)}, 3000)`);
      run(sql`INSERT INTO agent_skills (agent_id, skill_id, created_at) VALUES (${AGENT}, ${id(0xb2)}, 3000), (${AGENT}, ${id(0xb1)}, 3001)`);
    },
    /** "Delivery": To do → Build (an implementer) → Lint (a module) → Done, and an off-board chat step; filed as v1. */
    delivery(): void {
      run(
        sql`INSERT INTO pipelines (id, project_id, name, position, created_at, updated_at, entry_step_id)
            VALUES (${PIPE}, ${PROJECT}, 'Delivery', 1, 1, 1, ${S_TODO})`,
      );
      const step = (stepId: string, position: number, name: string, type: string, fields: { agent?: string; action?: string; terminal?: boolean; offBoard?: boolean; results?: string } = {}): void => {
        run(
          sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, agent_id, entry_action, instructions_summary, is_terminal, off_board, results, inputs, timeout_ms)
              VALUES (${stepId}, ${PIPE}, ${position}, ${name}, ${type}, ${fields.agent ?? null}, ${fields.action ?? null}, ${`${name}, here.`},
                      ${fields.terminal === true ? 1 : 0}, ${fields.offBoard === true ? 1 : 0}, ${fields.results ?? "[]"}, '{"level":"strict"}', ${type === "module" ? 60_000 : null})`,
        );
      };
      step(S_TODO, 0, "To do", "user", { results: '[{"key":"start","label":"Start","tone":"success"}]' });
      step(S_BUILD, 1, "Build", "agent", { agent: AGENT });
      step(S_LINT, 2, "Lint", "module", { action: MODULE });
      step(S_DONE, 3, "Done", "user", { terminal: true });
      step(S_CHAT, 4, "Chat", "user", { offBoard: true });
      const route = (routeN: number, from: string, key: string, target: string): void => {
        run(
          sql`INSERT INTO step_routes (id, pipeline_id, from_step_id, result_key, label, tone, target, position)
              VALUES (${id(0x5000 + routeN)}, ${PIPE}, ${from}, ${key}, ${key}, 'info', ${target}, ${routeN})`,
        );
      };
      route(1, S_TODO, "start", S_BUILD);
      route(2, S_BUILD, "done", S_LINT);
      route(3, S_LINT, "done", S_DONE);
      ensureCurrentVersion(db, PIPE);
    },
    /** "Intake": one step, no version of its own yet. */
    intake(): void {
      run(sql`INSERT INTO pipelines (id, project_id, name, position, created_at, updated_at, entry_step_id) VALUES (${PIPE2}, ${PROJECT}, 'Intake', 2, 1, 1, ${S2_IN})`);
      run(sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, is_terminal) VALUES (${S2_IN}, ${PIPE2}, 0, 'Inbox', 'user', 1)`);
      run(sql`INSERT INTO pipelines (id, project_id, name, position, created_at, updated_at, archived_at) VALUES (${ARCHIVED_PIPE}, ${PROJECT}, 'Old', 3, 1, 1, 7)`);
    },
    /** The record's suggestions pipeline: Review → Settled. */
    suggestions(): void {
      run(sql`INSERT INTO pipelines (id, project_id, name, position, created_at, updated_at, entry_step_id) VALUES (${SPIPE}, NULL, 'Pipeline changes', 0, 1, 1, ${S_REVIEW})`);
      run(sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, results) VALUES (${S_REVIEW}, ${SPIPE}, 0, 'Review', 'user', '[]')`);
      run(sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, is_terminal) VALUES (${S_SETTLED}, ${SPIPE}, 1, 'Settled', 'user', 1)`);
    },
    /** An item of Delivery standing on `stepId`, on the version Delivery is on now. */
    work(n: number, stepId: string, fields: { archived?: boolean } = {}): void {
      run(
        sql`INSERT INTO items (id, key, type_id, title, project_id, spec, pipeline_id, step_id, pipeline_version_id, archived_at, created_at, updated_at)
            SELECT ${ITEM(n)}, ${`SHOP-${n}`}, ${STORY}, ${`Work ${n}`}, ${PROJECT}, '{}', ${PIPE}, ${stepId}, current_version_id,
                   ${fields.archived === true ? 8 : null}, 20, 20 FROM pipelines WHERE id = ${PIPE}`,
      );
    },
    /** A suggestion for `pipelineId` by `author`, whose output is `body` (none where null). */
    suggestion(n: number, spec: Record<string, unknown> | null, body: string | null, author: string | null = AUTHOR, typeId = SUGGESTION_TYPE): void {
      run(
        sql`INSERT INTO items (id, key, type_id, title, project_id, spec, pipeline_id, step_id, created_by, created_at, updated_at)
            VALUES (${ITEM(n)}, ${`SHOP-${n}`}, ${typeId}, 'Change Delivery', ${PROJECT}, ${spec === null ? null : JSON.stringify(spec)},
                    ${SPIPE}, ${S_REVIEW}, ${author}, 30, 30)`,
      );
      if (body === null) return;
      run(
        sql`INSERT INTO comments (id, item_id, author_type, author_id, body, kind, created_at)
            VALUES (${id(0x2000 + n)}, ${ITEM(n)}, 'human', ${author}, 'An earlier document.', 'output', 31),
                   (${id(0x2100 + n)}, ${ITEM(n)}, 'human', ${author}, ${body}, 'output', 32)`,
      );
    },
    /** Delivery exported as a suggestion would carry it, changed by `change`. */
    document(change: (document: PipelineExport) => void): string {
      const exported = exportPipeline(db, PIPE);
      if (!exported.ok) throw new Error(exported.reason);
      const document = structuredClone(exported.document);
      change(document);
      return JSON.stringify(document);
    },
    diverged(): void {
      run(sql`UPDATE pipelines SET diverged_from_version_id = current_version_id, diverged_at = 40 WHERE id = ${PIPE}`);
    },
    published(versionNumber: number): void {
      run(
        sql`INSERT INTO published_sections (section, subject_id, version_id, version_number, published_at, published_by, published_by_name, document)
            SELECT 'pipelines', ${PIPE}, current_version_id, ${versionNumber}, 50, ${DANA}, 'Dana', '{"agents":[],"skills":[],"modules":[]}' FROM pipelines WHERE id = ${PIPE}`,
      );
      run(
        sql`INSERT INTO published_sections (section, subject_id, published_at, published_by, published_by_name, document)
            VALUES ('connectors', '', 45, NULL, NULL, NULL)`,
      );
    },
  };
}

const spec = (fields: Record<string, unknown> = {}): Record<string, unknown> => ({ pipelineId: PIPE, pipelineName: "Delivery", basedOn: 1, ...fields });
const rename = (stepId: string, name: string) => (document: PipelineExport) => {
  for (const step of document.steps) if (step.id === stepId) step.name = name;
};
const approve = (n: number, now = NOW): Call[] => [
  { door: "refusal", itemId: ITEM(n), resultKey: "approved", now },
  { door: "settle", itemId: ITEM(n), resultKey: "approved", now },
];
const refusals = (channel: IpcChannel, payloads: unknown[]): Call[] => payloads.map((payload) => ({ channel, payload }));

const CASES: Case[] = [
  {
    what: "what is not a suggestion to approve: another item, another result, an item that is not there, a suggestion with nothing to read",
    arrange: (r) => {
      r.people();
      r.catalogue();
      r.delivery();
      r.suggestions();
      r.work(1, S_BUILD);
      r.suggestion(2, spec(), null);
      r.suggestion(3, spec(), "{ not json");
      r.suggestion(4, spec(), JSON.stringify({ eoPipelineExport: 1, pipeline: {} }));
      r.suggestion(5, null, r.document(() => {}));
      r.suggestion(6, { pipelineName: "Delivery" }, r.document(() => {}));
      r.suggestion(7, spec(), r.document(rename(S_BUILD, "Make")), AUTHOR, STORY);
    },
    calls: [
      ...approve(1),
      { door: "refusal", itemId: ITEM(9), resultKey: "approved" },
      { door: "settle", itemId: ITEM(9), resultKey: "approved" },
      ...approve(2),
      { door: "refusal", itemId: ITEM(2), resultKey: "changes" },
      { door: "settle", itemId: ITEM(2), resultKey: "changes" },
      ...approve(3),
      ...approve(4),
      ...approve(5),
      ...approve(6),
      ...approve(7),
    ],
  },
  {
    what: "suggestions that cannot be applied: the pipeline gone, a module this server lacks, an entry rule it cannot judge",
    arrange: (r) => {
      r.people();
      r.catalogue();
      r.delivery();
      r.suggestions();
      r.suggestion(1, spec({ pipelineId: id(0x5f) }), r.document(() => {}));
      r.suggestion(
        2,
        spec(),
        r.document((document) => {
          document.steps.push({ ...structuredClone(document.steps.find((step) => step.id === S_LINT)!), id: S_NEW, name: "Format", entryAction: "format", position: 5 });
          document.steps.push({ ...structuredClone(document.steps.find((step) => step.id === S_LINT)!), id: id(0x6a), name: "Again", entryAction: "format", position: 6 });
        }),
      );
      r.suggestion(
        3,
        spec(),
        r.document((document) => {
          document.steps.push({ ...structuredClone(document.steps.find((step) => step.id === S_LINT)!), id: S_NEW, name: "Format", entryAction: "format", position: 5 });
          document.steps.push({ ...structuredClone(document.steps.find((step) => step.id === S_LINT)!), id: id(0x6a), name: "Scan", entryAction: "scan", position: 6 });
        }),
      );
      r.suggestion(
        4,
        spec(),
        r.document((document) => {
          document.pipeline.entryRules = [
            { kind: "field", field: "size", types: ["developer:story"] },
            { kind: "field", field: "colour", types: ["developer:epic"] },
          ] as PipelineExport["pipeline"]["entryRules"];
        }),
      );
      r.suggestion(
        5,
        spec(),
        r.document((document) => {
          document.pipeline.entryRules = [{ kind: "mystery" }] as unknown as PipelineExport["pipeline"]["entryRules"];
        }),
      );
    },
    calls: [...approve(1), ...approve(2), ...approve(3), ...approve(4), ...approve(5)],
  },
  {
    what: "approving a suggestion: applied over the record's rows, filed as the next version, published, and its author told",
    arrange: (r) => {
      r.people();
      r.devices();
      r.catalogue();
      r.delivery();
      r.intake();
      r.suggestions();
      r.work(1, S_BUILD);
      r.published(1);
      r.suggestion(
        2,
        spec(),
        r.document((document) => {
          rename(S_BUILD, "Make")(document);
          for (const step of document.steps) if (step.id === S_DONE) step.instructionsSummary = "Finished, and said so.";
          document.pipeline.entryRules = [{ kind: "field", field: "size", types: ["developer:story"], moduleVersion: 4 }] as unknown as PipelineExport["pipeline"]["entryRules"];
          for (const route of document.routes) if (route.resultKey === "done" && route.fromStepId === S_LINT) route.label = "Linted";
        }),
      );
    },
    calls: [
      { channel: "pipelines:divergence", payload: { pipelineId: PIPE } },
      { channel: "sections:list" },
      ...approve(2),
      { channel: "sections:list", now: NOW + 1 },
      { channel: "pipelines:divergence", payload: { pipelineId: PIPE } },
      { channel: "sections:publishPreflight", payload: { section: "pipelines" }, now: NOW + 2 },
    ],
  },
  {
    what: "approving a suggestion its own author decides, with no pipeline name and an entry step it does not move",
    arrange: (r) => {
      r.people();
      r.catalogue();
      r.delivery();
      r.suggestions();
      r.suggestion(
        1,
        { pipelineId: PIPE },
        r.document((document) => {
          document.pipeline.entryStepId = null;
          document.steps = document.steps.filter((step) => step.id !== S_LINT);
          document.routes = document.routes.filter((route) => route.fromStepId !== S_LINT && route.target !== S_LINT);
        }),
        LOCAL_PERSON_ID,
      );
    },
    calls: approve(1),
  },
  {
    what: "approving a suggestion that drops a step work is standing on: applied nowhere, and the thread told why",
    arrange: (r) => {
      r.people();
      r.catalogue();
      r.delivery();
      r.suggestions();
      r.work(1, S_LINT);
      r.work(2, S_LINT);
      r.suggestion(
        3,
        spec(),
        r.document((document) => {
          document.steps = document.steps.filter((step) => step.id !== S_LINT);
          document.routes = document.routes.filter((route) => route.fromStepId !== S_LINT && route.target !== S_LINT);
        }),
      );
    },
    calls: approve(3),
  },
  {
    what: "a desktop approving a suggestion: applied, and not published",
    replica: true,
    arrange: (r) => {
      r.people();
      r.catalogue();
      r.delivery();
      r.suggestions();
      r.suggestion(1, spec(), r.document(rename(S_TODO, "Backlog")));
    },
    calls: [
      ...approve(1),
      { channel: "sections:list" },
      { channel: "sections:publishPreflight", payload: { section: "pipelines" } },
      { channel: "sections:publish", payload: { section: "connectors" } },
    ],
  },
  {
    what: "publishing the pipelines section, then rolling Delivery back, and a rollback refused for the work it would strand",
    arrange: (r) => {
      r.people();
      r.devices();
      r.catalogue();
      r.delivery();
      r.intake();
      r.suggestions();
      r.work(1, S_BUILD);
      r.work(2, S_TODO, { archived: true });
      r.suggestion(
        3,
        spec(),
        r.document((document) => {
          rename(S_TODO, "Backlog")(document);
          document.steps.push({ ...structuredClone(document.steps.find((step) => step.id === S_DONE)!), id: S_NEW, name: "Shipped", position: 5 });
        }),
      );
    },
    calls: [
      { channel: "sections:publishPreflight", payload: { section: "pipelines" } },
      { channel: "sections:publish", payload: { section: "pipelines", actingDeviceId: DEVICE } },
      ...approve(3, NOW + 10),
      { channel: "sections:publishPreflight", payload: { section: "pipelines", pipelineId: PIPE, versionNumber: 1 }, now: NOW + 20 },
      { channel: "sections:publish", payload: { section: "pipelines", pipelineId: PIPE, versionNumber: 1 }, now: NOW + 20 },
      { channel: "pipelines:divergence", payload: { pipelineId: PIPE } },
      { channel: "sections:publish", payload: { section: "pipelines", pipelineId: PIPE, versionNumber: 2 }, now: NOW + 30 },
      { sql: `UPDATE items SET step_id = '${S_NEW}' WHERE id = '${ITEM(1)}'` },
      { channel: "sections:publish", payload: { section: "pipelines", pipelineId: PIPE, versionNumber: 1, actingDeviceId: "nobody-9" }, now: NOW + 40 },
      { channel: "sections:list", now: NOW + 50 },
    ],
  },
  {
    what: "the agents and packs sections, published with the installation's agents and its skills (W8 LD-3)",
    arrange: (r) => {
      r.people();
      r.devices();
      r.catalogue();
      r.delivery();
      r.toolSurface();
    },
    calls: [
      { channel: "sections:publishPreflight", payload: { section: "agents" } },
      { channel: "sections:publish", payload: { section: "agents", actingDeviceId: DEVICE }, now: NOW + 3 },
      { channel: "sections:publish", payload: { section: "packs" }, now: NOW + 4 },
      { sql: `UPDATE agents SET enabled = 0, revision = 4 WHERE id = '${AGENT}'` },
      { channel: "sections:publish", payload: { section: "agents", pipelineId: PIPE }, now: NOW + 5 },
      { channel: "sections:publish", payload: { section: "agents" }, now: NOW + 6 },
      { channel: "sections:list", now: NOW + 7 },
    ],
  },
  {
    what: "sections: what each refuses, the connectors published with nothing to carry, policy sent elsewhere",
    arrange: (r) => {
      r.people();
      r.devices();
      r.catalogue();
      r.delivery();
      r.intake();
    },
    calls: [
      { channel: "sections:list" },
      { channel: "sections:publishPreflight", payload: { section: "policy" } },
      { channel: "sections:publishPreflight", payload: { section: "connectors", pipelineId: PIPE } },
      { channel: "sections:publishPreflight", payload: { section: "agents", versionNumber: 2 } },
      { channel: "sections:publishPreflight", payload: { section: "pipelines", versionNumber: 2 } },
      { channel: "sections:publishPreflight", payload: { section: "pipelines", pipelineId: ARCHIVED_PIPE } },
      { channel: "sections:publishPreflight", payload: { section: "pipelines", pipelineId: PIPE, versionNumber: 7 } },
      { channel: "sections:publishPreflight", payload: { section: "pipelines", pipelineId: PIPE2 } },
      { channel: "sections:publishPreflight", payload: { section: "connectors", extra: true } },
      { channel: "sections:publish", payload: { section: "policy" } },
      { channel: "sections:publish", payload: { section: "packs", pipelineId: PIPE } },
      { channel: "sections:publish", payload: { section: "pipelines", pipelineId: id(0x5e) } },
      { channel: "sections:publish", payload: { section: "pipelines", pipelineId: PIPE, versionNumber: 3 } },
      { channel: "sections:publish", payload: { section: "connectors" } },
      { channel: "sections:publish", payload: { section: "connectors", pipelineId: null, versionNumber: null, actingDeviceId: null }, now: NOW + 5 },
      { channel: "sections:publish", payload: { section: "connectors", actingDeviceId: DEVICE }, now: NOW + 6 },
      { channel: "sections:list", now: NOW + 7 },
      ...refusals("sections:list", [{}, { extra: 1 }, null, "x"]),
      ...refusals("sections:publishPreflight", [
        undefined,
        null,
        [],
        {},
        { section: "everything" },
        { section: "pipelines", pipelineId: 7 },
        { section: "pipelines", versionNumber: 1.5 },
        { section: "pipelines", versionNumber: 0 },
        { section: "pipelines", versionNumber: -3 },
        { section: "pipelines", versionNumber: "2" },
        { section: "pipelines", versionNumber: true },
        { section: "pipelines", versionNumber: 1e300 },
        { section: "pipelines", versionNumber: -1e300 },
        { section: 3, pipelineId: false, versionNumber: 0.5 },
      ]),
      ...refusals("sections:publish", [
        undefined,
        { section: "pipelines", actingDeviceId: 7 },
        { section: "pipelines", actingDeviceId: "x".repeat(101) },
        { section: "pipelines", actingDeviceId: "" },
        { section: "nothing", versionNumber: 0, actingDeviceId: 3 },
      ]),
    ],
  },
  {
    what: "pipelines:divergence: a copy of its own, on a pipeline published since, and one nobody published",
    arrange: (r) => {
      r.people();
      r.catalogue();
      r.delivery();
      r.intake();
      r.published(3);
      r.diverged();
    },
    calls: [
      { channel: "pipelines:divergence", payload: { pipelineId: PIPE } },
      { channel: "pipelines:divergence", payload: { pipelineId: PIPE2 } },
      { channel: "pipelines:divergence", payload: { pipelineId: id(0x5d) } },
      { sql: `UPDATE pipelines SET diverged_from_version_id = '${id(0x5c)}' WHERE id = '${PIPE}'` },
      { channel: "pipelines:divergence", payload: { pipelineId: PIPE } },
      { sql: `UPDATE published_sections SET version_number = NULL WHERE section = 'pipelines'` },
      { channel: "pipelines:divergence", payload: { pipelineId: PIPE } },
      ...refusals("pipelines:divergence", [undefined, {}, { pipelineId: 7 }, { pipelineId: null }, "x"]),
    ],
  },
  {
    what: "a desktop's list: the sections the record has published, locked here",
    replica: true,
    arrange: (r) => {
      r.people();
      r.catalogue();
      r.delivery();
      r.published(1);
    },
    calls: [
      { channel: "sections:list" },
      { channel: "sections:publish", payload: { section: "pipelines", pipelineId: PIPE, versionNumber: 1 } },
      { channel: "pipelines:divergence", payload: { pipelineId: PIPE } },
    ],
  },
];

// ---------------------------------------------------------------------------------------------
// Recording.

const unexpected =
  (name: string) =>
  (): never => {
    throw new Error(`The engine was asked ${name}, which nothing here should ask.`);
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
let userData: string;

beforeAll(async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  vi.spyOn(console, "warn").mockImplementation(() => {});
  handle = openMigratedTestDb();
  const platform = fakePlatform();
  userData = platform.userDataPath;
  const { registerAllHandlers } = await import("../ipc/handlers.js");
  registerAllHandlers(handle.db, engine, { platform });
});

afterAll(() => {
  clearHandlerRegistry();
  handle.close();
  removeScratch(userData);
});

const UUIDS = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/g;

/**
 * Every id the backend minted renamed in order of first appearance, whole or inside a JSON
 * column: what the case wrote itself (`01900000-…`) and the local person keep theirs.
 */
function steadied<T>(recorded: T): T {
  const names = new Map<string, string>();
  const name = (minted: string): string => {
    if (minted.startsWith(PREFIX) || minted === LOCAL_PERSON_ID) return minted;
    const named = names.get(minted) ?? `0000ffff-0000-7000-8000-${String(names.size + 1).padStart(12, "0")}`;
    names.set(minted, named);
    return named;
  };
  const rename = (value: unknown): unknown => {
    if (typeof value === "string") return value.replace(UUIDS, name);
    if (Array.isArray(value)) return value.map(rename);
    if (typeof value === "object" && value !== null) return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, rename(item)]));
    return value;
  };
  return rename(recorded) as T;
}

function snapshot(db: Db): Record<string, unknown[]> {
  return Object.fromEntries(TABLES.map((table) => [table, db.all(sql.raw(`SELECT * FROM "${table}" ORDER BY rowid`))]));
}

async function record(db: Db, recordedCase: Case): Promise<unknown> {
  db.run(sql`PRAGMA foreign_keys = OFF`);
  for (const table of [...TABLES].reverse()) db.run(sql.raw(`DELETE FROM "${table}"`));
  vi.useFakeTimers({ toFake: ["Date"], now: NOW - 1_000 });
  try {
    recordedCase.arrange(rows(db));
  } finally {
    vi.useRealTimers();
  }
  db.run(sql`PRAGMA foreign_keys = ON`);
  const tables = snapshot(db);

  const heard: { effects: unknown[]; pushes: unknown[] } = { effects: [], pushes: [] };
  const listening = [
    observeShellEffects(db, new Set(), (effect) => heard.effects.push(effect)),
    bridgePushChannels({ send: (wireChannel, payload) => heard.pushes.push({ channel: wireChannel.replace(/^push:/, ""), payload }) }),
    ...(recordedCase.replica === true ? [markReplica(db, () => true)] : []),
  ];
  const doors = suggestionDoors(db);

  const calls: unknown[] = [];
  try {
    for (const call of recordedCase.calls) {
      if ("sql" in call) {
        db.run(sql.raw(call.sql));
        calls.push(call);
        continue;
      }
      const now = call.now ?? NOW;
      heard.effects = [];
      heard.pushes = [];
      vi.useFakeTimers({ toFake: ["Date"], now });
      let result: unknown;
      try {
        if ("door" in call) {
          result = call.door === "refusal" ? doors.refusal(call.itemId, call.resultKey) : (doors.settle(call.itemId, call.resultKey), null);
        } else {
          result = await dispatchIpc(call.channel, call.payload === undefined ? undefined : structuredClone(call.payload));
        }
      } finally {
        vi.useRealTimers();
      }
      calls.push({
        ...call,
        now,
        result: JSON.parse(JSON.stringify(result ?? null)),
        effects: JSON.parse(JSON.stringify(heard.effects)),
        pushes: JSON.parse(JSON.stringify(heard.pushes)),
      });
    }
  } finally {
    for (const stop of listening) stop();
  }
  return steadied({ what: recordedCase.what, ...(recordedCase.replica === true ? { replica: true } : {}), tables, calls, after: snapshot(db) });
}

it("records what the pipelines, sections and suggestion doors answer, write and push, as the Rust must", async () => {
  const cases: unknown[] = [];
  for (const recordedCase of CASES) cases.push(await record(handle.db, recordedCase));
  holdTo("ported-pipeline-sections.json", { channels: CHANNELS, tables: TABLES, cases });
});
