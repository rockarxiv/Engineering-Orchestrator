import { LOCAL_PERSON_ID, type IpcChannel } from "@eo/core";
import { sql } from "drizzle-orm";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { afterAll, beforeAll, it, vi } from "vitest";
import type { Db, DbHandle } from "../db/client.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import { installPacks } from "../engine.js";
import { loadTemplateHistory } from "../gallery/history.js";
import { backfillPipelineOrigins } from "../gallery/origins.js";
import { forgetListed } from "../gallery/session.js";
import { applyTemplateUpdates } from "../gallery/templateUpdates.js";
import { createPipelineVersion } from "../db/repos/index.js";
import { exportPipeline } from "../modules/pipelineTransfer.js";
import { createSuggestionCommand } from "../ipc/suggestionCommands.js";
import type { EngineHandle } from "../ipc/domainCommands.js";
import { bridgePushChannels } from "../ipc/push.js";
import { clearHandlerRegistry, dispatchIpc } from "../ipc/registry.js";
import { observeShellEffects } from "../ipc/shellEffects.js";
import { fakePlatform } from "../testing/platform.js";
import type { ManagedDirectory } from "../managed/directory.js";
import type { ServerClient } from "../managed/serverClient.js";
import { holdTo } from "../testing/portedRecorder.js";
import { removeScratch } from "../testing/scratch.js";

/**
 * W8 C6 (rust/W8.md): the gallery's channels the core answers
 * (`rust/eo-core/src/core/channels/gallery/`), through the real handlers (`registerAllHandlers`,
 * `dispatchIpc`) with the clock stopped, the bundled templates this build ships, an index that
 * never answers, and the backends signed in each call says (`signedInBackends`, stubbed).
 *
 * Each case starts from the migrated database's own rows and what it arranges over them; each
 * call records its answer, its pushes and its shell effects, and each case its rows before and
 * after. Only what the core judges is recorded here: `gallery:openFirstItemChat` is handed back to
 * the backend whole, which the replay would refuse. A desktop signed in to an organisation is
 * recorded since W8 LE-2, its record a stand-in answering `people:list` as the case says.
 * A case may run the start's template passes first (B2), or file suggestions for
 * `suggestions:detail` to read (W8 LB-2), with the clock stopped, as the window finds the
 * installation.
 *
 * Ids the backend minted are renamed in order of first appearance (whole or inside a JSON
 * column), so the file is the same on every run. The replay is `apps/shell/tests/ported/gallery.rs`.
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

const PROJECT = id(0xa1);
const OTHER = id(0xa2);
const ADOPTING = id(0xa3);
const SYSTEM = "019fb8c6-de8d-7131-a72b-323288ec44ad";
const CONTENT = "content-draft-and-approve";
const SOFTWARE = "software-feature-to-merge";
const WEEKLY = "weekly-report";
/** A second implementer, which the person must choose between. */
const CHOSEN = id(0xb1);
const GALLERY = resolve(dirname(fileURLToPath(import.meta.url)), "../../../resources/gallery");
const GATED = "acme-gated-drafts";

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

const route = (fromStepId: string, resultKey: string, label: string, tone: string, target: string, position: number): Record<string, unknown> => ({ fromStepId, resultKey, label, tone, target, position });

const moduleOf = (slug: string, name: string, fields: Record<string, unknown>, code: string): Record<string, unknown> => ({
  slug,
  name,
  description: `${name}, as a module.`,
  code,
  manifest: { name, description: `${name}, as a module.`, inputs: {}, needs: { bin: [], env: [], network: false, item: false, comment: false, attach: false, create: false }, results: ["done", "failed"], ...fields },
  version: 1,
});

/**
 * A template the index serves that carries what the gallery used to hand back (W8 LB-2): a module
 * step with an input the form asks for, a module entry rule, and a brief on the person's step. Its
 * modules need a binary no machine has and a secret nobody set.
 */
