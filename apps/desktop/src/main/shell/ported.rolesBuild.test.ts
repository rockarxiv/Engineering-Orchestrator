// First: `moduleChangeProposals.ts` imports `scenario.ts` back, so the scenario chat has to be the
// module that loads it, for the recorder's wrapper (below) to be what the chat calls.
import {
  applyScenarioChange,
  clearScenarioRoom,
  isScenarioChangeCard,
  liveScenarioConversation,
  moduleWritesIn,
  numberedCode,
  openScenarioConversation,
  openScenarioRoom,
  postScenarioReply,
  recordScenarioApprovalWithdrawal,
  scenarioApprovalWithdrawn,
  scenarioChangeFor,
  scenarioModule,
  scenarioModuleIdOf,
  scenarioModuleWriteRefusal,
  scenarioResultProblem,
  scenarioTaskAppendix,
  scenarioTurnOn,
} from "../roles/scenario.js";
import { createHash } from "node:crypto";
import { LOCAL_PERSON_ID, type Comment, type CustomModule, type Item, type RunEvent, type Uuid } from "@eo/core";
import { sql } from "drizzle-orm";
import { afterAll, beforeAll, expect, it, vi } from "vitest";
import type { Db, DbHandle } from "../db/client.js";
import { onCommentPinned, onCommentPosted, onCommentsRemoved, onMentionSettled } from "../db/commentEvents.js";
import { getComment, getItem, getModule, listModuleTests, moduleTestFingerprint } from "../db/repos/index.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import { onTransitionApplied } from "../db/transitionEvents.js";
import { onPush } from "../ipc/push.js";
import { observeShellEffects } from "../ipc/shellEffects.js";
import { architectAgent, holdingPhrase, itemCounts } from "../roles/architect.js";
import {
  appliedChangeNote,
  applyModuleChange,
  canonical,
  changeBaseOf,
  drawModuleChange,
  renderCodeDiff,
  renderManifestDiff,
  sameManifest,
  type AppliedModuleChange,
  type ChangeCases,
} from "../roles/moduleChange.js";
import { holdTo, snapshot } from "../testing/portedRecorder.js";
import { askedOf, beginRecording, endRecording, steadied, type Answer, type Asked } from "../testing/unportedRecorder.js";

/**
 * W7c, roles — a module's scenario chat and the change card it shares with the help chat
 * (rust/CORE.md, "W7 is developed in four dark sub-steps"): the synchronous functions of
 * `roles/scenario.ts` and `roles/moduleChange.ts`, and `architectAgent`, `itemCounts` and
 * `holdingPhrase` of `roles/architect.ts`, recorded function by function for
 * rust/eo-core/src/core/roles (`scenario.rs`, `module_change.rs`, `architect.rs`). A recording of
 * its own, as `ported.rolesAssist.test.ts` is.
 *
 * Each case starts from the rows a migrated database is born with (the `discussions` pipeline and
 * its off-board `scenario` step among them), adds its own with fixed ids and times, and calls one
 * function after another with the clock stopped. Each call's arguments, what it returned or threw,
 * what it announced on the write buses, what it pushed, and every question it asked of a function
 * that is not ported yet are recorded (`testing/unportedRecorder.ts`), and every row of every
 * table afterwards. `tests/ported/roles_build.rs` replays it.
 *
 * What is asked rather than ported, and answered by the case so the rows stay the rows: the
 * module-change staging area (`moduleChangeProposals.ts`, files, W7d) and the module catalog's
 * writes (`saveModule`, `deleteModuleTest`, `putModuleTests`, which file versions and withdraw
 * trial grants), with `applyModuleChange`'s own transaction around them. The catalog's reads are
 * ported, so they are not asked.
 *
 * An argument that is an item, a comment or a module is given by id where it is a string and
 * both sides read it (`getItem`, `getComment`, `getModule`) just before the call; an object is
 * handed over as it is.
 *
 * Not here: `validateDraft`, `renderDraft` and the rest of `architect.ts` (the folded registry
 * with proposed actions, `validatePipeline` over the catalog as it would be, the configuration
 * commands' judgements), and everything read through `AssistOutputSchema`.
 */

vi.mock("../roles/moduleChangeProposals.js", async (importOriginal) => (await import("../testing/unportedRecorder.js")).wrapModule(await importOriginal<object>()));
vi.mock("../db/repos/modulesRepo.js", async (importOriginal) => {
  const original = await importOriginal<typeof import("../db/repos/modulesRepo.js")>();
  const wrapped = (await import("../testing/unportedRecorder.js")).wrapModule(original);
  return { ...original, saveModule: wrapped.saveModule };
});
vi.mock("../db/repos/moduleTestsRepo.js", async (importOriginal) => {
  const original = await importOriginal<typeof import("../db/repos/moduleTestsRepo.js")>();
  const wrapped = (await import("../testing/unportedRecorder.js")).wrapModule(original);
  return { ...original, deleteModuleTest: wrapped.deleteModuleTest, putModuleTests: wrapped.putModuleTests };
});

const NOW = 1_770_000_000_000;
const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;

const P1 = id(0x91);
const CHAT = (n: number): string => id(0x1000 + n);
const COMMENT = (n: number): string => id(0x2000 + n);
const RUN = (n: number): string => id(0x4000 + n);
const MODULE = (n: number): string => id(0x7000 + n);
const CASE = (n: number): string => id(0x7100 + n);
const SYSTEM = id(0xe2);
const OTHER_AGENT = id(0xe3);
const PROPOSAL = id(0x7300);
const MISSING = id(0xfff);

/** Every table the room reads or writes, and what `createItem` touches on the way. */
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
  "module_test_results",
  "module_versions",
  "module_change_proposals",
  "outbox",
];

const CODE = [
  "export default async function run(ctx) {",
  "  const out = await ctx.exec(`gh pr checks ${ctx.input.pr}`);",
  "  if (out.code !== 0) return { ok: true, result: \"red\" };",
  "  ctx.log(\"checked\");",
  "  return { ok: true, result: \"green\" };",
  "}",
  "",
].join("\n");

/** A manifest saved before `needs` gained its flags, as an old row holds it. */
const MANIFEST = {
  name: "Checks",
  description: "Reads a pull request's checks",
  results: ["green", "red"],
  needs: { network: true, bin: ["gh"], env: ["GH_TOKEN"] },
  inputs: { pr: { type: "number", description: "The pull request" } },
};

