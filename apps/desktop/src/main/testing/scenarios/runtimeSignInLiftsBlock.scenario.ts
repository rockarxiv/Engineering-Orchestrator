import { claude } from "./cli.js";
import type { Scenario } from "./format.js";
import { deliveryProject, IMPLEMENTED, ITEM, START, story } from "./seed.js";

const project = deliveryProject("claude");

/**
 * A runtime that is not signed in is blocked on this device, and a sign-in run from the app lifts
 * it (rust/CORE.md W3): the dispatch preflight asks the fake Claude CLI, which says signed out, so
 * the runtime is blocked and the person told; the Runtimes card reads the cached answer; the
 * person signs in through the CLI's own login, handing it the code its fallback page showed; the
 * CLI says it worked, which is announced (`runtimeSignedIn`), the block lifts, and the item is
 * dispatched with the fresh answer.
 */
export const scenario: Scenario = {
  name: "runtime-sign-in-lifts-block",
  description: "The preflight finds Claude signed out and blocks it; a sign-in through the CLI's own login, with the code pasted, lifts the block and the story is dispatched.",
  liftedFrom: ["supervisor/runtimeSignIn.test.ts", "runtimes/signIn.test.ts", "runtimes/signedIn.test.ts", "runtimes/auth.test.ts", "preflightRefusal.test.ts"],
  start: START,
  seed: project.seed,
  sql: [...project.sql, story(ITEM, "SC-1", "Rate limiting")],
  settings: {},
  cli: {
    claude: { auth: "signed_out", turns: [{ lines: [claude.init(), claude.text("Looking at the item."), claude.result(IMPLEMENTED)] }] },
  },
  steps: [
    { do: "start" },
    { do: "advance", ms: 1000 },
    { do: "invoke", channel: "runtime:status", payload: { provider: "claude", executablePath: "$FAKE_CLAUDE" } },
    { do: "invoke", channel: "runtime:startSignIn", payload: { provider: "claude", executablePath: "$FAKE_CLAUDE" } },
    { do: "invoke", channel: "runtime:submitSignInCode", payload: { sessionId: "$answer:sessionId", code: " SCENARIO-CODE " } },
    { do: "advance", ms: 1000 },
    { do: "invoke", channel: "runtime:status", payload: { provider: "claude", executablePath: "$FAKE_CLAUDE" } },
    { do: "release", cli: "claude#2", n: 3 },
    { do: "advance", ms: 1000 },
  ],
};
