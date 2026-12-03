import { sql } from "drizzle-orm";
import { afterAll, beforeAll, describe, it, vi } from "vitest";
import { call, clearTables, holdTo, snapshot, startPortedBackend, type PortedBackend, type RecordedCall, type RecordedCase } from "../testing/portedRecorder.js";

/**
 * `runs:list`, `runs:listEvents` and `debug:runs`, as the TypeScript backend answers them, for
 * rust/eo-core/src/ported/runs.rs (rust/eo-core/src/ported/PORTING.md). The rest of the group stays
 * with the backend; runs.rs says why.
 *
 * Every state is one a handler answers without throwing: a handler that throws is answered with
 * `String(error)` by an unpackaged backend, which the shell does not reproduce (src/ported/mod.rs).
 */
vi.mock("electron", () => {
  throw new Error("The shell's backend loaded Electron.");
});

/** Every table these channels read. */
const TABLES = ["app_settings", "projects", "agents", "items", "runs", "run_events", "side_calls"];

const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;

const PROJECT_A = id(0xa1);
const PROJECT_B = id(0xa2);
const PROJECT_ARCHIVED = id(0xa3);
const AGENT_IMPLEMENTER = id(0xb1);
const AGENT_REVIEWER = id(0xb2);
const AGENT_RETIRED = id(0xb3);
const AGENT_GONE = id(0xb4);
const ITEM_1 = id(0xc1);
const ITEM_2 = id(0xc2);
const ITEM_10 = id(0xc3);
const ITEM_PREVIEW = id(0xc4);
const ITEM_LOOSE = id(0xc5);
const RUN = (n: number): string => id(0x1000 + n);
const SIDE = (n: number): string => id(0x2000 + n);

type Row = Record<string, string | number | null>;

let backend: PortedBackend;

beforeAll(async () => {
  vi.spyOn(console, "log").mockImplementation(() => {});
  vi.spyOn(console, "warn").mockImplementation(() => {});
  vi.spyOn(console, "error").mockImplementation(() => {});
  backend = await startPortedBackend();
});

afterAll(async () => {
  await backend.stop();
});

