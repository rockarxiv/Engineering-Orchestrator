import { claude } from "./cli.js";
import type { Scenario } from "./format.js";
import { assistAnswer, BOARD_PAGE, deliveryProject, START, SYSTEM, systemAgentOnFakeClaude } from "./seed.js";

const project = deliveryProject("claude");
const ANSWER = "Watch jobs keep the schedule of the pipeline they came from.";
const NOTE = "Watch jobs converted from a pipeline keep that pipeline's schedule.";

/**
 * The quiet-chat review (EO-788): an assistant chat's run is not reviewed when it ends, so the
 * chat's next message resumes its own thread; once the chat has been quiet for ten minutes it is
 * reviewed once, on a fork of its newest thread, and what the review noted is written when it ends.
 */
export const scenario: Scenario = {
  name: "assistant-quiet-chat-review",
  description:
    "The assistant answers a question and nothing is reviewed when its run ends. Nine minutes on, still nothing; once it has been quiet for ten minutes EO forks the chat's thread for one learning review, whose memory note is held until the review's turn ends and then written as the project's memory, recorded on the reviewed run. Another ten minutes of quiet runs no second review.",
  liftedFrom: ["supervisor/quietChatReview.test.ts", "memory/quietChats.test.ts", "supervisor/learningReview.test.ts"],
  start: START,
  seed: project.seed,
  sql: [...project.sql, systemAgentOnFakeClaude()],
  settings: {},
  observe: ["memories", "side_calls"],
  cli: {
    claude: {
      turns: [
        { lines: [claude.init(["eo", "eo_admin"]), claude.text(ANSWER), claude.result(assistAnswer(ANSWER))] },
        // The review, on a fork of that thread.
        { lines: [claude.init(["eo", "eo_admin"]), claude.eo("memory_note", { scope: "project", text: NOTE }), claude.text("Noted one thing."), claude.result(assistAnswer("Noted one thing."))] },
      ],
    },
  },
  steps: [
    { do: "start" },
    { do: "invoke", channel: "agents:setBinding", payload: { agentId: SYSTEM, provider: "claude" } },
    { do: "invoke", channel: "assist:send", payload: { page: BOARD_PAGE, conversationId: null, body: "What happens to the schedule when a pipeline becomes a watch job?" } },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#1", n: 3 },
    // Nine minutes of quiet: nothing is reviewed.
    { do: "advance", ms: 9 * 60_000 },
    { do: "advance", ms: 60_000 },
    // Ten, and the sweep that follows: the review's fork.
    { do: "advance", ms: 60_000 },
    { do: "release", cli: "claude#2", n: 2 },
    { do: "release", cli: "claude#2", n: 2 },
    { do: "advance", ms: 1000 },
    { do: "advance", ms: 10 * 60_000 },
  ],
};
