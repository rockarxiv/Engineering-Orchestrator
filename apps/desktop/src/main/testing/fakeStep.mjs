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
 * A fake that is idle or waiting sleeps until something wakes it: a release (the file is watched,
 * not polled), or a line EO wrote to its stdin, which the fake hands on with `wake()`. So the
 * kernel has it running only while it has something to do, and the harness reads a fake that is
 * running while it says it is idle or waiting as one with EO's line still unread (rust/W8.md, H1:
 * the `steer-run-now-and-next` flake). A slow poll stays behind the watch, for liveness only.
 *
 * Turns are shared by every process of a kind: the k-th turn any of them starts is the script's
 * k-th, claimed by creating `<kind>-turn-<k>`, so a resumed thread in a new process carries on the
 * script where the last process stopped.
 *
 * Only the fakes import this. It is a plain `.mjs` with Node's builtins and nothing else, run by
 * `node`, never through a shell.
 */
import { appendFileSync, mkdirSync, readFileSync, renameSync, watch, writeFileSync } from "node:fs";
import { join } from "node:path";
import process from "node:process";
import { clearTimeout, setTimeout } from "node:timers";

/** How often a waiting fake looks at its releases with nothing having woken it: liveness, not timing. */
const FALLBACK_POLL_MS = 250;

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
  // Made empty now, so it can be watched before the harness first appends to it.
  writeFileSync(file("release"), "");
  /** What each `next` is waiting on (a fake may wait in more than one at once), resolved together. */
  const waiters = new Set();
  const woken = () => {
    const all = [...waiters];
    waiters.clear();
    for (const waiter of all) {
      clearTimeout(waiter.fallback);
      waiter.done();
    }
  };
  const nextChange = () =>
    new Promise((done) => {
      const waiter = {
        done,
        fallback: setTimeout(() => {
          waiters.delete(waiter);
          done();
        }, FALLBACK_POLL_MS),
      };
      waiters.add(waiter);
    });
  /** Watched only while a `next` waits, so a fake with nothing to say is not kept alive by it. */
  let watcher = null;
  let watching = 0;
  // Whole or not at all: the runner reads `pid` as soon as it exists, and an empty one would be
  // pid 0 — a signal to it reaches the runner's whole process group, vitest included.
  writeFileSync(file("pid.part"), String(process.pid));
  renameSync(file("pid.part"), file("pid"));
  setState("busy");
  return {
    name: own.name,
    number: own.number,
    log: (entry) => appendFileSync(file("log.jsonl"), JSON.stringify(entry) + "\n"),
    idle: () => setState("idle"),
    busy: () => setState("busy"),
    /**
     * Something the fake was given (a line on its stdin) may have changed what `next`'s `stop`
     * answers: it looks again now rather than at the next release.
     */
    wake: () => woken(),
    /**
     * Resolves true once the harness has released one more line than this fake has emitted, or
     * false as soon as `stop()` answers true (EO interrupted the turn), consuming nothing.
     */
    async next(stop = () => false) {
      setState("waiting");
      // Before the releases are read, so one appended after the read wakes the wait below.
      watching += 1;
      watcher ??= watch(file("release"), woken);
      try {
        while (released() <= consumed) {
          if (stop()) {
            setState("busy");
            return false;
          }
          await nextChange();
        }
      } finally {
        watching -= 1;
        if (watching === 0) {
          watcher?.close();
          watcher = null;
        }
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
