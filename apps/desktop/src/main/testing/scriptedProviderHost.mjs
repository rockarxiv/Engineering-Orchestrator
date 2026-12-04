#!/usr/bin/env node
/**
 * A provider host that plays scripted turns (rust/CORE.md §3.3, "scripted mode"; rust/W7D.md,
 * H1): it speaks rust/eo-provider-host/PROTOCOL.md as `eo-provider-host` does, so whatever drives
 * that host — `providers/rustProvider.ts` today, the Rust supervisor's client from W7d's S4 on —
 * can be driven by it with no CLI and no model behind it. The scripted agent events are the same
 * whichever side reads them, so a difference between two readers is theirs.
 *
 * Run as `node scriptedProviderHost.mjs [mode]`, never through a shell, so it runs on Windows
 * too; the line above is for a caller that can only start an executable (a Linux test handing
 * `ProviderHost.at` this file). A one-shot `mode` (PROTOCOL.md, "One-shot modes") reads its
 * input on stdin and answers on stdout: there are no skills and nothing to describe here.
 *
 *   SCRIPTED_PROVIDER_SCRIPT   a JSON file (required):
 *     {
 *       "turns": [{ "backend"?: "claude"|"codex", "kind"?: "start"|"resume"|"fork"|"sideCall",
 *                   "events": [AgentEvent…], "error"?: { "message", "name"? } | { "kind": "thread_not_found", "threadId" } }],
 *       "answers"?: { "<request>": value }   // codexChooseHome, planUsage, codexModels, …
 *     }
 *     Each turn a reader opens plays the first unplayed scripted turn its backend and kind
 *     match (an absent filter matches anything), every process sharing the script. A turn with
 *     nothing left to play ends at once with an error that says so. A request with no answer
 *     scripted is answered with an error naming it, never with a guess.
 *   SCRIPTED_PROVIDER_STEP     a step directory (testing/fakeStep.mjs): each event then waits for
 *                              the harness to release it, as a fake CLI's lines do, and the host
 *                              logs every line it read and wrote there (`scripted-<n>/log.jsonl`).
 *   SCRIPTED_PROVIDER_LOG      without a step directory, where to log every line (optional).
 *
 * How a turn is read is the protocol's: a Claude turn (`start`, `resume`, `sideCall`) is played
 * once its reader asks (`read`) and says `over` after its last event, ending — its lease let go,
 * `end` — at `finish` or `return`; a Codex turn (`codexStart`, …) answers each `pull` with one
 * event, or the `end`. `abort` ends a turn with an `AbortError`; `interrupt` and `windDown` stop
 * what is left of it. A steer is taken while a turn is playing and written down. `quiet` answers
 * `{ busy, lines }`: busy while an event is being said.
 */
import { appendFileSync, readFileSync } from "node:fs";
import process from "node:process";
import { createInterface } from "node:readline";

const mode = process.argv[2];
if (mode !== undefined) {
  oneShot(mode);
} else {
  await serve();
}

/** PROTOCOL.md's one-shot modes: what is answered synchronously, from the input on stdin. */
function oneShot(asked) {
  const answers = {
    "skills-section": "",
    "codex-skills": { slugs: [], offered: [], section: "", warning: null },
    describe: scriptedAnswer("describe") ?? { scripted: true },
    "codex-describe": scriptedAnswer("codex-describe") ?? { scripted: true },
  };
  if (!Object.hasOwn(answers, asked)) {
    process.stderr.write(`the scripted provider host has no mode ${asked}\n`);
    process.exit(2);
  }
  readFileSync(0, "utf8");
  process.stdout.write(JSON.stringify(answers[asked]));
  process.exit(0);
}

function readScript() {
  const path = process.env.SCRIPTED_PROVIDER_SCRIPT;
  if (!path) throw new Error("SCRIPTED_PROVIDER_SCRIPT names no script");
  return JSON.parse(readFileSync(path, "utf8"));
}

