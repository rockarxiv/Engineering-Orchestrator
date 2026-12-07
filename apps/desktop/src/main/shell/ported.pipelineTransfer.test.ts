import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { LOCAL_PERSON_ID, type IpcChannel } from "@eo/core";
import { sql } from "drizzle-orm";
import { afterAll, beforeAll, it, vi } from "vitest";
import type { Db, DbHandle } from "../db/client.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import { installPacks } from "../engine.js";
import type { EngineHandle } from "../ipc/domainCommands.js";
import type { Platform } from "../ipc/platform.js";
import { bridgePushChannels } from "../ipc/push.js";
import { clearHandlerRegistry, dispatchIpc } from "../ipc/registry.js";
import { observeShellEffects } from "../ipc/shellEffects.js";
import { fakePlatform } from "../testing/platform.js";
import { holdTo } from "../testing/portedRecorder.js";
import { removeScratch } from "../testing/scratch.js";

/**
 * W8 C7 (rust/W8.md): a pipeline moved between machines, on the channels the core answers
 * (`rust/eo-core/src/core/channels/transfer/`): `pipelines:export`, `pipelines:importPreflight`
 * and `pipelines:import`, through the real handlers (`registerAllHandlers`, `dispatchIpc`) with
 * the developer pack installed, the real module host (an import runs the tests of the modules it
 * wrote), the backends signed in each call says (`signedInBackends`, stubbed) and the dialogs
 * answered from the call's script.
 *
 * Each case is an installation's rows and calls in turn. `"$pipeline"` in a payload is the
 * pipeline the case's last import made and `"$document"` the text its last export answered with,
 * so a document exported here is checked and imported again beside what it came from; the replay
 * resolves both against its own answers, so the exported text is held to the recording byte for
 * byte. A file the export wrote is recorded with what it holds, and `<userData>` stands for the
 * machine's own directory in every path.
 *
 * `Date` is stopped for the whole case. An import schedules its modules' tests in the background;
 * the call after one is a barrier (`moduleTests:run` on a module that does not exist), which
 * waits in the same queue, so the runs are stored and pushed by the time it answers. Ids the
 * backend minted are renamed in order of first appearance, whole or inside text, and a stored
 * run's fingerprint (a digest over minted ids) is blanked here and in the replay, which is
 * `apps/shell/tests/ported/pipeline_transfer.rs`.
 */
vi.mock("electron", () => {
  throw new Error("The shell's backend loaded Electron.");
});

const signedIn = vi.hoisted(() => ({ now: ["claude"] as string[] }));
vi.mock("../ipc/runtimeCommands.js", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../ipc/runtimeCommands.js")>()),
  signedInBackends: async () => [...signedIn.now],
}));

const NOW = 1_750_000_000_000;
const PREFIX = "01900000-0000-7000-8000-";
const id = (n: number): string => `${PREFIX}${n.toString(16).padStart(12, "0")}`;
const USER_DATA = "<userData>";

const PROJECT = id(0x91);
const OTHER = id(0x92);
const PREVIEW = id(0x93);
const NOWHERE = id(0xdf);

const A_BUILDER = id(0xe1);
const A_REVIEWER_GONE = id(0xe2);
const A_REVIEWER_OURS = id(0xe3);
const A_REVIEWER_ANY = id(0xe4);
const A_ADMIN = id(0xe5);
const A_TRIAGER = id(0xe6);
const A_SCRIBE = id(0xe7);
const A_ELSEWHERE = id(0xe8);
const A_SECOND = id(0xe9);
/** The pack's own system kind, whose intake schema is composed over the item types the pack ships. */
const A_SYSTEM = id(0xea);

const M_SHIP = id(0xd1);
const M_GATE = id(0xd2);
const M_GONE = id(0xd3);

const P_MAIN = id(0x51);
const P_SIDE = id(0x52);
const P_TRIAL = id(0x53);
const P_DISAGREE = id(0x54);
const P_RULE_DISAGREE = id(0x55);
const P_MISSING = id(0x56);
const P_RULE_MISSING = id(0x57);
const P_UNKEPT = id(0x58);
const P_ADMIN = id(0x59);
const P_LOOSE = id(0x5a);
const P_SYSTEM = id(0x5b);
const STEP = (n: number): string => id(0x6000 + n);
const ROUTE = (n: number): string => id(0x7000 + n);

/** Every table the channels read or write, parents first. */
const TABLES = [
  "app_settings",
  "people",
  "projects",
  "item_types",
  "agents",
  "action_definitions",
  "action_settings",
  "connector_bindings",
  "mcp_servers",
  "agent_mcp_servers",
  "modules",
  "module_tests",
  "module_versions",
  "module_test_results",
  "pipelines",
  "pipeline_steps",
  "step_routes",
  "pipeline_versions",
  "template_versions",
] as const;

const CHANNELS: IpcChannel[] = ["pipelines:export", "pipelines:importPreflight", "pipelines:import"];

/** What the machine's dialogs answer, in order; one with no script answers as a person who cancelled. */
type Script = Partial<Record<"pickFile" | "saveFile", unknown[]>>;

interface Asked {
  channel: IpcChannel;
  payload?: unknown;
  /** The backends signed in while it is answered (Claude unless it says). */
  signedIn?: string[];
  machine?: Script;
  /** Files written before the call, by path; `"$document"` is the last exported text. */
  files?: Record<string, string>;
}

/** A call, or rows written between two of them. */
type Call = Asked | { sql: string };

interface Case {
  what: string;
  arrange: (rows: Rows) => void;
  calls: Call[];
}

type Rows = ReturnType<typeof rows>;

// ---------------------------------------------------------------------------------------------
// The pack the cases import.

const needs = (fields: Record<string, unknown> = {}): Record<string, unknown> => ({
  bin: [],
  env: [],
  network: false,
  item: false,
  comment: false,
  attach: false,
  create: false,
  ...fields,
});

const manifest = (name: string, fields: Record<string, unknown> = {}): Record<string, unknown> => ({
  name,
  description: `${name}, as a module.`,
  inputs: { who: { type: "string", default: "world" } },
  needs: needs(),
  results: ["done", "failed"],
  ...fields,
});

/** Every line runs for "world" and for anyone else. Its comment names what `ctx.item()` was called. */
const SHIP_CODE = `// Reads the item with ctx.ticket() on an older EO.
export default async function (ctx) {
  const who = ctx.inputs.who;
  if (who === "world") {
    return { ok: true, result: "done", detail: "Shipped to the world." };
  }
  return { ok: true, result: "failed", detail: "Shipped to " + who + "." };
}
`;

const GATE_CODE = `export default async function (ctx) {
  return { ok: true, result: "pass", detail: "" };
}
`;

