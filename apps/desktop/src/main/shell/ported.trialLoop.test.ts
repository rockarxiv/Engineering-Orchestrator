import { LOCAL_PERSON_ID, type Uuid } from "@eo/core";
import { sql } from "drizzle-orm";
import { afterAll, beforeAll, it, vi } from "vitest";
import type { Db, DbHandle } from "../db/client.js";
import { getItem } from "../db/repos/index.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import type { EngineHandle } from "../ipc/domainCommands.js";
import { bridgePushChannels } from "../ipc/push.js";
import { clearHandlerRegistry, dispatchIpc } from "../ipc/registry.js";
import { fakePlatform } from "../testing/platform.js";
import { holdTo } from "../testing/portedRecorder.js";
import { removeScratch } from "../testing/scratch.js";
import { continueTrialLoop, proposedTrialProblem } from "../trials/design.js";
import { installTrialLoop } from "../trials/loop.js";

/**
 * W8 LC-1 (rust/W8.md): the trial's test-fix loop, recorded for `rust/eo-core/src/core/trials/
 * design.rs`' `continue_trial_loop` and what it reaches (`making.rs`' `forkModuleForTrial` and
 * `templateStepIdsProblem`, `save.rs`).
 *
 * The real backend: `registerAllHandlers` on a migrated database, Approve design pressed through
 * `dispatchIpc`, and each later assistant turn written as the supervisor writes one — the run's
 * answer, its message and its draft card — then handed to `continueTrialLoop` as the developer
 * pack's wiring hands it, the clock stopped at the step's `now`. Only the engine is a stand-in,
 * every question asked of it recorded. Before a turn's rows are written, the supervisor's question
 * of it while it is open (`proposedTrialProblem`, EO-833), for the core's own answer to it
 * wherever it runs (rust/W8.md LE-2): Approve design's work, done and taken back.
 *
 * apps/shell's `tests/ported/trial_loop.rs` replays every case through the Rust.
 */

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
const MODULE = id(0xd1);
const CONFLICT = id(0xc1);

/** Every table the loop reads or writes. */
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
  "pipeline_update_conflicts",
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

const MANIFEST = {
  name: "Deploy",
  description: "Deploys the build.",
  inputs: {},
  needs: { bin: [], env: [], network: false, item: false, comment: false, attach: false, create: false },
  results: ["deployed"],
  sideEffects: true,
};

const step = (stepId: string, position: number, name: string, extra: Record<string, unknown> = {}) => ({
  id: stepId,
  position,
  name,
  type: "user",
  agent: null,
  entryAction: null as string | null,
  instructionsSummary: null as string | null,
  isTerminal: false,
  planMode: false,
  ...extra,
});

