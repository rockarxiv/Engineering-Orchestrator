import { claude } from "./cli.js";
import type { Scenario } from "./format.js";
import { desktop, recordStart, SIGN_IN } from "./org.js";
import { IMPLEMENTED, START } from "./seed.js";

/**
 * Where a run's lines stand on the record (EO-618): each line keeps the time the device wrote it,
 * and is placed on the record's transcript feed by when it arrived there, so lines a device could
 * not send for a while land after a reader's cursor rather than behind it.
 */
export const scenario: Scenario = {
  name: "org-arrival",
  description:
    "The desktop's Implementer works on SC-1 under the record's lease, and its first lines reach the record at the next tick, arriving then. The network to the record goes while the agent says two more things; those lines wait on the desktop. When the network is back, the next tick sends them: on the record they keep the time they were written and arrive at the moment they got there, 45 seconds later; the lease, unrenewed while the network was gone, still holds inside its five minutes. The run then finishes, its lease is given back, and its last lines arrive in turn.",
  liftedFrom: ["record/sync.test.ts", "record/watchSync.test.ts", "record/memory.test.ts", "supervisor/recordDevice.test.ts"],
  start: START,
  seed: desktop.seed,
  sql: desktop.sql,
  settings: {},
  keyring: true,
  observe: ["dispatch_leases", "record_commands"],
  cli: {
    claude: {
      turns: [
        { lines: [claude.init(), claude.text("Reading the gateway."), claude.text("The limiter goes in the middleware.", "msg_2"), claude.text("Counting per key.", "msg_3"), claude.result(IMPLEMENTED)] },
        { lines: [claude.init()] },
      ],
    },
  },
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
    { do: "recordServer", action: "unreachable" },
    { do: "release", cli: "claude#1", n: 2 },
    { do: "advance", ms: 10_000 },
    { do: "advance", ms: 10_000 },
    { do: "advance", ms: 10_000 },
    { do: "advance", ms: 10_000 },
    { do: "recordServer", action: "reachable" },
    { do: "advance", ms: 10_000 },
    { do: "release", cli: "claude#1", n: 1 },
    { do: "advance", ms: 10_000 },
  ],
};
