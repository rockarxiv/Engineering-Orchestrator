import type { Agent, Item, Uuid } from "@eo/core";
import { sql } from "drizzle-orm";
import { afterAll, describe, it, vi } from "vitest";
import type { Db } from "../db/client.js";
import { listAgents } from "../db/repos/agentsRepo.js";
import { setItemExtension } from "../db/repos/itemExtensionsRepo.js";
import { listStepsForPipeline } from "../db/repos/pipelineStepsRepo.js";
import { appendRunEvent } from "../db/repos/runEventsRepo.js";
import { createRun, updateRun } from "../db/repos/runsRepo.js";
import { attachWorkspace, createTestItem, openMigratedTestDb } from "../db/testHelpers.js";
import { installPacks, type EngineOptions } from "../engine.js";
import { holdTo } from "../testing/portedRecorder.js";
import { retireForgeQueue } from "../outbox/retireForgeQueue.js";
import { packAnswers, registryAnswers } from "./coreLoop.js";

/**
 * The developer pack's contributions as the core asks them, recorded from `packAnswers` and
 * `registryAnswers` for rust/W8.md P5's port (`rust/eo-pack-developer`), which
 * apps/shell/tests/ported/pack_contributions.rs replays against `ported-pack-contributions.json`:
 * the scheduling answers every tick asks (`scheduling.answers`, the dispatch gate in them), the
 * pack's section texts, task framing and dependency notes (`context.*`), its paragraphs on a
 * route limit's hold (`routeLimit.notes`), and, in order on one database, where a finished run
 * sends its item (`registry.resolveNextState`) and what the pack leaves in the thread for it
 * (`pack.onRunSucceeded`), each with the rows it left.
 *
 * A case the Rust pack hands to Node's pack whole is marked `node` with why: its answer is still
 * recorded where it is a read, and the replay holds the Rust pack to handing it on. A write the
 * Rust pack hands on is not made here, so the rows after it are the ones the Rust pack leaves.
 */

const { next } = vi.hoisted(() => {
  let counter = 0;
  return { next: () => `01910000-0000-7000-8000-${(++counter).toString(16).padStart(12, "0")}` };
});
vi.mock("@eo/core", async (importOriginal) => ({ ...(await importOriginal<typeof import("@eo/core")>()), uuidv7: () => next() }));
vi.mock("electron", () => {
  throw new Error("The pack's answers loaded Electron.");
});

const NOW = 1_767_225_600_000;

afterAll(() => {
  vi.useRealTimers();
});

function rows(db: Db, table: string): unknown[] {
  const keyed = db.all<{ sql: string }>(sql.raw(`SELECT sql FROM sqlite_master WHERE name = '${table}'`))[0]?.sql.includes("WITHOUT ROWID") === true;
  return db.all(sql.raw(`SELECT * FROM "${table}"${keyed ? "" : " ORDER BY rowid"}`));
}

/** Every table holding a row, as `common::load` takes them. */
function tables(db: Db): Record<string, unknown[]> {
  const names = db.all<{ name: string }>(sql.raw(`SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name NOT LIKE '__drizzle%' AND name NOT LIKE '%_fts%' ORDER BY name`));
  const held: Record<string, unknown[]> = {};
  for (const { name } of names) {
    const found = rows(db, name);
    if (found.length > 0) held[name] = found;
  }
  return held;
}

/**
 * The recording made the same on every run: what the migrations stamp from SQLite's own clock is
 * not on this test's frozen clock, so each such id and time is renamed, the same everywhere.
 */
function settled(recorded: unknown): unknown {
  let text = JSON.stringify(recorded);
  const ids = new Map<string, string>();
  text = text.replace(/\b01[0-9a-f]{6}-[0-9a-f]{4}-7[0-9a-f]{3}-[0-9a-f]{4}-[0-9a-f]{12}\b/g, (id) => {
    if (id.startsWith("01910000-") || id.startsWith("0191ffff-")) return id;
    if (!ids.has(id)) ids.set(id, `0191eeee-0000-7000-8000-${(ids.size + 1).toString(16).padStart(12, "0")}`);
    return ids.get(id)!;
  });
  text = text.replace(/:(\d{13})\b/g, (whole, at: string) => (Number(at) > NOW + 30 * 86_400_000 ? `:${NOW - 86_400_000}` : whole));
  return JSON.parse(text);
}

