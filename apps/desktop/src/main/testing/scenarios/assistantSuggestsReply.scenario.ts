import { claude } from "./cli.js";
import type { Scenario } from "./format.js";
import { assistAnswer, BOARD_PAGE, deliveryProject, START, SYSTEM, systemAgentOnFakeClaude } from "./seed.js";

const project = deliveryProject("claude");
const FIRST = "There are two stories on To Do. Shall I start the first?";
const SECOND = "Started SC-1.";

/**
 * The suggested next message of an assistant chat (EO-807, EO-809, EO-895): Claude's CLI makes it
 * after the turn's result, EO reads on past the run's end for it and pushes it to the chat,
 * storing nothing; what the person does with it is recorded beside it, and the suggestion they
 * sent starts the next turn.
 */
export const scenario: Scenario = {
  name: "assistant-suggests-reply",
  description:
    "The assistant answers the person's question and its turn ends; EO keeps reading the CLI after the result and pushes the next message it predicts to the chat, without storing it as a comment or run event. The person is shown it, takes it and sends it unedited; each of those is recorded once, and the sent message starts the assistant's next turn in the same thread.",
  liftedFrom: ["supervisor/suggestedReplies.test.ts", "supervisor/suggestedReplyUses.test.ts", "supervisor/suggestionSpend.test.ts", "supervisor/assistChats.test.ts"],
  start: START,
  seed: project.seed,
  sql: [...project.sql, systemAgentOnFakeClaude()],
  settings: {},
  observe: ["suggested_reply_uses", "side_calls"],
  cli: {
    claude: {
      turns: [
        { lingers: true, lines: [claude.init(["eo", "eo_admin"]), claude.text(FIRST), claude.result(assistAnswer(FIRST)), claude.suggestion("yes, start it")] },
        { lines: [claude.init(["eo", "eo_admin"]), claude.text(SECOND), claude.result(assistAnswer(SECOND))] },
      ],
    },
  },
  steps: [
    { do: "start" },
    { do: "invoke", channel: "agents:setBinding", payload: { agentId: SYSTEM, provider: "claude" } },
    { do: "invoke", channel: "assist:send", payload: { page: BOARD_PAGE, conversationId: null, body: "What is on To Do?" } },
    { do: "advance", ms: 1000 },
    // The answer and the result: the run is over, and the CLI, its input closed, is still making the suggestion.
    { do: "release", cli: "claude#1", n: 3 },
    { do: "release", cli: "claude#1", n: 1 },
    { do: "invoke", channel: "assist:suggestionUsed", payload: { conversationId: "$latest:items", runId: "$latest:runs", action: "shown" } },
    { do: "invoke", channel: "assist:suggestionUsed", payload: { conversationId: "$latest:items", runId: "$latest:runs", action: "accepted" } },
    // Recorded as the window sends it, against the run the suggestion followed.
    { do: "invoke", channel: "assist:suggestionUsed", payload: { conversationId: "$latest:items", runId: "$latest:runs", action: "sent", edited: false } },
    { do: "invoke", channel: "assist:send", payload: { page: BOARD_PAGE, conversationId: "$latest:items", body: "yes, start it" } },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#2", n: 3 },
    { do: "advance", ms: 1000 },
  ],
};
