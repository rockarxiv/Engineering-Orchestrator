import type { Row, Scenario } from "./format.js";
import { PROJECT, START } from "./seed.js";

/** The job's id, and the person every job here belongs to (the local person, migration 0181's row). */
const JOB = "01900000-0000-7000-8000-0000000000b1";
const OWNER = "01a0a0af-6d78-73d8-9954-953391d30f68";

/** A pipeline whose entry is a person's step, so what a job files waits for nobody's run. */
export const intakePipeline: { table: string; rows: Row[] }[] = [
  { table: "projects", rows: [{ id: PROJECT, name: "Scenarios", key_prefix: "SC", created_at: START, updated_at: START }] },
  { table: "pipelines", rows: [{ id: "intake", name: "Intake", project_id: PROJECT, entry_step_id: "triage", created_at: START, updated_at: START }] },
  {
    table: "pipeline_steps",
    rows: [
      { id: "triage", pipeline_id: "intake", position: 0, name: "Triage", type: "user", is_terminal: 0 },
      { id: "done", pipeline_id: "intake", position: 1, name: "Done", type: "user", is_terminal: 1 },
    ],
  },
];

/**
 * A `schedule` job firing on time: every Monday at 10:00 in Berlin, which is 09:00 UTC on the
 * scenario's Monday. The launch tick and the next find nothing due; the tick just after 10:00
 * Berlin files the template, its blanks filled, on the pipeline's entry step; the tick after that
 * finds nothing more.
 */
export const scenario: Scenario = {
  name: "scheduled-job-fires",
  description: "A weekly cron job in Europe/Berlin is caught up by the minute sweep just after its 10:00 occurrence and files one item from its template on the entry step, and nothing before or after.",
  liftedFrom: ["jobs/scheduler.test.ts", "jobs/catchUp.test.ts", "schedule/cron.test.ts", "schedule/timeZone.test.ts"],
  start: START - 90_000,
  seed: [
    ...intakePipeline,
    {
      table: "jobs",
      rows: [
        {
          id: JOB,
          project_id: PROJECT,
          name: "Weekly report",
          trigger: JSON.stringify({ kind: "schedule", schedule: { kind: "cron", expression: "0 10 * * 1" }, timeZone: "Europe/Berlin", catchUpWithinMinutes: 180 }),
          pipeline_id: "intake",
          template: JSON.stringify({ type: "story", title: "{{job}} for {{date}}", body: "Filed by {{job}}." }),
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
  steps: [{ do: "start" }, { do: "advance", ms: 60_000 }, { do: "advance", ms: 60_000 }, { do: "advance", ms: 60_000 }],
};
