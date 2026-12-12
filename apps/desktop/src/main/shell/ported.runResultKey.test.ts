import type { Item, Run, Uuid } from "@eo/core";
import { sql } from "drizzle-orm";
import { describe, it, vi } from "vitest";
import { saveActionDefinition } from "../db/repos/actionDefinitionsRepo.js";
import { createAgent, listAgents } from "../db/repos/agentsRepo.js";
import { createRun, updateRun } from "../db/repos/runsRepo.js";
import { createTestItem, openMigratedTestDb } from "../db/testHelpers.js";
import { packRunResultKey } from "../engine.js";
import { moduleItemReader } from "../modules/moduleItemRead.js";
import { holdTo } from "../testing/portedRecorder.js";

/**
 * Which declared result a finished run produced, as a module reads it (EO-710): `ctx.runs()`'s
 * `resultKey`, from `moduleItemReader(db, { resultKey: createRunResultKey(db) })`, the developer
 * pack's reading of the actions it claims (a review's verdict, a plan's response, an intake's
 * classification, its own builtins' keys) and the key a run reported everywhere else. Recorded for
 * rust/W8.md LE-2, where the pack in Rust reads it (`Pack::run_result_key`) for `ctx.runs()` and
 * for `ctx.run.cameFrom.result` alike; `apps/shell/tests/ported/run_result_key.rs` replays every
 * item's runs through the core's `StoreReads`.
 */

const { next } = vi.hoisted(() => {
  let counter = 0;
  return { next: () => `01900000-0000-7000-8000-${(++counter).toString(16).padStart(12, "0")}` };
});
vi.mock("@eo/core", async (importOriginal) => ({ ...(await importOriginal<typeof import("@eo/core")>()), uuidv7: () => next() }));

const NOW = 1_767_225_600_000;

/** The tables the readings read, with every row each holds. */
const TABLES = ["projects", "item_types", "agents", "pipelines", "pipeline_steps", "step_routes", "items", "item_extensions", "runs", "run_events", "transitions", "action_definitions", "action_settings"];

/**
 * The recording made the same on every run: what the migrations stamp from SQLite's own clock
 * (seeded item types' ids, the times they were made) is renamed, the same everywhere it appears.
 */
function settled(recorded: unknown): unknown {
  let text = JSON.stringify(recorded);
  const ids = new Map<string, string>();
  text = text.replace(/\b01[0-9a-f]{6}-[0-9a-f]{4}-7[0-9a-f]{3}-[0-9a-f]{4}-[0-9a-f]{12}\b/g, (id) => {
    if (id.startsWith("01900000-")) return id;
    if (!ids.has(id)) ids.set(id, `0190eeee-0000-7000-8000-${(ids.size + 1).toString(16).padStart(12, "0")}`);
    return ids.get(id)!;
  });
  text = text.replace(/:(\d{13})\b/g, (whole, at: string) => (Number(at) > NOW + 30 * 86_400_000 ? `:${NOW - 86_400_000}` : whole));
  return JSON.parse(text);
}

