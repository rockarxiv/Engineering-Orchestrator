import { claude } from "./cli.js";
import type { Scenario } from "./format.js";
import { desktop, recordStart, SIGN_IN } from "./org.js";
import { IMPLEMENTED, START } from "./seed.js";

/**
 * Offline means finish the run you hold, never keep scheduling locally (EO-324): a desktop whose
 * record goes away mid-run finishes the run it holds, keeps what it did in its outbound queue in
 * the order it did it, is offered nothing while the record cannot be reached, and hands the queue
 * over, in order, once it can.
 */
export const scenario: Scenario = {
  name: "org-offline-queue",
  description:
    "The record leases SC-1 to the desktop and its Implementer starts. The network to the record goes mid-turn; the run still finishes on the desktop, which moves SC-1 to Done on its replica and queues the comment and the move for the record, each send failing and counted, while the record still has SC-1 on To Do and the desktop says it is offline. The network comes back; the next tick hands the record the queue in order, the record moves SC-1 to Done, the queue empties and the desktop is online again.",
  liftedFrom: ["record/sync.test.ts", "record/syncStatus.test.ts", "supervisor/recordDevice.test.ts", "record/runCommand.test.ts"],
  start: START,
  seed: desktop.seed,
  sql: desktop.sql,
  settings: {},
  keyring: true,
  observe: ["dispatch_leases", "record_commands", "record_pending"],
  cli: { claude: { turns: [{ lines: [claude.init(), claude.text("Halfway there."), claude.result(IMPLEMENTED)] }] } },
  steps: [
    { do: "start" },
    recordStart(),
    SIGN_IN,
    // The first tick after the sign-in: the project pulled, SC-1 offered and leased, and the
    // Implementer started.
    { do: "advance", ms: 1_000 },
    { do: "advance", ms: 4_000 },
    { do: "release", cli: "claude#1", n: 2 },
    { do: "advance", ms: 10_000 },
    // The network to the record goes; the turn finishes all the same.
    { do: "recordServer", action: "unreachable" },
    // A tick that cannot reach it: the desktop says it is offline.
    { do: "advance", ms: 5_000 },
    { do: "release", cli: "claude#1", n: 1 },
    { do: "advance", ms: 10_000 },
    { do: "advance", ms: 10_000 },
    // And comes back.
    { do: "recordServer", action: "reachable" },
    { do: "advance", ms: 10_000 },
    { do: "advance", ms: 10_000 },
  ],
};
