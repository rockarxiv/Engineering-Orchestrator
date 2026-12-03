// First: the architect, so that the order its modules load in is the recorder's own.
import {
  draftAgentBinder,
  draftStepBrief,
  draftStepResults,
  publishedStepInputs,
  renderDraft,
  settledStepSettings,
  settledTraversalLimit,
  toDomainRoutes,
  toDomainSteps,
  validateDraft,
  withoutDraftSettings,
  type DraftWithLimits,
  type RenderDraftOptions,
  type ValidateDraftOptions,
} from "../roles/architect.js";
import { LOCAL_PERSON_ID, type CustomModule, type PipelineStep, type ProposedModule, type StepResult } from "@eo/core";
import { sql } from "drizzle-orm";
import { afterAll, beforeAll, expect, it, vi } from "vitest";
import type { Db, DbHandle } from "../db/client.js";
import { listModules, listStepsForPipeline } from "../db/repos/index.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import { sideEffectingServersByStep } from "../connectors/sideEffects.js";
import { itemTypesJudged, stepAgentsForPipeline, traversalLimitProblems } from "../ipc/configCommands.js";
import { holdTo, snapshot } from "../testing/portedRecorder.js";
import { beginRecording, endRecording, steadied, type Answer, type Asked } from "../testing/unportedRecorder.js";

/**
 * W7c, roles — the architect's drafts (rust/CORE.md, "W7 is developed in four dark sub-steps"):
 * the rest of `roles/architect.ts` — `validateDraft`, `renderDraft` and the helpers Publish reads
 * a draft through (`withoutDraftSettings`, `settledStepSettings`, `publishedStepInputs`,
 * `draftStepResults`, `draftAgentBinder`, `toDomainSteps`, `draftStepBrief`, `toDomainRoutes`,
 * `settledTraversalLimit`) — with the configuration commands' judgements they share with the
 * publish path (`traversalLimitProblems`, `stepAgentsForPipeline`, `itemTypesJudged`) and
 * `connectors/sideEffects.ts`' `sideEffectingServersByStep`, recorded function by function for
 * rust/eo-core/src/core/roles (`architect.rs`, `pipeline_judgements.rs`). A recording of its own,
 * as `ported.rolesBuild.test.ts` is; replayed by `tests/ported/roles_architect.rs`.
 *
 * Each case starts from the rows a migrated database is born with (the `discussions` pipeline and
 * its off-board steps), adds its own with fixed ids and times, and calls one function after
 * another with the clock stopped. Each call's arguments, what it returned or threw, and every
 * question it asked of what is not ported yet are recorded (`testing/unportedRecorder.ts`), and
 * every row of every table afterwards — none of these functions writes.
 *
 * What is asked rather than ported: the folded registry with a draft's proposed actions laid over
 * it (`withProposedActions`, written down by `testing/proposedActionsRecorder.ts`, against the
 * fold `createEngine` installs); `activeProjectId` where `validateDraft` calls it itself (where
 * the configuration commands read it, it is read from the rows on both sides);
 * `pipelineHasWebhookEntry`; and `getWorkspace`, answered by the cases. The rest is read from the
 * rows.
 *
 * An argument naming an existing step is `{ pipelineId, stepId }`, and both sides read it from
 * `listStepsForPipeline` just before the call; a catalog given as `true` is `listModules(db,
 * true)`, read alike. A Map a function returns is recorded as its entries.
 */

const flags = vi.hoisted(() => ({ recording: false, answers: {} as Record<string, (...args: never[]) => unknown> }));

/** A module wrapped by the recorder, with only `names` of it asked. */
async function partly<T extends object>(module: T, names: readonly string[]): Promise<T> {
  const wrapped = (await import("../testing/unportedRecorder.js")).wrapModule(module) as Record<string, unknown>;
  return { ...module, ...Object.fromEntries(names.map((name) => [name, wrapped[name]])) } as T;
}

vi.mock("../registry.js", async (importOriginal) =>
  (await import("../testing/proposedActionsRecorder.js")).withProposedActionsAsked(
    await importOriginal<typeof import("../registry.js")>(),
    () => flags.recording,
    () => flags.answers["withProposedActions"],
  ),
);
vi.mock("../ipc/repositoryCommands.js", async (importOriginal) => {
  const original = await importOriginal<typeof import("../ipc/repositoryCommands.js")>();
  const { askedOf } = await import("../testing/unportedRecorder.js");
  return {
    ...original,
    // Asked where `validateDraft` calls it itself; read from the rows everywhere else.
    activeProjectId: (db: Db) => {
      const caller = new Error().stack?.split("\n")[2] ?? "";
      if (!flags.recording || !/\bvalidateDraft\b/.test(caller)) return original.activeProjectId(db);
      const own = flags.answers["activeProjectId"] as (() => unknown) | undefined;
      return askedOf("activeProjectId", () => (own ? own() : original.activeProjectId(db)))() as ReturnType<typeof original.activeProjectId>;
    },
  };
});
vi.mock("../db/repos/jobsRepo.js", async (importOriginal) => partly(await importOriginal<object>(), ["pipelineHasWebhookEntry"]));
vi.mock("../db/repos/workspacesRepo.js", async (importOriginal) => partly(await importOriginal<object>(), ["getWorkspace"]));

const NOW = 1_790_000_000_000;
const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;

const P1 = id(0x91);
const P2 = id(0x92);
const PIPE = id(0x51);
const OPS = id(0x52);
const LOOSE = id(0x53);
const SHELVED = id(0x54);
const MISSING = id(0xfff);
const MODULE = (n: number): string => id(0x7000 + n);
const SYSTEM = id(0xe2);
const BUILDER = id(0xe3);
const BUILDER_P2 = id(0xe4);
const REVIEWER = id(0xe5);
const GONE_AGENT = id(0xe6);
const PREVIEW = id(0xe7);
const SENDER = id(0xe8);
const OFF_AGENT = id(0xe9);
const HELPDESK = id(0x8001);
const NOTES = id(0x8002);
const REPO = id(0x8003);
const MAILER = id(0x8004);
const WS = id(0x7500);
const SHARE = id(0x7501);

/** Every table the architect reads. */
const TABLES = [
  "app_settings",
  "people",
  "projects",
  "item_types",
  "agents",
  "mcp_servers",
  "agent_mcp_servers",
  "pipelines",
  "pipeline_steps",
  "step_routes",
  "pipeline_versions",
  "items",
  "modules",
  "module_versions",
  "action_definitions",
];

const CODE = 'export default async function run(ctx) {\n  return { ok: true, result: "green" };\n}\n';
const MANIFEST = {
  name: "Checks",
  description: "Reads a pull request's checks",
  results: ["green", "red"],
  needs: { network: true, bin: ["gh"], env: ["GH_TOKEN"] },
  inputs: { pr: { type: "number", description: "The pull request" } },
};