/** What a write leaves that the replay compares: the thread, the events, and where each item stands. */
const LEFT = {
  comments: `SELECT item_id AS itemId, author_type AS authorType, author_id AS authorId, body, run_id AS runId, kind FROM comments ORDER BY rowid`,
  events: `SELECT run_id AS runId, seq, type, payload FROM run_events ORDER BY rowid`,
  items: `SELECT id, type_id AS typeId, step_id AS stepId, title, body FROM items ORDER BY rowid`,
};

/** What `retireForgeQueue` leaves: the queue rows the world held, and the escalations it posts. */
const RETIRED = {
  outbox: `SELECT id, channel, item_id AS itemId FROM outbox WHERE id LIKE '0191eeee-%' ORDER BY id`,
  escalations: `SELECT item_id AS itemId, author_type AS authorType, kind, body FROM comments WHERE body LIKE 'EO had a pull request queued%' ORDER BY rowid`,
  mentions: `SELECT target_type AS targetType FROM comment_mentions WHERE comment_id IN (SELECT id FROM comments WHERE body LIKE 'EO had a pull request queued%') ORDER BY rowid`,
};

function left(db: Db): Record<string, unknown[]> {
  return Object.fromEntries(Object.entries(LEFT).map(([what, query]) => [what, db.all(sql.raw(query))]));
}

const WATCHED = {
  verification: (steps: unknown[]) => ({ ok: true, steps }),
  skipped: (name: string) => ({ name, ok: true, detail: `No ${name} command configured — skipped.` }),
};