function scriptedAnswer(name) {
  try {
    const answers = readScript().answers ?? {};
    return Object.hasOwn(answers, name) ? answers[name] : undefined;
  } catch {
    return undefined;
  }
}

async function serve() {
  const script = readScript();
  const stepDirectory = process.env.SCRIPTED_PROVIDER_STEP;
  let step = null;
  if (stepDirectory) {
    const { createStepper } = await import("./fakeStep.mjs");
    step = createStepper(stepDirectory, "scripted");
    step.log({ argv: process.argv.slice(2), cwd: process.cwd() });
  }
  const logFile = process.env.SCRIPTED_PROVIDER_LOG;
  // Written down where asked; a log whose directory has gone (a test's scratch, removed while
  // the host is ending) is not worth failing for.
  const log = (entry) => {
    try {
      if (step) step.log(entry);
      else if (logFile) appendFileSync(logFile, JSON.stringify(entry) + "\n");
    } catch {
      // Gone.
    }
  };
  let written = 0;
  let saying = 0;
  const send = (line) => {
    written += 1;
    log({ stdout: line });
    process.stdout.write(JSON.stringify(line) + "\n");
  };

  /** The scripted turns, each played once, in order, across every turn opened. */
  const played = new Set();
  const claim = (backend, kind) => {
    const index = (script.turns ?? []).findIndex((turn, at) => !played.has(at) && (turn.backend === undefined || turn.backend === backend) && (turn.kind === undefined || turn.kind === kind));
    if (index < 0) return null;
    played.add(index);
    return script.turns[index];
  };

  /** Registered adapter instances: which backend each is. */
  const providers = new Map();
  /** Open turns by id. */
  const turns = new Map();

  /** One event said, once the harness releases it when stepping. */
  const say = async (turn, event) => {
    if (step) {
      const released = await step.next(() => turn.stopped);
      if (!released) return false;
    }
    if (turn.stopped) return false;
    saying += 1;
    send({ t: "event", turn: turn.id, event });
    saying -= 1;
    return true;
  };
  const idle = () => {
    if (step && [...turns.values()].every((turn) => !turn.playing)) step.idle();
  };

  /** The turn's end: its lease let go first, as the host lets a bearer go before it ends. */
  const end = (turn, error) => {
    if (turn.ended) return;
    turn.ended = true;
    turn.stopped = true;
    if (turn.lease) send({ t: "release", lease: turn.lease });
    send({ t: "end", turn: turn.id, ...(error ? { error } : {}) });
    idle();
  };
  const failure = (turn) => {
    if (turn.script === null) return { kind: "error", message: `The scripted provider host has no ${turn.backend} ${turn.kind} turn left to play.` };
    return turn.script.error ?? null;
  };

  /** A Claude turn, once read: every event, then `over` (or its scripted error). */
  const play = async (turn) => {
    turn.playing = true;
    if (step) step.busy();
    for (const event of turn.script?.events ?? []) {
      if (!(await say(turn, event))) break;
    }
    turn.playing = false;
    if (turn.ended) return idle();
    if (turn.aborted) return end(turn, abortError());
    // Interrupted or wound down: what was said is the turn, and it is over.
    const error = turn.stopped ? null : failure(turn);
    if (error) return end(turn, error);
    turn.over = true;
    send({ t: "over", turn: turn.id });
    idle();
  };

  /** A Codex turn's next event, or its end, for one `pull`. */
  const pull = async (turn) => {
    if (turn.ended) return;
    turn.playing = true;
    if (step) step.busy();
    const events = turn.stopped ? [] : (turn.script?.events ?? []);
    if (turn.next < events.length) {
      const event = events[turn.next];
      turn.next += 1;
      const said = await say(turn, event);
      turn.playing = false;
      if (said) return idle();
    }
    turn.playing = false;
    end(turn, turn.aborted ? abortError() : failure(turn));
  };

  const abortError = () => ({ kind: "error", name: "AbortError", message: "The operation was aborted." });

  const open = (line, backend, kind, pulled) => {
    const script = claim(backend, kind);
    const turn = { id: line.turn, backend, kind, script, pulled, lease: line.lease?.id ?? null, next: 0, read: false, over: false, ended: false, stopped: false, aborted: false, playing: false, steers: [] };
    turns.set(turn.id, turn);
    if (line.aborted === true) {
      turn.aborted = true;
      end(turn, abortError());
    }
  };

  const request = (line) => {
    if (Object.hasOwn(script.answers ?? {}, line.t)) send({ t: "reply", id: line.id, value: script.answers[line.t] });
    else send({ t: "reply", id: line.id, error: `The scripted provider host has no answer scripted for ${line.t}.` });
  };

  const KIND = { start: "start", resume: "resume", sideCall: "sideCall", codexStart: "start", codexResume: "resume", codexFork: "fork", codexSideCall: "sideCall" };

  send({ t: "ready", backends: ["claude", "codex"] });
  idle();
  const lines = createInterface({ input: process.stdin });
  const heard = (text) => {
    if (text.trim() === "") return;
    const line = JSON.parse(text);
    log({ stdin: line });
    const turn = turns.get(line.turn);
    switch (line.t) {
      case "provider":
        providers.set(line.provider, line.backend ?? "claude");
        return;
      case "codexProvider":
        providers.set(line.provider, "codex");
        return;
      case "codexForget":
        providers.delete(line.provider);
        return;
      case "start":
      case "sideCall":
      case "resume":
        // A resume with `fork: true` is a fork (PROTOCOL.md).
        open(line, providers.get(line.provider) ?? "claude", line.t === "resume" && line.fork === true ? "fork" : KIND[line.t], false);
        return;
      case "codexStart":
      case "codexResume":
      case "codexFork":
      case "codexSideCall":
        open(line, "codex", KIND[line.t], true);
        return;
      case "read":
        if (turn && !turn.ended && !turn.read) {
          turn.read = true;
          void play(turn);
        }
        return;
      case "pull":
        if (turn) void pull(turn);
        return;
      case "finish":
      case "return":
        if (turn) end(turn, null);
        return;
      case "abort":
        if (turn && !turn.ended) {
          turn.aborted = true;
          turn.stopped = true;
          // A turn mid-event ends once that event is said (`play`, `pull`).
          if (!turn.playing) end(turn, abortError());
        }
        return;
      case "interrupt":
      case "windDown":
        // What is left of the turn is not said; a Claude turn read so far says `over`.
        if (turn && !turn.ended) {
          turn.stopped = true;
          if (!turn.pulled && turn.read && !turn.playing && !turn.over) {
            turn.over = true;
            send({ t: "over", turn: turn.id });
          }
        }
        if (line.t === "interrupt") send({ t: "reply", id: line.id, value: null });
        return;
      case "steer": {
        const took = turn !== undefined && !turn.ended && !turn.stopped;
        if (took) turn.steers.push(line.message);
        send({ t: "reply", id: line.id, value: took });
        return;
      }
      case "done":
        turns.delete(line.turn);
        return;
      case "quiet":
        send({ t: "reply", id: line.id, value: { busy: saying, lines: written } });
        return;
      case "outOfMemory":
        send({ t: "reply", id: line.id, value: null });
        return;
      case "prewarm":
      case "dropWarm":
      case "codexPrewarm":
      case "codexDropWarm":
      case "answer":
        // Nothing is kept warm, and nothing is asked of Node.
        return;
      case "codexChooseHome":
      case "codexSideCallHome":
      case "codexSweep":
      case "codexModels":
      case "codexModelsCached":
      case "smallModelDefault":
      case "defaultAgentModel":
      case "planUsage":
      case "test":
        request(line);
        return;
      default:
        if (line.id !== undefined) send({ t: "reply", id: line.id, error: `The scripted provider host does not know ${String(line.t)}.` });
    }
  };
  lines.on("line", (text) => {
    heard(text);
    // What it was told may have stopped a turn waiting on its next release (fakeStep.mjs).
    step?.wake();
  });

  lines.on("close", () => {
    log({ stdinClosed: true });
    process.exit(0);
  });
}
