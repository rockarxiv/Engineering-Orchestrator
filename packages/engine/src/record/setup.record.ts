/**
 * The recorder for the native engine (W7b, rust/CORE.md; `rust/eo-engine`).
 *
 * A vitest setup file, run by `vitest.record.config.ts` over the engine's own
 * test suites and the edge-case corpus beside this file. It puts a recording
 * wrapper around every function the native crate ports, so each call a test
 * makes is kept: the arguments, every question each callback was asked
 * with the answer it gave, and what came back. Nothing about the tests
 * changes — the wrapped function still runs, the callbacks still answer —
 * so every assertion they make still holds the TypeScript to its contract
 * while it is being recorded.
 *
 * Each test file's calls go to `EO_NATIVE_RECORD_DIR`; `global.record.ts`
 * gathers them into the checked-in recordings once every file has run.
 */
import { writeFileSync } from "node:fs";
import { basename, join } from "node:path";
import { afterAll, expect, vi } from "vitest";
import { encode, PARAMETERS, type Calls, type Json, type Recording } from "./codec.record.js";

const outDir = process.env.EO_NATIVE_RECORD_DIR;
const recordings: Recording[] = [];


function isPlain(value: unknown): value is Record<string, unknown> {
  if (value === null || typeof value !== "object" || Array.isArray(value)) return false;
  const proto: unknown = Object.getPrototypeOf(value);
  return proto === Object.prototype || proto === null;
}

function joined(path: string, key: string): string {
  return path === "" ? key : `${path}.${key}`;
}

/**
 * The value with every callback in it replaced by one that records into
 * `calls[path]`. Only the containers on the way to a callback are copied —
 * plain objects and arrays, three levels down — so an item handed back by
 * the function is still the very object the test passed in.
 */
function instrument(value: unknown, path: string, calls: Calls, depth: number): unknown {
  if (typeof value === "function") {
    const callback = value as (...args: unknown[]) => unknown;
    const recorded = function (this: unknown, ...args: unknown[]): unknown {
      const answer = callback.apply(this, args);
      (calls[path] ??= []).push([encode(args), encode(answer)]);
      return answer;
    };
    Object.defineProperty(recorded, "name", { value: callback.name });
    return recorded;
  }
  if (depth >= 3) return value;
  if (Array.isArray(value)) {
    let copy: unknown[] | null = null;
    value.forEach((each: unknown, index) => {
      const next = instrument(each, joined(path, String(index)), calls, depth + 1);
      if (next !== each) (copy ??= [...value])[index] = next;
    });
    return copy ?? value;
  }
  if (isPlain(value)) {
    let copy: Record<string, unknown> | null = null;
    for (const [key, each] of Object.entries(value)) {
      const next = instrument(each, joined(path, key), calls, depth + 1);
      if (next !== each) (copy ??= { ...value })[key] = next;
    }
    return copy ?? value;
  }
  return value;
}

function caseName(): string {
  const state = expect.getState();
  return `${basename(state.testPath ?? "?")} > ${state.currentTestName ?? "?"}`;
}

function wrap(name: string, original: (...args: unknown[]) => unknown): (...args: unknown[]) => unknown {
  const parameters = PARAMETERS[name] ?? [];
  const recorder = (...args: unknown[]): unknown => {
    const calls: Calls = {};
    const input = encode(args);
    const instrumented = args.map((arg, index) => instrument(arg, parameters[index] ?? String(index), calls, 0));
    const recording: Recording = { fn: name, case: caseName(), input, calls };
    recordings.push(recording);
    let result: unknown;
    try {
      result = original(...instrumented);
    } catch (error) {
      recording.error = error instanceof Error ? error.message : String(error);
      throw error;
    }
    if (name === "touchesHolds" || name === "touchesHoldsOver") {
      const holds = result as { holdOf(item: unknown): unknown; claim(item: unknown): void };
      const session: [string, Json, Json][] = (recording.session = []);
      recording.output = null;
      return {
        holdOf(item: unknown) {
          const hold = holds.holdOf(item);
          session.push(["holdOf", encode(item), encode(hold)]);
          return hold;
        },
        claim(item: unknown) {
          holds.claim(item);
          session.push(["claim", encode(item), null]);
        },
      };
    }
    recording.output = encode(result);
    return result;
  };
  Object.defineProperty(recorder, "name", { value: name });
  return recorder;
}

function wrapAll<M extends Record<string, unknown>>(module: M): M {
  const out: Record<string, unknown> = { ...module };
  for (const [name, value] of Object.entries(module)) {
    if (typeof value === "function" && name in PARAMETERS) out[name] = wrap(name, value as (...args: unknown[]) => unknown);
  }
  return out as M;
}

vi.mock("../scheduler.js", async (importOriginal) => wrapAll(await importOriginal<Record<string, unknown>>()));
vi.mock("../context.js", async (importOriginal) => wrapAll(await importOriginal<Record<string, unknown>>()));
vi.mock("../pipelineValidation.js", async (importOriginal) => wrapAll(await importOriginal<Record<string, unknown>>()));
vi.mock("../entryRules.js", async (importOriginal) => wrapAll(await importOriginal<Record<string, unknown>>()));
vi.mock("../stepBrief.js", async (importOriginal) => wrapAll(await importOriginal<Record<string, unknown>>()));

afterAll(() => {
  if (outDir === undefined || recordings.length === 0) return;
  const file = basename(expect.getState().testPath ?? "unknown");
  writeFileSync(join(outDir, `${file}.jsonl`), recordings.map((recording) => JSON.stringify(recording)).join("\n") + "\n");
});