interface Call {
  fn: string;
  args?: unknown[];
  /** Milliseconds after `NOW` the clock is stopped at for this call. */
  at?: number;
  answers?: Record<string, Answer>;
}

interface Case {
  what: string;
  arrange: (rows: Rows) => void;
  answers?: Record<string, Answer>;
  calls: Call[];
}

interface Recorded {
  fn: string;
  args: unknown[];
  now: number;
  returned?: unknown;
  undefined?: true;
  threw?: string;
  asked: Asked[];
}

type Rows = ReturnType<typeof rows>;

function rows(db: Db) {
  const json = (value: unknown): string | null => (value === null ? null : JSON.stringify(value));
  return {
    base(): void {
      db.run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${LOCAL_PERSON_ID}, 'You', 1, 0)`);
      db.run(sql`INSERT INTO projects (id, name, key_prefix, managed_at, created_at, updated_at, archived_at) VALUES (${P1}, 'Shop', 'SHOP', NULL, 1, 1, NULL)`);
      db.run(sql`INSERT INTO projects (id, name, key_prefix, managed_at, created_at, updated_at, archived_at) VALUES (${P2}, 'Blog', 'BLOG', NULL, 2, 2, NULL)`);
      const shape = { type: "object", properties: { customer: { type: "string" } } };
      for (const [typeId, project, slug, specShape] of [
        [id(0x70), null, "feature", {}],
        [id(0x71), P1, "feature", shape],
        [id(0x72), P1, "bug", {}],
        [id(0x73), P2, "post", {}],
      ] as const) {
        db.run(
          sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at)
              VALUES (${typeId}, ${project}, 'developer', ${slug}, ${slug}, ${`${slug}s`}, 0, ${json(specShape)}, '{}', 1)`,
        );
      }
      this.agent(SYSTEM, "System", "system");
      this.agent(BUILDER, "Builder", "implementer");
      this.agent(BUILDER_P2, " Builder ", "implementer", { projectId: P2 });
      this.agent(REVIEWER, "Reviewer", "reviewer");
      this.agent(GONE_AGENT, "Gone", "implementer", { archivedAt: 5 });
      this.agent(PREVIEW, "Preview", "implementer", { config: { eoPreviewAgent: true } });
      this.agent(SENDER, "Sender", "implementer");
      this.agent(OFF_AGENT, "Resting", "implementer", { enabled: 0 });
      this.server(HELPDESK, "helpdesk", { connector: { label: "Helpdesk", kind: "none", secretNames: [], sideEffects: true } });
      this.server(NOTES, "notes");
      this.server(REPO, "repo", { connector: { label: "Repository", kind: "none", secretNames: [], sideEffects: true } });
      this.server(MAILER, "mailer", { enabled: 0, connector: { label: "Mail", kind: "none", secretNames: [], sideEffects: true } });
      for (const agent of [SENDER, PREVIEW, OFF_AGENT]) {
        for (const server of [HELPDESK, NOTES, REPO, MAILER]) db.run(sql`INSERT INTO agent_mcp_servers (agent_id, server_id, created_at) VALUES (${agent}, ${server}, 1)`);
      }

      this.pipeline(PIPE, "Delivery", P1, { entryStepId: "dl_build", icon: "rocket", entryRules: [{ kind: "field", field: "customer" }] });
      this.step("dl_build", PIPE, 0, "Build", "agent", { agentId: BUILDER, entryAction: "implement", results: [{ key: "done", label: "Done", requiresComment: false }] });
      this.step("dl_review", PIPE, 1, "Review", "user", {
        results: [
          { key: "approve", label: "Ship it", requiresComment: false },
          { key: "reject", label: "Reject", requiresComment: true },
        ],
        brief: [{ show: "output", step: "dl_build" }],
      });
      this.step("dl_wait", PIPE, 2, "Wait", "builtin", { entryAction: "wait_until", inputs: { at: "2026-01-01T09:00Z" }, watch: [5, 24] });
      this.step("dl_check", PIPE, 3, "Check", "module", { entryAction: MODULE(1), inputs: { pr: 7 }, timeoutMs: 60000, workspaceId: WS, workspaceMode: "read" });
      this.step("dl_done", PIPE, 4, "Done", "user", { isTerminal: 1 });
      this.step("dl_park", PIPE, 5, "Parked", "user", { offBoard: 1 });
      this.route("r1", PIPE, "dl_build", "done", "dl_review", 0, 3);
      this.route("r2", PIPE, "dl_review", "approve", "dl_wait", 1, null);
      this.route("r3", PIPE, "dl_review", "reject", "dl_build", 2, null);
      this.route("r4", PIPE, "dl_wait", "reached", "dl_check", 3, null);
      this.route("r5", PIPE, "dl_wait", "failed", "user_attention", 4, null);
      this.route("r6", PIPE, "dl_check", "green", "dl_done", 5, null);
      this.route("r7", PIPE, "dl_check", "red", "terminal", 6, 2);

      this.pipeline(OPS, "Ops", P1, { entryStepId: "ops_run" });
      this.step("ops_run", OPS, 0, "Run", "agent", { agentId: BUILDER, entryAction: "implement" });
      this.step("ops_qa", OPS, 1, "QA", "agent", { agentId: BUILDER, entryAction: "qa" });
      this.step("ops_end", OPS, 2, "End", "user", { isTerminal: 1 });
      this.route("o1", OPS, "ops_run", "done", "dl_review", 0, null);
      this.route("o2", OPS, "ops_qa", "pass", "ops_end", 1, null);

      this.pipeline(LOOSE, "Loose", null, { entryStepId: "lo_a" });
      this.step("lo_a", LOOSE, 0, "A", "agent", { agentId: BUILDER, entryAction: "implement" });
      this.step("lo_end", LOOSE, 1, "End", "user", { isTerminal: 1 });
      this.route("l1", LOOSE, "lo_a", "done", "lo_end", 0, null);

      this.pipeline(SHELVED, "Shelved", P1, { archivedAt: 9 });
      this.step("sh_a", SHELVED, 0, "A", "user");
      this.route("s1", SHELVED, "sh_a", "go", "dl_build", 0, null);

      this.item(1, "dl_review");
      this.item(2, "dl_review");
      this.item(3, "dl_review", { archivedAt: 7 });
      this.item(4, "dl_done");
      this.item(5, "dl_review", { archivedAt: 8 });

      this.module(1, { approvedAt: 100 });
      this.module(2, { approvedAt: null });
      this.module(3, { archivedAt: 9 });
      this.module(4, { slug: "fresh", approvedAt: null });

      this.definition(id(0x9001), "implementer", "qa", "Checks the work.", [
        { key: "pass", label: "Pass", meaning: "It works." },
        { key: "fail", label: "Fail", meaning: "It does not." },
      ]);
    },
    agent(agentId: string, name: string, role: string, fields: { projectId?: string; archivedAt?: number; config?: unknown; enabled?: number } = {}): void {
      db.run(
        sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, updated_at, archived_at, project_id)
            VALUES (${agentId}, ${name}, ${role}, 'test', 'm', 'x', ${json(fields.config ?? {})}, ${fields.enabled ?? 1}, 0, ${fields.archivedAt ?? null}, ${fields.projectId ?? null})`,
      );
    },
    server(serverId: string, name: string, fields: { enabled?: number; connector?: unknown } = {}): void {
      db.run(
        sql`INSERT INTO mcp_servers (id, name, description, transport, command, args, url, headers, auth_kind, bearer_token_env_name, env_names, enabled, created_at, updated_at, archived_at, connector)
            VALUES (${serverId}, ${name}, '', 'http', NULL, '[]', 'https://mcp.example/x', '{}', 'none', NULL, '[]', ${fields.enabled ?? 1}, 1, 1, NULL, ${json(fields.connector ?? null)})`,
      );
    },
    pipeline(
      pipelineId: string,
      name: string,
      projectId: string | null,
      fields: { entryStepId?: string; icon?: string; entryRules?: unknown; archivedAt?: number; webhookUnattended?: number } = {},
    ): void {
      db.run(
        sql`INSERT INTO pipelines (id, project_id, name, icon, entry_step_id, entry_rules, created_at, updated_at, archived_at, webhook_unattended)
            VALUES (${pipelineId}, ${projectId}, ${name}, ${fields.icon ?? null}, ${fields.entryStepId ?? null}, ${json(fields.entryRules ?? [])}, 1, 1,
                    ${fields.archivedAt ?? null}, ${fields.webhookUnattended ?? 0})`,
      );
    },
    step(
      stepId: string,
      pipelineId: string,
      position: number,
      name: string,
      type: string,
      fields: {
        agentId?: string;
        entryAction?: string;
        isTerminal?: number;
        offBoard?: number;
        results?: unknown;
        inputs?: unknown;
        timeoutMs?: number;
        watch?: [number, number];
        workspaceId?: string;
        workspaceMode?: string;
        brief?: unknown;
      } = {},
    ): void {
      db.run(
        sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, agent_id, entry_action, is_terminal, off_board, results, inputs, timeout_ms,
                                        watch_every_minutes, watch_give_up_hours, workspace_id, workspace_mode, brief)
            VALUES (${stepId}, ${pipelineId}, ${position}, ${name}, ${type}, ${fields.agentId ?? null}, ${fields.entryAction ?? null}, ${fields.isTerminal ?? 0},
                    ${fields.offBoard ?? 0}, ${json(fields.results ?? [])}, ${json(fields.inputs ?? {})}, ${fields.timeoutMs ?? null},
                    ${fields.watch?.[0] ?? null}, ${fields.watch?.[1] ?? null}, ${fields.workspaceId ?? null}, ${fields.workspaceMode ?? "isolated"}, ${json(fields.brief ?? null)})`,
      );
    },
    route(routeId: string, pipelineId: string, from: string, resultKey: string, target: string, position: number, traversalLimit: number | null): void {
      db.run(
        sql`INSERT INTO step_routes (id, pipeline_id, from_step_id, result_key, label, tone, target, position, traversal_limit)
            VALUES (${routeId}, ${pipelineId}, ${from}, ${resultKey}, ${resultKey}, 'info', ${target}, ${position}, ${traversalLimit})`,
      );
    },
    item(n: number, stepId: string, fields: { archivedAt?: number } = {}): void {
      db.run(
        sql`INSERT INTO items (id, key, type_id, title, body, project_id, spec, pipeline_id, step_id, archived_at, created_at, updated_at)
            VALUES (${id(0x3000 + n)}, ${`SHOP-${n}`}, ${id(0x71)}, 'Work', NULL, ${P1}, NULL, ${PIPE}, ${stepId}, ${fields.archivedAt ?? null}, 1, 1)`,
      );
    },
    module(n: number, fields: { approvedAt?: number | null; archivedAt?: number | null; slug?: string } = {}): void {
      db.run(
        sql`INSERT INTO modules (id, slug, name, description, code, manifest, original_script, source, approved_at, created_at, updated_at, archived_at)
            VALUES (${MODULE(n)}, ${fields.slug ?? `mod-${n}`}, ${`Module ${n}`}, 'Reads checks', ${CODE}, ${json(MANIFEST)}, NULL, 'user',
                    ${fields.approvedAt === undefined ? 10 : fields.approvedAt}, 1, 1, ${fields.archivedAt ?? null})`,
      );
    },
    definition(definitionId: string, role: string, action: string, description: string, results: unknown, fields: unknown = {}): void {
      db.run(
        sql`INSERT INTO action_definitions (id, role, action, description, results, fields, created_at, updated_at)
            VALUES (${definitionId}, ${role}, ${action}, ${description}, ${json(results)}, ${json(fields)}, 1, 1)`,
      );
    },
    setting(key: string, value: unknown): void {
      db.run(sql`INSERT INTO app_settings (key, value, updated_at) VALUES (${key}, ${json(value)}, 1)`);
    },
  };
}

