import { claude } from "./cli.js";
import type { Scenario } from "./format.js";
import { deliveryProject, IMPLEMENTED_AT_LENGTH, ITEM, START, story } from "./seed.js";

const project = deliveryProject("claude", { learningReview: true });
const NOTE = "Seed the fixtures database before the integration tests: the test script does not.";

/**
 * The learning review after a run (EO-717): once the item has moved, EO forks the run's thread for
 * one review turn served `memory_note` (and the skill tools) and nothing else, inside the run's
 * slot; the note is written as the project's memory, the review's spend is its own side call, and
 * the run's log says how the review ended.
 */
export const scenario: Scenario = {
  name: "learning-review-notes",
  description:
    "The Implementer's run succeeds and moves its item to Review; EO then forks its thread for the learning review, which notes one thing through the eo server's memory_note. The note is written as the project's memory, sourced to the run; the review's spend is recorded as a side call of its own; the run's log records the review as written; and only once the review has ended is the Reviewer dispatched.",
  liftedFrom: ["supervisor/learningReview.test.ts", "supervisor/learningReviewByAction.test.ts", "supervisor/learningReviewSpend.test.ts", "supervisor/memoryNote.test.ts", "supervisor/sideCalls.test.ts"],
  start: START,
  seed: project.seed,
  sql: [...project.sql, story(ITEM, "SC-1", "Rate limiting")],
  settings: {},
  observe: ["memories", "side_calls"],
  cli: {
    claude: {
      turns: [
        { lines: [claude.init(), claude.text("Seeding the fixtures first."), claude.result(IMPLEMENTED_AT_LENGTH)] },
        // The review, on a fork of that thread.
        { lines: [claude.init(), claude.eo("memory_note", { scope: "project", text: NOTE }), claude.text("Noted one thing."), claude.result(IMPLEMENTED_AT_LENGTH, 0.002)] },
        // The Reviewer's.
        { lines: [claude.init()] },
      ],
    },
  },
  steps: [
    { do: "start" },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#1", n: 3 },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#2", n: 2 },
    { do: "release", cli: "claude#2", n: 2 },
    { do: "advance", ms: 1000 },
    { do: "advance", ms: 10_000 },
  ],
};
