import { claude } from "./cli.js";
import type { Scenario } from "./format.js";
import { deliveryProject, IMPLEMENTED, ITEM, START, story } from "./seed.js";

const project = deliveryProject("claude");

/**
 * A run refused for being signed out mid-run forgets the cached answer and blocks the runtime
 * (rust/CORE.md W3, `core.runtimes.invalidate` from the supervisor; EO-797): the preflight said
 * signed in, the CLI then says its session expired, the run fails, and a window is told to ask
 * again. A sign-in begun and abandoned is killed and forgotten; a second one, finished, lifts the
 * block, and the item is offered again.
 */
export const scenario: Scenario = {
  name: "runtime-signed-out-mid-run",
  description: "A run whose CLI says its session expired blocks Claude and forgets its answer; a sign-in cancelled and then one finished lifts the block.",
  liftedFrom: ["supervisor/runtimeSignInMidRun.test.ts", "runtimes/signIn.test.ts", "runtimes/auth.test.ts"],
  start: START,
  seed: project.seed,
  sql: [...project.sql, story(ITEM, "SC-1", "Rate limiting")],
  settings: {},
  cli: {
    claude: {
      turns: [{ lines: [claude.init(), ...claude.signedOutMidRun()] }, { lines: [claude.init(), claude.text("Back again."), claude.result(IMPLEMENTED)] }],
    },
  },
  steps: [
    { do: "start" },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#1", n: 3 },
    { do: "advance", ms: 1000 },
    { do: "invoke", channel: "runtime:startSignIn", payload: { provider: "claude", executablePath: "$FAKE_CLAUDE", mode: "console" } },
    { do: "invoke", channel: "runtime:cancelSignIn", payload: { sessionId: "$answer:sessionId" } },
    { do: "invoke", channel: "runtime:submitSignInCode", payload: { sessionId: "nobody's" } },
    { do: "invoke", channel: "runtime:startSignIn", payload: { provider: "claude", executablePath: "$FAKE_CLAUDE" } },
    { do: "invoke", channel: "runtime:submitSignInCode", payload: { sessionId: "$answer:sessionId", code: "SCENARIO-CODE" } },
    { do: "advance", ms: 1000 },
  ],
};
