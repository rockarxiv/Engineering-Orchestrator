import { spawnSync } from "node:child_process";
import { describe, expect, it, vi } from "vitest";
import { buildCoreHost, runScenario, type ScenarioRun } from "./scenarioRunner.js";
import { claude } from "./scenarios/cli.js";
import type { Observation, Scenario } from "./scenarios/format.js";
import { deliveryProject, IMPLEMENTED, ITEM, START, story } from "./scenarios/seed.js";
import { scenarioUuidv7 } from "./scenarioRunner.js";

/**
 * The harness's own steps for W7 (rust/W7D.md, H1), held to what they are for before any
 * recorded scenario uses them: `closeRequested`, the three quit choices answered as the person
 * presses them and the backend gone once it quits; and `recordServer`, an organisation's record
 * server in this process that a desktop reaches at `$RECORD_SERVER`. The scenarios H2 records
 * with them are held to their timelines in every configuration by scenarios.test.ts.
 */
vi.mock("electron", () => {
  throw new Error("The shell's backend loaded Electron.");
});
vi.mock("@eo/core", async (importOriginal) => ({ ...(await importOriginal<typeof import("@eo/core")>()), uuidv7: () => scenarioUuidv7() }));

const linux = process.platform === "linux";
const project = deliveryProject("claude");

/** An Implementer mid-turn on the fake Claude CLI, then the person asking to quit, twice. */
const quitting: Scenario = {
  name: "harness-close-requested",
  description: "The person asks to quit while the Implementer works: keeps EO open, then stops the agents and closes; EO is started again.",
  liftedFrom: ["shutdownCoordinator.test.ts"],
  start: START,
  seed: project.seed,
  sql: [...project.sql, story(ITEM, "SC-1", "Rate limiting")],
  settings: {},
  cli: { claude: { turns: [{ lines: [claude.init(), claude.text("Working on it."), claude.result(IMPLEMENTED)] }] } },
  steps: [
    { do: "start" },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#1", n: 2 },
    { do: "closeRequested", kind: "quit", answer: "keep-open" },
    { do: "closeRequested", kind: "window", answer: "cancel-and-close" },
    { do: "start" },
  ],
};

const methods = (observation: Observation | undefined): string[] => (observation?.calls ?? []).map((call) => call.method);

function heldToQuitting(run: ScenarioRun): void {
  // The invariant-8 oracle reads the run "Stop agents and close" cancels as work dropped: nothing
  // is said on the item, and what carries it on is the pause persisted for the next launch
  // (shutdownCoordinator.ts), which no row the oracle reads shows. Left for H2's quit family to
  // settle (the oracle taught the persisted pause, or the close made to say so), and pinned here
  // so it is not lost.
  expect(run.failures).toEqual([expect.stringMatching(/^step 4: invariant 8: run <id#\d+> ended cancelled and nothing was said on its item or in a message$/)]);
  const [, , , keptOpen, closed, started] = run.timeline.observations;
  // Kept open: the close was held, the person was asked, and nothing quit.
  expect(keptOpen?.answer).toEqual({ prevented: true });
  expect(methods(keptOpen)).toEqual(["askQuestion"]);
  expect(keptOpen?.tables["runs"]?.changed).toEqual([]);
  // Stopped and closed: the run cancelled on the way out, the pause kept, and the app quit.
  expect(closed?.answer).toEqual({ prevented: true });
  expect(methods(closed)).toContain("askQuestion");
  expect(methods(closed)).toContain("quit");
  expect(closed?.tables["runs"]?.changed.map((change) => change.after["status"])).toContain("cancelled");
  expect(closed?.processes.find((process) => process.name === "claude#1")?.alive).toBe(false);
  // Started again, on the same database.
  expect(methods(started)).toContain("openUserInterface");
}

const coreHostBuildable = process.env.EO_CORE_HOST !== undefined || spawnSync("cargo", ["--version"], { stdio: "ignore" }).status === 0;

describe.skipIf(!linux)("the harness's closeRequested step", () => {
  it("answers the active-agents question as the person presses it, and ends the backend once it quits", { timeout: 180_000 }, async () => {
    heldToQuitting(await runScenario(quitting));
  });

  it.skipIf(!coreHostBuildable)("does the same through the core host, step for step", { timeout: 1_800_000 }, async () => {
    const reference = await runScenario(quitting);
    const mixed = await runScenario(quitting, { configuration: "mixed:jobs,mcp,notifier,outbound,provider-claude,provider-codex,runtimes,view", coreHost: buildCoreHost() });
    heldToQuitting(mixed);
    expect(mixed.timeline).toEqual(reference.timeline);
  });

  it("lets a close through at once when no agent is working, and quits without asking", { timeout: 180_000 }, async () => {
    const run = await runScenario({ ...quitting, name: "harness-close-idle", sql: project.sql, cli: {}, steps: [{ do: "start" }, { do: "closeRequested", kind: "quit", answer: "keep-open" }, { do: "start" }] });
    expect(run.failures).toEqual([]);
    const [, closed, started] = run.timeline.observations;
    expect(closed?.answer).toEqual({ prevented: true });
    expect(methods(closed)).toEqual(["quit"]);
    expect(methods(started)).toContain("openUserInterface");
  });
});

describe.skipIf(!linux)("the harness's recordServer step", () => {
  it("serves an organisation's record a desktop reaches at $RECORD_SERVER, asks it as the operator, and stops it", { timeout: 180_000 }, async () => {
    const signIn = { address: "$RECORD_SERVER", email: "nobody@example.com", password: "not-the-password" };
    const run = await runScenario({
      ...quitting,
      name: "harness-record-server",
      sql: project.sql,
      cli: {},
      steps: [
        { do: "start" },
        { do: "recordServer", action: "start" },
        { do: "recordServer", action: "invoke", channel: "people:list" },
        { do: "invoke", channel: "session:signIn", payload: signIn },
        { do: "recordServer", action: "stop" },
        { do: "invoke", channel: "session:signIn", payload: signIn },
      ],
    });
    expect(run.failures).toEqual([]);
    const [desktopOnly, started, listed, refused, stopped, unreachable] = run.timeline.observations;
    expect(desktopOnly?.record).toBeUndefined();
    expect(started?.answer).toEqual({ address: "http://127.0.0.1:<port#1>" });
    expect(Object.keys(started?.record ?? {})).toEqual(expect.arrayContaining(["items", "transitions", "runs"]));
    expect(listed?.answer, JSON.stringify(listed?.answer)).toMatchObject({ ok: true });
    // The desktop asked the server, and the server answered: no such person.
    const problem = (answer: unknown): unknown => (answer as { data?: { problem?: unknown } }).data?.problem;
    expect(problem(refused?.answer)).toEqual(expect.any(String));
    expect(stopped?.answer).toBeUndefined();
    // Once stopped, the same request finds nobody there, which the desktop says differently.
    expect(problem(unreachable?.answer)).toEqual(expect.any(String));
    expect(problem(unreachable?.answer)).not.toEqual(problem(refused?.answer));
  });
});
