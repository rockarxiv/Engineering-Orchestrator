import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { sql } from "drizzle-orm";
import { afterAll, it, vi } from "vitest";
import type { DbHandle } from "../db/client.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import { jobPlacementCommand } from "../ipc/jobCommands.js";
import { backendLabel } from "../ipc/runtimeCommands.js";
import { listSecretNames, storeReference, storeSecret, storeVariable, type ModuleSecretsOptions } from "../modules/secrets.js";
import type { SecretStore } from "../secrets/store.js";
import { holdTo, snapshot } from "../testing/portedRecorder.js";

/**
 * W8 LC-2 (rust/W8.md): `jobs:placement` as `jobPlacementCommand` (`ipc/jobCommands.ts`) answers
 * it, over `placementForJob` (`jobs/placement.ts`), for `rust/eo-core/src/core/jobs/placement.rs`.
 *
 * Each case is an installation's rows, what this machine knows (how each backend is signed in,
 * which personal module secrets are set, whether a device token is readable) and the jobs asked
 * about. The backends' sign-in is a stand-in answer, as `backendAuthKinds` would give it, and never
 * a CLI; the personal secrets are real files in a folder of the recorder's own, read back with
 * `listSecretNames` as the recording's answer; the session is a stand-in keychain over a token
 * file. The replay, `apps/shell/tests/ported/job_placement.rs`, is handed the same facts and holds
 * the rest: which steps are walked, which agent would run, which servers are the organisation's,
 * which names its secrets, which disk is this machine's, every sentence, and the machine line.
 */
vi.mock("electron", () => {
  throw new Error("The shell's backend loaded Electron.");
});

const NOW = 1_750_000_000_000;
const TABLES = [
  "app_settings",
  "people",
  "devices",
  "projects",
  "workspaces",
  "agents",
  "mcp_servers",
  "agent_mcp_servers",
  "modules",
  "pipelines",
  "pipeline_steps",
  "jobs",
] as const;

const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;
const PROJECT = id(0xa1);
const PIPELINE = id(0xb1);
const JOB = (n: number): string => id(0x200 + n);
const AGENT = (n: number): string => id(0x300 + n);
const SERVER = (n: number): string => id(0x400 + n);
const MODULE = (n: number): string => id(0x500 + n);
const WORKSPACE = (n: number): string => id(0x600 + n);
const PERSON = id(0x700);
const DEVICE = id(0x701);

type Row = Record<string, string | number | null>;

/** A keychain that keeps text as it is, so a test can write what it reads. */
const plain: SecretStore = {
  isEncryptionAvailable: () => true,
  encryptString: (text) => Buffer.from(`plain:${text}`, "utf8"),
  decryptString: (encrypted) => {
    const text = encrypted.toString("utf8");
    if (!text.startsWith("plain:")) throw new Error("not this keychain's");
    return text.slice("plain:".length);
  },
};

interface Case {
  what: string;
  arrange: (insert: (table: string, row: Row) => void) => void;
  authKinds: Record<string, "subscription" | "api_key" | "unknown">;
  secrets?: (options: ModuleSecretsOptions) => void;
  /** No session at all (undefined), or one whose token file is (true) or is not (false) there. */
  token?: boolean;
  jobs: string[];
}

const scratch: string[] = [];
afterAll(() => {
  for (const path of scratch) rmSync(path, { recursive: true, force: true });
});

const project = (insert: (table: string, row: Row) => void): void => {
  insert("projects", { id: PROJECT, name: "Scenarios", key_prefix: "SC", created_at: 1, updated_at: 1 });
  insert("pipelines", { id: PIPELINE, name: "Delivery", project_id: PROJECT, entry_step_id: id(0xc1), created_at: 1, updated_at: 1 });
};
const step = (insert: (table: string, row: Row) => void, n: number, row: Row): void =>
  insert("pipeline_steps", { id: id(0xc0 + n), pipeline_id: PIPELINE, position: n, name: `Step ${n}`, type: "user", is_terminal: 0, ...row });