const gatedDrafts = (): Record<string, unknown> => ({
  eoPipelineExport: 17,
  template: {
    slug: GATED,
    title: "Gated drafts",
    description: "A draft is written, announced and approved, once the gate lets it in.",
    version: "1.0",
    blanks: [
      { key: "keyPrefix", kind: "keyPrefix", label: "Draft prefix", help: "What drafts are numbered with.", required: true, default: "GAT", connector: null },
      { key: "notify.channel", kind: "stepInput", label: "Where it is announced", required: true, default: "#drafts" },
    ],
    openingQuestion: "What is the first draft?",
  },
  pipeline: { name: "Gated drafts", icon: null, entryStepId: "draft", entryRules: [{ kind: "module", module: "gate", timeoutMs: 5000, message: "a pass from the gate" }] },
  steps: [
    step("draft", 0, "Draft", "agent", { ownerRole: "drafter", entryAction: "draft" }),
    step("notify", 1, "Notify", "module", { entryAction: "notify" }),
    step("approve", 2, "Approve", "user", {
      results: [
        { key: "approved", label: "Approve", tone: "success", requiresComment: false },
        { key: "changes", label: "Send back", tone: "danger", requiresComment: true },
      ],
      brief: [{ show: "output", step: "draft" }, { show: "comment", kind: "approval" }],
    }),
    step("done", 3, "Done", "user", { isTerminal: true }),
  ],
  routes: [
    route("draft", "drafted", "Drafted", "success", "notify", 0),
    route("notify", "done", "Announced", "success", "approve", 1),
    route("notify", "failed", "Not announced", "danger", "user_attention", 2),
    route("approve", "approved", "Approve", "success", "done", 3),
    route("approve", "changes", "Send back", "danger", "draft", 4),
  ],
  boards: [],
  roles: [
    {
      slug: "drafter",
      prompt: "Draft what the item asks for.",
      actions: [{ action: "draft", description: "Drafts it.", results: [{ key: "drafted", label: "Drafted", meaning: "The draft is written." }] }],
    },
  ],
  itemTypes: [{ packSlug: "acme", slug: "draft", label: "Draft", plural: "Drafts", container: false, specShape: {} }],
  connectors: [],
  mcpServers: [],
  previewItem: { title: "A sample draft", type: "acme:draft", body: "What a draft looks like.", spec: {} },
  modules: [
    moduleOf(
      "notify",
      "Notify",
      { inputs: { channel: { type: "string" } }, needs: { bin: ["eo-lb2-no-such-binary"], env: ["EO_LB2_WEBHOOK"], network: true, item: false, comment: true, attach: false, create: false } },
      'export default async function (ctx) {\n  return { ok: true, result: "done", detail: "Announced in " + ctx.inputs.channel + "." };\n}\n',
    ),
    moduleOf("gate", "Gate", { entryCheck: true, results: ["pass", "refuse"] }, 'export default async function () {\n  return { ok: true, result: "pass", detail: "" };\n}\n'),
  ],
});
/** A folder that is there on any machine the recording is replayed on. */
const FOLDER = "/tmp";
const NOWHERE = "/eo-gallery-recording/nowhere";

/** Every table the channels read or write, parents first. */
const TABLES = [
  "app_settings",
  "people",
  "groups",
  "group_members",
  "projects",
  "item_types",
  "agents",
  "action_definitions",
  "action_settings",
  "connector_bindings",
  "mcp_servers",
  "agent_mcp_servers",
  "modules",
  "module_versions",
  "module_tests",
  "pipelines",
  "pipeline_steps",
  "step_routes",
  "pipeline_versions",
  "published_sections",
  "template_versions",
  "workspaces",
  "key_counters",
  "items",
  "item_extensions",
  "comments",
  "jobs",
] as const;

const CHANNELS: IpcChannel[] = [
  "gallery:list",
  "gallery:needs",
  "gallery:preview",
  "gallery:use",
  "gallery:attachWorkspace",
  "gallery:staffAssistant",
  "gallery:staffRole",
  "suggestions:detail",
];

/** A call: its channel and payload, and the backends signed in while it is answered (Claude unless it says). */
interface Call {
  channel: IpcChannel;
  payload?: unknown;
  signedIn?: string[];
}

