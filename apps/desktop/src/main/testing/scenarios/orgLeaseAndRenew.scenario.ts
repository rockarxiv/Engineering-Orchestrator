import { claude } from "./cli.js";
import type { Scenario } from "./format.js";
import { desktop, recordStart, SIGN_IN } from "./org.js";
import { IMPLEMENTED, START } from "./seed.js";

/**
 * A desktop in organisation mode asks, and the record decides (EO-324): the record leases the
 * story to the device with the offer, the device renews its claim on every tick while the run
 * goes on, and when the run ends it hands the record the run and the move and gives the claim
 * back; the record, not the device, writes where the item now is.
 */
export const scenario: Scenario = {
  name: "org-lease-and-renew",
  description:
    "A desktop signs in to the organisation's record and pulls the project; the record leases SC-1 to it with the offer, and the desktop's Implementer runs it. While the turn goes on, each tick renews the lease on the record. The run ends and the desktop moves its replica to Done, a person's step; the next tick sends the record the run, its events, its comment and the move, the record moves SC-1 to Done and the lease is gone, and the desktop's queue is empty.",
  liftedFrom: ["supervisor/recordDevice.test.ts", "record/sync.test.ts", "record/syncStatus.test.ts", "record/localRecord.test.ts"],
  start: START,
  seed: desktop.seed,
  sql: desktop.sql,
  settings: {},
  keyring: true,
  observe: ["dispatch_leases", "record_commands"],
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
    // Ticks while it works: each renews the claim.
    { do: "advance", ms: 10_000 },
    { do: "advance", ms: 10_000 },
    { do: "release", cli: "claude#1", n: 1 },
    { do: "advance", ms: 10_000 },
    { do: "advance", ms: 10_000 },
  ],
};