describe("a run's result key as a module reads it, recorded for the core (rust/W8.md LE-2)", () => {
  it("records ctx.runs() for every item, each run read by the developer pack or as it reported", async () => {
    vi.useFakeTimers({ toFake: ["Date"], now: NOW });
    const { db } = openMigratedTestDb();
    const agents = listAgents(db);
    const agentOf = (role: string) => agents.find((agent) => agent.role === role && agent.archivedAt === null)!;
    const implementer = agentOf("implementer");
    const reviewer = agentOf("reviewer");
    // A role's own `review` (EO-422): the pack's meaning of the word is not in force for it.
    const checker = createAgent(db, { name: "Checker", role: "qa", provider: "claude", instructions: "Check it." });
    const defined = saveActionDefinition(db, {
      role: "qa",
      action: "review",
      description: "Say whether it passes.",
      results: [
        { key: "passed", label: "Passes", meaning: "Everything checked works." },
        { key: "failed", label: "Fails", meaning: "Something checked does not." },
      ],
      fields: { type: "object", properties: { notes: { type: "string" } } },
    });
    if (!defined.ok) throw new Error(defined.problems.join(" "));

    const story = createTestItem(db, { type: "story", title: "Review me", stepId: "review" });
    const feature = createTestItem(db, { type: "feature", title: "Plan me", stepId: "review" });
    const preview = createTestItem(db, { type: "story", title: "A preview", stepId: "review", previewAt: NOW - 1_000 });
    const quiet = createTestItem(db, { type: "story", title: "Never run", stepId: "review" });

    let at = NOW - 100_000;
    const ran = (item: Item, agentId: Uuid | null, action: string, result: unknown, stepId: string | null = null): Run => {
      const run = createRun(db, { itemId: item.id, agentId, action, ...(stepId === null ? {} : { stepId }) });
      at += 1_000;
      updateRun(db, run.id, { status: "succeeded", startedAt: at, endedAt: at + 500, ...(result === undefined ? {} : { result: result as never }) });
      return run;
    };
    const answered = (parsed: unknown) => ({ raw: parsed, parsed });

    ran(story, reviewer.id, "review", answered({ verdict: "reject", feedback: "Not yet.", memoryUsed: [] }));
    ran(story, reviewer.id, "review", answered({ verdict: "approve", feedback: "Good.", memoryUsed: [] }));
    ran(story, reviewer.id, "review", answered({ verdict: "needs_user_input", feedback: "Which way?", memoryUsed: [] }));
    ran(story, reviewer.id, "review", answered({ verdict: "maybe" }));
    ran(story, checker.id, "review", answered({ result: "passed", summary: "It works." }));
    ran(story, null, "open_pull_request", answered({ result: "opened" }));
    ran(story, null, "open_pull_request", answered({ opened: true }));
    ran(story, null, "wait_until", answered({ result: "elapsed" }));
    ran(story, implementer.id, "implement", answered({ summary: "Done." }), "review");
    ran(story, implementer.id, "implement", answered({ result: "built" }));
    ran(story, implementer.id, "plan_comment_response", answered({ plan: [] }));
    ran(story, reviewer.id, "review_plan", answered({ verdict: "approve", feedback: "Fine.", memoryUsed: [] }));
    ran(story, reviewer.id, "review_plan", answered({ verdict: "reject", feedback: "No.", memoryUsed: [] }));
    ran(story, implementer.id, "intake", answered({ type: "story", title: "A story" }));
    ran(story, implementer.id, "intake", answered({ type: "feature", title: "A feature" }));
    ran(story, implementer.id, "intake", answered({ title: "No type" }));
    ran(story, implementer.id, "interpret", answered({ result: "reply" }));
    ran(story, implementer.id, "assist", answered({ result: "chat" }));
    ran(story, implementer.id, "respond", answered({ result: "said" }));
    ran(story, implementer.id, "sort", answered({ result: "sorted" }));
    ran(story, implementer.id, "sort", { result: "unwrapped" });
    ran(story, implementer.id, "sort", answered("a sentence"));
    ran(story, implementer.id, "review", undefined);
    ran(feature, reviewer.id, "refine", answered({ children: [] }));
    ran(story, implementer.id, "refine", answered({ result: "clarified" }));
    ran(preview, reviewer.id, "review", answered({ verdict: "approve", feedback: "Shown.", memoryUsed: [] }));

    const reader = moduleItemReader(db, { resultKey: packRunResultKey(db) });
    const items = [story, feature, preview, quiet].map((item) => ({ key: item.key, runs: reader.runs(item.key) }));
    items.push({ key: "NOPE-1", runs: reader.runs("NOPE-1") });

    const tables = Object.fromEntries(TABLES.map((table) => [table, db.all(sql.raw(`SELECT * FROM "${table}" ORDER BY rowid`))]));
    holdTo("ported-run-result-key.json", settled({ now: NOW, tables, items }));
    vi.useRealTimers();
  });
});
