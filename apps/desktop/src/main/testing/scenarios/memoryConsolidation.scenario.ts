import { claude } from "./cli.js";
import type { Scenario } from "./format.js";
import { deliveryProject, PROJECT, START, SYSTEM } from "./seed.js";

const project = deliveryProject("claude");
const DAY = 24 * 60 * 60 * 1000;
const SCOPE = { kind: "project", id: PROJECT };

const ENTRY = (n: number): string => `01900000-0000-7000-8000-0000000000f${n}`;
const CONSOLIDATION = (n: number): string => `01900000-0000-7000-8000-0000000000e${n}`;

const memory = (n: number, body: string, createdAt: number, person = false) => ({
  id: ENTRY(n),
  scope_kind: "project",
  scope_id: PROJECT,
  body,
  source_kind: person ? "person" : "run",
  source_person_id: null,
  source_run_id: null,
  source_item_id: null,
  created_at: createdAt,
  updated_at: createdAt,
  project_id: PROJECT,
});

/**
 * Memory consolidation (EO-480, EO-574, EO-577, EO-589, EO-913) on the core's clock: a person's
 * consolidation that gave way to pipeline work is taken up again by the consolidator's own look
 * once its minute's wait is over — the word-for-word duplicate folded without a model, then one
 * `memory_consolidate` side call on the System agent's backend holding the global slot alone
 * (invariant 10), its answer applied with the rewrite whose reason does not hold dropped, and the
 * skill proposal call after it — and a person's Consolidate now refused while EO is paused, told
 * one is already running, and started at once when the pipeline is idle.
 */
export const scenario: Scenario = {
  name: "memory-consolidation",
  description:
    "EO starts paused, and Consolidate now on the project's memory is refused as paused. Resumed, the consolidation that gave way to pipeline work a moment before EO started is taken up at the consolidator's next look, a minute in: the entry repeated word for word is retired without a model, and one memory_consolidate side call on the System agent's backend retires a stale entry and dates a relative one, its rewrite without a repository file dropped; asked again meanwhile, Consolidate now says one is running. A skill proposal call follows, proposing none. Asked once more, Consolidate now starts a consolidation of the whole scope at once, which changes nothing.",
  liftedFrom: ["memory/consolidator.test.ts", "memory/consolidation.test.ts", "ipc/memoryCommands.test.ts"],
  start: START,
  seed: [
    ...project.seed,
    {
      table: "memories",
      rows: [
        memory(1, "Run `pnpm install` before the integration tests.", START - 3 * DAY),
        memory(2, "Run `pnpm install` before the integration tests.", START - 2 * DAY),
        memory(3, "Yesterday the build broke on CI; it was fixed by pinning node 22.", START - 2 * DAY),
        memory(4, "Deploys go out on Tuesdays.", START - 2 * DAY, true),
        memory(5, "Rate limits are counted per key in UTC minutes.", START - DAY),
      ],
    },
    {
      table: "memory_consolidations",
      rows: [
        { id: CONSOLIDATION(1), scope_kind: "project", scope_id: PROJECT, trigger: "schedule", status: "succeeded", started_at: START - 2 * 60 * 60 * 1000, finished_at: START - 2 * 60 * 60 * 1000 + 1000, retired_ids: "[]", written_ids: "[]", slot_held_ms: 900, completes_run: 1 },
        {
          id: CONSOLIDATION(2),
          scope_kind: "project",
          scope_id: PROJECT,
          trigger: "manual",
          status: "failed",
          started_at: START - 60_000,
          finished_at: START - 30_000,
          retired_ids: "[]",
          written_ids: "[]",
          failure_reason: "deferred",
          note: "Pipeline work was waiting for the global slot when this part of the consolidation was to start, so it gave way and changed nothing; anything before it stays applied. It is taken up again once nothing is waiting to be dispatched and no run is going.",
          slot_held_ms: 0,
        },
      ],
    },
  ],
  sql: [...project.sql, `UPDATE agents SET provider = 'claude', enabled = 1, config = json_set(config, '$.executablePath', '$FAKE_CLAUDE') WHERE id = '${SYSTEM}'`],
  // Paused at first: with a managed runtime installed EO reads its plan usage at start-up, on a
  // CLI of its own, and that read is left to finish before the person resumes.
  settings: { "engine.paused": true },
  observe: ["memories", "memory_consolidations", "side_calls"],
  // A consolidation's side calls run on the runtime EO resolved for Claude.
  managedRuntimes: ["claude"],
  cli: {
    claude: {
      turns: [
        // The batch: the stale entry retired, the relative date made absolute, and a rewrite
        // whose reason does not hold.
        {
          lines: [
            claude.init([]),
            claude.result({
              retire: [{ id: ENTRY(5), reason: "Derivable from the code." }],
              merge: [],
              rewrite: [
                { id: ENTRY(3), body: "2026-10-30 the build broke on CI; it was fixed by pinning node 22.", reason: "relative_date", contradictsRepositoryFile: false },
                { id: ENTRY(2), body: "Run the install first.", reason: "repository_file", contradictsRepositoryFile: false },
              ],
            }),
          ],
        },
        // The skill proposal call after it.
        { lines: [claude.init([]), claude.result({ skills: [] })] },
        // A person's consolidation of the whole scope, which changes nothing.
        { lines: [claude.init([]), claude.result({ retire: [], merge: [], rewrite: [] })] },
        { lines: [claude.init([]), claude.result({ skills: [] })] },
      ],
    },
  },
  steps: [
    { do: "start" },
    { do: "advance", ms: 1000 },
    { do: "invoke", channel: "memory:consolidateNow", payload: { scope: SCOPE } },
    { do: "invoke", channel: "engine:resume" },
    { do: "advance", ms: 1000 },
    { do: "invoke", channel: "memory:consolidations", payload: { scope: SCOPE } },
    // The consolidator's look, a minute after it started: the deferred one is due again.
    { do: "advance", ms: 60_000 },
    { do: "invoke", channel: "memory:consolidations", payload: { scope: SCOPE } },
    { do: "invoke", channel: "memory:consolidateNow", payload: { scope: SCOPE } },
    { do: "release", cli: "claude#2", n: 2 },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#3", n: 2 },
    { do: "advance", ms: 1000 },
    { do: "invoke", channel: "memory:consolidations", payload: { scope: SCOPE } },
    { do: "invoke", channel: "memory:consolidateNow", payload: { scope: SCOPE } },
    { do: "release", cli: "claude#4", n: 2 },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#5", n: 2 },
    { do: "advance", ms: 1000 },
    { do: "invoke", channel: "memory:consolidations", payload: { scope: SCOPE } },
  ],
};
