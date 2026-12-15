import type { Scenario } from "./format.js";
import { intakePipeline } from "./scheduledJobFires.scenario.js";
import { PROJECT, START } from "./seed.js";

const JOB = "01900000-0000-7000-8000-0000000000b5";
const OWNER = "01a0a0af-6d78-73d8-9954-953391d30f68";

/**
 * A webhook job capped at one item an hour filed one twenty minutes ago and has a second delivery
 * held. The sweeps inside the hour leave it held; the first sweep after the hour is up releases
 * it: the item its payload maps to, and the payload attached under an engine note.
 */
export const scenario: Scenario = {
  name: "webhook-held-released",
  description: "A webhook event held by its job's items-per-hour cap is released by the first sweep once the hour has room, filed from its payload with the payload attached to the item.",
  liftedFrom: ["jobs/webhook.test.ts", "jobs/scheduler.test.ts"],
  start: START,
  seed: [
    ...intakePipeline,
    {
      table: "jobs",
      rows: [
        {
          id: JOB,
          project_id: PROJECT,
          name: "Deploy alerts",
          trigger: JSON.stringify({
            kind: "webhook",
            path: "deploy-alerts",
            secret: "0123456789abcdef0123456789abcdef",
            mapping: { title: "/summary", body: "/detail", eventKey: "/id", spec: {} },
          }),
          pipeline_id: "intake",
          template: JSON.stringify({ type: "story", title: "Deploy alert", body: null }),
          owner_id: OWNER,
          max_items_per_hour: 1,
          created_at: START - 2 * 60 * 60_000,
          updated_at: START - 2 * 60 * 60_000,
        },
      ],
    },
    {
      table: "job_occurrences",
      rows: [{ id: "01900000-0000-7000-8000-000000000101", job_id: JOB, due_at: START - 20 * 60_000, fired_at: START - 20 * 60_000, status: "fired" }],
    },
    {
      table: "job_events",
      rows: [
        {
          id: "01900000-0000-7000-8000-000000000201",
          job_id: JOB,
          received_at: START - 10 * 60_000,
          event_key: "deploy-42",
          payload: JSON.stringify({ id: "deploy-42", summary: "Deploy 42 failed", detail: "The canary did not come up." }),
          outcome: "held",
          reason: "This job files at most 1 items an hour, and it has filed 1 in the last hour.",
        },
      ],
    },
  ],
  sql: [],
  settings: {},
  cli: {},
  steps: [{ do: "start" }, { do: "advance", ms: 60_000 }, { do: "sleep", ms: 40 * 60_000 }, { do: "advance", ms: 60_000 }, { do: "advance", ms: 60_000 }],
};