/** A person's Check, the Deploy module, then Done — or Dropped if the person rejects it. `extra` steps are a change to the design. */
function draft(check: string | null, extra: ReturnType<typeof step>[] = []) {
  return {
    rationale: "A person checks it, then it is deployed.",
    entryStepId: "check",
    target: { newPipeline: "Hotfix" },
    steps: [
      step("check", 0, "Check", { instructionsSummary: check }),
      step("deploy", 1, "Deploy", { type: "module", entryAction: MODULE }),
      step("done", 2, "Done", { isTerminal: true }),
      step("dropped", 3, "Dropped", { isTerminal: true }),
      ...extra,
    ],
    routes: [
      { fromStepId: "check", resultKey: "approve", label: "Approve", tone: "success", target: "deploy", position: 0 },
      { fromStepId: "check", resultKey: "reject", label: "Reject", tone: "danger", target: "dropped", position: 1 },
      { fromStepId: "deploy", resultKey: "deployed", label: "Deployed", tone: "success", target: "done", position: 0 },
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
  output: unknown;
}

type Step =
  | { do: "press"; channel: "assist:approveDesign"; card: number; now?: number }
  | { do: "turn"; turn: Turn }
  | { do: "loop"; cards: number[]; now?: number }
  | { do: "sql"; statements: string[] }
  | { do: "problem"; turn: Turn; now?: number };

interface Case {
  what: string;
  /** Delivery runs the module, so a trial is given a copy of it. */
  live: boolean;
  /** An update held for Delivery, whose chat is this one, and whose template version is gone. */
  held?: boolean;
  steps: Step[];
}

const turn = (run: number, message: number, at: number, output: unknown): Step => ({ do: "turn", turn: { run, message, at, output } });
/** `proposedTrialProblem`, asked while the turn is open (EO-833, rust/W8.md LE-2): before its rows are written. */
const problem = (run: number, message: number, at: number, output: unknown): Step => ({ do: "problem", turn: { run, message, at, output } });
const reply = (message: string, body: unknown, trial?: unknown) => ({ message, questions: [], proposals: [], draft: body, ...(trial === undefined ? {} : { trial }) });

const CASES: Case[] = [
  {
    what: "a draft revised within the design is applied and the next round started; one that changes it waits on a card, and so does the next",
    live: true,
    steps: [
      problem(1, 2, 30, reply("Here is a Hotfix pipeline.", draft(null), PLAN)),
      problem(1, 2, 30, reply("Here is a Hotfix pipeline, untested.", draft(null))),
      problem(1, 2, 30, reply("Here is a Hotfix pipeline.", draft(null), { ...PLAN, steps: [{ stepId: "nowhere", mode: "mocked", reason: "No such step.", mocks: [] }] })),
      turn(1, 2, 30, reply("Here is a Hotfix pipeline.", draft(null), PLAN)),
      { do: "press", channel: "assist:approveDesign", card: 3 },
      // The design card itself, from before the trial: not the loop's.
      { do: "loop", cards: [3] },
      turn(2, 4, NOW + 100, reply("Same design, the check said better.", draft("A person checks the fix."))),
      { do: "loop", cards: [5, 3] },
      { do: "loop", cards: [5], now: NOW + 200 },
      turn(3, 6, NOW + 300, reply("I added a notify step.", draft("A person checks the fix.", [step("notify", 4, "Notify")]))),
      { do: "loop", cards: [7], now: NOW + 400 },
      turn(4, 8, NOW + 500, reply("Back to the approved shape.", draft("A person checks the fix."))),
      { do: "loop", cards: [9], now: NOW + 600 },
    ],
  },
  {
    what: "a module whose grant was withdrawn is a change to the design; a module nobody runs live is the trial's own",
    live: false,
    steps: [
      // A guardrail that allows no round: the trial could not be started, so the turn is told.
      { do: "sql", statements: [`INSERT INTO app_settings (key, value, updated_at) VALUES ('engine.guards', '{"trialRoundsPerDraft":0}', 0)`] },
      problem(1, 2, 30, reply("Here is a Hotfix pipeline.", draft(null), PLAN)),
      { do: "sql", statements: ["DELETE FROM app_settings WHERE key = 'engine.guards'"] },
      turn(1, 2, 30, reply("Here is a Hotfix pipeline.", draft(null), PLAN)),
      { do: "press", channel: "assist:approveDesign", card: 3 },
      { do: "sql", statements: ["UPDATE module_trial_grants SET withdrawn_at = 1750000000050"] },
      turn(2, 4, NOW + 100, reply("Same design.", draft(null))),
      { do: "loop", cards: [5], now: NOW + 200 },
    ],
  },
  {
    what: "a draft resolving a held update whose template version is gone is refused before anything is made",
    live: false,
    held: true,
    steps: [
      problem(1, 2, 30, reply("Here is Delivery, tested.", { ...draft(null), target: { pipelineId: PIPE }, templateStepIds: { todo: "check" } }, PLAN)),
      turn(1, 2, 30, reply("Here is Delivery, tested.", { ...draft(null), target: { pipelineId: PIPE }, templateStepIds: { todo: "check" } }, PLAN)),
      { do: "press", channel: "assist:approveDesign", card: 3 },
    ],
  },
];

// ---------------------------------------------------------------------------------------------
// The rows.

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
  if (recordedCase.live) {
    db.run(sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, entry_action, is_terminal) VALUES (${S_LIVE_DEPLOY}, ${PIPE}, 1, 'Deploy', 'module', ${MODULE}, 0)`);
  }
  db.run(
    sql`INSERT INTO modules (id, slug, name, description, code, manifest, original_script, source, approved_at, created_at, updated_at, archived_at)
        VALUES (${MODULE}, 'deploy', 'Deploy', 'Deploys the build.', 'export default async function run() { return { ok: true, result: "deployed" }; }',
                ${JSON.stringify(MANIFEST)}, ${null}, 'architect', ${null}, 5, 5, ${null})`,
  );
  db.run(
    sql`INSERT INTO module_versions (id, module_id, number, name, description, code, manifest, tests, approved_at, created_at)
        VALUES (${id(0xd2)}, ${MODULE}, 1, 'Deploy', 'Deploys the build.', 'export default async function run() { return { ok: true, result: "deployed" }; }',
                ${JSON.stringify(MANIFEST)}, '[]', ${null}, 5)`,
  );
  db.run(sql`INSERT INTO module_tests (id, module_id, description, source, created_at, updated_at) VALUES (${id(0xd3)}, ${MODULE}, 'deploys', 'test("deploys", () => {})', 6, 6)`);
  setting("ui.activeProjectId", PROJECT);
  db.run(
    sql`INSERT INTO items (id, key, type_id, title, body, project_id, spec, pipeline_id, step_id, archived_at, created_at, updated_at)
        VALUES (${chat}, ${`ASK-${base}`}, ${CHAT_TYPE}, 'Chat', ${null}, ${PROJECT}, '{}', 'discussions', 'assist', ${null}, 20, 20)`,
  );
  db.run(
    sql`INSERT INTO comments (id, item_id, author_type, author_id, run_id, parent_id, body, kind, options, attachments, pinned, pinned_at, created_at)
        VALUES (${comment(base, 1)}, ${chat}, 'human', ${LOCAL_PERSON_ID}, ${null}, ${null}, 'Make me a Hotfix pipeline, tested first.', 'note', ${null}, '[]', 0, ${null}, 25)`,
  );
  if (recordedCase.held === true) {
    db.run(
      sql`INSERT INTO pipeline_update_conflicts (id, pipeline_id, template_slug, from_version, to_version, base_id, template_id, notes, conflicts, problems, chat_id, created_at, resolved_at)
          VALUES (${CONFLICT}, ${PIPE}, 'software', '1.0.0', '1.1.0', ${id(0xc2)}, ${id(0xc3)}, 'Notes', '[]', '[]', ${chat}, 10, ${null})`,
    );
  }
}

const item = (base: number, n: number): string => id(0x10000 + base * 0x100 + n);
const comment = (base: number, n: number): string => id(0x20000 + base * 0x100 + n);
const run = (base: number, n: number): string => id(0x40000 + base * 0x100 + n);

/** A finished assistant turn, as the supervisor writes one: the run's answer, its message, then its draft card. The rows written. */
function written(db: Db, base: number, { run: runN, message, at, output }: Turn): Record<string, unknown[]> {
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
  said(message, (output as { message: string }).message, "note");
  said(message + 1, (output as { draft: { rationale: string } }).draft.rationale, "decision");
  return {
    runs: db.all(sql`SELECT * FROM runs WHERE id = ${run(base, runN)}`),
    comments: db.all(sql`SELECT * FROM comments WHERE id IN (${comment(base, message)}, ${comment(base, message + 1)}) ORDER BY rowid`),
  };
}

// ---------------------------------------------------------------------------------------------
// The stand-in engine.

let asked: { fn: string; args: unknown[]; returned?: unknown }[] = [];

const unexpected = (fn: string) => (): never => {
  throw new Error(`the stand-in engine was asked ${fn}`);
};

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
  notifyStateChange: (...args: unknown[]) => void asked.push({ fn: "notifyStateChange", args: JSON.parse(JSON.stringify(args)) as unknown[] }),
  itemLock: {
    isHeld: unexpected("itemLock.isHeld"),
    tryClaim: unexpected("itemLock.tryClaim"),
    release: unexpected("itemLock.release"),
  } as unknown as EngineHandle["itemLock"],
  offerWork: unexpected("offerWork"),
  prewarmConversation: unexpected("prewarmConversation"),
  suggestedReplyMade: unexpected("suggestedReplyMade"),
};

// ---------------------------------------------------------------------------------------------
// Recording.

let handle: DbHandle;
let scratch: string;
let stopLoop: () => void;

beforeAll(async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  handle = openMigratedTestDb();
  const platform = fakePlatform();
  scratch = platform.userDataPath;
  const { registerAllHandlers } = await import("../ipc/handlers.js");
  registerAllHandlers(handle.db, engine, { platform });
  // What a reply's posting reaches (`trialLoopDeps`), with no listeners: the loop's wakes are
  // recorded by the replays of `trial_loop.rs`, and here only what the loop's next step does.
  stopLoop = installTrialLoop(handle.db, { engine }, { listen: false });
});

afterAll(() => {
  stopLoop();
  clearHandlerRegistry();
  handle.close();
  removeScratch(scratch);
});

const UUIDS = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/g;

const authored = (value: string): boolean => value.startsWith("01900000-0000-7000-8000-") || value === LOCAL_PERSON_ID;

/** A trial copy's slug, which ends in the last eight of its minted id (`forkModuleForTrial`). */
const TRIAL_SLUG = /-trial-([0-9a-f]{8})$/;

/**
 * The ids a write minted renamed in order of first appearance, inside strings too
 * (`ported.assistPresses.test.ts`'s `steadied`), and a trial copy's slug renamed with its id: a
 * row's id comes before its slug, so the id is named by then.
 */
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
    if (typeof value === "object" && value !== null) return Object.fromEntries(Object.entries(value).map(([key, entry]) => [key, rename(entry)]));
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
      asked = [];
      pushes = [];
      vi.useFakeTimers({ toFake: ["Date"], now });
      let result: unknown;
      try {
        if (recordedStep.do === "problem") {
          const conversationId = item(base, 1);
          const runId = run(base, recordedStep.turn.run);
          const value = recordedStep.turn.output;
          // The turn's run, still running: its answer not yet written, nor its message or card.
          const open = sql`INSERT INTO runs (id, item_id, agent_id, action, step_id, status, initiation_id, started_at, synced_seq, updated_at)
              VALUES (${runId}, ${conversationId}, ${ASSISTANT}, 'assist', 'assist', 'running', ${comment(base, 1)}, ${recordedStep.turn.at - 2}, -1, ${recordedStep.turn.at - 2})`;
          db.run(open);
          const rows = db.all(sql`SELECT * FROM runs WHERE id = ${runId}`);
          try {
            result = proposedTrialProblem(db, getItem(db, conversationId as Uuid)!, runId as Uuid, value);
          } finally {
            db.run(sql`DELETE FROM runs WHERE id = ${runId}`);
          }
          steps.push({ do: "problem", rows: { runs: rows }, conversationId, runId, value, now });
        } else if (recordedStep.do === "press") {
          const payload = { conversationId: item(base, 1), messageId: comment(base, recordedStep.card) };
          result = await dispatchIpc(recordedStep.channel, payload);
          steps.push({ do: "press", channel: recordedStep.channel, payload, now });
        } else {
          const cards = recordedStep.cards.map((n) => comment(base, n));
          continueTrialLoop(db, getItem(db, item(base, 1) as Uuid)!, cards as Uuid[]);
          result = null;
          steps.push({ do: "loop", conversationId: item(base, 1), cards, now });
        }
      } finally {
        vi.useRealTimers();
      }
      Object.assign(steps.at(-1)!, {
        result: JSON.parse(JSON.stringify(result ?? null)) as unknown,
        engine: asked,
        pushes: JSON.parse(JSON.stringify(pushes)) as unknown,
      });
    }
  } finally {
    bridge();
  }
  return { what: recordedCase.what, tables, steps, after: snapshot(db) };
}

it("records what the trial's test-fix loop answers, writes, pushes and asks, as the Rust must", async () => {
  const cases: unknown[] = [];
  let base = 1;
  for (const recordedCase of CASES) cases.push(await record(handle.db, recordedCase, base++));
  holdTo("ported-trial-loop.json", steadied({ tables: TABLES, cases }));
});