// ── Drafts ──────────────────────────────────────────────────────────

/** A draft step as an architect turn writes one. */
const step = (stepId: string, position: number, name: string, type: string, fields: Record<string, unknown> = {}) => ({
  id: stepId,
  position,
  name,
  type,
  agent: type === "agent" ? "Builder" : null,
  entryAction: type === "agent" ? "implement" : null,
  instructionsSummary: null,
  isTerminal: false,
  planMode: false,
  ...fields,
});
const route = (from: string, resultKey: string, target: string, fields: Record<string, unknown> = {}) => ({
  fromStepId: from,
  resultKey,
  label: resultKey,
  tone: "info",
  target,
  position: 0,
  ...fields,
});

/** Delivery as it stands, step for step and route for route. */
const BOARD_STEPS = () => [
  step("dl_build", 0, "Build", "agent"),
  step("dl_review", 1, "Review", "user"),
  step("dl_wait", 2, "Wait", "builtin", { entryAction: "wait_until" }),
  step("dl_check", 3, "Check", "module", { entryAction: MODULE(1) }),
  step("dl_done", 4, "Done", "user", { isTerminal: true }),
];
const BOARD_ROUTES = () => [
  route("dl_build", "done", "dl_review"),
  route("dl_review", "approve", "dl_wait"),
  route("dl_review", "reject", "dl_build"),
  route("dl_wait", "reached", "dl_check"),
  route("dl_wait", "failed", "user_attention"),
  route("dl_check", "green", "dl_done"),
  route("dl_check", "red", "terminal"),
];
const BOARD = (fields: Record<string, unknown> = {}) => ({
  rationale: "The board as it stands.",
  entryStepId: "dl_build",
  removes: [],
  steps: BOARD_STEPS(),
  routes: BOARD_ROUTES(),
  ...fields,
});
/** The board with one step's draft replaced. */
const BOARD_WITH = (stepId: string, fields: Record<string, unknown>, more: Record<string, unknown> = {}) =>
  BOARD({ steps: BOARD_STEPS().map((each) => (each.id === stepId ? { ...each, ...fields } : each)), ...more });

