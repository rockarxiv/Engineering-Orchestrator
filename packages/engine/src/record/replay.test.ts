/**
 * The native engine's recordings, replayed through the TypeScript (W7b, rust/CORE.md).
 *
 * `rust/eo-engine/tests/replay.rs` holds the Rust to `rust/eo-engine/recordings/`; this holds
 * the TypeScript to the same files, answering every callback from the same tables. Both sides
 * pass only while the recordings are still what the TypeScript does — a change to scheduler,
 * context or pipeline validation that moves an answer fails here until it is recorded again
 * (`pnpm --filter @eo/engine record:native`) and the Rust is brought to the new recording.
 */
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { brotliDecompressSync } from "node:zlib";
import { describe, expect, it } from "vitest";
import * as context from "../context.js";
import * as entryRules from "../entryRules.js";
import * as pipelineValidation from "../pipelineValidation.js";
import * as scheduler from "../scheduler.js";
import * as stepBrief from "../stepBrief.js";
import { decode, encode, PARAMETERS, sameJson, TableAnswers, type Json, type Recording } from "./codec.record.js";

const RECORDINGS = join(dirname(fileURLToPath(import.meta.url)), "../../../../rust/eo-engine/recordings");

const FUNCTIONS: Record<string, (...args: never[]) => unknown> = {
  tick: scheduler.tick,
  dispatchBlocker: scheduler.dispatchBlocker,
  dispatchBlockers: scheduler.dispatchBlockers,
  hasDispatchableItem: scheduler.hasDispatchableItem,
  touchesHold: scheduler.touchesHold,
  touchesHolds: scheduler.touchesHolds,
  touchesHoldsOver: scheduler.touchesHoldsOver,
  assembleContext: context.assembleContext,
  assembleFollowUpContext: context.assembleFollowUpContext,
  assembleSeedContext: context.assembleSeedContext,
  validatePipeline: pipelineValidation.validatePipeline,
  webhookReach: pipelineValidation.webhookReach,
  outsideReachByStep: pipelineValidation.outsideReachByStep,
  entryRuleProblems: entryRules.entryRuleProblems,
  briefProblems: stepBrief.briefProblems,
};

function recordings(family: string): Recording[] {
  const text = brotliDecompressSync(readFileSync(join(RECORDINGS, `${family}.jsonl.br`))).toString("utf8");
  return text
    .split("\n")
    .filter((line) => line !== "")
    .map((line) => JSON.parse(line) as Recording);
}

/** Replays one call: the function with table-answered callbacks, and what came back, encoded. */
function replay(recording: Recording, answers: TableAnswers): Json {
  const run = FUNCTIONS[recording.fn];
  if (run === undefined) throw new Error(`no function ${recording.fn}`);
  const parameters = PARAMETERS[recording.fn] ?? [];
  const args = (recording.input as Json[]).map((arg, index) =>
    decode(arg, (_name, path) => (...asked: unknown[]) => answers.answer(path, encode(asked)), parameters[index] ?? String(index)),
  );
  const result = (run as (...args: unknown[]) => unknown)(...args);
  if (recording.session === undefined) return encode(result);
  const holds = result as { holdOf(item: unknown): unknown; claim(item: unknown): void };
  return recording.session.map(([method, argument]) => {
    if (method === "holdOf") return encode(holds.holdOf(decode(argument)));
    holds.claim(decode(argument));
    return null;
  });
}

function expected(recording: Recording): Json {
  return recording.session === undefined ? (recording.output ?? null) : recording.session.map(([, , result]) => result);
}

/** What differs between the questions the TypeScript was asked now and those it was asked when recorded. */
function questionsDiffer(recording: Recording, answers: TableAnswers): string | null {
  for (const name of new Set([...Object.keys(recording.calls), ...Object.keys(answers.asked)])) {
    const recorded = (recording.calls[name] ?? []).map(([question]) => question);
    const asked = (answers.asked[name] ?? []).map(([question]) => question);
    if (recorded.length !== asked.length || recorded.some((question, index) => !sameJson(question, asked[index] as Json))) {
      return `${name}: recorded ${recorded.length} questions, asked ${asked.length}`;
    }
  }
  return null;
}

describe.each(["scheduler", "context", "pipeline"])("the %s recordings are still what the TypeScript does", (family) => {
  // Thousands of recorded calls in one test (the scheduler's are ~6,000), so not vitest's 5s:
  // a hosted runner took longer than that on c231f5d and 32e4570.
  it("answers every recorded call as it was recorded, asking its callbacks the same questions", { timeout: 120_000 }, () => {
    const all = recordings(family);
    expect(all.length).toBeGreaterThan(0);
    const failures: string[] = [];
    for (const recording of all) {
      const answers = new TableAnswers(recording.calls);
      let output: Json;
      try {
        output = replay(recording, answers);
      } catch (error) {
        if (recording.error === undefined) failures.push(`${recording.fn} — ${recording.case}: threw ${String(error)}`);
        continue;
      }
      if (recording.error !== undefined) failures.push(`${recording.fn} — ${recording.case}: recorded a throw, returned`);
      else if (!sameJson(output, expected(recording))) failures.push(`${recording.fn} — ${recording.case}: returned something else`);
      else {
        const differ = questionsDiffer(recording, answers);
        if (differ !== null) failures.push(`${recording.fn} — ${recording.case}: ${differ}`);
      }
    }
    expect(failures.slice(0, 10)).toEqual([]);
  });
});
