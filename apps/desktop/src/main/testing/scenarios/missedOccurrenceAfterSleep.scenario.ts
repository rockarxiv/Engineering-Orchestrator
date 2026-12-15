import type { Scenario } from "./format.js";
import { intakePipeline } from "./scheduledJobFires.scenario.js";
import { PROJECT, START } from "./seed.js";

const JOB = "01900000-0000-7000-8000-0000000000b2";
const OWNER = "01a0a0af-6d78-73d8-9954-953391d30f68";

/**
 * The machine sleeps across a daily job's 10:00 (Berlin) and wakes three hours later: the first
 * sweep after the wake judges the occurrence against the wall clock, finds it past its hour of
 * grace, records it skipped and offers the owner "Run it now" — nothing is filed.
 */
export const scenario: Scenario = {
  name: "missed-occurrence-after-sleep",
  description: "A daily job's 10:00 occurrence passes while the machine sleeps; the first sweep after the wake skips it out loud, beyond its hour of grace, with a message offering to run it now.",
  liftedFrom: ["jobs/catchUp.test.ts", "jobs/scheduler.test.ts", "jobs/answer.test.ts"],
  start: START - 120_000,
  seed: [
    ...intakePipeline,
    {
      table: "jobs",
      rows: [
        {
          id: JOB,
          project_id: PROJECT,
          name: "Daily standup notes",
          trigger: JSON.stringify({ kind: "schedule", schedule: { kind: "daily", hour: 10, minute: 0 }, timeZone: "Europe/Berlin", catchUpWithinMinutes: 60 }),
          pipeline_id: "intake",
          template: JSON.stringify({ type: "story", title: "Standup notes", body: null }),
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
    { do: "advance", ms: 60_000 },
    { do: "sleep", ms: 3 * 60 * 60_000 },
    { do: "wake" },
    { do: "advance", ms: 60_000 },
    { do: "advance", ms: 60_000 },
  ],
};
