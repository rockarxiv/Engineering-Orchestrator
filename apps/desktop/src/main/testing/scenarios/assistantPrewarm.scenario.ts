import { claude } from "./cli.js";
import type { Scenario } from "./format.js";
import { assistAnswer, BOARD_PAGE, deliveryProject, START, SYSTEM, systemAgentOnFakeClaude } from "./seed.js";

const project = deliveryProject("claude");
const FIRST = "Delivery has five steps.";
const SECOND = "Review is the fourth.";

/**
 * A warm backend for an assistant chat (`assist:prewarm`, `AgentProvider.prewarm`): started as the
 * person types, with nothing recorded, and taken by the turn their message asks for, so that
 * turn starts no CLI of its own.
 */
export const scenario: Scenario = {
  name: "assistant-prewarm",
  description:
    "After the assistant has answered once, the person starts typing again: EO starts the System agent's CLI on the chat's thread before anything is sent, recording nothing, and their message is answered on that warm CLI with no other started.",
  liftedFrom: ["supervisor/prewarm.test.ts", "supervisor/assistChats.test.ts"],
  start: START,
  seed: project.seed,
  sql: [...project.sql, systemAgentOnFakeClaude()],
  settings: {},
  cli: {
    claude: {
      turns: [
        { lines: [claude.init(["eo", "eo_admin"]), claude.text(FIRST), claude.result(assistAnswer(FIRST))] },
        { lines: [claude.init(["eo", "eo_admin"]), claude.text(SECOND), claude.result(assistAnswer(SECOND))] },
      ],
    },
  },
  steps: [
    { do: "start" },
    { do: "invoke", channel: "agents:setBinding", payload: { agentId: SYSTEM, provider: "claude" } },
    { do: "invoke", channel: "assist:send", payload: { page: BOARD_PAGE, conversationId: null, body: "How many steps has Delivery?" } },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#1", n: 3 },
    { do: "advance", ms: 1000 },
    // The person starts typing their next message.
    { do: "invoke", channel: "assist:prewarm", payload: { conversationId: "$latest:items" } },
    { do: "advance", ms: 5000 },
    { do: "invoke", channel: "assist:send", payload: { page: BOARD_PAGE, conversationId: "$latest:items", body: "Which one is Review?" } },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#2", n: 3 },
    { do: "advance", ms: 1000 },
    // Not "and sends nothing, and a minute later it is shut down": the minute is the provider
    // host's own timer where Claude's adapter runs there (W6, mixed:…provider-claude…), on a clock
    // the harness does not move.
  ],
};