describe("the developer pack's contributions, recorded for the Rust pack (rust/W8.md P5)", () => {
  it("records each contribution the core asks, and the rows each write left", async () => {
    vi.useFakeTimers({ toFake: ["Date"], now: NOW });
    vi.spyOn(console, "warn").mockImplementation(() => {});
    const { db } = openMigratedTestDb();
    const options: EngineOptions = { db, eoMcpServerPath: "", runtimeRoot: "/nowhere" };
    const { installed } = installPacks(options);

    // ── The world ──
    const workspace = attachWorkspace(db, { keyPrefix: "PCK", name: "shop", repoPath: "/repos/shop", baseBranch: "main" });
    const project = db.all<{ id: string }>(sql`SELECT id FROM projects ORDER BY rowid`)[0]!.id as Uuid;
    const steps = listStepsForPipeline(db, "default");
    const stepOf = (action: string): string => {
      const found = steps.find((step) => step.entryAction === action);
      if (found === undefined) throw new Error(`the seeded Delivery has no step running ${action}`);
      return found.id;
    };
    const agents = listAgents(db);
    const agentOf = (role: string): Agent => agents.find((agent) => agent.role === role && agent.archivedAt === null)!;
    const implementer = agentOf("implementer");
    const reviewer = agentOf("reviewer");
    const system = agentOf("system");
    const criteria = { acceptance_criteria: ["429 after 100 req/min", "Retry-After header set"] };
    const story = (title: string, stepId: string | null, extra: Record<string, unknown> = {}): Item =>
      createTestItem(db, { type: "story", title, stepId, workspaceId: workspace.id, projectId: project, body: `${title}.`, ...extra });

    const building = story("Add rate limiting", stepOf("implement"), { spec: criteria });
    const reviewing = story("Review the limiter", stepOf("review"), { spec: criteria });
    const unjudgeable = story("Review with nothing to judge", stepOf("review"));
    const dependency = story("The base branch", stepOf("implement"));
    const opened = story("The base branch, opened", stepOf("implement"));
    const stackedPending = story("Stacked on an unopened branch", stepOf("open_pull_request"));
    const stackedOpened = story("Stacked on an opened branch", stepOf("open_pull_request"));
    const stackedGone = story("Stacked on a deleted branch", stepOf("open_pull_request"));
    const unstacked = story("Opening on its own", stepOf("open_pull_request"));
    // A dependency on the pipeline's terminal step: finished, its branch not merged yet.
    const finishedBase = story("The base branch, finished", steps.find((step) => step.isTerminal)!.id);
    const stackedFinished = story("Stacked on a finished branch", stepOf("open_pull_request"));
    const loose = createTestItem(db, { type: "story", title: "No workspace", stepId: stepOf("review"), projectId: project, body: "Loose.", spec: criteria });
    // A preview: gated, but no capacity key (its kind is never the pack's to count).
    story("A preview", stepOf("review"), { previewAt: NOW - 1_000 });
    const feature = createTestItem(db, { type: "feature", title: "A feature", stepId: null, projectId: project, body: "Big." });
    const intaken = story("Something that arrived", stepOf("implement"));
    const refined = story("Written already", stepOf("implement"));
    const unchanged = story("Sent back over a flaky check", stepOf("implement"), { spec: criteria });

    const git = (branch: string, more: Record<string, unknown> = {}) => ({ branch, baseBranch: "main", pullRequest: null, ...more });
    setItemExtension(db, dependency.id, "git", git("pck-4"));
    setItemExtension(db, opened.id, "git", git("pck-5", { pullRequest: "https://forge/pr/5" }));
    setItemExtension(db, stackedPending.id, "git", git("pck-6", { stackedOn: { itemId: dependency.id, commit: "a".repeat(40) } }));
    setItemExtension(db, stackedOpened.id, "git", git("pck-7", { stackedOn: { itemId: opened.id, commit: "b".repeat(40) } }));
    setItemExtension(db, stackedGone.id, "git", git("pck-8", { stackedOn: { itemId: "0191ffff-0000-7000-8000-00000000dead", commit: "c".repeat(40) } }));
    setItemExtension(db, unstacked.id, "git", git("pck-9"));
    setItemExtension(db, finishedBase.id, "git", git("pck-10"));
    setItemExtension(db, stackedFinished.id, "git", git("pck-11", { stackedOn: { itemId: finishedBase.id, commit: "d".repeat(40) } }));
    // Work a Reference names, so its commits are told which keys to leave out (EO-768): its own,
    // one inherited from its parent, one spelled as its Jira key, and work a Jira key names.
    const named = story("Filed under a Reference", stepOf("implement"));
    setItemExtension(db, named.id, "git", { reference: "REF-1" });
    setItemExtension(db, named.id, "jira", { key: "SHOP-12" });
    const parentNamed = createTestItem(db, { type: "feature", title: "A named feature", stepId: null, projectId: project, body: "Named." });
    setItemExtension(db, parentNamed.id, "git", { reference: "REF-PARENT" });
    setItemExtension(db, parentNamed.id, "jira", { key: "SHOP-9" });
    const inherits = story("Under a named feature", stepOf("implement"), { parentId: parentNamed.id });
    const sameSpelling = story("Named as its Jira key", stepOf("implement"));
    setItemExtension(db, sameSpelling.id, "git", { reference: "shop-77" });
    setItemExtension(db, sameSpelling.id, "jira", { key: "SHOP-77" });
    const jiraNamed = story("Named by Jira", stepOf("implement"));
    setItemExtension(db, jiraNamed.id, "jira", { key: "SHOP-13" });

    // A review round history: verdicts and the commits they were of (EO-921, EO-930).
    const run = (item: Item, agent: Agent, action: string, stepId: string | null, status = "succeeded", more: Record<string, unknown> = {}) => {
      const made = createRun(db, { itemId: item.id, agentId: agent.id, action, stepId });
      updateRun(db, made.id, { status: status as never, startedAt: NOW - 60_000, endedAt: NOW - 30_000, ...more });
      return made;
    };
    const verdict = (runId: Uuid, payload: Record<string, unknown>) => appendRunEvent(db, runId, "review_verdict", payload);
    const head = (runId: Uuid, commit: string, branch: string) => appendRunEvent(db, runId, "branch_head", { commit, branch });
    const rejected = run(reviewing, reviewer, "review", stepOf("review"));
    verdict(rejected.id, { verdict: "reject", blockingIssues: 2, declaredCriteria: 2, met: 1, notMet: 1 });
    const undecided = run(reviewing, reviewer, "review", stepOf("review"));
    verdict(undecided.id, { verdict: "needs_user_input", declaredCriteria: 2 });
    const approved = run(reviewing, reviewer, "review", stepOf("review"));
    verdict(approved.id, { verdict: "approve", declaredCriteria: 2 });
    const bare = run(reviewing, reviewer, "review", stepOf("review"));
    verdict(bare.id, { verdict: "reject", declaredCriteria: 0 });
    const garbled = run(reviewing, reviewer, "review", stepOf("review"));
    verdict(garbled.id, { verdict: "maybe" });

    // The unchanged branch: approved on one commit, implemented again onto the same one, and a
    // route for it out of To Do (Delivery 1.6's, EO-930), which the seeded Delivery lacks.
    db.run(
      sql`INSERT INTO step_routes (id, pipeline_id, from_step_id, result_key, label, tone, target, position) VALUES (${"r_todo_unchanged"}, ${"default"}, ${stepOf("implement")}, ${"unchanged_since_approval"}, ${"Unchanged since approval"}, ${"success"}, ${stepOf("open_pull_request")}, ${1})`,
    );
    const approval = run(unchanged, reviewer, "review", stepOf("review"));
    verdict(approval.id, { verdict: "approve", declaredCriteria: 2 });
    head(approval.id, "d".repeat(40), "pck-15");
    const rework = run(unchanged, implementer, "implement", stepOf("implement"));
    head(rework.id, "d".repeat(40), "pck-15");
    // An implement run that moved on to another commit, on the item reviewed above.
    const reviewedOnce = run(building, reviewer, "review", stepOf("review"));
    verdict(reviewedOnce.id, { verdict: "approve", declaredCriteria: 2 });
    head(reviewedOnce.id, "e".repeat(40), "pck-1");
    const moved = run(building, implementer, "implement", stepOf("implement"), "succeeded", {
      verification: WATCHED.verification([WATCHED.skipped("test"), { name: "lint", ok: true, detail: "clean" }]),
    });
    head(moved.id, "f".repeat(40), "pck-1");
    // What the reviewer's turn is told EO did not check (EO-927).
    run(reviewing, implementer, "implement", stepOf("implement"), "succeeded", {
      verification: WATCHED.verification([WATCHED.skipped("lint"), WATCHED.skipped("build")]),
    });
    run(loose, implementer, "implement", stepOf("implement"), "succeeded", {
      verification: WATCHED.verification([WATCHED.skipped("test"), WATCHED.skipped("lint")]),
    });

    // What the old forge queue still held (EO-77), retired at boot each with an escalation: a row
    // in backoff on an item with a branch, a due one on an item with no git state; and a Jira row,
    // which is not the forge's and stays.
    const queued = (id: string, item: Item, channel: string, nextAttemptAt: number) =>
      db.run(
        sql`INSERT INTO outbox (id, item_id, workspace_id, channel, kind, payload, attempts, next_attempt_at, created_at)
            VALUES (${id}, ${item.id}, ${workspace.id}, ${channel}, ${channel === "forge" ? "open_pr" : "comment"}, '{}', 1, ${nextAttemptAt}, ${NOW})`,
      );
    queued("0191eeee-0000-7000-8000-00000000f001", dependency, "forge", NOW + 60_000);
    queued("0191eeee-0000-7000-8000-00000000f002", building, "forge", NOW - 1);
    queued("0191eeee-0000-7000-8000-00000000f003", building, "jira", NOW - 1);

    // The runs the writes below finish, in the world so a replay's rows join to them.
    const implementRun = run(building, implementer, "implement", stepOf("implement"), "running");
    const reviewRun = run(reviewing, reviewer, "review", stepOf("review"), "running");

    const world = tables(db);

    // ── The reads ──
    const ask = packAnswers({ db, packs: [], installed, options, repositoryIntelligenceFingerprint: () => "off" });
    const registry = registryAnswers({ db, packs: [], installed });
    let call = 0;
    const answered = async (kind: string, method: string, args: Record<string, unknown>): Promise<{ answer?: unknown; thrown?: string }> => {
      try {
        const { value } = (await ask({ call: ++call, kind, method, args })) as { value: unknown };
        return { answer: JSON.parse(JSON.stringify(value ?? null)) as unknown };
      } catch (error) {
        return { thrown: error instanceof Error ? error.message : String(error) };
      }
    };

    const scheduling = await answered("scheduling", "answers", {});

    const sections: unknown[] = [];
    const overrides = (schema: string) => [["refine", { schema, resultKey: schema === "clarify" ? "clarified" : "decomposed", poster: "clarification_note" }]];
    const inputFor = (item: Item, action: string, extra: Record<string, unknown> = {}) => ({
      action,
      planMode: false,
      packAction: true,
      sandboxed: false,
      currentOutput: null,
      item: { key: item.key, title: item.title, body: item.body, acceptanceCriteria: criteria.acceptance_criteria, actionOverrides: [], workspaceKind: "git-worktree", files: [] },
      ...extra,
    });
    const fenced = "```diff\n" + "+ a line of the change\n".repeat(700);
    const sectionCases: [string, Record<string, unknown>][] = [
      ["implement, nothing special", inputFor(building, "implement")],
      ["implement in plan mode", inputFor(building, "implement", { planMode: true })],
      ["implement in plan mode, a role's own", inputFor(building, "implement", { planMode: true, packAction: false })],
      ["refine, clarified", { ...inputFor(refined, "refine"), item: { ...inputFor(refined, "refine").item, actionOverrides: overrides("clarify") } }],
      ["refine, decomposed", { ...inputFor(feature, "refine"), item: { ...inputFor(feature, "refine").item, actionOverrides: overrides("refine") } }],
      ["refine, the last override wins", { ...inputFor(refined, "refine"), item: { ...inputFor(refined, "refine").item, actionOverrides: [...overrides("refine"), ...overrides("clarify")] } }],
      ["a short output", inputFor(reviewing, "review", { currentOutput: { id: "0191ffff-0000-7000-8000-0000000000c1", parentId: null, body: "The diff.", attachments: [] } })],
      [
        "a long fenced output with files",
        inputFor(reviewing, "review", {
          currentOutput: {
            id: "0191ffff-0000-7000-8000-0000000000c2",
            parentId: "0191ffff-0000-7000-8000-0000000000c1",
            body: fenced,
            attachments: [{ id: "f1", name: "shot.png", mimeType: "image/png", size: 2048 }],
          },
        }),
      ],
      ["no criteria, a folder", inputFor(unjudgeable, "review", { item: { ...inputFor(unjudgeable, "review").item, acceptanceCriteria: [], workspaceKind: "folder" } })],
      ["sandboxed on git", inputFor(building, "implement", { sandboxed: true })],
      ["sandboxed in a folder", inputFor(building, "implement", { sandboxed: true, item: { ...inputFor(building, "implement").item, workspaceKind: "folder" } })],
      ["review, lint and build not checked", inputFor(reviewing, "review")],
      ["review, tests and lint not checked", inputFor(loose, "review")],
      ["review, tests not checked", inputFor(building, "review")],
      ["review, a role's own", inputFor(building, "review", { packAction: false })],
      ["review, an item nobody has", { ...inputFor(building, "review"), item: { ...inputFor(building, "review").item, key: "NOPE-1" } }],
    ];
    for (const [what, input] of sectionCases) sections.push({ what, args: { input }, ...(await answered("context", "sections", { input })) });
    const planned = [
      ["plan_comment_response, a plan's turn", inputFor(building, "plan_comment_response")],
      ["review_plan, its review", inputFor(building, "review_plan")],
    ] as const;
    // The comment-plan renderers, answered in Rust since P2b (their own story is ported.forgeWatch.test.ts').
    for (const [what, input] of planned) sections.push({ what, args: { input }, ...(await answered("context", "sections", { input })) });

    const appendices: unknown[] = [];
    const appendixCases: [string, Item, string, string | null, string | undefined][] = [
      ["refine", refined, "refine", "system", undefined],
      ["intake", intaken, "intake", "system", undefined],
      ["review with no workspace", loose, "review", "reviewer", undefined],
      ["review on a repository that opens no pull requests", reviewing, "review", "reviewer", undefined],
      ["implement", building, "implement", "implementer", undefined],
      ["implement, a Reference", named, "implement", "implementer", undefined],
      ["implement, the parent's Reference", inherits, "implement", "implementer", undefined],
      ["implement, a Reference spelled as its Jira key", sameSpelling, "implement", "implementer", undefined],
      ["implement, a Jira key", jiraNamed, "implement", "implementer", undefined],
      ["implement, no role", named, "implement", null, undefined],
      ["no such item", { id: "0191ffff-0000-7000-8000-00000000f00d" } as Item, "refine", null, undefined],
    ];
    for (const [what, item, action, role, node] of appendixCases) {
      const args = { itemId: item.id, action, role };
      appendices.push({ what, ...(node === undefined ? {} : { node }), args, ...(await answered("context", "taskAppendix", args)) });
    }

    const notes: unknown[] = [];
    const noteCases: [string, Item, string | undefined][] = [
      ["stacked on nothing", building, undefined],
      ["stacked on a deleted item", stackedGone, undefined],
      ["stacked on a live one", stackedPending, undefined],
      ["stacked on an opened one", stackedOpened, undefined],
      ["stacked on a finished one", stackedFinished, undefined],
    ];
    for (const [what, item, node] of noteCases) {
      notes.push({ what, ...(node === undefined ? {} : { node }), args: { itemId: item.id }, ...(await answered("context", "dependencyNotes", { itemId: item.id })) });
    }

    const limits: unknown[] = [];
    const reviewStep = steps.find((step) => step.id === stepOf("review"))!;
    const implementStep = steps.find((step) => step.id === stepOf("implement"))!;
    const traversal = (runId: string | null) => ({ transitionId: "0191ffff-0000-7000-8000-0000000000aa", runId, at: NOW - 10_000 });
    const limitCases: [string, Record<string, unknown>][] = [
      ["out of a step that implements", { fromStep: implementStep, traversals: [traversal(rejected.id)] }],
      ["no step", { fromStep: null, traversals: [traversal(rejected.id)] }],
      ["every kind of round", { fromStep: reviewStep, traversals: [traversal(rejected.id), traversal(undecided.id), traversal(approved.id), traversal(bare.id), traversal(garbled.id), traversal(null)] }],
      ["nothing recorded", { fromStep: reviewStep, traversals: [traversal(null), traversal(garbled.id)] }],
    ];
    for (const [what, overrun] of limitCases) {
      const args = { item: reviewing, overrun: { route: { fromStepId: reviewStep.id, resultKey: "changes_requested", toStepId: implementStep.id }, limit: 3, ...overrun } };
      limits.push({ what, args: JSON.parse(JSON.stringify(args)) as unknown, ...(await answered("routeLimit", "notes", args)) });
    }

    // ── The writes, in order on the one database ──
    const writes: unknown[] = [];
    const resolve = (what: string, item: Item, action: string, parsedResult: unknown, role: string | null, currentStepId: string | null = item.stepId) => {
      const args = { currentStepId, parsedResult, action, itemId: item.id, role };
      let outcome: { answer?: unknown; thrown?: string };
      try {
        outcome = { answer: JSON.parse(JSON.stringify(registry["registry.resolveNextState"]!(args) ?? null)) as unknown };
      } catch (error) {
        outcome = { thrown: error instanceof Error ? error.message : String(error) };
      }
      writes.push({ what, method: "resolveNextState", args, ...outcome, left: left(db) });
    };
    const succeeded = async (what: string, item: Item, agent: Agent, action: string, parsedResult: unknown, runId: Uuid, node?: string) => {
      const args = { itemId: item.id, agentId: agent.id, action, parsedResult, runId };
      if (node !== undefined) {
        writes.push({ what, method: "onRunSucceeded", node, args, left: left(db) });
        return;
      }
      writes.push({ what, method: "onRunSucceeded", args, ...(await answered("pack", "onRunSucceeded", args)), left: left(db) });
    };
    const approve = { verdict: "approve", feedback: "Looks right." };
    const reject = { verdict: "reject", feedback: "Not yet.", blocking_issues: ["No header"], criteria_coverage: [{ criterion: "429 after 100 req/min", result: "met" }, { criterion: "Retry-After header set", result: "not_met", note: "Missing." }] };
    const handoff = { branch: "pck-1", summary: "Added it.", handoff: "Throttled the API; see the middleware.", files_changed: ["a.ts"], tests_run: true };

    resolve("review approved", reviewing, "review", approve, "reviewer");
    resolve("review rejected", reviewing, "review", reject, "reviewer");
    resolve("review undecided", reviewing, "review", { verdict: "needs_user_input", feedback: "Which header?" }, "reviewer");
    resolve("review unreadable", reviewing, "review", { verdict: "maybe" }, "reviewer");
    resolve("implemented", building, "implement", handoff, "implementer");
    resolve("implemented onto the approved commit", unchanged, "implement", handoff, "implementer");
    resolve("planned", building, "plan_comment_response", { summary: "Nothing to do.", comments: [] }, "implementer");
    resolve("plan approved", building, "review_plan", approve, "reviewer");
    resolve("a builtin's own key", unstacked, "open_pull_request", { result: "opened" }, null);
    resolve("a builtin that reported none", unstacked, "open_pull_request", {}, null);
    resolve("an interpretation", reviewing, "interpret", { status: "unusable", problem: "Garbled." }, "system");
    resolve("an assistant's turn", reviewing, "assist", { reply: "Hello." }, "system");
    resolve("refined as written", refined, "refine", { ready: true, understanding: "It is clear." }, "system");
    resolve("intake, a story", intaken, "intake", { type: "story", ready: true, title: "Something that arrived", body: "As it came." }, "system");
    resolve("intake, a feature", intaken, "intake", { type: "feature", ready: true, understanding: "Big." }, "system");
    resolve("intake, unreadable", intaken, "intake", { ready: false }, "system");
    resolve("an action nobody claims", building, "sort", { result: "urgent" }, "triager");
    resolve("an item on no step, from a step nobody has", feature, "review", approve, "reviewer", "no-such-step");
    resolve("an item on no step, from a known one", feature, "review", approve, "reviewer", stepOf("review"));
    resolve("no such item", { id: "0191ffff-0000-7000-8000-00000000f00d" } as Item, "review", approve, "reviewer");

    await succeeded("implemented", building, implementer, "implement", handoff, implementRun.id);
    await succeeded("implemented onto the approved commit", unchanged, implementer, "implement", handoff, rework.id);
    await succeeded("implemented, an unreadable handoff", building, implementer, "implement", { branch: "" }, implementRun.id);
    await succeeded("review approved", reviewing, reviewer, "review", approve, reviewRun.id);
    await succeeded("review rejected", reviewing, reviewer, "review", reject, reviewRun.id);
    await succeeded("review unreadable", reviewing, reviewer, "review", { verdict: "reject", feedback: "x", blocking_issues: [] }, reviewRun.id);
    await succeeded("refined as written", refined, system, "refine", { ready: true, understanding: "It can be built as it stands." }, implementRun.id);
    await succeeded("refined, unreadable", refined, system, "refine", { ready: false }, implementRun.id);
    await succeeded("intake, a story", intaken, system, "intake", { type: "story", ready: true, title: "Something that arrived", body: "As it came." }, implementRun.id);
    await succeeded("a mention answered", building, system, "respond", { message: "It is on its way." }, implementRun.id);
    await succeeded("a mention, unreadable", building, system, "respond", {}, implementRun.id);
    await succeeded("an interpretation", reviewing, system, "interpret", { status: "answered", answer: "Use 60 seconds.", note: "From the reply." }, reviewRun.id);
    await succeeded("a plan", building, implementer, "plan_comment_response", { summary: "Two answers.", comments: [{ comment_id: "c-1", change: "Rename it.", reply: "Done soon." }, { comment_id: "c-2", change: null, reply: "This is intended." }] }, implementRun.id);
    await succeeded("an empty plan", building, implementer, "plan_comment_response", { summary: "Nothing waits.", comments: [] }, implementRun.id);
    await succeeded("a plan approved", building, reviewer, "review_plan", approve, reviewRun.id);
    await succeeded("a plan sent back", building, reviewer, "review_plan", { verdict: "reject", feedback: "Not that.", blocking_issues: ["c-2 needs a change"] }, reviewRun.id);
    await succeeded("a plan for a person", building, reviewer, "review_plan", { verdict: "needs_user_input", feedback: "Ask them." }, reviewRun.id);
    await succeeded("a builtin's", unstacked, implementer, "open_pull_request", { result: "opened" }, implementRun.id);
    // `postAssistReply` and `emitPush`, answered in Rust since C8a where no trial was made from the chat.
    await succeeded("the assistant's, unreadable", reviewing, system, "assist", { reply: "Hello." }, reviewRun.id);
    await succeeded("the assistant's", reviewing, system, "assist", { message: "Hello." }, reviewRun.id);
    await succeeded("no such agent", building, { id: "0191ffff-0000-7000-8000-00000000beef" } as Agent, "implement", handoff, implementRun.id);

    // ── The boot contribution: the forge queue retired ──
    const retired = {
      answer: retireForgeQueue(db, NOW),
      left: Object.fromEntries(Object.entries(RETIRED).map(([what, query]) => [what, db.all(sql.raw(query))])),
    };

    holdTo(
      "ported-pack-contributions.json",
      settled({ world, scheduling, sections, appendices, notes, limits, writes, left: LEFT, retired, retiredLeft: RETIRED }),
    );
  });
});
