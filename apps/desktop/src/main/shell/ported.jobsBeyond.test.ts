import { sql } from "drizzle-orm";
import { ipcContract } from "@eo/core";
import { afterAll, it, vi } from "vitest";
import type { DbHandle } from "../db/client.js";
import { markReplica } from "../db/recordRole.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import { createJobCommand, deleteJobCommand, resumeJobCommand, updateJobCommand } from "../ipc/jobCommands.js";
import { regenerateWebhookSecretCommand } from "../ipc/jobWebhookCommands.js";
import { backendLabel } from "../ipc/runtimeCommands.js";
import { kickWatchIntakeWith } from "../jobs/watch.js";
import type { ModuleSecretsOptions } from "../modules/secrets.js";
import { holdTo, snapshot } from "../testing/portedRecorder.js";

/**
 * What the shell's `jobs:*` writes handed back to the backend until rust/W8.md LE-1, as the
 * TypeScript answers it, for rust/eo-core/src/ported/jobs.rs (`ported-jobs-beyond.json`): a
 * save that asks where the job runs (`refusePlacement`, with the backends' sign-in a stand-in
 * answer as `backendAuthKinds` would give it), a watch job's save (`watchTriggerProblem`) and
 * resume (`resumeWatch`, its kick counted), a save on a pipeline whose entry step is retired
 * (`versionForArrival`, which files the pipeline's first version), and the saves and the delete
 * on a desktop that is an organisation's replica (`dropWebhookWaiversWithoutEntry`).
 *
 * Each command is called as its registration calls it, on a payload the contract has parsed;
 * the registration's pushes are `ported-jobs-writes.json`'s, recorded through the backend. The
 * replica is the device record's mark (`markReplica`). The clock is stopped, and what a write
 * mints is renamed by the replay, `apps/shell/tests/ported/jobs_beyond.rs`.
 */
vi.mock("electron", () => {
  throw new Error("The shell's backend loaded Electron.");
});

const NOW = 1_750_000_000_000;
const TABLES = [
  "app_settings",
  "people",
  "projects",
  "item_types",
  "agents",
  "modules",
  "pipelines",
  "pipeline_steps",
  "pipeline_versions",
  "jobs",
  "job_watch_states",
  "published_sections",
] as const;

const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;
const LOCAL_PERSON = "01a0a0af-6d78-73d8-9954-953391d30f68";
const PROJECT = id(0xa1);
const MOVED = id(0xa2);
const PIPE = id(0xb1);
const RETIRED_PIPE = id(0xb2);
const HOOKS = id(0xb3);
const AGENT_PIPE = id(0xb4);
const SECRET_PIPE = id(0xb5);
const STEP = (n: number): string => id(0x800 + n);
const JOB = (n: number): string => id(0x200 + n);
const MODULE = (n: number): string => id(0x500 + n);
const AGENT = id(0x300);
const SECRET = "s".repeat(40);

type Row = Record<string, string | number | null>;
type Insert = (table: string, row: Row) => void;

const template = { type: "task", title: "Filed", body: null };
const manual = { kind: "manual" };
const watching = (moduleId: string, extra: Record<string, unknown> = {}): Record<string, unknown> => ({ kind: "watch", moduleId, everyMinutes: 5, ...extra });

const manifest = (row: Record<string, unknown>): string =>
  JSON.stringify({
    name: "Watcher",
    description: "Looks.",
    inputs: { query: { type: "string", required: true } },
    needs: { bin: [], env: [], network: false, item: false, comment: false, attach: false, create: true },
    results: ["done"],
    watch: true,
    ...row,
  });

