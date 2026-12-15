import type { Scenario } from "./format.js";
import { intakePipeline } from "./scheduledJobFires.scenario.js";
import { PROJECT, START } from "./seed.js";

const JOB = "01900000-0000-7000-8000-0000000000b4";
const OWNER = "01a0a0af-6d78-73d8-9954-953391d30f68";

/**
 * A person presses Run now half a minute before a schedule's 10:00 (Berlin) occurrence: the press
 * files an item and records an occurrence for that moment, and the sweep just after 10:00 reads
 * that occurrence as the newest, finds the 10:00 one due, and skips it because the item the press
 * filed is still open. In mixed mode the press is the backend's write and the sweep the core's:
 * the sweep's read of the newest occurrence and what it writes are one transaction.
 */
export const scenario: Scenario = {
  name: "run-now-races-sweep",
  description: "Run now files an item just before a scheduled occurrence; the next sweep sees that firing and skips the occurrence because its item is still open, telling the owner which item.",
  liftedFrom: ["jobs/fire.test.ts", "jobs/catchUp.test.ts", "ipc/jobCommands.test.ts"],
  start: START - 60_000,
  seed: [
    ...intakePipeline,
    {
      table: "jobs",
      rows: [
        {
          id: JOB,
          project_id: PROJECT,
          name: "Release checklist",
          trigger: JSON.stringify({ kind: "schedule", schedule: { kind: "daily", hour: 10, minute: 0 }, timeZone: "Europe/Berlin", catchUpWithinMinutes: 180 }),
          pipeline_id: "intake",
          template: JSON.stringify({ type: "story", title: "Release checklist", body: "Go through it." }),
          owner_id: OWNER,
          created_at: START - 60 * 60_000,
          updated_at: START - 60 * 60_000,
        },
      ],
    },
  ],
  sql: [],
  settings: {},
  cli: {},
  steps: [
    { do: "start" },
    { do: "advance", ms: 30_000 },
    { do: "invoke", channel: "jobs:runNow", payload: { jobId: JOB } },
    { do: "advance", ms: 60_000 },
    { do: "advance", ms: 60_000 },
  ],
};
