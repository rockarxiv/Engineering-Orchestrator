import { claude } from "./cli.js";
import type { Scenario } from "./format.js";
import { deliveryProject, IMPLEMENTED, ITEM, QUESTION, START, story } from "./seed.js";

const project = deliveryProject("claude", { commentTool: true });

/** The person's reply to an escalation resumes the run in the same thread, which then finishes. */
export const scenario: Scenario = {
  name: "comment-reply-resumes-run",
  description: "After the Implementer's blocking question, the person replies on the item; EO resumes the agent's thread with the reply, and the resumed turn's result moves the item to Review.",
  liftedFrom: ["supervisor/escalation.test.ts", "supervisor/dispatchResume.test.ts", "supervisor/threadReuse.test.ts", "supervisor/conversationThread.test.ts"],
  start: START,
  seed: project.seed,
  sql: [...project.sql, story(ITEM, "SC-1", "Rate limiting")],
  settings: {},
  cli: {
    claude: {
      turns: [{ lines: [claude.init(), claude.eo("comment", QUESTION)] }, { lines: [claude.init(), claude.text("Handling empty input too."), claude.result(IMPLEMENTED)] }, { lines: [claude.init()] }],
    },
  },
  steps: [
    { do: "start" },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#1", n: 2 },
    { do: "advance", ms: 1000 },
    { do: "invoke", channel: "comments:post", payload: { itemId: ITEM, body: "Yes: empty input gets a 400.", parentId: "$latest:comments" } },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#2", n: 3 },
    { do: "advance", ms: 1000 },
  ],
};
