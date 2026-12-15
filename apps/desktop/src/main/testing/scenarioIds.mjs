/**
 * The scenario harness's one id counter (rust/CORE.md §3.2), in shared memory, and the thread
 * that answers the core host's asks for ids from it.
 *
 * The in-process TypeScript backend mints from it (`scenarioUuidv7`, scenarioRunner.ts), and so
 * does the core host, which asks for each id (`--ids harness:<address>`, host.rs's `HarnessIds`).
 * One counter, so ids are minted in the order the TypeScript alone would mint them, whichever
 * side mints.
 *
 * The core host's asks are answered here, on a worker thread of their own, and not by the
 * thread that runs the backend. The core can mint inside a write, holding SQLite's write lock
 * until the id comes back. The backend's writes are synchronous: one begun meanwhile holds its
 * thread on that lock for its whole `busy_timeout`, so that thread could not answer, and the
 * backend's write failed with `database is locked` (rust/CORE.md, W8's R3 note). This thread never
 * touches the database, so it always answers.
 *
 * Plain JavaScript, so the worker runs it as it is, untransformed.
 */
import { randomBytes } from "node:crypto";
import { createServer } from "node:net";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";
import { Worker, isMainThread, workerData } from "node:worker_threads";

/** Bytes 0–3: the lock. 8–23: the counter and the last time, as doubles. 24–27: the salt. */
const BYTES = 32;
const COUNTER = 0;
const LAST = 1;
const SERVE = "eo.scenarioIds.serve";

/** A fresh counter's memory: count 0, time 0, salt `00000000`. */
export function sharedIds() {
  return new SharedArrayBuffer(BYTES);
}

/**
 * `work` with the counter to itself. The lock is held only while numbers are read and written,
 * never across anything that waits, so neither thread holds the other up for longer than that.
 */
function locked(shared, work) {
  const word = new Int32Array(shared, 0, 1);
  while (Atomics.compareExchange(word, 0, 0, 1) !== 0) Atomics.wait(word, 0, 1);
  try {
    return work(new Float64Array(shared, 8, 2), new Uint8Array(shared, 24, 4));
  } finally {
    Atomics.store(word, 0, 0);
    Atomics.notify(word, 0);
  }
}

/**
 * A UUIDv7 from the time `now` and the counter: the timestamp never goes back, then the counter,
 * so ids sort in the order they were made, as the real `uuidv7`'s do. The last eight hex digits
 * are the run's salt (see `scenarioUuidv7`).
 */
export function mintScenarioId(shared, now) {
  const [count, last, salt] = locked(shared, (numbers, saltBytes) => {
    numbers[LAST] = Math.max(numbers[LAST], now);
    numbers[COUNTER] += 1;
    return [numbers[COUNTER], numbers[LAST], Array.from(saltBytes, (byte) => byte.toString(16).padStart(2, "0")).join("")];
  });
  const time = last.toString(16).padStart(12, "0");
  const counter = count.toString(16).padStart(10, "0");
  return `${time.slice(0, 8)}-${time.slice(8)}-7${counter.slice(0, 3)}-8${counter.slice(3, 6)}-${counter.slice(6)}${salt}`;
}

/** A fresh counter, and a fresh salt. */
export function resetSharedIds(shared) {
  locked(shared, (numbers, salt) => {
    numbers[COUNTER] = 0;
    numbers[LAST] = 0;
    salt.set(randomBytes(4));
  });
}

/**
 * Starts the thread that answers the core host's asks from `shared`, and waits for it to listen:
 * on the loopback, one JSON line each way, `{"id":n,"now":ms}` in and `{"id":n,"value":"…"}` out.
 * `now` is the core's clock, which the harness keeps at the backend's.
 */
export function serveIds(shared, onError) {
  const ready = new Int32Array(new SharedArrayBuffer(8));
  const worker = new Worker(fileURLToPath(import.meta.url), { workerData: { [SERVE]: true, shared, ready: ready.buffer } });
  worker.on("error", onError);
  worker.unref();
  Atomics.wait(ready, 0, 0, 30_000);
  if (Atomics.load(ready, 0) !== 1) {
    void worker.terminate();
    throw new Error("the scenario's ids could not be served");
  }
  return { port: Atomics.load(ready, 1), close: () => worker.terminate() };
}

function serve({ shared, ready }) {
  const flags = new Int32Array(ready);
  const said = (state, port = 0) => {
    Atomics.store(flags, 1, port);
    Atomics.store(flags, 0, state);
    Atomics.notify(flags, 0);
  };
  const server = createServer((socket) => {
    socket.setNoDelay(true);
    socket.on("error", () => undefined);
    createInterface({ input: socket }).on("line", (line) => {
      let asked;
      try {
        asked = JSON.parse(line);
      } catch {
        asked = null;
      }
      const answer =
        asked !== null && typeof asked === "object" && Number.isSafeInteger(asked.id) && Number.isFinite(asked.now)
          ? { id: asked.id, value: mintScenarioId(shared, asked.now) }
          : { error: `not an ask for an id: ${line.slice(0, 200)}` };
      socket.write(JSON.stringify(answer) + "\n");
    });
  });
  server.on("error", () => said(2));
  server.listen(0, "127.0.0.1", () => said(1, server.address().port));
}

if (!isMainThread && workerData !== null && typeof workerData === "object" && workerData[SERVE] === true) serve(workerData);