const output = (draft: unknown, fields: Record<string, unknown> = {}) => ({ message: "Here.", questions: [], draft, agents: [], runtimes: [], modules: [], actions: [], ...fields });
const proposed = (slug: string, fields: Record<string, unknown> = {}) => ({
  name: `Proposed ${slug}`,
  slug,
  description: "Checks a thing",
  code: CODE,
  manifest: { ...MANIFEST, sideEffects: false },
  why: "No builtin does it.",
  tests: [{ description: "green when the checks pass", source: "export default async (h) => h.expect(1)" }],
  ...fields,
});
const QA_ACTION = { role: "implementer", action: "qa", description: "Checks the work.", results: [{ key: "pass", label: "Pass", meaning: "It works." }, { key: "fail", label: "Fail", meaning: "It does not." }], fields: {} };
const NOTES_FIELDS = { type: "object", properties: { notes: { type: "string", description: "Notes" }, score: { type: "number" } }, required: ["notes"] };

/** What the unported functions answer where a case does not. */
const ANSWERS: Record<string, Answer> = {
  pipelineHasWebhookEntry: () => false,
  getWorkspace: (workspaceId: string) =>
    workspaceId === WS
      ? { id: WS, projectId: P1, kind: "git-worktree", config: { name: "Shop repo", repoPath: "/r" }, position: 0, createdAt: 1, updatedAt: 1 }
      : workspaceId === SHARE
        ? { id: SHARE, projectId: P1, kind: "folder", config: { path: "/srv/share" }, position: 1, createdAt: 1, updatedAt: 1 }
        : undefined,
};

const at = (pipelineId: string, stepId: string) => ({ pipelineId, stepId });