const passes = (inputs: Record<string, string>, result: string): string => `import assert from "node:assert/strict";
export default async function (harness) {
  const run = await harness.run({ inputs: ${JSON.stringify(inputs)} });
  assert.equal(run.outcome.result, ${JSON.stringify(result)});
}
`;

const step = (stepId: string, position: number, name: string, type: string, fields: Record<string, unknown> = {}): Record<string, unknown> => ({
  id: stepId,
  position,
  name,
  type,
  ownerRole: null,
  entryAction: null,
  instructionsSummary: null,
  isTerminal: false,
  planMode: false,
  ...fields,
});

const route = (fromStepId: string, resultKey: string, label: string, tone: string, target: string, position: number, fields: Record<string, unknown> = {}): Record<string, unknown> => ({
  fromStepId,
  resultKey,
  label,
  tone,
  target,
  position,
  ...fields,
});

const shipModule = (): Record<string, unknown> => ({
  slug: "ship",
  name: "Ship",
  description: "Ships what was built.",
  code: SHIP_CODE,
  manifest: manifest("Ship", { needs: needs({ network: true, item: true, comment: true, attach: true, create: true }) }),
  originalScript: "#!/bin/sh\necho ship\n",
  tests: [
    { description: "  ships to the world  ", source: passes({ who: "world" }, "done") },
    { description: "ships to anyone else", source: passes({ who: "Ada" }, "failed") },
  ],
  version: 2,
});

const gateModule = (): Record<string, unknown> => ({
  slug: "gate",
  name: "Gate",
  description: "Passes work that is ready.",
  code: GATE_CODE,
  manifest: manifest("Gate", { entryCheck: true, results: ["pass", "refuse"], needs: needs({ bin: ["sh", "eo-c7-no-such-binary"], env: ["EO_C7_TOKEN", "EO_C7_REGION"] }) }),
  version: 4,
});

/**
 * Deploys and the board it hands failures to: every kind of step, a route across the boards each
 * way, entry rules (one a module's), a brief, a watch, a limit on a route; three kinds of agent
 * (one whose backend is signed in, one whose is not, one the file carries no prompt for); a type,
 * two connectors, a server with a setup; two modules.
 */
const pack = (fields: Record<string, unknown> = {}): Record<string, unknown> => ({
  eoPipelineExport: 17,
  template: null,
  pipeline: {
    name: "Deploys",
    icon: "rocket",
    entryStepId: "todo",
    entryRules: [
      { kind: "field", field: "summary", types: ["acme:case"] },
      { kind: "module", module: "gate", moduleVersion: 4, timeoutMs: 5000, message: "a pass from the gate" },
    ],
  },
  steps: [
    step("todo", 0, "To do", "user", { results: [{ key: "start", label: "Start", tone: "success" }] }),
    step("build", 1, "Build", "agent", { ownerRole: "builder", entryAction: "build", instructionsSummary: "Build it. Read the case with mcp__eo__ticket_detail first.", planMode: true }),
    step("check", 2, "Check", "agent", { ownerRole: "checker", entryAction: "check", instructionsSummary: "Check it under C:\\Users\\alex\\acme." }),
    step("ship", 3, "Ship", "module", { entryAction: "ship", moduleVersion: 2, watch: { everyMinutes: 5, giveUpAfterHours: 2 } }),
    step("sign", 4, "Sign off", "agent", { ownerRole: "signer", entryAction: "sign" }),
    step("review", 5, "Review", "user", {
      results: [
        { key: "approved", label: "Approve", tone: "success", requiresComment: false },
        { key: "rejected", label: "Send back", tone: "danger", requiresComment: true },
      ],
      brief: [{ show: "output", step: "build" }, { show: "comment", kind: "approval" }, { show: "field", field: "summary" }],
    }),
    step("done", 6, "Done", "user", { isTerminal: true }),
  ],
  routes: [
    route("todo", "start", "Start", "success", "build", 0),
    route("build", "built", "Built", "success", "check", 1),
    route("build", "stuck", "Stuck", "warning", "user_attention", 2),
    route("check", "passed", "Passed", "success", "ship", 3),
    route("check", "failed", "Failed", "danger", "build", 4, { traversalLimit: 3 }),
    route("ship", "done", "Shipped", "success", "sign", 5),
    route("ship", "failed", "Failed", "danger", "triage", 6),
    route("sign", "signed", "Signed", "success", "review", 7),
    route("review", "approved", "Approve", "success", "done", 8),
    route("review", "rejected", "Send back", "danger", "build", 9),
  ],
  boards: [
    {
      key: "followups",
      pipeline: { name: "Follow-ups", icon: null, entryStepId: "triage", entryRules: [] },
      steps: [
        step("triage", 0, "Triage", "user", { results: [{ key: "retry", label: "Retry" }, { key: "close", label: "Close" }] }),
        step("closed", 1, "Closed", "user", { isTerminal: true }),
      ],
      routes: [route("triage", "retry", "Retry", "info", "build", 0), route("triage", "close", "Close", "success", "closed", 1), route("triage", "drop", "Drop", "danger", "terminal", 2)],
    },
  ],
  roles: [
    {
      slug: "builder",
      prompt: "Build what the case asks.\nRead it with mcp__eo__ticket_detail before anything else.\nWork under /Users/alex/acme.\n",
      schemasByAction: {},
      actions: [
        {
          action: "build",
          description: "Builds what the case asks.",
          results: [
            { key: "built", label: "Built", meaning: "The work is done." },
            { key: "stuck", label: "Stuck", meaning: "Somebody has to look." },
          ],
          fields: { properties: { notes: { type: "string" } }, required: ["notes"] },
          learningReview: false,
        },
      ],
      allowedTools: ["Read", "mcp__slack__conversations_history", "mcp__eo__item_get"],
      backend: "claude",
      model: "builder-large",
    },
    {
      slug: "checker",
      prompt: "Check what was built.",
      actions: [
        {
          action: "check",
          results: [
            { key: "passed", label: "Passed", meaning: "It holds." },
            { key: "failed", label: "Failed", meaning: "It does not." },
          ],
        },
      ],
      backend: "codex",
      model: "checker-small",
    },
    {
      slug: "signer",
      prompt: null,
      actions: [{ action: "sign", description: "Signs the work off.", results: [{ key: "signed", label: "Signed", meaning: "Signed off." }], fields: {}, learningReview: true }],
    },
  ],
  itemTypes: [
    {
      packSlug: "acme",
      slug: "case",
      label: "Case",
      plural: "Cases",
      container: false,
      specShape: {
        type: "object",
        properties: { summary: { type: "string", title: "Summary" }, severity: { type: "string", enum: ["low", "high"], "x-eo-added": true } },
        required: ["summary"],
        additionalProperties: false,
      },
      actionOverrides: {},
    },
    { packSlug: "acme", slug: "batch", label: "Batch", plural: "Batches", container: true, specShape: {} },
  ],
  connectors: [
    { slug: "jira", label: "Jira", description: "Mirrors cases to Jira.", mcpServer: null },
    { slug: "slack", label: "Slack", description: "Reads your Slack channels.", mcpServer: "slack" },
  ],
  mcpServers: [{ name: "slack", description: "Reads and posts to Slack.", connector: { label: "Slack", kind: "token", secretNames: ["SLACK_BOT_TOKEN"], oauth: null } }],
  vocabulary: { types: [{ type: "acme:case", label: "Case", plural: "Cases" }], results: [{ key: "start", label: "Start" }] },
  previewItem: { title: "A sample case", type: "acme:case", body: "What a case looks like.", spec: { summary: "Example" } },
  modules: [shipModule(), gateModule()],
  ...fields,
});

