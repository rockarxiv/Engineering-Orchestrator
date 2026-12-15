import { claude } from "./cli.js";
import type { Scenario } from "./format.js";
import { deliveryProject, IMPLEMENTED, ITEM, START, story } from "./seed.js";

const project = deliveryProject("claude");

/** What the review action answers with when it approves (schemas/review.ts). */
const APPROVED = { verdict: "approve", feedback: "Reads well." };

/**
 * The kill switch across launches (rust/W7D.md, the flip, item 5, and "Crash and restart"): a
 * crash with the loop in one process and a relaunch with it in the other, both ways round, on
 * the same database. Under `mixed:…,core` the first and third launches are the core's loop and
 * the second is the TypeScript's, as `EO_RUST_OFF=core` decides it (`start`'s `rustOff`); under
 * `rust` the first and third spawn no Node at all and the second is a launch with Node, as the
 * Tauri shell's is with a kill switch set (rust/W8.md, L1); in every other configuration all
 * three are that configuration's, and all are held to one recording. Each relaunch carries the interrupted run on in its own thread, so no run is left
 * orphaned, the item moves only where a result routes it, the event log is only appended to
 * (invariant 3, the harness's trigger) and no agent's process outlives the launch that ends it.
 */
export const scenario: Scenario = {
  name: "cross-launch-kill-switch",
  description:
    "The backend crashes mid-way through the Implementer's run and is relaunched with the loop's kill switch on (EO_RUST_OFF=core), which carries the run on in its thread to Review; it crashes again mid-way through the Reviewer's run and is relaunched with the switch off, which carries that run on in its thread to Done.",
  liftedFrom: ["supervisor/reconcile.test.ts", "supervisor/recoveryClosingResult.test.ts"],
  start: START,
  seed: project.seed,
  sql: [...project.sql, story(ITEM, "SC-1", "Rate limiting")],
  settings: {},
  cli: {
    claude: {
      turns: [
        { lines: [claude.init(), claude.text("Halfway there."), claude.result(IMPLEMENTED)] },
        { lines: [claude.init(), claude.result(IMPLEMENTED)] },
        { lines: [claude.init(), claude.text("Reading the diff."), claude.result(APPROVED)] },
        { lines: [claude.init(), claude.result(APPROVED)] },
      ],
    },
  },
  steps: [
    { do: "start" },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#1", n: 2 },
    { do: "crash" },
    { do: "advance", ms: 5000 },
    { do: "start", rustOff: "core" },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#2", n: 2 },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#3", n: 2 },
    { do: "crash" },
    { do: "advance", ms: 5000 },
    { do: "start" },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#4", n: 2 },
    { do: "advance", ms: 1000 },
  ],
};
