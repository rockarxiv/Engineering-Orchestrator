import { claude } from "./cli.js";
import type { Scenario } from "./format.js";
import { BOARD_PAGE, deliveryProject, PROJECT, START, SYSTEM, systemAgentOnFakeClaude } from "./seed.js";

const project = deliveryProject("claude");

const step = (id: string, position: number, name: string, extra: Record<string, unknown> = {}) => ({
  id,
  position,
  name,
  type: "user",
  agent: null,
  entryAction: null,
  instructionsSummary: null,
  isTerminal: false,
  planMode: false,
  ...extra,
});

/** A fix the Implementer would make, then a person's Check, then Done — or Dropped. */
const DRAFT = {
  rationale: "Fix it, then a person checks it.",
  entryStepId: "fix",
  target: { newPipeline: "Hotfix" },
  steps: [
    step("fix", 0, "Fix", { type: "agent", agent: "Implementer", entryAction: "implement" }),
    step("check", 1, "Check"),
    step("done", 2, "Done", { isTerminal: true }),
    step("dropped", 3, "Dropped", { isTerminal: true }),
  ],
  routes: [
    { fromStepId: "fix", resultKey: "done", label: "Done", tone: "success", target: "check", position: 0 },
    { fromStepId: "check", resultKey: "approve", label: "Approve", tone: "success", target: "done", position: 0 },
    { fromStepId: "check", resultKey: "reject", label: "Reject", tone: "danger", target: "dropped", position: 1 },
  ],
};

/** One test item, expected to reach the person's Check; Fix mocked, so no agent runs on it. */
const PLAN = {
  items: [{ key: "login", title: "Fix the login", body: "The login form rejects valid passwords.", type: "story", workspaceId: null, expected: { stepId: "check", criteria: "it reaches a person" } }],
  steps: [{ stepId: "fix", mode: "mocked", reason: "A test of the graph, not of the Implementer.", mocks: [{ item: "login", resultKey: "done", output: "Fixed the login." }] }],
};

const DESIGNED = { outcome: { message: "Here is a Hotfix pipeline, with one test item.", questions: [], proposals: [], draft: DRAFT, trial: PLAN } };
const READ = { outcome: { message: "The test item reached Check, as planned: the design works.", questions: [], proposals: [] } };

/**
 * A draft's test-fix loop (EO-586, EO-587): the person approves the assistant's design, which makes
 * a hidden trial pipeline and files its test item; the item runs on it, and when it reaches a
 * person's step EO wakes the assistant in the conversation the trial came from, with what happened
 * and what was expected — a turn of its own, never one waiting on the build (invariant 9).
 */
export const scenario: Scenario = {
  name: "trial-loop-wakes-assistant",
  description:
    "The assistant answers with a Hotfix draft and a trial plan, posted as a design card. The person approves the design: a hidden trial pipeline is made, its test item filed and round 1 started. The test item's mocked Fix step reports done and routes it to the person's Check step, and EO then posts what happened on the conversation, mentioning the assistant, whose next turn reads it; nothing is published.",
  liftedFrom: ["trials/loop.test.ts", "trials/design.test.ts", "trials/trials.test.ts", "trials/stepModes.test.ts", "supervisor/builtinSteps.test.ts"],
  start: START,
  seed: project.seed,
  sql: [
    ...project.sql,
    systemAgentOnFakeClaude(),
    // A folder: a trial's test items work on one of the project's workspaces.
    `INSERT INTO workspaces (id, project_id, kind, config, position, created_at, updated_at) VALUES ('01900000-0000-7000-8000-0000000000a2', '${PROJECT}', 'folder', '{"path":"$SCENARIO_HOME"}', 0, ${START}, ${START})`,
  ],
  settings: {},
  observe: ["pipelines", "trial_rounds", "trial_outcomes", "trial_stops"],
  cli: {
    claude: {
      turns: [
        { lines: [claude.init(["eo", "eo_admin"]), claude.text("Drafting."), claude.result(DESIGNED)] },
        { lines: [claude.init(["eo", "eo_admin"]), claude.text("Reading the round."), claude.result(READ)] },
      ],
    },
  },
  steps: [
    { do: "start" },
    { do: "invoke", channel: "agents:setBinding", payload: { agentId: SYSTEM, provider: "claude" } },
    { do: "invoke", channel: "assist:send", payload: { page: BOARD_PAGE, conversationId: null, body: "Make me a Hotfix pipeline, and test it with a real item first." } },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#1", n: 3 },
    { do: "invoke", channel: "assist:approveDesign", payload: { conversationId: "$latest:items", messageId: "$latest:comments" } },
    { do: "advance", ms: 1000 },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#2", n: 3 },
    { do: "advance", ms: 1000 },
  ],
};
