import { claude } from "./cli.js";
import type { Scenario } from "./format.js";
import { assistAnswer, BOARD_PAGE, deliveryProject, START, SYSTEM, systemAgentOnFakeClaude } from "./seed.js";

const project = deliveryProject("claude");
const ANSWER = "Rate limiting is next on To Do.";

/**
 * The assistant's channels that stop a turn or remove a chat (rust/W7D.md, S13b: answered by the
 * core under `core`): Stop, a message sent into the running turn, removing the chat on show with
 * everything filed under it, Clear while a turn runs, and removing several at once with one
 * refused. A send that interrupts the running turn is left to the channel recordings
 * (`shell/ported.assistChannels.test.ts`): under `core` the room's doors are a round trip, and the
 * interrupted turn can have ended by the time the message is posted, so its successor starts on
 * the prompt tick rather than the next one.
 */
export const scenario: Scenario = {
  name: "assistant-stop-clear-remove",
  description:
    "The person asks the assistant something and stops the turn; asks again, and while that turn runs sends a narrower question, which goes into it, and the turn answers; removes the chat, leaving an empty one on show; asks in it and clears it while the turn runs, which stops the turn and says so in the thread put away; then removes the empty chat now on show together with an id that is no chat, which is refused.",
  liftedFrom: ["ipc/assistCommands.test.ts", "ipc/assistLiveTurn.test.ts", "supervisor/assistChats.test.ts"],
  start: START,
  seed: project.seed,
  sql: [...project.sql, systemAgentOnFakeClaude()],
  settings: {},
  cli: {
    claude: {
      turns: [
        { lines: [claude.init(["eo", "eo_admin"]), claude.text("Looking."), claude.result(assistAnswer("Never sent."))] },
        { lines: [claude.init(["eo", "eo_admin"]), claude.text("Reading the board."), claude.result(assistAnswer(ANSWER))] },
        { lines: [claude.init(["eo", "eo_admin"]), claude.text("Looking."), claude.result(assistAnswer("Never sent."))] },
      ],
    },
  },
  steps: [
    { do: "start" },
    { do: "invoke", channel: "agents:setBinding", payload: { agentId: SYSTEM, provider: "claude" } },
    { do: "invoke", channel: "assist:send", payload: { page: BOARD_PAGE, conversationId: null, body: "What is next?" } },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#1", n: 2 },
    { do: "invoke", channel: "assist:stop", payload: { conversationId: "$latest:items" } },
    { do: "advance", ms: 1000 },
    { do: "invoke", channel: "assist:send", payload: { page: BOARD_PAGE, conversationId: "$latest:items", body: "What is next on To Do?" } },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#2", n: 1 },
    { do: "invoke", channel: "assist:send", payload: { page: BOARD_PAGE, conversationId: "$latest:items", body: "Only the first item, please." } },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#2", n: 2 },
    { do: "advance", ms: 1000 },
    { do: "invoke", channel: "assist:remove", payload: { conversationId: "$latest:items" } },
    { do: "invoke", channel: "assist:send", payload: { page: BOARD_PAGE, conversationId: null, body: "And after that?" } },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#3", n: 1 },
    { do: "invoke", channel: "assist:clear" },
    { do: "advance", ms: 1000 },
    { do: "invoke", channel: "assist:removeMany", payload: { conversationIds: ["$latest:items", "01900000-0000-7000-8000-00000000dead"] } },
    { do: "advance", ms: 1000 },
  ],
};
