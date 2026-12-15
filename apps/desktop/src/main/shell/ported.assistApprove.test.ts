import { LOCAL_PERSON_ID, type IpcChannel, type Uuid } from "@eo/core";
import { sql } from "drizzle-orm";
import { afterAll, beforeAll, it, vi } from "vitest";
import type { Db, DbHandle } from "../db/client.js";
import { getModule, listModuleTests, moduleTestFingerprint } from "../db/repos/index.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import type { EngineHandle } from "../ipc/domainCommands.js";
import { bridgePushChannels } from "../ipc/push.js";
import { clearHandlerRegistry, dispatchIpc } from "../ipc/registry.js";
import { fakePlatform } from "../testing/platform.js";
import { holdTo } from "../testing/portedRecorder.js";
import { removeScratch } from "../testing/scratch.js";

/**
 * W8 LC-1 (rust/W8.md): Approve and publish on a draft card and Publish on a trial's publish card,
 * recorded for `rust/eo-core/src/core/channels/assist_approve.rs` and what it reaches
 * (`core::trials::publish_card`, `channels::modules::judge_with`, `assist_publish`'s save).
 *
 * The real backend: `registerAllHandlers` on a migrated database, each press through
 * `dispatchIpc`, and each assistant turn written as the supervisor writes one — the run's answer,
 * its message and its card — the clock stopped at the press's `now`. Two stand-ins, every
 * question asked of them recorded in one list with what they answered: the module test runner
 * (`createModuleTestRunner`, which in a test has no module host), answering each module as the
 * press's `runs` says, with the fingerprint of what is saved; and the engine, which nudges and
 * discards a published trial (`engine.discardTrial`, the core's own discard, which
 * `ported.assistChannels.test.ts` records apart).
 *
 * apps/shell's `tests/ported/assist_approve.rs` replays every case through the Rust.
 */

type Behaviour = "pass" | "fail" | "low" | "none";

const stand = vi.hoisted(() => ({
  asked: [] as { fn: string; args: unknown[]; returned?: unknown }[],
  runs: {} as Record<string, string>,
  answer: (_moduleId: string): unknown => null,
}));

vi.mock("../modules/moduleTestRunner.js", async (importOriginal) => ({
  ...(await importOriginal<object>()),
  createModuleTestRunner: () => ({
    run: (moduleId: string) => {
      const returned = stand.answer(moduleId);
      stand.asked.push({ fn: "runTests", args: [moduleId], returned });
      return Promise.resolve(returned);
    },
    schedule: () => {},
    dispose: () => {},
  }),
}));

const NOW = 1_750_000_000_000;
const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;

const PROJECT = id(0x91);
const TYPE = id(0x71);
const CHAT_TYPE = id(0x72);
const PIPE = id(0x51);
const S_TODO = id(0x61);
const S_LIVE_DEPLOY = id(0x62);
const WORKSPACE = id(0xa2);
const ASSISTANT = id(0xe1);
const DEPLOY = id(0xd1);
const NOTIFY = id(0xd4);
const STOP = id(0xb1);

const item = (base: number, n: number): string => id(0x10000 + base * 0x100 + n);
const comment = (base: number, n: number): string => id(0x20000 + base * 0x100 + n);
const run = (base: number, n: number): string => id(0x40000 + base * 0x100 + n);

/** Every table the presses read or write. */
const TABLES = [
  "app_settings",
  "people",
  "projects",
  "item_types",
  "agents",
  "workspaces",
  "pipelines",
  "pipeline_steps",
  "step_routes",
  "pipeline_versions",
  "modules",
  "module_versions",
  "module_tests",
  "module_trial_grants",
  "key_counters",
  "items",
  "item_deps",
  "transitions",
  "comments",
  "comment_mentions",
  "runs",
  "trial_rounds",
  "trial_outcomes",
  "trial_stops",
] as const;

const CHANNELS: IpcChannel[] = ["assist:approveAndPublish", "assist:publishTrial"];

const manifest = (name: string, result: string) => ({
  name,
  description: `${name}s.`,
  inputs: {},
  needs: { bin: [], env: [], network: false, item: false, comment: false, attach: false, create: false },
  results: [result],
  sideEffects: false,
});

