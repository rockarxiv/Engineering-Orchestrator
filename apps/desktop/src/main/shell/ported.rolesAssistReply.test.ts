// First: `trials/publishCard.ts` and `roles/moduleChangeProposals.ts` import back into the room,
// so the room has to be the module that loads them, for the recorder's wrappers (below) to be what
// it calls.
import {
  applyAssistModuleChange,
  assistDraftForPublish,
  assistDraftSlot,
  assistModuleCardReplaced,
  assistModuleCardSlug,
  assistModuleChangeCard,
  assistModuleChangeFor,
  assistTurnDraftAsPosted,
  isAssistDraftCard,
  isAssistModuleChangeCard,
  modulesWaitingReason,
  postAssistReply,
  readAssistDraft,
} from "../roles/assist.js";
import {
  assistCardBody,
  assistCardOf,
  assistCardRefusal,
  assistCardsOf,
  assistCardView,
  cardOutcome,
  fileCardOutcome,
  postAssistCards,
} from "../roles/assistCards.js";
import { AssistOutputSchema, LOCAL_PERSON_ID, ModuleManifestSchema, type AssistCard, type AssistWaitingModule, type Comment, type CustomModule, type Item, type Uuid } from "@eo/core";
import { sql } from "drizzle-orm";
import { afterAll, beforeAll, expect, it, vi } from "vitest";
import type { Db, DbHandle } from "../db/client.js";
import { onCommentPinned, onCommentPosted, onCommentsRemoved, onMentionSettled } from "../db/commentEvents.js";
import { getComment, getItem } from "../db/repos/index.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import { onTransitionApplied } from "../db/transitionEvents.js";
import { onPush } from "../ipc/push.js";
import { observeShellEffects } from "../ipc/shellEffects.js";
import { changeBaseOf } from "../roles/moduleChange.js";
import { threadOf } from "../roles/conversationThread.js";
import { holdTo, snapshot } from "../testing/portedRecorder.js";
import { askedOf, beginRecording, endRecording, steadied, type Answer, type Asked } from "../testing/unportedRecorder.js";

/**
 * W7c, roles — what an assistant's turn posts and the cards it leaves (rust/CORE.md, "W7 is
 * developed in four dark sub-steps"): `postAssistReply` and the module-change, module-card and
 * draft readers of `roles/assist.ts`, and `roles/assistCards.ts`, recorded function by function
 * for apps/shell/src/core/roles (`assist_reply.rs`, `assist_drafts.rs`, `assist_cards.rs`,
 * `assist_output.rs`). A recording of its own, as `ported.rolesBuild.test.ts` is; replayed by
 * `tests/ported/roles_assist_reply.rs`.
 *
 * Each case starts from the rows a migrated database is born with (the `discussions` pipeline and
 * its off-board `assist` step among them), adds its own with fixed ids and times, and calls one
 * function after another with the clock stopped. Each call's arguments, what it returned or threw,
 * what it announced on the write buses, what it pushed, and every question it asked of a function
 * that is not ported yet are recorded (`testing/unportedRecorder.ts`), and every row of every
 * table afterwards.
 *
 * What is asked rather than ported, each answered by the case where its rows would be awkward and
 * always where it writes, so the rows stay the rows: `discussion.ts`'s `renderProposal`;
 * `architect.ts`'s `renderDraft`, `validateDraft` and the publish helpers (`draftAgentBinder`,
 * and each `agentFor` the binder answers, `withoutDraftSettings`, `settledStepSettings`,
 * `publishedStepInputs`, `draftStepResults`, `draftStepBrief`, `settledTraversalLimit`); the
 * staging area (`moduleChangeProposals.ts`); the module catalog's writes (`saveModule`,
 * `addModuleTests`, `putModuleTests`, `deleteModuleTest`) and `moduleTestsWouldChange`, with
 * `saveProposedModules`' and `applyModuleChange`'s own transactions; `listModuleVersions`; the
 * pipeline reads with an organisation's or a version's rules in them (`listPipelines`,
 * `pipelineVersionByNumber`, `versionSnapshot`); `chatPipelineProjectId` and `activeProjectId`;
 * a project's workspaces (`projectWorkspaceList`, `getWorkspace`); the registry's
 * `builtinInputs`; the trial publish card (`readTrialPublish`); the item-type and job cards'
 * refusals and bodies; `getAttachment`; and the gallery's and divergence's reads
 * (`openUpdateConflict`, `heldByTheRecord`, `noUpdateConflict`, `isDiverged`,
 * `pipelineHasWebhookEntry`). The rest of what these read is ported and read from the rows.
 *
 * An argument that is an item or a comment is given by id and both sides read it (`getItem`,
 * `getComment`) just before the call; a `ConversationThread` is a flag, and both sides read the
 * conversation's thread before the call where it is set.
 */

const flags = vi.hoisted(() => ({ recording: false, answers: {} as Record<string, (...args: never[]) => unknown> }));

/** A module wrapped by the recorder, with only `names` of it asked. */
async function partly<T extends object>(module: T, names: readonly string[]): Promise<T> {
  const wrapped = (await import("../testing/unportedRecorder.js")).wrapModule(module) as Record<string, unknown>;
  return { ...module, ...Object.fromEntries(names.map((name) => [name, wrapped[name]])) } as T;
}

vi.mock("../roles/moduleChangeProposals.js", async (importOriginal) => (await import("../testing/unportedRecorder.js")).wrapModule(await importOriginal<object>()));
vi.mock("../roles/discussion.js", async (importOriginal) => partly(await importOriginal<object>(), ["renderProposal"]));
vi.mock("../roles/architect.js", async (importOriginal) => {
  const original = await importOriginal<typeof import("../roles/architect.js")>();
  const { askedOf: asked } = await import("../testing/unportedRecorder.js");
  const wrapped = await partly(original, [
    "validateDraft",
    "renderDraft",
    "withoutDraftSettings",
    "settledStepSettings",
    "publishedStepInputs",
    "draftStepResults",
    "draftStepBrief",
    "settledTraversalLimit",
  ]);
  return {
    ...wrapped,
    // A binder is a function, which JSON cannot hold: asked as `draftAgentBinder` (answering
    // nothing), and each step it is asked about as `agentFor`.
    draftAgentBinder: (db: Db, pipelineId: string) => {
      let bind: ReturnType<typeof original.draftAgentBinder> = () => null;
      const make = (id: string): undefined => {
        bind = original.draftAgentBinder(db, id);
        return undefined;
      };
      if (flags.recording) asked("draftAgentBinder", make)(pipelineId);
      else make(pipelineId);
      return (step: { type: string; agent: string | null }) => (flags.recording ? asked("agentFor", bind)(step) : bind(step));
    },
  };
});
vi.mock("@eo/core", async (importOriginal) => {
  const original = await importOriginal<typeof import("@eo/core")>();
  const { askedOf: asked } = await import("../testing/unportedRecorder.js");
  return {
    ...original,
    // The installation's registry, asked by `draftRefusal` alone: what a builtin declares.
    builtinInputs: (registry: Parameters<typeof original.builtinInputs>[0], action: string | null) => {
      const caller = new Error().stack?.split("\n")[2] ?? "";
      if (!flags.recording || !/\bdraftRefusal\b/.test(caller)) return original.builtinInputs(registry, action);
      const own = flags.answers["builtinInputs"] as ((action: string | null) => unknown) | undefined;
      return asked("builtinInputs", (name: string | null) => (own ? own(name) : original.builtinInputs(registry, name)))(action);
    },
  };
});
vi.mock("../db/repos/modulesRepo.js", async (importOriginal) => partly(await importOriginal<object>(), ["saveModule"]));
vi.mock("../db/repos/moduleTestsRepo.js", async (importOriginal) =>
  partly(await importOriginal<object>(), ["addModuleTests", "putModuleTests", "deleteModuleTest", "moduleTestsWouldChange"]),
);
vi.mock("../db/repos/moduleVersionsRepo.js", async (importOriginal) => partly(await importOriginal<object>(), ["listModuleVersions"]));
vi.mock("../db/repos/pipelineStepsRepo.js", async (importOriginal) => partly(await importOriginal<object>(), ["listPipelines"]));
vi.mock("../db/repos/pipelineVersionsRepo.js", async (importOriginal) => partly(await importOriginal<object>(), ["pipelineVersionByNumber", "versionSnapshot"]));
vi.mock("../db/repos/projectsRepo.js", async (importOriginal) => partly(await importOriginal<object>(), ["projectWorkspaceList"]));
vi.mock("../db/repos/workspacesRepo.js", async (importOriginal) => partly(await importOriginal<object>(), ["getWorkspace"]));
vi.mock("../db/repos/attachmentsRepo.js", async (importOriginal) => partly(await importOriginal<object>(), ["getAttachment"]));
vi.mock("../db/repos/divergenceRepo.js", async (importOriginal) => partly(await importOriginal<object>(), ["isDiverged"]));
vi.mock("../db/repos/jobsRepo.js", async (importOriginal) => partly(await importOriginal<object>(), ["pipelineHasWebhookEntry"]));
vi.mock("../db/repos/pipelineUpdateConflictsRepo.js", async (importOriginal) => partly(await importOriginal<object>(), ["openUpdateConflict"]));
vi.mock("../ipc/pipelineHome.js", async (importOriginal) => partly(await importOriginal<object>(), ["chatPipelineProjectId"]));
vi.mock("../ipc/repositoryCommands.js", async (importOriginal) => partly(await importOriginal<object>(), ["activeProjectId"]));
vi.mock("../gallery/templateUpdates.js", async (importOriginal) => partly(await importOriginal<object>(), ["heldByTheRecord"]));
vi.mock("../gallery/updateConflictDetail.js", async (importOriginal) => partly(await importOriginal<object>(), ["noUpdateConflict"]));
vi.mock("../trials/publishCard.js", async (importOriginal) => partly(await importOriginal<object>(), ["readTrialPublish"]));
vi.mock("../roles/itemTypeCards.js", async (importOriginal) => partly(await importOriginal<object>(), ["itemTypeCardRefusal", "itemTypeCardBody"]));
vi.mock("../roles/jobCards.js", async (importOriginal) => partly(await importOriginal<object>(), ["jobCardRefusal", "jobCardBody"]));