const CASES: Case[] = [
  {
    what: "a draft step's settings: taken off, settled against the step as it stands, and the step's own where the draft says nothing",
    arrange: (r) => r.base(),
    calls: [
      { fn: "withoutDraftSettings", args: [step("x", 0, "X", "module", { timeoutMs: 5, inputs: { a: 1 }, watch: "off", workspaceId: "item", workspaceMode: "read", brief: [] })] },
      { fn: "withoutDraftSettings", args: [step("x", 0, "X", "user")] },
      { fn: "settledStepSettings", args: [step("dl_check", 3, "Check", "module"), at(PIPE, "dl_check")] },
      { fn: "settledStepSettings", args: [step("dl_check", 3, "Check", "module", { timeoutMs: "default", watch: "off", workspaceId: "item" }), at(PIPE, "dl_check")] },
      { fn: "settledStepSettings", args: [step("dl_check", 3, "Check", "module", { timeoutMs: 90000, inputs: { pr: 9 }, watch: { everyMinutes: 10 }, workspaceId: "none", workspaceMode: "isolated" }), at(PIPE, "dl_check")] },
      { fn: "settledStepSettings", args: [step("dl_wait", 2, "Wait", "builtin"), at(PIPE, "dl_wait")] },
      { fn: "settledStepSettings", args: [step("dl_wait", 2, "Wait", "user"), at(PIPE, "dl_wait")] },
      { fn: "settledStepSettings", args: [step("dl_wait", 2, "Wait", "agent", { watch: { everyMinutes: 3, giveUpAfterHours: 1, neverGivesUp: true } }), at(PIPE, "dl_wait")] },
      { fn: "settledStepSettings", args: [step("new", 9, "New", "module"), null] },
      { fn: "settledStepSettings", args: [step("new", 9, "New", "agent", { timeoutMs: 120000 }), null] },
      { fn: "draftStepBrief", args: [step("dl_review", 1, "Review", "user"), at(PIPE, "dl_review")] },
      { fn: "draftStepBrief", args: [step("dl_review", 1, "Review", "user", { brief: [] }), at(PIPE, "dl_review")] },
      { fn: "draftStepBrief", args: [step("dl_review", 1, "Review", "user", { brief: [{ show: "field", field: "customer" }] }), at(PIPE, "dl_review")] },
      { fn: "draftStepBrief", args: [step("new", 1, "New", "user"), null] },
      { fn: "settledTraversalLimit", args: [route("a", "b", "c")] },
      { fn: "settledTraversalLimit", args: [route("a", "b", "c"), 4] },
      { fn: "settledTraversalLimit", args: [route("a", "b", "c", { traversalLimit: "none" }), 4] },
      { fn: "settledTraversalLimit", args: [route("a", "b", "c", { traversalLimit: 6 }), null] },
      { fn: "settledTraversalLimit", args: [route("a", "b", "c"), null] },
    ],
  },
  {
    what: "the inputs a step is published with: the module's or builtin's declaration, found by id, by a proposed slug saved or not, and none on a step that runs neither",
    arrange: (r) => r.base(),
    calls: [
      { fn: "publishedStepInputs", args: [{ type: "module", entryAction: MODULE(1) }, { pr: 1, extra: 2 }, true, []] },
      { fn: "publishedStepInputs", args: [{ type: "module", entryAction: "fresh" }, { pr: 1, extra: 2 }, true, [proposed("fresh", { manifest: { ...MANIFEST, inputs: { extra: { type: "number" } } } })]] },
      { fn: "publishedStepInputs", args: [{ type: "module", entryAction: "brand-new" }, { pr: 1, extra: 2 }, true, [proposed("brand-new", { manifest: { ...MANIFEST, inputs: { extra: { type: "number" } } } })]] },
      { fn: "publishedStepInputs", args: [{ type: "module", entryAction: MISSING }, { pr: 1 }, true, []] },
      { fn: "publishedStepInputs", args: [{ type: "module", entryAction: null }, { pr: 1 }, true, []] },
      { fn: "publishedStepInputs", args: [{ type: "builtin", entryAction: "wait_until" }, { at: "2026-01-01T09:00Z", field: "due", other: 1 }, true, []] },
      { fn: "publishedStepInputs", args: [{ type: "builtin", entryAction: "watch_pull_request" }, { reportReady: true, x: 1 }, [], []] },
      { fn: "publishedStepInputs", args: [{ type: "builtin", entryAction: "create_worktree" }, { x: 1 }, [], []] },
      { fn: "publishedStepInputs", args: [{ type: "builtin", entryAction: "post_comment" }, { x: 1 }, [], []] },
      { fn: "publishedStepInputs", args: [{ type: "agent", entryAction: "implement" }, { x: 1 }, [], []] },
      { fn: "publishedStepInputs", args: [{ type: "module" }, { pr: 1 }, true, []] },
    ],
  },
  {
    what: "what a person may decide on a drafted human step, and the agent each agent step names by its name",
    arrange: (r) => {
      r.base();
      r.setting("ui.activeProjectId", P2);
    },
    calls: [
      {
        fn: "draftStepResults",
        args: [
          { id: "dl_review", type: "user" },
          [route("dl_review", "approve", "dl_wait", { requiresComment: true }), route("dl_review", "hold", "dl_build"), route("dl_build", "done", "dl_review")],
          [
            { key: "approve", label: "Ship it", requiresComment: false },
            { key: "reject", label: "Reject", requiresComment: true },
          ],
        ],
      },
      { fn: "draftStepResults", args: [{ id: "dl_build", type: "agent" }, [route("dl_build", "done", "dl_review", { requiresComment: true })], []] },
      { fn: "draftStepResults", args: [{ id: "new", type: "user" }, [route("new", "ok", "dl_done", { requiresComment: false }), route("new", "no", "dl_build")], []] },
      {
        fn: "draftAgentBinder",
        args: [
          PIPE,
          [
            { type: "agent", agent: "Builder" },
            { type: "agent", agent: "  Builder" },
            { type: "agent", agent: "Gone" },
            { type: "agent", agent: "Nobody" },
            { type: "agent", agent: null },
            { type: "user", agent: "Builder" },
          ],
        ],
      },
      { fn: "draftAgentBinder", args: [MISSING, [{ type: "agent", agent: "Builder" }]] },
      { fn: "draftAgentBinder", args: [LOOSE, [{ type: "agent", agent: "Builder" }]] },
      { fn: "draftAgentBinder", args: [PIPE, [{ type: "agent" }]] },
      { fn: "stepAgentsForPipeline", args: [PIPE] },
      { fn: "stepAgentsForPipeline", args: [MISSING] },
      { fn: "itemTypesJudged", args: [PIPE] },
      { fn: "itemTypesJudged", args: [LOOSE] },
      { fn: "itemTypesJudged", args: [MISSING] },
    ],
  },
  {
    what: "a draft as the engine sees it: its steps with the settings Publish would save, its routes, traversal limits judged, and the servers a step's agent sends through",
    arrange: (r) => r.base(),
    calls: [
      { fn: "toDomainSteps", args: [PIPE, BOARD_WITH("dl_check", { timeoutMs: 120000, workspaceId: "item" }), PIPE, true] },
      { fn: "toDomainSteps", args: [PIPE, BOARD(), null, false] },
      { fn: "toDomainSteps", args: ["", { steps: [step("n1", 0, "N", "agent", { agent: "Sender" })], routes: [] }, null, true] },
      { fn: "toDomainRoutes", args: [PIPE, BOARD({ routes: [route("dl_build", "done", "dl_review", { requiresComment: true, traversalLimit: 3 })] })] },
      {
        fn: "traversalLimitProblems",
        args: [[route("a", "x", "b", { traversalLimit: 0 }), route("a", "y", "b", { traversalLimit: 2.5 }), route("a", "z", "b", { traversalLimit: "none" }), route("a", "w", "b", { traversalLimit: 3 }), route("a", "v", "b")]],
      },
      {
        fn: "sideEffectingServersByStep",
        args: [
          [
            { id: "s1", type: "agent", agentId: SENDER },
            { id: "s2", type: "agent", agentId: PREVIEW },
            { id: "s3", type: "agent", agentId: OFF_AGENT },
            { id: "s4", type: "agent", agentId: BUILDER },
            { id: "s5", type: "user", agentId: SENDER },
            { id: "s6", type: "agent", agentId: null },
            { id: "s7", type: "agent", agentId: MISSING },
          ],
        ],
      },
    ],
  },
  {
    what: "a draft judged as Publish judges it: the board as it stands, one with errors, refused definitions, modules waiting, a hand-off kept and a webhook reaching a step that sends",
    arrange: (r) => r.base(),
    answers: ANSWERS,
    calls: [
      { fn: "validateDraft", args: [PIPE, BOARD(), [], {}] },
      { fn: "validateDraft", args: [PIPE, BOARD({ routes: BOARD_ROUTES().slice(1), entryStepId: "nowhere" }), [], {}] },
      {
        fn: "validateDraft",
        args: [PIPE, BOARD({ routes: [...BOARD_ROUTES(), route("dl_check", "late", "dl_done", { traversalLimit: 0 })] }), [], { actions: [{ ...QA_ACTION, action: "implement" }] }],
      },
      {
        fn: "validateDraft",
        args: [
          PIPE,
          BOARD({
            steps: [...BOARD_STEPS().slice(0, 3), step("dl_check", 3, "Check", "module", { entryAction: MODULE(2) }), step("dl_lint", 5, "Lint", "module", { entryAction: "brand-new" }), BOARD_STEPS()[4]],
            routes: [...BOARD_ROUTES(), route("dl_lint", "green", "dl_done"), route("dl_lint", "red", "dl_done")],
          }),
          [proposed("brand-new")],
          {},
        ],
      },
      {
        fn: "validateDraft",
        args: [
          PIPE,
          BOARD({
            steps: [...BOARD_STEPS().slice(0, 3), step("dl_check", 3, "Check", "module", { entryAction: MODULE(2) }), step("dl_lint", 5, "Lint", "module", { entryAction: "brand-new" }), BOARD_STEPS()[4]],
            routes: [...BOARD_ROUTES(), route("dl_lint", "green", "dl_done"), route("dl_lint", "red", "dl_done")],
          }),
          [proposed("brand-new")],
          { unapprovedModulesAsPresent: true },
        ],
      },
      { fn: "validateDraft", args: [PIPE, BOARD({ steps: BOARD_STEPS().filter((each) => each.id !== "dl_review"), routes: [route("dl_build", "done", "dl_wait"), ...BOARD_ROUTES().slice(3)], removes: ["dl_review"] }), [], {}] },
      { fn: "validateDraft", args: [PIPE, BOARD_WITH("dl_build", { agent: "Sender" }), [], {}], answers: { pipelineHasWebhookEntry: () => true } },
      { fn: "validateDraft", args: [PIPE, BOARD({ entryRules: [{ kind: "field", field: "nowhere" }, { kind: "jira_key" }] }), [], {}] },
      {
        fn: "validateDraft",
        args: [PIPE, BOARD({ steps: [...BOARD_STEPS().slice(0, 4), step("dl_qa", 5, "QA", "agent", { entryAction: "qa" }), BOARD_STEPS()[4]], routes: [...BOARD_ROUTES().slice(0, 5), route("dl_check", "green", "dl_qa"), route("dl_check", "red", "terminal"), route("dl_qa", "pass", "dl_done")] }), [], { actions: [QA_ACTION] }],
      },
      { fn: "validateDraft", args: [LOOSE, { rationale: "Loose.", entryStepId: "lo_a", removes: [], steps: [step("lo_a", 0, "A", "agent"), step("lo_b", 1, "B", "agent", { agent: " Builder " }), step("lo_end", 2, "End", "user", { isTerminal: true })], routes: [route("lo_a", "done", "lo_b"), route("lo_b", "done", "dl_review")] }, [], {}] },
      { fn: "validateDraft", args: ["", { rationale: "New.", entryStepId: "n_a", removes: [], steps: [step("n_a", 0, "A", "agent"), step("n_end", 1, "End", "user", { isTerminal: true })], routes: [route("n_a", "done", "n_end")] }, [], {}] },
      { fn: "validateDraft", args: [PIPE, BOARD(), [], {}], answers: { withProposedActions: () => ({ ok: false, problems: ['reviewer\'s "audit": It names no result.'] }) } },
    ],
  },
  {
    what: "the card a draft is offered with: nothing proposed, a pipeline gone, untested modules, a refused definition, a graph Publish would refuse, and one identical to the board",
    arrange: (r) => r.base(),
    answers: ANSWERS,
    calls: [
      { fn: "renderDraft", args: [PIPE, { ...output(undefined), draft: undefined }, {}] },
      { fn: "renderDraft", args: [MISSING, output(BOARD()), {}] },
      { fn: "renderDraft", args: [PIPE, output(BOARD(), { modules: [proposed("a", { tests: [] })] }), {}] },
      { fn: "renderDraft", args: [PIPE, output(BOARD(), { modules: [proposed("a", { tests: [] }), proposed("b", { tests: [] }), proposed("c")] }), {}] },
      { fn: "renderDraft", args: [PIPE, output(BOARD(), { actions: [{ ...QA_ACTION, action: "implement" }, { ...QA_ACTION, action: "review", role: "reviewer" }] }), {}] },
      { fn: "renderDraft", args: [PIPE, output(BOARD({ routes: BOARD_ROUTES().slice(1) })), {}] },
      { fn: "renderDraft", args: [PIPE, output(BOARD()), {}] },
      { fn: "renderDraft", args: [MISSING, output(BOARD({ routes: [] })), { newPipelineName: "Fresh" }] },
    ],
  },
  {
    what: "a card's removals: a step dropped without being declared, holding work or nothing, and one declared and kept at once",
    arrange: (r) => r.base(),
    answers: ANSWERS,
    calls: [
      { fn: "renderDraft", args: [PIPE, output(BOARD({ steps: BOARD_STEPS().filter((each) => each.id !== "dl_wait"), routes: [...BOARD_ROUTES().slice(0, 1), route("dl_review", "approve", "dl_check"), BOARD_ROUTES()[2], ...BOARD_ROUTES().slice(5)] })), {}] },
      { fn: "renderDraft", args: [PIPE, output(BOARD({ removes: ["dl_check", "ghost"] })), {}] },
      {
        fn: "renderDraft",
        args: [
          PIPE,
          output(BOARD({ steps: BOARD_STEPS().filter((each) => each.id !== "dl_wait" && each.id !== "dl_check"), routes: [...BOARD_ROUTES().slice(0, 1), route("dl_review", "approve", "dl_done"), BOARD_ROUTES()[2]], removes: ["dl_build"] })),
          {},
        ],
      },
      {
        fn: "renderDraft",
        args: [PIPE, output(BOARD({ steps: BOARD_STEPS().filter((each) => each.id !== "dl_wait"), routes: [...BOARD_ROUTES().slice(0, 1), route("dl_review", "approve", "dl_check"), BOARD_ROUTES()[2], ...BOARD_ROUTES().slice(5)], removes: ["dl_wait"] })), {}],
      },
    ],
  },
  {
    what: "a card's added and changed steps: what a new step sets for itself, and each setting an existing step changes, old → new",
    arrange: (r) => r.base(),
    answers: ANSWERS,
    calls: [
      {
        fn: "renderDraft",
        args: [
          PIPE,
          output(
            BOARD({
              steps: [
                ...BOARD_STEPS().slice(0, 4),
                step("dl_scan", 5, "Scan", "module", { entryAction: MODULE(1), timeoutMs: 150000, inputs: { pr: 3 }, workspaceId: SHARE, workspaceMode: "read" }),
                step("dl_poll", 6, "Poll", "builtin", { entryAction: "wait_until", inputs: { at: "2027-01-01T00:00Z", other: [1, "two"] }, watch: { everyMinutes: 15, giveUpAfterHours: 48 }, workspaceId: "none", workspaceMode: "isolated" }),
                step("dl_ask", 7, "Ask", "user", { workspaceId: MISSING, brief: [{ show: "comment", kind: "approval" }, { show: "output", step: "dl_build" }] }),
                BOARD_STEPS()[4],
              ],
              routes: [
                ...BOARD_ROUTES().slice(0, 5),
                route("dl_check", "green", "dl_scan"),
                route("dl_check", "red", "terminal"),
                route("dl_scan", "green", "dl_poll", { traversalLimit: 1 }),
                route("dl_scan", "red", "dl_ask", { traversalLimit: 5 }),
                route("dl_poll", "reached", "dl_done"),
                route("dl_poll", "failed", "dl_ask"),
                route("dl_ask", "fine", "dl_done", { requiresComment: true }),
                route("dl_ask", "stop", "terminal"),
              ],
            }),
          ),
          {},
        ],
      },
      {
        fn: "renderDraft",
        args: [
          PIPE,
          output(
            BOARD({
              steps: [
                step("dl_build", 0, "Build it", "agent", { agent: "Reviewer", entryAction: "review", planMode: true, instructionsSummary: "Be careful." }),
                step("dl_review", 1, "Review", "user", { brief: [{ show: "field", field: "customer" }] }),
                step("dl_wait", 2, "Wait", "builtin", { entryAction: "wait_until", inputs: { field: "due" }, watch: { everyMinutes: 30, giveUpAfterHours: 12 } }),
                step("dl_check", 3, "Check", "module", { entryAction: MODULE(1), timeoutMs: 120000, inputs: { pr: 9, extra: 1 }, workspaceId: "none", workspaceMode: "isolated" }),
                BOARD_STEPS()[4],
              ],
              routes: [
                route("dl_build", "approved", "dl_review"),
                route("dl_build", "changes_requested", "dl_build"),
                route("dl_build", "needs_user_input", "user_attention"),
                route("dl_review", "approve", "dl_wait", { requiresComment: true }),
                route("dl_review", "reject", "dl_build", { requiresComment: false }),
                route("dl_review", "hold", "dl_build", { requiresComment: true }),
                route("dl_wait", "reached", "dl_check"),
                route("dl_wait", "failed", "user_attention"),
                route("dl_check", "green", "dl_done", { traversalLimit: 4 }),
                route("dl_check", "red", "dl_done", { traversalLimit: "none" }),
              ],
            }),
          ),
          {},
        ],
      },
      { fn: "renderDraft", args: [PIPE, output(BOARD_WITH("dl_check", { workspaceId: SHARE })), {}] },
      { fn: "renderDraft", args: [PIPE, output(BOARD_WITH("dl_review", { brief: [] })), {}] },
    ],
  },
  {
    what: "a card's pipeline-wide changes: where work enters, a rename, entry rules, the icon, a restore, new agents, runtimes and modules, actions new, the same and changed, and what is worth knowing",
    arrange: (r) => r.base(),
    answers: ANSWERS,
    calls: [
      { fn: "renderDraft", args: [PIPE, output(BOARD({ entryStepId: "dl_review", routes: [...BOARD_ROUTES(), route("dl_build", "needs_user_input", "dl_review")] })), {}] },
      { fn: "renderDraft", args: [PIPE, output(BOARD({ name: "Delivery v2" })), {}] },
      { fn: "renderDraft", args: [PIPE, output(BOARD({ name: "Delivery" })), {}] },
      { fn: "renderDraft", args: [PIPE, output(BOARD({ entryRules: [] })), {}] },
      { fn: "renderDraft", args: [PIPE, output(BOARD({ entryRules: [{ kind: "field", field: "customer" }, { kind: "module", module: MODULE(1) }] })), {}] },
      {
        fn: "renderDraft",
        args: [PIPE, output(BOARD({ entryRules: [{ kind: "field", field: "customer", types: ["developer:feature"] }, { kind: "jira_key" }, { kind: "description", message: "A summary, please" }] })), {}],
      },
      { fn: "renderDraft", args: [PIPE, output(BOARD({ entryRules: [{ kind: "field", field: "customer" }] })), {}] },
      { fn: "renderDraft", args: [PIPE, output(BOARD({ icon: "ship" })), {}] },
      { fn: "renderDraft", args: [PIPE, output(BOARD({ icon: "rocket" })), {}] },
      { fn: "renderDraft", args: [PIPE, output(BOARD({ restoredFrom: 3 })), {}] },
      {
        fn: "renderDraft",
        args: [
          PIPE,
          output(BOARD({ restoredFrom: 2 }), {
            agents: [
              { name: "Tester", role: "implementer", provider: "test", instructions: "# Tester\n\n<!-- note -->\nWrites the tests first.\nThen the code." },
              { name: "Quiet", role: "reviewer", provider: "test", instructions: "# Only a heading" },
            ],
            runtimes: [{ id: "flyctl", why: "Deploys to Fly." }],
            modules: [proposed("deploy", { manifest: { ...MANIFEST, needs: { network: false, bin: [], env: [] } } }), proposed("check")],
          }),
          {},
        ],
      },
      {
        fn: "renderDraft",
        args: [
          PIPE,
          output(BOARD({ icon: "ship" }), {
            actions: [
              QA_ACTION,
              { ...QA_ACTION, role: "reviewer", action: "audit", description: "", results: [{ key: "pass", label: "Pass" }, { key: "skip", label: "Skip" }], fields: NOTES_FIELDS },
            ],
          }),
          {},
        ],
      },
      { fn: "renderDraft", args: [PIPE, output(BOARD(), { actions: [{ ...QA_ACTION, results: [{ key: "pass", label: "Passed", meaning: "It works." }, { key: "fail", label: "Fail", meaning: "It does not." }] }] }), {}] },
      { fn: "renderDraft", args: [PIPE, output(BOARD(), { actions: [QA_ACTION] }), {}] },
      { fn: "renderDraft", args: [PIPE, output(BOARD(), { actions: [{ ...QA_ACTION, results: [{ key: "pass", label: "Pass", meaning: "It works." }, { key: "skip", label: "Skip", meaning: "Not this time." }], fields: NOTES_FIELDS }] }), {}] },
      { fn: "renderDraft", args: [PIPE, output(BOARD(), { actions: [{ ...QA_ACTION, description: "Checks the work twice." }] }), {}] },
      { fn: "renderDraft", args: [PIPE, output(BOARD({ steps: [...BOARD_STEPS(), step("dl_lost", 9, "Lost", "user")] })), {}] },
    ],
  },
  {
    what: "a card for a pipeline the draft creates, and for one with no project of its own",
    arrange: (r) => r.base(),
    answers: ANSWERS,
    calls: [
      { fn: "renderDraft", args: ["", output({ rationale: "A release pipeline.", entryStepId: "rel_a", removes: [], icon: "box", entryRules: [{ kind: "field", field: "customer" }], steps: [step("rel_a", 0, "Build", "agent"), step("rel_end", 1, "Done", "user", { isTerminal: true })], routes: [route("rel_a", "done", "rel_end")] }), { newPipelineName: "Release", unapprovedModulesAsPresent: true }] },
      { fn: "renderDraft", args: ["", output({ rationale: "Empty rules.", entryStepId: "rel_a", removes: [], entryRules: [], steps: [step("rel_a", 0, "Build", "agent"), step("rel_end", 1, "Done", "user", { isTerminal: true })], routes: [route("rel_a", "done", "rel_end")] }), { newPipelineName: "Release" }] },
      { fn: "renderDraft", args: [LOOSE, output({ rationale: "Hand off.", entryStepId: "lo_a", removes: [], name: "Loose", steps: [step("lo_a", 0, "A", "agent"), step("lo_end", 1, "End", "user", { isTerminal: true })], routes: [route("lo_a", "done", "dl_review")] }), {}] },
    ],
  },
];

