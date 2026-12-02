import { claude } from "./cli.js";
import type { Scenario } from "./format.js";
import { deliveryProject, IMPLEMENTED, ITEM, START, story } from "./seed.js";

const project = deliveryProject("claude");

/**
 * The per-item cost budget (invariant 8): the turn that spends past it is stopped on the usage
 * it reports, before its result is taken, and parked with an escalation. A reply carries the run
 * on in its thread, with the CLI held to what is left, and the budget stops it again on the
 * first spend it reports: a reply does not lift a budget, only raising it does.
 */
export const scenario: Scenario = {
  name: "budget-guard",
  description:
    "With a per-item budget of 3¢, the Implementer's turn reports 5¢ with its result; the budget guard stops the run before the result is accepted, parks it awaiting input with an escalation, and leaves the item on To Do. The person's reply carries the run on in its thread with the CLI's cap at the least it takes, and the 1¢ that turn reports trips the guard again: parked, escalated, the item still on To Do.",
  liftedFrom: ["supervisor/budgets.test.ts", "supervisor/guardrails.test.ts", "supervisor/codexBudget.test.ts"],
  start: START,
  seed: project.seed,
  sql: [...project.sql, story(ITEM, "SC-1", "Rate limiting")],
  settings: { "engine.guards": { perItemBudgetCents: 3 } },
  cli: { claude: { turns: [{ lines: [claude.init(), claude.text("Done, at some cost."), claude.result(IMPLEMENTED, 0.05)] }, { lines: [claude.init(), claude.result(IMPLEMENTED)] }] } },
  steps: [
    { do: "start" },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#1", n: 3 },
    { do: "advance", ms: 60_000 },
    { do: "invoke", channel: "comments:post", payload: { itemId: ITEM, body: "Go on anyway.", parentId: "$latest:comments" } },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#2", n: 2 },
    { do: "advance", ms: 60_000 },
  ],
};
