import { claude } from "./cli.js";
import type { Scenario } from "./format.js";
import { deliveryProject, IMPLEMENTED, intakeStep, ITEM, SECOND_ITEM, START, story, SYSTEM, systemAgentOnFakeClaude, UNDERSTOOD } from "./seed.js";

const project = deliveryProject("claude");

/**
 * The system agent carries on while EO is paused (EO-615): the pause closes every door to the
 * Implementer, and none to the System agent; Resume opens them.
 */
export const scenario: Scenario = {
  name: "system-agent-runs-while-paused",
  description:
    "EO starts paused with a story on To Do, which is not dispatched; the person moves a second story onto the System agent's Intake step and the System agent runs it at once, pause or not, routing it to Done. The first story still waits a minute later, until the person resumes EO and the Implementer's run moves it to Review.",
  liftedFrom: ["supervisor/pausedSystemAgent.test.ts", "supervisor/systemAgentGuardrails.test.ts"],
  start: START,
  seed: project.seed,
  sql: [...project.sql, systemAgentOnFakeClaude(), ...intakeStep(), story(ITEM, "SC-1", "Rate limiting"), story(SECOND_ITEM, "SC-2", "Quota by key", "ready_to_merge")],
  settings: { "engine.paused": true },
  cli: {
    claude: {
      turns: [
        { lines: [claude.init(["eo", "eo_admin"]), claude.text("Reading the request."), claude.result(UNDERSTOOD)] },
        { lines: [claude.init(), claude.result(IMPLEMENTED)] },
      ],
    },
  },
  steps: [
    { do: "start" },
    { do: "invoke", channel: "agents:setBinding", payload: { agentId: SYSTEM, provider: "claude" } },
    { do: "advance", ms: 1000 },
    { do: "invoke", channel: "items:move", payload: { itemId: SECOND_ITEM, toStepId: "ask" } },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#1", n: 3 },
    { do: "advance", ms: 60_000 },
    { do: "invoke", channel: "engine:resume" },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#2", n: 2 },
    { do: "advance", ms: 1000 },
  ],
};