const step = (stepId: string, position: number, name: string, extra: Record<string, unknown> = {}) => ({
  id: stepId,
  position,
  name,
  type: "user",
  agent: null,
  entryAction: null as string | null,
  instructionsSummary: null,
  isTerminal: false,
  planMode: false,
  ...extra,
});

/** A person's Check, `modules` run in turn, then Done — or Dropped if the person rejects it. */
function draft(target: Record<string, unknown>, modules: [string, string, string][], first = "check", extra: Record<string, unknown> = {}) {
  const ran = modules.map(([stepId, name, moduleId], n) => step(stepId, n + 1, name, { type: "module", entryAction: moduleId }));
  const after = (n: number) => (n + 1 < modules.length ? modules[n + 1]![0] : "done");
  return {
    rationale: "A person checks it, then the modules run.",
    entryStepId: first,
    target,
    ...extra,
    steps: [step(first, 0, "Check"), ...ran, step("done", modules.length + 1, "Done", { isTerminal: true }), step("dropped", modules.length + 2, "Dropped", { isTerminal: true })],
    routes: [
      { fromStepId: first, resultKey: "approve", label: "Approve", tone: "success", target: modules.length > 0 ? modules[0]![0] : "done", position: 0 },
      { fromStepId: first, resultKey: "reject", label: "Reject", tone: "danger", target: "dropped", position: 1 },
      ...modules.map(([stepId, , moduleId], n) => ({
        fromStepId: stepId,
        resultKey: moduleId === DEPLOY ? "deployed" : "notified",
        label: moduleId === DEPLOY ? "Deployed" : "Notified",
        tone: "success",
        target: after(n),
        position: 0,
      })),
    ],
  };
}

const PLAN = {
  items: [{ key: "login", title: "Fix the login", body: "The login form rejects valid passwords.", type: "story", workspaceId: null, expected: { stepId: "check", criteria: "it reaches a person" } }],
  steps: [{ stepId: "deploy", mode: "mocked", reason: "It deploys to production.", mocks: [{ item: "login", resultKey: "deployed", output: "Deployed to staging." }] }],
};

interface Turn {
  run: number;
  message: number;
  at: number;
  output: Record<string, unknown>;
  /** The last comment is the draft's card (`decision`); a reply with `cards` has its message for one. */
  card?: boolean;
}

type Step =
  | { do: "press"; channel: IpcChannel; card: number; now?: number; runs?: Record<string, Behaviour>; extra?: Record<string, unknown> }
  | { do: "turn"; turn: Turn }
  | { do: "sql"; statements: string[] };

interface Case {
  what: string;
  /** Delivery runs Deploy, so a trial is given a copy of it. */
  live?: boolean;
  steps: Step[];
}

const turn = (run: number, message: number, at: number, output: Record<string, unknown>, card = true): Step => ({ do: "turn", turn: { run, message, at, output, card } });
const reply = (message: string, body: unknown, trial?: unknown) => ({ message, questions: [], proposals: [], draft: body, ...(trial === undefined ? {} : { trial }) });
const approve = (card: number, runs: Record<string, Behaviour>, extra: Record<string, unknown> = {}, now?: number): Step => ({
  do: "press",
  channel: "assist:approveAndPublish",
  card,
  runs,
  extra,
  ...(now === undefined ? {} : { now }),
});

