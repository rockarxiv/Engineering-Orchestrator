import type { Scenario } from "./format.js";
import { intakePipeline } from "./scheduledJobFires.scenario.js";
import { PROJECT, START } from "./seed.js";

const JOB = "01900000-0000-7000-8000-0000000000b6";
const MODULE = "01900000-0000-7000-8000-0000000000e6";
const OWNER = "01a0a0af-6d78-73d8-9954-953391d30f68";

/** A tiny watch module: one finding, the same every time it is asked. */
const CODE = `export default async function run() {
  return { ok: true, result: "waiting", detail: "One pull request needs a review.", findings: [{ key: "pr-7", title: "Review pull request #7", body: "Opened by the release bot." }] };
}`;

const MANIFEST = {
  name: "Pull request watch",
  description: "Finds pull requests waiting for a review.",
  inputs: {},
  needs: { bin: [], env: [], network: false, item: false, comment: false, attach: false, create: false },
  results: ["broken"],
  watch: true,
};

/**
 * A watch job's module run in the real module host at launch: its one finding is filed on the
 * job's pipeline and windows are told; an hour later the same finding files nothing.
 */
export const scenario: Scenario = {
  name: "watch-job-files-finding",
  description: "A watch job's module, run as an intake check in the module host, reports one finding that is filed as an item; its next check an hour later finds the same key and files nothing.",
  liftedFrom: ["jobs/watch.test.ts", "modules/runModule.test.ts"],
  start: START,
  seed: [
    ...intakePipeline,
    {
      table: "modules",
      rows: [
        {
          id: MODULE,
          slug: "pull-request-watch",
          name: "Pull request watch",
          description: "Finds pull requests waiting for a review.",
          code: CODE,
          manifest: JSON.stringify(MANIFEST),
          approved_at: START - 60 * 60_000,
          created_at: START - 60 * 60_000,
          updated_at: START - 60 * 60_000,
        },
      ],
    },
    {
      table: "jobs",
      rows: [
        {
          id: JOB,
          project_id: PROJECT,
          name: "Review queue",
          trigger: JSON.stringify({ kind: "watch", moduleId: MODULE, inputs: {}, everyMinutes: 60, waitWhileOpen: false }),
          pipeline_id: "intake",
          template: JSON.stringify({ type: "story", title: "Review", body: null }),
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
  steps: [{ do: "start" }, { do: "advance", ms: 1_000 }, { do: "sleep", ms: 59 * 60_000 }, { do: "advance", ms: 60_000 }],
};
