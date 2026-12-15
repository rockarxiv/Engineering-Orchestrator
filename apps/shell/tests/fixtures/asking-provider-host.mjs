#!/usr/bin/env node
/**
 * A provider host that asks (rust/W7D.md S4's transcript test): it speaks
 * rust/eo-provider-host/PROTOCOL.md as `testing/scriptedProviderHost.mjs` does, and before a
 * turn says anything it asks its client the questions the script lists — `uuid`, `searchNudge`,
 * `fencedCall`, `codexReads`, `codexHome`, `dateParse`, `now`, one it has no name for — each
 * waiting for its `answer`, so the client's answers land in the log in a fixed order. A Codex
 * sweep asks `codexHomeKept` of each home the script names before it replies, and a turn whose
 * `codexReads` answer leased a bearer lets it go (`release`) before its `end`.
 *
 * Driven by `providers/rustProvider.ts` in `shell/ported.dispatchPrep.test.ts` and by the core's
 * `ProviderHostClient` in `apps/shell/tests/ported/provider_client.rs`; both compare the log.
 *
 *   ASKING_PROVIDER_SCRIPT  a JSON file: { asks: { claude: [[{ q, args }]], codex: [...] },
 *                           say: { claude: [[line]], codex: [...] },
 *                           events: { claude: [AgentEvent], codex: [AgentEvent] },
 *                           kept: [{ agentId, itemId }], answers: { "<request>": value } }
 *                           (`asks.claude[n]` and `say.claude[n]` are the n-th Claude turn's:
 *                           its questions, then lines it says without waiting; "$turn" and
 *                           "$provider" in them name the turn's own)
 *   ASKING_PROVIDER_LOG     where every line read and written is logged, one JSON per line
 */
import { appendFileSync, readFileSync } from "node:fs";
import process from "node:process";
import { createInterface } from "node:readline";

const script = JSON.parse(readFileSync(process.env.ASKING_PROVIDER_SCRIPT, "utf8"));

// PROTOCOL.md's one-shot modes: nothing to describe, no skills to give.
const mode = process.argv[2];
if (mode !== undefined) {
  const answers = { "skills-section": "", "codex-skills": { slugs: [], offered: [], section: "", warning: null }, describe: { asked: true }, "codex-describe": { asked: true } };
  readFileSync(0, "utf8");
  if (!Object.hasOwn(answers, mode)) {
    process.stderr.write(`the asking provider host has no mode ${mode}\n`);
    process.exit(2);
  }
  process.stdout.write(JSON.stringify(answers[mode]));
  process.exit(0);
}
const logFile = process.env.ASKING_PROVIDER_LOG;
// A log whose directory has gone (a test's scratch, removed while the host ends) is not worth failing for.
const log = (entry) => {
  try {
    if (logFile) appendFileSync(logFile, JSON.stringify(entry) + "\n");
  } catch {
    // Gone.
  }
};
let written = 0;
const send = (line) => {
  written += 1;
  log({ stdout: line });
  process.stdout.write(JSON.stringify(line) + "\n");
};

let nextAsk = 1000;
const waiting = new Map();
/** One question, answered before the next is asked. */
const ask = (q, args) =>
  new Promise((resolve) => {
    const id = ++nextAsk;
    waiting.set(id, resolve);
    send({ t: "ask", id, q, ...(args === undefined ? {} : { args }) });
  });

const providers = new Map();
const turns = new Map();
const opened = { claude: 0, codex: 0 };

const fill = (value, turn) => {
  if (typeof value === "string") return value === "$turn" ? turn.id : value === "$provider" ? turn.provider : value;
  if (Array.isArray(value)) return value.map((item) => fill(item, turn));
  if (value !== null && typeof value === "object") return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, fill(item, turn)]));
  return value;
};

/** Every question the script lists for the turn's backend, in order; a bearer `codexReads` leased is the turn's. */
const asked = async (turn) => {
  for (const { q, args } of script.asks?.[turn.backend]?.[turn.index] ?? []) {
    const answer = await ask(q, args === undefined ? undefined : fill(args, turn));
    if (q === "codexReads" && answer.value?.admin?.id) turn.leases.push(answer.value.admin.id);
  }
  for (const line of script.say?.[turn.backend]?.[turn.index] ?? []) send(fill(line, turn));
};

const end = (turn) => {
  if (turn.ended) return;
  turn.ended = true;
  for (const lease of [turn.lease, ...turn.leases]) if (lease) send({ t: "release", lease });
  send({ t: "end", turn: turn.id });
};

const open = (line, backend) => {
  const index = opened[backend]++;
  turns.set(line.turn, { id: line.turn, provider: line.provider, backend, index, lease: line.lease?.id ?? null, leases: [], next: 0, asked: false, ended: false });
};

send({ t: "ready", backends: ["claude", "codex"] });
const lines = createInterface({ input: process.stdin });
lines.on("line", (text) => {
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
    case "start":
    case "resume":
    case "sideCall":
      open(line, "claude");
      return;
    case "codexStart":
    case "codexResume":
    case "codexFork":
    case "codexSideCall":
      open(line, "codex");
      return;
    case "read":
      if (!turn) return;
      void (async () => {
        await asked(turn);
        for (const event of script.events?.claude ?? []) send({ t: "event", turn: turn.id, event });
        send({ t: "over", turn: turn.id });
      })();
      return;
    case "pull":
      if (!turn || turn.ended) return;
      void (async () => {
        if (!turn.asked) {
          turn.asked = true;
          await asked(turn);
        }
        const events = script.events?.codex ?? [];
        if (turn.next < events.length) send({ t: "event", turn: turn.id, event: events[turn.next++] });
        else end(turn);
      })();
      return;
    case "finish":
    case "return":
      if (turn) end(turn);
      return;
    case "answer": {
      const resolve = waiting.get(line.id);
      waiting.delete(line.id);
      resolve?.(line);
      return;
    }
    case "steer":
      send({ t: "reply", id: line.id, value: turn !== undefined && !turn.ended });
      return;
    case "interrupt":
      send({ t: "reply", id: line.id, value: null });
      return;
    case "quiet":
      send({ t: "reply", id: line.id, value: { busy: 0, lines: written } });
      return;
    case "codexSweep":
      void (async () => {
        const kept = [];
        for (const home of script.kept ?? []) kept.push((await ask("codexHomeKept", { sweep: line.sweep, ...home })).value);
        send({ t: "reply", id: line.id, value: kept });
      })();
      return;
    case "done":
    case "abort":
    case "windDown":
    case "prewarm":
    case "dropWarm":
    case "codexPrewarm":
    case "codexDropWarm":
    case "codexForget":
      return;
    default:
      if (line.id !== undefined) {
        if (Object.hasOwn(script.answers ?? {}, line.t)) send({ t: "reply", id: line.id, value: script.answers[line.t] });
        else send({ t: "reply", id: line.id, error: `The asking provider host has no answer for ${String(line.t)}.` });
      }
  }
});
lines.on("close", () => {
  log({ stdinClosed: true });
  process.exit(0);
});