const text = (document: unknown): string => JSON.stringify(document);

/** The same pack as a gallery template would carry it, with a blank that sets a step's input. */
const template = (): Record<string, unknown> =>
  pack({
    template: {
      slug: "acme-deploys",
      title: "Deploys",
      description: "Builds, checks and ships a case.",
      version: "1.2.0",
      blanks: [
        { key: "ship.target", kind: "stepInput", label: "Where it ships to", default: "/Users/alex/site" },
        { key: "keyPrefix", kind: "keyPrefix", label: "Key", help: "A few letters.", required: false },
      ],
      openingQuestion: "What are we shipping?",
    },
  });

/** A small pack: one human step, nothing else, plus whatever the case adds. */
const small = (fields: Record<string, unknown> = {}): Record<string, unknown> => ({
  eoPipelineExport: 17,
  pipeline: { name: "Small", entryStepId: "only" },
  steps: [step("only", 0, "Only", "user", { isTerminal: true })],
  routes: [],
  ...fields,
});

const role = (slug: string, fields: Record<string, unknown> = {}): Record<string, unknown> => ({ slug, prompt: `Be the ${slug}.`, ...fields });

// ---------------------------------------------------------------------------------------------
// Rows.

function rows(db: Db) {
  const insert = (table: string, row: Record<string, unknown>): void => {
    const columns = Object.keys(row);
    db.run(sql.raw(`INSERT INTO "${table}" (${columns.map((column) => `"${column}"`).join(", ")}) VALUES (${columns.map((column) => literal(row[column])).join(", ")})`));
  };
  const agent = (agentId: string, name: string, kind: string, fields: Record<string, unknown> = {}): void => {
    insert("agents", { id: agentId, name, role: kind, provider: "claude", model: "m-large", instructions: `Be ${name}.`, config: "{}", enabled: 1, updated_at: 5, ...fields });
  };
  const pipeline = (pipelineId: string, name: string, position: number, fields: Record<string, unknown> = {}): void => {
    insert("pipelines", { id: pipelineId, project_id: PROJECT, name, position, created_at: 1, updated_at: 1, ...fields });
  };
  const placed = (stepId: string, pipelineId: string, position: number, name: string, type: string, fields: Record<string, unknown> = {}): void => {
    insert("pipeline_steps", { id: stepId, pipeline_id: pipelineId, position, name, type, results: "[]", inputs: "{}", is_terminal: 0, ...fields });
  };
  const routed = (routeId: string, pipelineId: string, from: string, key: string, label: string, tone: string, target: string, position: number, fields: Record<string, unknown> = {}): void => {
    insert("step_routes", { id: routeId, pipeline_id: pipelineId, from_step_id: from, result_key: key, label, tone, target, position, ...fields });
  };
  const frozen = [{ id: id(0x4001), description: "ships to the world", source: passes({ who: "world" }, "done"), createdAt: 7, updatedAt: 7 }];
  return {
    people(): void {
      insert("people", { id: LOCAL_PERSON_ID, name: "You", created_at: 1, is_admin: 1 });
    },
    project(projectId: string = PROJECT, name = "Shop", prefix = "SHOP"): void {
      insert("projects", { id: projectId, name, key_prefix: prefix, created_at: 1, updated_at: 1 });
    },
    active(projectId: string): void {
      insert("app_settings", { key: "ui.activeProjectId", value: JSON.stringify(projectId), updated_at: 1 });
    },
    /** The gallery's Preview project, which no pipeline is imported onto. */
    preview(): void {
      insert("projects", { id: PREVIEW, name: "Preview", key_prefix: "PRE", created_at: 2, updated_at: 2 });
      insert("app_settings", { key: "gallery.previewProjectId", value: JSON.stringify(PREVIEW), updated_at: 1 });
    },
    agent,
    /** Two agents of one kind on the project, and one of it that works for another. */
    twoBuilders(): void {
      agent(A_BUILDER, "Builder", "builder");
      agent(A_SECOND, "Second builder", "builder", { project_id: PROJECT });
      agent(A_ELSEWHERE, "Their builder", "builder", { project_id: OTHER });
    },
    /** A type the project already has under the pack's word, with a field of its own the pack also ships. */
    ownCase(): void {
      insert("item_types", {
        id: id(0x3001),
        project_id: PROJECT,
        pack_slug: "acme",
        slug: "case",
        label: "Ticket",
        plural: "Tickets",
        container: 0,
        spec_shape: JSON.stringify({ type: "object", properties: { summary: { type: "string" }, severity: { type: "string", "x-eo-added": true } }, required: [] }),
        action_overrides: "{}",
        created_at: 1,
        updated_at: 1,
      });
    },
    /** A server of the pack's name this installation already runs. */
    ownSlack(): void {
      insert("mcp_servers", { id: id(0x3101), name: "slack", transport: "stdio", command: "slack-mcp", description: "Our Slack.", enabled: 1, created_at: 1, updated_at: 1 });
    },
    /** Everything an export reads that an import does not write: pins, versions, origins of agents, a trial. */
    installation(): void {
      insert("item_types", { id: id(0x3002), project_id: PROJECT, pack_slug: "zeta", slug: "note", label: "Note", plural: "Notes", container: 0, spec_shape: JSON.stringify({ type: "object", properties: { summary: { type: "string" } }, required: [] }), action_overrides: "{}", created_at: 1, updated_at: 1 });
      insert("item_types", { id: id(0x3003), project_id: PROJECT, pack_slug: "acme", slug: "case", label: "Case", plural: "Cases", container: 1, spec_shape: JSON.stringify({ type: "object", properties: {}, required: [] }), action_overrides: "{}", created_at: 2, updated_at: 2 });
      insert("item_types", { id: id(0x3004), project_id: null, pack_slug: "core", slug: "task", label: "Task", plural: "Tasks", container: 0, spec_shape: JSON.stringify({ type: "object", properties: {}, required: [] }), action_overrides: "{}", created_at: 3, updated_at: 3 });

      agent(A_BUILDER, "Builder", "implementer", { config: JSON.stringify({ allowedTools: ["Read", "mcp__slack__post", "mcp__ghost__read"] }) });
      agent(A_REVIEWER_GONE, "Old reviewer", "reviewer", { archived_at: 9 });
      agent(A_REVIEWER_ANY, "Any reviewer", "reviewer", { instructions: "Review anything." });
      agent(A_REVIEWER_OURS, "Our reviewer", "reviewer", { project_id: PROJECT, instructions: "Review the shop's work.", provider: "codex", model: "r-small" });
      agent(A_ELSEWHERE, "Their reviewer", "reviewer", { project_id: OTHER });
      agent(A_ADMIN, "Operator", "operator", { config: JSON.stringify({ allowedTools: ["mcp__eo_admin__settings_set"] }) });
      agent(A_TRIAGER, "Triager", "triager", { provider: "", model: null, enabled: 0, config: JSON.stringify({ packRecommendation: { backend: "codex", model: "t-small" }, allowedTools: [] }) });
      agent(A_SCRIBE, "Scribe", "scribe", { deleted_at: 9, archived_at: 9 });

      insert("action_definitions", { id: id(0x3201), role: "reviewer", action: "audit", description: "Audits it.", results: JSON.stringify([{ key: "clean", label: "Clean", meaning: "Nothing found." }]), fields: JSON.stringify({ properties: { notes: { type: "string" } } }), created_at: 1, updated_at: 1 });
      insert("action_definitions", { id: id(0x3202), role: "scribe", action: "note", description: "", results: JSON.stringify([{ key: "noted", label: "Noted", meaning: "" }]), fields: "{}", created_at: 2, updated_at: 2 });
      insert("action_settings", { id: id(0x3203), role: "reviewer", action: "audit", learning_review: 0, updated_at: 1 });

      insert("mcp_servers", { id: id(0x3101), name: "slack", transport: "stdio", command: "slack-mcp", description: "Posts to Slack.", enabled: 1, created_at: 1, updated_at: 1, connector: JSON.stringify({ label: "Slack", kind: "token", secretNames: ["SLACK_BOT_TOKEN"], oauth: null }) });
      insert("mcp_servers", { id: id(0x3102), name: "unused", transport: "stdio", command: "x", description: "Nobody names it.", enabled: 1, created_at: 2, updated_at: 2 });
      insert("connector_bindings", { id: id(0x3301), project_id: PROJECT, connector: "slack", config: JSON.stringify({ definition: { label: "Slack", description: "Reads your Slack channels.", mcpServer: "slack" } }), created_at: 1, updated_at: 1 });
      insert("connector_bindings", { id: id(0x3302), project_id: PROJECT, connector: "jira", config: "{}", created_at: 2, updated_at: 2 });
      insert("connector_bindings", { id: id(0x3303), project_id: PROJECT, connector: "pager", config: "{}", created_at: 3, updated_at: 3 });

      const shipManifest = JSON.stringify(manifest("Ship"));
      insert("modules", { id: M_SHIP, slug: "ship", name: "Ship", description: "Ships what was built.", code: `${SHIP_CODE}// head\n`, manifest: shipManifest, original_script: "#!/bin/sh\necho ship\n", source: "user", approved_at: 30, created_at: 10, updated_at: 20 });
      insert("module_tests", { id: id(0x4002), module_id: M_SHIP, description: "the head's case", source: passes({ who: "world" }, "done"), created_at: 8, updated_at: 8 });
      insert("module_versions", { id: id(0x4101), module_id: M_SHIP, number: 1, name: "Ship", description: "Ships what was built.", code: SHIP_CODE, manifest: JSON.stringify(manifest("Ship", { results: ["done"] })), tests: JSON.stringify(frozen), approved_at: 11, created_at: 11 });
      insert("module_versions", { id: id(0x4102), module_id: M_SHIP, number: 2, name: "Ship", description: "Ships what was built.", code: `${SHIP_CODE}// head\n`, manifest: shipManifest, tests: "[]", approved_at: 30, created_at: 12 });
      insert("modules", { id: M_GATE, slug: "gate", name: "Gate", description: "Passes work that is ready.", code: GATE_CODE, manifest: JSON.stringify(manifest("Gate", { entryCheck: true })), source: "import", created_at: 10, updated_at: 20 });
      insert("module_tests", { id: id(0x4003), module_id: M_GATE, description: "passes", source: passes({}, "pass"), created_at: 9, updated_at: 9 });
      insert("modules", { id: M_GONE, slug: "gone", name: "Gone", description: "Deleted.", code: GATE_CODE, manifest: JSON.stringify(manifest("Gone")), source: "user", created_at: 10, updated_at: 20, archived_at: 21 });

      // Main: every kind of step and agent, a step off the board, a route to Side and one to a trial.
      pipeline(P_MAIN, "Main", 1, {
        icon: "hammer",
        entry_step_id: STEP(1),
        preview_item: JSON.stringify({ title: "An example", type: "acme:case", body: "", spec: {} }),
        entry_rules: JSON.stringify([{ kind: "description" }, { kind: "module", module: M_GATE, timeoutMs: 4000 }, { kind: "module" }]),
      });
      placed(STEP(1), P_MAIN, 0, "Inbox", "user", { results: JSON.stringify([{ key: "start", label: "Begin", tone: "success", requiresComment: false }, { key: "drop", label: "Drop", tone: "danger", requiresComment: true }]) });
      placed(STEP(2), P_MAIN, 1, "Implement", "agent", { agent_id: A_BUILDER, entry_action: "implement", instructions_summary: "Build it.", plan_mode: 1, inputs: JSON.stringify({ level: "strict" }), timeout_ms: 60000 });
      placed(STEP(3), P_MAIN, 2, "Review", "agent", { agent_id: A_REVIEWER_GONE, entry_action: "audit" });
      placed(STEP(4), P_MAIN, 3, "Ship", "module", { entry_action: M_SHIP, module_version: 1, watch_every_minutes: 10, watch_give_up_hours: 3, watch_never_gives_up: 1 });
      placed(STEP(5), P_MAIN, 4, "Triage", "agent", { agent_id: A_TRIAGER, entry_action: "triage" });
      placed(STEP(6), P_MAIN, 5, "Write up", "agent", { agent_id: A_SCRIBE, entry_action: "note" });
      placed(STEP(7), P_MAIN, 6, "Chat", "agent", { agent_id: A_BUILDER, entry_action: "assist", off_board: 1 });
      placed(STEP(8), P_MAIN, 7, "Done", "user", { is_terminal: 1, brief: JSON.stringify([{ show: "output", step: STEP(2) }, { show: "comment", role: "reviewer" }]), results: JSON.stringify([{ key: "start", label: "Again", tone: "info", requiresComment: false }]) });
      routed(ROUTE(1), P_MAIN, STEP(1), "start", "Begin", "success", STEP(2), 0);
      routed(ROUTE(2), P_MAIN, STEP(2), "done", "Done", "success", STEP(3), 1, { traversal_limit: 2 });
      routed(ROUTE(3), P_MAIN, STEP(2), "chat", "Chat", "info", STEP(7), 2);
      routed(ROUTE(4), P_MAIN, STEP(3), "clean", "Clean", "success", STEP(4), 3);
      routed(ROUTE(5), P_MAIN, STEP(4), "done", "Shipped", "success", STEP(5), 4);
      routed(ROUTE(6), P_MAIN, STEP(4), "failed", "Failed", "danger", STEP(21), 5);
      routed(ROUTE(7), P_MAIN, STEP(5), "sorted", "Sorted", "success", STEP(6), 6);
      routed(ROUTE(8), P_MAIN, STEP(6), "noted", "Noted", "success", STEP(8), 7);
      routed(ROUTE(9), P_MAIN, STEP(6), "lost", "Lost", "warning", "user_attention", 8);
      routed(ROUTE(10), P_MAIN, STEP(1), "drop", "Drop", "danger", "terminal", 9);
      routed(ROUTE(11), P_MAIN, STEP(5), "try", "Try", "info", STEP(31), 10);
      routed(ROUTE(12), P_MAIN, STEP(7), "said", "Said", "info", STEP(8), 11);

      // Side: what Main hands failures to, which hands them back.
      pipeline(P_SIDE, "Side", 2, { entry_step_id: STEP(21), entry_rules: JSON.stringify([{ kind: "module", module: M_SHIP, moduleVersion: 1 }]) });
      placed(STEP(21), P_SIDE, 0, "Look", "user", { results: JSON.stringify([{ key: "retry", label: "Retry", tone: "info", requiresComment: false }]) });
      placed(STEP(22), P_SIDE, 1, "Ship again", "module", { entry_action: M_SHIP, module_version: 1 });
      routed(ROUTE(21), P_SIDE, STEP(21), "retry", "Retry", "info", STEP(2), 0);
      routed(ROUTE(22), P_SIDE, STEP(21), "again", "Again", "info", STEP(22), 1);

      // A trial: in no list to export from, and never reached from one.
      pipeline(P_TRIAL, "Main (trial)", 3, { trial_at: 40, trial_conversation_id: id(0xc1), trial_target_pipeline_id: P_MAIN });
      placed(STEP(31), P_TRIAL, 0, "Try", "user");

      pipeline(P_DISAGREE, "Disagree", 4);
      placed(STEP(41), P_DISAGREE, 0, "First", "module", { entry_action: M_SHIP, module_version: 1 });
      placed(STEP(42), P_DISAGREE, 1, "Second", "module", { entry_action: M_SHIP, module_version: 2 });

      pipeline(P_RULE_DISAGREE, "Rule disagrees", 5, { entry_rules: JSON.stringify([{ kind: "module", module: M_SHIP, moduleVersion: 2 }]) });
      placed(STEP(51), P_RULE_DISAGREE, 0, "Only", "module", { entry_action: M_SHIP });

      pipeline(P_MISSING, "Missing", 6);
      placed(STEP(61), P_MISSING, 0, "Lost", "module", { entry_action: NOWHERE });

      pipeline(P_RULE_MISSING, "Rule missing", 7, { entry_rules: JSON.stringify([{ kind: "module", module: NOWHERE }]) });
      placed(STEP(71), P_RULE_MISSING, 0, "Only", "user");

      pipeline(P_UNKEPT, "Unkept", 8);
      placed(STEP(81), P_UNKEPT, 0, "Old", "module", { entry_action: M_SHIP, module_version: 9 });

      pipeline(P_ADMIN, "Admin", 9);
      placed(STEP(91), P_ADMIN, 0, "Operate", "agent", { agent_id: A_ADMIN, entry_action: "operate" });

      // On no project: the installation's own types, and no connectors.
      pipeline(P_LOOSE, "Loose", 10, { project_id: null });
      placed(STEP(101), P_LOOSE, 0, "Gate", "module", { entry_action: M_GATE });
      placed(STEP(102), P_LOOSE, 1, "Gone", "module", { entry_action: M_GONE });

      // The pack's system kind on a step: its schemas, intake among them, written down.
      agent(A_SYSTEM, "Classifier", "system", { instructions: "Sort what arrives." });
      pipeline(P_SYSTEM, "Sorted", 11);
      placed(STEP(111), P_SYSTEM, 0, "Sort", "agent", { agent_id: A_SYSTEM, entry_action: "intake" });
      placed(STEP(112), P_SYSTEM, 1, "Done", "user", { is_terminal: 1 });
    },
  };
}