const agent = (insert: (table: string, row: Row) => void, n: number, row: Row = {}): void =>
  insert("agents", {
    id: AGENT(n),
    name: `Agent ${n}`,
    role: "implementer",
    provider: "claude",
    model: null,
    instructions: "x",
    config: "{}",
    enabled: 1,
    project_id: null,
    updated_at: 1,
    ...row,
  });
const server = (insert: (table: string, row: Row) => void, n: number, row: Row = {}): void =>
  insert("mcp_servers", {
    id: SERVER(n),
    name: `server-${n}`,
    transport: "stdio",
    command: "serve",
    args: "[]",
    url: null,
    headers: "{}",
    env_names: "[]",
    enabled: 1,
    created_at: 1,
    updated_at: 1,
    archived_at: null,
    auth_kind: "none",
    bearer_token_env_name: null,
    description: "",
    connector: null,
    ...row,
  });
const manifest = (env: string[]): string =>
  JSON.stringify({
    name: "Gate",
    description: "Reads names.",
    inputs: {},
    needs: { bin: [], env, network: false, item: true, comment: false, attach: false, create: false },
    results: ["done"],
  });
const module = (insert: (table: string, row: Row) => void, n: number, name: string, env: string[]): void =>
  insert("modules", {
    id: MODULE(n),
    slug: `module-${n}`,
    name,
    description: "",
    code: "export default async function () { return { ok: true, result: \"done\" }; }",
    manifest: manifest(env),
    original_script: null,
    source: "authored",
    approved_at: 1,
    created_at: 1,
    updated_at: 1,
  });
const job = (insert: (table: string, row: Row) => void, n: number, trigger: unknown, row: Row = {}): void =>
  insert("jobs", {
    id: JOB(n),
    project_id: PROJECT,
    name: `Job ${n}`,
    trigger: JSON.stringify(trigger),
    pipeline_id: PIPELINE,
    template: JSON.stringify({ type: "story", title: "Filed", body: "" }),
    owner_id: PERSON,
    created_at: 1_000 + n,
    updated_at: 1_000 + n,
    ...row,
  });
const setting = (insert: (table: string, row: Row) => void, key: string, value: unknown): void =>
  insert("app_settings", { key, value: JSON.stringify(value), updated_at: 1 });
const signedIn = (insert: (table: string, row: Row) => void): void => {
  setting(insert, "managed.serverAddress", "https://eo.example.test");
  setting(insert, "managed.email", "ada@example.test");
  setting(insert, "managed.deviceId", DEVICE);
  setting(insert, "managed.deviceName", "Ada's laptop");
};

const manual = { kind: "manual" };

