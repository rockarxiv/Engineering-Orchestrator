import { appendFileSync, chmodSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, statSync, symlinkSync, writeFileSync } from "node:fs";
import { randomBytes } from "node:crypto";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { PassThrough } from "node:stream";
import { fileURLToPath, pathToFileURL } from "node:url";
import { sql } from "drizzle-orm";
import { vi } from "vitest";
import { openDb, type Db, type DbHandle } from "../db/client.js";
import { runMigrations } from "../db/migrate.js";
import { settleDailyBudgetNotice } from "../guardDefaultNotice.js";
import { runtimeRoot } from "../runtimes/install.js";
import { CLAUDE_SDK, packageSetDirectory } from "../runtimes/packages.js";
import { linuxBasicKey } from "../secrets/osCrypt.js";
import type { ShellHello } from "../shell/link.js";
import { running } from "./escapingDescendants.js";
import { sourceTreeResources } from "./platform.js";
import { removeScratch } from "./scratch.js";
import { checkTimeline } from "./scenarios/oracles.js";
import { OBSERVED_TABLES, type Observation, type ProcessObservation, type Row, type Scenario, type Step, type TableDelta, type Timeline } from "./scenarios/format.js";

/**
 * The scenario-level differential harness, TypeScript side (rust/CORE.md §3).
 *
 * A scenario (testing/scenarios/*.scenario.ts) runs against the real `startMain` on the shell's
 * Platform, driven over in-memory link streams as testing/portedRecorder.ts drives it, with:
 *
 * - **virtual time**: Vitest's fake timers own `Date` and every timer, and only a step moves
 *   them (`advance`, `sleep`). Child processes run in real time but never decide the timeline,
 *   because the fake CLIs say nothing until a step releases them;
 * - **deterministic ids**: the test file replaces `@eo/core`'s `uuidv7` with
 *   `scenarioUuidv7`, one counter over the virtual clock (rust/CORE.md §3.2);
 * - **fake CLIs**: the agents' executables are testing/fakeClaudeCli.mjs and
 *   testing/fakeCodexAppServer.mjs, stepped through testing/fakeStep.mjs, on a PATH holding
 *   only `node`, `git` and the system's own tools, so no real CLI can be reached.
 *
 * After every step the harness waits for quiescence — every fake CLI waiting for a release or
 * gone, no other child process alive, nothing changing, and no timer due at the current virtual
 * time — and observes: the deltas of the observed tables, pushes, effects, the shell calls the
 * backend made, the fake CLIs' probes, and each fake CLI process (argv, the environment EO
 * added, cwd, what it read and wrote, whether it is alive). Everything is normalised
 * (`normaliser`) and checked by the oracles (scenarios/oracles.ts) at once.
 *
 * Three things are arranged so a run is the same every time, and each says why where it is
 * done: the Claude Agent SDK is imported once up front, managed runtime updates are off (so
 * nothing reaches for the network, which is refused outright), and ids carry a salt of the run's
 * own so two runs on one machine never share a process tree's marker.
 *
 * Linux only for now: quiescence reads the process table from `/proc`, and the recordings are
 * Linux's (as the ported fixtures are). `EO_SCENARIO_DEBUG=1` prints what keeps the event loop
 * busy on every quiescence check.
 */

const here = dirname(fileURLToPath(import.meta.url));
export const REPOSITORY = resolve(here, "../../../../..");
export const SCENARIO_FILES = join(REPOSITORY, "apps/shell/tests/scenarios");
export const FAKE_CLAUDE = join(here, "fakeClaudeCli.mjs");
export const FAKE_CODEX = join(here, "fakeCodexAppServer.mjs");

/** Taken before any test fakes the timers: real waiting, for real children. */
const realSetTimeout = globalThis.setTimeout;
/** Read before a scenario replaces the environment. */
const DEBUG = process.env.EO_SCENARIO_DEBUG === "1";
const realDelay = (ms: number): Promise<void> => new Promise((done) => realSetTimeout(done, ms));

// ─── Ids ───

interface IdState {
  counter: number;
  last: number;
  /** Eight hex digits of this run's own, after the counter: see `scenarioUuidv7`. */
  salt: string;
}

/** Kept on globalThis: the mock factory that calls `scenarioUuidv7` is re-run after every `vi.resetModules`. */
const ID_STATE = Symbol.for("eo.scenarioIds");
function idState(): IdState {
  const holder = globalThis as unknown as Record<symbol, IdState | undefined>;
  holder[ID_STATE] ??= { counter: 0, last: 0, salt: "00000000" };
  return holder[ID_STATE];
}

