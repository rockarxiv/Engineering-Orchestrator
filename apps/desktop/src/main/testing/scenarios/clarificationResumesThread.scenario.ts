import { claude } from "./cli.js";
import type { Scenario } from "./format.js";
import { deliveryProject, IMPLEMENTED, ITEM, START, story } from "./seed.js";

const project = deliveryProject("claude");

/** What the implement action answers with when it is blocked: questions, in the outcome wrapper (schemas/clarification.ts). */
const QUESTIONS = {
  outcome: {
    status: "clarification_required",
    questions: [{ id: "tier", question: "Which tier does an expired key fall back to?", why: "The limits differ per tier.", options: ["anonymous", "reject outright"] }],
  },
};

/**
 * An agent that answers with a question rather than a result (clarification): the question is
 * put in the thread, the run is parked awaiting input with the item where it was, and the
 * person's answer resumes the same thread, whose result is routed.
 */
export const scenario: Scenario = {
  name: "clarification-resumes-thread",
  description:
    "The Implementer's result is a clarification with one question; EO posts it on the item as a question with its suggested answers, parks the run awaiting input without re-prompting or moving the item, and the person's answer to it resumes the agent's thread, whose result moves the item to Review.",
  liftedFrom: ["supervisor/clarification.test.ts", "supervisor/interpretReply.test.ts", "supervisor/threadReuse.test.ts", "supervisor/escalationCost.test.ts"],
  start: START,
  seed: project.seed,
  sql: [...project.sql, story(ITEM, "SC-1", "Rate limiting")],
  // Do Not Disturb, so no notification is shown: where the notifier is the Rust core's
  // (`mixed:…notifier…`), its read of the inbox lands a pipe's round trip after the TypeScript's
  // would, and here the question and its parked run are written in that gap, so the core can
  // notify a step before the TypeScript does (rust/CORE.md W2). That is the notifier's to settle;
  // the badge still follows the inbox here, and notification-once is where notifying is held.
  settings: { "notifications.doNotDisturb": true },
  cli: { claude: { turns: [{ lines: [claude.init(), claude.result(QUESTIONS)] }, { lines: [claude.init(), claude.text("Falling back to anonymous."), claude.result(IMPLEMENTED)] }, { lines: [claude.init()] }] } },
  steps: [
    { do: "start" },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#1", n: 2 },
    { do: "advance", ms: 60_000 },
    { do: "invoke", channel: "comments:post", payload: { itemId: ITEM, body: "anonymous", parentId: "$latest:comments" } },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#2", n: 3 },
    { do: "advance", ms: 1000 },
  ],
};
