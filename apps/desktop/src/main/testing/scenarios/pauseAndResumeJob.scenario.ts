import type { Scenario } from "./format.js";
import { intakePipeline } from "./scheduledJobFires.scenario.js";
import { PROJECT, START } from "./seed.js";

const JOB = "01900000-0000-7000-8000-0000000000b3";
const OWNER = "01a0a0af-6d78-73d8-9954-953391d30f68";

/**
 * A person pauses a daily job before its 10:00 (Berlin): the sweep records that morning's
 * occurrence as skipped and says so once. A day later they resume it, and the next morning's
 * occurrence files its item; the paused one is not caught up.
 */
export const scenario: Scenario = {
  name: "pause-and-resume-job",
  description: "A daily job paused before its occurrence is skipped and its owner told once; resumed, its next occurrence files an item and the paused one is not caught up.",
  liftedFrom: ["jobs/budget.test.ts", "jobs/catchUp.test.ts", "jobs/jobs.test.ts"],
  start: START - 120_000,
  seed: [
    ...intakePipeline,
    {
      table: "jobs",
      rows: [
        {
          id: JOB,
          project_id: PROJECT,
          name: "Inbox sweep",
          trigger: JSON.stringify({ kind: "schedule", schedule: { kind: "daily", hour: 10, minute: 0 }, timeZone: "Europe/Berlin", catchUpWithinMinutes: 180 }),
          pipeline_id: "intake",
          template: JSON.stringify({ type: "story", title: "Sweep the inbox", body: null }),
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
    { do: "invoke", channel: "jobs:pause", payload: { jobId: JOB } },
    { do: "advance", ms: 60_000 },
    { do: "advance", ms: 60_000 },
    { do: "sleep", ms: 24 * 60 * 60_000 },
    { do: "invoke", channel: "jobs:resume", payload: { jobId: JOB } },
    { do: "advance", ms: 60_000 },
    { do: "advance", ms: 60_000 },
  ],
};
