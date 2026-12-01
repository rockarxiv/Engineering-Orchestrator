import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { beforeAll, describe, expect, it, vi } from "vitest";
import { linuxBasicKey } from "../secrets/osCrypt.js";
import { asFileText, buildCoreHost, resetScenarioIds, runScenario, scenarioPath, scenarioUuidv7, startCoreHost, timelinePath, type Configuration, type CoreHost } from "../testing/scenarioRunner.js";
import { sourceTreeResources } from "../testing/platform.js";
import { removeScratch } from "../testing/scratch.js";
import type { Scenario } from "../testing/scenarios/format.js";

/**
 * The scenario harness (rust/CORE.md §3): every scenario under `testing/scenarios/` runs against
 * the real backend and is held to its recorded timeline in apps/shell/tests/scenarios/, as the
 * ported channels are held to their fixtures. The oracles (scenarios/oracles.ts) run on every
 * observation and fail the scenario on their own.
 *
 * In the `ts` configuration, which records; and in each `mixed` one, with the Rust core host
 * (`eo-core-host`) as the shell, held to the same recording:
 *
 *   mixed:       the core owns nothing, so every invoke goes through the Rust router and back;
 *   mixed:test   the core owns W0's test subsystem, which the backend never calls;
 *   mixed:jobs   the core owns W1's job scheduler, watch intake and module launcher;
 *   mixed:jobs,notifier,view          and W2's inbox notifier and view/canvas/updater;
 *   mixed:jobs,notifier,outbound,view and W2's sweeps, outbox drain and Jira pull too;
 *   mixed:jobs,notifier,outbound,runtimes,view
 *                                     and W3's runtime manager: the auth cache, sign-ins, API keys
 *                                     and installs;
 *   mixed:jobs,mcp,notifier,outbound,runtimes,view
 *                                     and W4's MCP hosts: the outside clients' listener and EO's
 *                                     administrative one, with its per-turn leases.
 *   mixed:jobs,mcp,notifier,outbound,provider-claude,runtimes,view
 *                                     and W6's Claude adapter, in the Rust provider host
 *                                     (rust/eo-provider-host), a child of the backend.
 *   mixed:jobs,mcp,notifier,outbound,provider-claude,provider-codex,runtimes,view
 *                                     and Codex's app-server client in the provider host too.
 *
 * Each wave adds its own and keeps the earlier ones (CORE.md §3.1). The core
 * host is built from apps/shell (`buildCoreHost`), or taken from `EO_CORE_HOST`.
 *
 *   EO_UPDATE_SCENARIOS=1   rewrites each scenario's compiled JSON and its timeline
 *   EO_SCENARIO_DUMP=<dir>  writes every observed timeline there, failing or not
 *
 * apps/shell's `cargo test --test scenarios` reads the same files.
 */
vi.mock("electron", () => {
  throw new Error("The shell's backend loaded Electron.");
});

// Every id the backend makes comes from one counter on the virtual clock (rust/CORE.md §3.2).
vi.mock("@eo/core", async (importOriginal) => ({ ...(await importOriginal<typeof import("@eo/core")>()), uuidv7: () => scenarioUuidv7() }));

const directory = join(dirname(fileURLToPath(import.meta.url)), "scenarios");
const files = readdirSync(directory)
  .filter((file) => file.endsWith(".scenario.ts"))
  .sort();
const scenarios: Scenario[] = [];
for (const file of files) {
  const loaded: unknown = await import(join(directory, file));
  if (typeof loaded !== "object" || loaded === null || !("scenario" in loaded)) throw new Error(`${file} exports no scenario`);
  scenarios.push(loaded.scenario as Scenario);
}
scenarios.sort((a, b) => a.name.localeCompare(b.name));
const updating = process.env.EO_UPDATE_SCENARIOS === "1";

const linux = process.platform === "linux";