// ---------------------------------------------------------------------------------------------
// The cases.

const refusals = (channel: IpcChannel, payloads: unknown[]): Asked[] => payloads.map((payload) => (payload === undefined ? { channel } : { channel, payload }));
/** Waits behind whatever the call before it scheduled (see the file's comment). */
const BARRIER: Asked = { channel: "moduleTests:run", payload: { moduleId: NOWHERE } };

const exported = (pipelineId: string): Asked => ({ channel: "pipelines:export", payload: { pipelineId, destination: "document" } });
const preflighted = (document: unknown, fields: Record<string, unknown> = {}): Asked => ({ channel: "pipelines:importPreflight", payload: { document: typeof document === "string" ? document : text(document), ...fields } });
const imported = (document: unknown, fields: Record<string, unknown> = {}): Asked => ({ channel: "pipelines:import", payload: { document: typeof document === "string" ? document : text(document), ...fields } });

const CASES: Case[] = [
  {
    what: "a pack checked and imported into an installation with nothing in it, exported, and imported again beside itself",
    arrange: (r) => {
      r.people();
      r.project();
      r.active(PROJECT);
    },
    calls: [
      preflighted(pack()),
      { ...preflighted(pack(), { into: { projectId: PROJECT } }), signedIn: [] },
      { ...preflighted(pack(), { into: { projectId: null } }), signedIn: ["claude", "codex"] },
      imported(pack(), { projectId: PROJECT }),
      BARRIER,
      exported("$pipeline"),
      preflighted("$document"),
      imported("$document"),
      imported("$document", { choices: { ship: "reuse" } }),
      imported("$document", { choices: { ship: "reuse", gate: "import" }, into: { projectId: PROJECT } }),
      BARRIER,
      exported("$pipeline"),
      preflighted("$document"),
      { channel: "pipelines:export", payload: { pipelineId: "$pipeline" }, machine: { saveFile: [`${USER_DATA}/out/Deploys.eo-pipeline.json`] }, files: { "out/.keep": "" } },
      { channel: "pipelines:export", payload: { pipelineId: "$pipeline", destination: "file" } },
      { channel: "pipelines:export", payload: { pipelineId: "$pipeline" }, machine: { saveFile: [`${USER_DATA}/nowhere/at/all.json`] } },
      { channel: "pipelines:importPreflight", machine: { pickFile: [[`${USER_DATA}/out/Deploys.eo-pipeline.json`]] } },
      { channel: "pipelines:importPreflight", payload: { into: { projectId: PROJECT } }, machine: { pickFile: [[`${USER_DATA}/in/notes.txt`, `${USER_DATA}/out/Deploys.eo-pipeline.json`]] }, files: { "in/notes.txt": "not a pipeline" } },
      { channel: "pipelines:importPreflight", payload: {} },
      { channel: "pipelines:importPreflight", machine: { pickFile: [[`${USER_DATA}/in/missing.json`]] } },
    ],
  },
  {
    what: "a pack imported onto no project and onto one that already has its type, its server and several of a kind",
    arrange: (r) => {
      r.people();
      r.project();
      r.project(OTHER, "Other", "OT");
      r.active(PROJECT);
      r.ownCase();
      r.ownSlack();
      r.twoBuilders();
    },
    calls: [
      preflighted(pack()),
      imported(pack()),
      imported(pack(), { agents: { builder: A_ELSEWHERE } }),
      imported(pack(), { agents: { builder: NOWHERE } }),
      imported(pack(), { agents: { builder: A_SECOND, checker: A_SECOND } }),
      imported(pack(), { agents: { builder: A_SECOND } }),
      BARRIER,
      exported("$pipeline"),
      // A rule naming a module the document does not carry and this installation has.
      {
        ...imported(pack({ modules: [], pipeline: { name: "Rules only", entryStepId: "todo", entryRules: [{ kind: "module", module: "gate", moduleVersion: 9 }] }, steps: [step("todo", 0, "To do", "user", { isTerminal: true })], routes: [], boards: [], roles: [] }), { projectId: OTHER }),
        signedIn: [],
      },
      exported("$pipeline"),
    ],
  },
  {
    what: "a pack imported where no project is active, and one a template wrote, which remembers where it came from",
    arrange: (r) => {
      r.people();
    },
    calls: [
      imported(small()),
      { channel: "pipelines:importPreflight", payload: { document: text(small()) } },
      { sql: `INSERT INTO projects (id, name, key_prefix, created_at, updated_at) VALUES ('${PROJECT}', 'Shop', 'SHOP', 1, 1)` },
      preflighted(template()),
      { ...imported(template()), signedIn: ["codex"] },
      BARRIER,
      exported("$pipeline"),
      preflighted("$document"),
    ],
  },
  {
    what: "what an export reads off an installation: pins, kept versions, the agents behind each kind, linked boards, and what refuses it",
    arrange: (r) => {
      r.people();
      r.project();
      r.project(OTHER, "Other", "OT");
      r.installation();
    },
    calls: [
      exported(P_MAIN),
      preflighted("$document", { into: { projectId: OTHER } }),
      exported(P_SIDE),
      exported(P_TRIAL),
      exported(P_DISAGREE),
      exported(P_RULE_DISAGREE),
      exported(P_MISSING),
      exported(P_RULE_MISSING),
      exported(P_UNKEPT),
      exported(P_ADMIN),
      exported(P_LOOSE),
      exported(P_SYSTEM),
      exported(NOWHERE),
      { channel: "pipelines:export", payload: { pipelineId: NOWHERE } },
      { channel: "pipelines:export", payload: { pipelineId: P_SIDE }, machine: { saveFile: [`${USER_DATA}/out/side.json`] }, files: { "out/.keep": "" } },
    ],
  },
  {
    what: "documents that are refused, each in its own words with nothing written, and one that lands where `into` says",
    arrange: (r) => {
      r.people();
      r.project();
      r.project(OTHER, "Other", "OT");
      r.preview();
      r.active(PROJECT);
    },
    calls: [
      imported("not json at all"),
      preflighted("{"),
      imported("[]"),
      imported(small({ eoPipelineExport: 18 })),
      preflighted(small({ eoPipelineExport: 18 })),
      imported(small({ eoPipelineExport: 0 })),
      imported(small({ eoPipelineExport: 1.5 })),
      imported(small({ steps: "none" })),
      imported(small({ steps: [step("only", 0, "Only", "robot")] })),
      imported(small({ routes: [route("only", "go", "Go", "loud", "terminal", 0)] })),
      imported(small({ roles: [role("operator", { allowedTools: ["mcp__eo_admin__settings_set"] })] })),
      preflighted(small({ roles: [role("operator", { allowedTools: ["eo_admin"] })] })),
      imported(small({ pipeline: { name: "", entryStepId: "only" }, roles: [role("operator", { allowedTools: ["mcp__eo_admin__settings_set"] })] })),
      imported(small({ pipeline: { name: 7, entryStepId: "only" }, roles: [role("operator", { allowedTools: ["mcp__eo_admin__settings_set"] })] })),
      imported(small({ mcpServers: [{ name: "slack", description: "", connector: { label: " ", kind: "token", secretNames: ["1BAD", "OK", "OK"] } }] })),
      imported(small({ mcpServers: [{ name: "slack", description: "", connector: { label: "Slack", kind: "oauth", secretNames: ["SLACK_TOKEN", "EXTRA"], oauth: { authorizeUrl: "slack.example/authorize", tokenUrl: "ftp://slack.example/token", clientId: " ", tokenSecretName: "OTHER" } } }] })),
      imported(small({ mcpServers: [{ name: "slack", description: "", connector: { label: "Slack", kind: "oauth" } }, { name: "none", description: "", connector: { label: "None", kind: "none", secretNames: ["X"] } }] })),
      imported(small({ mcpServers: [{ name: "slack", description: "", connector: { label: "Slack", kind: "token" } }] })),
      imported(small({ roles: [role("builder", { actions: [{ action: "build", results: [{ key: "built" }], fields: [] }] })] })),
      imported(small({ roles: [role("builder", { actions: [{ results: [] }] })] })),
      imported(small({ roles: [role("builder", { actions: [{ action: "build", results: [{ key: 7, label: "x", meaning: "y" }] }] })] })),
      imported(small({ roles: [role("builder", { actions: [{ action: "build", results: "none" }] })] })),
      imported(small({ roles: [role("", { actions: [{ action: "build", results: "none" }] })] })),
      imported(small({ roles: [role("builder", { actions: [{ action: "build", results: [{ key: "built", label: "Built", meaning: "" }, { key: "built", label: "Again", meaning: "" }] }] })] })),
      preflighted(small({ roles: [role("builder", { actions: [{ action: "build", results: [] }] })] })),
      imported(small({ roles: [role("builder", { actions: [{ action: "build", results: [{ key: "built", label: "Built", meaning: "" }] }] }), role(" builder", { actions: [{ action: "build", results: [{ key: "built", label: "Built", meaning: "" }] }] })] })),
      imported(small({ roles: [role("builder", { actions: [{ action: "build", results: [{ key: "built", label: "Built", meaning: "" }], fields: { properties: { result: { type: "string" } } } }] })] })),
      // A carried schema and a definition's fields, compiled by the core's judge (W8 LD-3).
      imported(small({ roles: [role("builder", { schemasByAction: { audit: { type: "object", properties: { code: { type: "strin" } } } } })] })),
      preflighted(small({ roles: [role("builder", { schemasByAction: { audit: { $ref: "#/$defs/none" } } })] })),
      imported(small({ roles: [role("builder", { schemasByAction: { audit: { type: "object", properties: { result: { enum: ["Bad key"] } } } } })] })),
      imported(small({ roles: [role("builder", { actions: [{ action: "build", results: [{ key: "built", label: "Built", meaning: "" }], fields: { properties: { code: { pattern: 3 } } } }] })] })),
      preflighted(small({ roles: [role("builder", { actions: [{ action: "build", results: [{ key: "built", label: "Built", meaning: "" }], fields: { properties: { code: { enum: [] } } } }] })] })),
      imported(small({ steps: [step("only", 0, "Only", "user"), step("only", 1, "Again", "user")] })),
      imported(small({ boards: [{ key: "a", pipeline: { name: "A", entryStepId: null }, steps: [], routes: [] }, { key: "a", pipeline: { name: "B", entryStepId: null }, steps: [], routes: [] }] })),
      imported(small({ pipeline: { name: "Small", entryStepId: "elsewhere" } })),
      imported(small({ routes: [route("elsewhere", "go", "Go", "info", "only", 0)] })),
      imported(small({ routes: [route("only", "go", "Go", "info", "elsewhere", 0)] })),
      imported(small({ boards: [{ key: "a", pipeline: { name: "A", entryStepId: "only" }, steps: [step("other", 0, "Other", "user")], routes: [] }] })),
      imported(small({ modules: [gateModule(), gateModule()] })),
      imported(small({ steps: [step("only", 0, "Only", "module", { entryAction: "ship" })] })),
      imported(small({ pipeline: { name: "Small", entryStepId: "only", entryRules: [{ kind: "module", module: "gate" }] } })),
      imported(small({ pipeline: { name: "Small", entryStepId: "only", entryRules: [{ kind: "weather" }] } })),
      imported(small({ pipeline: { name: "Small", entryStepId: "only", entryRules: [{ kind: "field", field: "summary", types: ["acme:case"] }] } })),
      imported(small({ pipeline: { name: "Small", entryStepId: "only", entryRules: [{ kind: "field" }, { kind: "module" }] } })),
      imported(small({ pipeline: { name: "Small", entryStepId: "only", entryRules: [{ kind: "module", module: "gate", timeoutMs: 999999999 }] }, modules: [gateModule()] })),
      imported(small({ steps: [step("only", 0, "Only", "user", { brief: [{ show: "output", step: "elsewhere" }, { show: "field", field: "nothing" }, { show: "comment", kind: "gossip" }] })] })),
      imported(small({ modules: [{ ...gateModule(), manifest: { name: "Gate" } }] })),
      imported(small({ modules: [{ ...gateModule(), tests: [{ description: "   ", source: "x" }] }] })),
      imported(small({ modules: [{ ...gateModule(), version: 0 }] })),
      imported(small({ itemTypes: [{ packSlug: "acme", slug: "case", label: "Case", plural: "Cases", container: false, specShape: { properties: { summary: { type: "date" } } } }] })),
      imported(small({ previewItem: { title: "", type: "acme:case" } })),
      imported(
        small({
          roles: [
            role("builder", {
              schemasByAction: { audit: { type: "object", properties: { result: { enum: ["clean", "dirty"] }, code: { type: "string", pattern: "^[A-Z]+-\\d+$" } }, required: ["result", "code"] } },
              actions: [{ action: "build", results: [{ key: "built", label: "Built", meaning: "" }], fields: { properties: { tags: { type: "array", items: { anyOf: [{ type: "string", minLength: 1 }, { type: "integer" }] }, uniqueItems: true } } } }],
            }),
          ],
        }),
      ),
      imported(small(), { projectId: NOWHERE }),
      imported(small(), { into: { projectId: PREVIEW } }),
      imported(small(), { projectId: PREVIEW }),
      preflighted(small(), { into: { projectId: PREVIEW } }),
      preflighted(small(), { into: { projectId: NOWHERE } }),
      imported(small(), { into: { projectId: OTHER }, projectId: NOWHERE }),
    ],
  },
  {
    what: "payloads the contract refuses",
    arrange: (r) => {
      r.people();
    },
    calls: [
      ...refusals("pipelines:export", [undefined, {}, { pipelineId: 7 }, { pipelineId: P_MAIN, destination: "tar" }, "x"]),
      ...refusals("pipelines:importPreflight", ["x", { document: 7 }, { into: { projectId: 7 } }, { into: {} }, { into: "here" }, null]),
      ...refusals("pipelines:import", [
        undefined,
        {},
        { document: 7 },
        { document: "x", choices: { ship: "keep" } },
        { document: "x", choices: "all" },
        { document: "x", agents: { builder: 7 } },
        { document: "x", projectId: 7 },
        { document: "x", into: "here" },
        { document: "x", into: { projectId: 7 } },
      ]),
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

/** What the shell answers where nobody does (`platform/shell.ts`'s `ask` fallbacks). */
const FALLBACKS: Record<string, unknown> = { pickFile: [], saveFile: null };

let script: Script = {};
let asked: { method: string; args: unknown; returned: unknown }[] = [];

function ask<T>(method: keyof Script, args: unknown): Promise<T> {
  const queue = script[method];
  const answer = queue !== undefined && queue.length > 0 ? placedIn(queue.shift()) : FALLBACKS[method];
  asked.push({ method, args: JSON.parse(JSON.stringify(args)) as unknown, returned: answer });
  return Promise.resolve(answer as T);
}

const shellPlatform = (): Partial<Platform> => ({
  pickFile: (options) => ask("pickFile", { ...options }),
  saveFile: (options) => ask("saveFile", { ...options }),
});

let handle: DbHandle;
let userData: string;

beforeAll(async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  vi.spyOn(console, "warn").mockImplementation(() => {});
  handle = openMigratedTestDb();
  installPacks({ db: handle.db, eoMcpServerPath: "", runtimeRoot: "/nowhere", worktreeRoot: "/nowhere" });
  const platform = fakePlatform(shellPlatform());
  userData = platform.userDataPath;
  // A shared environment variable one of the pack's modules declares, which counts as set.
  mkdirSync(join(userData, "module-secrets"), { recursive: true });
  writeFileSync(join(userData, "module-secrets", "variable-EO_C7_REGION.json"), JSON.stringify({ value: "eu" }));
  const { registerAllHandlers } = await import("../ipc/handlers.js");
  registerAllHandlers(handle.db, engine, { platform, moduleHostPath: join(import.meta.dirname, "../modules/moduleHost.mjs") });
});

afterAll(() => {
  clearHandlerRegistry();
  handle.close();
  removeScratch(userData);
});

/** `<userData>` made the real directory, everywhere in a value. */
function placedIn(value: unknown): unknown {
  if (typeof value === "string") return value.split(USER_DATA).join(userData);
  if (Array.isArray(value)) return value.map(placedIn);
  if (typeof value === "object" && value !== null) return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, placedIn(item)]));
  return value;
}