const CASES: Case[] = [
  {
    what: "a job the screen does not keep",
    arrange: (insert) => {
      project(insert);
      job(insert, 1, manual, { deleted_at: 5 });
      job(insert, 2, { kind: "from-discussion", conversationId: "conv-1" });
    },
    authKinds: { claude: "subscription", codex: "api_key" },
    jobs: [JOB(1), JOB(2), JOB(99)],
  },
  {
    what: "a job with no pipeline, on this machine and on the server",
    arrange: (insert) => {
      project(insert);
      job(insert, 1, manual, { pipeline_id: null });
      job(insert, 2, manual, { pipeline_id: null, runs_on: "server" });
    },
    authKinds: { claude: "unknown", codex: "unknown" },
    jobs: [JOB(1), JOB(2)],
  },
  {
    what: "agents: a personal login, a key, and ones that would not run",
    arrange: (insert) => {
      project(insert);
      agent(insert, 1, { provider: "claude" });
      agent(insert, 2, { provider: "codex" });
      agent(insert, 3, { provider: "claude", enabled: 0 });
      agent(insert, 4, { provider: "claude", archived_at: 9 });
      agent(insert, 5, { provider: "claude", project_id: id(0xa2) });
      agent(insert, 6, { provider: "codex", config: JSON.stringify({ previewAgent: true }) });
      step(insert, 1, { type: "agent", agent_id: AGENT(1) });
      step(insert, 2, { type: "agent", agent_id: AGENT(2) });
      step(insert, 3, { type: "agent", agent_id: AGENT(3) });
      step(insert, 4, { type: "agent", agent_id: AGENT(4) });
      step(insert, 5, { type: "agent", agent_id: AGENT(5) });
      step(insert, 6, { type: "agent", agent_id: AGENT(6) });
      step(insert, 7, { type: "agent", agent_id: AGENT(99) });
      step(insert, 8, { type: "user", agent_id: AGENT(1) });
      job(insert, 1, manual);
    },
    authKinds: { claude: "subscription", codex: "subscription" },
    jobs: [JOB(1)],
  },
  {
    what: "servers: this machine's, the organisation's served, switched off and archived",
    arrange: (insert) => {
      project(insert);
      agent(insert, 1, { provider: "codex" });
      server(insert, 1, { name: "local-tools" });
      server(insert, 2, { name: "org-search" });
      server(insert, 3, { name: "org-off", enabled: 0 });
      server(insert, 4, { name: "org-gone", archived_at: 7 });
      server(insert, 5, { name: "local-off", enabled: 0 });
      for (const n of [1, 2, 3, 4, 5]) insert("agent_mcp_servers", { agent_id: AGENT(1), server_id: SERVER(n), created_at: 1 });
      setting(insert, "policy.published", {
        allowedBackends: null,
        perPersonDailyBudgetCents: null,
        mcpServers: [2, 3, 4].map((n) => ({ id: SERVER(n), name: `org-${n}`, description: "", config: { transport: "stdio", command: "serve", args: [] }, envNames: [] })),
        secretNames: [],
        publishedAt: 1,
        publishedBy: null,
      });
      step(insert, 1, { type: "agent", agent_id: AGENT(1) });
      job(insert, 1, manual);
    },
    authKinds: { claude: "unknown", codex: "api_key" },
    jobs: [JOB(1)],
  },
  {
    what: "a module step's names: the organisation's, this machine's, and neither",
    arrange: (insert) => {
      project(insert);
      module(insert, 1, "Deploy", ["ORG_TOKEN", "MY_TOKEN", "MY_REFERENCE", "MY_VARIABLE", "NOBODY"]);
      setting(insert, "policy.published", { mcpServers: [], secretNames: ["ORG_TOKEN", "OTHER"], publishedAt: 1, publishedBy: null, allowedBackends: null, perPersonDailyBudgetCents: null });
      step(insert, 1, { type: "module", entry_action: MODULE(1) });
      step(insert, 2, { type: "module", entry_action: MODULE(9) });
      job(insert, 1, manual);
    },
    authKinds: { claude: "api_key", codex: "api_key" },
    secrets: (options) => {
      storeSecret(options, "MY_TOKEN", "mine");
      storeSecret(options, "ORG_TOKEN", "shadowed");
      storeReference(options, "MY_REFERENCE", "PATH");
      storeVariable(options, "MY_VARIABLE", "plain");
    },
    jobs: [JOB(1)],
  },
  {
    what: "workspaces: inherited, chosen, none, scratch and a folder",
    arrange: (insert) => {
      project(insert);
      insert("workspaces", {
        id: WORKSPACE(1),
        project_id: PROJECT,
        kind: "git-worktree",
        config: JSON.stringify({ name: "shop", repoPath: "/repos/shop", baseBranch: "main" }),
        position: 0,
        created_at: 1,
        updated_at: 1,
      });
      insert("workspaces", { id: WORKSPACE(2), project_id: null, kind: "folder", config: JSON.stringify({ path: "/srv/reports" }), position: 0, created_at: 1, updated_at: 1 });
      insert("workspaces", { id: WORKSPACE(3), project_id: null, kind: "scratch", config: "{}", position: 0, created_at: 1, updated_at: 1 });
      insert("workspaces", { id: WORKSPACE(4), project_id: null, kind: "none", config: "{}", position: 0, created_at: 1, updated_at: 1 });
      step(insert, 1, {});
      step(insert, 2, { workspace_id: WORKSPACE(2) });
      step(insert, 3, { workspace_id: WORKSPACE(3) });
      step(insert, 4, { workspace_id: "none" });
      step(insert, 5, { workspace_id: WORKSPACE(4) });
      step(insert, 6, { workspace_id: id(0x6ff) });
      job(insert, 1, manual);
    },
    authKinds: { claude: "unknown", codex: "unknown" },
    jobs: [JOB(1)],
  },
  {
    what: "a watch job's intake, its module named and one that is gone",
    arrange: (insert) => {
      project(insert);
      module(insert, 1, "Poller", []);
      job(insert, 1, { kind: "watch", moduleId: MODULE(1), everyMinutes: 15 }, { pipeline_id: null });
      job(insert, 2, { kind: "watch", moduleId: MODULE(8), everyMinutes: 15 }, { pipeline_id: null });
    },
    authKinds: { claude: "unknown", codex: "unknown" },
    jobs: [JOB(1), JOB(2)],
  },
  {
    what: "signed in: the device as the record last saw it, and as now",
    arrange: (insert) => {
      project(insert);
      signedIn(insert);
      insert("people", { id: PERSON, name: "Ada", email: "ada@example.test", created_at: 1, is_admin: 0 });
      insert("devices", { id: DEVICE, person_id: PERSON, name: "laptop", token_hash: "h", created_at: 1, last_seen_at: 1_700_000_000_000, revoked_at: null, secrets_key_hash: null });
      job(insert, 1, manual, { pipeline_id: null });
      job(insert, 2, manual, { pipeline_id: null, runs_on: "server" });
    },
    authKinds: { claude: "unknown", codex: "unknown" },
    token: true,
    jobs: [JOB(1), JOB(2)],
  },
  {
    what: "signed in with no row for this device",
    arrange: (insert) => {
      project(insert);
      signedIn(insert);
      job(insert, 1, manual, { pipeline_id: null });
    },
    authKinds: { claude: "unknown", codex: "unknown" },
    token: true,
    jobs: [JOB(1)],
  },
  {
    what: "settings that say signed in, and no token to read",
    arrange: (insert) => {
      project(insert);
      signedIn(insert);
      job(insert, 1, manual, { pipeline_id: null });
    },
    authKinds: { claude: "unknown", codex: "unknown" },
    token: false,
    jobs: [JOB(1)],
  },
  {
    what: "a revoked device",
    arrange: (insert) => {
      project(insert);
      signedIn(insert);
      setting(insert, "managed.revoked", true);
      job(insert, 1, manual, { pipeline_id: null });
    },
    authKinds: { claude: "unknown", codex: "unknown" },
    token: true,
    jobs: [JOB(1)],
  },
];

