import { sql } from "drizzle-orm";
import { afterAll, beforeAll, describe, it, vi } from "vitest";
import { clearTables, holdTo, snapshot, startPortedBackend, write, type PortedBackend, type RecordedWrite, type RecordedWriteCase } from "../testing/portedRecorder.js";

/**
 * `jobs:list`, `jobs:get` and `jobs:pause`, as the TypeScript backend answers them, for
 * apps/shell/src/ported/jobs.rs (apps/shell/src/ported/PORTING.md). Each is recorded as a write
 * (`write`), with the clock stopped: a job's `nextRunAt` is the schedule's next occurrence after
 * `Date.now()`, and a pause stamps it.
 *
 * Every state is one a handler answers without a message V8 or zod writes for it: a row whose
 * JSON does not parse, or a trigger its schema refuses, is answered `String(error)` by an
 * unpackaged backend, which the shell does not reproduce (src/ported/jobs.rs). What it does
 * reproduce is recorded: a response that fails its own schema, and the time zone ICU refuses.
 */
vi.mock("electron", () => {
  throw new Error("The shell's backend loaded Electron.");
});

/** Every table these channels read. */
const TABLES = [
  "app_settings",
  "projects",
  "jobs",
  "job_occurrences",
  "job_watch_states",
  "job_watch_checks",
  "items",
  "item_types",
  "item_extensions",
  "workspaces",
  "runs",
  "side_calls",
];
/** 2025-06-15T15:06:40Z, a Sunday. */
const NOW = 1_750_000_000_000;

const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;
const PROJECT_A = id(0xa1);
const PROJECT_B = id(0xa2);
const PROJECT_ARCHIVED = id(0xa3);
const PIPE = id(0xb1);
const OTHER_PIPE = id(0xb2);
const OWNER = id(0xc1);
const TYPE = id(0xd1);
const ITEM = (n: number): string => id(0x100 + n);
const JOB = (n: number): string => id(0x200 + n);
const OCC = (n: number): string => id(0x300 + n);
const CHECK = (n: number): string => id(0x400 + n);
const RUN = (n: number): string => id(0x500 + n);
const SIDE = (n: number): string => id(0x600 + n);
const WS = (n: number): string => id(0x700 + n);
const SECRET = "s".repeat(40);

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

