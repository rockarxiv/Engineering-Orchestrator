import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import type { Row, Timeline } from "./format.js";
import { checkTimeline } from "./oracles.js";

/**
 * The oracles are not tautologies: each refuses a recorded timeline broken in the one way its
 * invariant forbids. apps/shell's `tests/scenarios.rs` breaks the same timelines the same ways
 * for the Rust oracles.
 */
const recordings = join(dirname(fileURLToPath(import.meta.url)), "../../../../../shell/tests/scenarios");

function recorded(name: string): Timeline {
  return JSON.parse(readFileSync(join(recordings, `${name}.expected.json`), "utf8")) as Timeline;
}

function complaints(timeline: Timeline, invariant: number): string[] {
  return checkTimeline(timeline).filter((failure) => failure.includes(`: invariant ${invariant}: `));
}

/** The first observation whose `table` delta has a change `wanted` picks, and that change's index. */
function firstChange(timeline: Timeline, table: string, wanted: (change: { before: Row; after: Row }) => boolean): [number, number] {
  for (const [index, observation] of timeline.observations.entries()) {
    const position = observation.tables[table]?.changed.findIndex(wanted) ?? -1;
    if (position >= 0) return [index, position];
  }
  throw new Error(`no change in ${table} to break`);
}

describe("the scenario oracles", () => {
  it("accept every recorded timeline they are about to be shown broken", () => {
    for (const name of ["claude-run-to-completion", "cli-crash-mid-run", "escalation-ends-run", "concurrency-one-holds-second-item", "quit-cancel-and-close"]) {
      expect(checkTimeline(recorded(name)), name).toEqual([]);
    }
  });

  it("refuse an item moved without a transition (invariant 1)", () => {
    const timeline = recorded("claude-run-to-completion");
    const [index] = firstChange(timeline, "items", (change) => change.before.step_id !== change.after.step_id);
    const transitions = timeline.observations[index]?.tables.transitions;
    if (transitions) transitions.added = [];
    expect(complaints(timeline, 1)).not.toEqual([]);
  });

  it("refuse a run event changed, or removed while its item remains (invariant 3)", () => {
    const find = (timeline: Timeline): [number, Row] => {
      for (const [index, observation] of timeline.observations.entries()) {
        const row = observation.tables.run_events?.added[0];
        if (row) return [index, row];
      }
      throw new Error("no run event");
    };
    const changed = recorded("claude-run-to-completion");
    const [index, row] = find(changed);
    changed.observations[index + 1]?.tables.run_events?.changed.push({ before: row, after: { ...row, payload: "{}" } });
    expect(complaints(changed, 3)).not.toEqual([]);

    const removed = recorded("claude-run-to-completion");
    removed.observations[index + 1]?.tables.run_events?.removed.push(row);
    expect(complaints(removed, 3)).not.toEqual([]);
  });

  it("refuse a failed run nobody was told about (invariant 8)", () => {
    const timeline = recorded("cli-crash-mid-run");
    const [index] = firstChange(timeline, "runs", (change) => change.after.status === "failed");
    for (const observation of timeline.observations.slice(0, index + 1)) if (observation.tables.comments) observation.tables.comments.added = [];
    for (const observation of timeline.observations.slice(index + 1)) if (observation.tables.runs) observation.tables.runs.added = [];
    expect(complaints(timeline, 8)).not.toEqual([]);
  });

  it("refuse a run stopped to be carried on when nothing persisted that it will be (invariant 8)", () => {
    // "Stop agents and close" ends the run with no comment: what carries the work on is the
    // forced restart persisted beside the pause. Without it the run was dropped.
    const timeline = recorded("quit-cancel-and-close");
    const [index] = firstChange(timeline, "runs", (change) => change.after.status === "cancelled");
    expect(complaints(timeline, 8)).toEqual([]);
    const settings = timeline.observations[index]?.tables.app_settings;
    if (settings) settings.added = settings.added.filter((row) => row.key !== "engine.forced-restarts");
    expect(complaints(timeline, 8)).not.toEqual([]);
  });

  it("refuse a process left alive after an escalation (invariant 9)", () => {
    const timeline = recorded("escalation-ends-run");
    const [index, position] = firstChange(timeline, "runs", (change) => change.after.status === "awaiting_input");
    const observation = timeline.observations[index];
    const run = observation?.tables.runs?.changed[position]?.after.id;
    const process = observation?.processes.find((candidate) => candidate.run === run);
    if (process) process.alive = true;
    expect(complaints(timeline, 9)).not.toEqual([]);
  });

  it("refuse two runs at once (invariant 10)", () => {
    const timeline = recorded("concurrency-one-holds-second-item");
    const index = timeline.observations.findIndex((observation) => observation.tables.runs?.added.some((run) => run.status === "running"));
    const runs = timeline.observations[index]?.tables.runs;
    const running = runs?.added.find((run) => run.status === "running");
    if (runs && running) runs.added.push({ ...running, id: "<a second run>" });
    expect(complaints(timeline, 10)).not.toEqual([]);
  });
});