it("records where a job may run as the TypeScript backend answers it", async () => {
  vi.spyOn(Date, "now").mockReturnValue(NOW);
  const recorded = [];
  for (const each of CASES) {
    const handle: DbHandle = openMigratedTestDb();
    const db = handle.db;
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
    db.run(sql`PRAGMA foreign_keys = OFF`);
    // What a migration seeds carries the time it ran: each case starts from the rows it chose.
    for (const table of TABLES) db.run(sql.raw(`DELETE FROM "${table}"`));
    each.arrange(insert);
    const folder = mkdtempSync(join(tmpdir(), "eo-lc2-placement-"));
    scratch.push(folder);
    const secrets: ModuleSecretsOptions = { directory: join(folder, "module-secrets"), store: plain, environment: { PATH: "/usr/bin" } };
    each.secrets?.(secrets);
    const managed = join(folder, "managed");
    if (each.token === true) {
      mkdirSync(managed, { recursive: true });
      writeFileSync(join(managed, "device-token.bin"), plain.encryptString("token"));
    }
    let asked = 0;
    const context = {
      facts: async () => {
        asked += 1;
        return { authKind: (provider: string) => each.authKinds[provider] ?? "unknown", backendLabel, secrets };
      },
      ...(each.token === undefined ? {} : { session: { db, directory: managed, store: plain } }),
    };
    const tables = snapshot(db, TABLES);
    const calls = [];
    for (const jobId of each.jobs) {
      asked = 0;
      const result = await jobPlacementCommand(db, context, { jobId });
      calls.push({ jobId, asked, result });
    }
    recorded.push({
      what: each.what,
      now: NOW,
      tables,
      authKinds: each.authKinds,
      personalSecrets: listSecretNames(secrets),
      token: each.token ?? null,
      calls,
    });
    handle.close();
  }
  holdTo("ported-job-placement.json", { cases: recorded });
});
