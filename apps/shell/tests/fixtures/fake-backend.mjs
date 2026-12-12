// A stand-in for EO's TypeScript backend that speaks the link (apps/shell/LINK.md) and does
// nothing else: no database, no agents, no model calls. The shell's Rust tests and its e2e
// smoke test run against it, so they need no backend build.
//
// It reads `hello`, says `ready`, and asks for the window as startMain does. Then:
//
// - `fake:hello`  answers with the hello it was sent (minus nothing: tests use throwaway data).
// - `fake:echo`   answers with the window that asked and whether a payload was there at all.
// - `fake:push`   pushes its payload on `push:fake:pushed` (absent if it had none), then answers.
// - `fake:call`   makes the call `{ method, args }` of the shell (a Platform method, or a
//                 `core.<subsystem>.<method>`) and answers with the reply.
// - `fake:effect` announces its payload to the shell as a backend → shell `effect`, then answers.
// - `fake:events` answers with every event the shell has sent.
// - any other channel is refused in the envelope, as a real handler refuses what it does not know.
//
// A `closeRequested` is prevented and followed by `quit`, which is what startMain's shutdown
// coordinator does when no agent is working. It exits when its stdin closes. With
// EO_FAKE_BACKEND_LOG set, every line the shell sends is appended to that file.

import { appendFileSync } from "node:fs";
import { createInterface } from "node:readline";

// Every line the shell sends, one per line, when a test asks for a record that outlives this
// process (the e2e checks what a close sent after the shell is gone).
const record = process.env.EO_FAKE_BACKEND_LOG;

// The shell stopped reading: there is nobody left to answer.
process.stdout.on("error", () => process.exit(0));

const out = (line) => process.stdout.write(`${JSON.stringify(line)}\n`);
const say = (text) => process.stderr.write(`[fake-backend] ${text}\n`);

let hello;
let nextCall = 1;
const waiting = new Map();
const events = [];

function call(method, args = {}) {
  const id = nextCall++;
  out({ t: "call", id, method, args });
  return new Promise((resolve, reject) => waiting.set(id, { resolve, reject }));
}

async function answer(line) {
  const hasPayload = Object.hasOwn(line, "payload");
  const ok = (data) => out({ t: "result", id: line.id, result: { ok: true, data } });
  switch (line.channel) {
    case "fake:hello":
      return ok(hello);
    case "fake:echo":
      return ok({ window: line.window, hasPayload, payload: hasPayload ? line.payload : "<absent>" });
    case "fake:push":
      out(hasPayload ? { t: "push", channel: "push:fake:pushed", payload: line.payload } : { t: "push", channel: "push:fake:pushed" });
      return ok({ pushed: true });
    case "fake:call":
      try {
        return ok({ value: await call(line.payload.method, line.payload.args ?? {}) });
      } catch (error) {
        return out({ t: "result", id: line.id, result: { ok: false, error: { message: String(error) } } });
      }
    case "fake:effect":
      out({ t: "effect", effect: line.payload });
      return ok({ announced: true });
    case "fake:events":
      return ok(events);
    default:
      return out({ t: "result", id: line.id, result: { ok: false, error: { message: `The fake backend does not answer ${line.channel}.` } } });
  }
}

const lines = createInterface({ input: process.stdin });
lines.on("line", (text) => {
  if (record) appendFileSync(record, `${text}\n`);
  let line;
  try {
    line = JSON.parse(text);
  } catch {
    say(`not JSON: ${text}`);
    return;
  }
  switch (line.t) {
    case "hello":
      hello = line;
      out({ t: "ready" });
      call("openUserInterface").then(
        () => say("the window has loaded"),
        (error) => say(`openUserInterface failed: ${error}`),
      );
      break;
    case "reply": {
      const pending = waiting.get(line.id);
      waiting.delete(line.id);
      if (pending === undefined) break;
      if (Object.hasOwn(line, "error")) pending.reject(new Error(line.error));
      else pending.resolve(line.value);
      break;
    }
    case "invoke":
      void answer(line);
      break;
    case "event":
      events.push(line);
      if (line.name === "closeRequested") {
        out({ t: "decided", id: line.id, prevented: true });
        void call("quit");
      }
      break;
    default:
      say(`unknown line ${text}`);
  }
});
lines.on("close", () => {
  say("stdin closed; exiting");
  process.exit(0);
});