/** The real directory made `<userData>` again, everywhere in what was recorded. */
function unplaced(value: unknown): unknown {
  if (typeof value === "string") return value.split(userData).join(USER_DATA);
  if (Array.isArray(value)) return value.map(unplaced);
  if (typeof value === "object" && value !== null) return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, unplaced(item)]));
  return value;
}

const UUIDS = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/g;

/** `steadyIds`, inside strings too: what a case wrote itself and the local person keep theirs. */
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

/** Every table's rows, a stored run's fingerprint blanked (a digest over minted ids), as the replay blanks it. */
function snapshot(db: Db): Record<string, unknown[]> {
  return Object.fromEntries(
    TABLES.map((table) => {
      const found: Record<string, unknown>[] = db.all(sql.raw(`SELECT * FROM "${table}" ORDER BY rowid`));
      return [table, table === "module_test_results" ? found.map((row) => ({ ...row, fingerprint: "" })) : found];
    }),
  );
}

/** `"$pipeline"` and `"$document"` in a payload: the case's last imported pipeline and exported text. */
function resolved(payload: unknown, latest: { pipeline: string | null; document: string | null }): unknown {
  if (payload === undefined) return undefined;
  return JSON.parse(
    JSON.stringify(payload)
      .split('"$pipeline"')
      .join(JSON.stringify(latest.pipeline))
      .split('"$document"')
      .join(JSON.stringify(latest.document)),
  );
}

