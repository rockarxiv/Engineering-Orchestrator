import { sql } from "drizzle-orm";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterAll, beforeAll, describe, it, vi } from "vitest";
import { call, clearTables, holdTo, startPortedBackend, type PortedBackend } from "../testing/portedRecorder.js";
import { removeScratch } from "../testing/scratch.js";

/**
 * W8 C3 (rust/W8.md): `settings:get` as `readSettings` (`ipc/domainCommands.ts`) answers it,
 * for `rust/eo-core/src/core/channels/settings.rs`, whose pack fields (the branch prefix derived
 * from git and saved on the first read, EO-15, and the Jira pull's interval) are asked of the
 * Rust developer pack through `Pack::settings`.
 *
 * Each case is the settings stored and the email git's global configuration holds (a scratch
 * file, `GIT_CONFIG_GLOBAL`, so the machine's own is never read); each records the answer of two
 * reads, and the settings' keys and values after (their `updated_at` is the wall clock's). The
 * replay is `apps/shell/tests/ported/settings_get.rs`.
 */
vi.mock("electron", () => {
  throw new Error("The shell's backend loaded Electron.");
});

interface SettingsCase {
  what: string;
  /** What git's global configuration says `user.email` is, or nothing. */
  gitEmail: string | null;
  settings: Record<string, unknown>;
  payload?: unknown;
}

const CASES: SettingsCase[] = [
  { what: "a new installation: the prefix derived from git's email and kept", gitEmail: "Dana.Smith@example.com", settings: {} },
  { what: "no email in git's configuration: the default prefix", gitEmail: null, settings: {} },
  { what: "an email whose local part sanitises to nothing", gitEmail: "..@example.com", settings: {} },
  { what: "a stored prefix of null is derived again", gitEmail: "lee@example.com", settings: { "workspace.branchPrefix": { prefix: null } } },
  {
    what: "everything stored",
    gitEmail: "dana@example.com",
    settings: {
      "notifications.doNotDisturb": true,
      "project.archiveAfterDays": { days: 3 },
      "jira.pullMinutes": { minutes: 15 },
      "workspace.branchPrefix": { prefix: "team/dana" },
      "pipelines.versionsToKeep": { count: 7 },
      "modules.versionsToKeep": { count: 2 },
    },
  },
  {
    what: "the delays turned off, and versions to keep that are not whole numbers of one or more",
    gitEmail: "dana@example.com",
    settings: {
      "project.archiveAfterDays": { days: null },
      "jira.pullMinutes": { minutes: null },
      "pipelines.versionsToKeep": { count: 0 },
      "modules.versionsToKeep": { count: 2.5 },
    },
  },
  { what: "versions to keep stored as text", gitEmail: null, settings: { "pipelines.versionsToKeep": { count: "3" }, "modules.versionsToKeep": {} } },
  { what: "a payload where none is taken", gitEmail: null, settings: { "workspace.branchPrefix": { prefix: "eo" } }, payload: { a: 1 } },
];

let backend: PortedBackend;
let scratch: string;
const saved = { global: process.env.GIT_CONFIG_GLOBAL, system: process.env.GIT_CONFIG_NOSYSTEM };

beforeAll(async () => {
  vi.spyOn(console, "log").mockImplementation(() => {});
  vi.spyOn(console, "warn").mockImplementation(() => {});
  vi.spyOn(console, "error").mockImplementation(() => {});
  scratch = mkdtempSync(join(tmpdir(), "eo-ported-settings-get-"));
  backend = await startPortedBackend();
});

afterAll(async () => {
  await backend.stop();
  if (saved.global === undefined) delete process.env.GIT_CONFIG_GLOBAL;
  else process.env.GIT_CONFIG_GLOBAL = saved.global;
  if (saved.system === undefined) delete process.env.GIT_CONFIG_NOSYSTEM;
  else process.env.GIT_CONFIG_NOSYSTEM = saved.system;
  removeScratch(scratch);
});

describe("settings:get, with the pack's fields", () => {
  it("answers and keeps as the TypeScript backend does", async () => {
    const db = backend.db;
    const rows = (): unknown[] => db.all(sql`SELECT key, value FROM app_settings ORDER BY key`);
    const cases = [];
    for (const [index, recorded] of CASES.entries()) {
      clearTables(db, ["app_settings"]);
      for (const [key, value] of Object.entries(recorded.settings)) {
        db.run(sql`INSERT INTO app_settings (key, value, updated_at) VALUES (${key}, ${JSON.stringify(value)}, 0)`);
      }
      const config = join(scratch, `gitconfig-${index}`);
      writeFileSync(config, recorded.gitEmail === null ? "[core]\n\tautocrlf = false\n" : `[user]\n\temail = ${recorded.gitEmail}\n`);
      process.env.GIT_CONFIG_GLOBAL = config;
      process.env.GIT_CONFIG_NOSYSTEM = "1";
      const before = rows();
      const first = await call(backend, "settings:get", recorded.payload);
      const second = await call(backend, "settings:get", recorded.payload);
      cases.push({ what: recorded.what, gitEmail: recorded.gitEmail, settings: before, calls: [first, second], after: rows() });
    }
    holdTo("ported-settings-get.json", { cases });
  });
});