const CASES: Case[] = [
  {
    what: "assist:approveAndPublish: refused for what is not a card, for modules whose tests did not run or failed, for coverage not confirmed; then approved and created",
    steps: [
      turn(1, 2, 30, reply("Here is Hotfix, with Deploy and Notify.", draft({ newPipeline: "Hotfix" }, [["deploy", "Deploy", DEPLOY], ["notify", "Notify", NOTIFY]]))),
      approve(2, {}),
      approve(3, { [DEPLOY]: "none", [NOTIFY]: "fail" }),
      approve(3, { [DEPLOY]: "pass", [NOTIFY]: "low" }),
      approve(3, { [DEPLOY]: "pass", [NOTIFY]: "low" }, { acknowledgeLowCoverage: [NOTIFY] }, NOW + 100),
      approve(3, { [DEPLOY]: "pass", [NOTIFY]: "pass" }, {}, NOW + 200),
      approve(3, {}, { acknowledgeLowCoverage: "all" }),
    ],
  },
  {
    what: "assist:approveAndPublish into the pipeline that exists, renamed and given an icon",
    steps: [
      turn(1, 2, 30, reply("Delivery, with Deploy after To do.", draft({ pipelineId: PIPE }, [["deploy", "Deploy", DEPLOY]], S_TODO, { name: "Delivery Two", icon: "boxes" }))),
      approve(3, { [DEPLOY]: "pass" }, {}, NOW + 100),
    ],
  },
  {
    what: "assist:publishTrial: refused for what is not its card and while a test item has not ended where expected; then published with the tested copy in the module's place, and spent",
    live: true,
    steps: [
      turn(1, 2, 30, reply("Here is a Hotfix pipeline.", draft({ newPipeline: "Hotfix" }, [["deploy", "Deploy", DEPLOY]]), PLAN)),
      { do: "press", channel: "assist:approveDesign", card: 3 },
      turn(2, 4, NOW + 100, { message: "Round 1 is on Check, as expected. Publish it?", questions: [], proposals: [], cards: [{ kind: "trialPublish" }] }, false),
      { do: "press", channel: "assist:publishTrial", card: 4, now: NOW + 150 },
      {
        do: "sql",
        statements: [
          `INSERT INTO trial_stops (id, trial_pipeline_id, guard, comment_id, created_at, choice, answered_at, answered_after_round)
           SELECT '${STOP}', pipelines.id, 'rounds', '${comment(3, 1)}', ${NOW + 160}, NULL, NULL, NULL FROM pipelines WHERE pipelines.trial_at IS NOT NULL`,
        ],
      },
      { do: "press", channel: "assist:publishTrial", card: 5, now: NOW + 200, runs: { "*": "pass" } },
      { do: "sql", statements: [`UPDATE trial_stops SET choice = 'Keep going', answered_at = ${NOW + 250}, answered_after_round = 1`] },
      { do: "press", channel: "assist:publishTrial", card: 5, now: NOW + 300, runs: { "*": "fail" }, extra: { index: 0 } },
      { do: "press", channel: "assist:publishTrial", card: 5, now: NOW + 400, runs: { "*": "pass" } },
      { do: "press", channel: "assist:publishTrial", card: 5, now: NOW + 500, runs: { "*": "pass" } },
      { do: "press", channel: "assist:publishTrial", card: 5, now: NOW + 600, extra: { index: 1.5 } },
    ],
  },
];

// ---------------------------------------------------------------------------------------------
// The rows.

const CODE = (result: string) => `export default async function run() { return { ok: true, result: "${result}" }; }`;