const NOW = 1_780_000_000_000;
const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;

const P1 = id(0x91);
const PIPE = id(0x51);
const OPS = id(0x52);
const PIPE_GONE = id(0x5f);
const CHAT = (n: number): string => id(0x1000 + n);
const COMMENT = (n: number): string => id(0x2000 + n);
const RUN = (n: number): string => id(0x4000 + n);
const MODULE = (n: number): string => id(0x7000 + n);
const CASE = (n: number): string => id(0x7100 + n);
const SYSTEM = id(0xe2);
const BUILDER = id(0xe3);
const PROPOSAL = id(0x7300);
const ATTACHMENT = id(0x7400);
const WORKSPACE = id(0x7500);
const MISSING = id(0xfff);

/** Every table the room reads or writes. */
const TABLES = [
  "app_settings",
  "people",
  "projects",
  "item_types",
  "agents",
  "pipelines",
  "pipeline_steps",
  "step_routes",
  "pipeline_versions",
  "key_counters",
  "items",
  "item_extensions",
  "transitions",
  "comments",
  "comment_mentions",
  "jira_comment_links",
  "runs",
  "run_events",
  "modules",
  "module_tests",
  "module_versions",
  "outbox",
  "cli_tools",
  "agent_cli_tools",
];

const CODE = 'export default async function run(ctx) {\n  return { ok: true, result: "green" };\n}\n';
const OTHER_CODE = 'export default async function run(ctx) {\n  return { ok: true, result: "red" };\n}\n';
const RAW_MANIFEST = {
  name: "Checks",
  description: "Reads a pull request's checks",
  results: ["green", "red"],
  needs: { network: true, bin: ["gh"], env: ["GH_TOKEN"] },
  inputs: { pr: { type: "number", description: "The pull request" } },
};
/** The manifest as a parsed proposal holds it, every default written in — which is what the catalog compares. */
const MANIFEST = ModuleManifestSchema.parse(RAW_MANIFEST);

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
  fired: unknown[];
  effects: unknown[];
  pushes: unknown[];
}

type Rows = ReturnType<typeof rows>;

