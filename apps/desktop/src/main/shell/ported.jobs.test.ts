import { sql } from "drizzle-orm";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import { clearTables, holdTo, snapshot, startPortedBackend, write, type PortedBackend, type RecordedWrite, type RecordedWriteCase } from "../testing/portedRecorder.js";

/**
 * `jobs:list`, `jobs:get` and `jobs:pause`, and W8 C3's `jobs:checks`, `jobs:cost` and `jobs:events`,
 * as the TypeScript backend answers them, for
 * rust/eo-core/src/ported/jobs.rs (rust/eo-core/src/ported/PORTING.md). Each is recorded as a write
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
  "job_events",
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
  // Nothing may dispatch while these cases write.
  await backend.invoke("engine:pause", { cancelRunning: true });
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

    const event = (n: number, jobN: number, receivedAt: number, outcome: string, extra: Row = {}): void =>
      insert("job_events", { id: id(0x800 + n), job_id: JOB(jobN), received_at: receivedAt, event_key: `key-${n}`, payload: `{"n":${n}}`, outcome, reason: null, item_id: null, ...extra });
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
          ["jobs:checks", { jobId: JOB(1) }],
          ["jobs:checks"],
          ["jobs:checks", { jobId: 1, limit: 0, before: 5 }],
          ["jobs:checks", { jobId: JOB(1), limit: 201 }],
          ["jobs:checks", { jobId: JOB(1), limit: 2.5 }],
          ["jobs:checks", { jobId: JOB(1), limit: "5" }],
          ["jobs:cost", { jobId: JOB(1) }],
          ["jobs:cost", {}],
          ["jobs:cost", null],
          ["jobs:events", { jobId: JOB(1) }],
          ["jobs:events", { jobId: JOB(1), limit: 501 }],
          ["jobs:events", { limit: 0 }],
          ["jobs:events", []],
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
          ["jobs:checks", { jobId: JOB(9) }],
          ["jobs:checks", { jobId: JOB(9), limit: 5 }],
          ["jobs:checks", { jobId: JOB(9), limit: 5, before: CHECK(15) }],
          ["jobs:checks", { jobId: JOB(9), limit: 2, before: CHECK(23) }],
          ["jobs:checks", { jobId: JOB(9), limit: 200, before: CHECK(30) }],
          ["jobs:checks", { jobId: JOB(9), before: "nothing" }],
          ["jobs:checks", { jobId: JOB(10) }],
          ["jobs:checks", { jobId: JOB(2) }],
          ["jobs:checks", { jobId: JOB(6) }],
          ["jobs:checks", { jobId: JOB(11) }],
          ["jobs:checks", { jobId: JOB(99) }],
          ["jobs:cost", { jobId: JOB(2) }],
          ["jobs:cost", { jobId: JOB(4) }],
          ["jobs:cost", { jobId: JOB(3) }],
          ["jobs:cost", { jobId: JOB(99) }],
        ],
      },
      {
        what: "a webhook job's deliveries",
        arrange: () => {
          board();
          item(1, "EO-1");
          event(1, 7, 1_000, "created", { item_id: ITEM(1) });
          event(2, 7, 2_000, "held", { event_key: "key-held" });
          event(3, 7, 2_000, "held", { event_key: "key-released" });
          event(4, 7, 2_500, "created", { event_key: "key-released", item_id: ITEM(98) });
          event(5, 7, 3_000, "rejected_signature", { payload: "", reason: "The signature did not match." });
          event(6, 7, 3_000, "exploded");
          event(7, 7, 500, "held", { event_key: "key-refused" });
          event(8, 7, 600, "refused", { event_key: "key-refused", reason: "It is paused." });
          event(9, 8, 100, "held");
          event(10, 11, 100, "created");
        },
        calls: [
          ["jobs:events", { jobId: JOB(7) }],
          ["jobs:events", { jobId: JOB(7), limit: 3 }],
          ["jobs:events", { jobId: JOB(8) }],
          ["jobs:events", { jobId: JOB(1) }],
          ["jobs:events", { jobId: JOB(11) }],
          ["jobs:events", { jobId: JOB(99) }],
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

/**
 * `jobs:create`, `jobs:update`, `jobs:regenerateSecret`, `jobs:resume` and `jobs:delete`, as the
 * TypeScript backend writes, answers and pushes them, for the writes in
 * rust/eo-core/src/ported/jobs.rs (`ported-jobs-writes.json`).
 *
 * A save naming where the job runs (it spawns each backend's CLI), a watch job's save or resume
 * (the module catalogue and the watch intake loop), a save on a pipeline whose entry step is
 * retired, and a replica's saves are recorded apart, with the core's answers for the placement
 * and the kick (ported.jobsBeyond.test.ts, rust/W8.md LE-1); apps/shell's own tests hold what a
 * writer the core has not reached still hands back.
 *
 * The ids a write mints are renamed in the order they appear (`steadied`), and so is a webhook
 * secret `jobs:regenerateSecret` mints (32 random bytes in hex): each is held to being 64 hex
 * digits and new, and the replay renames the shell's the same way.
 */
