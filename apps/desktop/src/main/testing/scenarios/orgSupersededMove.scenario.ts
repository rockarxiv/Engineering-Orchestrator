import { claude } from "./cli.js";
import type { Scenario } from "./format.js";
import { desktopSide, recordStart, SIGN_IN } from "./org.js";
import { IMPLEMENTED, ITEM, START } from "./seed.js";

/**
 * One writer of where an item is (invariant 1, EO-324): while a desktop's run holds SC-1, somebody
 * moves it on the record; when the run ends, the desktop's move is a command the record checks
 * against where the item is now, and refuses as superseded, so the person's move stands on the
 * record and the desktop's replica comes back to it.
 */
/** Delivery as it is: the desktop's run moves SC-1 on to Review, where the operator did not. */
const desktop = desktopSide({ delivery: true });

export const scenario: Scenario = {
  name: "org-superseded-move",
  description:
    "While the desktop's Implementer works on SC-1 under the record's lease, the organisation's operator moves SC-1 to Done on the record, cancelling the run there. The turn has its result on the desktop before it hears of that, so the desktop moves its replica to Review and sends the run, its comment and the move. The record takes the run and the comment and refuses the move as superseded: SC-1 stays on Done. On its next pull the desktop's replica comes back to Done, with an escalation saying the move was superseded and the record's note of the cancellation.",
  liftedFrom: ["record/sync.test.ts", "record/runCommand.test.ts", "record/keepOrMove.test.ts", "supervisor/recordDevice.test.ts"],
  start: START,
  seed: desktop.seed,
  sql: desktop.sql,
  settings: {},
  keyring: true,
  observe: ["dispatch_leases", "record_commands", "record_pending"],
  cli: { claude: { turns: [{ lines: [claude.init(), claude.text("Halfway there."), claude.result(IMPLEMENTED)] }] } },
  steps: [
    { do: "start" },
    recordStart({ delivery: true }),
    SIGN_IN,
    // The first tick after the sign-in: the project pulled, SC-1 offered and leased, and the
    // Implementer started.
    { do: "advance", ms: 1_000 },
    { do: "advance", ms: 4_000 },
    { do: "release", cli: "claude#1", n: 2 },
    // The operator, on the record: a person's move there wins over the agent at work.
    { do: "recordServer", action: "invoke", channel: "items:move", payload: { itemId: ITEM, toStepId: "ready_to_merge", cancelActiveRun: true } },
    { do: "release", cli: "claude#1", n: 1 },
    { do: "advance", ms: 10_000 },
    { do: "advance", ms: 10_000 },
  ],
};