interface Case {
  what: string;
  arrange: string[];
  /**
   * A desktop signed in to an organisation (W8 LE-2): what its record answers each `people:list`
   * with, in order. Signed in to none where absent.
   */
  organisation?: unknown[];
  /** What the gallery's index answers with while the case runs: unreachable where absent. */
  index?: unknown;
  /** What the start does before the window, after `arrange`, with the clock stopped: B2's template passes. */
  prepare?: (db: Db) => void;
  /** Or the calls read off the rows `prepare` left, for the ids it minted. */
  calls: Call[] | ((db: Db) => Call[]);
}

/** The start's template passes (`startMain`, B2): the origins backfilled and the seeded Delivery brought up to the bundled version. */
function startsTemplates(db: Db): void {
  const history = loadTemplateHistory(GALLERY);
  backfillPipelineOrigins(db, history);
  applyTemplateUpdates(db, history, { isTheRecord: false });
}

/**
 * Two suggestions on the record (W8 LB-2), filed as `suggestions:create` files them: Delivery,
 * which has a version to compare against, with a step renamed, a route relabelled and a brief
 * declared; and the gated drafts, carrying modules nobody here approved, for a pipeline the record
 * does not hold.
 */
function suggests(db: Db): void {
  createPipelineVersion(db, "default");
  const exported = exportPipeline(db, "default");
  if (!exported.ok) throw new Error(exported.reason);
  const document = structuredClone(exported.document) as unknown as { steps: Record<string, unknown>[]; routes: Record<string, unknown>[] };
  document.steps[0]!.name = "Triage first";
  document.steps[1]!.brief = [{ show: "output", step: document.steps[0]!.id }];
  document.routes[0]!.label = "Ready for it";
  for (const [pipelineId, pipelineName, basedOn, body] of [
    ["default", "Delivery", 1, document],
    ["gone", "Gated drafts", null, gatedDrafts()],
  ] as const) {
    const created = createSuggestionCommand(db, { pipelineId, pipelineName, basedOn, document: JSON.stringify(body, null, 2) } as never);
    if (created.itemId === null) throw new Error(created.problem ?? "no suggestion");
  }
}

/** `suggestions:detail` for each item there is, then for none. */
function detailsOf(db: Db): Call[] {
  const items = db.all<{ id: string }>(sql`SELECT id FROM items ORDER BY rowid`).map((row) => row.id);
  return [
    ...items.map((itemId) => ({ channel: "suggestions:detail" as const, payload: { itemId } })),
    { channel: "suggestions:detail", payload: { itemId: items[1] }, signedIn: [] },
    { channel: "suggestions:detail", payload: { itemId: "nope" } },
  ];
}

/** The start's passes, then the board the update made beside Delivery gone, so adopting Delivery makes it. */
function startsWithoutComments(db: Db): void {
  startsTemplates(db);
  db.run(sql`PRAGMA foreign_keys = OFF`);
  const board = "(SELECT id FROM pipelines WHERE name = 'Pull request comments')";
  for (const table of ["step_routes", "pipeline_steps", "pipeline_versions"]) db.run(sql.raw(`DELETE FROM "${table}" WHERE pipeline_id IN ${board}`));
  db.run(sql.raw(`DELETE FROM pipelines WHERE id IN ${board}`));
  db.run(sql`PRAGMA foreign_keys = ON`);
}

const project = (projectId: string, name: string, prefix: string, extra = ""): string =>
  `INSERT INTO projects (id, name, key_prefix, created_at, updated_at${extra === "" ? "" : ", adopting_at"}) VALUES ('${projectId}', '${name}', '${prefix}', 1, 1${extra === "" ? "" : `, ${extra}`})`;

const refusals = (channel: IpcChannel, payloads: unknown[]): Call[] => payloads.map((payload) => ({ channel, payload }));

