import { sql } from "drizzle-orm";
import { afterAll, beforeAll, describe, it, vi } from "vitest";
import { clearTables, holdTo, snapshot, startPortedBackend, write, type PortedBackend, type RecordedWriteCase } from "../testing/portedRecorder.js";

/**
 * W8 LC-2 (rust/W8.md): `jobs:testEvent` as `sendTestWebhookEventCommand`
 * (`ipc/jobWebhookCommands.ts`) answers it, through `receiveWebhook`'s door, for
 * `rust/eo-core/src/core/jobs/test_event.rs`. Each case is the rows a press finds and the presses
 * made, with the clock stopped: what each answered, pushed and announced, and the rows after (the
 * event's row, the item filed with its payload attached under EO's note, a held event's message
 * to the job's owner). The replay is `apps/shell/tests/ported/jobs_test_event.rs`.
 *
 * A press mints a nonce, which the sample carries in its body, so the body's hash (the event key
 * where the mapping names none) differs on every run: every id is renamed wherever it appears,
 * inside a string too, the hash is recorded as what it is the hash of, and an attachment's path
 * as where under the attachments folder it was stored.
 */
vi.mock("electron", () => {
  throw new Error("The shell's backend loaded Electron.");
});

const CLEARED = [
  "projects",
  "pipelines",
  "pipeline_steps",
  "pipeline_versions",
  "workspaces",
  "jobs",
  "job_occurrences",
  "job_events",
  "items",
  "item_extensions",
  "key_counters",
  "messages",
  "comments",
  "attachments",
];
const TABLES = [...CLEARED, "item_types"];
const WRITTEN = ["items", "item_extensions", "key_counters", "job_events", "job_occurrences", "messages", "comments", "attachments", "pipeline_versions", "jobs"];
/** 2025-06-15T15:06:40Z. */
const NOW = 1_750_000_000_000;

const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;
const PROJECT = id(0xa1);
const OWNER = "01a0a0af-6d78-73d8-9954-953391d30f68";
const JOB = (n: number): string => id(0x200 + n);
const SECRET = "whsec_recorded_for_the_jobs_test_event";

type Row = Record<string, string | number | null>;

/**
 * Every id not authored here renamed in order of first appearance, wherever it appears; a
 * sha256 hex recorded as the hash it is; an attachment's path from its `files` folder on.
 */
function steady<T>(recorded: T): T {
  const names = new Map<string, string>();
  const uuid = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/g;
  const authored = (value: string): boolean => value.startsWith("01900000-") || value === OWNER;
  const rename = (value: unknown): unknown => {
    if (typeof value === "string") {
      if (/^[0-9a-f]{64}$/.test(value)) return "<sha256>";
      const path = value.indexOf("/files/");
      const text = path > 0 && value.startsWith("/") ? `<attachments>${value.slice(path)}` : value;
      return text.replace(uuid, (found) => {
        if (authored(found)) return found;
        const name = names.get(found) ?? `0000ffff-0000-7000-8000-${String(names.size + 1).padStart(12, "0")}`;
        names.set(found, name);
        return name;
      });
    }
    if (Array.isArray(value)) return value.map(rename);
    if (typeof value === "object" && value !== null) return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, rename(item)]));
    return value;
  };
  return rename(recorded) as T;
}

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

describe("jobs:testEvent on the core", () => {
  it("sends, holds, refuses and answers as the TypeScript backend does", async () => {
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
      db.run(sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at)
        SELECT ${id(0xd1)}, ${PROJECT}, pack_slug, slug, label, plural, container, spec_shape, action_overrides, 1
        FROM item_types WHERE slug = 'story' AND project_id IS NULL`);
    };
    const unmapped = { title: null, body: null, eventKey: null, spec: {} };
    const hook = (path: string, mapping: unknown = unmapped): unknown => ({ kind: "webhook", path, secret: SECRET, mapping });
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
    const heldBefore = (n: number): void =>
      insert("job_events", {
        id: id(0x300 + n),
        job_id: JOB(n),
        received_at: NOW - 60_000,
        event_key: "earlier",
        payload: '{"earlier":true}',
        outcome: "held",
        reason: "This job is paused.",
        item_id: null,
      });

    const cases: { what: string; arrange: () => void; calls: unknown[] }[] = [
      { what: "the payload refused", arrange: () => {}, calls: [undefined, null, {}, { jobId: 1 }, "x"] },
      {
        what: "the jobs there is nothing to send",
        arrange: () => {
          pipeline();
          job(1, hook("gone"), { deleted_at: 900 });
          job(2, { kind: "manual" });
        },
        calls: [{ jobId: JOB(99) }, { jobId: JOB(1) }, { jobId: JOB(2) }],
      },
      {
        what: "an unmapped job files an item twice, the payload attached",
        arrange: () => {
          pipeline();
          job(1, hook("deploys"));
        },
        calls: [{ jobId: JOB(1) }, { jobId: JOB(1) }],
      },
      {
        what: "a mapped job files the sample's title, body and key",
        arrange: () => {
          pipeline();
          job(1, hook("alerts", { title: "/summary", body: "/detail/text", eventKey: "/delivery", spec: {} }));
        },
        calls: [{ jobId: JOB(1) }],
      },
      {
        what: "a paused job holds the event and tells its owner once",
        arrange: () => {
          pipeline();
          job(1, hook("deploys"), { paused_at: 500, paused_reason: "by hand" });
        },
        calls: [{ jobId: JOB(1) }, { jobId: JOB(1) }],
      },
      {
        what: "an event behind earlier ones waits with them",
        arrange: () => {
          pipeline();
          job(1, hook("deploys"));
          heldBefore(1);
        },
        calls: [{ jobId: JOB(1) }],
      },
      {
        what: "a job whose pipeline is gone, and one with no template",
        arrange: () => {
          pipeline();
          job(1, hook("first"), { pipeline_id: "nowhere" });
          job(2, hook("second"), { template: null });
        },
        calls: [{ jobId: JOB(1) }, { jobId: JOB(2) }],
      },
      {
        what: "a pipeline with no step for new work",
        arrange: () => {
          pipeline();
          db.run(sql`UPDATE pipelines SET entry_step_id = NULL WHERE id = 'intake'`);
          job(1, hook("deploys"));
        },
        calls: [{ jobId: JOB(1) }],
      },
    ];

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
      for (const payload of calls) made.push(await write(backend, NOW, "jobs:testEvent", payload));
      recorded.push({ what, now: NOW, tables, calls: made, after: snapshot(db, WRITTEN) });
    }
    holdTo("ported-jobs-test-event.json", { cases: steady(recorded) });
  });
});