function board(insert: Insert): void {
  insert("people", { id: LOCAL_PERSON, name: "You", created_at: 1 });
  insert("projects", { id: PROJECT, name: "Scenarios", key_prefix: "SC", created_at: 1, updated_at: 1 });
  insert("projects", { id: MOVED, name: "Moved", key_prefix: "MV", created_at: 2, updated_at: 2, managed_at: 3 });
  insert("app_settings", { key: "ui.activeProjectId", value: JSON.stringify(PROJECT), updated_at: 1 });
  insert("item_types", { id: id(0x901), project_id: PROJECT, pack_slug: "core", slug: "task", label: "Task", plural: "Tasks", container: 0, created_at: 1 });
  insert("item_types", { id: id(0x902), project_id: MOVED, pack_slug: "core", slug: "task", label: "Task", plural: "Tasks", container: 0, created_at: 1 });
  insert("pipelines", { id: PIPE, name: "Delivery", entry_step_id: STEP(1), created_at: 1, updated_at: 1 });
  insert("pipeline_steps", { id: STEP(1), pipeline_id: PIPE, position: 0, name: "Do", type: "user", is_terminal: 0 });
  // An entry step retired at version 2, whose version 1 asks for a description.
  insert("pipelines", {
    id: RETIRED_PIPE,
    name: "Old",
    entry_step_id: STEP(2),
    created_at: 1,
    updated_at: 1,
    entry_rules: JSON.stringify([{ kind: "field", field: "estimate" }]),
  });
  insert("pipeline_steps", { id: STEP(2), pipeline_id: RETIRED_PIPE, position: 0, name: "Was", type: "user", is_terminal: 0, retired_version: 2 });
  insert("pipeline_steps", { id: STEP(3), pipeline_id: RETIRED_PIPE, position: 1, name: "Now", type: "user", is_terminal: 0 });
  // A webhook pipeline whose waiver goes with its last webhook job.
  insert("pipelines", { id: HOOKS, name: "Hooks", entry_step_id: STEP(4), created_at: 1, updated_at: 1, webhook_unattended: 1 });
  insert("pipeline_steps", { id: STEP(4), pipeline_id: HOOKS, position: 0, name: "In", type: "user", is_terminal: 0 });
  // An agent signed in with a personal login, and a module reading an organisation's secret.
  insert("agents", { id: AGENT, name: "Builder", role: "implementer", provider: "claude", model: null, instructions: "x", config: "{}", enabled: 1, project_id: null, updated_at: 1 });
  insert("pipelines", { id: AGENT_PIPE, name: "Agents", entry_step_id: STEP(5), created_at: 1, updated_at: 1 });
  insert("pipeline_steps", { id: STEP(5), pipeline_id: AGENT_PIPE, position: 0, name: "Build", type: "agent", agent_id: AGENT, is_terminal: 0 });
  insert("pipelines", { id: SECRET_PIPE, name: "Secrets", entry_step_id: STEP(6), created_at: 1, updated_at: 1 });
  insert("pipeline_steps", { id: STEP(6), pipeline_id: SECRET_PIPE, position: 0, name: "Gate", type: "module", entry_action: MODULE(9), is_terminal: 0 });
  insert("app_settings", { key: "policy.published", value: JSON.stringify({ secretNames: ["ORG_TOKEN"] }), updated_at: 1 });
  // Modules a watch trigger may name.
  const module = (n: number, name: string, row: Row = {}, manifestRow: Record<string, unknown> = {}): void =>
    insert("modules", {
      id: MODULE(n),
      slug: `module-${n}`,
      name,
      description: "",
      code: "export default async function () { return { ok: true, result: \"done\" }; }",
      manifest: manifest(manifestRow),
      original_script: null,
      source: "authored",
      approved_at: 1,
      created_at: 1,
      updated_at: 1,
      ...row,
    });
  module(1, "Watcher");
  module(2, "Archived", { archived_at: 4 });
  module(3, "Unapproved", { approved_at: null });
  module(4, "Plain", {}, { watch: false });
  module(9, "Gate", {}, { watch: false, needs: { bin: [], env: ["ORG_TOKEN"], network: false, item: true, comment: false, attach: false, create: false } });
  const job = (n: number, trigger: unknown, row: Row = {}): void =>
    insert("jobs", {
      id: JOB(n),
      project_id: PROJECT,
      name: `Job ${n}`,
      trigger: JSON.stringify(trigger),
      pipeline_id: PIPE,
      template: JSON.stringify(template),
      owner_id: LOCAL_PERSON,
      created_at: 1_000 + n,
      updated_at: 1_000 + n,
      ...row,
    });
  job(1, manual);
  job(2, watching(MODULE(1), { inputs: { query: "bugs" } }), { paused_at: 7, paused_reason: "by hand" });
  job(3, { kind: "webhook", path: "deploys", secret: SECRET }, { pipeline_id: HOOKS });
  job(4, manual, { pipeline_id: AGENT_PIPE });
  job(5, manual, { pipeline_id: AGENT_PIPE, runs_on: "server" });
  job(6, manual, { pipeline_id: SECRET_PIPE, runs_on: "server" });
  insert("job_watch_states", { job_id: JOB(2), last_checked_at: 5, last_answer: "failed", next_check_at: 99, consecutive_failures: 3, last_error: "boom", waiting_for_item_id: null });
}

interface Case {
  what: string;
  replica?: boolean;
  projectReplica?: boolean;
  /** The pipelines section the record publishes, on a replica. */
  published?: boolean;
  authKinds?: Record<string, string>;
  calls: [string, Record<string, unknown>][];
}