const WRITE_TABLES = [...TABLES, "people", "pipelines", "pipeline_steps"];

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
const HEX64 = /[0-9a-f]{64}/g;

/** Every string in a value, and every 64-hex run inside one. */
function knownStrings(value: unknown, strings: Set<string>, secrets: Set<string>): void {
  if (typeof value === "string") {
    strings.add(value);
    for (const match of value.matchAll(HEX64)) secrets.add(match[0]);
  } else if (Array.isArray(value)) value.forEach((item) => knownStrings(item, strings, secrets));
  else if (typeof value === "object" && value !== null) Object.values(value).forEach((item) => knownStrings(item, strings, secrets));
}

/** A case with what its writes minted renamed: ids whole, and secrets wherever they appear. */
function steadied(recorded: RecordedWriteCase): RecordedWriteCase {
  const known = new Set<string>();
  const knownSecrets = new Set<string>();
  knownStrings(recorded.tables, known, knownSecrets);
  for (const asked of recorded.calls) knownStrings(asked.payload, known, knownSecrets);
  const names = new Map<string, string>();
  const secrets = new Map<string, string>();
  const rename = (value: unknown): unknown => {
    if (typeof value === "string") {
      if (UUID.test(value) && !known.has(value)) {
        const name = names.get(value) ?? `0000ffff-0000-7000-8000-${String(names.size + 1).padStart(12, "0")}`;
        names.set(value, name);
        return name;
      }
      return value.replace(HEX64, (secret) => {
        if (knownSecrets.has(secret)) return secret;
        const name = secrets.get(secret) ?? `5ec2e7${String(secrets.size + 1).padStart(58, "0")}`;
        secrets.set(secret, name);
        return name;
      });
    }
    if (Array.isArray(value)) return value.map(rename);
    if (typeof value === "object" && value !== null) return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, rename(item)]));
    return value;
  };
  return {
    ...recorded,
    calls: recorded.calls.map((asked) => ({ ...asked, result: rename(asked.result), pushes: rename(asked.pushes) as RecordedWrite["pushes"] })),
    after: rename(recorded.after) as RecordedWriteCase["after"],
  };
}