function arrange(db: Db, recordedCase: Case, base: number): void {
  const chat = item(base, 1);
  const setting = (key: string, value: unknown) => db.run(sql`INSERT OR REPLACE INTO app_settings (key, value, updated_at) VALUES (${key}, ${JSON.stringify(value)}, 0)`);
  db.run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${LOCAL_PERSON_ID}, 'You', 1, 0)`);
  db.run(sql`INSERT INTO projects (id, name, key_prefix, created_at, updated_at) VALUES (${PROJECT}, 'Shop', 'SHOP', 1, 1)`);
  db.run(
    sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at)
        VALUES (${TYPE}, ${PROJECT}, 'developer', 'story', 'Story', 'Stories', 0, '[]', '{}', 1)`,
  );
  db.run(
    sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at)
        VALUES (${CHAT_TYPE}, ${null}, 'eo', 'conversation', 'Conversation', 'Conversations', 0, '[]', '{}', 1)`,
  );
  db.run(
    sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, updated_at)
        VALUES (${ASSISTANT}, 'System', 'system', 'claude', 'm', 'x', '{"effort":"high"}', 1, 0)`,
  );
  db.run(
    sql`INSERT INTO workspaces (id, project_id, kind, config, position, created_at, updated_at)
        VALUES (${WORKSPACE}, ${PROJECT}, 'folder', '{"path":"/tmp"}', 0, 1, 1)`,
  );
  db.run(sql`INSERT INTO pipelines (id, project_id, name, entry_step_id, created_at, updated_at) VALUES (${PIPE}, ${PROJECT}, 'Delivery', ${S_TODO}, 1, 1)`);
  db.run(sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, is_terminal) VALUES (${S_TODO}, ${PIPE}, 0, 'To do', 'user', 0)`);
  if (recordedCase.live === true) {
    db.run(sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, entry_action, is_terminal) VALUES (${S_LIVE_DEPLOY}, ${PIPE}, 1, 'Deploy', 'module', ${DEPLOY}, 0)`);
  }
  for (const [moduleId, slug, name, result, n] of [
    [DEPLOY, "deploy", "Deploy", "deployed", 0],
    [NOTIFY, "notify", "Notify", "notified", 1],
  ] as const) {
    db.run(
      sql`INSERT INTO modules (id, slug, name, description, code, manifest, original_script, source, approved_at, created_at, updated_at, archived_at)
          VALUES (${moduleId}, ${slug}, ${name}, ${`${name}s.`}, ${CODE(result)}, ${JSON.stringify(manifest(name, result))}, ${null}, 'architect', ${null}, 5, 5, ${null})`,
    );
    db.run(
      sql`INSERT INTO module_versions (id, module_id, number, name, description, code, manifest, tests, approved_at, created_at)
          VALUES (${id(0xe00 + n)}, ${moduleId}, 1, ${name}, ${`${name}s.`}, ${CODE(result)}, ${JSON.stringify(manifest(name, result))}, '[]', ${null}, 5)`,
    );
    db.run(sql`INSERT INTO module_tests (id, module_id, description, source, created_at, updated_at) VALUES (${id(0xf00 + n)}, ${moduleId}, ${`${slug}s`}, 'test("it runs", () => {})', 6, 6)`);
  }
  setting("ui.activeProjectId", PROJECT);
  db.run(
    sql`INSERT INTO items (id, key, type_id, title, body, project_id, spec, pipeline_id, step_id, archived_at, created_at, updated_at)
        VALUES (${chat}, ${`ASK-${base}`}, ${CHAT_TYPE}, 'Chat', ${null}, ${PROJECT}, '{}', 'discussions', 'assist', ${null}, 20, 20)`,
  );
  db.run(
    sql`INSERT INTO comments (id, item_id, author_type, author_id, run_id, parent_id, body, kind, options, attachments, pinned, pinned_at, created_at)
        VALUES (${comment(base, 1)}, ${chat}, 'human', ${LOCAL_PERSON_ID}, ${null}, ${null}, 'Make me a Hotfix pipeline.', 'note', ${null}, '[]', 0, ${null}, 25)`,
  );
}

/** A finished assistant turn, as the supervisor writes one: the run's answer, its message, then its card. The rows written. */
function written(db: Db, base: number, { run: runN, message, at, output, card }: Turn): Record<string, unknown[]> {
  const chat = item(base, 1);
  db.run(
    sql`INSERT INTO runs (id, item_id, agent_id, action, step_id, status, initiation_id, result, started_at, ended_at, synced_seq, updated_at)
        VALUES (${run(base, runN)}, ${chat}, ${ASSISTANT}, 'assist', 'assist', 'succeeded', ${comment(base, 1)},
                ${JSON.stringify({ parsed: output })}, ${at - 2}, ${at - 1}, -1, ${at})`,
  );
  const said = (n: number, body: string, kind: string) =>
    db.run(
      sql`INSERT INTO comments (id, item_id, author_type, author_id, run_id, parent_id, body, kind, options, attachments, pinned, pinned_at, created_at)
          VALUES (${comment(base, n)}, ${chat}, 'agent', ${ASSISTANT}, ${run(base, runN)}, ${comment(base, 1)}, ${body}, ${kind}, ${null}, '[]', 0, ${null}, ${at})`,
    );
  said(message, output.message as string, "note");
  if (card === true) said(message + 1, (output.draft as { rationale: string }).rationale, "decision");
  // A reply's cards are one comment of their own, the last its run said.
  if (output.cards !== undefined) said(message + 1, "**Publish Hotfix** as it was tested.", "decision");
  return {
    runs: db.all(sql`SELECT * FROM runs WHERE id = ${run(base, runN)}`),
    comments: db.all(sql`SELECT * FROM comments WHERE id IN (${comment(base, message)}, ${comment(base, message + 1)}) ORDER BY rowid`),
  };
}

