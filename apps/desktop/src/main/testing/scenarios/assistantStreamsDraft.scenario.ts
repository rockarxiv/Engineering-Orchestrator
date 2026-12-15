import { claude } from "./cli.js";
import type { Scenario } from "./format.js";
import { assistAnswer, BOARD_PAGE, deliveryProject, START, SYSTEM, systemAgentOnFakeClaude } from "./seed.js";

const project = deliveryProject("claude");
const ANSWER = "Nothing is waiting on you: To Do is empty.";

/**
 * An assistant chat's turn, written as it streams (EO-553): the words reach the window as
 * `runs:delta` pieces, coalesced to one push a frame (16 ms) and never stored, until the finished
 * answer is posted in the chat.
 */
export const scenario: Scenario = {
  name: "assistant-streams-draft",
  description:
    "The person asks the assistant a question in a new chat; the System agent's turn streams its answer, and each frame's worth of words reaches the window as a live draft piece saying where in the draft it starts, none of them stored; the finished answer is then posted in the chat as the assistant's message.",
  liftedFrom: ["supervisor/assistChats.test.ts", "supervisor/streamingDeltas.test.ts", "supervisor/liveDrafts.test.ts"],
  start: START,
  seed: project.seed,
  sql: [...project.sql, systemAgentOnFakeClaude()],
  settings: {},
  cli: {
    claude: {
      turns: [
        {
          lines: [
            claude.init(["eo", "eo_admin"]),
            claude.messageStart(),
            claude.textBlockStart(),
            claude.textDelta("Nothing is "),
            claude.textDelta("waiting on you: "),
            claude.textDelta("To Do is empty."),
            claude.blockStop(),
            claude.text(ANSWER),
            claude.result(assistAnswer(ANSWER)),
          ],
        },
      ],
    },
  },
  steps: [
    { do: "start" },
    { do: "invoke", channel: "agents:setBinding", payload: { agentId: SYSTEM, provider: "claude" } },
    { do: "invoke", channel: "assist:send", payload: { page: BOARD_PAGE, conversationId: null, body: "Is anything waiting on me?" } },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#1", n: 5 },
    // One frame: the two pieces so far go as one push.
    { do: "advance", ms: 16 },
    { do: "release", cli: "claude#1", n: 1 },
    { do: "advance", ms: 16 },
    { do: "release", cli: "claude#1", n: 3 },
    { do: "advance", ms: 1000 },
  ],
};
