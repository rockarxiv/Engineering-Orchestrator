import { chmodSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { sql } from "drizzle-orm";
import { afterAll, beforeAll, describe, it, vi } from "vitest";
import type { Db } from "../db/client.js";
import { invalidateRuntimeAuth } from "../runtimes/auth.js";
import { clearTables, holdTo, snapshot, startPortedBackend, write, type PortedBackend, type RecordedWrite } from "../testing/portedRecorder.js";

/**
 * The `runtime:*` channels as the TypeScript backend answers them, for the Rust core's runtime
 * manager (rust/eo-core/src/core/runtimes, rust/CORE.md W3): each case's rows and files — EO's
 * managed copies under `runtimes/`, an agent's own executable, the person's Codex
 * `config.toml` — then each call with the clock frozen, its answer, its pushes and effects, and
 * the rows after. apps/shell's `tests/ported/runtimes.rs` replays them through the core.
 *
 * The executables are shell scripts this file writes, printing what `claude auth status --json`
 * and `codex login status` print; no real CLI runs. A path under the data directory is recorded
 * as `<data>`, and a payload's `<data>` is that directory when it is sent, so the replay, with a
 * data directory of its own, compares like with like. What fetches from the registry, and every
 * sign-in that spawns a login, is held by the scenarios instead (`runtime-*.scenario.ts`).
 */
vi.mock("electron", () => {
  throw new Error("The shell's backend loaded Electron.");
});

const TABLES = ["agents", "runs", "app_settings"];
const NOW = 1_800_000_000_000;
const PLATFORM_VERSION = "0.171.0-linux-x64";

interface File {
  path: string;
  text: string;
  mode: number;
}

interface Case {
  what: string;
  now: number;
  tables: Record<string, unknown[]>;
  files: File[];
  calls: RecordedWrite[];
  after: Record<string, unknown[]>;
}

let backend: PortedBackend;
let data = "";
const cases: Case[] = [];

beforeAll(async () => {
  vi.spyOn(console, "log").mockImplementation(() => {});
  vi.spyOn(console, "warn").mockImplementation(() => {});
  vi.spyOn(console, "error").mockImplementation(() => {});
  backend = await startPortedBackend();
  await backend.invoke("engine:pause", { cancelRunning: true });
  data = backend.hello.userDataPath;
});

afterAll(async () => {
  delete process.env.CODEX_HOME;
  await backend.stop();
});

/** `<data>` in a recorded value: the data directory, which the replay has its own of. */
function normal(value: unknown): unknown {
  if (typeof value === "string") return value.split(data).join("<data>");
  if (Array.isArray(value)) return value.map(normal);
  if (value !== null && typeof value === "object") return Object.fromEntries(Object.entries(value).map(([key, entry]) => [key, normal(entry)]));
  return value;
}

/** The other way: `<data>` in a payload is the data directory. */
function real(value: unknown): unknown {
  if (typeof value === "string") return value.split("<data>").join(data);
  if (Array.isArray(value)) return value.map(real);
  if (value !== null && typeof value === "object") return Object.fromEntries(Object.entries(value).map(([key, entry]) => [key, real(entry)]));
  return value;
}

const CLAUDE_SIGNED_IN = `#!/bin/sh\necho '{"loggedIn":true,"authMethod":"claude.ai","apiProvider":"firstParty","email":"someone@example.com","subscriptionType":"max"}'\n`;
const CLAUDE_SIGNED_OUT = `#!/bin/sh\necho '{"loggedIn":false}'\nexit 1\n`;
const CLAUDE_CONSOLE = `#!/bin/sh\necho '{"loggedIn":true,"authMethod":"console","orgName":"  Acme  "}'\n`;
const CLAUDE_NONSENSE = "#!/bin/sh\necho 'what?' >&2\nexit 3\n";
const CODEX_CHATGPT = "#!/bin/sh\necho 'Logged in using ChatGPT (someone@example.com)'\n";
const CODEX_OUT = "#!/bin/sh\necho 'Not logged in' >&2\nexit 1\n";
const CODEX_KEY = "#!/bin/sh\nprintf 'API key configured - sk-abc\\nAuthentication is checked when you send a request.\\n'\n";

/** EO's managed Codex at the pinned version, answering with `body`. */
const managedCodex = (body: string): File => ({ path: `runtimes/codex@${PLATFORM_VERSION}/vendor/x86_64-unknown-linux-musl/codex/codex`, text: body, mode: 0o755 });

function insert(db: Db, rows: { agents?: [string, string, string, number, string][]; runs?: [string, string | null, string | null, string | null, string][]; settings?: [string, unknown][] }): void {
  for (const [id, name, provider, enabled, config] of rows.agents ?? []) {
    db.run(sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, updated_at, revision) VALUES (${id}, ${name}, ${"implementer"}, ${provider}, ${null}, ${"Do it."}, ${config}, ${enabled}, 0, 0)`);
  }
  for (const [id, agentId, provider, source, status] of rows.runs ?? []) {
    db.run(sql`INSERT INTO runs (id, item_id, agent_id, action, provider, runtime_source, status) VALUES (${id}, ${"i"}, ${agentId}, ${"implement"}, ${provider}, ${source}, ${status})`);
  }
  for (const [key, value] of rows.settings ?? []) {
    db.run(sql`INSERT INTO app_settings (key, value, updated_at) VALUES (${key}, ${JSON.stringify(value)}, 0)`);
  }
}

/**
 * The rows these channels own: of the settings, the runtimes' own. The backend writes others of
 * its own accord while it runs (a branch prefix it derives once), which no runtime channel made.
 */
function ours(tables: Record<string, unknown[]>): Record<string, unknown[]> {
  return { ...tables, app_settings: (tables["app_settings"] ?? []).filter((row) => String((row as { key: unknown }).key).startsWith("runtimes.")) };
}

/** One case: its rows and files, then each call, recorded. */
async function record(what: string, setup: Parameters<typeof insert>[1], files: File[], calls: [string, unknown?][]): Promise<void> {
  clearTables(backend.db, TABLES);
  insert(backend.db, setup);
  rmSync(join(data, "runtimes"), { recursive: true, force: true });
  rmSync(join(data, "codex-home"), { recursive: true, force: true });
  rmSync(join(data, "bin"), { recursive: true, force: true });
  for (const file of files) {
    const full = join(data, file.path);
    mkdirSync(dirname(full), { recursive: true });
    writeFileSync(full, file.text);
    chmodSync(full, file.mode);
  }
  // The person's Codex home, as the replay names it.
  process.env.CODEX_HOME = join(data, "codex-home");
  // Nothing remembered from the case before: the replay starts a core of its own each case.
  invalidateRuntimeAuth();
  const tables = snapshot(backend.db, TABLES);
  const recorded: RecordedWrite[] = [];
  for (const [channel, payload] of calls) {
    recorded.push(normal(await write(backend, NOW, channel, payload === undefined ? undefined : real(payload))) as RecordedWrite);
  }
  cases.push({ what, now: NOW, tables, files, calls: recorded, after: ours(snapshot(backend.db, TABLES)) });
}

describe("the runtime:* channels the core answers while it owns runtimes", () => {
  it("answer as the TypeScript does", { timeout: 120_000 }, async () => {
    await record("every payload the contract refuses", {}, [], [
      ["runtime:status"],
      ["runtime:status", null],
      ["runtime:status", {}],
      ["runtime:status", { provider: 1, executablePath: 2 }],
      ["runtime:describe", {}],
      ["runtime:install", { provider: null }],
      ["runtime:setAutomaticUpdates", { provider: "gemini" }],
      ["runtime:setEnabled", { provider: "codex", enabled: "yes" }],
      ["runtime:remove", { provider: "x" }],
      ["runtime:startSignIn", { provider: "codex", mode: "phone", executablePath: false }],
      ["runtime:submitSignInCode", { sessionId: "", code: 5 }],
      ["runtime:cancelSignIn", {}],
      ["runtime:signInWithApiKey", { provider: "claude", apiKey: "" }],
      ["runtime:removeApiKey", []],
    ]);

    await record("nothing installed, nothing set", {}, [], [
      ["runtime:status", { provider: "claude" }],
      ["runtime:status", { provider: "codex" }],
      ["runtime:status", { provider: "claude-sdk" }],
      ["runtime:status", { provider: "fake" }],
      ["runtime:describe", { provider: "fake" }],
      ["runtime:install", { provider: "fake" }],
      ["runtime:startSignIn", { provider: "claude" }],
      ["runtime:startSignIn", { provider: "codex", mode: "console" }],
      ["runtime:startSignIn", { provider: "claude", mode: "device" }],
      ["runtime:submitSignInCode", { sessionId: "nobody" }],
      ["runtime:cancelSignIn", { sessionId: "nobody" }],
      ["runtime:signInWithApiKey", { provider: "codex", apiKey: "sk-1" }],
      ["runtime:signInWithApiKey", { provider: "claude", apiKey: "  sk-2  " }],
      ["runtime:removeApiKey", { provider: "codex" }],
      ["runtime:removeApiKey", { provider: "claude" }],
      ["runtime:setAutomaticUpdates", { provider: "codex", enabled: false }],
    ]);

    await record(
      "an agent's own executables, each saying something else",
      {},
      [
        { path: "bin/claude-in", text: CLAUDE_SIGNED_IN, mode: 0o755 },
        { path: "bin/claude-out", text: CLAUDE_SIGNED_OUT, mode: 0o755 },
        { path: "bin/claude-console", text: CLAUDE_CONSOLE, mode: 0o755 },
        { path: "bin/claude-odd", text: CLAUDE_NONSENSE, mode: 0o755 },
        { path: "bin/codex-chatgpt", text: CODEX_CHATGPT, mode: 0o755 },
        { path: "bin/codex-out", text: CODEX_OUT, mode: 0o755 },
        { path: "bin/codex-key", text: CODEX_KEY, mode: 0o755 },
      ],
      [
        ["runtime:status", { provider: "claude", executablePath: "<data>/bin/claude-in" }],
        ["runtime:status", { provider: "claude", executablePath: "<data>/bin/claude-out" }],
        ["runtime:status", { provider: "claude", executablePath: "<data>/bin/claude-console" }],
        ["runtime:status", { provider: "claude", executablePath: "<data>/bin/claude-odd" }],
        ["runtime:status", { provider: "claude", executablePath: "<data>/bin/missing" }],
        ["runtime:status", { provider: "codex", executablePath: "<data>/bin/codex-chatgpt" }],
        ["runtime:status", { provider: "codex", executablePath: "<data>/bin/codex-out" }],
        ["runtime:status", { provider: "codex", executablePath: "<data>/bin/codex-key" }],
        ["runtime:status", { provider: "codex", executablePath: null }],
        ["runtime:status", { provider: "codex", executablePath: "" }],
      ],
    );

    await record(
      "Codex installed by EO, kept in the keyring, with agents and work on it",
      {
        agents: [
          ["a1", "Reviewer", "codex", 1, "{}"],
          ["a2", "Second", "codex", 0, "{}"],
          ["a3", "Own copy", "codex", 1, '{"executablePath":"/opt/codex"}'],
          ["a4", "Claude one", "claude", 1, "{}"],
        ],
        runs: [
          ["r1", "a1", "codex", null, "running"],
          ["r2", "a3", "codex", null, "queued"],
          ["r3", "gone", "codex", "managed", "queued"],
          ["r4", "a1", "codex", "configured", "running"],
          ["r5", "a1", "codex", null, "done"],
        ],
      },
      [managedCodex(CODEX_CHATGPT), { path: "codex-home/config.toml", text: 'model = "x"\ncli_auth_credentials_store = "keyring"\n[tables]\n', mode: 0o644 }],
      [
        ["runtime:status", { provider: "codex" }],
        ["runtime:setEnabled", { provider: "codex", enabled: false }],
        ["runtime:remove", { provider: "codex" }],
        ["runtime:setEnabled", { provider: "codex", enabled: true }],
      ],
    );

    await record(
      "Codex installed by EO, nobody on it: disabled, enabled, removed",
      { agents: [["a4", "Claude one", "claude", 1, "{}"]], runs: [["r3", null, "codex", "managed", "done"]], settings: [["runtimes.autoUpdate.codex", false]] },
      [managedCodex(CODEX_OUT), { path: "runtimes/codex@0.160.0-linux-x64/old", text: "superseded", mode: 0o644 }, { path: "runtimes/codex@9.9.9.partial/x", text: "litter", mode: 0o644 }],
      [
        ["runtime:status", { provider: "codex" }],
        ["runtime:setEnabled", { provider: "codex", enabled: false }],
        ["runtime:status", { provider: "codex" }],
        ["runtime:setEnabled", { provider: "codex", enabled: true }],
        ["runtime:setAutomaticUpdates", { provider: "codex", enabled: false }],
        ["runtime:remove", { provider: "codex" }],
        ["runtime:status", { provider: "codex" }],
      ],
    );

    await record(
      "Claude's CLI without its SDK, an update consented to and an error left",
      { agents: [["a1", "Implementer", "claude", 1, "{}"]], settings: [["runtimes.enabled.claude", false]] },
      [{ path: "runtimes/claude@0.3.329/claude", text: CLAUDE_SIGNED_IN, mode: 0o755 }, { path: "runtimes/claude-sdk@0.3.329.partial/x", text: "litter", mode: 0o644 }],
      [
        ["runtime:status", { provider: "claude" }],
        ["runtime:status", { provider: "claude", executablePath: "<data>/runtimes/claude@0.3.329/claude" }],
        ["runtime:setEnabled", { provider: "claude", enabled: true }],
        ["runtime:status", { provider: "claude" }],
        ["runtime:remove", { provider: "claude" }],
      ],
    );

    await record(
      "a managed copy that is not executable, and a Codex home on auto",
      { settings: [["runtimes.autoUpdate.codex", true]] },
      [{ ...managedCodex(CODEX_CHATGPT), mode: 0o644 }, { path: "codex-home/config.toml", text: "  cli_auth_credentials_store = 'AUTO'\n", mode: 0o644 }],
      [["runtime:status", { provider: "codex" }]],
    );

    holdTo("ported-runtimes.json", { tables: TABLES, cases });
  });
});