const CASES: Case[] = [
  {
    what: "where a job runs: a create placed where it can and cannot run",
    authKinds: { claude: "subscription", codex: "unknown" },
    calls: [
      ["jobs:create", { name: "Here", trigger: manual, pipelineId: AGENT_PIPE, template, runsOn: "device" }],
      ["jobs:create", { name: "There", trigger: manual, pipelineId: AGENT_PIPE, template, runsOn: "server" }],
      ["jobs:create", { name: "Secret", trigger: manual, pipelineId: SECRET_PIPE, template, runsOn: "device" }],
      ["jobs:create", { name: " ", trigger: manual, pipelineId: PIPE, template, runsOn: "server" }],
      ["jobs:create", { name: "Watch", trigger: watching(MODULE(1), { inputs: { query: "x" } }), pipelineId: PIPE, template, runsOn: "server" }],
    ],
  },
  {
    what: "where a job runs: an update that moves the job, and one that does not",
    authKinds: { claude: "api_key", codex: "subscription" },
    calls: [
      ["jobs:update", { jobId: JOB(4), runsOn: "server" }],
      ["jobs:update", { jobId: JOB(5), runsOn: "server", name: "Same" }],
      ["jobs:update", { jobId: JOB(6), runsOn: "device" }],
      ["jobs:update", { jobId: JOB(6), runsOn: "device", pipelineId: PIPE }],
      ["jobs:update", { jobId: JOB(1), runsOn: "server", trigger: watching(MODULE(1), { inputs: { query: "x" } }) }],
    ],
  },
  {
    what: "where a job runs: a personal login refuses the server",
    authKinds: { claude: "subscription", codex: "unknown" },
    calls: [
      ["jobs:update", { jobId: JOB(4), runsOn: "server" }],
      ["jobs:update", { jobId: id(0xfff), runsOn: "server" }],
    ],
  },
  {
    what: "a watch job's save: its module, its inputs, its place",
    calls: [
      ["jobs:create", { name: "Gone", trigger: watching(id(0xeee)), pipelineId: PIPE, template }],
      ["jobs:create", { name: "Archived", trigger: watching(MODULE(2)), pipelineId: PIPE, template }],
      ["jobs:create", { name: "Unapproved", trigger: watching(MODULE(3)), pipelineId: PIPE, template }],
      ["jobs:create", { name: "Plain", trigger: watching(MODULE(4)), pipelineId: PIPE, template }],
      ["jobs:create", { name: "Undeclared", trigger: watching(MODULE(1), { inputs: { query: "x", depth: 2, wide: true } }), pipelineId: PIPE, template }],
      ["jobs:create", { name: "Wrong", trigger: watching(MODULE(1), { inputs: { query: 4 } }), pipelineId: PIPE, template }],
      ["jobs:create", { name: "Missing", trigger: watching(MODULE(1)), pipelineId: PIPE, template }],
      ["jobs:create", { name: "Moved", trigger: watching(MODULE(1), { inputs: { query: "x" } }), pipelineId: PIPE, template, projectId: MOVED }],
      ["jobs:create", { name: "No pipeline", trigger: watching(MODULE(1), { inputs: { query: "x" } }) }],
      ["jobs:create", { name: "Watching", trigger: watching(MODULE(1), { inputs: { query: "x" }, waitWhileOpen: true }), pipelineId: PIPE, template }],
      ["jobs:update", { jobId: JOB(2), name: "Renamed" }],
      ["jobs:update", { jobId: JOB(2), trigger: watching(MODULE(3)) }],
      ["jobs:update", { jobId: JOB(1), trigger: watching(MODULE(1), { inputs: { query: "y" } }) }],
    ],
  },
  {
    what: "a watch job's save on a project the record holds",
    projectReplica: true,
    calls: [
      ["jobs:create", { name: "Held", trigger: watching(MODULE(1), { inputs: { query: "x" } }), pipelineId: PIPE, template }],
      ["jobs:create", { name: "Kept", trigger: watching(MODULE(1), { inputs: { query: "x" } }), pipelineId: PIPE, template, projectId: null }],
    ],
  },
  {
    what: "resuming a watch job, and one that is not",
    calls: [
      ["jobs:resume", { jobId: JOB(2) }],
      ["jobs:resume", { jobId: JOB(1) }],
      ["jobs:resume", { jobId: id(0xfff) }],
    ],
  },
  {
    what: "a pipeline whose entry step is retired",
    calls: [
      ["jobs:create", { name: "Old", trigger: manual, pipelineId: RETIRED_PIPE, template }],
      ["jobs:create", { name: "Old, with an estimate", trigger: { kind: "webhook", path: "old", secret: SECRET, mapping: { spec: { estimate: "$.estimate" } } }, pipelineId: RETIRED_PIPE, template }],
      ["jobs:update", { jobId: JOB(1), pipelineId: RETIRED_PIPE }],
      ["jobs:update", { jobId: JOB(1), name: "Again" }],
    ],
  },
  {
    what: "a replica whose record publishes the pipelines section",
    replica: true,
    published: true,
    calls: [
      ["jobs:regenerateSecret", { jobId: JOB(3) }],
      ["jobs:update", { jobId: JOB(3), trigger: manual }],
      ["jobs:delete", { jobId: JOB(3), archiveItems: true }],
    ],
  },
  {
    what: "a replica whose record publishes no pipelines",
    replica: true,
    calls: [
      ["jobs:delete", { jobId: JOB(3) }],
      ["jobs:update", { jobId: JOB(1), name: "Renamed" }],
    ],
  },
];

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
const HEX64 = /[0-9a-f]{64}/g;