/** A value as an SQL literal: text quoted, a number or null as itself. */
function literal(value: unknown): string {
  if (value === null || value === undefined) return "NULL";
  if (typeof value === "number") return String(value);
  if (typeof value === "string") return `'${value.split("'").join("''")}'`;
  throw new Error(`A value EO cannot write: ${JSON.stringify(value)}`);
}

async function record(db: Db, recordedCase: Case): Promise<unknown> {
  db.run(sql`PRAGMA foreign_keys = OFF`);
  for (const table of [...TABLES].reverse()) db.run(sql.raw(`DELETE FROM "${table}"`));
  recordedCase.arrange(rows(db));
  db.run(sql`PRAGMA foreign_keys = ON`);
  const tables = snapshot(db);

  const heard: { effects: unknown[]; pushes: unknown[] } = { effects: [], pushes: [] };
  const listening = [
    observeShellEffects(db, new Set(), (effect) => heard.effects.push(effect)),
    bridgePushChannels({ send: (wireChannel, payload) => heard.pushes.push({ channel: wireChannel.replace(/^push:/, ""), payload }) }),
  ];

  const calls: unknown[] = [];
  const latest: { pipeline: string | null; document: string | null } = { pipeline: null, document: null };
  // Stopped for the whole case, so a run in the background between calls reads the same clock.
  vi.useFakeTimers({ toFake: ["Date"], now: NOW });
  try {
    for (const call of recordedCase.calls) {
      if ("sql" in call) {
        db.run(sql.raw(call.sql));
        calls.push(call);
        continue;
      }
      heard.effects = [];
      heard.pushes = [];
      asked = [];
      script = structuredClone(call.machine ?? {});
      signedIn.now = call.signedIn ?? ["claude"];
      for (const [path, held] of Object.entries(call.files ?? {})) {
        const target = join(userData, path);
        mkdirSync(dirname(target), { recursive: true });
        writeFileSync(target, held === "$document" ? (latest.document ?? "") : held);
      }
      const payload = resolved(call.payload, latest);
      const result = await dispatchIpc(call.channel, payload === undefined ? undefined : structuredClone(payload));
      const answered = result as { ok?: boolean; data?: { imported?: boolean; pipelineId?: unknown; document?: unknown; written?: boolean; path?: unknown } };
      if (answered.ok === true && call.channel === "pipelines:import" && typeof answered.data?.pipelineId === "string") latest.pipeline = answered.data.pipelineId;
      if (answered.ok === true && call.channel === "pipelines:export" && typeof answered.data?.document === "string") latest.document = answered.data.document;
      // What an export wrote, by where the dialog said to write it.
      const written: Record<string, string> = {};
      if (answered.ok === true && answered.data?.written === true && typeof answered.data.path === "string") {
        written[unplaced(answered.data.path) as string] = readFileSync(answered.data.path, "utf8");
      }
      calls.push({
        channel: call.channel,
        // As the case wrote it, `"$pipeline"` and all: the replay resolves it against its own answers.
        ...(call.payload === undefined ? {} : { payload: call.payload }),
        signedIn: signedIn.now,
        ...(call.machine === undefined ? {} : { machine: call.machine }),
        ...(call.files === undefined ? {} : { files: call.files }),
        now: NOW,
        result: unplaced(JSON.parse(JSON.stringify(result ?? null))),
        effects: JSON.parse(JSON.stringify(heard.effects)),
        pushes: JSON.parse(JSON.stringify(heard.pushes)),
        machineAsked: unplaced(asked),
        written,
      });
    }
  } finally {
    vi.useRealTimers();
    for (const stop of listening) stop();
  }
  return steadied({ what: recordedCase.what, tables, calls, after: snapshot(db) });
}

it("records what a pipeline's export, its import check and its import answer, write and push, as the Rust must", { timeout: 240_000 }, async () => {
  const cases: unknown[] = [];
  for (const recordedCase of CASES) cases.push(await record(handle.db, recordedCase));
  holdTo("ported-pipeline-transfer.json", { channels: CHANNELS, tables: TABLES, cases });
});