function rows(db: Db) {
  const json = (value: unknown): string | null => (value === null ? null : JSON.stringify(value));
  return {
    base(): void {
      db.run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${LOCAL_PERSON_ID}, 'You', 1, 0)`);
      db.run(sql`INSERT INTO projects (id, name, key_prefix, managed_at, created_at, updated_at, archived_at) VALUES (${P1}, 'Shop', 'SHOP', NULL, 1, 1, NULL)`);
      for (const [typeId, project] of [
        [id(0x70), null],
        [id(0x71), P1],
      ] as const) {
        db.run(
          sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at)
              VALUES (${typeId}, ${project}, 'developer', 'feature', 'Feature', 'Features', 1, '{}', '{}', 1)`,
        );
      }
      db.run(sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, updated_at) VALUES (${SYSTEM}, 'System', 'system', 'test', 'm', 'x', '{}', 1, 0)`);
      db.run(sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, updated_at) VALUES (${BUILDER}, 'Builder', 'implementer', 'test', 'm', 'x', '{}', 1, 0)`);
      this.pipeline(PIPE, "Delivery");
      this.pipeline(OPS, "Ops", { webhookUnattended: 1 });
      this.pipeline(PIPE_GONE, "Gone", { archivedAt: 9 });
      this.step("dl_build", PIPE, 0, "Build", "agent", { agentId: BUILDER, entryAction: "implement", results: [{ key: "done", label: "Done" }] });
      this.step("dl_review", PIPE, 1, "Review", "user", { results: [{ key: "approve", label: "Ship it" }] });
      this.step("dl_done", PIPE, 2, "Done", "agent", { isTerminal: 1 });
      this.step("dl_park", PIPE, 3, "Parked", "user", { offBoard: 1 });
      this.step("dl_old", PIPE, 4, "Old", "user", { retiredVersion: 1 });
      this.step("ops_run", OPS, 0, "Run", "module", { entryAction: MODULE(1) });
      this.route("r1", PIPE, "dl_build", "done", "dl_review", 0, 3);
      this.route("r2", PIPE, "dl_review", "approve", "dl_done", 1, null);
      this.module(1, { approvedAt: 100 });
      this.module(2, { approvedAt: null, source: "architect", code: OTHER_CODE });
      this.module(3, { archivedAt: 9 });
      this.module(4, { approvedAt: null });
      this.module(5, { approvedAt: 30 });
      this.moduleTest(1, 1, "green when the checks pass", "export default async (h) => h.expect(1)", 50);
      this.moduleTest(2, 1, "red when a check fails", "export default async (h) => h.expect(2)", 60);
      this.moduleTest(3, 5, "a late case", "export default async (h) => h.expect(3)", 40);
      this.moduleTest(4, 2, "the only case", "export default async (h) => h.expect(4)", 5);
    },
    pipeline(pipelineId: string, name: string, fields: { archivedAt?: number; webhookUnattended?: number } = {}): void {
      db.run(
        sql`INSERT INTO pipelines (id, project_id, name, entry_step_id, created_at, updated_at, archived_at, webhook_unattended)
            VALUES (${pipelineId}, ${P1}, ${name}, NULL, 1, 1, ${fields.archivedAt ?? null}, ${fields.webhookUnattended ?? 0})`,
      );
    },
    step(
      stepId: string,
      pipelineId: string,
      position: number,
      name: string,
      type: string,
      fields: { agentId?: string; entryAction?: string; isTerminal?: number; offBoard?: number; retiredVersion?: number; results?: unknown } = {},
    ): void {
      db.run(
        sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, agent_id, entry_action, is_terminal, off_board, retired_version, results, inputs, timeout_ms)
            VALUES (${stepId}, ${pipelineId}, ${position}, ${name}, ${type}, ${fields.agentId ?? null}, ${fields.entryAction ?? null}, ${fields.isTerminal ?? 0},
                    ${fields.offBoard ?? 0}, ${fields.retiredVersion ?? null}, ${json(fields.results ?? [])}, ${type === "module" ? '{"pr":7}' : "{}"}, ${type === "module" ? 60000 : null})`,
      );
    },
    route(routeId: string, pipelineId: string, from: string, resultKey: string, target: string, position: number, traversalLimit: number | null): void {
      db.run(
        sql`INSERT INTO step_routes (id, pipeline_id, from_step_id, result_key, label, tone, target, position, traversal_limit)
            VALUES (${routeId}, ${pipelineId}, ${from}, ${resultKey}, ${resultKey}, 'info', ${target}, ${position}, ${traversalLimit})`,
      );
    },
    module(n: number, fields: { approvedAt?: number | null; archivedAt?: number | null; code?: string; source?: string; slug?: string } = {}): void {
      db.run(
        sql`INSERT INTO modules (id, slug, name, description, code, manifest, original_script, source, approved_at, created_at, updated_at, archived_at)
            VALUES (${MODULE(n)}, ${fields.slug ?? `mod-${n}`}, ${`Module ${n}`}, 'Reads checks', ${fields.code ?? CODE}, ${json(MANIFEST)}, NULL, ${fields.source ?? "user"},
                    ${fields.approvedAt === undefined ? 10 : fields.approvedAt}, 1, 1, ${fields.archivedAt ?? null})`,
      );
    },
    moduleTest(n: number, moduleN: number, description: string, source: string, at: number): void {
      db.run(sql`INSERT INTO module_tests (id, module_id, description, source, created_at, updated_at) VALUES (${CASE(n)}, ${MODULE(moduleN)}, ${description}, ${source}, ${at}, ${at})`);
    },
    chat(n: number, spec: unknown = null, fields: { archivedAt?: number | null } = {}): void {
      db.run(
        sql`INSERT INTO items (id, key, type_id, title, body, project_id, spec, pipeline_id, step_id, archived_at, created_at, updated_at)
            VALUES (${CHAT(n)}, ${`ASK-${100 + n}`}, ${id(0x71)}, 'Assistance', NULL, ${P1}, ${json(spec)},
                    'discussions', 'assist', ${fields.archivedAt ?? null}, ${20 + n}, ${20 + n})`,
      );
    },
    item(n: number, stepId: string, pipelineId = PIPE): void {
      db.run(
        sql`INSERT INTO items (id, key, type_id, title, body, project_id, spec, pipeline_id, step_id, archived_at, created_at, updated_at)
            VALUES (${id(0x3000 + n)}, ${`SHOP-${n}`}, ${id(0x71)}, 'Work', NULL, ${P1}, NULL, ${pipelineId}, ${stepId}, NULL, 1, 1)`,
      );
    },
    say(n: number, chatN: number, fields: { authorType?: string; runId?: string | null; kind?: string; body?: string; parentId?: string | null; at?: number } = {}): void {
      const authorType = fields.authorType ?? "agent";
      db.run(
        sql`INSERT INTO comments (id, item_id, author_type, author_id, run_id, parent_id, body, kind, options, attachments, pinned, pinned_at, created_at)
            VALUES (${COMMENT(n)}, ${CHAT(chatN)}, ${authorType}, ${authorType === "human" ? LOCAL_PERSON_ID : authorType === "agent" ? SYSTEM : null},
                    ${fields.runId ?? null}, ${fields.parentId ?? null}, ${fields.body ?? `Said ${n}`}, ${fields.kind ?? "decision"}, NULL, '[]', 0, NULL, ${fields.at ?? 30 + n})`,
      );
    },
    run(n: number, chatN: number, fields: { action?: string; result?: unknown; initiationId?: string | null } = {}): void {
      db.run(
        sql`INSERT INTO runs (id, item_id, agent_id, action, step_id, status, result, initiation_id, synced_seq, updated_at)
            VALUES (${RUN(n)}, ${CHAT(chatN)}, ${SYSTEM}, ${fields.action ?? "assist"}, 'assist', 'succeeded',
                    ${fields.result === undefined ? null : json(fields.result)}, ${fields.initiationId ?? null}, -1, 50)`,
      );
    },
    /** A turn's read of a pipeline's graph, answered (or not). */
    read(runN: number, seq: number, args: unknown, ok = true, tool = "mcp__eo_admin__pipeline_get"): void {
      const callId = `call-${runN}-${seq}`;
      db.run(sql`INSERT INTO run_events (run_id, seq, ts, type, payload) VALUES (${RUN(runN)}, ${seq}, ${60 + seq}, 'tool_call', ${json({ name: tool, callId, args })})`);
      db.run(sql`INSERT INTO run_events (run_id, seq, ts, type, payload) VALUES (${RUN(runN)}, ${seq + 1}, ${61 + seq}, 'tool_result', ${json({ callId, ok })})`);
    },
  };
}

// ── What a turn returns ─────────────────────────────────────────────

const QUESTION = { id: "q1", question: "Which board?", why: "Two would do.", options: ["Delivery", "Ops"] };
const STORY = (title: string) => ({ action: "new_story", title, body: "Do it.", understanding: "Because.", acceptance_criteria: ["It works"] });

/** A draft step as an architect turn writes one. */
const draftStep = (stepId: string, position: number, name: string, type: string, fields: Record<string, unknown> = {}) => ({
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
const draftRoute = (from: string, resultKey: string, target: string, fields: Record<string, unknown> = {}) => ({
  fromStepId: from,
  resultKey,
  label: resultKey,
  tone: "info",
  target,
  position: 0,
  ...fields,
});

/** Delivery as it stands, with a step added between Review and Done. */
const DELIVERY = (fields: Record<string, unknown> = {}) => ({
  rationale: "Adds a QA step.",
  entryStepId: "dl_build",
  removes: [],
  steps: [
    draftStep("dl_build", 0, "Build", "agent"),
    draftStep("dl_review", 1, "Review", "user"),
    draftStep("dl_qa", 2, "QA", "agent", { timeoutMs: 120000 }),
    draftStep("dl_done", 3, "Done", "agent", { isTerminal: true }),
  ],
  routes: [
    draftRoute("dl_build", "done", "dl_review"),
    draftRoute("dl_review", "approve", "dl_qa", { requiresComment: true }),
    draftRoute("dl_qa", "done", "dl_done", { traversalLimit: 2 }),
  ],
  ...fields,
});
const RELEASE = (fields: Record<string, unknown> = {}) => ({
  rationale: "A release pipeline.",
  entryStepId: "rel_build",
  removes: [],
  steps: [draftStep("rel_build", 0, "Build", "agent"), draftStep("rel_done", 1, "Done", "agent", { isTerminal: true })],
  routes: [draftRoute("rel_build", "done", "rel_done")],
  target: { newPipeline: "Release" },
  ...fields,
});

const TEST_CASES = [
  { description: "green when the checks pass", source: "export default async (h) => h.expect(1)" },
  { description: "red when a check fails", source: "export default async (h) => h.expect(2)" },
];
const proposed = (slug: string, fields: Record<string, unknown> = {}) => ({
  name: `Proposed ${slug}`,
  slug,
  description: "Checks a thing",
  code: CODE,
  manifest: RAW_MANIFEST,
  why: "No builtin does it.",
  tests: TEST_CASES,
  ...fields,
});

const reply = (fields: Record<string, unknown> = {}) => ({ message: "Here is what I found.", ...fields });

/** What the catalog's writes, the staging area and the slower reads answer, so the rows stay the rows. */
const ANSWERS: Record<string, Answer> = {
  saveModule: (input: { id?: string; slug: string; code: string }) =>
    input.slug === "refused" ? { ok: false, reason: "That slug is reserved." } : { ok: true, module: { id: input.id ?? MODULE(60), slug: input.slug, code: input.code, approvedAt: null } },
  addModuleTests: (moduleId: string, tests: { description: string; source: string }[]) =>
    tests.map((test, index) => ({ ok: true, test: { id: CASE(60 + index), moduleId, description: test.description, source: test.source, createdAt: 1, updatedAt: 1 } })),
  putModuleTests: (moduleId: string, tests: { description: string; source: string }[]) =>
    tests.map((test, index) => ({ ok: true, test: { id: CASE(70 + index), moduleId, description: test.description, source: test.source, createdAt: 1, updatedAt: 1 }, approvalWithdrawn: false })),
  deleteModuleTest: () => ({ moduleId: MODULE(1), approvalWithdrawn: true }),
  drawReferencedModuleChange: (proposalId: string) =>
    proposalId === PROPOSAL
      ? { ok: true, body: "**Proposed change** from the frozen proposal", base: { code: "c0de", manifest: "m4n1" }, module: { id: MODULE(1) }, proposal: { id: PROPOSAL } }
      : { ok: false, reason: "No frozen proposal has that id for this conversation." },
  resolveModuleChangeProposal: (proposalId: string) =>
    proposalId === PROPOSAL
      ? { ok: true, proposal: { id: PROPOSAL, change: { summary: "Frozen.", code: OTHER_CODE, manifest: null, moduleId: MODULE(1), tests: [], removeTests: [] } } }
      : { ok: false, reason: "That proposal was discarded." },
  renderProposal: (_conversation: unknown, proposal: { title: string }) =>
    proposal.title.startsWith("Bad") ? { ok: false, reason: `“${proposal.title}” cannot be built.` } : { ok: true, body: `**${proposal.title}** — a story.` },
  renderDraft: (pipelineId: string, output: { draft: { rationale: string } }, options: { newPipelineName?: string }) =>
    output.draft.rationale.startsWith("Bad")
      ? { ok: false, reason: "The validator refused it." }
      : { ok: true, body: `**Draft** for ${options.newPipelineName ?? (pipelineId || "a new pipeline")}: ${output.draft.rationale}` },
  validateDraft: () => [],
  chatPipelineProjectId: (projectId: string | null) => projectId ?? P1,
  activeProjectId: () => P1,
  listPipelines: () => [
    { id: PIPE, name: "Delivery" },
    { id: OPS, name: " ops " },
  ],
  pipelineVersionByNumber: (_pipelineId: string, number: number) => (number === 3 ? { id: "version-3", number } : number === 4 ? { id: "version-4", number } : undefined),
  versionSnapshot: (versionId: string) => (versionId === "version-3" ? { steps: [], routes: [] } : undefined),
  projectWorkspaceList: () => [{ id: WORKSPACE, name: "Shop repo" }],
  getWorkspace: (workspaceId: string) => (workspaceId === id(0x7501) ? { id: workspaceId, name: "Blog repo" } : undefined),
  moduleTestsWouldChange: () => true,
  listModuleVersions: (moduleId: string) => (moduleId === MODULE(4) ? [{ number: 1, approved: true }] : []),
  readTrialPublish: () => ({ ok: false, problem: "This conversation has no draft under test." }),
  itemTypeCardRefusal: () => null,
  itemTypeCardBody: () => "**Add** the item type Incident. **Card 1 of 2.** is not a heading here.",
  jobCardRefusal: () => "No card was offered: **Card 2 of 9.** that job runs on nothing.",
  jobCardBody: () => "**Delete** the job Nightly.",
  getAttachment: (attachmentId: string) => (attachmentId === ATTACHMENT ? { id: ATTACHMENT, itemId: CHAT(1), name: "delivery.eo.json" } : undefined),
  openUpdateConflict: () => undefined,
  heldByTheRecord: () => false,
  noUpdateConflict: () => '"Delivery" has no held template update: nothing is waiting to be resolved.',
  isDiverged: () => false,
  pipelineHasWebhookEntry: () => false,
  builtinInputs: (action: string | null) => (action === "post_comment" ? { body: { type: "string" } } : action === "bare" ? {} : null),
};

/** What a change card on module 1 was drawn against, as the rows hold it. */
const BASE_NOW = (): Record<string, unknown> =>
  changeBaseOf({ id: MODULE(1), code: CODE, manifest: MANIFEST } as unknown as CustomModule) as unknown as Record<string, unknown>;

const CHANGE = { summary: "Answer red.", code: OTHER_CODE, manifest: null, moduleId: MODULE(1) };

/** A chat whose run 1 answered `result`, its comments as `postAssistReply` posts them. */
function turn(r: Rows, result: unknown, said: { kind?: string; body?: string }[], fields: { spec?: unknown; chatN?: number; runN?: number; first?: number; at?: number } = {}): void {
  const chatN = fields.chatN ?? 1;
  const runN = fields.runN ?? 1;
  const first = fields.first ?? 1;
  r.run(runN, chatN, { result, initiationId: COMMENT(first - 1 + 200) });
  said.forEach((entry, index) =>
    r.say(first + index, chatN, { runId: RUN(runN), kind: entry.kind ?? "decision", body: entry.body ?? `Said ${first + index}`, at: (fields.at ?? 30) + first + index }),
  );
}

const CARDS: AssistCard[] = [
  { kind: "pipelineExport", pipelineId: PIPE },
  { kind: "pipelineDelete", pipelineId: MISSING },
  { kind: "stepSecret", stepId: "dl_build", name: "API_KEY", action: "set" },
  { kind: "stepVariable", stepId: "dl_build", name: "PATH", action: "set" },
  { kind: "stepVariable", stepId: "dl_old", name: "LEVEL", action: "clear" },
  { kind: "stepSecret", stepId: "dl_review", name: "9lives", action: "clear" },
  { kind: "trialPublish" },
  { kind: "itemTypeDelete", itemTypeId: id(0x71) },
  { kind: "jobDelete", jobId: id(0x7600) },
  { kind: "pipelineImport", attachmentId: ATTACHMENT },
  { kind: "pipelineImport", attachmentId: MISSING },
  { kind: "pipelineKeepMine", pipelineId: PIPE },
  { kind: "pipelineDiscardEdits", pipelineId: PIPE },
  { kind: "pipelineWebhookUnattended", pipelineId: PIPE, unattended: true },
  { kind: "pipelineWebhookUnattended", pipelineId: OPS, unattended: true },
  { kind: "pipelineWebhookUnattended", pipelineId: PIPE, unattended: false },
  { kind: "pipelineDelete", pipelineId: PIPE_GONE },
  { kind: "cliToolAdd", name: "jq", command: "jq", description: "JSON" },
] as unknown as AssistCard[];

const CASES: Case[] = [
  {
    what: "what Publish is waiting on, said for a surface that cannot list the modules",
    arrange: (r) => r.base(),
    calls: [
      { fn: "modulesWaitingReason", args: [[]] },
      { fn: "modulesWaitingReason", args: [[{ id: MODULE(4), slug: "mod-4", name: "Module 4", state: "unapproved" }]] },
      {
        fn: "modulesWaitingReason",
        args: [
          [
            { id: MODULE(4), slug: "mod-4", name: "Module 4", state: "unapproved" },
            { id: MODULE(2), slug: "mod-2", name: "Module 2", state: "unapproved" },
            { id: null, slug: "gone", name: "Gone", state: "gone" },
          ],
        ],
      },
      { fn: "modulesWaitingReason", args: [[{ id: null, slug: "a", name: "A", state: "gone" }, { id: null, slug: "b", name: "B", state: "gone" }]] },
    ],
  },

  // ── Posting a reply ───────────────────────────────────────────────
  {
    what: "a reply that cannot be read posts nothing; the message and the questions, the message under the run's initiating comment and the questions top-level",
    arrange: (r) => {
      r.base();
      r.chat(1);
      r.say(200, 1, { authorType: "human", kind: "note", body: "Which board should it go on?" });
      r.run(1, 1, { initiationId: COMMENT(200) });
    },
    answers: ANSWERS,
    calls: [
      { fn: "postAssistReply", args: [CHAT(1), SYSTEM, RUN(1), {}] },
      { fn: "postAssistReply", args: [CHAT(1), SYSTEM, RUN(1), { message: "" }] },
      { fn: "postAssistReply", args: [CHAT(1), SYSTEM, RUN(1), reply({ questions: [QUESTION, { ...QUESTION, id: "q2", question: "@user which?" }] })], at: 1 },
      { fn: "postAssistReply", args: [CHAT(1), SYSTEM, MISSING, reply()], at: 2 },
    ],
  },
  {
    what: "work proposals in order, an unbuildable one as a rejection; cards alone, one offered and one refused",
    arrange: (r) => {
      r.base();
      r.chat(1);
      r.run(1, 1);
    },
    answers: ANSWERS,
    calls: [
      { fn: "postAssistReply", args: [CHAT(1), SYSTEM, RUN(1), reply({ proposals: [STORY("Add QA"), STORY("Bad idea")] })] },
      { fn: "postAssistReply", args: [CHAT(1), SYSTEM, RUN(1), reply({ cards: [{ kind: "pipelineExport", pipelineId: PIPE }] })], at: 1 },
      { fn: "postAssistReply", args: [CHAT(1), SYSTEM, RUN(1), reply({ card: { kind: "pipelineDelete", pipelineId: MISSING } })], at: 2 },
    ],
  },
  {
    what: "a reply's several cards: every refusal in one rejection, then the offered ones in one comment, each headed with its place and with headings in their words escaped",
    arrange: (r) => {
      r.base();
      r.chat(1);
      r.run(1, 1);
    },
    answers: ANSWERS,
    calls: [
      { fn: "postAssistReply", args: [CHAT(1), SYSTEM, RUN(1), reply({ cards: CARDS })] },
      { fn: "postAssistCards", args: [CHAT(1), SYSTEM, RUN(1), null, []], at: 1 },
      { fn: "postAssistCards", args: [CHAT(1), SYSTEM, RUN(1), COMMENT(9), [CARDS[1], CARDS[3]]], at: 2 },
      {
        fn: "postAssistCards",
        args: [CHAT(1), SYSTEM, RUN(1), null, [CARDS[0], CARDS[11]]],
        at: 3,
        answers: { openUpdateConflict: () => ({ fromVersion: "1.0.0", toVersion: "1.1.0" }) },
      },
      { fn: "postAssistCards", args: [CHAT(1), SYSTEM, RUN(1), null, [CARDS[6]]], at: 4, answers: { readTrialPublish: () => ({ ok: true, view: { problem: null } }) } },
    ],
  },
  {
    what: "a change to a module that exists: the card with what it was drawn against recorded under its id, or the rejection; one from a frozen proposal",
    arrange: (r) => {
      r.base();
      r.chat(1, { assist: { boards: [], moduleChanges: { old: { moduleId: MODULE(2) } } }, kept: 1 });
      r.run(1, 1);
    },
    answers: ANSWERS,
    calls: [
      { fn: "postAssistReply", args: [CHAT(1), SYSTEM, RUN(1), reply({ change: CHANGE })] },
      { fn: "postAssistReply", args: [CHAT(1), SYSTEM, RUN(1), reply({ change: { ...CHANGE, moduleId: MISSING } })], at: 1 },
      { fn: "postAssistReply", args: [CHAT(1), SYSTEM, RUN(1), reply({ change: { ...CHANGE, code: CODE } })], at: 2 },
      { fn: "postAssistReply", args: [CHAT(1), SYSTEM, RUN(1), reply({ change: { ...CHANGE, removeTests: [CASE(2)], tests: [{ description: "new", source: "x" }] } })], at: 3 },
      { fn: "postAssistReply", args: [CHAT(1), SYSTEM, RUN(1), reply({ changeProposalId: PROPOSAL })], at: 4 },
      { fn: "postAssistReply", args: [CHAT(1), SYSTEM, RUN(1), reply({ changeProposalId: MISSING })], at: 5 },
    ],
  },
  {
    what: "modules on their own: saved and a card each; refused over a deleted module's slug, a different module's code, missing or unrun cases, or a refused save",
    arrange: (r) => {
      r.base();
      r.chat(1);
      r.run(1, 1);
    },
    answers: ANSWERS,
    calls: [
      { fn: "postAssistReply", args: [CHAT(1), SYSTEM, RUN(1), reply({ modules: [proposed("fresh"), proposed("mod-2", { manifest: { ...RAW_MANIFEST, needs: { bin: [], env: [] } } })] })] },
      { fn: "postAssistReply", args: [CHAT(1), SYSTEM, RUN(1), reply({ modules: [proposed("mod-3")] })], at: 1 },
      { fn: "postAssistReply", args: [CHAT(1), SYSTEM, RUN(1), reply({ modules: [proposed("mod-4", { code: OTHER_CODE })] })], at: 2 },
      { fn: "postAssistReply", args: [CHAT(1), SYSTEM, RUN(1), reply({ modules: [proposed("mod-1", { tests: [...TEST_CASES, { description: "new one", source: "x" }] })] })], at: 3 },
      {
        fn: "postAssistReply",
        args: [CHAT(1), SYSTEM, RUN(1), reply({ modules: [proposed("mod-5", { tests: [{ description: "a late case", source: "export default async (h) => h.expect(3)" }] })] })],
        at: 4,
      },
      { fn: "postAssistReply", args: [CHAT(1), SYSTEM, RUN(1), reply({ modules: [proposed("mod-1")] })], at: 5 },
      { fn: "postAssistReply", args: [CHAT(1), SYSTEM, RUN(1), reply({ modules: [proposed("refused")] })], at: 6 },
      { fn: "postAssistReply", args: [CHAT(1), SYSTEM, RUN(1), reply({ modules: [proposed("mod-2", { code: OTHER_CODE, manifest: MANIFEST })] })], at: 7, answers: { moduleTestsWouldChange: () => false } },
    ],
  },
  {
    what: "a draft for a new pipeline: offered, or refused for a name or step ids the project has, a version it cannot restore, or a step on a stranger's workspace",
    arrange: (r) => {
      r.base();
      r.chat(1);
      r.run(1, 1);
    },
    answers: ANSWERS,
    calls: [
      { fn: "postAssistReply", args: [CHAT(1), SYSTEM, RUN(1), reply({ draft: RELEASE() })] },
      { fn: "postAssistReply", args: [CHAT(1), SYSTEM, RUN(1), reply({ draft: RELEASE({ target: { newPipeline: " OPS" } }) })], at: 1 },
      { fn: "postAssistReply", args: [CHAT(1), SYSTEM, RUN(1), reply({ draft: RELEASE({ steps: [draftStep("dl_build", 0, "Build", "agent"), draftStep("dl_done", 1, "Done", "agent")] }) })], at: 2 },
      { fn: "postAssistReply", args: [CHAT(1), SYSTEM, RUN(1), reply({ draft: RELEASE({ restoredFrom: 2 }) })], at: 3 },
      {
        fn: "postAssistReply",
        args: [CHAT(1), SYSTEM, RUN(1), reply({ draft: RELEASE({ steps: [draftStep("rel_build", 0, "Build", "agent", { workspaceId: id(0x7501) }), draftStep("rel_done", 1, "Done", "agent", { workspaceId: "none" })] }) })],
        at: 4,
      },
      {
        fn: "postAssistReply",
        args: [CHAT(1), SYSTEM, RUN(1), reply({ draft: RELEASE({ steps: [draftStep("rel_build", 0, "Build", "agent", { workspaceId: id(0x7502) }), draftStep("rel_done", 1, "Done", "agent")] }) })],
        at: 5,
      },
      { fn: "postAssistReply", args: [CHAT(1), SYSTEM, RUN(1), reply({ draft: RELEASE({ rationale: "Bad graph." }) })], at: 6 },
      { fn: "postAssistReply", args: [CHAT(1), SYSTEM, RUN(1), reply({ draft: RELEASE(), modules: [proposed("fresh")], actions: [] })], at: 7 },
      { fn: "postAssistReply", args: [CHAT(1), SYSTEM, RUN(1), reply({ draft: RELEASE(), modules: [proposed("refused")] })], at: 8 },
    ],
  },
  {
    what: "a draft over an existing board: none named and none asked from, a target deleted or never there, a turn that read nothing, another board or the screen",
    arrange: (r) => {
      r.base();
      r.item(1, "dl_review");
      r.item(2, "dl_review");
      r.item(3, "dl_done");
      r.chat(1);
      r.chat(2, { assist: { boards: [{ from: COMMENT(200), pipelineId: PIPE }] } });
      r.say(201, 2, { authorType: "human", kind: "note", body: "Add a QA step." });
      r.run(1, 1);
      r.run(2, 2, { initiationId: COMMENT(201) });
      r.run(3, 2, { initiationId: COMMENT(201) });
      r.read(3, 1, { pipelineId: OPS });
      r.run(4, 2, { initiationId: COMMENT(201) });
      r.read(4, 1, {}, true, "mcp__eo_admin__view_current");
      r.read(4, 3, { pipelineId: PIPE }, false);
    },
    answers: ANSWERS,
    calls: [
      { fn: "postAssistReply", args: [CHAT(1), SYSTEM, RUN(1), reply({ draft: DELIVERY() })] },
      { fn: "postAssistReply", args: [CHAT(1), SYSTEM, RUN(1), reply({ draft: DELIVERY({ target: { pipelineId: PIPE_GONE } }) })], at: 1 },
      { fn: "postAssistReply", args: [CHAT(1), SYSTEM, RUN(1), reply({ draft: DELIVERY({ target: { pipelineId: MISSING } }) })], at: 2 },
      { fn: "postAssistReply", args: [CHAT(2), SYSTEM, RUN(2), reply({ draft: DELIVERY() })], at: 3 },
      { fn: "postAssistReply", args: [CHAT(2), SYSTEM, RUN(2), reply({ draft: DELIVERY({ steps: [draftStep("dl_build", 0, "Build", "agent")], routes: [] }) })], at: 4 },
      { fn: "postAssistReply", args: [CHAT(2), SYSTEM, RUN(3), reply({ draft: DELIVERY() })], at: 5 },
      { fn: "postAssistReply", args: [CHAT(2), SYSTEM, RUN(4), reply({ draft: DELIVERY() })], at: 6 },
    ],
  },
  {
    what: "a draft over a board this turn read: offered with an alternative refused in its place, or refused for a rename to a name taken, a branch needing a reason out of an agent step, inputs nothing declares, a version not kept",
    arrange: (r) => {
      r.base();
      r.chat(1);
      r.run(1, 1);
      r.read(1, 1, { pipelineId: PIPE });
    },
    answers: ANSWERS,
    calls: [
      {
        fn: "postAssistReply",
        args: [CHAT(1), SYSTEM, RUN(1), reply({ draft: DELIVERY({ target: { pipelineId: PIPE } }), alternatives: [DELIVERY({ target: { pipelineId: PIPE }, rationale: "Bad alternative." })] })],
      },
      {
        fn: "postAssistReply",
        args: [CHAT(1), SYSTEM, RUN(1), reply({ draft: DELIVERY({ target: { pipelineId: PIPE } }), cards: [{ kind: "pipelineKeepMine", pipelineId: PIPE }] })],
        at: 1,
      },
      { fn: "postAssistReply", args: [CHAT(1), SYSTEM, RUN(1), reply({ draft: DELIVERY({ target: { pipelineId: PIPE }, name: "OPS " }) })], at: 2 },
      { fn: "postAssistReply", args: [CHAT(1), SYSTEM, RUN(1), reply({ draft: DELIVERY({ target: { pipelineId: PIPE }, name: "Delivery" }) })], at: 3 },
      {
        fn: "postAssistReply",
        args: [CHAT(1), SYSTEM, RUN(1), reply({ draft: DELIVERY({ target: { pipelineId: PIPE }, routes: [draftRoute("dl_build", "done", "dl_review", { requiresComment: true })] }) })],
        at: 4,
      },
      { fn: "postAssistReply", args: [CHAT(1), SYSTEM, RUN(1), reply({ draft: DELIVERY({ target: { pipelineId: PIPE }, restoredFrom: 4 }) })], at: 5 },
      { fn: "postAssistReply", args: [CHAT(1), SYSTEM, RUN(1), reply({ draft: DELIVERY({ target: { pipelineId: PIPE }, restoredFrom: 3 }) })], at: 6 },
      {
        fn: "postAssistReply",
        args: [
          CHAT(1),
          SYSTEM,
          RUN(1),
          reply({
            draft: DELIVERY({
              target: { pipelineId: PIPE },
              steps: [
                draftStep("dl_build", 0, "Build", "agent"),
                draftStep("dl_post", 1, "Post", "builtin", { entryAction: "post_comment", agent: null, inputs: { body: "hi", 2: "x", tone: "y", constructor: "z" } }),
              ],
              routes: [],
            }),
          }),
        ],
        at: 7,
      },
      {
        fn: "postAssistReply",
        args: [CHAT(1), SYSTEM, RUN(1), reply({ draft: DELIVERY({ target: { pipelineId: PIPE }, steps: [draftStep("dl_post", 0, "Post", "builtin", { entryAction: "bare", agent: null, inputs: { a: 1 } })], routes: [] }) })],
        at: 8,
      },
      {
        fn: "postAssistReply",
        args: [CHAT(1), SYSTEM, RUN(1), reply({ draft: DELIVERY({ target: { pipelineId: PIPE }, steps: [draftStep("dl_post", 0, "Post", "builtin", { entryAction: "unknown", agent: null, inputs: { a: 1 } })], routes: [] }) })],
        at: 9,
      },
      {
        fn: "postAssistReply",
        args: [CHAT(1), SYSTEM, RUN(1), reply({ draft: DELIVERY({ target: { pipelineId: PIPE }, steps: [draftStep("dl_build", 0, "Build", "agent", { inputs: { a: 1 } })], routes: [] }) })],
        at: 10,
      },
      {
        fn: "postAssistReply",
        args: [
          CHAT(1),
          SYSTEM,
          RUN(1),
          reply({
            draft: DELIVERY({ target: { pipelineId: PIPE }, steps: [draftStep("dl_check", 0, "Check", "module", { entryAction: "fresh", agent: null, inputs: { pr: 1, branch: "main" } })], routes: [] }),
            modules: [proposed("fresh")],
          }),
        ],
        at: 11,
      },
      {
        fn: "postAssistReply",
        args: [CHAT(1), SYSTEM, RUN(1), reply({ draft: DELIVERY({ target: { pipelineId: PIPE }, steps: [draftStep("dl_check", 0, "Check", "module", { entryAction: MODULE(1), agent: null, inputs: { pr: 1 } })], routes: [] }) })],
        at: 12,
      },
    ],
  },

  // ── A change card, read back and applied ──────────────────────────
  {
    what: "a change card: found by its record and its run, what the panel draws, and Apply; a card from a frozen proposal; cards that are not change cards",
    arrange: (r) => {
      r.base();
      r.chat(1, {
        assist: {
          moduleChanges: {
            [COMMENT(2)]: { moduleId: MODULE(1), ...BASE_NOW() },
            [COMMENT(5)]: { moduleId: MODULE(1), proposalId: PROPOSAL, ...BASE_NOW() },
            [COMMENT(8)]: { moduleId: MODULE(2), ...BASE_NOW() },
            [COMMENT(11)]: { moduleId: "" },
          },
        },
      });
      turn(r, reply({ change: CHANGE }), [{ kind: "note" }, {}]);
      r.say(3, 1, { authorType: "human", kind: "approval", parentId: COMMENT(2), body: "Applied." });
      turn(r, reply({ changeProposalId: PROPOSAL }), [{ kind: "note" }, {}], { runN: 2, first: 4 });
      turn(r, reply({ change: CHANGE }), [{ kind: "note" }, {}], { runN: 3, first: 7 });
      turn(r, reply({ change: CHANGE }), [{ kind: "note" }, {}], { runN: 4, first: 10 });
    },
    answers: ANSWERS,
    calls: [
      { fn: "assistModuleChangeFor", args: [CHAT(1), COMMENT(2)] },
      { fn: "assistModuleChangeFor", args: [CHAT(1), COMMENT(5)] },
      { fn: "assistModuleChangeFor", args: [CHAT(1), COMMENT(8)] },
      { fn: "assistModuleChangeFor", args: [CHAT(1), COMMENT(11)] },
      { fn: "assistModuleChangeFor", args: [CHAT(1), COMMENT(1)] },
      { fn: "assistModuleChangeFor", args: [CHAT(1), MISSING] },
      { fn: "isAssistModuleChangeCard", args: [CHAT(1), COMMENT(2), true] },
      { fn: "isAssistModuleChangeCard", args: [CHAT(1), COMMENT(5), false] },
      { fn: "isAssistModuleChangeCard", args: [CHAT(1), COMMENT(8), true] },
      { fn: "assistModuleChangeCard", args: [CHAT(1), COMMENT(2), true] },
      { fn: "assistModuleChangeCard", args: [CHAT(1), COMMENT(2), false] },
      { fn: "assistModuleChangeCard", args: [CHAT(1), COMMENT(5), true] },
      { fn: "assistModuleChangeCard", args: [CHAT(1), COMMENT(1), true] },
      { fn: "assistModuleChangeCard", args: [CHAT(1), COMMENT(5), false], answers: { resolveModuleChangeProposal: () => ({ ok: false, reason: "Discarded." }) } },
      { fn: "applyAssistModuleChange", args: [CHAT(1), COMMENT(1)] },
      { fn: "applyAssistModuleChange", args: [CHAT(1), COMMENT(2)] },
      { fn: "applyAssistModuleChange", args: [CHAT(1), COMMENT(5)] },
    ],
  },
  {
    what: "Apply on a change card whose module has since gone or been deleted",
    arrange: (r) => {
      r.base();
      r.chat(1, { assist: { moduleChanges: { [COMMENT(2)]: { moduleId: MODULE(3) }, [COMMENT(4)]: { moduleId: MISSING } } } });
      turn(r, reply({ change: { ...CHANGE, moduleId: MODULE(3) } }), [{ kind: "note" }, {}]);
      turn(r, reply({ change: { ...CHANGE, moduleId: MISSING } }), [{ kind: "note" }, {}], { runN: 2, first: 3 });
    },
    answers: ANSWERS,
    calls: [
      { fn: "applyAssistModuleChange", args: [CHAT(1), COMMENT(2)] },
      { fn: "applyAssistModuleChange", args: [CHAT(1), COMMENT(4)] },
      { fn: "assistModuleChangeCard", args: [CHAT(1), COMMENT(2), true] },
    ],
  },

  // ── Module cards ──────────────────────────────────────────────────
  {
    what: "a module card is its place among the last comments of its run; replaced by a later card here, by an edit elsewhere, or by a correction in another chat",
    arrange: (r) => {
      r.base();
      r.module(10, { slug: "fresh", approvedAt: null, source: "architect" });
      r.module(11, { slug: "kept", approvedAt: null, source: "architect" });
      r.module(12, { slug: "edited", approvedAt: null, source: "architect", code: OTHER_CODE });
      r.moduleTest(10, 10, "green when the checks pass", "export default async (h) => h.expect(1)", 5);
      r.moduleTest(11, 10, "red when a check fails", "export default async (h) => h.expect(2)", 5);
      r.moduleTest(12, 11, "only this", "y", 5);
      r.chat(1);
      r.chat(2);
      turn(r, reply({ modules: [proposed("fresh"), proposed("kept"), proposed("edited")] }), [{ kind: "note" }, {}, {}, {}]);
      turn(r, reply({ modules: [proposed("fresh", { code: OTHER_CODE })] }), [{ kind: "note" }, {}], { runN: 2, first: 5 });
      turn(r, reply({ modules: [proposed("kept")] }), [{ kind: "note" }, { kind: "rejection" }], { runN: 3, first: 7 });
      turn(r, reply({ draft: RELEASE(), modules: [proposed("kept", { tests: [{ description: "only this", source: "z" }] })] }), [{ kind: "note" }, {}], { chatN: 2, runN: 4, first: 9 });
      turn(r, reply({ modules: [proposed("kept", { tests: [{ description: "only this", source: "y" }] })] }), [{ kind: "note" }, {}], { chatN: 2, runN: 5, first: 11, at: 10 });
    },
    answers: ANSWERS,
    calls: [
      { fn: "assistModuleCardSlug", args: [CHAT(1), COMMENT(2), true] },
      { fn: "assistModuleCardSlug", args: [CHAT(1), COMMENT(3), false] },
      { fn: "assistModuleCardSlug", args: [CHAT(1), COMMENT(4), true] },
      { fn: "assistModuleCardSlug", args: [CHAT(1), COMMENT(1), true] },
      { fn: "assistModuleCardSlug", args: [CHAT(1), COMMENT(8), true] },
      { fn: "assistModuleCardSlug", args: [CHAT(2), COMMENT(10), true] },
      { fn: "assistModuleCardReplaced", args: [CHAT(1), COMMENT(2), true] },
      { fn: "assistModuleCardReplaced", args: [CHAT(1), COMMENT(3), false] },
      { fn: "assistModuleCardReplaced", args: [CHAT(1), COMMENT(4), true] },
      { fn: "assistModuleCardReplaced", args: [CHAT(1), COMMENT(6), true] },
      { fn: "assistModuleCardReplaced", args: [CHAT(2), COMMENT(12), false] },
      { fn: "assistModuleCardReplaced", args: [CHAT(1), COMMENT(1), true] },
    ],
  },

  // ── Draft cards, read back and published ─────────────────────────
  {
    what: "which card is which draft; read for Publish and published as the graph pipeline:save takes, waiting on unapproved and deleted modules",
    arrange: (r) => {
      r.base();
      r.module(10, { slug: "fresh", approvedAt: null, source: "architect" });
      r.moduleTest(10, 10, "green when the checks pass", "export default async (h) => h.expect(1)", 5);
      r.moduleTest(11, 10, "red when a check fails", "export default async (h) => h.expect(2)", 5);
      r.chat(1);
      turn(
        r,
        reply({
          draft: DELIVERY({
            target: { pipelineId: PIPE },
            name: "Delivery v2",
            icon: "workflow",
            entryRules: [],
            steps: [
              draftStep("dl_build", 0, "Build", "agent", { timeoutMs: 600000 }),
              draftStep("dl_review", 1, "Review", "user", { brief: [] }),
              draftStep("dl_check", 2, "Check", "module", { entryAction: "fresh", agent: null }),
              draftStep("dl_lint", 3, "Lint", "module", { entryAction: MODULE(4), agent: null }),
              draftStep("dl_scan", 4, "Scan", "module", { entryAction: MODULE(2), agent: null }),
              draftStep("dl_done", 5, "Done", "agent", { isTerminal: true }),
            ],
          }),
          modules: [proposed("fresh"), proposed("vanished")],
          actions: [{ role: "implementer", action: "qa", description: "Checks it.", results: [{ key: "pass", label: "Pass" }, { key: "fail" }], fields: [{ name: "notes", type: "string", description: " Notes ", required: true }] }],
        }),
        [{ kind: "note" }, {}],
      );
      r.read(1, 1, { pipelineId: PIPE });
      turn(r, reply({ draft: RELEASE(), alternatives: [RELEASE({ rationale: "Another." })], cards: [{ kind: "pipelineKeepMine", pipelineId: PIPE }] }), [{ kind: "note" }, {}, { kind: "rejection" }, {}], {
        runN: 2,
        first: 3,
      });
      turn(r, reply({ proposals: [STORY("Add QA")] }), [{ kind: "note" }, {}], { runN: 3, first: 7 });
      turn(r, reply(), [{ kind: "note" }, {}], { runN: 4, first: 9 });
      r.run(5, 1, { result: { parsed: "not an answer" } });
      r.say(11, 1, { runId: RUN(5) });
    },
    answers: ANSWERS,
    calls: [
      { fn: "isAssistDraftCard", args: [CHAT(1), COMMENT(2), true] },
      { fn: "isAssistDraftCard", args: [CHAT(1), COMMENT(2), false] },
      { fn: "isAssistDraftCard", args: [CHAT(1), COMMENT(1), true] },
      { fn: "isAssistDraftCard", args: [CHAT(1), COMMENT(8), true] },
      { fn: "isAssistDraftCard", args: [CHAT(1), MISSING, false] },
      { fn: "assistDraftSlot", args: [CHAT(1), COMMENT(2), true] },
      { fn: "assistDraftSlot", args: [CHAT(1), COMMENT(4), false] },
      { fn: "assistDraftSlot", args: [CHAT(1), COMMENT(5), true] },
      { fn: "assistDraftSlot", args: [CHAT(1), COMMENT(6), true] },
      { fn: "assistDraftSlot", args: [CHAT(1), COMMENT(10), true] },
      { fn: "readAssistDraft", args: [CHAT(1), COMMENT(2)] },
      { fn: "readAssistDraft", args: [CHAT(1), COMMENT(4)] },
      { fn: "readAssistDraft", args: [CHAT(1), COMMENT(1)] },
      { fn: "readAssistDraft", args: [CHAT(1), COMMENT(8)] },
      { fn: "readAssistDraft", args: [CHAT(1), COMMENT(11)] },
      { fn: "readAssistDraft", args: [CHAT(1), COMMENT(2)], answers: { validateDraft: () => [{ severity: "warning", message: "Odd." }, { severity: "error", message: "Review is unreachable." }, { severity: "error", message: "So is Done." }] } },
      { fn: "assistDraftForPublish", args: [CHAT(1), COMMENT(2)] },
      { fn: "assistDraftForPublish", args: [CHAT(1), COMMENT(4)] },
      { fn: "assistDraftForPublish", args: [CHAT(1), COMMENT(1)] },
    ],
  },
  {
    what: "a turn's draft as it would be published once posted: refused where posting would refuse it, else the graph, modules saved on the way",
    arrange: (r) => {
      r.base();
      r.chat(1);
      r.run(1, 1);
      r.read(1, 1, { pipelineId: PIPE });
    },
    answers: ANSWERS,
    calls: [
      { fn: "assistTurnDraftAsPosted", args: [CHAT(1), RUN(1), reply()] },
      { fn: "assistTurnDraftAsPosted", args: [CHAT(1), RUN(1), reply({ draft: RELEASE({ rationale: "Bad graph." }) })] },
      { fn: "assistTurnDraftAsPosted", args: [CHAT(1), RUN(1), reply({ draft: RELEASE(), modules: [proposed("refused")] })] },
      { fn: "assistTurnDraftAsPosted", args: [CHAT(1), RUN(1), reply({ draft: RELEASE(), modules: [proposed("fresh")] })] },
      { fn: "assistTurnDraftAsPosted", args: [CHAT(1), RUN(1), reply({ draft: DELIVERY({ target: { pipelineId: PIPE } }) })] },
    ],
  },

  // ── Cards, read back ──────────────────────────────────────────────
  {
    what: "which cards a reply draws, what was filed under each, and an outcome filed; a reply with one card; a comment that is not the run's last",
    arrange: (r) => {
      r.base();
      r.chat(1);
      const three = [CARDS[0], { kind: "pipelineDelete", pipelineId: PIPE }, { kind: "pipelineExport", pipelineId: OPS }];
      turn(r, reply({ cards: three }), [{ kind: "note" }, { kind: "rejection", body: "**Card 2 of 3.** The `pipelineDelete` card was not offered: no." }, { body: "**Card 1 of 3.** **Export** Delivery.\n\n**Card 3 of 3.** **Export** Ops.\n\n**Card 3 of 3.** again\n\n**Card 4 of 3.** past\n\n**Card 1 of 2.** other" }]);
      r.say(4, 1, { authorType: "human", kind: "approval", parentId: COMMENT(3), body: "**Card 3 of 3.** Exported." });
      r.say(5, 1, { authorType: "human", kind: "note", parentId: COMMENT(3), body: "**Card 1 of 3.** a note" });
      turn(r, reply({ cards: [CARDS[0]] }), [{ kind: "note" }, {}], { runN: 2, first: 6 });
      r.say(8, 1, { authorType: "human", kind: "rejection", parentId: COMMENT(7), body: "Refused: the file could not be written." });
      turn(r, reply({ cards: three }), [{}, { kind: "note" }], { runN: 3, first: 9 });
      r.run(4, 1, { action: "discuss", result: reply({ cards: three }) });
      r.say(11, 1, { runId: RUN(4) });
    },
    answers: ANSWERS,
    calls: [
      { fn: "assistCardsOf", args: [CHAT(1), COMMENT(3), true] },
      { fn: "assistCardsOf", args: [CHAT(1), COMMENT(3), false] },
      { fn: "assistCardsOf", args: [CHAT(1), COMMENT(7), true] },
      { fn: "assistCardsOf", args: [CHAT(1), COMMENT(9), true] },
      { fn: "assistCardsOf", args: [CHAT(1), COMMENT(2), true] },
      { fn: "assistCardsOf", args: [CHAT(1), COMMENT(11), true] },
      { fn: "assistCardOf", args: [CHAT(1), COMMENT(3), 2, true] },
      { fn: "assistCardOf", args: [CHAT(1), COMMENT(3), 1, false] },
      { fn: "assistCardView", args: [CHAT(1), COMMENT(3), true] },
      { fn: "assistCardView", args: [CHAT(1), COMMENT(7), false] },
      { fn: "assistCardView", args: [CHAT(1), COMMENT(1), true] },
      { fn: "cardOutcome", args: [CHAT(1), COMMENT(3), 0, true] },
      { fn: "cardOutcome", args: [CHAT(1), COMMENT(3), 2, false] },
      { fn: "cardOutcome", args: [CHAT(1), COMMENT(7), 0, true] },
      { fn: "cardOutcome", args: [CHAT(1), MISSING, 0, true] },
      { fn: "fileCardOutcome", args: [CHAT(1), COMMENT(3), 0, { done: true, said: "Exported to delivery.json. **Card 2 of 3.** not a heading" }], at: 1 },
      { fn: "fileCardOutcome", args: [CHAT(1), COMMENT(7), 0, { done: false, said: "Refused again." }], at: 2 },
      { fn: "cardOutcome", args: [CHAT(1), COMMENT(3), 0, true], at: 3 },
      { fn: "assistCardView", args: [CHAT(1), COMMENT(3), false], at: 3 },
    ],
  },
  {
    what: "why a card cannot be offered and what it says, card by card",
    arrange: (r) => {
      r.base();
      r.chat(1);
    },
    answers: ANSWERS,
    calls: [
      ...CARDS.map((card) => ({ fn: "assistCardRefusal", args: [CHAT(1), card] })),
      ...CARDS.map((card) => ({ fn: "assistCardBody", args: [card] })),
      { fn: "assistCardBody", args: [{ kind: "pipelineKeepMine", pipelineId: PIPE }], answers: { openUpdateConflict: () => ({ fromVersion: "1.0.0", toVersion: "1.1.0" }) } },
      { fn: "assistCardBody", args: [{ kind: "pipelineKeepMine", pipelineId: PIPE }], answers: { heldByTheRecord: () => true } },
      { fn: "assistCardBody", args: [{ kind: "pipelineExport", pipelineId: MISSING }] },
      { fn: "assistCardBody", args: [{ kind: "pipelineImport", attachmentId: MISSING }] },
      { fn: "assistCardBody", args: [{ kind: "stepSecret", stepId: MISSING, name: "X", action: "set" }] },
      { fn: "assistCardRefusal", args: [CHAT(1), { kind: "pipelineKeepMine", pipelineId: PIPE }], answers: { heldByTheRecord: () => true } },
      { fn: "assistCardRefusal", args: [CHAT(1), { kind: "pipelineDiscardEdits", pipelineId: PIPE }], answers: { isDiverged: () => true } },
      { fn: "assistCardRefusal", args: [CHAT(1), { kind: "pipelineWebhookUnattended", pipelineId: PIPE, unattended: true }], answers: { pipelineHasWebhookEntry: () => true } },
      { fn: "assistCardRefusal", args: [CHAT(1), { kind: "trialPublish" }], answers: { readTrialPublish: () => ({ ok: true, view: { problem: "Test item 2 did not end where it was expected to." } }) } },
      { fn: "assistCardRefusal", args: [CHAT(1), { kind: "itemTypeCreate", projectId: P1, label: "Bug", plural: "Bugs", container: false, fields: [] }], answers: { itemTypeCardRefusal: () => "No card was offered: there is one." } },
      { fn: "assistCardRefusal", args: [CHAT(1), { kind: "cliToolAttach", agentId: MISSING, cliToolId: MISSING }] },
    ],
  },
];

// ── The recording ───────────────────────────────────────────────────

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
  const item = (given: string): Item => {
    const found = getItem(target, given as Uuid);
    if (found === undefined) throw new Error(`no item ${given}`);
    return found;
  };
  const comment = (given: string): Comment => {
    const found = getComment(target, given as Uuid);
    if (found === undefined) throw new Error(`no comment ${given}`);
    return found;
  };
  const thread = (conversationId: string, withThread: boolean) => (withThread ? threadOf(target, conversationId as Uuid) : undefined);
  return {
    postAssistReply: (conversationId: string, agentId: string, runId: string, parsed: unknown) => postAssistReply(target, item(conversationId), agentId as Uuid, runId as Uuid, parsed),
    assistModuleChangeFor: (conversationId: string, commentId: string) => assistModuleChangeFor(target, item(conversationId), commentId),
    isAssistModuleChangeCard: (conversationId: string, commentId: string, withThread: boolean) =>
      isAssistModuleChangeCard(target, item(conversationId), comment(commentId), thread(conversationId, withThread)),
    assistModuleChangeCard: (conversationId: string, commentId: string, withThread: boolean) =>
      assistModuleChangeCard(target, item(conversationId), comment(commentId), thread(conversationId, withThread)),
    applyAssistModuleChange: (conversationId: string, commentId: string) => applyAssistModuleChange(target, item(conversationId), commentId as Uuid),
    isAssistDraftCard: (conversationId: string, commentId: string, withThread: boolean) => isAssistDraftCard(target, item(conversationId), commentId as Uuid, thread(conversationId, withThread)),
    assistDraftSlot: (conversationId: string, commentId: string, withThread: boolean) => assistDraftSlot(target, item(conversationId), comment(commentId), thread(conversationId, withThread)),
    readAssistDraft: (conversationId: string, commentId: string) => readAssistDraft(target, item(conversationId), commentId as Uuid),
    assistDraftForPublish: (conversationId: string, commentId: string) => assistDraftForPublish(target, item(conversationId), commentId as Uuid),
    assistTurnDraftAsPosted: (conversationId: string, runId: string, output: unknown) =>
      assistTurnDraftAsPosted(target, item(conversationId), runId as Uuid, AssistOutputSchema.parse(output)),
    modulesWaitingReason: (waiting: AssistWaitingModule[]) => modulesWaitingReason(waiting),
    assistModuleCardSlug: (conversationId: string, commentId: string, withThread: boolean) => assistModuleCardSlug(target, item(conversationId), comment(commentId), thread(conversationId, withThread)),
    assistModuleCardReplaced: (conversationId: string, commentId: string, withThread: boolean) =>
      assistModuleCardReplaced(target, item(conversationId), comment(commentId), thread(conversationId, withThread)),
    assistCardsOf: (conversationId: string, commentId: string, withThread: boolean) => assistCardsOf(target, item(conversationId), comment(commentId), thread(conversationId, withThread)),
    assistCardOf: (conversationId: string, commentId: string, index: number, withThread: boolean) =>
      assistCardOf(target, item(conversationId), comment(commentId), index, thread(conversationId, withThread)),
    cardOutcome: (conversationId: string, commentId: string, index: number, withThread: boolean) =>
      cardOutcome(target, item(conversationId), commentId, index, thread(conversationId, withThread)),
    assistCardView: (conversationId: string, commentId: string, withThread: boolean) => assistCardView(target, item(conversationId), comment(commentId), thread(conversationId, withThread)),
    fileCardOutcome: (conversationId: string, commentId: string, index: number, outcome: { done: boolean; said: string }) =>
      fileCardOutcome(target, item(conversationId), comment(commentId), index, outcome),
    assistCardRefusal: (conversationId: string, card: AssistCard) => assistCardRefusal(target, item(conversationId), card),
    assistCardBody: (card: AssistCard) => assistCardBody(target, card),
    postAssistCards: (conversationId: string, agentId: string, runId: string, initiationId: string | null, cards: AssistCard[]) =>
      postAssistCards(target, item(conversationId), agentId as Uuid, runId as Uuid, initiationId as Uuid | null, cards),
  };
}

let handle: DbHandle;
/** The rows of a migrated database every case starts from. */
let born: Record<string, unknown[]>;

beforeAll(() => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  handle = openMigratedTestDb();
  const seeded = snapshot(handle.db, TABLES);
  const discussions = (row: unknown): boolean => {
    const fields = row as Record<string, unknown>;
    return fields["id"] === "discussions" || fields["pipeline_id"] === "discussions";
  };
  born = {
    pipelines: (seeded["pipelines"] ?? []).filter(discussions),
    pipeline_steps: (seeded["pipeline_steps"] ?? []).filter(discussions),
    step_routes: (seeded["step_routes"] ?? []).filter(discussions),
    key_counters: seeded["key_counters"] ?? [],
  };
});

afterAll(() => {
  handle.close();
});

/**
 * The transactions `saveProposedModules` and `applyModuleChange` open themselves, written down
 * as two questions each as `recordTransactions` writes one — those only: the transactions the
 * ported writes open (`postComment`, `updateItem`) are the store's. Told apart by the frame that
 * opened it.
 */
function recordOwnTransactions(target: Db): () => void {
  const original = target.transaction.bind(target);
  const begin = askedOf("transaction", () => undefined);
  const end = askedOf("transaction.end", (_how: string) => undefined);
  const replaced = ((work: Parameters<Db["transaction"]>[0], config?: Parameters<Db["transaction"]>[1]) => {
    const opener = new Error().stack?.split("\n")[2] ?? "";
    if (!flags.recording || !/\b(applyModuleChange|saveProposedModules)\b/.test(opener)) return original(work, config);
    begin();
    try {
      const done = original(work, config);
      end("committed");
      return done;
    } catch (error) {
      end("rolledBack");
      throw error;
    }
  }) as Db["transaction"];
  (target as { transaction: Db["transaction"] }).transaction = replaced;
  return () => {
    (target as { transaction: Db["transaction"] }).transaction = original;
  };
}

function record(target: Db, recordedCase: Case): unknown {
  target.run(sql`PRAGMA foreign_keys = OFF`);
  for (const table of [...TABLES].reverse()) target.run(sql.raw(`DELETE FROM "${table}"`));
  for (const table of TABLES) insertRows(target, table, born[table] ?? []);
  recordedCase.arrange(rows(target));
  target.run(sql`PRAGMA foreign_keys = ON`);
  const tables = snapshot(target, TABLES);

  const heard: { fired: unknown[]; effects: unknown[]; pushes: unknown[] } = { fired: [], effects: [], pushes: [] };
  const stops = [
    onCommentPosted(target, (posted, context) => heard.fired.push({ bus: "commentPosted", comment: posted, context })),
    onCommentPinned(target, (pinned) => heard.fired.push({ bus: "commentPinned", pinned })),
    onCommentsRemoved(target, (itemId) => heard.fired.push({ bus: "commentsRemoved", itemId })),
    onMentionSettled(target, (settled) => heard.fired.push({ bus: "mentionSettled", settled })),
    onTransitionApplied(target, (transition) => heard.fired.push({ bus: "transitionApplied", transition })),
    observeShellEffects(target, new Set(), (effect) => heard.effects.push(effect)),
    onPush("messages:changed", (payload) => heard.pushes.push({ channel: "messages:changed", payload })),
    onPush("config:changed", (payload) => heard.pushes.push({ channel: "config:changed", payload })),
    recordOwnTransactions(target),
  ];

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
      heard.fired = [];
      heard.effects = [];
      heard.pushes = [];
      const recorded: Recorded = { fn: call.fn, args, now, asked: [], fired: [], effects: [], pushes: [] };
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
      recorded.fired = heard.fired;
      recorded.effects = heard.effects;
      recorded.pushes = heard.pushes;
      calls.push(recorded);
    }
  } finally {
    vi.useRealTimers();
    for (const stop of stops) stop();
  }
  const steady = steadied(calls, tables, snapshot(target, TABLES));
  return { what: recordedCase.what, tables, calls: steady.calls, after: steady.after };
}

const REPLY_FUNCTIONS = [
  "postAssistReply",
  "assistModuleChangeFor",
  "isAssistModuleChangeCard",
  "assistModuleChangeCard",
  "applyAssistModuleChange",
  "isAssistDraftCard",
  "assistDraftSlot",
  "readAssistDraft",
  "assistDraftForPublish",
  "assistTurnDraftAsPosted",
  "modulesWaitingReason",
  "assistModuleCardSlug",
  "assistModuleCardReplaced",
  "assistCardsOf",
  "assistCardOf",
  "cardOutcome",
  "assistCardView",
  "fileCardOutcome",
  "assistCardRefusal",
  "assistCardBody",
  "postAssistCards",
];

it("each turn a case arranges is one the schema reads, so a case is about what it says it is", () => {
  const rejected: string[] = [];
  for (const recordedCase of CASES) {
    for (const call of recordedCase.calls) {
      if (call.fn !== "postAssistReply" && call.fn !== "assistTurnDraftAsPosted") continue;
      const given = call.args?.[call.fn === "postAssistReply" ? 3 : 2] as Record<string, unknown>;
      const value = given !== null && typeof given === "object" && "parsed" in given ? given["parsed"] : given;
      const parsed = AssistOutputSchema.safeParse(value);
      const meantToFail = value === null || typeof value !== "object" || Object.keys(value).length === 0 || (value as { message?: unknown }).message === "";
      if (parsed.success === meantToFail) rejected.push(`${recordedCase.what}: ${JSON.stringify(parsed.error?.issues ?? "parsed")}`);
    }
  }
  expect(rejected).toEqual([]);
});

it("records what an assistant's turn posts and the cards it leaves, as apps/shell's roles must", () => {
  // As JSON holds it: an argument given as `undefined` (an existing step a draft step has none of) is `null` there.
  const cases = JSON.parse(JSON.stringify(CASES.map((recordedCase) => record(handle.db, recordedCase)))) as unknown[];
  const called = new Set(CASES.flatMap((recordedCase) => recordedCase.calls.map((call) => call.fn)));
  expect([...called].sort()).toEqual([...REPLY_FUNCTIONS].sort());
  expect(Object.keys(functions(handle.db)).sort()).toEqual([...REPLY_FUNCTIONS].sort());
  holdTo("ported-roles-assist-reply.json", { functions: REPLY_FUNCTIONS, tables: TABLES, cases });
});