describe("the jobs writes the shell makes in Rust", () => {
  it("write, answer and push as the TypeScript backend does", async () => {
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
    const LOCAL_PERSON = "01a0a0af-6d78-73d8-9954-953391d30f68";
    const PROJECT_C = id(0xa4);
    const PIPE_ARCHIVED = id(0xb3);
    const PIPE_NO_ENTRY = id(0xb4);
    const PIPE_RULES = id(0xb5);
    const PIPE_MODULE = id(0xb6);
    const PIPE_HOOKS = id(0xb7);
    const PIPE_OFF_BOARD = id(0xb8);
    const PIPE_PICK = id(0xb9);
    const PIPE_NONE = id(0xba);
    const PIPE_READ = id(0xbb);
    const STEP = (n: number): string => id(0x800 + n);
    const TYPE_N = (n: number): string => id(0x900 + n);
    const MISSING = id(0xfff);

    const setting = (key: string, value: unknown): void => insert("app_settings", { key, value: JSON.stringify(value), updated_at: 0 });
    const project = (projectId: string, prefix: string, createdAt: number): void =>
      insert("projects", { id: projectId, name: `${prefix} project`, key_prefix: prefix, created_at: createdAt, updated_at: createdAt });
    const itemType = (n: number, pack: string, slug: string, extra: Row = {}): void =>
      insert("item_types", { id: TYPE_N(n), project_id: null, pack_slug: pack, slug, label: slug, plural: `${slug}s`, container: 0, created_at: n, ...extra });
    const pipeline = (pipeId: string, name: string, entry: string | null, extra: Row = {}): void =>
      insert("pipelines", { id: pipeId, name, entry_step_id: entry, created_at: 1, updated_at: 1, ...extra });
    const step = (n: number, pipeId: string, extra: Row = {}): void => insert("pipeline_steps", { id: STEP(n), pipeline_id: pipeId, position: n, name: `Step ${n}`, ...extra });
    const workspace = (n: number, projectId: string | null, kind: string, config: unknown, position: number): void =>
      insert("workspaces", { id: WS(n), project_id: projectId, kind, config: JSON.stringify(config), position, created_at: n, updated_at: n });
    const job = (n: number, trigger: unknown, extra: Row = {}): void =>
      insert("jobs", {
        id: JOB(n),
        project_id: PROJECT_A,
        name: `Job ${n}`,
        trigger: typeof trigger === "string" ? trigger : JSON.stringify(trigger),
        pipeline_id: PIPE,
        template: JSON.stringify({ type: "task", title: "Check {{date}}", body: null }),
        owner_id: LOCAL_PERSON,
        created_at: 1_000 + n,
        updated_at: 1_000 + n,
        ...extra,
      });
    const item = (n: number, extra: Row = {}): void =>
      insert("items", { id: ITEM(n), key: `EO-${n}`, type_id: TYPE_N(1), title: `Item ${n}`, project_id: PROJECT_A, created_at: 1, updated_at: 1, ...extra });
    const occurrence = (n: number, jobN: number, dueAt: number, status: string, itemId: string | null): void =>
      insert("job_occurrences", { id: OCC(n), job_id: JOB(jobN), due_at: dueAt, fired_at: status === "fired" ? dueAt : null, status, reason: null, item_id: itemId });

    const rules = [
      { kind: "field", field: "customer" },
      { kind: "field", field: "due-date", message: "  " },
      { kind: "description" },
      { kind: "workspace", message: " a repository to work in " },
      { kind: "jira_key" },
      { kind: "legacy" },
      { kind: "module", module: "check-1", types: ["core:task"] },
      { kind: "field", field: "acceptance_criteria", types: ["developer:story"] },
      { kind: "field", field: "toString" },
      { kind: "field", field: "constructor" },
      { kind: "field", field: "_internal__name" },
    ];

    /** Everything the saves read: projects, types, pipelines and their entry steps, repositories, jobs and items. */
    const board = (): void => {
      insert("people", { id: LOCAL_PERSON, name: "You", created_at: 1 });
      project(PROJECT_A, "EO", 10);
      project(PROJECT_B, "KAN", 20);
      project(PROJECT_C, "MUL", 30);
      setting("ui.activeProjectId", PROJECT_A);
      const taskShape = JSON.stringify({
        type: "object",
        properties: { customer: { type: "string" }, "due-date": { type: "string" }, toString: { type: "string" }, _internal__name: { type: "string" } },
        required: [],
      });
      const storyShape = JSON.stringify({ type: "object", properties: { acceptance_criteria: { type: "array", items: { type: "string" } } }, required: [] });
      for (const [base, scope] of [
        [0, PROJECT_A],
        [20, PROJECT_C],
      ] as const) {
        itemType(base + 1, "core", "task", { project_id: scope, spec_shape: taskShape });
        itemType(base + 2, "developer", "story", { project_id: scope, spec_shape: storyShape });
        itemType(base + 3, "developer", "feature", { project_id: scope, container: 1 });
      }
      itemType(4, "core", "case", { project_id: PROJECT_A });
      itemType(5, "other", "case", { project_id: PROJECT_A });
      itemType(6, "core", "ticket", { project_id: PROJECT_B });
      itemType(7, "core", "broken", { project_id: PROJECT_A, spec_shape: JSON.stringify({ type: "object", properties: { customer: { type: "nope" } } }) });
      itemType(8, "core", "chore", { spec_shape: taskShape });
      pipeline(PIPE, "Delivery", STEP(1));
      step(1, PIPE);
      pipeline(OTHER_PIPE, "Other", STEP(2));
      step(2, OTHER_PIPE);
      pipeline(PIPE_ARCHIVED, "Gone", STEP(3), { archived_at: 5 });
      step(3, PIPE_ARCHIVED);
      pipeline(PIPE_NO_ENTRY, "Empty", null);
      pipeline(PIPE_RULES, "Strict", STEP(4), { entry_rules: JSON.stringify(rules) });
      step(4, PIPE_RULES);
      pipeline(PIPE_MODULE, "Checked", STEP(5), { entry_rules: JSON.stringify([{ kind: "module", module: "check-1", types: ["core:task"] }]) });
      step(5, PIPE_MODULE);
      pipeline(PIPE_HOOKS, "Hooks", STEP(6), { webhook_unattended: 1, updated_at: 3 });
      step(6, PIPE_HOOKS);
      pipeline(PIPE_OFF_BOARD, "Talk", STEP(7));
      step(7, PIPE_OFF_BOARD, { off_board: 1 });
      pipeline(PIPE_PICK, "Picks", STEP(8));
      step(8, PIPE_PICK, { workspace_id: WS(3) });
      pipeline(PIPE_NONE, "Nowhere", STEP(9));
      step(9, PIPE_NONE, { workspace_id: "none" });
      pipeline(PIPE_READ, "Reads", STEP(10));
      step(10, PIPE_READ, { workspace_mode: "read" });
      // A pipeline whose entry step names no step row.
      pipeline(id(0xbc), "Dangling", STEP(99));
      workspace(1, PROJECT_A, "git-worktree", { name: "eo", repoPath: "/repos/eo" }, 0);
      workspace(2, PROJECT_C, "git-worktree", { name: "shop", repoPath: "/repos/shop" }, 0);
      workspace(3, PROJECT_C, "folder", { path: "/srv/reports" }, 1);
      workspace(4, PROJECT_B, "none", {}, 0);
      job(1, { kind: "manual" });
      job(2, { kind: "webhook", path: "deploys", secret: SECRET }, { pipeline_id: PIPE_HOOKS });
      job(3, { kind: "schedule", schedule: { kind: "daily", hour: 8, minute: 30 }, timeZone: "Europe/Berlin" }, { paused_at: 500, paused_reason: "by hand" });
      job(4, { kind: "from-discussion", conversationId: ITEM(1) }, { pipeline_id: null, template: null });
      job(5, { kind: "manual" }, { deleted_at: 900 });
      job(6, { kind: "manual" }, { budget_per_occurrence_cents: 300, max_items_per_hour: 2, runs_on: "server", workspace_id: WS(1) });
      item(1, { title: "A conversation" });
      item(2);
      item(3);
      item(4);
      item(5, { archived_at: 77 });
      item(6, { type_id: MISSING });
      item(7, { title: "Another conversation" });
      occurrence(1, 1, 10, "fired", ITEM(2));
      occurrence(2, 1, 20, "fired", ITEM(3));
      occurrence(3, 1, 30, "fired", ITEM(2));
      occurrence(4, 1, 40, "fired", ITEM(5));
      occurrence(5, 1, 50, "fired", ITEM(99));
      occurrence(6, 1, 60, "skipped", ITEM(4));
      occurrence(7, 1, 70, "fired", null);
      occurrence(8, 1, 80, "fired", ITEM(6));
    };

    const manual = { kind: "manual" };
    const task = { type: "task", title: "Daily {{date}}" };
    const created = (extra: Record<string, unknown> = {}): Record<string, unknown> => ({ name: "A job", trigger: manual, pipelineId: PIPE, template: task, ...extra });

    const cases: { what: string; arrange: () => void; calls: [string, unknown?][] }[] = [
      {
        what: "every payload the writes refuse",
        arrange: board,
        calls: [
          ["jobs:create"],
          ["jobs:create", null],
          ["jobs:create", {}],
          ["jobs:create", { name: "", trigger: { kind: "x" } }],
          ["jobs:create", { name: "a", trigger: {} }],
          ["jobs:create", { name: "a", trigger: 5 }],
          ["jobs:create", { name: "a", trigger: [] }],
          ["jobs:create", { name: "a", trigger: { kind: null } }],
          ["jobs:create", { name: "a", trigger: { kind: "schedule" } }],
          ["jobs:create", { name: "a", trigger: { kind: "schedule", schedule: { kind: "daily", hour: 25, minute: 1.5 }, timeZone: "", catchUpWithinMinutes: -1 } }],
          ["jobs:create", { name: "a", trigger: { kind: "schedule", schedule: { kind: "zz" }, timeZone: 5 } }],
          ["jobs:create", { name: "a", trigger: { kind: "schedule", schedule: null, timeZone: "x", catchUpWithinMinutes: null } }],
          ["jobs:create", { name: "a", trigger: { kind: "schedule", schedule: { kind: "cron", expression: "" }, timeZone: "x" } }],
          ["jobs:create", { name: "a", trigger: { kind: "schedule", schedule: { kind: "cron" }, timeZone: "x" } }],
          ["jobs:create", { name: "a", trigger: { kind: "schedule", schedule: { kind: "weekly", weekday: 1e300, hour: -1e300, minute: -0.5 }, timeZone: "x", catchUpWithinMinutes: 1e300 } }],
          ["jobs:create", { name: "a", trigger: { kind: "webhook", path: "A", secret: "x" } }],
          ["jobs:create", { name: 5, trigger: { kind: "webhook", path: 5, secret: 5, mapping: null } }],
          ["jobs:create", { name: "a", trigger: { kind: "webhook", path: "abc", secret: "x".repeat(32), mapping: { title: 5, spec: { a: 1 } } } }],
          ["jobs:create", { name: "a", trigger: { kind: "webhook", path: "abc", secret: "x".repeat(32), mapping: { title: null, body: "b", eventKey: 3, spec: [] } } }],
          ["jobs:create", { name: "a", trigger: { kind: "webhook", path: "abc", secret: "x".repeat(32), mapping: [] } }],
          ["jobs:create", { name: "a", trigger: { kind: "webhook", path: "abc", secret: "x".repeat(32), mapping: { spec: null } } }],
          ["jobs:create", { name: "a", trigger: { kind: "webhook", path: "abc", secret: "x".repeat(32), mapping: { spec: { b: 1, "2": true } } } }],
          ["jobs:create", { name: "a", trigger: { kind: "webhook", path: "abc", secret: "😀".repeat(16) } }],
          ["jobs:create", { name: "a", trigger: { kind: "from-discussion" } }],
          ["jobs:create", { name: "a", trigger: { kind: "watch" } }],
          ["jobs:create", { name: "a", trigger: { kind: "watch", moduleId: "", inputs: [], everyMinutes: 0.5, waitWhileOpen: "x" } }],
          ["jobs:create", { name: "a", trigger: { kind: "watch", moduleId: 5, inputs: null, everyMinutes: 0, waitWhileOpen: null } }],
          ["jobs:create", { name: "a", trigger: { kind: "watch", moduleId: "m", inputs: { b: 1, "2": [] }, everyMinutes: 1e300 } }],
          ["jobs:create", { name: "a", trigger: manual, runsOn: "moon" }],
          ["jobs:create", { name: "a", trigger: manual, runsOn: null }],
          ["jobs:create", { name: "a", trigger: manual, projectId: 5, pipelineId: 5, template: { type: "", title: 5, body: 1 }, budgetPerOccurrenceCents: -1.5, maxItemsPerHour: 0, workspaceId: 1 }],
          ["jobs:create", { name: "a", trigger: manual, template: 5, budgetPerOccurrenceCents: "1", maxItemsPerHour: 1.5 }],
          ["jobs:create", { name: "a", trigger: manual, template: {}, budgetPerOccurrenceCents: 1e300, maxItemsPerHour: -1e300 }],
          ["jobs:create", { name: "a", trigger: manual, template: [] }],
          ["jobs:update"],
          ["jobs:update", {}],
          ["jobs:update", { jobId: JOB(1), name: "" }],
          ["jobs:update", { jobId: 5, name: 5, trigger: { kind: "nope" }, pipelineId: 5, template: { type: "t" }, budgetPerOccurrenceCents: -1, maxItemsPerHour: 0, runsOn: "moon", workspaceId: [] }],
          ["jobs:update", { jobId: JOB(1), runsOn: null }],
          ["jobs:regenerateSecret"],
          ["jobs:regenerateSecret", { jobId: 5 }],
          ["jobs:resume", null],
          ["jobs:resume", { jobId: {} }],
          ["jobs:delete", {}],
          ["jobs:delete", { jobId: JOB(1), archiveItems: "yes" }],
          ["jobs:delete", { archiveItems: 1 }],
          ["jobs:delete", "x"],
        ],
      },
      {
        what: "a job with no name, no pipeline or no template",
        arrange: board,
        calls: [
          ["jobs:create", { name: " \t ", trigger: manual, pipelineId: PIPE, template: task }],
          ["jobs:create", { name: "Manual", trigger: manual }],
          ["jobs:create", { name: "Manual", trigger: manual, pipelineId: PIPE }],
          ["jobs:create", { name: "Manual", trigger: manual, template: task, pipelineId: null }],
          ["jobs:create", { name: "Manual", trigger: manual, template: null, pipelineId: PIPE }],
        ],
      },
      {
        what: "no local person to own it",
        arrange: () => {
          board();
          db.run(sql`DELETE FROM people`);
        },
        calls: [
          ["jobs:create", created()],
          ["jobs:create", { name: "  ", trigger: manual }],
        ],
      },
      {
        what: "made, on the active project, another, none and one with no types",
        arrange: board,
        calls: [
          ["jobs:create", created({ name: "  Morning report  ", budgetPerOccurrenceCents: 250, maxItemsPerHour: 3, workspaceId: null })],
          ["jobs:create", created({ projectId: null, budgetPerOccurrenceCents: null, maxItemsPerHour: null })],
          ["jobs:create", created({ projectId: null, template: { type: "chore", title: "Tidy" }, budgetPerOccurrenceCents: null, maxItemsPerHour: null })],
          ["jobs:create", created({ projectId: PROJECT_B, template: { type: "ticket", title: "t", body: "b" } })],
          ["jobs:create", created({ projectId: PROJECT_B })],
          ["jobs:create", created({ projectId: "nobody" })],
          ["jobs:create", created({ projectId: null, template: { type: "ticket", title: "t" } })],
        ],
      },
      {
        what: "no active project: the oldest open one",
        arrange: () => {
          board();
          db.run(sql`DELETE FROM app_settings`);
        },
        calls: [["jobs:create", created({ name: "Unscoped" })]],
      },
      {
        what: "the item type, by word and by its pack",
        arrange: board,
        calls: [
          ["jobs:create", created({ template: { type: "case", title: "t" } })],
          ["jobs:create", created({ template: { type: "other:case", title: "t" } })],
          ["jobs:create", created({ template: { type: "zzz:case", title: "t" } })],
          ["jobs:create", created({ template: { type: ":case", title: "t" } })],
          ["jobs:create", created({ template: { type: "core:", title: "t" } })],
          ["jobs:create", created({ template: { type: "developer:story", title: "t" } })],
          ["jobs:create", created({ projectId: null, template: { type: "case", title: "t" } })],
        ],
      },
      {
        what: "a pipeline that is gone, deleted, or has nowhere to start",
        arrange: board,
        calls: [
          ["jobs:create", created({ pipelineId: MISSING })],
          ["jobs:create", created({ pipelineId: PIPE_ARCHIVED })],
          ["jobs:create", created({ pipelineId: PIPE_NO_ENTRY })],
          ["jobs:create", created({ pipelineId: id(0xbc) })],
        ],
      },
      {
        what: "schedules",
        arrange: board,
        calls: [
          ["jobs:create", created({ trigger: { kind: "schedule", schedule: { kind: "daily", hour: 8, minute: 0 }, timeZone: "Europe/Berln" } })],
          ["jobs:create", created({ trigger: { kind: "schedule", schedule: { kind: "cron", expression: "61 * * * *" }, timeZone: "UTC" } })],
          ["jobs:create", created({ trigger: { kind: "schedule", schedule: { kind: "cron", expression: "a b" }, timeZone: "UTC" } })],
          ["jobs:create", created({ trigger: { kind: "schedule", schedule: { kind: "daily", hour: 8.0, minute: 30 }, timeZone: "Europe/Berlin", extra: 1 } })],
          ["jobs:create", created({ trigger: { kind: "schedule", schedule: { kind: "weekly", weekday: 1, hour: 9, minute: 0 }, timeZone: "America/New_York", catchUpWithinMinutes: 0 } })],
          ["jobs:create", created({ trigger: { kind: "schedule", schedule: { kind: "cron", expression: "0 0 31 2 *" }, timeZone: "UTC" } })],
        ],
      },
      {
        what: "webhooks: an address taken, and a new one",
        arrange: board,
        calls: [
          ["jobs:create", created({ trigger: { kind: "webhook", path: "deploys", secret: SECRET } })],
          ["jobs:create", created({ trigger: { kind: "webhook", path: "new-hook", secret: SECRET, mapping: { title: "$.t", spec: { b: "$.b", "10": "$.ten", "2": "$.two" } } } })],
          ["jobs:create", created({ trigger: { kind: "webhook", path: "new-hook", secret: SECRET } })],
        ],
      },
      {
        what: "a conversation's job",
        arrange: board,
        calls: [
          ["jobs:create", { name: "Chat", trigger: { kind: "from-discussion", conversationId: MISSING } }],
          ["jobs:create", { name: "Chat", trigger: { kind: "from-discussion", conversationId: ITEM(6) } }],
          ["jobs:create", { name: "Chat again", trigger: { kind: "from-discussion", conversationId: ITEM(1) }, pipelineId: PIPE, template: task }],
          ["jobs:create", { name: " New chat ", trigger: { kind: "from-discussion", conversationId: ITEM(7) }, pipelineId: PIPE, template: task, budgetPerOccurrenceCents: 9, workspaceId: WS(1) }],
          ["jobs:create", { name: "Chat thrice", trigger: { kind: "from-discussion", conversationId: ITEM(7) } }],
        ],
      },
      {
        what: "a pipeline's entry rules, and a module rule's notice",
        arrange: board,
        calls: [
          ["jobs:create", created({ pipelineId: PIPE_RULES })],
          ["jobs:create", created({ pipelineId: PIPE_RULES, template: { type: "task", title: "t", body: " \n " } })],
          ["jobs:create", created({ pipelineId: PIPE_RULES, template: { type: "task", title: "t", body: "Do it" } })],
          ["jobs:create", created({ pipelineId: PIPE_RULES, template: { type: "developer:story", title: "t" } })],
          ["jobs:create", created({ pipelineId: PIPE_RULES, template: { type: "broken", title: "t" } })],
          ["jobs:create", created({ pipelineId: PIPE_RULES, trigger: { kind: "webhook", path: "mapped", secret: SECRET, mapping: { body: "$.b", spec: { customer: "$.c", "due-date": "$.d", constructor: "$.x" } } } })],
          ["jobs:create", created({ pipelineId: PIPE_MODULE })],
          ["jobs:create", created({ pipelineId: PIPE_MODULE, template: { type: "developer:story", title: "t" } })],
        ],
      },
      {
        what: "repositories",
        arrange: board,
        calls: [
          ["jobs:create", created({ projectId: PROJECT_C })],
          ["jobs:create", created({ projectId: PROJECT_C, workspaceId: WS(3) })],
          ["jobs:create", created({ projectId: PROJECT_C, workspaceId: WS(1) })],
          ["jobs:create", created({ projectId: PROJECT_C, workspaceId: MISSING })],
          ["jobs:create", created({ projectId: PROJECT_C, pipelineId: PIPE_OFF_BOARD })],
          ["jobs:create", created({ projectId: PROJECT_C, pipelineId: PIPE_PICK })],
          ["jobs:create", created({ projectId: PROJECT_C, pipelineId: PIPE_NONE })],
          ["jobs:create", created({ projectId: PROJECT_C, pipelineId: PIPE_READ })],
          ["jobs:create", created({ projectId: PROJECT_C, template: { type: "developer:feature", title: "t" } })],
          ["jobs:create", created({ projectId: PROJECT_A, workspaceId: WS(3) })],
          ["jobs:create", created({ projectId: null, workspaceId: WS(3) })],
          ["jobs:create", created({ projectId: PROJECT_B, template: { type: "ticket", title: "t" }, workspaceId: WS(4) })],
        ],
      },
      {
        what: "a project's first repository is a folder",
        arrange: () => {
          board();
          db.run(sql`UPDATE workspaces SET position = 5 WHERE id = ${WS(2)}`);
        },
        calls: [["jobs:create", created({ projectId: PROJECT_C })]],
      },
      {
        what: "updates refused",
        arrange: board,
        calls: [
          ["jobs:update", { jobId: MISSING, name: "x" }],
          ["jobs:update", { jobId: JOB(5), name: "x" }],
          ["jobs:update", { jobId: JOB(4), name: "x" }],
          ["jobs:update", { jobId: JOB(1), name: " 　 " }],
          ["jobs:update", { jobId: JOB(1), trigger: { kind: "from-discussion", conversationId: ITEM(1) } }],
          ["jobs:update", { jobId: JOB(1), pipelineId: null }],
          ["jobs:update", { jobId: JOB(1), template: null }],
          ["jobs:update", { jobId: JOB(1), pipelineId: PIPE_ARCHIVED }],
          ["jobs:update", { jobId: JOB(1), trigger: { kind: "webhook", path: "deploys", secret: SECRET } }],
          ["jobs:update", { jobId: JOB(1), template: { type: "nothing", title: "t" } }],
          ["jobs:update", { jobId: JOB(1), workspaceId: WS(2) }],
          ["jobs:update", { jobId: JOB(1), pipelineId: PIPE_RULES }],
          ["jobs:update", { jobId: JOB(1), trigger: { kind: "schedule", schedule: { kind: "daily", hour: 1, minute: 2 }, timeZone: "Mars/Olympus" } }],
        ],
      },
      {
        what: "updates made",
        arrange: board,
        calls: [
          ["jobs:update", { jobId: JOB(1), name: "  Renamed  " }],
          ["jobs:update", { jobId: JOB(6), budgetPerOccurrenceCents: null, maxItemsPerHour: 7, runsOn: "server" }],
          ["jobs:update", { jobId: JOB(1), runsOn: "device", workspaceId: WS(1) }],
          ["jobs:update", { jobId: JOB(3), trigger: { kind: "schedule", schedule: { kind: "cron", expression: "*/15 9-17 * * 1-5" }, timeZone: "UTC" } }],
          ["jobs:update", { jobId: JOB(1), pipelineId: PIPE_MODULE, template: { type: "task", title: "New" } }],
          ["jobs:update", { jobId: JOB(2), trigger: { kind: "webhook", path: "deploys", secret: SECRET, mapping: { spec: { "3": "$.x", a: "$.a" } } } }],
          ["jobs:update", { jobId: JOB(1), pipelineId: PIPE_RULES, template: { type: "task", title: "t", body: "b" } }],
          ["jobs:update", { jobId: JOB(1) }],
        ],
      },
      {
        what: "a saved job the response schema refuses",
        arrange: () => {
          board();
          db.run(sql`UPDATE jobs SET created_at = 'yesterday' WHERE id = ${JOB(1)}`);
        },
        calls: [
          ["jobs:update", { jobId: JOB(1), name: "Renamed" }],
          ["jobs:resume", { jobId: JOB(1) }],
          ["jobs:delete", { jobId: JOB(1) }],
        ],
      },
      {
        what: "an edit that takes a pipeline's last webhook job off it drops its waiver",
        arrange: board,
        calls: [
          ["jobs:update", { jobId: JOB(2), name: "Still a webhook" }],
          ["jobs:update", { jobId: JOB(2), trigger: manual }],
        ],
      },
      {
        what: "a webhook job's secret",
        arrange: () => {
          board();
          job(7, { kind: "webhook", path: "archived-hook", secret: SECRET }, { pipeline_id: PIPE_ARCHIVED });
        },
        calls: [
          ["jobs:regenerateSecret", { jobId: MISSING }],
          ["jobs:regenerateSecret", { jobId: JOB(5) }],
          ["jobs:regenerateSecret", { jobId: JOB(1) }],
          ["jobs:regenerateSecret", { jobId: JOB(7) }],
          ["jobs:regenerateSecret", { jobId: JOB(2) }],
          ["jobs:regenerateSecret", { jobId: JOB(2) }],
        ],
      },
      {
        what: "resuming",
        arrange: board,
        calls: [
          ["jobs:resume", { jobId: MISSING }],
          ["jobs:resume", { jobId: JOB(3) }],
          ["jobs:resume", { jobId: JOB(1) }],
          ["jobs:resume", { jobId: JOB(5) }],
          ["jobs:resume", { jobId: JOB(4) }],
        ],
      },
      {
        what: "deleting, keeping the work",
        arrange: board,
        calls: [
          ["jobs:delete", { jobId: MISSING }],
          ["jobs:delete", { jobId: JOB(5), archiveItems: true }],
          ["jobs:delete", { jobId: JOB(1) }],
          ["jobs:delete", { jobId: JOB(1), archiveItems: true }],
        ],
      },
      {
        what: "deleting, archiving the work",
        arrange: board,
        calls: [
          ["jobs:delete", { jobId: JOB(1), archiveItems: true }],
          ["jobs:delete", { jobId: JOB(6), archiveItems: true }],
        ],
      },
      {
        what: "deleting a conversation's job, and a pipeline's last webhook job",
        arrange: board,
        calls: [
          ["jobs:delete", { jobId: JOB(4), archiveItems: false }],
          ["jobs:delete", { jobId: JOB(2) }],
        ],
      },
      {
        what: "deleting one of two webhook jobs, and a conversation already archived",
        arrange: () => {
          board();
          job(7, { kind: "webhook", path: "second", secret: SECRET }, { pipeline_id: PIPE_HOOKS });
          db.run(sql`UPDATE items SET archived_at = 3 WHERE id = ${ITEM(1)}`);
        },
        calls: [
          ["jobs:delete", { jobId: JOB(2) }],
          ["jobs:delete", { jobId: JOB(4) }],
        ],
      },
    ];

    const recorded: RecordedWriteCase[] = [];
    for (const { what, arrange, calls } of cases) {
      clearTables(db, WRITE_TABLES);
      arrange();
      const tables = snapshot(db, WRITE_TABLES);
      const made: RecordedWrite[] = [];
      for (const [channel, payload] of calls) made.push(await write(backend, NOW, channel, payload));
      recorded.push(steadied({ what, now: NOW, tables, calls: made, after: snapshot(db, WRITE_TABLES) }));
    }
    const minted = JSON.stringify(recorded).match(/5ec2e7[0-9]{58}/g) ?? [];
    expect(new Set(minted).size).toBe(2);
    holdTo("ported-jobs-writes.json", { cases: recorded });
  });
});
