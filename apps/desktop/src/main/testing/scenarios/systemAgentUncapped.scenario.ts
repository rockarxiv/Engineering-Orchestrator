import { claude } from "./cli.js";
import type { Scenario } from "./format.js";
import { deliveryProject, IMPLEMENTED, intakeStep, ITEM, SECOND_ITEM, START, story, SYSTEM, systemAgentOnFakeClaude, UNDERSTOOD } from "./seed.js";

const project = deliveryProject("claude");

/**
 * Invariant 10's exception (EO-616): with the one slot taken by the Implementer, an item on a
 * step the System agent owns is dispatched at once, past every cap, and its run still counts.
 */
export const scenario: Scenario = {
  name: "system-agent-uncapped",
  description:
    "While the Implementer's run holds EO's one slot mid-turn, the person moves a second story onto an Intake step the System agent owns; the System agent's run starts at once beside it, past the cap, finishes and routes its item to Done, and the Implementer's run then finishes and moves its item to Review, where the Reviewer takes the freed slot.",
  liftedFrom: ["supervisor/systemAgentGuardrails.test.ts", "supervisor/pausedSystemAgent.test.ts", "supervisor/runSupervisor.test.ts"],
  start: START,
  seed: project.seed,
  sql: [...project.sql, systemAgentOnFakeClaude(), ...intakeStep(), story(ITEM, "SC-1", "Rate limiting"), story(SECOND_ITEM, "SC-2", "Quota by key", "ready_to_merge")],
  settings: {},
  cli: {
    claude: {
      turns: [
        { lines: [claude.init(), claude.text("Halfway there."), claude.result(IMPLEMENTED)] },
        { lines: [claude.init(["eo", "eo_admin"]), claude.result(UNDERSTOOD)] },
        // The Reviewer's, which SC-1 moves on to.
        { lines: [claude.init()] },
      ],
    },
  },
  steps: [
    { do: "start" },
    { do: "invoke", channel: "agents:setBinding", payload: { agentId: SYSTEM, provider: "claude" } },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#1", n: 2 },
    { do: "invoke", channel: "items:move", payload: { itemId: SECOND_ITEM, toStepId: "ask" } },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#2", n: 2 },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#1", n: 1 },
    // The tick's interval: the Reviewer is dispatched on SC-1, the slot free again.
    { do: "advance", ms: 10_000 },
  ],
};
