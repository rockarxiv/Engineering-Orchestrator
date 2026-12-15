import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { isDeepStrictEqual } from "node:util";
import { fileURLToPath } from "node:url";
import { beforeAll, describe, expect, it, vi } from "vitest";
import { linuxBasicKey } from "../secrets/osCrypt.js";
import { asFileText, buildCoreHost, resetScenarioIds, runScenario, scenarioPath, scenarioUuidv7, startCoreHost, timelinePath, type Configuration, type CoreHost, type ScenarioRun } from "../testing/scenarioRunner.js";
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
 *                                     and Codex's adapter in the provider host too.
 *
 * Each wave adds its own and keeps the earlier ones (CORE.md §3.1). The core
 * host is built from apps/shell (`buildCoreHost`), or taken from `EO_CORE_HOST`.
 *
 * And W7's two (rust/W7D.md), where the core owns the loop, with W8's between them (rust/W8.md):
 *
 *   mixed:jobs,mcp,notifier,outbound,provider-claude,provider-codex,runtimes,view,core
 *                                     every subsystem and `core`: the backend starts no engine
 *                                     (W8's `m9`);
 *   mixed:jobs,mcp,notifier,outbound,provider-claude,provider-codex,runtimes,view,core,pack-developer
 *                                     and the developer pack's switch, under which the core asks
 *                                     the Rust pack what it answers and the backend's the rest
 *                                     (W8's `m10`, R1 on);
 *   rust                              the core host alone, with no Node backend.
 *
 * Under those the ratchet (scenarios/coreNotYet.json) lists each scenario not yet expected to
 * pass, with why, per configuration. A listed scenario must still fail there, and fails as stale
 * once it passes, so a slice's gate is its entries taken out; an unlisted one is held to the
 * recording as in every other configuration.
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

/**
 * How long a scenario may take with the core host beside it. Once the core owns the loop (a
 * configuration with both providers), each of the supervisor's ticks, every 5 s of virtual time,
 * is a quiescence of its own, a round trip to the core host and back: jira-outbox-retry spans 51
 * minutes of virtual time, about 600 ticks, which is under a minute here and more than three on a
 * CI runner. Against the TypeScript alone, Node's fake timers fire those ticks within one wait.
 */
const WITH_CORE_TIMEOUT = 600_000;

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

/**
 * W7's configurations (rust/W7D.md): `core` with every subsystem it implies (W8's `m9`), and
 * `rust`; and W8's `m10` (rust/W8.md), `m9` with the developer pack's switch. Keyed in
 * coreNotYet.json by `mixed` (`m9` and `m10` alike: both are held to every scenario) and `rust`.
 */
const CORE_MIXED: Configuration = "mixed:jobs,mcp,notifier,outbound,provider-claude,provider-codex,runtimes,view,core";
const PACK_MIXED: Configuration = `${CORE_MIXED},pack-developer`;
const CORE: { configuration: Configuration; key: "mixed" | "rust" }[] = [
  { configuration: CORE_MIXED, key: "mixed" },
  { configuration: PACK_MIXED, key: "mixed" },
  { configuration: "rust", key: "rust" },
];

/** The ratchet: per W7 configuration, each scenario not yet expected to pass there, and why. */
interface CoreNotYet {
  mixed: Record<string, string>;
  rust: Record<string, string>;
}
const coreNotYet = JSON.parse(readFileSync(join(directory, "coreNotYet.json"), "utf8")) as CoreNotYet & Record<string, unknown>;

/** Why a run is not what the TypeScript recorded, or null when it is. */
function departure(name: string, run: ScenarioRun): string | null {
  if (run.failures.length > 0) return run.failures.join("\n");
  const recorded = JSON.parse(readFileSync(timelinePath(name), "utf8")) as unknown;
  // As `toEqual` reads it: by value, whatever the order of keys.
  return isDeepStrictEqual(JSON.parse(JSON.stringify(run.timeline)), recorded) ? null : "the timeline is not the recorded one";
}

describe("the ratchet of scenarios not yet expected to pass under `core` (scenarios/coreNotYet.json)", () => {
  it("names only W7's configurations, and in each only scenarios there are, each with a reason", () => {
    const names = new Set(scenarios.map((scenario) => scenario.name));
    expect(Object.keys(coreNotYet).filter((key) => !key.startsWith("$")).sort()).toEqual(["mixed", "rust"]);
    for (const { key } of CORE) {
      for (const [name, reason] of Object.entries(coreNotYet[key])) {
        expect(names.has(name), `coreNotYet.json's ${key} lists ${name}, which is no scenario`).toBe(true);
        expect(typeof reason === "string" && reason.trim() !== "", `coreNotYet.json's ${key} says no reason for ${name}`).toBe(true);
      }
    }
  });
});

describe.skipIf(!linux || (!coreHostBuildable && process.env.EO_SCENARIOS !== "1"))("scenarios, with the Rust core host as the shell (rust/CORE.md §3.1, mixed)", () => {
  let coreHost = "";
  beforeAll(() => {
    coreHost = buildCoreHost();
  }, 1_800_000);

  describe.each(MIXED)("%s", (configuration) => {
    // Never recorded here: a mixed run is held to what the TypeScript alone did.
    it.each(scenarios.map((scenario) => [scenario.name, scenario] as const))("%s", { timeout: WITH_CORE_TIMEOUT }, async (name, scenario) => {
      const { timeline, failures } = await runScenario(scenario, { configuration, coreHost });
      if (process.env.EO_SCENARIO_DUMP) writeFileSync(join(process.env.EO_SCENARIO_DUMP, `${name}.${configuration.replace(/[:,]/g, "_")}.observed.json`), asFileText({ timeline, failures }));
      expect(failures, `${name} broke an invariant in ${configuration}`).toEqual([]);
      expect(timeline, `${name} in ${configuration} is not what the TypeScript did when it was recorded`).toEqual(JSON.parse(readFileSync(timelinePath(name), "utf8")));
    });
  });

  // `%s` rather than `$configuration`, which vitest cuts short with an ellipsis.
  describe.each(CORE.map(({ configuration, key }) => [configuration, key] as const))("%s", (configuration, key) => {
    // Held to the recording, or, where the ratchet lists the scenario, held to not passing yet.
    it.each(scenarios.map((scenario) => [scenario.name, scenario] as const))("%s", { timeout: WITH_CORE_TIMEOUT }, async (name, scenario) => {
      const listed = coreNotYet[key][name];
      let run: ScenarioRun | null = null;
      let thrown: unknown = null;
      try {
        run = await runScenario(scenario, { configuration, coreHost });
      } catch (error) {
        if (listed === undefined) throw error;
        thrown = error;
      }
      if (process.env.EO_SCENARIO_DUMP && run !== null) writeFileSync(join(process.env.EO_SCENARIO_DUMP, `${name}.${configuration.replace(/[:,]/g, "_")}.observed.json`), asFileText(run));
      if (listed !== undefined) {
        const why = run === null ? String(thrown) : departure(name, run);
        expect(why, `${name} now passes in ${configuration}: take it out of coreNotYet.json's ${key}`).not.toBeNull();
        return;
      }
      if (run === null) throw new Error(`${name} did not run in ${configuration}`);
      expect(run.failures, `${name} broke an invariant in ${configuration}`).toEqual([]);
      expect(run.timeline, `${name} in ${configuration} is not what the TypeScript did when it was recorded`).toEqual(JSON.parse(readFileSync(timelinePath(name), "utf8")));
    });
  });

  it("keeps the core's clock and ids in lockstep with the harness's (core.test, W0's test subsystem)", { timeout: 60_000 }, async () => {
    const start = 1_767_225_600_000;
    resetScenarioIds();
    vi.useFakeTimers({ toFake: ["Date"], now: start });
    const scratch = mkdtempSync(join(tmpdir(), "eo-core-host-"));
    let host: CoreHost | null = null;
    try {
      host = startCoreHost({ binary: coreHost, owns: ["test"], start, prompts: sourceTreeResources().prompts, node: process.execPath, moduleHost: sourceTreeResources().moduleHost });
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