/** Colleagues on the organisation's list, whom this database has no row for. */
const ANA = id(0xc1);
const BEN = id(0xc2);
const colleague = (personId: string, name: string): Record<string, unknown> => ({ id: personId, name, email: `${name.toLowerCase()}@example.com`, isAdmin: false, invitedAt: null, acceptedAt: 1, createdAt: 1 });
/** The record's answer to `people:list`. */
const listed = { ok: true, data: { people: [colleague(ANA, "Ana"), colleague(BEN, "Ben")], groups: [] } };
const offline = { ok: false, error: { code: "unreachable", message: "EO could not reach the server." } };
const using = (roleSlots: Record<string, string>): Call => ({ channel: "gallery:use", payload: { slug: CONTENT, answers: { folder: FOLDER, keyPrefix: "DOC" }, projectId: PROJECT, roleSlots } });

const CASES: Case[] = [
  {
    what: "a solo desktop adds Content draft and approve to its project, and staffs what the needs check says",
    arrange: [project(PROJECT, "Scenarios", "SC"), `INSERT INTO app_settings (key, value, updated_at) VALUES ('ui.activeProjectId', '"${PROJECT}"', 1)`],
    calls: [
      { channel: "gallery:use", payload: { slug: CONTENT, answers: { folder: FOLDER, keyPrefix: "DOC" }, projectId: PROJECT } },
      { channel: "gallery:needs", payload: { projectId: PROJECT, slug: CONTENT } },
      { channel: "gallery:needs", payload: { projectId: PROJECT, slug: CONTENT }, signedIn: [] },
      // The same template again: the project already has a pipeline of that name.
      { channel: "gallery:use", payload: { slug: CONTENT, answers: { folder: FOLDER, keyPrefix: "DOC" }, projectId: PROJECT } },
      { channel: "gallery:attachWorkspace", payload: { projectId: PROJECT, path: FOLDER, kind: "folder" } },
      { channel: "gallery:attachWorkspace", payload: { projectId: PROJECT, path: NOWHERE, kind: "folder" } },
      { channel: "gallery:attachWorkspace", payload: { projectId: PROJECT, path: NOWHERE, kind: "git" } },
      { channel: "gallery:attachWorkspace", payload: { projectId: id(0xaf), path: FOLDER, kind: "folder" } },
      { channel: "gallery:staffRole", payload: { slug: CONTENT, role: "writer", projectId: PROJECT }, signedIn: [] },
      { channel: "gallery:staffRole", payload: { slug: CONTENT, role: "writer", projectId: PROJECT } },
      { channel: "gallery:staffRole", payload: { slug: CONTENT, role: "writer", projectId: PROJECT, backend: "codex" }, signedIn: ["claude", "codex"] },
      { channel: "gallery:staffRole", payload: { slug: CONTENT, role: "editor" } },
      { channel: "gallery:staffAssistant", payload: { backend: "codex" } },
      { channel: "gallery:staffAssistant", payload: { backend: "claude" } },
      { channel: "gallery:staffAssistant", payload: { backend: "claude" } },
      { channel: "gallery:needs", payload: { projectId: PROJECT, slug: CONTENT } },
      { channel: "gallery:needs", payload: { projectId: id(0xaf), slug: CONTENT } },
      { channel: "gallery:needs", payload: { projectId: PROJECT, slug: CONTENT, token: "not-held" } },
      { channel: "gallery:needs", payload: { projectId: PROJECT, slug: "no-such-template" } },
      { channel: "gallery:use", payload: { slug: CONTENT, projectId: id(0xaf) } },
    ],
  },
  {
    what: "a fresh installation: the cards, a Preview, and Use this making a project of its own",
    arrange: [],
    calls: [
      { channel: "gallery:list" },
      { channel: "gallery:preview", payload: { slug: CONTENT } },
      // The second Preview finds the pipeline the first imported.
      { channel: "gallery:preview", payload: { slug: CONTENT } },
      { channel: "gallery:list" },
      { channel: "gallery:use", payload: { slug: CONTENT, answers: { folder: FOLDER, keyPrefix: "DOC" }, projectName: "Drafts" } },
      { channel: "gallery:list" },
      { channel: "gallery:needs", payload: { projectId: "$project", slug: CONTENT } },
      { channel: "gallery:staffRole", payload: { slug: CONTENT, role: "writer", projectId: "$project" } },
      { channel: "gallery:needs", payload: { projectId: "$project", slug: CONTENT } },
    ],
  },
  {
    what: "the project Use this goes on: a missing one, the Preview project, and a repository refused before anything is written",
    arrange: [project(PROJECT, "Scenarios", "SC"), project(OTHER, "Other", "OT"), project(ADOPTING, "Moving", "MV", "5")],
    calls: [
      { channel: "gallery:use", payload: { slug: CONTENT, answers: { folder: FOLDER }, projectId: id(0xaf) } },
      { channel: "gallery:preview", payload: { slug: CONTENT } },
      { channel: "gallery:use", payload: { slug: CONTENT, answers: { folder: FOLDER }, projectId: "$project" } },
      { channel: "gallery:use", payload: { slug: CONTENT, answers: { folder: NOWHERE }, projectId: OTHER } },
      { channel: "gallery:use", payload: { slug: CONTENT, answers: { folder: FOLDER }, projectId: OTHER, agents: { writer: SYSTEM } } },
      { channel: "gallery:attachWorkspace", payload: { projectId: ADOPTING, path: NOWHERE, kind: "git" } },
      { channel: "gallery:staffRole", payload: { slug: CONTENT, role: "writer" } },
    ],
  },
  {
    what: "first run, after the start's template passes: Use this adopts the seeded Delivery and the board its update made, after a Preview",
    arrange: [],
    prepare: startsTemplates,
    calls: [
      { channel: "gallery:preview", payload: { slug: WEEKLY } },
      // A kind's agent chosen that is not one of its candidates, refused before anything is written.
      { channel: "gallery:use", payload: { slug: SOFTWARE, answers: { keyPrefix: "ACME" }, roleSlots: {}, agents: { implementer: id(0xbad) } } },
      { channel: "gallery:use", payload: { slug: SOFTWARE, answers: { keyPrefix: "ACME" }, roleSlots: {} } },
      { channel: "gallery:list" },
      // Again: onto the project Use this made, which already has its Delivery.
      { channel: "gallery:use", payload: { slug: SOFTWARE, answers: { keyPrefix: "BETA" }, roleSlots: {}, projectName: "Beta" } },
    ],
  },
  {
    what: "first run with two implementers to choose between, and Delivery's other board missing: the choice asked, then laid on the adopted steps, and the board made by nobody",
    arrange: [`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, updated_at) VALUES ('${CHOSEN}', 'Second implementer', 'implementer', 'codex', NULL, 'Implement it.', '{}', 1, 1)`],
    prepare: startsWithoutComments,
    calls: [
      { channel: "gallery:use", payload: { slug: SOFTWARE, answers: { keyPrefix: "ACME" }, roleSlots: {} } },
      { channel: "gallery:use", payload: { slug: SOFTWARE, answers: { keyPrefix: "ACME" }, roleSlots: {}, agents: { implementer: CHOSEN } } },
    ],
  },
  {
    what: "a template off the index carrying modules, a module entry rule and a brief: its card, a Preview, Use this and the needs check",
    arrange: [project(PROJECT, "Scenarios", "SC"), `INSERT INTO app_settings (key, value, updated_at) VALUES ('ui.activeProjectId', '"${PROJECT}"', 1)`],
    index: { eoGalleryIndex: 1, templates: [{ source: "", pack: gatedDrafts() }] },
    calls: [
      { channel: "gallery:list" },
      // The module step's input is required.
      { channel: "gallery:use", payload: { slug: GATED, answers: { keyPrefix: "GAT", "notify.channel": "" }, projectId: PROJECT } },
      { channel: "gallery:use", payload: { slug: GATED, answers: { keyPrefix: "GAT", "notify.channel": "#launches" }, projectId: PROJECT } },
      { channel: "gallery:needs", payload: { projectId: PROJECT, slug: GATED } },
      { channel: "gallery:staffRole", payload: { slug: GATED, role: "drafter", projectId: PROJECT } },
      // Its modules are this installation's now, and the gallery offers no choice between theirs and these.
      { channel: "gallery:preview", payload: { slug: GATED } },
    ],
  },
  {
    what: "suggestions an admin reviews: one against the version Delivery is on, one for a pipeline the record does not hold, and an item that is no suggestion",
    arrange: [project(PROJECT, "Scenarios", "SC"), `INSERT INTO app_settings (key, value, updated_at) VALUES ('ui.activeProjectId', '"${PROJECT}"', 1)`],
    prepare: suggests,
    calls: detailsOf,
  },
  {
    what: "a desktop signed in to an organisation: its people offered, a colleague with no row here written with the install, and one taken back with a refusal",
    arrange: [project(PROJECT, "Scenarios", "SC"), `INSERT INTO app_settings (key, value, updated_at) VALUES ('ui.activeProjectId', '"${PROJECT}"', 1)`],
    organisation: [listed, listed, listed],
    calls: [
      { channel: "gallery:list" },
      using({ approve: ANA }),
      // The project has the pipeline now: refused, and Ben's row with it.
      using({ approve: BEN }),
    ],
  },
  {
    what: "signed in, but the organisation cannot be asked: the list it gave last, and a colleague neither names refused before anything is written",
    arrange: [
      project(PROJECT, "Scenarios", "SC"),
      `INSERT INTO app_settings (key, value, updated_at) VALUES ('ui.activeProjectId', '"${PROJECT}"', 1)`,
      `INSERT INTO app_settings (key, value, updated_at) VALUES ('managed.organisationPeople', '${JSON.stringify([{ id: ANA, name: "Ana" }, { id: BEN, name: "" }, { id: 7, name: "Seven" }, "nobody"])}', 1)`,
    ],
    organisation: [offline, offline, offline, offline],
    calls: [
      { channel: "gallery:list" },
      using({ approve: id(0xc9) }),
      using({ approve: ANA }),
      using({ approve: LOCAL_PERSON_ID }),
    ],
  },
  {
    what: "payloads the contract refuses",
    arrange: [],
    calls: [
      ...refusals("gallery:list", [{}, "x"]),
      ...refusals("gallery:preview", [undefined, {}, { slug: "" }, { slug: CONTENT, token: 7 }]),
      ...refusals("gallery:use", [undefined, { slug: CONTENT, answers: { folder: 7 } }, { slug: CONTENT, answers: "x" }, { slug: CONTENT, roleSlots: [] }, { slug: CONTENT, projectId: 7, projectName: 8 }]),
      ...refusals("gallery:needs", [{}, { projectId: 7, slug: "" }]),
      ...refusals("suggestions:detail", [undefined, {}, { itemId: 3 }]),
      ...refusals("gallery:staffRole", [{ slug: CONTENT }, { slug: CONTENT, role: "", backend: 7 }]),
      ...refusals("gallery:staffAssistant", [{}, { backend: "" }, "claude"]),
      ...refusals("gallery:attachWorkspace", [{ projectId: PROJECT, path: "", kind: "disk" }, { path: FOLDER }]),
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
/** The index the case being recorded serves. */
const served: { index: unknown } = { index: undefined };
/** The organisation the case being recorded is signed in to: its `people:list` answers still to give, or none. */
const signedInTo: { answers: unknown[] | null } = { answers: null };

/** `context.managed`: a client for the organisation the case signs in to, asked nothing but `people:list`. */
const managed: ManagedDirectory = {
  client: () =>
    signedInTo.answers === null
      ? null
      : ({
          request: async (channel: string) => {
            if (channel !== "people:list") throw new Error(`The organisation was asked ${channel}, which nothing here should ask.`);
            const answer = signedInTo.answers?.shift();
            if (answer === undefined) throw new Error("The organisation was asked people:list more often than the case says.");
            return structuredClone(answer);
          },
        } as unknown as ServerClient),
};
/** The migrated database's own rows, which every case starts from. */
let seeded: Record<string, Record<string, unknown>[]>;

beforeAll(async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  vi.spyOn(console, "warn").mockImplementation(() => {});
  // The index is unreachable but where a case serves one: otherwise the bundled set is the whole gallery.
  vi.stubGlobal("fetch", () => (served.index === undefined ? Promise.reject(new Error("offline")) : Promise.resolve({ ok: true, json: async () => structuredClone(served.index) })));
  handle = openMigratedTestDb();
  // The ids the migrations write themselves are the same in any database; one they mint is not.
  const twin = openMigratedTestDb();
  const elsewhere = new Set(JSON.stringify(snapshot(twin.db)).match(UUIDS) ?? []);
  twin.close();
  const migrated = new Set((JSON.stringify(snapshot(handle.db)).match(UUIDS) ?? []).filter((found) => elsewhere.has(found)));
  installPacks({ db: handle.db, eoMcpServerPath: "", runtimeRoot: "/nowhere", worktreeRoot: "/nowhere" });
  const platform = fakePlatform();
  userData = platform.userDataPath;
  const { registerAllHandlers } = await import("../ipc/handlers.js");
  registerAllHandlers(handle.db, engine, { platform, galleryDirectory: GALLERY, managed });
  seeded = startSteadied(snapshot(handle.db), migrated) as Record<string, Record<string, unknown>[]>;
});

afterAll(() => {
  vi.unstubAllGlobals();
  clearHandlerRegistry();
  handle.close();
  removeScratch(userData);
});

const UUIDS = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/g;

/**
 * Every id the backend minted renamed in order of first appearance, whole or inside a JSON
 * column: what the case wrote itself (`01900000-…`), the local person and the migration's own
 * rows keep theirs.
 */
function steadied<T>(recorded: T, kept: Set<string>): T {
  const names = new Map<string, string>();
  const name = (minted: string): string => {
    if (minted.startsWith(PREFIX) || minted === LOCAL_PERSON_ID || kept.has(minted)) return minted;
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

/**
 * The rows every case starts from, the same on every run: the time the database was opened at
 * (after the cases' own `NOW`) pinned to 1, and each id the start minted, which a second
 * migrated database does not hold, renamed in order of first appearance. Each case writes these rows back, so
 * the database holds what the recording says.
 */
function startSteadied(rows: Record<string, unknown[]>, migrated: Set<string>): Record<string, unknown[]> {
  const names = new Map<string, string>();
  const name = (minted: string): string => {
    if (migrated.has(minted) || minted === LOCAL_PERSON_ID) return minted;
    const named = names.get(minted) ?? `0000eeee-0000-7000-8000-${String(names.size + 1).padStart(12, "0")}`;
    names.set(minted, named);
    return named;
  };
  const steady = (value: unknown): unknown => {
    if (typeof value === "string") return value.replace(UUIDS, name);
    if (typeof value === "number") return value > NOW ? 1 : value;
    if (Array.isArray(value)) return value.map(steady);
    if (typeof value === "object" && value !== null && !(value instanceof Uint8Array)) return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, steady(item)]));
    return value;
  };
  return steady(rows) as Record<string, unknown[]>;
}

function snapshot(db: Db): Record<string, unknown[]> {
  return Object.fromEntries(TABLES.map((table) => [table, db.all(sql.raw(`SELECT * FROM "${table}" ORDER BY rowid`))]));
}

/** Every id the migration's rows name, which the recording keeps as they are. */
function migrationIds(): Set<string> {
  return new Set(JSON.stringify(seeded).match(UUIDS) ?? []);
}

/** `"$project"` in a payload: the project the case's last `gallery:use` or `gallery:preview` answered with. */
function resolved(payload: unknown, latest: string | null): unknown {
  if (payload === undefined) return undefined;
  return JSON.parse(JSON.stringify(payload).split('"$project"').join(JSON.stringify(latest)));
}

async function record(db: Db, recordedCase: Case): Promise<unknown> {
  forgetListed();
  served.index = recordedCase.index;
  signedInTo.answers = recordedCase.organisation === undefined ? null : structuredClone(recordedCase.organisation);
  db.run(sql`PRAGMA foreign_keys = OFF`);
  for (const table of [...TABLES].reverse()) db.run(sql.raw(`DELETE FROM "${table}"`));
  for (const table of TABLES) {
    for (const row of seeded[table] ?? []) {
      const columns = Object.keys(row);
      db.run(sql.raw(`INSERT INTO "${table}" (${columns.map((column) => `"${column}"`).join(", ")}) VALUES (${columns.map((column) => literal(row[column])).join(", ")})`));
    }
  }
  for (const statement of recordedCase.arrange) db.run(sql.raw(statement));
  db.run(sql`PRAGMA foreign_keys = ON`);
  if (recordedCase.prepare !== undefined) {
    vi.useFakeTimers({ toFake: ["Date"], now: NOW });
    try {
      recordedCase.prepare(db);
    } finally {
      vi.useRealTimers();
    }
  }
  const tables = snapshot(db);

  const heard: { effects: unknown[]; pushes: unknown[] } = { effects: [], pushes: [] };
  const listening = [
    observeShellEffects(db, new Set(), (effect) => heard.effects.push(effect)),
    bridgePushChannels({ send: (wireChannel, payload) => heard.pushes.push({ channel: wireChannel.replace(/^push:/, ""), payload }) }),
  ];

  const calls: unknown[] = [];
  let latest: string | null = null;
  let unasked: number;
  try {
    const listed = typeof recordedCase.calls === "function" ? recordedCase.calls(db) : recordedCase.calls;
    for (const call of listed) {
      heard.effects = [];
      heard.pushes = [];
      signedIn.now = call.signedIn ?? ["claude"];
      const payload = resolved(call.payload, latest);
      vi.useFakeTimers({ toFake: ["Date"], now: NOW });
      let result: unknown;
      try {
        result = await dispatchIpc(call.channel, payload === undefined ? undefined : structuredClone(payload));
      } finally {
        vi.useRealTimers();
      }
      const answered = result as { ok?: boolean; data?: { projectId?: unknown } };
      if (answered.ok === true && typeof answered.data?.projectId === "string") latest = answered.data.projectId;
      calls.push({
        channel: call.channel,
        // As the case wrote it, `"$project"` and all: the replay resolves it against its own answers.
        ...(call.payload === undefined ? {} : { payload: call.payload }),
        signedIn: signedIn.now,
        now: NOW,
        result: JSON.parse(JSON.stringify(result ?? null)),
        effects: JSON.parse(JSON.stringify(heard.effects)),
        pushes: JSON.parse(JSON.stringify(heard.pushes)),
      });
    }
  } finally {
    for (const stop of listening) stop();
    unasked = signedInTo.answers?.length ?? 0;
    signedInTo.answers = null;
  }
  if (unasked > 0) throw new Error(`${recordedCase.what}: the organisation was asked people:list ${unasked} times fewer than the case says.`);
  return steadied(
    {
      what: recordedCase.what,
      ...(recordedCase.index === undefined ? {} : { index: recordedCase.index }),
      ...(recordedCase.organisation === undefined ? {} : { organisation: recordedCase.organisation }),
      tables,
      calls,
      after: snapshot(db),
    },
    migrationIds(),
  );
}

/** A value as an SQL literal: text quoted, a number or null as itself. */
function literal(value: unknown): string {
  if (value === null || value === undefined) return "NULL";
  if (typeof value === "number" || typeof value === "bigint") return String(value);
  if (typeof value === "string") return `'${value.split("'").join("''")}'`;
  if (value instanceof Uint8Array) return `X'${Buffer.from(value).toString("hex")}'`;
  throw new Error(`A seeded value EO cannot write back: ${JSON.stringify(value)}`);
}

it("records what the gallery's channels answer, write and push, as the Rust must", async () => {
  const cases: unknown[] = [];
  for (const recordedCase of CASES) cases.push(await record(handle.db, recordedCase));
  holdTo("ported-gallery.json", { channels: CHANNELS, tables: TABLES, gallery: "apps/desktop/resources/gallery", cases });
});
