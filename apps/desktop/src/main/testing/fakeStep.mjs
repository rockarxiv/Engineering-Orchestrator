/**
 * Stepping for the fake CLIs (fakeClaudeCli.mjs, fakeCodexAppServer.mjs), so a scenario decides
 * when a fake speaks (rust/CORE.md §3.2–3.3, testing/scenarioRunner.ts).
 *
 * A stepped fake claims a directory of its own under the step directory, `<kind>-<n>`, by
 * creating it: the first free `n` in spawn order, which is the name the scenario releases it by
 * (`claude#1`). In it:
 *
 *   pid        its process id, for the harness's process table
 *   log.jsonl  everything it was given and everything it said, one JSON line each
 *   release    the harness appends one character per line the fake may emit
 *   state      `{ state, consumed }`: `idle` (nothing to say until EO writes to it), `waiting`
 *              (a scripted line is next and has not been released) or `busy`
 *
 * Turns are shared by every process of a kind: the k-th turn any of them starts is the script's
 * k-th, claimed by creating `<kind>-turn-<k>`, so a resumed thread in a new process carries on the
 * script where the last process stopped.
 *
 * Only the fakes import this. It is a plain `.mjs` with Node's builtins and nothing else, run by
 * `node`, never through a shell.
 */
import { appendFileSync, mkdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import process from "node:process";
import { setTimeout as sleep } from "node:timers/promises";

/** Takes the first free `<kind>-<n>` directory: the n-th process of this kind the harness saw start. */
function claim(directory, kind) {
  for (let n = 1; ; n++) {
    const path = join(directory, `${kind}-${n}`);
    try {
      mkdirSync(path);
    } catch (error) {
      if (error && error.code === "EEXIST") continue;
      throw error;
    }
    return { name: `${kind}#${n}`, number: n, path };
  }
}

/** The next unclaimed turn of `count`, or -1 when the script has none left. */
export function claimTurn(directory, kind, count) {
  for (let index = 0; index < count; index++) {
    try {
      mkdirSync(join(directory, `${kind}-turn-${index}`));
      return index;
    } catch (error) {
      if (error && error.code === "EEXIST") continue;
      throw error;
    }
  }
  return -1;
}

export function createStepper(directory, kind) {
  const own = claim(directory, kind);
  let consumed = 0;
  const file = (name) => join(own.path, name);
  const setState = (state) => {
    writeFileSync(file("state.tmp"), JSON.stringify({ state, consumed }));
    renameSync(file("state.tmp"), file("state"));
  };
  const released = () => {
    try {
      return readFileSync(file("release"), "utf8").length;
    } catch {
      return 0;
    }
  };
  writeFileSync(file("pid"), String(process.pid));
  setState("busy");
  return {
    name: own.name,
    number: own.number,
    log: (entry) => appendFileSync(file("log.jsonl"), JSON.stringify(entry) + "\n"),
    idle: () => setState("idle"),
    busy: () => setState("busy"),
    /**
     * Resolves true once the harness has released one more line than this fake has emitted, or
     * false as soon as `stop()` answers true (EO interrupted the turn), consuming nothing.
     */
    async next(stop = () => false) {
      setState("waiting");
      while (released() <= consumed) {
        if (stop()) {
          setState("busy");
          return false;
        }
        await sleep(4);
      }
      consumed += 1;
      setState("busy");
      return true;
    },
  };
}

/** A copy of `value` with every string equal to a key of `swaps` replaced by its value. */
export function substitute(value, swaps) {
  if (typeof value === "string") return Object.hasOwn(swaps, value) ? swaps[value] : value;
  if (Array.isArray(value)) return value.map((entry) => substitute(entry, swaps));
  if (value !== null && typeof value === "object") return Object.fromEntries(Object.entries(value).map(([key, entry]) => [key, substitute(entry, swaps)]));
  return value;
}