describe("the runs reads the shell answers in Rust", () => {
  it("answer as the TypeScript backend answers", async () => {
    const db = backend.db;
    const insert = (table: string, row: Row): void => {
      const columns = Object.keys(row);
      db.run(
        sql`INSERT INTO ${sql.identifier(table)} (${sql.join(
          columns.map((column) => sql.identifier(column)),
          sql`, `,
        )}) VALUES (${sql.join(
          columns.map((column) => sql`${row[column]}`),
          sql`, `,
        )})`,
      );
    };
    const setting = (key: string, value: unknown): void => insert("app_settings", { key, value: JSON.stringify(value), updated_at: 0 });
    const project = (projectId: string, keyPrefix: string, createdAt: number, archivedAt: number | null = null): void =>
      insert("projects", { id: projectId, name: keyPrefix, key_prefix: keyPrefix, created_at: createdAt, updated_at: createdAt, archived_at: archivedAt });
    const agent = (agentId: string, name: string, role: string, provider: string, archivedAt: number | null = null): void =>
      insert("agents", { id: agentId, name, role, provider, instructions: "", config: "{}", archived_at: archivedAt });
    const item = (itemId: string, key: string, projectId: string | null, extra: Row = {}): void =>
      insert("items", { id: itemId, key, type_id: "story", title: `Title of ${key}`, project_id: projectId, created_at: 1, updated_at: 1, ...extra });
    const run = (runId: string, itemId: string, extra: Row = {}): void =>
      insert("runs", { id: runId, item_id: itemId, action: "implement", status: "succeeded", ...extra });
    const event = (runId: string, seq: number, type: string, payload: string, ts = 1_000 + seq): void =>
      insert("run_events", { run_id: runId, seq, ts, type, payload });
    const sent = (runId: string): void => event(runId, 0, "debug_sent", JSON.stringify({ prompt: "p" }));
    const sideCall = (sideId: string, extra: Row = {}): void =>
      insert("side_calls", { id: sideId, purpose: "memory_select", backend: "claude", started_at: 5_000, duration_ms: 250, outcome: "succeeded", ...extra });

    /** The board and its people, which most states start from. */
    const board = (): void => {
      project(PROJECT_A, "EO", 10);
      project(PROJECT_B, "KAN", 20);
      project(PROJECT_ARCHIVED, "OLD", 5, 99);
      agent(AGENT_IMPLEMENTER, "Implementer", "implementer", "claude");
      agent(AGENT_REVIEWER, "Reviewer", "reviewer", "codex");
      agent(AGENT_RETIRED, "Retired", "implementer", "claude", 50);
      item(ITEM_1, "EO-1", PROJECT_A);
      item(ITEM_2, "EO-2", PROJECT_A);
      item(ITEM_10, "KAN-10", PROJECT_B);
      item(ITEM_PREVIEW, "EO-3", PROJECT_A, { preview_at: 7 });
      item(ITEM_LOOSE, "LOOSE-1", null);
    };

    /** Runs and side calls across the board, every column `runs:list` reads exercised. */
    const spend = (): void => {
      board();
      run(RUN(1), ITEM_1, {
        agent_id: AGENT_IMPLEMENTER, provider: "claude", status: "succeeded", started_at: 1_000, ended_at: 61_000, tokens_in: 100, tokens_out: 20,
        cache_read_tokens: 50, cache_write_tokens: 5, cost_cents: 3, turns: 4, turns_scope: "turn", attempt: 1, thread_id: "thread-a", interruption: null,
        result: JSON.stringify({ raw: "x", parsed: { verdict: "approve" } }),
      });
      event(RUN(1), 0, "thread_started", JSON.stringify({ model: "claude-old" }));
      event(RUN(1), 1, "usage", JSON.stringify({ model: "claude-new" }));
      event(RUN(1), 2, "usage", JSON.stringify({ model: 7 }));
      event(RUN(1), 3, "usage", "not json");
      event(RUN(1), 4, "memory_delivered", JSON.stringify({ entryIds: ["m1", "m2", "m2"] }));
      event(RUN(1), 5, "memory_delivered", JSON.stringify({ entryIds: ["m3", "m1"] }));
      event(RUN(1), 6, "memory_used", JSON.stringify({ entryIds: ["m1"] }));
      event(RUN(1), 7, "memory_used", JSON.stringify({ other: true }));
      // A review that rejected, its verdict in a result from before { raw, parsed }.
      run(RUN(2), ITEM_1, {
        agent_id: AGENT_REVIEWER, action: "review", provider: "codex", status: "failed", started_at: 1_000, ended_at: 500, tokens_in: 7, cost_cents: 1,
        turns_scope: "session", attempt: 2, thread_id: "thread-b", interruption: "quit", result: JSON.stringify({ verdict: "reject" }),
      });
      event(RUN(2), 0, "thread_started", JSON.stringify({ model: "gpt-5" }));
      // A builtin step, a turns scope this build has no word for, a verdict that is not text.
      run(RUN(3), ITEM_2, { action: "create_worktree", provider: "builtin", started_at: 2_000, ended_at: 2_010, turns_scope: "bogus", result: JSON.stringify({ parsed: { verdict: 5 } }) });
      // A module run, a result that is not JSON.
      run(RUN(4), ITEM_10, { action: "module-x", provider: "module", status: "running", started_at: 3_000, result: "{broken" });
      // Not started yet: last.
      run(RUN(5), ITEM_10, { agent_id: AGENT_IMPLEMENTER, provider: "claude", status: "queued", result: JSON.stringify({ parsed: null, verdict: "approve" }) });
      run(RUN(6), ITEM_LOOSE, { agent_id: AGENT_IMPLEMENTER, status: "queued", result: JSON.stringify({ verdict: "needs_user_input" }) });
      // A preview's run: never listed.
      run(RUN(7), ITEM_PREVIEW, { agent_id: AGENT_IMPLEMENTER, provider: "claude", started_at: 9_000, ended_at: 9_500, cost_cents: 100 });
      // A fractional cost, an odd stored number.
      run(RUN(8), ITEM_2, { agent_id: AGENT_IMPLEMENTER, provider: "claude", started_at: 2_000, ended_at: 2_500.5, cost_cents: 1.5, tokens_in: 2.25 });
      // Side calls: about an item, about none, about a preview, with each fork mode.
      sideCall(SIDE(1), { item_id: ITEM_1, project_id: PROJECT_A, purpose: "learning_review", backend: "claude", model: "haiku", started_at: 1_000, duration_ms: 400, tokens_in: 10, tokens_out: 2, cost_microcents: 1_500_000, cache_read_tokens: 3, fork_mode: "prediction" });
      sideCall(SIDE(2), { project_id: null, purpose: "memory_consolidation", backend: "codex", started_at: 4_000, duration_ms: 0, cost_microcents: 2_500_000, fork_mode: "plain", fork_fallback_reason: "no cache" });
      sideCall(SIDE(3), { item_id: ITEM_PREVIEW, project_id: PROJECT_A, started_at: 8_000, cost_microcents: 9_000_000 });
      sideCall(SIDE(4), { item_id: ITEM_10, project_id: PROJECT_B, purpose: "prompt_suggestion", outcome: "failed", started_at: 2_000, cost_microcents: 499_999, fork_mode: "sample" });
      sideCall(SIDE(5), { item_id: ITEM_2, project_id: PROJECT_A, purpose: "memory_select", started_at: 2_000, cost_microcents: 0, fork_mode: "bogus", cache_write_tokens: 8 });
      // An item that does not exist: a run's inner join drops it, a side call's left join keeps it.
      run(RUN(9), id(0xdead), { started_at: 1 });
      sideCall(SIDE(6), { item_id: id(0xdead), project_id: PROJECT_A, started_at: 1 });
    };

    const runFilters: unknown[] = [
      {},
      { itemId: ITEM_1 },
      { itemId: ITEM_10 },
      { itemId: id(0xdead) },
      { projectId: PROJECT_A },
      { projectId: PROJECT_B },
      { action: "implement" },
      { action: "review" },
      { action: "side_call:memory_select" },
      { action: "side_call:learning_review", projectId: PROJECT_A },
      { action: "side_call:nothing" },
      { backend: "claude" },
      { backend: "codex" },
      { backend: "builtin" },
      { status: "succeeded" },
      { status: "failed" },
      { status: "queued" },
      { threadId: "thread-a" },
      { startedSince: 2_000 },
      { startedUntil: 2_000 },
      { startedSince: 1_000, startedUntil: 3_000, projectId: PROJECT_A },
      { startedSince: 0 },
      { itemId: ITEM_1, unknownKey: true },
    ];

    const listEvents = (runId: string): unknown[] => [
      { runId },
      { runId, fromSeq: 2 },
      { runId, limit: 2 },
      { runId, fromSeq: 1, limit: 2 },
      { runId, fromSeq: 4, limit: 1 },
      { runId, fromSeq: 5 },
      { runId, fromSeq: 99 },
      { runId, limit: 1000 },
      { runId, fromSeq: 9_007_199_254_740_991 },
    ];

    const states: [string, () => void, [string, unknown?][]][] = [
      ["a new installation", () => {}, [["runs:list", {}], ["runs:listEvents", { runId: RUN(1) }], ["debug:runs"]]],
      [
        "one run",
        () => {
          board();
          run(RUN(1), ITEM_1, { agent_id: AGENT_IMPLEMENTER, provider: "claude", started_at: 100, ended_at: 200 });
        },
        [["runs:list", {}], ["runs:list", { itemId: ITEM_1 }], ["runs:listEvents", { runId: RUN(1) }], ["debug:runs"]],
      ],
      ["runs and side calls across the board", spend, runFilters.map((filters) => ["runs:list", filters])],
      [
        "one run's log",
        () => {
          board();
          run(RUN(1), ITEM_1);
          run(RUN(2), ITEM_1);
          event(RUN(1), 0, "stdout", JSON.stringify({ text: "hello" }));
          event(RUN(1), 1, "tool_call", JSON.stringify([1, 2.5, "three", null, { deep: { deeper: [true, false] } }]));
          event(RUN(1), 2, "stdout", JSON.stringify("a bare string"));
          event(RUN(1), 3, "result", "42");
          event(RUN(1), 4, "result", "null");
          event(RUN(1), 5, "error", "1.0", 9_999);
          event(RUN(1), 6, "error", "12345678901234567890");
          event(RUN(1), 7, "stdout", JSON.stringify({ unicode: "Échec — ✓ 🎉", escaped: "line\nbreak \"quoted\"" }));
          event(RUN(1), 9, "stdout", "-0.5e-3");
          event(RUN(2), 0, "stdout", JSON.stringify({ other: "run" }));
        },
        [...listEvents(RUN(1)), ...listEvents(RUN(2)), { runId: "no such run" }, { runId: RUN(1), fromSeq: 3, limit: 3 }, { runId: RUN(1), fromSeq: 8, limit: 1 }].map((payload) => ["runs:listEvents", payload] as [string, unknown]),
      ],
      [
        "a log whose seq and ts are odd numbers",
        () => {
          run(RUN(1), ITEM_1);
          event(RUN(1), 0, "stdout", "{}", 1.5);
          event(RUN(1), 2.5, "stdout", "{}", -3);
        },
        [["runs:listEvents", { runId: RUN(1) }], ["runs:listEvents", { runId: RUN(1), limit: 1 }], ["runs:listEvents", { runId: RUN(1), fromSeq: 1 }]],
      ],
      [
        "debug: recorded runs on the first project, no project chosen",
        () => {
          board();
          // The implementer: two recorded runs, one live, one not recorded.
          run(RUN(1), ITEM_1, {
            agent_id: AGENT_IMPLEMENTER, provider: "claude", status: "succeeded", started_at: 10, ended_at: 20, tokens_in: 1, tokens_out: 2, cache_read_tokens: 3,
            cache_write_tokens: 4, turns: 5, turns_scope: "session", cost_cents: 6, thread_id: "t", error: "boom", cwd: "/work/eo-1", attempt: 3,
            verification: JSON.stringify({
              ok: true,
              steps: [
                { name: "test", ok: true, detail: "No test command configured — skipped." },
                { name: "lint", ok: false, skipped: true },
                { name: "build", ok: true, detail: "built" },
                { name: "typecheck", ok: true, detail: "No typecheck command configured — skipped." },
                { name: 5, skipped: true },
                ["test"],
                null,
                { name: "lint", ok: "true", detail: "No lint command configured — skipped." },
              ],
            }),
            checks: JSON.stringify([{ key: "branch", passed: true, describes: "On its branch", evidence: "ignored" }, { key: "clean", passed: false, describes: "Nothing uncommitted" }]),
            dispatched_in: JSON.stringify(["a"]),
          });
          sent(RUN(1));
          run(RUN(2), ITEM_2, { agent_id: AGENT_IMPLEMENTER, provider: "codex", status: "running", verification: JSON.stringify({ ok: 0 }), checks: "null" });
          sent(RUN(2));
          run(RUN(3), ITEM_2, { agent_id: AGENT_IMPLEMENTER, provider: "claude", status: "queued" });
          // The reviewer: one recorded run, not live, newer than the implementer's.
          run(RUN(4), ITEM_1, { agent_id: AGENT_REVIEWER, action: "review", provider: "other", status: "failed", verification: JSON.stringify([1]) });
          sent(RUN(4));
          // The retired agent keeps its tab; a run of no agent never has one.
          run(RUN(5), ITEM_PREVIEW, { agent_id: AGENT_RETIRED, provider: null, status: "succeeded", verification: JSON.stringify("text") });
          sent(RUN(5));
          run(RUN(6), ITEM_1, { agent_id: null, provider: "builtin", action: "create_worktree" });
          sent(RUN(6));
          // An agent that is gone.
          run(RUN(7), ITEM_1, { agent_id: AGENT_GONE, provider: "claude", status: "queued", verification: JSON.stringify({ steps: "no", ok: "yes" }) });
          sent(RUN(7));
          // Another project's recorded run, and one on no project.
          run(RUN(8), ITEM_10, { agent_id: AGENT_REVIEWER, provider: "codex" });
          sent(RUN(8));
          run(RUN(9), ITEM_LOOSE, { agent_id: AGENT_REVIEWER, provider: "codex" });
          sent(RUN(9));
        },
        [["debug:runs"], ["runs:listEvents", { runId: RUN(1) }]],
      ],
      [
        "debug: the second project chosen",
        () => {
          board();
          setting("ui.activeProjectId", PROJECT_B);
          run(RUN(8), ITEM_10, { agent_id: AGENT_REVIEWER, provider: "codex", verification: JSON.stringify({ ok: false }) });
          sent(RUN(8));
          run(RUN(1), ITEM_1, { agent_id: AGENT_IMPLEMENTER, provider: "claude" });
          sent(RUN(1));
        },
        [["debug:runs"]],
      ],
      [
        "debug: an archived project chosen",
        () => {
          board();
          setting("ui.activeProjectId", PROJECT_ARCHIVED);
          run(RUN(1), ITEM_1, { agent_id: AGENT_IMPLEMENTER, provider: "claude" });
          sent(RUN(1));
        },
        [["debug:runs"]],
      ],
      [
        "debug: the chosen project stored as a number",
        () => {
          board();
          setting("ui.activeProjectId", 3);
          run(RUN(1), ITEM_1, { agent_id: AGENT_IMPLEMENTER, provider: "claude" });
          sent(RUN(1));
        },
        [["debug:runs"]],
      ],
      [
        "debug: every project archived, so runs on no project",
        () => {
          project(PROJECT_ARCHIVED, "OLD", 5, 99);
          agent(AGENT_IMPLEMENTER, "Implementer", "implementer", "claude");
          item(ITEM_LOOSE, "LOOSE-1", null);
          item(ITEM_1, "EO-1", PROJECT_ARCHIVED);
          run(RUN(1), ITEM_LOOSE, { agent_id: AGENT_IMPLEMENTER, provider: "claude", status: "running" });
          sent(RUN(1));
          run(RUN(2), ITEM_1, { agent_id: AGENT_IMPLEMENTER, provider: "claude" });
          sent(RUN(2));
        },
        [["debug:runs"]],
      ],
      [
        "debug: no projects at all, and a setting that is not JSON",
        () => {
          insert("app_settings", { key: "ui.activeProjectId", value: "{not json", updated_at: 0 });
          agent(AGENT_IMPLEMENTER, "Implementer", "implementer", "claude");
          item(ITEM_LOOSE, "LOOSE-1", null);
          run(RUN(1), ITEM_LOOSE, { agent_id: AGENT_IMPLEMENTER, provider: "claude" });
          sent(RUN(1));
        },
        [["debug:runs"]],
      ],
      [
        "debug: two projects made in the same millisecond",
        () => {
          project(PROJECT_B, "KAN", 10);
          project(PROJECT_A, "EO", 10);
          agent(AGENT_IMPLEMENTER, "Implementer", "implementer", "claude");
          item(ITEM_1, "EO-1", PROJECT_A);
          item(ITEM_10, "KAN-10", PROJECT_B);
          run(RUN(1), ITEM_1, { agent_id: AGENT_IMPLEMENTER, provider: "claude" });
          sent(RUN(1));
          run(RUN(2), ITEM_10, { agent_id: AGENT_IMPLEMENTER, provider: "codex" });
          sent(RUN(2));
        },
        [["debug:runs"]],
      ],
      [
        "debug: a long history, bounded per agent",
        () => {
          board();
          for (let n = 1; n <= 53; n += 1) {
            run(RUN(n), n % 2 === 0 ? ITEM_1 : ITEM_2, { agent_id: AGENT_IMPLEMENTER, provider: "claude", started_at: n, attempt: n });
            if (n !== 30) sent(RUN(n));
          }
          run(RUN(100), ITEM_1, { agent_id: AGENT_REVIEWER, provider: "codex", status: "running" });
          sent(RUN(100));
          run(RUN(101), ITEM_1, { agent_id: AGENT_RETIRED, provider: "codex", status: "running" });
          sent(RUN(101));
        },
        [["debug:runs"]],
      ],
    ];

    const cases: RecordedCase[] = [];
    for (const [what, arrange, asks] of states) {
      clearTables(db, TABLES);
      arrange();
      const calls: RecordedCall[] = [];
      for (const [channel, payload] of asks) calls.push(await call(backend, channel, payload));
      cases.push({ what, tables: snapshot(db, TABLES), calls });
    }

    clearTables(db, TABLES);
    const refused: [string, unknown?][] = [
      ["runs:list"],
      ["runs:list", null],
      ["runs:list", []],
      ["runs:list", "x"],
      ["runs:list", { itemId: "" }],
      ["runs:list", { itemId: 3, projectId: null, action: "", backend: false, status: [], threadId: {} }],
      ["runs:list", { itemId: [] }],
      ["runs:list", { itemId: { length: 0 } }],
      ["runs:list", { projectId: { length: "5" }, action: { length: null }, backend: ["a"], status: { length: [2] }, threadId: { length: " 0x1 " } }],
      ["runs:list", { itemId: { length: "1e" }, projectId: { length: [] }, action: { length: true }, backend: { length: "-Infinity" }, status: { length: [[3]] } }],
      ["runs:list", { startedSince: -1 }],
      ["runs:list", { startedSince: 1.5 }],
      ["runs:list", { startedUntil: 1e300 }],
      ["runs:list", { startedUntil: -1e300 }],
      ["runs:list", { startedSince: "1", startedUntil: null }],
      ["runs:listEvents"],
      ["runs:listEvents", null],
      ["runs:listEvents", {}],
      ["runs:listEvents", { runId: 5 }],
      ["runs:listEvents", { runId: "r", fromSeq: -1 }],
      ["runs:listEvents", { runId: "r", fromSeq: 1.5 }],
      ["runs:listEvents", { runId: "r", fromSeq: null }],
      ["runs:listEvents", { runId: "r", limit: 0 }],
      ["runs:listEvents", { runId: "r", limit: -5 }],
      ["runs:listEvents", { runId: "r", limit: 1001 }],
      ["runs:listEvents", { runId: "r", limit: 2.5 }],
      ["runs:listEvents", { runId: "r", limit: 1e300 }],
      ["runs:listEvents", { runId: "r", limit: -1e300, fromSeq: -1e300 }],
      ["runs:listEvents", { runId: 5, fromSeq: "x", limit: true }],
      ["runs:listEvents", { runId: "", fromSeq: 9_007_199_254_740_992 }],
      ["debug:runs", null],
      ["debug:runs", {}],
      ["debug:runs", { a: 1 }],
      ["debug:runs", 0],
    ];
    const refusals: RecordedCall[] = [];
    for (const [channel, payload] of refused) refusals.push(await call(backend, channel, payload));
    cases.push({ what: "the contract's refusals", tables: snapshot(db, TABLES), calls: refusals });
    holdTo("ported-runs.json", { cases });
  });
});