/**
 * A UUIDv7 from the virtual clock and one counter: the timestamp is `Date.now()` (never going
 * back), then the counter, so ids sort in the order they were made, as the real `uuidv7`'s do,
 * and every run of a scenario makes them in the same order — which is all a recording sees,
 * since ids are recorded as `<id#n>` by first appearance.
 *
 * The last eight hex digits are a salt of the run's own. Without it two runs on one machine
 * make the very same ids, and some ids are more than names: a process tree's marker is one
 * (process/processTree.ts), and a tree is ended by finding its marker in the process table —
 * so one run would end another's agents, or a person's EO the harness's.
 */
export function scenarioUuidv7(): string {
  const state = idState();
  state.last = Math.max(state.last, Date.now());
  state.counter += 1;
  const time = state.last.toString(16).padStart(12, "0");
  const count = state.counter.toString(16).padStart(10, "0");
  return `${time.slice(0, 8)}-${time.slice(8)}-7${count.slice(0, 3)}-8${count.slice(3, 6)}-${count.slice(6)}${state.salt}`;
}

function resetIds(): void {
  const state = idState();
  state.counter = 0;
  state.last = 0;
  state.salt = randomBytes(4).toString("hex");
}

// ─── Virtual time ───

interface FakeClock {
  timerHeap?: { peek(): { callAt: number } | undefined };
  timers?: Map<unknown, { callAt: number }> | Record<string, { callAt: number }>;
}

/** When the next fake timer is due, from the clock Vitest's fake timers hang on `setTimeout`. */
function nextTimerAt(): number | null {
  const clock = (globalThis.setTimeout as unknown as { clock?: FakeClock }).clock;
  if (!clock) return null;
  if (clock.timerHeap) return clock.timerHeap.peek()?.callAt ?? null;
  const timers = clock.timers instanceof Map ? [...clock.timers.values()] : Object.values(clock.timers ?? {});
  return timers.reduce<number | null>((first, timer) => (first === null || timer.callAt < first ? timer.callAt : first), null);
}

// ─── The process table ───

/** This process's live children and their state letters (`/proc`). */
function childProcesses(): Map<number, string> {
  const children = new Map<number, string>();
  const tasks = `/proc/${process.pid}/task`;
  let pids: number[];
  try {
    pids = readdirSync(tasks).flatMap((task) => {
      try {
        return readFileSync(join(tasks, task, "children"), "utf8").trim().split(/\s+/).filter(Boolean).map(Number);
      } catch {
        return [];
      }
    });
  } catch {
    return children;
  }
  for (const pid of pids) {
    try {
      const stat = readFileSync(`/proc/${pid}/stat`, "utf8");
      children.set(pid, stat.slice(stat.lastIndexOf(")") + 2, stat.lastIndexOf(")") + 3));
    } catch {
      // Gone between the two reads.
    }
  }
  return children;
}

// ─── Normalisation ───

/**
 * Makes an observation the same on every run and every machine: ids become `<id#n>` by first
 * appearance (inside strings too), the scratch directory `<data>`, this repository `<repo>`,
 * Node `<node>`, loopback ports `<port#n>`, bearers and long random tokens `<token#n>`, the
 * SDK's request ids `<request#n>`. Pids are dropped where they are read.
 */