// ---------------------------------------------------------------------------------------------
// The stand-ins.

const copied = (args: unknown[]): unknown[] => JSON.parse(JSON.stringify(args)) as unknown[];

const unexpected = (fn: string) => (): never => {
  throw new Error(`the stand-in engine was asked ${fn}`);
};

let deletedOf: (trialPipelineId: string) => Uuid[] = () => [];

const engine: EngineHandle = {
  resumeItem: unexpected("resumeItem"),
  cancelRun: unexpected("cancelRun"),
  steerRun: unexpected("steerRun"),
  pause: unexpected("pause"),
  resume: unexpected("resume"),
  isPaused: unexpected("isPaused"),
  dispatchBlockerFor: unexpected("dispatchBlockerFor"),
  activeRunCount: unexpected("activeRunCount"),
  finishingRunCount: unexpected("finishingRunCount"),
  notifyStateChange: (...args: unknown[]) => void stand.asked.push({ fn: "notifyStateChange", args: copied(args) }),
  itemLock: {
    isHeld: unexpected("itemLock.isHeld"),
    tryClaim: unexpected("itemLock.tryClaim"),
    release: unexpected("itemLock.release"),
  } as unknown as EngineHandle["itemLock"],
  offerWork: unexpected("offerWork"),
  prewarmConversation: unexpected("prewarmConversation"),
  suggestedReplyMade: unexpected("suggestedReplyMade"),
  // The core's own discard (`core.channels.discardTrial`), answered without deleting: the replay
  // answers the same from this recording.
  discardTrial: (input: { trialPipelineId: string }) => {
    const returned = { ok: true, deletedItemIds: deletedOf(input.trialPipelineId), leftoverWorktrees: [] };
    stand.asked.push({ fn: "discardTrial", args: [input.trialPipelineId], returned });
    return Promise.resolve(returned);
  },
} as EngineHandle;

/** The answer a module's run gives, as the press's `runs` says: the fingerprint is of what is saved. */
function answerOf(db: Db, moduleId: string): unknown {
  const behaviour = (stand.runs[moduleId] ?? stand.runs["*"] ?? "none") as Behaviour;
  if (behaviour === "none") return { run: null, problem: "The module host is not available in this build." };
  const module = getModule(db, moduleId)!;
  const tests = listModuleTests(db, moduleId);
  const passed = behaviour !== "fail";
  return {
    run: {
      ranAt: NOW,
      cases: tests.map((test) => ({ id: test.id, description: test.description, passed, failure: passed ? null : "expected deployed, got nothing", durationMs: 3 })),
      coverage: { lines: { covered: behaviour === "low" ? 5 : 9, total: 10, percent: behaviour === "low" ? 50 : 90 } },
      problem: null,
    },
    fingerprint: moduleTestFingerprint(module, tests),
    problem: null,
  };
}

// ---------------------------------------------------------------------------------------------
// Recording.

let handle: DbHandle;
let scratch: string;

beforeAll(async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  handle = openMigratedTestDb();
  const platform = fakePlatform();
  scratch = platform.userDataPath;
  stand.answer = (moduleId) => answerOf(handle.db, moduleId);
  deletedOf = (trialPipelineId) => handle.db.all<{ id: string }>(sql`SELECT id FROM items WHERE pipeline_id = ${trialPipelineId} ORDER BY rowid`).map((row) => row.id as Uuid);
  const { registerAllHandlers } = await import("../ipc/handlers.js");
  registerAllHandlers(handle.db, engine, { platform });
});

afterAll(() => {
  clearHandlerRegistry();
  handle.close();
  removeScratch(scratch);
});

const UUIDS = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/g;

const authored = (value: string): boolean => value.startsWith("01900000-0000-7000-8000-") || value === LOCAL_PERSON_ID;