describe.skipIf(!linux)("scenarios, against the TypeScript backend (Linux: the recordings are Linux's, and quiescence reads /proc)", () => {
  it("names every scenario after its file, once", () => {
    const kebab = (file: string): string => file.replace(/\.scenario\.ts$/, "").replace(/[A-Z]/g, (letter) => `-${letter.toLowerCase()}`);
    expect(scenarios.map((scenario) => scenario.name)).toEqual(files.map(kebab).sort());
  });

  it.each(scenarios.map((scenario) => [scenario.name, scenario] as const))("%s", { timeout: 180_000 }, async (name, scenario) => {
    const compiled = scenarioPath(name);
    if (updating) writeFileSync(compiled, asFileText(scenario));
    expect(existsSync(compiled), `${compiled} is missing: run with EO_UPDATE_SCENARIOS=1 (or node scripts/scenarios.mjs)`).toBe(true);
    expect(JSON.parse(readFileSync(compiled, "utf8")), `${name}.json is not what ${name}.scenario.ts compiles to`).toEqual(JSON.parse(asFileText(scenario)));

    const { timeline, failures } = await runScenario(scenario);
    // EO_SCENARIO_DUMP=<directory> keeps every timeline as it was observed, to read when one fails.
    if (process.env.EO_SCENARIO_DUMP) writeFileSync(join(process.env.EO_SCENARIO_DUMP, `${name}.observed.json`), asFileText({ timeline, failures }));
    expect(failures, `${name} broke an invariant`).toEqual([]);

    const recorded = timelinePath(name);
    if (updating) writeFileSync(recorded, asFileText(timeline));
    expect(existsSync(recorded), `${recorded} is missing: run with EO_UPDATE_SCENARIOS=1`).toBe(true);
    expect(timeline, `${name} is not what the TypeScript did when it was recorded: rerun with EO_UPDATE_SCENARIOS=1, then apps/shell's cargo test --test scenarios`).toEqual(JSON.parse(readFileSync(recorded, "utf8")));
  });
});

// Where there is no Rust toolchain and nobody asked for the scenarios, the mixed configurations
// are skipped rather than failed: CI's scenario job (EO_SCENARIOS=1) always runs them.
const coreHostBuildable = process.env.EO_CORE_HOST !== undefined || spawnSync("cargo", ["--version"], { stdio: "ignore" }).status === 0;
const MIXED: Configuration[] = [
  "mixed:",
  "mixed:test",
  "mixed:jobs",
  "mixed:jobs,notifier,view",
  "mixed:jobs,notifier,outbound,view",
  "mixed:jobs,notifier,outbound,runtimes,view",
  "mixed:jobs,mcp,notifier,outbound,runtimes,view",
  "mixed:jobs,mcp,notifier,outbound,provider-claude,runtimes,view",
  "mixed:jobs,mcp,notifier,outbound,provider-claude,provider-codex,runtimes,view",
];