describe("the jobs the shell answers in Rust", () => {
  it("answer, and pause, as the TypeScript backend does", async () => {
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
    const project = (projectId: string, prefix: string, createdAt: number, archivedAt: number | null = null): void =>
      insert("projects", { id: projectId, name: prefix, key_prefix: prefix, created_at: createdAt, updated_at: createdAt, archived_at: archivedAt });
    const job = (n: number, trigger: unknown, extra: Row = {}): void =>
      insert("jobs", {
        id: JOB(n),
        project_id: PROJECT_A,
        name: `Job ${n}`,
        trigger: typeof trigger === "string" ? trigger : JSON.stringify(trigger),
        pipeline_id: PIPE,
        template: JSON.stringify({ type: "task", title: "Check {{date}}" }),
        owner_id: OWNER,
        created_at: 1_000 + n,
        updated_at: 1_000 + n,
        ...extra,
      });
    const occurrence = (n: number, jobN: number, dueAt: number, status: string, extra: Row = {}): void =>
      insert("job_occurrences", { id: OCC(n), job_id: JOB(jobN), due_at: dueAt, fired_at: status === "fired" ? dueAt + 5 : null, status, reason: null, item_id: null, ...extra });
    const itemType = (): void =>
      insert("item_types", { id: TYPE, project_id: null, pack_slug: "core", slug: "task", label: "Task", plural: "Tasks", container: 0, created_at: 1 });
    const item = (n: number, key: string, extra: Row = {}): void =>
      insert("items", { id: ITEM(n), key, type_id: TYPE, title: `Title of ${key}`, project_id: PROJECT_A, created_at: 1, updated_at: 1, ...extra });
    const run = (n: number, itemN: number, extra: Row = {}): void => insert("runs", { id: RUN(n), item_id: ITEM(itemN), action: "implement", status: "succeeded", ...extra });
    const sideCall = (n: number, itemN: number, microcents: number): void =>
      insert("side_calls", { id: SIDE(n), purpose: "memory_select", item_id: ITEM(itemN), backend: "claude", started_at: 5_000, duration_ms: 250, outcome: "succeeded", cost_microcents: microcents });
    const workspace = (n: number, kind: string, config: unknown): void =>
      insert("workspaces", { id: WS(n), project_id: PROJECT_A, kind, config: JSON.stringify(config), position: n, created_at: n, updated_at: n });
    const watchState = (jobN: number, extra: Row = {}): void =>
      insert("job_watch_states", { job_id: JOB(jobN), last_checked_at: NOW - 60_000, last_answer: "nothing new", next_check_at: NOW + 60_000, consecutive_failures: 2, last_error: "timed out", waiting_for_item_id: null, ...extra });
    const check = (n: number, jobN: number, startedAt: number, filed: unknown[] = [], extra: Row = {}): void =>
      insert("job_watch_checks", {
        id: CHECK(n),
        job_id: JOB(jobN),
        started_at: startedAt,
        ended_at: startedAt + 10,
        answer: "found",
        detail: `check ${n}`,
        finding_count: filed.length,
        filed_item_ids: JSON.stringify(filed),
        output: "the module's output",
        ...extra,
      });

    const daily = { kind: "schedule", schedule: { kind: "daily", hour: 8, minute: 30 }, timeZone: "Europe/Berlin" };
    const weekly = { kind: "schedule", schedule: { kind: "weekly", weekday: 1, hour: 9, minute: 0 }, timeZone: "America/New_York", catchUpWithinMinutes: 0 };
    const cron = { kind: "schedule", schedule: { kind: "cron", expression: "*/15 9-17 * * 1-5" }, timeZone: "UTC", catchUpWithinMinutes: 60, extra: "dropped" };
    const badCron = { kind: "schedule", schedule: { kind: "cron", expression: "61 * * * *" }, timeZone: "Asia/Tokyo" };
    const webhook = { kind: "webhook", path: "deploys", secret: SECRET };
    const mapped = { kind: "webhook", path: "issues-in", secret: SECRET, mapping: { title: "$.title", spec: { priority: "$.p" } } };
    const watch = { kind: "watch", moduleId: "module-1", everyMinutes: 15, inputs: { query: "is:open", depth: 2, nested: { list: [1, 2.5, null] } } };
    const watchDefaults = { kind: "watch", moduleId: "module-2", everyMinutes: 1, waitWhileOpen: true };

    /** Projects, an item type, and a job of every kind on the active project. */
    const board = (): void => {
      project(PROJECT_A, "EO", 10);
      project(PROJECT_B, "KAN", 20);
      project(PROJECT_ARCHIVED, "OLD", 5, 99);
      setting("ui.activeProjectId", PROJECT_A);
      itemType();
      job(1, { kind: "manual" });
      job(2, daily);
      job(3, weekly, { paused_at: 500, paused_reason: "budget" });
      job(4, cron, { runs_on: "server", budget_per_occurrence_cents: 250, max_items_per_hour: 4 });
      job(5, badCron, { paused_reason: "nonsense", runs_on: "moon" });
      job(6, { kind: "from-discussion", conversationId: "conv-1" });
      job(7, webhook, { template: null, pipeline_id: null });
      job(8, mapped, { template: JSON.stringify({ type: "bug", title: "{{job}}", body: "b", extra: 1 }) });
      job(9, watch);
      job(10, watchDefaults);
      job(11, { kind: "manual" }, { deleted_at: 900 });
      job(12, { kind: "manual" }, { project_id: PROJECT_B, pipeline_id: OTHER_PIPE });
      job(13, { kind: "manual" }, { project_id: null });
      // Two created at the same moment: the id breaks the tie.
      job(14, { kind: "manual" }, { created_at: 1_002 });
    };

    const cases: { what: string; arrange: () => void; calls: [string, unknown?][] }[] = [
      {
        what: "nothing at all, and every refusal",
        arrange: () => {},
        calls: [
          ["jobs:list", {}],
          ["jobs:list"],
          ["jobs:list", null],
          ["jobs:list", []],
          ["jobs:list", { projectId: 5, pipelineId: null }],
          ["jobs:list", { pipelineId: 5 }],
          ["jobs:get", { jobId: JOB(1) }],
          ["jobs:get"],
          ["jobs:get", {}],
          ["jobs:get", { jobId: 1 }],
          ["jobs:get", "x"],
          ["jobs:pause", { jobId: JOB(1) }],
          ["jobs:pause"],
          ["jobs:pause", { jobId: null }],
          ["jobs:pause", { jobId: [] }],
        ],
      },
      {
        what: "every kind of job, listed by project and by pipeline",
        arrange: board,
        calls: [
          ["jobs:list", {}],
          ["jobs:list", { projectId: PROJECT_B }],
          ["jobs:list", { projectId: null }],
          ["jobs:list", { projectId: "nobody" }],
          ["jobs:list", { pipelineId: PIPE }],
          ["jobs:list", { pipelineId: OTHER_PIPE, projectId: PROJECT_A }],
          ["jobs:list", { pipelineId: "none" }],
        ],
      },
      {
        what: "no active project set: the oldest open one",
        arrange: () => {
          board();
          db.run(sql`DELETE FROM app_settings`);
        },
        calls: [["jobs:list", {}]],
      },
      {
        what: "the active project archived, or not a project",
        arrange: () => {
          board();
          db.run(sql`DELETE FROM app_settings`);
          setting("ui.activeProjectId", PROJECT_ARCHIVED);
        },
        calls: [["jobs:list", {}]],
      },
      {
        what: "an active project that is no string",
        arrange: () => {
          board();
          db.run(sql`DELETE FROM app_settings`);
          setting("ui.activeProjectId", 5);
          db.run(sql`DELETE FROM projects WHERE id = ${PROJECT_A}`);
        },
        calls: [["jobs:list", {}]],
      },
      {
        what: "no projects at all: the jobs on none",
        arrange: () => {
          itemType();
          job(1, { kind: "manual" }, { project_id: null });
          job(2, { kind: "manual" });
        },
        calls: [["jobs:list", {}]],
      },
      {
        what: "the last run, the last status, the watch and the repository",
        arrange: () => {
          board();
          // Job 2: fired, then skipped twice; two due at the same minute.
          occurrence(1, 2, 10_000, "fired");
          occurrence(2, 2, 20_000, "fired");
          occurrence(3, 2, 30_000, "skipped", { reason: "paused" });
          occurrence(4, 2, 30_000, "failed", { reason: "boom" });
          // Job 4: only skipped.
          occurrence(5, 4, 10_000, "skipped");
          // Job 9: waiting on an item; job 10: waiting on one since deleted.
          item(1, "EO-1");
          watchState(9, { waiting_for_item_id: ITEM(1) });
          watchState(10, { waiting_for_item_id: ITEM(99), last_checked_at: null, next_check_at: null, last_error: null, last_answer: null, consecutive_failures: 0 });
          watchState(1);
          // Repositories: a git one, a folder, another kind, and one since removed.
          workspace(1, "git-worktree", { name: "shop", repoPath: "/repos/shop" });
          workspace(2, "folder", { path: "/srv/reports", perItemSubfolder: true });
          workspace(3, "none", {});
          db.run(sql`UPDATE jobs SET workspace_id = ${WS(1)} WHERE id = ${JOB(1)}`);
          db.run(sql`UPDATE jobs SET workspace_id = ${WS(2)} WHERE id = ${JOB(2)}`);
          db.run(sql`UPDATE jobs SET workspace_id = ${WS(3)} WHERE id = ${JOB(3)}`);
          db.run(sql`UPDATE jobs SET workspace_id = ${WS(9)} WHERE id = ${JOB(4)}`);
        },
        calls: [
          ["jobs:list", {}],
          ["jobs:get", { jobId: JOB(2) }],
          ["jobs:get", { jobId: JOB(9) }],
          ["jobs:get", { jobId: JOB(10) }],
        ],
      },
      {
        what: "a job's history: items, their runs and side calls, and its checks",
        arrange: () => {
          board();
          item(1, "EO-1");
          item(2, "EO-2", { preview_at: 7 });
          item(3, "EO-3");
          run(1, 1, { cost_cents: 120, started_at: 1_000, ended_at: 4_000 });
          run(2, 1, { cost_cents: 30, started_at: 5_000, ended_at: 4_500 });
          run(3, 1, { cost_cents: 7, started_at: 6_000, ended_at: null });
          run(4, 2, { cost_cents: 999, started_at: 1, ended_at: 2 });
          run(5, 3, { started_at: null, ended_at: 9 });
          sideCall(1, 1, 2_500_000);
          sideCall(2, 1, 1_000_000);
          sideCall(3, 3, 1_499_999);
          occurrence(1, 2, 10_000, "fired", { item_id: ITEM(1) });
          occurrence(2, 2, 20_000, "fired", { item_id: ITEM(2), offer_comment_id: id(0x999) });
          occurrence(3, 2, 30_000, "fired", { item_id: ITEM(3) });
          occurrence(4, 2, 40_000, "fired", { item_id: ITEM(98) });
          occurrence(5, 2, 50_000, "skipped", { reason: "previous still open" });
          occurrence(6, 2, 50_000, "skipped", { reason: "offline beyond grace" });
          occurrence(7, 4, 5_000, "fired", { item_id: ITEM(1) });
          for (let n = 1; n <= 23; n++) check(n, 9, 100_000 + (n % 5) * 1_000, n === 3 ? [ITEM(1), ITEM(97), ITEM(3)] : []);
          check(30, 10, 1, [], { output: "x".repeat(10) });
          check(31, 2, 1);
          db.run(sql`UPDATE job_occurrences SET fired_at = NULL WHERE id = ${OCC(3)}`);
        },
        calls: [
          ["jobs:get", { jobId: JOB(2) }],
          ["jobs:get", { jobId: JOB(4) }],
          ["jobs:get", { jobId: JOB(9) }],
          ["jobs:get", { jobId: JOB(10) }],
          ["jobs:get", { jobId: JOB(6) }],
          ["jobs:get", { jobId: JOB(11) }],
          ["jobs:get", { jobId: JOB(99) }],
          ["jobs:list", {}],
        ],
      },
      {
        what: "pausing by hand",
        arrange: board,
        calls: [
          ["jobs:pause", { jobId: JOB(2) }],
          ["jobs:pause", { jobId: JOB(3) }],
          ["jobs:pause", { jobId: JOB(6) }],
          ["jobs:pause", { jobId: JOB(11) }],
          ["jobs:pause", { jobId: JOB(99) }],
          ["jobs:list", {}],
        ],
      },
      {
        what: "a time zone ICU does not know",
        arrange: () => {
          board();
          job(20, { kind: "schedule", schedule: { kind: "daily", hour: 1, minute: 2 }, timeZone: "Mars/Olympus" });
        },
        calls: [
          ["jobs:list", {}],
          ["jobs:get", { jobId: JOB(20) }],
          ["jobs:get", { jobId: JOB(2) }],
          ["jobs:pause", { jobId: JOB(20) }],
          ["jobs:list", { pipelineId: OTHER_PIPE }],
        ],
      },
      {
        what: "zones ICU knows by other names",
        arrange: () => {
          itemType();
          project(PROJECT_A, "EO", 10);
          job(1, { kind: "schedule", schedule: { kind: "daily", hour: 2, minute: 30 }, timeZone: "europe/berlin" });
          job(2, { kind: "schedule", schedule: { kind: "weekly", weekday: 0, hour: 23, minute: 59 }, timeZone: "+05:30" });
          job(3, { kind: "schedule", schedule: { kind: "cron", expression: "0 0 29 2 *" }, timeZone: "Australia/Lord_Howe" });
          job(4, { kind: "schedule", schedule: { kind: "cron", expression: "30 2 * 3 0" }, timeZone: "America/Sao_Paulo" });
        },
        calls: [["jobs:list", {}]],
      },
      {
        what: "a row the response schema refuses",
        arrange: () => {
          board();
          db.run(sql`UPDATE jobs SET created_at = 'yesterday' WHERE id = ${JOB(2)}`);
        },
        calls: [
          ["jobs:list", {}],
          ["jobs:list", { projectId: PROJECT_B }],
          ["jobs:get", { jobId: JOB(2) }],
          ["jobs:get", { jobId: JOB(3) }],
          ["jobs:pause", { jobId: JOB(2) }],
        ],
      },
      {
        what: "an occurrence whose status is no status",
        arrange: () => {
          board();
          occurrence(1, 2, 10_000, "exploded");
        },
        calls: [
          ["jobs:list", {}],
          ["jobs:get", { jobId: JOB(2) }],
        ],
      },
      {
        what: "a fired time and a duration that are no numbers",
        arrange: () => {
          board();
          item(1, "EO-1");
          run(1, 1, { started_at: 1, ended_at: "later" });
          occurrence(1, 2, 10_000, "fired", { fired_at: "soon" });
          occurrence(2, 3, 10_000, "fired", { item_id: ITEM(1) });
        },
        calls: [
          ["jobs:list", { projectId: PROJECT_B }],
          ["jobs:get", { jobId: JOB(2) }],
          ["jobs:get", { jobId: JOB(3) }],
          ["jobs:get", { jobId: JOB(4) }],
        ],
      },
      {
        what: "watch state of the wrong kinds",
        arrange: () => {
          board();
          watchState(9, { consecutive_failures: 1.5 });
        },
        calls: [
          ["jobs:get", { jobId: JOB(9) }],
          ["jobs:get", { jobId: JOB(10) }],
        ],
      },
    ];

    const recorded: RecordedWriteCase[] = [];
    for (const { what, arrange, calls } of cases) {
      clearTables(db, TABLES);
      arrange();
      const tables = snapshot(db, TABLES);
      const made: RecordedWrite[] = [];
      for (const [channel, payload] of calls) made.push(await write(backend, NOW, channel, payload));
      recorded.push({ what, now: NOW, tables, calls: made, after: snapshot(db, TABLES) });
    }
    holdTo("ported-jobs.json", { cases: recorded });
  });
});