/** A trial copy's slug, which ends in the last eight of its minted id (`forkModuleForTrial`). */
const TRIAL_SLUG = /-trial-([0-9a-f]{8})$/;
const FINGERPRINT = "<the fingerprint of what is saved>";

/** The ids a write minted renamed in order of first appearance, as `ported.trialLoop.test.ts` renames them. */
function steadied<T>(recorded: T): T {
  const names = new Map<string, string>();
  const rename = (value: unknown): unknown => {
    if (typeof value === "string") {
      const renamed = value.replace(UUIDS, (inside) => {
        if (authored(inside)) return inside;
        const name = names.get(inside) ?? `0000ffff-0000-7000-8000-${String(names.size + 1).padStart(12, "0")}`;
        names.set(inside, name);
        return name;
      });
      return renamed.replace(TRIAL_SLUG, (whole, tail: string) => {
        const named = [...names].find(([minted]) => minted.endsWith(tail));
        return named === undefined ? whole : `-trial-${named[1].slice(-8)}`;
      });
    }
    if (Array.isArray(value)) return value.map(rename);
    // A run's fingerprint hashes its cases' ids, which a trial copy mints anew: it is named, and
    // the replay hands the press the fingerprint of what it saved, as `answerOf` does here.
    if (typeof value === "object" && value !== null) return Object.fromEntries(Object.entries(value).map(([key, entry]) => [key, key === "fingerprint" && typeof entry === "string" ? FINGERPRINT : rename(entry)]));
    return value;
  };
  return rename(recorded) as T;
}

function snapshot(db: Db): Record<string, unknown[]> {
  return Object.fromEntries(TABLES.map((table) => [table, db.all(sql.raw(`SELECT * FROM "${table}" ORDER BY rowid`))]));
}

async function record(db: Db, recordedCase: Case, base: number): Promise<unknown> {
  db.run(sql`PRAGMA foreign_keys = OFF`);
  for (const table of [...TABLES].reverse()) db.run(sql.raw(`DELETE FROM "${table}"`));
  arrange(db, recordedCase, base);
  db.run(sql`PRAGMA foreign_keys = ON`);
  const tables = snapshot(db);

  let pushes: unknown[] = [];
  const bridge = bridgePushChannels({ send: (wireChannel, payload) => pushes.push({ channel: wireChannel.replace(/^push:/, ""), payload }) });
  const steps: Record<string, unknown>[] = [];
  try {
    for (const recordedStep of recordedCase.steps) {
      if (recordedStep.do === "turn") {
        steps.push({ do: "turn", rows: written(db, base, recordedStep.turn) });
        continue;
      }
      if (recordedStep.do === "sql") {
        for (const statement of recordedStep.statements) db.run(sql.raw(statement));
        steps.push({ do: "sql", statements: recordedStep.statements });
        continue;
      }
      const now = recordedStep.now ?? NOW;
      stand.asked = [];
      stand.runs = recordedStep.runs ?? {};
      pushes = [];
      const payload = { conversationId: item(base, 1), messageId: comment(base, recordedStep.card), ...(recordedStep.extra ?? {}) };
      vi.useFakeTimers({ toFake: ["Date"], now });
      let result: unknown;
      try {
        result = await dispatchIpc(recordedStep.channel, payload);
      } finally {
        vi.useRealTimers();
      }
      steps.push({
        do: "press",
        channel: recordedStep.channel,
        payload,
        now,
        result: JSON.parse(JSON.stringify(result ?? null)) as unknown,
        asked: JSON.parse(JSON.stringify(stand.asked)) as unknown,
        pushes: JSON.parse(JSON.stringify(pushes)) as unknown,
      });
    }
  } finally {
    bridge();
  }
  return { what: recordedCase.what, tables, steps, after: snapshot(db) };
}

it("records what Approve and publish and a trial's Publish answer, write, push and ask, as the Rust must", async () => {
  const cases: unknown[] = [];
  let base = 1;
  for (const recordedCase of CASES) cases.push(await record(handle.db, recordedCase, base++));
  holdTo("ported-assist-approve.json", steadied({ tables: TABLES, channels: CHANNELS, cases }));
});
