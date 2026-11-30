import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it, vi } from "vitest";
import { asFileText, runScenario, scenarioPath, scenarioUuidv7, timelinePath } from "../testing/scenarioRunner.js";
import type { Scenario } from "../testing/scenarios/format.js";

/**
 * The scenario harness in its `ts` configuration (rust/CORE.md §3): every scenario under
 * `testing/scenarios/` runs against the real backend and is held to its recorded timeline in
 * apps/shell/tests/scenarios/, as the ported channels are held to their fixtures. The oracles
 * (scenarios/oracles.ts) run on every observation and fail the scenario on their own.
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

describe.skipIf(process.platform !== "linux")("scenarios, against the TypeScript backend (Linux: the recordings are Linux's, and quiescence reads /proc)", () => {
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