const RUN_RESULT = {
  ranAt: 5,
  cases: [
    { testId: CASE(1), description: "green when the checks pass", passed: true, failure: null, output: "" },
    { testId: CASE(2), description: "red when a check fails", passed: false, failure: "expected red, got green", output: "  calling gh\n| a pipe and a `tick`\n\n" },
    { testId: CASE(3), description: "says what it checked", passed: false, failure: null, output: `${"x".repeat(2100)}é` },
  ],
  coverage: { lines: { percent: 87.5, covered: 7, total: 8 }, branches: { percent: 50, covered: 1, total: 2 } },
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
      db.run(sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, updated_at) VALUES (${OTHER_AGENT}, 'Builder', 'implementer', 'test', 'm', 'x', '{}', 1, 0)`);
      this.module(1, { approvedAt: 10 });
      this.module(2, { approvedAt: null, code: "export default 1", manifest: { name: "Two", description: "d", results: ["done"] } });
      this.module(3, { archivedAt: 9 });
      this.module(4, { approvedAt: null, code: "export default async () => ({ ok: true, result: \"done\" })", manifest: { name: "Four", description: "d", results: ["done"] } });
      this.moduleTest(1, 1, "green when the checks pass", "export default async (h) => h.expect(1)");
      this.moduleTest(2, 1, "red when a check fails", "export default async (h) => h.expect(2)");
      this.moduleTest(3, 1, "says what it checked", "export default async (h) => h.expect(3)");
      this.moduleTest(4, 2, "the only case", "export default async (h) => h.expect(4)");
      this.result(1, true);
      this.result(2, false);
      this.chat(1, 1);
      this.chat(2, 2);
      this.chat(3, null);
      this.chat(4, 3);
    },
    module(
      n: number,
      fields: { approvedAt?: number | null; archivedAt?: number | null; code?: string; manifest?: unknown } = {},
    ): void {
      db.run(
        sql`INSERT INTO modules (id, slug, name, description, code, manifest, original_script, source, approved_at, created_at, updated_at, archived_at)
            VALUES (${MODULE(n)}, ${`mod-${n}`}, ${`Module ${n}`}, 'Reads checks', ${fields.code ?? CODE}, ${json(fields.manifest ?? MANIFEST)}, NULL, 'user',
                    ${fields.approvedAt === undefined ? 10 : fields.approvedAt}, 1, 1, ${fields.archivedAt ?? null})`,
      );
    },
    moduleTest(n: number, moduleN: number, description: string, source: string, createdAt = n): void {
      db.run(
        sql`INSERT INTO module_tests (id, module_id, description, source, created_at, updated_at) VALUES (${CASE(n)}, ${MODULE(moduleN)}, ${description}, ${source}, ${createdAt}, ${createdAt})`,
      );
    },
    /** The stored run, taken against the module as it is saved now, or against something older. */
    result(moduleN: number, fresh: boolean, result: unknown = RUN_RESULT): void {
      const module = getModule(db, MODULE(moduleN));
      if (module === undefined) throw new Error(`no module ${moduleN}`);
      const fingerprint = fresh ? moduleTestFingerprint(module, listModuleTests(db, module.id)) : "an older fingerprint";
      db.run(sql`INSERT INTO module_test_results (module_id, fingerprint, ran_at, result) VALUES (${MODULE(moduleN)}, ${fingerprint}, 5, ${json(result)})`);
    },
    chat(n: number, moduleN: number | null, fields: { archivedAt?: number | null; createdAt?: number; spec?: unknown } = {}): void {
      const spec = fields.spec !== undefined ? fields.spec : moduleN === null ? { scenario: {} } : { scenario: { moduleId: MODULE(moduleN) }, other: true };
      db.run(
        sql`INSERT INTO items (id, key, type_id, title, body, project_id, spec, pipeline_id, step_id, archived_at, created_at, updated_at)
            VALUES (${CHAT(n)}, ${`SCN-${100 + n}`}, ${id(0x71)}, 'Scenarios', NULL, ${P1}, ${json(spec)},
                    'discussions', 'scenario', ${fields.archivedAt ?? null}, ${fields.createdAt ?? 20 + n}, ${fields.createdAt ?? 20 + n})`,
      );
    },
    say(n: number, chatN: number, fields: { authorType?: string; runId?: string | null; kind?: string; body?: string } = {}): void {
      const authorType = fields.authorType ?? "human";
      db.run(
        sql`INSERT INTO comments (id, item_id, author_type, author_id, run_id, parent_id, body, kind, options, attachments, pinned, pinned_at, created_at)
            VALUES (${COMMENT(n)}, ${CHAT(chatN)}, ${authorType}, ${authorType === "human" ? LOCAL_PERSON_ID : authorType === "agent" ? SYSTEM : null},
                    ${fields.runId ?? null}, NULL, ${fields.body ?? `Said ${n}`}, ${fields.kind ?? "note"}, NULL, '[]', 0, NULL, ${30 + n})`,
      );
    },
    run(n: number, chatN: number, fields: { action?: string; status?: string; result?: unknown; initiationId?: string | null } = {}): void {
      db.run(
        sql`INSERT INTO runs (id, item_id, agent_id, action, step_id, status, result, initiation_id, synced_seq, updated_at)
            VALUES (${RUN(n)}, ${CHAT(chatN)}, ${SYSTEM}, ${fields.action ?? "scenario"}, 'scenario', ${fields.status ?? "succeeded"},
                    ${fields.result === undefined ? null : json(fields.result)}, ${fields.initiationId ?? null}, -1, 50)`,
      );
    },
    event(runN: number, seq: number, type: string, payload: unknown): void {
      db.run(sql`INSERT INTO run_events (run_id, seq, ts, type, payload) VALUES (${RUN(runN)}, ${seq}, ${60 + seq}, ${type}, ${json(payload)})`);
    },
    /** A proposal frozen by a turn of the chat against module 1 as the rows hold it (S6: the real staging area's row, read back for real). */
    proposal(chatN: number, runN: number): void {
      db.run(
        sql`INSERT INTO module_change_proposals (id, item_id, run_id, module_id, room, summary, code, manifest, tests, remove_tests, base, created_at)
            VALUES (${PROPOSAL}, ${CHAT(chatN)}, ${RUN(runN)}, ${MODULE(1)}, 'scenario', ${CHANGE.summary}, ${CHANGE.code}, NULL, '[]', '[]', ${json(BASE_NOW())}, 55)`,
      );
    },
  };
}

// ── What a turn returns, and the log it leaves ──────────────────────

const reply = (fields: Record<string, unknown> = {}) => ({ message: "Wrote the case and ran it.", ...fields });
const DIAGNOSIS = {
  scripted: ["gh pr checks 12", "gh pr view 12 | wc"],
  made: ["gh pr checks 12"],
  lines: [
    { from: 2, to: 3 },
    { from: 6, to: 5 },
    { from: 40, to: 42 },
    { from: 7, to: 99 },
  ],
};
const QUESTION = { id: "q1", question: "Is the test wrong or the module?", why: "The case fails.", options: ["The test", "The module"] };
const FIXED_CODE = CODE.replace("green", "passed");
const CHANGE = { summary: "Answer `passed` when the checks are green.", code: FIXED_CODE, manifest: null };
/** A change as no schema left it: no `manifest` key at all, which is not "leave it as it is". */
const BARE_CHANGE = { summary: "A change with no manifest key.", code: FIXED_CODE };

/** A tool call and its answer, as each backend spells the tool. */
function call(runN: number, seq: number, name: string, callId: string, ok?: boolean): (r: Rows) => void {
  return (r) => {
    r.event(runN, seq, "tool_call", { name, callId, input: {} });
    if (ok !== undefined) r.event(runN, seq + 1, "tool_result", { callId, ok });
  };
}

/** What the catalog's writes and the staging area answer, so the rows stay the rows. */
const ANSWERS: Record<string, Answer> = {
  saveModule: (input: { id: string; code: string }) => ({ ok: true, module: { id: input.id, code: input.code, approvedAt: null, name: "Saved" } }),
  deleteModuleTest: (testId: string) => (testId === CASE(3) ? null : { moduleId: MODULE(1), approvalWithdrawn: true }),
  putModuleTests: (moduleId: string, tests: { description: string; source: string }[]) =>
    tests.map((test, index) => ({
      ok: true,
      test: { id: index === 0 ? CASE(1) : CASE(60 + index), moduleId, description: test.description, source: test.source, createdAt: 1, updatedAt: 1 },
      approvalWithdrawn: false,
    })),
};

/** A module object as a caller hands one over, with what a case changes. */
const moduleObject = (n: number, fields: Record<string, unknown> = {}) => ({
  id: MODULE(n),
  slug: `mod-${n}`,
  name: `Module ${n}`,
  description: "Reads checks",
  code: CODE,
  manifest: MANIFEST,
  originalScript: null,
  source: "user",
  approvedAt: 10,
  createdAt: 1,
  updatedAt: 1,
  archivedAt: null,
  ...fields,
});

/** What a card was drawn against for module 1 as the rows hold it. */
const BASE_NOW = (): unknown => changeBaseOf(moduleObject(1) as unknown as CustomModule);

/** What a card removing module 1's second and third cases records, as `drawModuleChange` hashes a case. */
const REMOVAL_BASE = (): unknown => ({
  ...(BASE_NOW() as object),
  removes: Object.fromEntries(
    [
      [CASE(2), "red when a check fails", "export default async (h) => h.expect(2)"],
      [CASE(3), "says what it checked", "export default async (h) => h.expect(3)"],
    ].map(([caseId, description, source]) => [caseId, { description, case: createHash("sha256").update(canonical([description, source])).digest("hex") }]),
  ),
});

/** Module 4 as the rows hold it. */
const FOUR = { code: "export default async () => ({ ok: true, result: \"done\" })", manifest: { name: "Four", description: "d", results: ["done"] } };

const BIG = Array.from({ length: 4001 }, (_, index) => `line ${index}`).join("\n");

const CASES: Case[] = [
  {
    what: "the chat's own helpers: numbered code, canonical JSON, manifests compared and diffed, the note under an applied card",
    arrange: (r) => r.base(),
    calls: [
      { fn: "numberedCode", args: [""] },
      { fn: "numberedCode", args: ["one line"] },
      { fn: "numberedCode", args: [Array.from({ length: 12 }, (_, index) => `l${index}`).join("\n")] },
      { fn: "canonical", args: [{ b: 1, a: [{ z: 1, y: 2 }], "10": "ten", "2": "two", é: 3, Z: 4 }] },
      { fn: "canonical", args: [{ b: { d: 1, c: 2 }, a: null }, 2] },
      { fn: "canonical", args: ["text"] },
      { fn: "sameManifest", args: [MANIFEST, { ...MANIFEST, needs: { bin: ["gh"], env: ["GH_TOKEN"], network: true, item: false, comment: false, attach: false, create: false } }] },
      { fn: "sameManifest", args: [MANIFEST, { ...MANIFEST, results: ["green"] }] },
      { fn: "sameManifest", args: [{ not: "a manifest" }, { not: "a manifest" }] },
      { fn: "sameManifest", args: [MANIFEST, { ...MANIFEST, extra: true }] },
      { fn: "changeBaseOf", args: [moduleObject(1)] },
      { fn: "changeBaseOf", args: [{ code: "x", manifest: { b: 1, a: 2 } }] },
      { fn: "renderCodeDiff", args: [CODE, CODE] },
      { fn: "renderCodeDiff", args: [CODE, FIXED_CODE] },
      { fn: "renderCodeDiff", args: ["a\nb\nc\nd\ne\nf\ng\nh\ni\nj\nk\nl\nm", "a\nB\nc\nd\ne\nf\ng\nh\ni\nj\nk\nL\nm\nn"] },
      { fn: "renderCodeDiff", args: ["a\nb", ""] },
      { fn: "renderCodeDiff", args: ["", "x\ny"] },
      { fn: "renderCodeDiff", args: ["x", "```\ny\n````"] },
      { fn: "renderCodeDiff", args: [BIG, "short"] },
      { fn: "renderManifestDiff", args: [MANIFEST, { ...MANIFEST, needs: { bin: [], env: [] }, sideEffects: true }] },
      { fn: "renderManifestDiff", args: [MANIFEST, MANIFEST] },
      { fn: "renderManifestDiff", args: [{ not: "one" }, MANIFEST] },
      { fn: "appliedChangeNote", args: [{ ok: false, reason: "The code moved." }] },
      {
        fn: "appliedChangeNote",
        args: [{ ok: true, module: { name: "Checks" }, wasApproved: true, approvalWithdrawn: true, saved: { code: true, manifest: false, tests: 0, removed: 0 } }],
      },
      {
        fn: "appliedChangeNote",
        args: [{ ok: true, module: { name: "Checks" }, wasApproved: true, approvalWithdrawn: false, saved: { code: true, manifest: true, tests: 2, removed: 1 } }],
      },
      {
        fn: "appliedChangeNote",
        args: [{ ok: true, module: { name: "Checks" }, wasApproved: false, approvalWithdrawn: false, saved: { code: false, manifest: false, tests: 1, removed: 0 } }],
      },
      {
        fn: "appliedChangeNote",
        args: [{ ok: true, module: { name: "Checks" }, wasApproved: true, approvalWithdrawn: true, saved: { code: false, manifest: false, tests: 0, removed: 2 } }],
      },
      {
        fn: "appliedChangeNote",
        args: [{ ok: true, module: { name: "Checks" }, wasApproved: false, approvalWithdrawn: false, saved: { code: false, manifest: false, tests: 0, removed: 1 } }],
      },
      { fn: "holdingPhrase", args: [{ a: 1, b: 3 }, "a"] },
      { fn: "holdingPhrase", args: [{ a: 1, b: 3 }, "b"] },
      { fn: "holdingPhrase", args: [{ a: 1, b: 3 }, "c"] },
      { fn: "scenarioModuleIdOf", args: [{ spec: { scenario: { moduleId: MODULE(1) } } }] },
      { fn: "scenarioModuleIdOf", args: [{ spec: { scenario: { moduleId: "" } } }] },
      { fn: "scenarioModuleIdOf", args: [{ spec: { scenario: [MODULE(1)] } }] },
      { fn: "scenarioModuleIdOf", args: [{ spec: null }] },
      {
        fn: "moduleWritesIn",
        args: [
          [
            { type: "tool_call", payload: { name: "mcp__eo_admin__module_save", callId: "c1" } },
            { type: "tool_call", payload: JSON.stringify({ name: "eo_admin/module_approve", callId: "c2" }) },
            { type: "tool_result", payload: { callId: "c2", ok: false } },
            { type: "tool_call", payload: { name: "eo_admin/module_archive" } },
            { type: "tool_call", payload: { name: "mcp__eo_admin__module_test_save", callId: "c3" } },
            { type: "tool_call", payload: { name: "mcp__repo__module_save", callId: "c4" } },
            { type: "tool_call", payload: "not json" },
            { type: "tool_call", payload: { name: "mcp__eo_admin__module_save", callId: "c5" } },
            { type: "tool_result", payload: { callId: "c5", ok: true } },
            { type: "stdout", payload: { name: "mcp__eo_admin__module_save" } },
          ],
        ],
      },
      { fn: "moduleWritesIn", args: [[]] },
      {
        fn: "scenarioApprovalWithdrawn",
        args: [
          { spec: { scenario: { withdrawnBy: { [RUN(1)]: { moduleId: MODULE(1), change: "added", recordId: COMMENT(9) } } } } },
          { id: COMMENT(9), authorType: "engine", runId: RUN(1) },
        ],
      },
      {
        fn: "scenarioApprovalWithdrawn",
        args: [
          { spec: { scenario: { withdrawnBy: { [RUN(1)]: { moduleId: MODULE(1), change: "added", recordId: COMMENT(9) } } } } },
          { id: COMMENT(8), authorType: "engine", runId: RUN(1) },
        ],
      },
      {
        fn: "scenarioApprovalWithdrawn",
        args: [
          { spec: { scenario: { withdrawnBy: { [RUN(1)]: { moduleId: MODULE(1), change: "renamed", recordId: COMMENT(9) } } } } },
          { id: COMMENT(9), authorType: "engine", runId: RUN(1) },
        ],
      },
      {
        fn: "scenarioApprovalWithdrawn",
        args: [{ spec: { scenario: { withdrawnBy: { [RUN(1)]: { moduleId: MODULE(1), change: "added", recordId: COMMENT(9) } } } } }, { id: COMMENT(9), authorType: "agent", runId: RUN(1) }],
      },
      { fn: "scenarioApprovalWithdrawn", args: [{ spec: {} }, { id: COMMENT(9), authorType: "engine", runId: null }] },
    ],
  },
  {
    what: "which module a chat is about, which thread it has, and Clear",
    arrange: (r) => {
      r.base();
      r.chat(5, 1, { createdAt: 25 });
      r.chat(6, 1, { archivedAt: 3, createdAt: 99 });
      r.say(1, 5);
    },
    calls: [
      { fn: "scenarioModule", args: [MODULE(1)] },
      { fn: "scenarioModule", args: [MODULE(3)] },
      { fn: "scenarioModule", args: [MISSING] },
      { fn: "liveScenarioConversation", args: [MODULE(1)] },
      { fn: "liveScenarioConversation", args: [MODULE(3)] },
      { fn: "liveScenarioConversation", args: [MISSING] },
      { fn: "openScenarioRoom", args: [MODULE(1), P1] },
      { fn: "openScenarioRoom", args: [MODULE(4), P1] },
      { fn: "openScenarioRoom", args: [MODULE(4), P1], at: 5 },
      { fn: "clearScenarioRoom", args: [MODULE(4), P1], at: 10 },
      { fn: "clearScenarioRoom", args: [MODULE(1), P1], at: 20 },
      { fn: "clearScenarioRoom", args: [MODULE(1), P1], at: 30 },
      { fn: "clearScenarioRoom", args: [MODULE(2), null], at: 40 },
      { fn: "openScenarioConversation", args: [MODULE(2), null], at: 50 },
      { fn: "openScenarioConversation", args: [moduleObject(9, { name: "Unsaved" }), P1], at: 60 },
      { fn: "architectAgent", args: [] },
      { fn: "itemCounts", args: [] },
    ],
  },
  {
    what: "no system agent answers when it is switched off or archived",
    arrange: (r) => {
      r.base();
      db().run(sql`UPDATE agents SET enabled = 0 WHERE id = ${SYSTEM}`);
      db().run(
        sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, archived_at, updated_at) VALUES (${id(0xe4)}, 'Old', 'system', 'test', 'm', 'x', '{}', 1, 4, 0)`,
      );
    },
    calls: [{ fn: "architectAgent", args: [], at: 1 }],
  },
  {
    what: "what a turn is handed: the module, its cases, its latest run and its numbered code",
    arrange: (r) => {
      r.base();
      r.chat(5, 4);
      r.chat(6, null, { spec: null });
    },
    calls: [
      { fn: "scenarioTaskAppendix", args: [CHAT(1)] },
      { fn: "scenarioTaskAppendix", args: [CHAT(2)] },
      { fn: "scenarioTaskAppendix", args: [CHAT(3)] },
      { fn: "scenarioTaskAppendix", args: [CHAT(4)] },
      { fn: "scenarioTaskAppendix", args: [CHAT(5)] },
      { fn: "scenarioTaskAppendix", args: [CHAT(6)] },
    ],
  },
  {
    what: "a scenario turn under way, the boundary it holds module writes to, and the approvals its case writes withdrew",
    arrange: (r) => {
      r.base();
      r.run(1, 1, { status: "running" });
      r.run(2, 2, { status: "queued" });
      r.run(3, 1, { status: "running", action: "assist" });
      r.chat(5, 1, { spec: { scenario: { moduleId: MODULE(1), withdrawnBy: { [RUN(9)]: { moduleId: MODULE(1), change: "bogus" }, keep: 1 } } } });
      r.run(4, 5, { status: "running" });
    },
    calls: [
      { fn: "scenarioTurnOn", args: [MODULE(1), "active"] },
      { fn: "scenarioTurnOn", args: [MODULE(1), "running"] },
      { fn: "scenarioTurnOn", args: [MODULE(2), "active"] },
      { fn: "scenarioTurnOn", args: [MODULE(2), "running"] },
      { fn: "scenarioTurnOn", args: [MODULE(4), "active"] },
      { fn: "scenarioModuleWriteRefusal", args: ["module_save", { id: MODULE(1) }] },
      { fn: "scenarioModuleWriteRefusal", args: ["module_approve", { id: MODULE(2) }] },
      { fn: "scenarioModuleWriteRefusal", args: ["module_archive", { id: MODULE(4) }] },
      { fn: "scenarioModuleWriteRefusal", args: ["module_save", { slug: "new" }] },
      { fn: "scenarioModuleWriteRefusal", args: ["module_save", null] },
      { fn: "scenarioModuleWriteRefusal", args: ["module_test_save", { id: MODULE(1) }] },
      { fn: "recordScenarioApprovalWithdrawal", args: ["module_save", { moduleId: MODULE(1) }, { approvalWithdrawn: true }] },
      { fn: "recordScenarioApprovalWithdrawal", args: ["module_test_save", { moduleId: MODULE(1) }, { approvalWithdrawn: false }] },
      { fn: "recordScenarioApprovalWithdrawal", args: ["module_test_save", { moduleId: "" }, { approvalWithdrawn: true }] },
      { fn: "recordScenarioApprovalWithdrawal", args: ["module_test_save", { moduleId: MODULE(2) }, { approvalWithdrawn: true }] },
      { fn: "recordScenarioApprovalWithdrawal", args: ["module_test_save", { moduleId: MODULE(1) }, { approvalWithdrawn: true }], at: 1 },
      { fn: "recordScenarioApprovalWithdrawal", args: ["module_test_save", { moduleId: MODULE(1), id: CASE(1) }, { approvalWithdrawn: true }], at: 2 },
      { fn: "recordScenarioApprovalWithdrawal", args: ["module_test_delete", { id: CASE(2), moduleId: MODULE(2) }, { approvalWithdrawn: true, moduleId: MODULE(1) }], at: 3 },
      { fn: "recordScenarioApprovalWithdrawal", args: ["module_test_save", "args", "data"] },
    ],
  },
  {
    what: "a turn's result held to the stored run of the case it names",
    arrange: (r) => {
      r.base();
      r.chat(5, 4);
      r.moduleTest(5, 4, "a case never run", "export default async () => {}");
    },
    calls: [
      { fn: "scenarioResultProblem", args: [CHAT(1), "not a reply"] },
      { fn: "scenarioResultProblem", args: [CHAT(1), reply()] },
      { fn: "scenarioResultProblem", args: [CHAT(1), reply({ testId: CASE(1) })] },
      { fn: "scenarioResultProblem", args: [CHAT(1), reply({ testId: CASE(2) })] },
      { fn: "scenarioResultProblem", args: [CHAT(1), reply({ testId: CASE(2), diagnosis: DIAGNOSIS })] },
      { fn: "scenarioResultProblem", args: [CHAT(1), reply({ testId: CASE(2), questions: [QUESTION] })] },
      { fn: "scenarioResultProblem", args: [CHAT(1), reply({ testId: CASE(2), diagnosis: DIAGNOSIS, change: CHANGE })] },
      { fn: "scenarioResultProblem", args: [CHAT(1), reply({ testId: CASE(2), diagnosis: DIAGNOSIS, changeProposalId: `  ${PROPOSAL} ` })] },
      { fn: "scenarioResultProblem", args: [CHAT(1), reply({ testId: CASE(4) })] },
      { fn: "scenarioResultProblem", args: [CHAT(1), reply({ testId: MISSING })] },
      { fn: "scenarioResultProblem", args: [CHAT(2), reply({ testId: CASE(4) })] },
      { fn: "scenarioResultProblem", args: [CHAT(5), reply({ testId: CASE(5) })] },
      { fn: "scenarioResultProblem", args: [CHAT(3), reply({ testId: CASE(2) })] },
      { fn: "scenarioResultProblem", args: [CHAT(4), reply({ testId: CASE(2) })] },
      { fn: "scenarioResultProblem", args: [CHAT(1), reply({ diagnosis: DIAGNOSIS })] },
      { fn: "scenarioResultProblem", args: [CHAT(1), reply({ testId: CASE(2), questions: [QUESTION], change: CHANGE })] },
      { fn: "scenarioResultProblem", args: [CHAT(1), reply({ testId: CASE(2), change: { ...CHANGE, manifest: { name: "" } } })] },
      { fn: "scenarioResultProblem", args: [CHAT(1), reply({ testId: CASE(2), diagnosis: { ...DIAGNOSIS, lines: [] } })] },
      { fn: "scenarioResultProblem", args: [CHAT(1), reply({ testId: CASE(2), questions: [{ ...QUESTION, options: ["one"] }] })] },
      { fn: "scenarioResultProblem", args: [CHAT(1), reply({ testId: CASE(2), diagnosis: { ...DIAGNOSIS, lines: [{ from: 1.5, to: 2 }] } })] },
      { fn: "scenarioResultProblem", args: [CHAT(1), reply({ testId: CASE(2), changeProposalId: "   " })] },
    ],
  },
  {
    what: "a reply posted: what it said, what EO checked, the evidence, the questions and the change",
    arrange: (r) => {
      r.base();
      r.say(1, 1);
      r.run(1, 1, { initiationId: COMMENT(1) });
      r.run(2, 1);
      call(2, 1, "mcp__eo_admin__module_save", "a")(r);
      call(2, 3, "eo_admin/module_save", "b")(r);
      call(2, 5, "eo_admin/module_approve", "c", false)(r);
      call(2, 7, "eo_admin/module_archive", "d", true)(r);
      r.run(3, 1, { initiationId: COMMENT(1) });
      r.run(4, 3);
      r.run(5, 4);
      r.proposal(1, 3);
    },
    answers: ANSWERS,
    calls: [
      { fn: "postScenarioReply", args: [CHAT(1), SYSTEM, RUN(1), "not a reply"] },
      { fn: "postScenarioReply", args: [CHAT(1), SYSTEM, RUN(1), reply()] },
      { fn: "postScenarioReply", args: [CHAT(1), SYSTEM, RUN(2), reply({ testId: CASE(1) })], at: 1 },
      { fn: "postScenarioReply", args: [CHAT(1), SYSTEM, RUN(3), reply({ testId: CASE(2), diagnosis: DIAGNOSIS, questions: [QUESTION, { ...QUESTION, id: "q2", options: ["a", "b", "c"] }] })], at: 2 },
      { fn: "postScenarioReply", args: [CHAT(1), SYSTEM, RUN(3), reply({ testId: CASE(3) })], at: 3 },
      { fn: "postScenarioReply", args: [CHAT(1), SYSTEM, RUN(3), reply({ testId: CASE(4) })], at: 4 },
      { fn: "postScenarioReply", args: [CHAT(1), SYSTEM, RUN(3), reply({ testId: MISSING })], at: 5 },
      { fn: "postScenarioReply", args: [CHAT(1), SYSTEM, RUN(3), reply({ change: CHANGE })], at: 6 },
      { fn: "postScenarioReply", args: [CHAT(1), SYSTEM, RUN(3), reply({ change: { ...CHANGE, code: CODE, manifest: MANIFEST } })], at: 7 },
      { fn: "postScenarioReply", args: [CHAT(1), SYSTEM, RUN(3), reply({ change: { ...CHANGE, manifest: { ...MANIFEST, results: ["green", "red", "grey"] } } })], at: 8 },
      { fn: "postScenarioReply", args: [CHAT(1), SYSTEM, RUN(3), reply({ changeProposalId: PROPOSAL })], at: 9 },
      { fn: "postScenarioReply", args: [CHAT(1), SYSTEM, RUN(3), reply({ changeProposalId: MISSING })], at: 10 },
      { fn: "postScenarioReply", args: [CHAT(3), SYSTEM, RUN(4), reply({ testId: CASE(1), changeProposalId: PROPOSAL })], at: 11 },
      { fn: "postScenarioReply", args: [CHAT(4), SYSTEM, RUN(5), reply({ testId: CASE(1), change: CHANGE })], at: 12 },
    ],
  },
  {
    what: "a case the turn wrote withdrew the approval: EO says so under the reply, once",
    arrange: (r) => {
      r.base();
      r.chat(5, 1, { spec: { scenario: { moduleId: MODULE(1), withdrawnBy: { [RUN(1)]: { moduleId: MODULE(1), change: "edited" }, [RUN(2)]: { moduleId: MODULE(2), change: "added" } } } } });
      r.run(1, 5);
      call(1, 1, "mcp__eo_admin__module_test_save", "a", true)(r);
      r.run(2, 5);
      call(2, 1, "eo_admin/module_test_save", "a", true)(r);
      r.run(3, 1, { status: "running" });
      call(3, 1, "eo_admin/module_test_delete", "z", false)(r);
      r.run(6, 1, { status: "running" });
    },
    answers: ANSWERS,
    calls: [
      { fn: "postScenarioReply", args: [CHAT(5), SYSTEM, RUN(1), reply()] },
      { fn: "postScenarioReply", args: [CHAT(5), SYSTEM, RUN(1), reply()], at: 1 },
      { fn: "postScenarioReply", args: [CHAT(5), SYSTEM, RUN(2), reply()], at: 2 },
      { fn: "recordScenarioApprovalWithdrawal", args: ["module_test_delete", { id: CASE(2) }, { approvalWithdrawn: true, moduleId: MODULE(1) }], at: 3 },
      { fn: "postScenarioReply", args: [CHAT(1), SYSTEM, RUN(3), reply()], at: 4 },
    ],
  },
  {
    what: "a change card: whether a comment is one, the change it proposes, and Apply",
    arrange: (r) => {
      r.base();
      r.run(1, 1, { result: { raw: "{}", parsed: reply({ change: CHANGE }) } });
      r.say(1, 1, { authorType: "agent", runId: RUN(1), kind: "decision" });
      r.run(2, 1, { result: reply({ changeProposalId: PROPOSAL }) });
      r.say(2, 1, { authorType: "agent", runId: RUN(2), kind: "decision" });
      r.run(3, 1, { result: reply({ changeProposalId: MISSING }) });
      r.say(3, 1, { authorType: "agent", runId: RUN(3), kind: "decision" });
      r.run(4, 1, { action: "assist", result: reply({ change: CHANGE }) });
      r.say(4, 1, { authorType: "agent", runId: RUN(4), kind: "decision" });
      r.say(5, 1, { authorType: "agent", runId: RUN(1), kind: "note" });
      r.run(6, 1, { result: { nothing: true } });
      r.say(6, 1, { authorType: "agent", runId: RUN(6), kind: "decision" });
      r.say(7, 1, { authorType: "agent", runId: RUN(1), kind: "decision" });
      r.say(8, 1, { authorType: "agent", runId: RUN(1), kind: "decision" });
      r.say(9, 1, { authorType: "agent", runId: RUN(2), kind: "decision" });
      r.say(10, 4, { authorType: "agent", runId: RUN(1), kind: "decision" });
      r.say(11, 3, { authorType: "agent", runId: RUN(1), kind: "decision" });
      r.say(12, 1, { authorType: "agent", runId: MISSING, kind: "decision" });
      db().run(
        sql`UPDATE items SET spec = ${JSON.stringify({
          scenario: {
            moduleId: MODULE(1),
            changes: {
              [COMMENT(1)]: BASE_NOW(),
              [COMMENT(2)]: { proposalId: PROPOSAL, ...(BASE_NOW() as object) },
              [COMMENT(3)]: { proposalId: MISSING, ...(BASE_NOW() as object) },
              [COMMENT(6)]: BASE_NOW(),
              [COMMENT(7)]: { code: "moved", manifest: "moved" },
              [COMMENT(8)]: (BASE_NOW() as { code: string }).code,
              [COMMENT(9)]: { proposalId: MISSING },
            },
          },
        })} WHERE id = ${CHAT(1)}`,
      );
      db().run(sql`UPDATE items SET spec = ${JSON.stringify({ scenario: { moduleId: MODULE(3), changes: { [COMMENT(10)]: BASE_NOW() } } })} WHERE id = ${CHAT(4)}`);
      r.proposal(1, 2);
    },
    answers: ANSWERS,
    calls: [
      { fn: "isScenarioChangeCard", args: [COMMENT(1)] },
      { fn: "isScenarioChangeCard", args: [COMMENT(4)] },
      { fn: "isScenarioChangeCard", args: [COMMENT(5)] },
      { fn: "isScenarioChangeCard", args: [COMMENT(12)] },
      { fn: "scenarioChangeFor", args: [CHAT(1), COMMENT(1)] },
      { fn: "scenarioChangeFor", args: [CHAT(1), COMMENT(2)] },
      { fn: "scenarioChangeFor", args: [CHAT(1), COMMENT(3)] },
      { fn: "scenarioChangeFor", args: [CHAT(1), COMMENT(4)] },
      { fn: "scenarioChangeFor", args: [CHAT(1), COMMENT(6)] },
      { fn: "scenarioChangeFor", args: [CHAT(1), COMMENT(9)] },
      { fn: "scenarioChangeFor", args: [CHAT(1), MISSING] },
      { fn: "applyScenarioChange", args: [CHAT(1), COMMENT(1)] },
      { fn: "applyScenarioChange", args: [CHAT(1), COMMENT(2)] },
      { fn: "applyScenarioChange", args: [CHAT(1), COMMENT(3)] },
      { fn: "applyScenarioChange", args: [CHAT(1), COMMENT(5)] },
      { fn: "applyScenarioChange", args: [CHAT(1), COMMENT(6)] },
      { fn: "applyScenarioChange", args: [CHAT(1), COMMENT(7)] },
      { fn: "applyScenarioChange", args: [CHAT(1), COMMENT(8)] },
      { fn: "applyScenarioChange", args: [CHAT(1), COMMENT(9)] },
      { fn: "applyScenarioChange", args: [CHAT(4), COMMENT(10)] },
      { fn: "applyScenarioChange", args: [CHAT(3), COMMENT(11)] },
      { fn: "applyScenarioChange", args: [CHAT(1), COMMENT(1)], answers: { saveModule: () => ({ ok: false, reason: 'Another module already uses the slug "mod-1".' }) } },
      {
        fn: "applyScenarioChange",
        args: [CHAT(1), COMMENT(1)],
        answers: {
          saveModule: () => {
            throw new Error("the disk is full");
          },
        },
      },
    ],
  },
  {
    what: "drawing a card with the help chat's cases: removals, replacements, an empty module, a manifest that is not one",
    arrange: (r) => r.base(),
    calls: [
      { fn: "drawModuleChange", args: [null, CHANGE] },
      { fn: "drawModuleChange", args: [MODULE(3), CHANGE] },
      { fn: "drawModuleChange", args: [MODULE(1), CHANGE] },
      { fn: "drawModuleChange", args: [MODULE(2), { ...CHANGE, code: "export default 1" }] },
      { fn: "drawModuleChange", args: [MODULE(1), { ...CHANGE, code: CODE, manifest: MANIFEST }] },
      { fn: "drawModuleChange", args: [MODULE(1), { ...CHANGE, code: CODE }, { tests: [{ description: "red when a check fails", source: "export default async (h) => h.expect(2)" }] }] },
      {
        fn: "drawModuleChange",
        args: [
          MODULE(1),
          { ...CHANGE, code: CODE, manifest: null },
          { tests: [{ description: "red when a check fails", source: "new" }, { description: "brand new", source: "x" }, { description: "green when the checks pass", source: "export default async (h) => h.expect(1)" }], removeTests: [CASE(3), CASE(3)] },
        ],
      },
      { fn: "drawModuleChange", args: [MODULE(1), CHANGE, { removeTests: [CASE(4), MISSING] }] },
      { fn: "drawModuleChange", args: [MODULE(1), CHANGE, { removeTests: [MISSING] }] },
      { fn: "drawModuleChange", args: [MODULE(1), CHANGE, { removeTests: [CASE(1), CASE(2), CASE(3)], requireCases: true }] },
      { fn: "drawModuleChange", args: [MODULE(4), CHANGE, { requireCases: true }] },
      { fn: "drawModuleChange", args: [MODULE(4), CHANGE, { requireCases: true, tests: [{ description: "one", source: "x" }] }] },
      { fn: "drawModuleChange", args: [moduleObject(1, { approvedAt: null }), { ...CHANGE, manifest: { ...MANIFEST, needs: { env: ["BAD-NAME"] } } }] },
      {
        fn: "drawModuleChange",
        args: [
          MODULE(1),
          {
            ...CHANGE,
            manifest: { name: "", description: "", inputs: { pr: { type: "date", description: 5, default: [1] }, n: "x" }, needs: { bin: [""], env: [3], network: "yes" }, results: [], sideEffects: "no", watch: null },
          },
        ],
      },
      { fn: "drawModuleChange", args: [MODULE(1), { ...CHANGE, manifest: { results: ["ok", 4, ""], inputs: [] } }] },
      { fn: "drawModuleChange", args: [MODULE(1), { ...CHANGE, manifest: { name: "n", description: "d", results: "ok", needs: [] } }] },
      { fn: "drawModuleChange", args: [MODULE(1), { ...CHANGE, manifest: ["not", "an", "object"] }] },
      { fn: "drawModuleChange", args: [MODULE(1), { ...CHANGE, manifest: "text" }] },
      { fn: "drawModuleChange", args: [MODULE(1), BARE_CHANGE] },
    ],
  },
  {
    what: "Apply with the help chat's cases: what moved since the card, an empty module, a case that cannot be written",
    arrange: (r) => r.base(),
    answers: ANSWERS,
    calls: [
      { fn: "applyModuleChange", args: [moduleObject(1), CHANGE, null] },
      { fn: "applyModuleChange", args: [moduleObject(1), CHANGE, { code: "moved" }] },
      { fn: "applyModuleChange", args: [moduleObject(1), CHANGE, { ...(BASE_NOW() as object), manifest: "moved" }] },
      { fn: "applyModuleChange", args: [moduleObject(1), CHANGE, { code: "moved", manifest: "moved" }] },
      { fn: "applyModuleChange", args: [moduleObject(1), CHANGE, BASE_NOW()] },
      { fn: "applyModuleChange", args: [moduleObject(1, { approvedAt: null }), { ...CHANGE, manifest: { ...MANIFEST, sideEffects: true } }, BASE_NOW()] },
      { fn: "applyModuleChange", args: [moduleObject(1), { ...CHANGE, manifest: { name: "" } }, BASE_NOW()] },
      { fn: "applyModuleChange", args: [moduleObject(1), { ...CHANGE, manifest: MANIFEST }, BASE_NOW(), { removeTests: [CASE(1)] }] },
      {
        fn: "applyModuleChange",
        args: [
          moduleObject(1),
          CHANGE,
          {
            ...(BASE_NOW() as object),
            removes: {
              [CASE(1)]: { description: "green when the checks pass", case: "edited since" },
              [CASE(9)]: { description: "a case since deleted", case: "h" },
              [CASE(2)]: "not an entry",
              [CASE(4)]: { description: "another module's", case: "h" },
            },
          },
          { removeTests: [CASE(1), CASE(9), CASE(2), CASE(4)] },
        ],
      },
      {
        fn: "applyModuleChange",
        args: [moduleObject(4, FOUR), CHANGE, changeBaseOf(moduleObject(4, FOUR) as unknown as CustomModule), { requireCases: true }],
      },
      { fn: "applyModuleChange", args: [moduleObject(4, { code: "x", manifest: {} }), CHANGE, changeBaseOf({ code: "x", manifest: {} } as unknown as CustomModule), { requireCases: true, tests: [{ description: "one", source: "y" }] }] },
      { fn: "applyModuleChange", args: [moduleObject(1), CHANGE, BASE_NOW(), { removeTests: [CASE(3)] }] },
      { fn: "applyModuleChange", args: [moduleObject(1), CHANGE, REMOVAL_BASE(), { removeTests: [CASE(3)] }] },
      { fn: "applyModuleChange", args: [moduleObject(1), CHANGE, REMOVAL_BASE(), { removeTests: [CASE(2)] }] },
      {
        fn: "applyModuleChange",
        args: [moduleObject(1), CHANGE, BASE_NOW(), { tests: [{ description: "green when the checks pass", source: "export default async (h) => h.expect(1)" }, { description: "brand new", source: "y" }] }],
      },
      {
        fn: "applyModuleChange",
        args: [moduleObject(1), CHANGE, BASE_NOW(), { tests: [{ description: "brand new", source: "y" }] }],
        answers: { putModuleTests: () => [{ ok: false, reason: "That module has been deleted." }] },
      },
      { fn: "applyModuleChange", args: [moduleObject(9), CHANGE, changeBaseOf(moduleObject(9) as unknown as CustomModule)] },
      { fn: "applyModuleChange", args: [moduleObject(1), BARE_CHANGE, BASE_NOW()] },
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
  const item = (given: unknown): Item => {
    if (typeof given !== "string") return given as Item;
    const found = getItem(target, given as Uuid);
    if (found === undefined) throw new Error(`no item ${given}`);
    return found;
  };
  const comment = (given: unknown): Comment => {
    if (typeof given !== "string") return given as Comment;
    const found = getComment(target, given as Uuid);
    if (found === undefined) throw new Error(`no comment ${given}`);
    return found;
  };
  const module = (given: unknown): CustomModule | undefined => {
    if (given === null) return undefined;
    if (typeof given !== "string") return given as CustomModule;
    const found = getModule(target, given);
    if (found === undefined) throw new Error(`no module ${given}`);
    return found;
  };
  const cases = (given: unknown): ChangeCases | undefined => (given === undefined ? undefined : (given as ChangeCases));
  return {
    scenarioModuleIdOf: (conversation: unknown) => scenarioModuleIdOf(item(conversation)),
    scenarioModule: (moduleId: string) => scenarioModule(target, moduleId),
    openScenarioConversation: (given: unknown, projectId: string | null) => openScenarioConversation(target, module(given)!, projectId as Uuid | null),
    liveScenarioConversation: (moduleId: string) => liveScenarioConversation(target, moduleId),
    openScenarioRoom: (given: unknown, projectId: string | null) => openScenarioRoom(target, module(given)!, projectId as Uuid | null),
    clearScenarioRoom: (given: unknown, projectId: string | null) => clearScenarioRoom(target, module(given)!, projectId as Uuid | null),
    numberedCode: (code: string) => numberedCode(code),
    scenarioTaskAppendix: (conversation: unknown) => scenarioTaskAppendix(target, item(conversation)),
    isScenarioChangeCard: (given: unknown) => isScenarioChangeCard(target, comment(given)),
    scenarioTurnOn: (moduleId: string, which: "active" | "running") => scenarioTurnOn(target, moduleId, which),
    scenarioModuleWriteRefusal: (tool: string, args: unknown) => scenarioModuleWriteRefusal(target, tool, args),
    scenarioResultProblem: (conversation: unknown, result: unknown) => scenarioResultProblem(target, item(conversation), result),
    recordScenarioApprovalWithdrawal: (tool: string, args: unknown, data: unknown) => recordScenarioApprovalWithdrawal(target, tool, args, data),
    moduleWritesIn: (events: RunEvent[]) => moduleWritesIn(events),
    postScenarioReply: (conversation: unknown, agentId: string, runId: string, parsed: unknown) => postScenarioReply(target, item(conversation), agentId as Uuid, runId as Uuid, parsed),
    scenarioApprovalWithdrawn: (conversation: unknown, given: unknown) => scenarioApprovalWithdrawn(item(conversation), comment(given)),
    scenarioChangeFor: (conversation: unknown, commentId: string) => scenarioChangeFor(target, item(conversation), commentId),
    applyScenarioChange: (conversation: unknown, commentId: string) => applyScenarioChange(target, item(conversation), commentId as Uuid),
    canonical: (...args: unknown[]) => (args.length > 1 ? canonical(args[0], args[1] as number) : canonical(args[0])),
    sameManifest: (a: unknown, b: unknown) => sameManifest(a, b),
    changeBaseOf: (given: unknown) => changeBaseOf(given as CustomModule),
    renderCodeDiff: (before: string, after: string) => renderCodeDiff(before, after),
    renderManifestDiff: (before: unknown, after: unknown) => renderManifestDiff(before, after),
    drawModuleChange: (given: unknown, change: Parameters<typeof drawModuleChange>[2], given2?: unknown) => drawModuleChange(target, module(given), change, cases(given2)),
    applyModuleChange: (given: unknown, change: Parameters<typeof applyModuleChange>[2], base: unknown, given2?: unknown) =>
      applyModuleChange(target, module(given)!, change, base, cases(given2)),
    appliedChangeNote: (applied: AppliedModuleChange) => appliedChangeNote(applied),
    architectAgent: () => architectAgent(target) ?? null,
    itemCounts: () => itemCounts(target),
    holdingPhrase: (counts: Record<string, number>, stepId: string) => holdingPhrase(counts, stepId),
  };
}

let handle: DbHandle;
/** The rows of a migrated database every case starts from. */
let born: Record<string, unknown[]>;
const db = (): Db => handle.db;

beforeAll(() => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  handle = openMigratedTestDb();
  // Only what a case needs and what holds no moment of its own: the seeded `discussions` pipeline
  // with its off-board steps, and the key counters.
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
 * `applyModuleChange`'s own transaction, written down as two questions as
 * `recordTransactions` writes one — that one only: the transactions the ported writes open
 * (`postComment`, `createItem`, `updateItem`) are the store's, and those the asked writes open
 * are theirs. Told apart by the frame that opened it.
 */
function recordApplyTransaction(target: Db, recording: () => boolean): () => void {
  const original = target.transaction.bind(target);
  const begin = askedOf("transaction", () => undefined);
  const end = askedOf("transaction.end", (_how: string) => undefined);
  const replaced = ((work: Parameters<Db["transaction"]>[0], config?: Parameters<Db["transaction"]>[1]) => {
    const opener = new Error().stack?.split("\n")[2] ?? "";
    if (!recording() || !/\bapplyModuleChange\b/.test(opener)) return original(work, config);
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
  let recording = false;
  const stops = [
    onCommentPosted(target, (posted, context) => heard.fired.push({ bus: "commentPosted", comment: posted, context })),
    onCommentPinned(target, (pinned) => heard.fired.push({ bus: "commentPinned", pinned })),
    onCommentsRemoved(target, (itemId) => heard.fired.push({ bus: "commentsRemoved", itemId })),
    onMentionSettled(target, (settled) => heard.fired.push({ bus: "mentionSettled", settled })),
    onTransitionApplied(target, (transition) => heard.fired.push({ bus: "transitionApplied", transition })),
    observeShellEffects(target, new Set(), (effect) => heard.effects.push(effect)),
    onPush("messages:changed", (payload) => heard.pushes.push({ channel: "messages:changed", payload })),
    onPush("config:changed", (payload) => heard.pushes.push({ channel: "config:changed", payload })),
    recordApplyTransaction(target, () => recording),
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
      beginRecording(target, { ...recordedCase.answers, ...call.answers });
      recording = true;
      try {
        const returned = (fn as (...rest: unknown[]) => unknown)(...(structuredClone(args) as unknown[]));
        if (returned === undefined) recorded.undefined = true;
        else recorded.returned = JSON.parse(JSON.stringify(returned)) as unknown;
      } catch (error) {
        recorded.threw = error instanceof Error ? error.message : String(error);
      } finally {
        recording = false;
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

const BUILD_FUNCTIONS = [
  "scenarioModuleIdOf",
  "scenarioModule",
  "openScenarioConversation",
  "liveScenarioConversation",
  "openScenarioRoom",
  "clearScenarioRoom",
  "numberedCode",
  "scenarioTaskAppendix",
  "isScenarioChangeCard",
  "scenarioTurnOn",
  "scenarioModuleWriteRefusal",
  "scenarioResultProblem",
  "recordScenarioApprovalWithdrawal",
  "moduleWritesIn",
  "postScenarioReply",
  "scenarioApprovalWithdrawn",
  "scenarioChangeFor",
  "applyScenarioChange",
  "canonical",
  "sameManifest",
  "changeBaseOf",
  "renderCodeDiff",
  "renderManifestDiff",
  "drawModuleChange",
  "applyModuleChange",
  "appliedChangeNote",
  "architectAgent",
  "itemCounts",
  "holdingPhrase",
];

it("records what a module's scenario chat and its change card do, as apps/shell's roles must", () => {
  const cases = CASES.map((recordedCase) => record(handle.db, recordedCase));
  // Every function this recording ports is called by some case, and nothing else is.
  const called = new Set(CASES.flatMap((recordedCase) => recordedCase.calls.map((call) => call.fn)));
  expect([...called].sort()).toEqual([...BUILD_FUNCTIONS].sort());
  expect(Object.keys(functions(handle.db)).sort()).toEqual([...BUILD_FUNCTIONS].sort());
  holdTo("ported-roles-build.json", { functions: BUILD_FUNCTIONS, tables: TABLES, cases });
});
