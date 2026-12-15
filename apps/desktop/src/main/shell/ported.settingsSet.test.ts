import { sql } from "drizzle-orm";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterAll, beforeAll, describe, it, vi } from "vitest";
import { holdTo, startPortedBackend, write, type PortedBackend } from "../testing/portedRecorder.js";
import { removeScratch } from "../testing/scratch.js";

/**
 * W8 C3 (rust/W8.md): `settings:set` as `writeSettings` (`ipc/domainCommands.ts`) answers it,
 * for `rust/eo-core/src/core/channels/settings.rs`, whose pack fields (the Jira pull's interval
 * and the branch prefix) are checked and written by the Rust developer pack through
 * `Pack::settings_write`, and whose answer is `readSettings`'.
 *
 * Each case is the settings stored, the email git's global configuration holds (a scratch file,
 * `GIT_CONFIG_GLOBAL`, so the machine's own is never read: a write that leaves no prefix stored
 * derives one when it reads back), and the writes asked in turn with the clock stopped; each
 * records the answers, the pushes, and the settings after. The replay is
 * `apps/shell/tests/ported/settings_set.rs`.
 */
vi.mock("electron", () => {
  throw new Error("The shell's backend loaded Electron.");
});

const NOW = 1_750_000_000_000;

interface SetCase {
  what: string;
  gitEmail: string | null;
  settings: Record<string, unknown>;
  /** Each a payload; `undefined` is no payload at all. */
  writes: unknown[];
}

const CASES: SetCase[] = [
  { what: "nothing sent writes nothing, and the prefix is derived on the read", gitEmail: "dana@example.com", settings: {}, writes: [{}] },
  { what: "Do Not Disturb alone leaves the archive delay", gitEmail: null, settings: { "project.archiveAfterDays": { days: 3 } }, writes: [{ doNotDisturb: true }, { doNotDisturb: false }] },
  {
    what: "every field at once",
    gitEmail: null,
    settings: {},
    writes: [{ doNotDisturb: true, archiveAfterDays: 30, jiraPullMinutes: 15, branchPrefix: "team/dana", pipelineVersionsToKeep: 3, moduleVersionsToKeep: 9 }],
  },
  { what: "the delays turned off", gitEmail: null, settings: { "workspace.branchPrefix": { prefix: "eo" } }, writes: [{ archiveAfterDays: null, jiraPullMinutes: null }, { archiveAfterDays: 0 }] },
  { what: "the pack's fields alone", gitEmail: null, settings: {}, writes: [{ jiraPullMinutes: 1 }, { branchPrefix: "acme" }] },
  { what: "whole numbers sent with a fraction of nothing", gitEmail: null, settings: { "workspace.branchPrefix": { prefix: "eo" } }, writes: [{ pipelineVersionsToKeep: 2.0, moduleVersionsToKeep: 1 }] },
  { what: "unknown keys are dropped", gitEmail: null, settings: { "workspace.branchPrefix": { prefix: "eo" } }, writes: [{ doNotDisturb: true, theme: "dark" }] },
  {
    what: "refusals, each in the schema's order, and nothing written",
    gitEmail: null,
    settings: { "notifications.doNotDisturb": true, "workspace.branchPrefix": { prefix: "eo" } },
    writes: [
      undefined,
      null,
      [],
      "x",
      { doNotDisturb: null },
      { doNotDisturb: "true" },
      { archiveAfterDays: -1 },
      { archiveAfterDays: 1.5 },
      { archiveAfterDays: "3" },
      { jiraPullMinutes: 0 },
      { jiraPullMinutes: -2.5 },
      { branchPrefix: "" },
      { branchPrefix: null },
      { branchPrefix: 7 },
      { pipelineVersionsToKeep: 0 },
      { moduleVersionsToKeep: null },
      { pipelineVersionsToKeep: 1e300 },
      { doNotDisturb: false, moduleVersionsToKeep: 0, branchPrefix: "", jiraPullMinutes: 0, archiveAfterDays: -1, pipelineVersionsToKeep: 0.5 },
    ],
  },
];

let backend: PortedBackend;
let scratch: string;
const saved = { global: process.env.GIT_CONFIG_GLOBAL, system: process.env.GIT_CONFIG_NOSYSTEM };

beforeAll(async () => {
  vi.spyOn(console, "log").mockImplementation(() => {});
  vi.spyOn(console, "warn").mockImplementation(() => {});
  vi.spyOn(console, "error").mockImplementation(() => {});
  scratch = mkdtempSync(join(tmpdir(), "eo-ported-settings-set-"));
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

describe("settings:set, with the pack's fields", () => {
  it("writes and answers as the TypeScript backend does", async () => {
    const db = backend.db;
    const rows = (): unknown[] => db.all(sql`SELECT key, value, updated_at FROM app_settings ORDER BY key`);
    const cases = [];
    for (const [index, recorded] of CASES.entries()) {
      db.run(sql`DELETE FROM app_settings`);
      for (const [key, value] of Object.entries(recorded.settings)) {
        db.run(sql`INSERT INTO app_settings (key, value, updated_at) VALUES (${key}, ${JSON.stringify(value)}, 0)`);
      }
      const config = join(scratch, `gitconfig-${index}`);
      writeFileSync(config, recorded.gitEmail === null ? "[core]\n\tautocrlf = false\n" : `[user]\n\temail = ${recorded.gitEmail}\n`);
      process.env.GIT_CONFIG_GLOBAL = config;
      process.env.GIT_CONFIG_NOSYSTEM = "1";
      const before = rows();
      const calls = [];
      for (const payload of recorded.writes) calls.push(await write(backend, NOW, "settings:set", payload));
      cases.push({ what: recorded.what, gitEmail: recorded.gitEmail, now: NOW, settings: before, calls, after: rows() });
    }
    holdTo("ported-settings-set.json", { cases });
  });
});