describe.skipIf(!linux || (!coreHostBuildable && process.env.EO_SCENARIOS !== "1"))("scenarios, with the Rust core host as the shell (rust/CORE.md §3.1, mixed)", () => {
  let coreHost = "";
  beforeAll(() => {
    coreHost = buildCoreHost();
  }, 1_800_000);

  describe.each(MIXED)("%s", (configuration) => {
    // Never recorded here: a mixed run is held to what the TypeScript alone did.
    it.each(scenarios.map((scenario) => [scenario.name, scenario] as const))("%s", { timeout: 180_000 }, async (name, scenario) => {
      const { timeline, failures } = await runScenario(scenario, { configuration, coreHost });
      if (process.env.EO_SCENARIO_DUMP) writeFileSync(join(process.env.EO_SCENARIO_DUMP, `${name}.${configuration.replace(/[:,]/g, "_")}.observed.json`), asFileText({ timeline, failures }));
      expect(failures, `${name} broke an invariant in ${configuration}`).toEqual([]);
      expect(timeline, `${name} in ${configuration} is not what the TypeScript did when it was recorded`).toEqual(JSON.parse(readFileSync(timelinePath(name), "utf8")));
    });
  });

  it("keeps the core's clock and ids in lockstep with the harness's (core.test, W0's test subsystem)", { timeout: 60_000 }, async () => {
    const start = 1_767_225_600_000;
    resetScenarioIds();
    vi.useFakeTimers({ toFake: ["Date"], now: start });
    const scratch = mkdtempSync(join(tmpdir(), "eo-core-host-"));
    let host: CoreHost | null = null;
    try {
      host = startCoreHost({ binary: coreHost, owns: ["test"], start, prompts: sourceTreeResources().prompts, ids: scenarioUuidv7, node: process.execPath, moduleHost: sourceTreeResources().moduleHost });
      const running = host;
      // A backend, as far as the host can tell: what it writes for the backend, by line.
      const said: Record<string, unknown>[] = [];
      running.onBackendLine((text) => said.push(JSON.parse(text) as Record<string, unknown>));
      const next = async (): Promise<Record<string, unknown>> => {
        // Real time (only Date is faked here): the host is a process, and may still be starting.
        for (let wait = 0; said.length === 0 && wait < 2000; wait++) await new Promise((done) => setTimeout(done, 5));
        const line = said.shift();
        if (line === undefined) throw new Error("the core host said nothing");
        return line;
      };
      const call = async (id: number, method: string, args: Record<string, unknown> = {}): Promise<unknown> => {
        running.fromBackend(JSON.stringify({ t: "call", id, method, args }));
        const reply = await next();
        expect(reply).toMatchObject({ t: "reply", id });
        return reply.value;
      };
      // The counter in the middle of a scenario id (`scenarioUuidv7`), and its time.
      const counter = (id: unknown): number => Number.parseInt(String(id).slice(15, 18) + String(id).slice(20, 23) + String(id).slice(24, 28), 16);
      const time = (id: unknown): number => Number.parseInt(String(id).slice(0, 8) + String(id).slice(9, 13), 16);

      running.send("hello", { hello: { t: "hello", userDataPath: join(scratch, "EO"), version: "9.9.9", isPackaged: false, resourcesPath: null, platform: "linux", keychain: { scheme: "linux", v10: linuxBasicKey().toString("base64"), v11: null, backend: "basic_text", available: false }, window: { fullScreen: false, canvas: false, online: true } } });
      expect(await next()).toMatchObject({ t: "hello", version: "9.9.9", rustOwns: ["test"] });

      expect(await call(1, "core.test.now")).toBe(start);
      // An id the core mints is the next of the backend's own: one counter, either side.
      const before = scenarioUuidv7();
      const minted = await call(2, "core.test.id");
      const after = scenarioUuidv7();
      expect([counter(minted) - counter(before), counter(after) - counter(minted)]).toEqual([1, 1]);

      // A timer in the core is due on the harness's time, and fires when the harness moves it there.
      running.fromBackend(JSON.stringify({ t: "call", id: 3, method: "core.test.sleep", args: { ms: 60_000 } }));
      expect(await running.quiet()).toMatchObject({ busy: 0, calls: 1, nextDue: start + 60_000 });
      vi.setSystemTime(start + 60_000);
      running.send("time", { now: Date.now() });
      await running.quiet();
      const woke = (await next()) as { id: number; value: { now: number; id: string } };
      expect(woke.id).toBe(3);
      expect(woke.value.now).toBe(start + 60_000);
      expect(time(woke.value.id)).toBe(start + 60_000);
      expect(counter(woke.value.id)).toBe(counter(after) + 1);
      expect(await running.quiet()).toMatchObject({ busy: 0, calls: 0, nextDue: null });

      // A sleep of the machine moves the core's wall time too.
      vi.setSystemTime(Date.now() + 3_600_000);
      running.send("sleep", { ms: 3_600_000 });
      expect(await call(4, "core.test.now")).toBe(Date.now());
      expect(running.problems).toEqual([]);
    } finally {
      await host?.close();
      vi.useRealTimers();
      removeScratch(scratch);
    }
  });
});