function insertRows(target: Db, table: string, tableRows: unknown[]): void {
  for (const row of tableRows as Record<string, unknown>[]) {
    const columns = Object.keys(row);
    target.run(
      sql`INSERT INTO ${sql.identifier(table)} (${sql.join(
        columns.map((column) => sql.identifier(column)),
        sql`, `,
      )}) VALUES (${sql.join(
        columns.map((column) => sql`${row[column]}`),
        sql`, `,
      )})`,
    );
  }
}

/** Every function this recording ports, called as the recording calls it. */
function functions(target: Db): Record<string, (...args: never[]) => unknown> {
  const existing = (given: unknown): PipelineStep | undefined => {
    if (given === null) return undefined;
    const { pipelineId, stepId } = given as { pipelineId: string; stepId: string };
    return listStepsForPipeline(target, pipelineId).find((each) => each.id === stepId);
  };
  const catalog = (given: unknown): CustomModule[] => (given === true ? listModules(target, true) : (given as CustomModule[]));
  type Step = DraftWithLimits["steps"][number];
  return {
    validateDraft: (pipelineId: string, draft: DraftWithLimits, modules: ProposedModule[], options: ValidateDraftOptions) => validateDraft(target, pipelineId, draft, modules, options),
    renderDraft: (pipelineId: string, given: Parameters<typeof renderDraft>[2], options: RenderDraftOptions) => renderDraft(target, pipelineId, given, options),
    withoutDraftSettings: (given: Step) => withoutDraftSettings(given),
    settledStepSettings: (given: Step, was: unknown) => settledStepSettings(given, existing(was)),
    publishedStepInputs: (given: { type: string; entryAction: string | null }, settled: Parameters<typeof publishedStepInputs>[1], modules: unknown, offered: ProposedModule[]) =>
      publishedStepInputs(given, settled, catalog(modules), offered),
    draftStepResults: (given: { id: string; type: PipelineStep["type"] }, routes: DraftWithLimits["routes"], declared: StepResult[]) => draftStepResults(given, routes, declared),
    draftStepBrief: (given: Step, was: unknown) => draftStepBrief(given, existing(was)),
    settledTraversalLimit: (...args: unknown[]) =>
      settledTraversalLimit(args[0] as DraftWithLimits["routes"][number], args.length < 2 ? undefined : (args[1] as number | null)),
    toDomainSteps: (pipelineId: string, draft: DraftWithLimits, existingFrom: string | null, bind: boolean) =>
      toDomainSteps(
        pipelineId,
        draft,
        existingFrom === null ? undefined : new Map(listStepsForPipeline(target, existingFrom).map((each) => [each.id, each])),
        bind ? draftAgentBinder(target, pipelineId) : undefined,
      ),
    toDomainRoutes: (pipelineId: string, draft: DraftWithLimits) => toDomainRoutes(pipelineId, draft),
    draftAgentBinder: (pipelineId: string, steps: { type: string; agent: string | null }[]) => {
      const bind = draftAgentBinder(target, pipelineId);
      return steps.map((each) => bind(each));
    },
    traversalLimitProblems: (routes: DraftWithLimits["routes"]) => traversalLimitProblems(routes),
    stepAgentsForPipeline: (pipelineId: string) => stepAgentsForPipeline(target, pipelineId),
    itemTypesJudged: (pipelineId: string) => [...itemTypesJudged(target, pipelineId)],
    sideEffectingServersByStep: (steps: PipelineStep[]) => sideEffectingServersByStep(target, steps),
  };
}

