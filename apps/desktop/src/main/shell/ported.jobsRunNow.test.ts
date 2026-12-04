import { sql } from "drizzle-orm";
import { afterAll, beforeAll, describe, it, vi } from "vitest";
import { clearTables, holdTo, snapshot, startPortedBackend, steadyIds, write, type PortedBackend, type RecordedWriteCase } from "../testing/portedRecorder.js";

/**
 * W8 C3 (rust/W8.md): `jobs:runNow` as `runJobNowChecked` (`ipc/jobCommands.ts`) answers it, for
 * `rust/eo-core/src/core/jobs/run_now.rs`, which fires through the job scheduler's own
 * `fire_job` on the core's actor. Each case is the rows a press finds and the presses made, with
 * the clock stopped: what each answered and pushed, and the rows after (the item filed, its key,
 * the occurrence, a refusal's message to the job's owner). The replay is
 * `apps/shell/tests/ported/jobs_run_now.rs`, which renames the ids a press mints on both sides
 * in order of first appearance.
 */
vi.mock("electron", () => {
  throw new Error("The shell's backend loaded Electron.");
});

/** The rows a press reads and writes. `item_types` is kept as the backend made it, and recorded. */
const CLEARED = ["projects", "pipelines", "pipeline_steps", "pipeline_versions", "workspaces", "jobs", "job_occurrences", "items", "item_extensions", "key_counters", "messages"];
const TABLES = [...CLEARED, "item_types"];
const WRITTEN = ["items", "item_extensions", "key_counters", "job_occurrences", "messages", "pipeline_versions", "pipelines", "jobs"];
/** 2025-06-15T15:06:40Z. */
const NOW = 1_750_000_000_000;

const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;
const PROJECT = id(0xa1);
const OWNER = "01a0a0af-6d78-73d8-9954-953391d30f68";
const JOB = (n: number): string => id(0x200 + n);

type Row = Record<string, string | number | null>;

let backend: PortedBackend;

beforeAll(async () => {
  vi.spyOn(console, "log").mockImplementation(() => {});
  vi.spyOn(console, "warn").mockImplementation(() => {});
  vi.spyOn(console, "error").mockImplementation(() => {});
  backend = await startPortedBackend();
  // Nothing may dispatch what a press files.
  await backend.invoke("engine:pause", { cancelRunning: true });
});

afterAll(async () => {
  await backend.stop();
});

describe("jobs:runNow on the core", () => {
  it("fires, refuses and answers as the TypeScript backend does", async () => {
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
    const pipeline = (): void => {
      insert("projects", { id: PROJECT, name: "Scenarios", key_prefix: "SC", created_at: 1, updated_at: 1 });
      insert("pipelines", { id: "intake", name: "Intake", project_id: PROJECT, entry_step_id: "triage", created_at: 1, updated_at: 1 });
      insert("pipeline_steps", { id: "triage", pipeline_id: "intake", position: 0, name: "Triage", type: "user", is_terminal: 0 });
      insert("pipeline_steps", { id: "done", pipeline_id: "intake", position: 1, name: "Done", type: "user", is_terminal: 1 });
      // The project's own story type, as a project made from a template has.
      db.run(sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at)
        SELECT ${id(0xd1)}, ${PROJECT}, pack_slug, slug, label, plural, container, spec_shape, action_overrides, 1
        FROM item_types WHERE slug = 'story' AND project_id IS NULL`);
    };
    const job = (n: number, trigger: unknown, extra: Row = {}): void =>
      insert("jobs", {
        id: JOB(n),
        project_id: PROJECT,
        name: `Job ${n}`,
        trigger: JSON.stringify(trigger),
        pipeline_id: "intake",
        template: JSON.stringify({ type: "story", title: "{{job}} on {{date}}", body: "Filed by {{job}}." }),
        owner_id: OWNER,
        created_at: 1_000 + n,
        updated_at: 1_000 + n,
        ...extra,
      });
    const daily = { kind: "schedule", schedule: { kind: "daily", hour: 10, minute: 0 }, timeZone: "Europe/Berlin", catchUpWithinMinutes: 180 };

    const cases: { what: string; arrange: () => void; calls: unknown[] }[] = [
      { what: "the payload refused", arrange: () => {}, calls: [undefined, null, {}, { jobId: 1 }, "x"] },
      { what: "a job that does not exist", arrange: pipeline, calls: [{ jobId: JOB(99) }] },
      {
        what: "the jobs nobody can run now",
        arrange: () => {
          pipeline();
          job(1, { kind: "manual" }, { deleted_at: 900 });
          job(2, { kind: "from-discussion", conversationId: "conv-1" });
          job(3, { kind: "watch", moduleId: "module-1", everyMinutes: 15 });
        },
        calls: [{ jobId: JOB(1) }, { jobId: JOB(2) }, { jobId: JOB(3) }],
      },
      {
        what: "a manual job fires twice, a key each",
        arrange: () => {
          pipeline();
          job(1, { kind: "manual" });
        },
        calls: [{ jobId: JOB(1) }, { jobId: JOB(1) }],
      },
      {
        what: "a schedule run ahead of its time",
        arrange: () => {
          pipeline();
          job(1, daily);
        },
        calls: [{ jobId: JOB(1), extra: "dropped" }],
      },
      {
        what: "a paused job writes a failed occurrence and tells its owner",
        arrange: () => {
          pipeline();
          job(1, { kind: "manual" }, { paused_at: 500, paused_reason: "by hand" });
        },
        calls: [{ jobId: JOB(1) }],
      },
      {
        what: "a job with no template, and one whose pipeline is gone",
        arrange: () => {
          pipeline();
          job(1, { kind: "manual" }, { template: null });
          job(2, { kind: "manual" }, { pipeline_id: "nowhere" });
        },
        calls: [{ jobId: JOB(1) }, { jobId: JOB(2) }],
      },
      {
        what: "a pipeline with no step for new work",
        arrange: () => {
          pipeline();
          db.run(sql`UPDATE pipelines SET entry_step_id = NULL WHERE id = 'intake'`);
          job(1, { kind: "manual" });
        },
        calls: [{ jobId: JOB(1) }],
      },
    ];

    // The item types the backend seeded at start carry the time it started; pinned, and their
    // ids renamed below, so the recording is the same on every run.
    db.run(sql`UPDATE item_types SET created_at = 1 WHERE project_id IS NULL`);
    const recorded: RecordedWriteCase[] = [];
    for (const { what, arrange, calls } of cases) {
      db.run(sql`PRAGMA foreign_keys = OFF`);
      clearTables(db, CLEARED);
      db.run(sql`DELETE FROM item_types WHERE project_id IS NOT NULL`);
      arrange();
      db.run(sql`PRAGMA foreign_keys = ON`);
      const tables = snapshot(db, TABLES);
      const made = [];
      for (const payload of calls) made.push(await write(backend, NOW, "jobs:runNow", payload));
      recorded.push({ what, now: NOW, tables, calls: made, after: snapshot(db, WRITTEN) });
    }
    holdTo("ported-jobs-run-now.json", { cases: steadyIds(recorded, (value) => value.startsWith("01900000-") || value === OWNER) });
  });
});