/** Every string in a value. */
function strings(value: unknown, into: Set<string>): void {
  if (typeof value === "string") into.add(value);
  else if (Array.isArray(value)) value.forEach((item) => strings(item, into));
  else if (typeof value === "object" && value !== null) Object.values(value).forEach((item) => strings(item, into));
}

/** A case with what it minted renamed by order of first appearance: ids whole, secrets wherever they are. */
function steadied<T extends { tables: unknown; calls: { payload: unknown }[] }>(recorded: T): T {
  const known = new Set<string>();
  strings(recorded.tables, known);
  for (const call of recorded.calls) strings(call.payload, known);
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
        const name = secrets.get(secret) ?? `5ec2e7${String(secrets.size + 1).padStart(58, "0")}`;
        secrets.set(secret, name);
        return name;
      });
    }
    if (Array.isArray(value)) return value.map(rename);
    if (typeof value === "object" && value !== null) return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, rename(item)]));
    return value;
  };
  return { ...recorded, calls: rename(recorded.calls), after: rename((recorded as { after?: unknown }).after) } as T;
}

const handles: DbHandle[] = [];
afterAll(() => {
  for (const handle of handles) handle.close();
});

it("records what the jobs writes handed back, as the TypeScript answers it", async () => {
  vi.useFakeTimers({ now: NOW, toFake: ["Date"] });
  const recorded = [];
  for (const each of CASES) {
    const handle = openMigratedTestDb();
    handles.push(handle);
    const db = handle.db;
    const insert: Insert = (table, row) => {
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
    db.run(sql`PRAGMA foreign_keys = OFF`);
    for (const table of TABLES) db.run(sql.raw(`DELETE FROM "${table}"`));
    board(insert);
    if (each.published === true) {
      insert("published_sections", {
        section: "pipelines",
        subject_id: "",
        published_at: 1,
        published_by: LOCAL_PERSON,
        published_by_name: "You",
        document: JSON.stringify({ section: "pipelines", pipelines: [] }),
      });
    }
    markReplica(
      db,
      () => each.replica === true,
      () => each.projectReplica === true,
    );
    const secrets: ModuleSecretsOptions = { directory: "/nonexistent/eo-module-secrets", store: { isEncryptionAvailable: () => false, encryptString: () => Buffer.from(""), decryptString: () => "" }, environment: {} };
    const authKinds = each.authKinds ?? {};
    const context = { facts: async () => ({ authKind: (provider: string) => (authKinds[provider] ?? "unknown") as never, backendLabel, secrets }) };
    let kicks = 0;
    const stopKicks = kickWatchIntakeWith(() => {
      kicks += 1;
    });
    const tables = snapshot(db, [...TABLES]);
    const calls = [];
    for (const [channel, raw] of each.calls) {
      kicks = 0;
      const payload = ipcContract[channel as "jobs:create"].request.parse(raw);
      const result =
        channel === "jobs:create"
          ? await createJobCommand(db, context, payload as never)
          : channel === "jobs:update"
            ? await updateJobCommand(db, context, payload as never)
            : channel === "jobs:resume"
              ? resumeJobCommand(db, payload as never)
              : channel === "jobs:delete"
                ? deleteJobCommand(db, payload as never)
                : regenerateWebhookSecretCommand(db, payload as never);
      calls.push({ channel, payload: raw, result: ipcContract[channel as "jobs:create"].response.parse(result), kicks });
    }
    stopKicks();
    recorded.push(
      steadied({
      what: each.what,
      now: NOW,
      replica: each.replica === true,
      projectReplica: each.projectReplica === true,
      authKinds,
      tables,
      calls,
      after: snapshot(db, [...TABLES]),
      }),
    );
  }
  vi.useRealTimers();
  holdTo("ported-jobs-beyond.json", { cases: recorded });
});