export function normaliser(paths: { scratch: string; repository: string; node: string }): (value: unknown) => unknown {
  const ids = new Map<string, string>();
  const ports = new Map<string, string>();
  const tokens = new Map<string, string>();
  const requests = new Map<string, string>();
  const named = (map: Map<string, string>, kind: string, value: string): string => {
    let name = map.get(value);
    if (name === undefined) {
      name = `<${kind}#${map.size + 1}>`;
      map.set(value, name);
    }
    return name;
  };
  const replacements: [string, string][] = [
    [realpathOr(paths.scratch), "<data>"],
    [paths.scratch, "<data>"],
    [realpathOr(paths.repository), "<repo>"],
    [paths.repository, "<repo>"],
    [paths.node, "<node>"],
  ];
  const text = (value: string, key: string | null): string => {
    let out = value;
    for (const [from, to] of replacements) if (from !== "") out = out.split(from).join(to);
    out = out.replace(/[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/gi, (id) => named(ids, "id", id.toLowerCase()));
    out = out.replace(/(127\.0\.0\.1|localhost|\[::1\]):(\d{2,5})/g, (_, host: string, port: string) => `${host}:${named(ports, "port", port)}`);
    out = out.replace(/\b(Bearer\s+)([A-Za-z0-9._~+/=-]{16,})/g, (_, prefix: string, token: string) => `${prefix}${named(tokens, "token", token)}`);
    // A signature over a per-launch secret, as the write bridge's grants end (mcp/writeBridge.ts).
    // Content hashes elsewhere are left as they are: they are the same on every run, and are
    // behaviour a port has to reproduce.
    out = out.replace(/\.([0-9a-f]{64})\b/g, (_, signature: string) => `.${named(tokens, "token", signature)}`);
    if (key !== null && SECRET_KEY.test(key) && out.length >= 16 && !out.startsWith("<")) out = named(tokens, "token", out);
    if (key === "request_id" || key === "requestId") out = named(requests, "request", out);
    return out;
  };
  const walk = (value: unknown, key: string | null): unknown => {
    if (typeof value === "string") return text(value, key);
    if (Array.isArray(value)) return value.map((entry) => walk(entry, null));
    if (value !== null && typeof value === "object") {
      const out: Record<string, unknown> = {};
      for (const [name, entry] of Object.entries(value)) {
        if (name === "pid") continue;
        out[text(name, null)] = walk(entry, name);
      }
      return out;
    }
    return value;
  };
  return (value) => walk(value, null);
}

/** Keys whose values are random per launch: a JSON `token`, or a variable such as `EO_SEARCH_HOOK_TOKEN`. */
const SECRET_KEY = /^(token|bearer|secret|nonce)$|_(TOKEN|SECRET|NONCE)$/i;

function realpathOr(path: string): string {
  try {
    return realpathSync(path);
  } catch {
    return path;
  }
}

// ─── The backend ───

/** The modules a backend is started from, imported afresh at every start (`vi.resetModules`), as a relaunch would. */
interface BackendModules {
  startMain: typeof import("../startMain.js").startMain;
  createShellPlatform: typeof import("../platform/shell.js").createShellPlatform;
  createShellLink: typeof import("../shell/link.js").createShellLink;
  clearHandlerRegistry: typeof import("../ipc/registry.js").clearHandlerRegistry;
}

async function freshModules(): Promise<BackendModules> {
  vi.resetModules();
  const [main, platform, link, registry] = await Promise.all([import("../startMain.js"), import("../platform/shell.js"), import("../shell/link.js"), import("../ipc/registry.js")]);
  return { startMain: main.startMain, createShellPlatform: platform.createShellPlatform, createShellLink: link.createShellLink, clearHandlerRegistry: registry.clearHandlerRegistry };
}

interface Backend {
  invoke(channel: string, payload: unknown, window: string): Promise<unknown>;
  event(event: Record<string, unknown>): void;
  /** Cuts the backend off: its link output is ignored from now on. */
  detach(): void;
  stop(): Promise<void>;
}

interface Traffic {
  pushes: { channel: string; payload: unknown }[];
  effects: unknown[];
  calls: { method: string; args: unknown }[];
  /** Every line either way, for quiescence. */
  lines: number;
}

async function startBackend(userDataPath: string, traffic: Traffic, ready: { opened: boolean }): Promise<Backend> {
  const modules = await freshModules();
  const toBackend = new PassThrough();
  const fromBackend = new PassThrough();
  const waiting = new Map<number, (result: unknown) => void>();
  let attached = true;
  const send = (line: object): void => {
    traffic.lines += 1;
    toBackend.write(JSON.stringify(line) + "\n");
  };
  createInterface({ input: fromBackend }).on("line", (text) => {
    if (!attached) return;
    traffic.lines += 1;
    const line = JSON.parse(text) as Record<string, unknown>;
    if (line.t === "call") {
      const method = String(line.method);
      traffic.calls.push({ method, args: line.args ?? null });
      // The shell's answers: no window choice is ever made, and a question is dismissed.
      send({ t: "reply", id: line.id, value: null });
      if (method === "openUserInterface") ready.opened = true;
    }
    if (line.t === "result") waiting.get(line.id as number)?.(line.result);
    if (line.t === "push") traffic.pushes.push({ channel: String(line.channel).replace(/^push:/, ""), payload: line.payload ?? null });
  });
  const hello: ShellHello = {
    t: "hello",
    userDataPath,
    version: "9.9.9",
    isPackaged: false,
    resourcesPath: null,
    platform: "linux",
    keychain: { scheme: "linux", v10: linuxBasicKey().toString("base64"), v11: null, backend: "basic_text", available: false },
    window: { fullScreen: false, canvas: false, online: true },
  };
  const link = modules.createShellLink(toBackend, fromBackend);
  send(hello);
  const main = modules.startMain(modules.createShellPlatform({ link, hello: await link.hello, resources: sourceTreeResources() }));
  const stopObserving = main.observeEffects((effect) => traffic.effects.push(effect));
  let nextId = 1;
  return {
    invoke(channel, payload, window) {
      const id = nextId++;
      return new Promise((resolveResult) => {
        waiting.set(id, resolveResult);
        send({ t: "invoke", id, window, channel, ...(payload === undefined ? {} : { payload }) });
      });
    },
    event(event) {
      send({ t: "event", ...event });
    },
    detach() {
      attached = false;
      stopObserving();
    },
    async stop() {
      stopObserving();
      await main.stop();
      modules.clearHandlerRegistry();
      attached = false;
    },
  };
}

// ─── A run ───

export interface ScenarioRun {
  timeline: Timeline;
  /** Every oracle's complaint, and anything else that makes the run wrong. */
  failures: string[];
}

interface FakeProcess {
  dir: string;
  name: string;
  pid: number;
  seen: number;
  run: string | null;
  /** From a launch that crashed: frozen with SIGSTOP, as good as gone to everyone but the OS. */
  orphaned: boolean;
}

/** The value a setting is stored as. */
function settingRow(key: string, value: unknown, at: number): Row {
  return { key, value: JSON.stringify(value), updated_at: at };
}

/** `$FAKE_CLAUDE` and `$FAKE_CODEX` in a scenario's rows and statements, which are this machine's paths. */
function placeholders(text: string): string {
  return text.split("$FAKE_CLAUDE").join(FAKE_CLAUDE).split("$FAKE_CODEX").join(FAKE_CODEX);
}

function insert(db: Db, table: string, row: Row): void {
  const columns = Object.keys(row);
  db.run(
    sql`INSERT INTO ${sql.identifier(table)} (${sql.join(
      columns.map((column) => sql.identifier(column)),
      sql`, `,
    )}) VALUES (${sql.join(
      columns.map((column) => {
        const value = row[column] ?? null;
        return sql`${typeof value === "string" ? placeholders(value) : value}`;
      }),
      sql`, `,
    )})`,
  );
}

/**
 * The test-only guard of invariant 3 (rust/CORE.md §3.5): `run_events` refuses an UPDATE, and a
 * DELETE except inside the item-delete path — recognised as the run's item having no comments
 * left, which `deleteItem` removes first in the same transaction. The observation oracle checks
 * the same independently.
 */
const APPEND_ONLY = "[scenario] run_events is append-only";
function guardRunEvents(db: Db): void {
  db.run(sql.raw(`CREATE TRIGGER IF NOT EXISTS scenario_run_events_no_update BEFORE UPDATE ON run_events BEGIN SELECT RAISE(ABORT, '${APPEND_ONLY}'); END`));
  db.run(
    sql.raw(
      `CREATE TRIGGER IF NOT EXISTS scenario_run_events_no_delete BEFORE DELETE ON run_events ` +
        `WHEN EXISTS (SELECT 1 FROM comments WHERE item_id = (SELECT item_id FROM runs WHERE id = OLD.run_id)) ` +
        `BEGIN SELECT RAISE(ABORT, '${APPEND_ONLY}'); END`,
    ),
  );
}

function keyOf(row: Row, columns: readonly string[]): string {
  return JSON.stringify(columns.map((column) => row[column] ?? null));
}

/**
 * The columns observed: every one, except of `agents`, whose prompts and configuration reach
 * the CLI's argv and stdin, where they are observed already; the oracles need only these.
 */
const COLUMNS: Record<string, string> = { agents: "id, name, role, provider, enabled, archived_at" };

function rowsOf(db: Db, table: string): Row[] {
  return db.all<Row>(sql.raw(`SELECT ${COLUMNS[table] ?? "*"} FROM "${table}" ORDER BY rowid`));
}

function delta(before: Map<string, Row>, after: Row[], columns: readonly string[]): TableDelta {
  const result: TableDelta = { added: [], changed: [], removed: [] };
  const seen = new Set<string>();
  for (const row of after) {
    const key = keyOf(row, columns);
    seen.add(key);
    const was = before.get(key);
    if (was === undefined) result.added.push(row);
    else if (JSON.stringify(was) !== JSON.stringify(row)) result.changed.push({ before: was, after: row });
  }
  for (const [key, row] of before) if (!seen.has(key)) result.removed.push(row);
  return result;
}

const TABLES: Record<string, string[]> = { agents: ["id"], ...OBSERVED_TABLES };

/** libuv requests that mean an operation has not finished yet (`process.getActiveResourcesInfo`). */
const IN_FLIGHT = /^(FSReq|FileHandle|GetAddrInfo|GetNameInfo|QueryReqWrap|ConnectWrap|ShutdownWrap|WriteWrap|Immediate$)/;

/**
 * A payload's `"$latest:<table>"` strings as the id of that table's newest row: what a window
 * would have read off the screen it is showing (the run it cancels, the question it answers).
 */
function resolveLatest(db: Db, value: unknown): unknown {
  if (typeof value === "string") {
    const match = /^\$latest:([a-z_]+)$/.exec(value);
    if (!match) return value;
    const row = db.get<{ id: string }>(sql.raw(`SELECT id FROM "${match[1] ?? ""}" ORDER BY rowid DESC LIMIT 1`));
    if (!row) throw new Error(`${value}: the table is empty`);
    return row.id;
  }
  if (Array.isArray(value)) return value.map((entry) => resolveLatest(db, entry));
  if (value !== null && typeof value === "object") return Object.fromEntries(Object.entries(value).map(([key, entry]) => [key, resolveLatest(db, entry)]));
  return value;
}

/** What the harness reads to know whether anything is still happening. */
function fingerprint(side: Db, traffic: Traffic, stepDir: string, fakes: Map<string, FakeProcess>): { text: string; settled: boolean } {
  const version = side.get<{ data_version: number }>(sql`PRAGMA data_version`)?.data_version ?? 0;
  const parts: string[] = [String(version), String(traffic.lines), String(traffic.pushes.length), String(traffic.effects.length)];
  let settled = true;
  for (const name of readdirSync(stepDir).sort()) {
    const path = join(stepDir, name);
    if (name.endsWith(".jsonl")) parts.push(`${name}:${statSync(path).size}`);
    if (!/^(claude|codex)-\d+$/.test(name)) continue;
    let state = "starting";
    try {
      state = (JSON.parse(readFileSync(join(path, "state"), "utf8")) as { state: string }).state;
    } catch {
      // Not written yet: still starting.
    }
    let size = 0;
    try {
      size = statSync(join(path, "log.jsonl")).size;
    } catch {
      // Nothing logged yet.
    }
    parts.push(`${name}:${state}:${size}`);
    const fake = fakes.get(name);
    const alive = fake === undefined ? true : running(fake.pid);
    if (alive && !fake?.orphaned && state !== "idle" && state !== "waiting") settled = false;
  }
  // Work in flight inside this process that nothing else shows: a read of the process table
  // (process/processTree.ts) is hundreds of file reads and changes nothing until they are done.
  const resources = process.getActiveResourcesInfo();
  if (DEBUG) process.stderr.write(`resources ${JSON.stringify(resources)}\n`);
  if (resources.some((resource) => IN_FLIGHT.test(resource))) settled = false;
  const known = new Set([...fakes.values()].map((fake) => fake.pid));
  for (const [pid, state] of childProcesses()) {
    parts.push(`${pid}:${state}`);
    if (state === "Z") settled = false;
    else if (!known.has(pid)) settled = false;
  }
  return { text: parts.join("|"), settled };
}

export async function runScenario(scenario: Scenario): Promise<ScenarioRun> {
  const scratch = mkdtempSync(join(tmpdir(), "eo-scenario-"));
  const userData = join(scratch, "EO");
  const home = join(scratch, "home");
  const bin = join(scratch, "bin");
  const stepDir = join(scratch, "step");
  for (const directory of [userData, home, bin, stepDir]) mkdirSync(directory, { recursive: true });
  symlinkSync(process.execPath, join(bin, "node"));
  chmodSync(FAKE_CLAUDE, 0o755);
  chmodSync(FAKE_CODEX, 0o755);
  const claudeScript = join(scratch, "claude.json");
  const codexScript = join(scratch, "codex.json");
  writeFileSync(claudeScript, JSON.stringify(scenario.cli.claude ?? { turns: [] }));
  writeFileSync(codexScript, JSON.stringify(scenario.cli.codex ?? { turns: [] }));
  // The Claude Agent SDK where EO's runtime manager would have put it, so the real adapter loads
  // it (runtimes/packages.ts): the package this repository already has, linked in.
  const sdk = join(packageSetDirectory(runtimeRoot(userData), CLAUDE_SDK), "node_modules", "@anthropic-ai");
  mkdirSync(sdk, { recursive: true });
  const sdkPackage = realpathSync(join(REPOSITORY, "apps/desktop/node_modules/@anthropic-ai/claude-agent-sdk"));
  symlinkSync(sdkPackage, join(sdk, "claude-agent-sdk"));
  // Loaded once before anything runs: Node keeps it for the life of the worker, so the first
  // scenario does not spend a second compiling it at a moment the harness cannot see (a module
  // being evaluated holds no request open), and every scenario finds it the same way.
  await import(pathToFileURL(join(sdkPackage, "sdk.mjs")).href);

  // A machine of its own: nothing of this one's environment reaches the backend or its children.
  // No SHELL, so EO asks no login shell for a PATH (process/searchPath.ts) and the agents' PATH
  // is this one plus EO's fixed folders, the same on every Linux machine.
  const savedEnv = { ...process.env };
  const base: Record<string, string> = {
    PATH: `${bin}:/usr/bin:/bin`,
    HOME: home,
    TZ: "UTC",
    LANG: "C.UTF-8",
    TMPDIR: scratch,
    XDG_CONFIG_HOME: join(home, ".config"),
    XDG_DATA_HOME: join(home, ".local/share"),
    XDG_CACHE_HOME: join(home, ".cache"),
    EO_RUST: "off",
    FAKE_CLAUDE_SCRIPT: claudeScript,
    FAKE_CLAUDE_STEP: stepDir,
    FAKE_CODEX_SCRIPT: codexScript,
    FAKE_CODEX_STEP: stepDir,
  };
  for (const name of Object.keys(process.env)) if (!name.startsWith("VITEST") && name !== "NODE_ENV") delete process.env[name];
  Object.assign(process.env, base);
  const baseEnv: Record<string, string> = Object.fromEntries(Object.entries(process.env).filter((entry): entry is [string, string] => entry[1] !== undefined));

  const failures: string[] = [];
  const consoleErrors: string[] = [];
  const quiet = (kind: string) => (...args: unknown[]) => {
    const line = args.map((arg) => (arg instanceof Error ? arg.stack ?? arg.message : String(arg))).join(" ");
    if (kind !== "log") consoleErrors.push(line);
  };
  const spies: { mockRestore(): void }[] = [vi.spyOn(console, "log").mockImplementation(quiet("log")), vi.spyOn(console, "warn").mockImplementation(quiet("warn")), vi.spyOn(console, "error").mockImplementation(quiet("error"))];

  // Nothing reaches past this machine: a request anywhere but loopback is refused, and fails the scenario.
  const realFetch = globalThis.fetch;
  const fetchSpy = vi.spyOn(globalThis, "fetch").mockImplementation((input, init) => {
    const url = new URL(input instanceof Request ? input.url : String(input));
    if (url.hostname === "127.0.0.1" || url.hostname === "localhost" || url.hostname === "[::1]") return realFetch(input, init);
    failures.push(`the backend reached for the network: ${url.origin}`);
    return Promise.reject(new Error(`the scenario harness allows no network (${url.origin})`));
  });
  spies.push(fetchSpy);

  resetIds();
  vi.useFakeTimers({ toFake: ["Date", "setTimeout", "clearTimeout", "setInterval", "clearInterval", "setImmediate", "clearImmediate"], now: scenario.start });

  const normalise = normaliser({ scratch, repository: REPOSITORY, node: process.execPath });
  const traffic: Traffic = { pushes: [], effects: [], calls: [], lines: 0 };
  const fakes = new Map<string, FakeProcess>();
  const before = new Map<string, Map<string, Row>>();
  const observations: Observation[] = [];
  let probesSeen = 0;
  let backend: Backend | null = null;
  const orphans: Backend[] = [];
  const dbPath = join(userData, "eo.db");

  // The database, before anything starts: migrated, born under today's defaults as a new
  // installation is, guarded, and seeded.
  {
    const seeding = openDb(dbPath);
    runMigrations(seeding.db, sourceTreeResources().migrations);
    settleDailyBudgetNotice(seeding.db);
    guardRunEvents(seeding.db);
    seeding.db.run(sql`PRAGMA foreign_keys = OFF`);
    // No managed runtime updates: the Claude Agent SDK linked in above would otherwise read as
    // a managed install, and EO would go to the network to complete it at launch.
    for (const provider of ["claude", "codex"]) insert(seeding.db, "app_settings", settingRow(`runtimes.autoUpdate.${provider}`, false, Date.now()));
    for (const { table, rows } of scenario.seed) for (const row of rows) insert(seeding.db, table, row);
    for (const statement of scenario.sql) seeding.db.run(sql.raw(placeholders(statement)));
    for (const [key, value] of Object.entries(scenario.settings)) {
      seeding.db.run(sql`DELETE FROM app_settings WHERE key = ${key}`);
      insert(seeding.db, "app_settings", settingRow(key, value, Date.now()));
    }
    seeding.close();
  }
  const side: DbHandle = openDb(dbPath);
  for (const [table, columns] of Object.entries(TABLES)) before.set(table, new Map(rowsOf(side.db, table).map((row) => [keyOf(row, columns), row])));

  const discoverFakes = (): void => {
    for (const name of readdirSync(stepDir)) {
      if (!/^(claude|codex)-\d+$/.test(name) || fakes.has(name)) continue;
      const pidFile = join(stepDir, name, "pid");
      if (!existsSync(pidFile)) continue;
      const [kind, number] = name.split("-");
      fakes.set(name, { dir: join(stepDir, name), name: `${kind}#${number}`, pid: Number(readFileSync(pidFile, "utf8")), seen: 0, run: null, orphaned: false });
    }
  };

  async function quiesce(): Promise<void> {
    let stable = 0;
    let last = "";
    for (let round = 0; round < 4000; round++) {
      await vi.advanceTimersByTimeAsync(0);
      await realDelay(round < 4 ? 1 : 5);
      discoverFakes();
      const now = fingerprint(side.db, traffic, stepDir, fakes);
      const due = nextTimerAt();
      if (now.settled && now.text === last && (due === null || due > Date.now())) {
        stable += 1;
        if (stable >= 3) return;
      } else {
        stable = 0;
      }
      last = now.text;
    }
    throw new Error(`${scenario.name}: the backend never went quiet`);
  }

  /** Waits for a promise the backend settles, letting due timers fire and children run meanwhile. */
  async function settle<T>(promise: Promise<T>): Promise<T> {
    let done = false;
    let value: T | undefined;
    let error: unknown = null;
    promise.then(
      (result) => {
        done = true;
        value = result;
      },
      (reason: unknown) => {
        done = true;
        error = reason;
      },
    );
    for (let round = 0; !done && round < 20_000; round++) {
      await vi.advanceTimersByTimeAsync(0);
      await realDelay(round < 10 ? 1 : 5);
    }
    if (!done) throw new Error(`${scenario.name}: a call never answered`);
    if (error !== null) throw error;
    return value as T;
  }

  async function advance(ms: number): Promise<void> {
    const target = Date.now() + ms;
    for (let fired = 0; fired < 50_000; fired++) {
      const next = nextTimerAt();
      if (next === null || next > target) break;
      await vi.advanceTimersByTimeAsync(Math.max(0, next - Date.now()));
      await quiesce();
    }
    if (Date.now() < target) await vi.advanceTimersByTimeAsync(target - Date.now());
  }

  async function start(): Promise<void> {
    const ready = { opened: false };
    backend = await startBackend(userData, traffic, ready);
    await settle(
      (async () => {
        while (!ready.opened) await realDelay(2);
      })(),
    );
  }

  function fakeNamed(name: string): FakeProcess {
    discoverFakes();
    const fake = [...fakes.values()].find((candidate) => candidate.name === name);
    if (!fake) throw new Error(`${scenario.name}: no fake CLI called ${name} has started`);
    return fake;
  }

  function observe(index: number, answer: unknown): Observation {
    discoverFakes();
    const tables: Record<string, TableDelta> = {};
    for (const [table, columns] of Object.entries(TABLES)) {
      const rows = rowsOf(side.db, table);
      tables[table] = delta(before.get(table) ?? new Map(), rows, columns);
      before.set(table, new Map(rows.map((row) => [keyOf(row, columns), row])));
    }
    // A process is the run's that was running when it was first seen — with one run at a time,
    // the only one — and nobody's when none was: a learning review's fork of a finished
    // thread, say, is a turn of its own.
    const runningNow = [...(before.get("runs")?.values() ?? [])].filter((run) => run.status === "running");
    const latestRun = runningNow.length === 1 ? runningNow[0] : undefined;
    const processes: ProcessObservation[] = [];
    for (const fake of [...fakes.values()].sort((a, b) => a.name.localeCompare(b.name, "en", { numeric: true }))) {
      let entries: Record<string, unknown>[] = [];
      try {
        entries = readFileSync(join(fake.dir, "log.jsonl"), "utf8").split("\n").filter(Boolean).map((line) => JSON.parse(line) as Record<string, unknown>);
      } catch {
        // Nothing logged yet.
      }
      if (fake.seen === 0 && entries.length > 0) fake.run = latestRun ? String(latestRun.id) : null;
      const launch = entries[0] ?? {};
      const env = (launch.env ?? {}) as Record<string, string>;
      const added = Object.fromEntries(Object.entries(env).filter(([name, value]) => baseEnv[name] !== value).sort(([a], [b]) => a.localeCompare(b)));
      let state = "gone";
      const alive = !fake.orphaned && running(fake.pid);
      if (alive) {
        try {
          state = (JSON.parse(readFileSync(join(fake.dir, "state"), "utf8")) as { state: string }).state;
        } catch {
          state = "starting";
        }
      } else if (fake.orphaned) {
        state = "orphaned";
      }
      processes.push({
        name: fake.name,
        run: fake.run,
        argv: (launch.argv ?? []) as string[],
        env: added,
        cwd: String(launch.cwd ?? ""),
        lines: entries.slice(Math.max(1, fake.seen)),
        alive,
        state,
      });
      fake.seen = Math.max(1, entries.length);
    }
    let probes: unknown[] = [];
    try {
      probes = readFileSync(join(stepDir, "probes.jsonl"), "utf8").split("\n").filter(Boolean).map((line) => JSON.parse(line) as unknown);
    } catch {
      // No probe yet.
    }
    // Probes can run side by side, so their order is the OS's: compared as a set.
    const fresh = probes.slice(probesSeen).sort((a, b) => JSON.stringify(a).localeCompare(JSON.stringify(b)));
    probesSeen = probes.length;
    const observation: Observation = {
      step: index,
      at: Date.now() - scenario.start,
      ...(answer === undefined ? {} : { answer }),
      tables,
      pushes: traffic.pushes.splice(0),
      effects: traffic.effects.splice(0),
      calls: traffic.calls.splice(0),
      probes: fresh,
      processes,
    };
    return normalise(observation) as Observation;
  }

  async function perform(step: Step): Promise<unknown> {
    switch (step.do) {
      case "start":
        await start();
        return undefined;
      case "invoke": {
        if (!backend) throw new Error("invoke before start");
        return settle(backend.invoke(step.channel, resolveLatest(side.db, step.payload), step.window ?? "main"));
      }
      case "advance":
        await advance(step.ms);
        return undefined;
      case "release": {
        const fake = fakeNamed(step.cli);
        if (fake.orphaned || !running(fake.pid)) throw new Error(`${scenario.name}: ${step.cli} is gone, so nothing can be released to it`);
        appendFileSync(join(fake.dir, "release"), ".".repeat(step.n));
        return undefined;
      }
      case "signal": {
        process.kill(fakeNamed(step.cli).pid, step.signal);
        return undefined;
      }
      case "sleep":
        vi.setSystemTime(Date.now() + step.ms);
        return undefined;
      case "wake":
        backend?.event({ name: "wake" });
        return undefined;
      case "online":
        backend?.event({ name: "state", fullScreen: false, canvas: false, online: step.online, mainWindow: true });
        return undefined;
      case "crash": {
        if (!backend) throw new Error("crash before start");
        // Nothing of the dead backend runs again: its timers are gone, its link is cut, and the
        // fake CLIs it started are frozen, so it never hears them end.
        // (Vitest's clearAllTimers resets the clock as well: the time it was is put back.)
        const now = Date.now();
        vi.clearAllTimers();
        vi.setSystemTime(now);
        backend.detach();
        orphans.push(backend);
        backend = null;
        discoverFakes();
        for (const fake of fakes.values()) {
          if (fake.orphaned || !running(fake.pid)) continue;
          process.kill(fake.pid, "SIGSTOP");
          fake.orphaned = true;
        }
        return undefined;
      }
      case "restart": {
        if (!backend) throw new Error("restart before start");
        await settle(backend.stop());
        backend = null;
        await start();
        return undefined;
      }
    }
  }

  try {
    for (const [index, step] of scenario.steps.entries()) {
      const answer = await perform(step);
      await quiesce();
      observations.push(observe(index, answer));
    }
  } finally {
    for (const fake of fakes.values()) {
      try {
        process.kill(fake.pid, "SIGKILL");
      } catch {
        // Already gone.
      }
    }
    try {
      if (backend) await settle((backend as Backend).stop());
    } catch (error) {
      failures.push(`stopping the backend failed: ${String(error)}`);
    }
    vi.clearAllTimers();
    vi.useRealTimers();
    for (const spy of spies) spy.mockRestore();
    side.close();
    for (const name of Object.keys(process.env)) delete process.env[name];
    Object.assign(process.env, savedEnv);
    removeScratch(scratch);
  }

  const timeline: Timeline = { scenario: scenario.name, keys: TABLES, observations };
  failures.push(...checkTimeline(timeline));
  for (const line of consoleErrors) if (line.includes(APPEND_ONLY)) failures.push(`invariant 3: ${line.split("\n")[0]}`);
  return { timeline, failures };
}

// ─── Files ───

export function scenarioPath(name: string): string {
  return join(SCENARIO_FILES, `${name}.json`);
}

export function timelinePath(name: string): string {
  return join(SCENARIO_FILES, `${name}.expected.json`);
}

/** A scenario or a timeline as its file holds it. */
export function asFileText(value: unknown): string {
  return JSON.stringify(value, null, 2) + "\n";
}