let handle: DbHandle;
/** The rows of a migrated database every case starts from. */
let born: Record<string, unknown[]>;

beforeAll(async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  handle = openMigratedTestDb();
  await (await import("../testing/proposedActionsRecorder.js")).installShippedRegistry(handle.db);
  // Only what a case needs and what holds no moment of its own: the seeded `discussions` pipeline
  // with its off-board steps.
  const seeded = snapshot(handle.db, TABLES);
  const discussions = (row: unknown): boolean => {
    const fields = row as Record<string, unknown>;
    return fields["id"] === "discussions" || fields["pipeline_id"] === "discussions";
  };
  born = {
    pipelines: (seeded["pipelines"] ?? []).filter(discussions),
    pipeline_steps: (seeded["pipeline_steps"] ?? []).filter(discussions),
    step_routes: (seeded["step_routes"] ?? []).filter(discussions),
  };
});

afterAll(() => {
  handle.close();
});

function record(target: Db, recordedCase: Case): unknown {
  target.run(sql`PRAGMA foreign_keys = OFF`);
  for (const table of [...TABLES].reverse()) target.run(sql.raw(`DELETE FROM "${table}"`));
  for (const table of TABLES) insertRows(target, table, born[table] ?? []);
  recordedCase.arrange(rows(target));
  target.run(sql`PRAGMA foreign_keys = ON`);
  const tables = snapshot(target, TABLES);

  const table = functions(target);
  const calls: Recorded[] = [];
  vi.useFakeTimers({ toFake: ["Date"], now: NOW });
  try {
    for (const call of recordedCase.calls) {
      const now = NOW + (call.at ?? 0);
      vi.setSystemTime(now);
      const args = call.args ?? [];
      const fn = table[call.fn];
      if (fn === undefined) throw new Error(`no function ${call.fn}`);
      const recorded: Recorded = { fn: call.fn, args, now, asked: [] };
      const answers = { ...recordedCase.answers, ...call.answers };
      beginRecording(target, answers);
      flags.answers = answers as Record<string, (...args: never[]) => unknown>;
      flags.recording = true;
      try {
        const returned = (fn as (...rest: unknown[]) => unknown)(...(structuredClone(args) as unknown[]));
        if (returned === undefined) recorded.undefined = true;
        else recorded.returned = JSON.parse(JSON.stringify(returned)) as unknown;
      } catch (error) {
        recorded.threw = error instanceof Error ? error.message : String(error);
      } finally {
        flags.recording = false;
        flags.answers = {};
        recorded.asked = endRecording();
      }
      calls.push(recorded);
    }
  } finally {
    vi.useRealTimers();
  }
  const steady = steadied(calls, tables, snapshot(target, TABLES));
  return { what: recordedCase.what, tables, calls: steady.calls, after: steady.after };
}

const ARCHITECT_FUNCTIONS = [
  "validateDraft",
  "renderDraft",
  "withoutDraftSettings",
  "settledStepSettings",
  "publishedStepInputs",
  "draftStepResults",
  "draftStepBrief",
  "settledTraversalLimit",
  "toDomainSteps",
  "toDomainRoutes",
  "draftAgentBinder",
  "traversalLimitProblems",
  "stepAgentsForPipeline",
  "itemTypesJudged",
  "sideEffectingServersByStep",
];

it("records the architect's drafts judged and rendered, as apps/shell's roles must", () => {
  // As JSON holds it: an argument given as `undefined` is `null` there.
  const cases = JSON.parse(JSON.stringify(CASES.map((recordedCase) => record(handle.db, recordedCase)))) as unknown[];
  const called = new Set(CASES.flatMap((recordedCase) => recordedCase.calls.map((call) => call.fn)));
  expect([...called].sort()).toEqual([...ARCHITECT_FUNCTIONS].sort());
  expect(Object.keys(functions(handle.db)).sort()).toEqual([...ARCHITECT_FUNCTIONS].sort());
  holdTo("ported-roles-architect.json", { functions: ARCHITECT_FUNCTIONS, tables: TABLES, cases });
});
