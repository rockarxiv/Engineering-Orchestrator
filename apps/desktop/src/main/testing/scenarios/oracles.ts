import type { Observation, Row, Timeline } from "./format.js";

/**
 * The oracles that run on every observation of every scenario (rust/CORE.md §3.5), over a
 * recorded timeline alone, so apps/shell's `tests/scenarios.rs` can run the same checks, line
 * for line, on any timeline the Rust core records.
 *
 * Each rebuilds the observed tables from the deltas and checks one invariant of CLAUDE.md:
 *
 * - **1, the engine owns transitions:** an item's `step_id` changes only with a new
 *   `transitions` row for that item, to that step, in the same observation.
 * - **3, `run_events` is append-only:** no row is changed, and none is removed except with its
 *   item (KAN-30). Rows of a run are numbered without gaps.
 * - **8, every guard ends in a comment or a message:** a run that ends other than in success,
 *   on an item that did not move, leaves a comment on the item or a message made since the run
 *   started, or another run on the item carries the work on, or EO has persisted that it will
 *   (`promisedRestart`); a run that ends awaiting input leaves an open mention on the item.
 * - **9, escalation ends the run:** no process started for a run awaiting input is alive.
 * - **10, concurrency 1:** at most one run is `running` outside the system agent's.
 */

type Tables = Map<string, Map<string, Row>>;

function keyOf(row: Row, columns: readonly string[]): string {
  return JSON.stringify(columns.map((column) => row[column] ?? null));
}

function rows(tables: Tables, table: string): Row[] {
  return [...(tables.get(table)?.values() ?? [])];
}

const CONCURRENCY = 1;
const ENDED_UNWELL = new Set(["failed", "cancelled", "orphaned"]);

export function checkTimeline(timeline: Timeline): string[] {
  const failures: string[] = [];
  const tables: Tables = new Map(Object.keys(timeline.keys).map((table) => [table, new Map<string, Row>()]));
  for (const observation of timeline.observations) {
    const said = (invariant: number, what: string): void => {
      failures.push(`step ${observation.step}: invariant ${invariant}: ${what}`);
    };
    const previous: Tables = new Map([...tables].map(([table, contents]) => [table, new Map(contents)]));
    apply(tables, timeline.keys, observation);
    invariant1(observation, said);
    invariant3(observation, previous, tables, said);
    invariant8(observation, tables, said);
    invariant9(observation, tables, said);
    invariant10(tables, said);
  }
  return failures;
}

function apply(tables: Tables, keys: Record<string, string[]>, observation: Observation): void {
  for (const [table, change] of Object.entries(observation.tables)) {
    const columns = keys[table] ?? ["id"];
    const contents = tables.get(table) ?? new Map<string, Row>();
    tables.set(table, contents);
    for (const row of change.removed) contents.delete(keyOf(row, columns));
    for (const { after } of change.changed) contents.set(keyOf(after, columns), after);
    for (const row of change.added) contents.set(keyOf(row, columns), row);
  }
}

type Said = (invariant: number, what: string) => void;

function invariant1(observation: Observation, said: Said): void {
  const moves = observation.tables.transitions?.added ?? [];
  for (const { before, after } of observation.tables.items?.changed ?? []) {
    if (before.step_id === after.step_id) continue;
    const moved = moves.some((transition) => transition.item_id === after.id && transition.to_step_id === after.step_id);
    if (!moved) said(1, `item ${String(after.id)} moved ${String(before.step_id)} → ${String(after.step_id)} with no transition recorded`);
  }
}

function invariant3(observation: Observation, previous: Tables, tables: Tables, said: Said): void {
  const change = observation.tables.run_events;
  if (!change) return;
  for (const { before } of change.changed) said(3, `run_events row ${String(before.run_id)}/${String(before.seq)} was changed`);
  const runsBefore = new Map(rows(previous, "runs").map((run) => [run.id, run]));
  const itemsNow = new Set(rows(tables, "items").map((item) => item.id));
  for (const row of change.removed) {
    const run = runsBefore.get(row.run_id);
    if (run === undefined || itemsNow.has(run.item_id)) said(3, `run_events row ${String(row.run_id)}/${String(row.seq)} was removed while its item remains`);
  }
  const seqs = new Map<string, number[]>();
  for (const row of rows(tables, "run_events")) seqs.set(String(row.run_id), [...(seqs.get(String(row.run_id)) ?? []), Number(row.seq)]);
  for (const [run, numbers] of seqs) {
    const sorted = [...numbers].sort((a, b) => a - b);
    if (sorted.some((seq, index) => index > 0 && seq !== (sorted[index - 1] as number) + 1)) said(3, `run ${String(run)}'s events are not numbered without gaps: ${sorted.join(",")}`);
  }
}

