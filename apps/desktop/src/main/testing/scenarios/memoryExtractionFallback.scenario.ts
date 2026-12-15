import { claude } from "./cli.js";
import type { Scenario } from "./format.js";
import { deliveryProject, IMPLEMENTED_AT_LENGTH, ITEM, START, story } from "./seed.js";

const project = deliveryProject("claude", { learningReview: true });

/**
 * Memory extraction (EO-479), where the learning review cannot fork the run's thread (EO-717): one
 * `memory_extract` side call inside the run's slot, whose notes are written as active entries
 * marked as extracted, and the run's log saying both that the review fell back and why, and how
 * the extraction ended.
 */
export const scenario: Scenario = {
  name: "memory-extraction-fallback",
  description:
    "The Implementer's run succeeds and moves its item to Review; the learning review's fork of its thread fails to open, so EO falls back to one memory_extract side call, whose two notes are written as the project's memory marked as extracted from the run. The run's log records the review as fallen back, with the CLI's reason, and the extraction as written; the Reviewer is dispatched only after.",
  liftedFrom: ["supervisor/memoryExtraction.test.ts", "memory/extraction.test.ts", "supervisor/sideCalls.test.ts", "supervisor/learningReview.test.ts"],
  start: START,
  seed: project.seed,
  sql: [...project.sql, story(ITEM, "SC-1", "Rate limiting")],
  // Paused at first: with a managed runtime installed EO reads its plan usage at start-up, on a
  // CLI of its own, and that read is left to finish before the person resumes and anything runs.
  settings: { "engine.paused": true },
  observe: ["memories", "side_calls"],
  // The side call runs on the runtime EO resolved for Claude, not on the agent's executable.
  managedRuntimes: ["claude"],
  cli: {
    claude: {
      turns: [
        { lines: [claude.init(), claude.text("Seeding the fixtures first."), claude.result(IMPLEMENTED_AT_LENGTH)] },
        // The fork, which the CLI cannot open.
        { lines: [claude.exit(1, "No conversation found to fork.\n")] },
        // The side call extraction falls back to.
        {
          lines: [
            claude.init([]),
            claude.result({
              notes: [
                { scope: "project", text: "Seed the fixtures database before the integration tests: the test script does not." },
                { scope: "project", text: "Rate limits are counted per key in UTC minutes, as billing compares them." },
              ],
            }),
          ],
        },
        // The Reviewer's.
        { lines: [claude.init()] },
      ],
    },
  },
  steps: [
    { do: "start" },
    { do: "advance", ms: 1000 },
    { do: "invoke", channel: "engine:resume" },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#2", n: 3 },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#3", n: 1 },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#4", n: 2 },
    { do: "advance", ms: 1000 },
    { do: "advance", ms: 10_000 },
  ],
};