function invariant8(observation: Observation, tables: Tables, said: Said): void {
  const moved = new Set((observation.tables.transitions?.added ?? []).map((transition) => transition.item_id));
  const comments = rows(tables, "comments");
  const messages = rows(tables, "messages");
  const mentions = rows(tables, "comment_mentions");
  const runs = rows(tables, "runs");
  const settings = rows(tables, "app_settings");
  for (const { before, after } of observation.tables.runs?.changed ?? []) {
    if (before.status === after.status) continue;
    const since = Number(after.started_at ?? after.created_at ?? 0);
    if (after.status === "awaiting_input") {
      const asked = comments.some(
        (comment) => comment.item_id === after.item_id && mentions.some((mention) => mention.comment_id === comment.id && mention.status === "open"),
      );
      if (!asked) said(8, `run ${String(after.id)} is awaiting input with no open mention on its item`);
      continue;
    }
    if (!ENDED_UNWELL.has(String(after.status)) || moved.has(after.item_id)) continue;
    const told =
      comments.some((comment) => comment.item_id === after.item_id && Number(comment.created_at) >= since) ||
      messages.some((message) => Number(message.created_at) >= since);
    // Work carried on is not work dropped: a run reconciliation continues in its thread ends
    // `cancelled` beside the run that continues it.
    const carriedOn = runs.some((run) => run.id !== after.id && run.item_id === after.item_id && Number(run.started_at ?? -1) >= since && !ENDED_UNWELL.has(String(run.status)));
    if (!told && !carriedOn && !promisedRestart(settings, after.id)) said(8, `run ${String(after.id)} ended ${String(after.status)} and nothing was said on its item or in a message`);
  }
}

/**
 * Whether a stopped run is promised a continuation EO has persisted: named in
 * `engine.forced-restarts` (supervisor/runSupervisor.ts, `persistForcedRestart`).
 *
 * "Stop agents and close" (shutdownCoordinator.ts) persists EO's pause and then cancels each run
 * with the intent to carry it on, writing that intent before the run's row ends; a backend that
 * did not come back from a sleep is stopped the same way. Nothing is said on the item, because
 * nothing about the work has changed: the person chose the stop in a question that told them EO
 * stays paused and each agent carries on where it left off, and the intent is what
 * `restartForcedRuns` reads to carry the run on in its own thread once EO runs again. Work
 * persisted to be carried on is not work dropped (invariant 8), as a run carried on at once is
 * not; and a cancellation that writes no intent is still refused.
 */
function promisedRestart(settings: Row[], runId: Row[string] | undefined): boolean {
  if (typeof runId !== "string") return false;
  const value = settings.find((setting) => setting.key === "engine.forced-restarts")?.value;
  if (typeof value !== "string") return false;
  let intents: unknown;
  try {
    intents = JSON.parse(value);
  } catch {
    return false;
  }
  return Array.isArray(intents) && intents.some((intent) => typeof intent === "object" && intent !== null && (intent as { cancelledRunId?: unknown }).cancelledRunId === runId);
}

function invariant9(observation: Observation, tables: Tables, said: Said): void {
  const waiting = new Set(rows(tables, "runs").filter((run) => run.status === "awaiting_input").map((run) => run.id));
  for (const process of observation.processes) {
    if (process.alive && process.run !== null && waiting.has(process.run)) said(9, `${process.name} is still alive while its run ${process.run} awaits input`);
  }
}

function invariant10(tables: Tables, said: Said): void {
  const system = new Set(rows(tables, "agents").filter((agent) => agent.role === "system").map((agent) => agent.id));
  const active = rows(tables, "runs").filter((run) => run.status === "running" && !system.has(run.agent_id));
  if (active.length > CONCURRENCY) said(10, `${active.length} runs are running at once: ${active.map((run) => String(run.id)).join(", ")}`);
}
