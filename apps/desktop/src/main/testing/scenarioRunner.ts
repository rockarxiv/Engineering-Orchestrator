import { execFileSync, spawn } from "node:child_process";
import { appendFileSync, chmodSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, readlinkSync, realpathSync, statSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { request as httpRequest } from "node:http";
import { connect as tcpConnect, createServer as createTcpServer, type Server as TcpServer, type Socket } from "node:net";
import { PassThrough } from "node:stream";
import { fileURLToPath, pathToFileURL } from "node:url";
import { sql } from "drizzle-orm";
import { PUSH_STREAM_PATH } from "@eo/core";
import { vi } from "vitest";
import { openDb, type Db, type DbHandle } from "../db/client.js";
import { runMigrations } from "../db/migrate.js";
import { settleDailyBudgetNotice } from "../guardDefaultNotice.js";
import { installDirectory, runtimeRoot } from "../runtimes/install.js";
import { RUNTIMES, versionFor } from "../runtimes/catalog.js";
import { CLAUDE_SDK, packageSetDirectory } from "../runtimes/packages.js";
import { createOsCryptStore, linuxBasicKey, linuxKeyringKey } from "../secrets/osCrypt.js";
import type { ShellHello } from "../shell/link.js";
import { running } from "./escapingDescendants.js";
import { startFakeJira, type FakeJira } from "./fakeJira.js";
import { startFakeRegistry, type FakeRegistry } from "./fakeRegistry.js";
import { asNodeLaunchArgv, asNodeLaunchText, type BinaryLaunches } from "./nodeLaunches.js";
import { sourceTreeResources } from "./platform.js";
import { mintScenarioId, resetSharedIds, serveIds, sharedIds } from "./scenarioIds.mjs";
import { removeScratch } from "./scratch.js";
import { checkTimeline } from "./scenarios/oracles.js";
import { JIRA_TABLES, OBSERVED_TABLES, OPTIONAL_TABLES, type ForgeCall, type ForgeScript, type Observation, type ProcessObservation, type McpStep, type QuitChoice, type RecordServerStep, type Row, type Scenario, type Step, type TableDelta, type Timeline } from "./scenarios/format.js";
import { rustProviderHostPath } from "../providers/rustProvider.js";
import { rustMcpServerPath } from "../mcp/eoServerRust.js";
import { rustMcpSupervisorPath } from "../mcp/superviseStdioServerRust.js";
import type { RunningServer } from "../server/start.js";
import { readLines } from "../process/lines.js";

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
 * gone (an idle one with nothing unread on its stdin), no other child process alive, no module
 * still loading, nothing changing, and no timer due at the current virtual time — and observes: the deltas of the observed tables, pushes, effects, the shell calls the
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
 *
 * Three kinds of configuration (rust/CORE.md §3.1), held to the same recording:
 *
 * - `ts`: the reference. The harness is the shell: it answers the backend's link itself.
 * - `mixed:<owns>`: the shell is `eo-core-host` (rust/eo-core/src/core/host.rs), the Rust core
 *   owning the subsystems named (none for `mixed:`), with its router of ported channels. The
 *   backend's link runs through it, and the harness plays only the windows and the person over
 *   its `harness` lines (apps/shell/LINK.md, "The core host"). Its clock is moved to each instant
 *   before either side's timers fire there, its ids are this harness's (`scenarioUuidv7`, one
 *   counter for both sides), and quiescence asks it whether it is quiet. Where it owns `core`
 *   (rust/W7D.md), the loop is the core's, so the backend must not start its engine: the harness
 *   holds it to that (rule 1), as `startMain.test` will once startMain skips it.
 * - `rust`: the core host alone, owning everything (`RUST_OWNS`), with no Node backend at all —
 *   W7's end state. It is told so (`--no-backend`), and what it would hand a backend to announce
 *   is observed on its side, as its `push` and `effect` lines (rust/W8.md, H1). A line it still
 *   writes for a backend is a failure naming what it asked for, answered so nothing waits on it;
 *   and a start that opens no window is one too, after which the scenario runs on, so each run
 *   says what fails first behind the window. A launch with a kill switch set (`start`'s
 *   `rustOff`) is a launch with Node, as the Tauri shell's is (rust/W8.md, L1): the backend beside
 *   a core host told what the switch returns to it. While a launch runs without one, the process
 *   table under the core host holds no Node but `node moduleHost.mjs` and the harness's fakes.
 */

const here = dirname(fileURLToPath(import.meta.url));
export const REPOSITORY = resolve(here, "../../../../..");
export const SCENARIO_FILES = join(REPOSITORY, "apps/shell/tests/scenarios");
export const FAKE_CLAUDE = join(here, "fakeClaudeCli.mjs");

/** The Claude Agent SDK this repository pins: the version it hands the CLI as `CLAUDE_AGENT_SDK_VERSION`. */
const TYPESCRIPT_SDK_VERSION = (JSON.parse(readFileSync(join(here, "../../../node_modules/@anthropic-ai/claude-agent-sdk/package.json"), "utf8")) as { version: string }).version;
export const FAKE_CODEX = join(here, "fakeCodexAppServer.mjs");
/** Each runtime's fake, by the runtime it stands in for. */
const FAKE_CLIS: Record<"claude" | "codex", string> = { claude: FAKE_CLAUDE, codex: FAKE_CODEX };

/** Taken before any test fakes the timers: real waiting, for real children. */
const realSetTimeout = globalThis.setTimeout;
const realClearTimeout = globalThis.clearTimeout;
/** Read before a scenario replaces the environment. */
const DEBUG = process.env.EO_SCENARIO_DEBUG === "1";
const realDelay = (ms: number): Promise<void> => new Promise((done) => realSetTimeout(done, ms));

// ─── Ids ───

/**
 * The counter, its last time and the run's salt, in memory the thread that answers the core
 * host's ids shares (`scenarioIds.mjs`). Kept on globalThis: the mock factory that calls
 * `scenarioUuidv7` is re-run after every `vi.resetModules`.
 */
const ID_STATE = Symbol.for("eo.scenarioIds.shared");
function idState(): SharedArrayBuffer {
  const holder = globalThis as unknown as Record<symbol, SharedArrayBuffer | undefined>;
  holder[ID_STATE] ??= sharedIds();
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
  return mintScenarioId(idState(), Date.now());
}

/** A fresh counter, and a fresh salt: what a scenario's ids start from. */
export function resetScenarioIds(): void {
  resetSharedIds(idState());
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

/** This process's live children, or another's, and their state letters (`/proc`). */
function childProcesses(parent: number = process.pid): Map<number, string> {
  const children = new Map<number, string>();
  const tasks = `/proc/${parent}/task`;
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

/** One process's state letter (`R`, `S`, `D`, `Z`, …), or `""` when it is gone (`/proc`). */
function processState(pid: number): string {
  try {
    const stat = readFileSync(`/proc/${pid}/stat`, "utf8");
    return stat.slice(stat.lastIndexOf(")") + 2, stat.lastIndexOf(")") + 3);
  } catch {
    return "";
  }
}

/** Node, by the binary it runs: this process's, or one called `node`. */
const NODE_BINARY = realpathSync(process.execPath);

/**
 * Every Node process under `root`, at any depth, with the script it runs (its first argument
 * that is not a flag), read from `/proc`. What it reads of a pid it has found to be Node is
 * kept in `known`, as a process's binary changes only on an exec.
 */
function nodeDescendants(root: number, known: Map<number, string | null>): { pid: number; script: string }[] {
  const found: { pid: number; script: string }[] = [];
  const queue = [...childProcesses(root).keys()];
  const visited = new Set<number>();
  for (let pid = queue.shift(); pid !== undefined; pid = queue.shift()) {
    if (visited.has(pid)) continue;
    visited.add(pid);
    queue.push(...childProcesses(pid).keys());
    let script = known.get(pid);
    if (script === undefined) {
      try {
        const binary = readlinkSync(`/proc/${pid}/exe`);
        if (binary !== NODE_BINARY && !/^node(\d+)?$/.test(basename(binary))) continue;
        const argv = readFileSync(`/proc/${pid}/cmdline`, "utf8").split("\0").filter(Boolean);
        // No command line yet: a process mid-`execve` into Node, whose executable is set before
        // its arguments are (or one on its way out). Not cached, so the next pass reads what it runs.
        if (argv.length === 0) continue;
        script = argv.slice(1).find((argument) => !argument.startsWith("-")) ?? argv.join(" ");
      } catch {
        // Gone, or not readable: nothing to say of it.
        continue;
      }
      known.set(pid, script);
    }
    if (script !== null) found.push({ pid, script });
  }
  return found;
}

// ─── Normalisation ───

/**
 * Makes an observation the same on every run and every machine: ids become `<id#n>` by first
 * appearance (inside strings too), the scratch directory `<data>`, this repository `<repo>`,
 * Node `<node>`, loopback ports `<port#n>`, bearers and long random tokens `<token#n>`, the
 * SDK's request ids `<request#n>`. Pids are dropped where they are read. In `rust`, `launches`
 * names the binaries a launch with no Node hands its agents in place of Node and a script, and
 * each is read as that launch with Node hands it (`nodeLaunches.ts`, rust/W8.md L1b).
 */
export function normaliser(paths: { scratch: string; repository: string; node: string; launches?: BinaryLaunches }): (value: unknown) => unknown {
  const ids = new Map<string, string>();
  const ports = new Map<string, string>();
  const tokens = new Map<string, string>();
  const requests = new Map<string, string>();
  const temporaries = new Map<string, string>();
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
    let out = paths.launches === undefined ? value : asNodeLaunchText(value, paths.launches);
    for (const [from, to] of replacements) if (from !== "") out = out.split(from).join(to);
    // A directory EO made with `mkdtemp` in its temporary directory (the scratch, `TMPDIR`): a
    // side call's working directory, say. Its last six characters are random every run.
    out = out.replace(/<data>\/([A-Za-z][A-Za-z0-9._-]*-)([A-Za-z0-9]{6})(?![A-Za-z0-9._-])/g, (_, prefix: string, suffix: string) => `<data>/${prefix}${named(temporaries, "tmp", suffix)}`);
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
    if (Array.isArray(value)) {
      const launches = paths.launches;
      const entries = launches !== undefined && value.every((entry) => typeof entry === "string") ? asNodeLaunchArgv(value as string[], launches) : value;
      return entries.map((entry) => walk(entry, null));
    }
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

// ─── The core host (`mixed:<owns>`) ───

export const SHELL = join(REPOSITORY, "apps/shell");

/**
 * Which side owns what (rust/CORE.md §3.1): `ts`; `mixed:` and the subsystems the Rust core owns,
 * comma-separated; or `rust`, the core host with no Node backend.
 */
export type Configuration = "ts" | "rust" | `mixed:${string}`;

/**
 * What the core owns in `rust`: the loop (`core`, rust/W7D.md) and every subsystem it drives
 * locally, which `core` implies, with the view beside them; and the developer pack's switch
 * (`pack-developer`, rust/W8.md P5), without which every pack contribution is asked of a backend
 * that is not there.
 */
export const RUST_OWNS: readonly string[] = ["core", "jobs", "mcp", "notifier", "outbound", "provider-claude", "provider-codex", "runtimes", "view", "pack-developer"];

/** The subsystems a configuration's core host owns, or null when there is no core host (`ts`). */
export function ownsOf(configuration: Configuration): string[] | null {
  if (configuration === "ts") return null;
  if (configuration === "rust") return [...RUST_OWNS];
  return configuration
    .slice("mixed:".length)
    .split(",")
    .map((name) => name.trim())
    .filter((name) => name !== "");
}

/**
 * Whether `EO_CORE_HOST` is a core host inside a packaged bundle (`EO_CORE_HOST_PACKAGED=1`,
 * rust/W8.md N1): it is then told nothing of the source tree's resources or this process's Node,
 * and runs on the scenario's PATH, which holds no Node, with what its bundle ships. Read once, as
 * the scenario's own environment replaces this one's while it runs.
 */
const PACKAGED_CORE_HOST = process.env.EO_CORE_HOST_PACKAGED === "1";

/**
 * `rust`: the binaries a launch with no Node hands its agents in place of Node and a script
 * (rust/W8.md L1b) — `eo-mcp-server` for `eoServer.mjs`, `eo-mcp-supervisor` for
 * `superviseStdioServer.mjs`, and `eo-codex-hook`, built beside the provider host, for
 * `codexSearchHookCommand.mjs` — as the core host finds them: the source tree's release builds.
 * Missing, the scenario stops here naming the build, rather than failing on the Node the core
 * would run in its place.
 */
function nodeFreeLaunches(name: string, providerHost: string | null): BinaryLaunches {
  const resources = sourceTreeResources();
  const eoServer = rustMcpServerPath({}, undefined);
  const supervisor = rustMcpSupervisorPath({}, undefined);
  const hook = providerHost === null ? null : join(dirname(providerHost), process.platform === "win32" ? "eo-codex-hook.exe" : "eo-codex-hook");
  const missing = [
    ...(eoServer === null ? ["rust/eo-mcp-server (pnpm rust:mcp)"] : []),
    ...(supervisor === null ? ["rust/eo-mcp-supervisor (pnpm rust:mcp-supervisor)"] : []),
    ...(hook === null || !existsSync(hook) ? ["eo-codex-hook beside rust/eo-provider-host (pnpm rust:provider-host)"] : []),
  ];
  if (eoServer === null || supervisor === null || missing.length > 0) throw new Error(`${name}: \`rust\` needs the release builds a launch with no Node hands its agents: ${missing.join(", ")}`);
  return { node: process.execPath, eoServer: { binary: eoServer, script: resources.eoMcpServer }, supervisor: { binary: supervisor, script: resources.mcpServerSupervisor } };
}

/**
 * The environment of a launch with no Node: the harness's less its kill switches. `EO_RUST=off`
 * is there for the TypeScript backend the other configurations run, and a launch with any switch
 * set spawns Node (`owns::launch`, rust/W8.md L1), so the shell's own environment never holds one;
 * given it, the core host would choose Node and the scripts where the shell chooses the binaries.
 */
function withoutKillSwitches(env: NodeJS.ProcessEnv): NodeJS.ProcessEnv {
  return Object.fromEntries(Object.entries(env).filter(([name]) => name !== "EO_RUST" && name !== "EO_RUST_OFF"));
}

/**
 * `eo-core-host`, built: `EO_CORE_HOST` when set, otherwise apps/shell's, brought up to date.
 * Built as apps/shell's own tests build it (`cargo test` builds every binary beside its
 * integration tests), so where those have run — CI runs them first — this is a no-op.
 */
export function buildCoreHost(): string {
  if (process.env.EO_CORE_HOST) return process.env.EO_CORE_HOST;
  execFileSync("cargo", ["test", "--quiet", "--no-run", "--test", "scenarios"], { cwd: SHELL, stdio: ["ignore", "ignore", "inherit"], windowsHide: true });
  return join(process.env.CARGO_TARGET_DIR ?? join(SHELL, "target"), "debug", "eo-core-host");
}

/** What the core host answers a quiescence query with (apps/shell/LINK.md, "The core host"). */
export interface CoreQuiet {
  /** Work a subsystem holds (`Core::busy`): the core is not quiet while there is any. */
  busy: number;
  /** Backend calls of `core.*` not answered yet: maybe waiting on a timer, so not work. */
  calls: number;
  /** Invokes and calls the host is still answering. */
  pending: number;
  /** Everything it has done, which a quiet host does not change. */
  activity: number;
  /** When its next timer is due, in virtual wall time. */
  nextDue: number | null;
}

export interface CoreHost {
  readonly pid: number;
  /** What it said that the harness found wrong: each one fails the scenario. */
  readonly problems: string[];
  /** Lines either way, quiescence queries apart. */
  readonly lines: number;
  /** Every line it writes for the backend, verbatim. */
  onBackendLine(listener: (text: string) => void): void;
  /** Every harness line it writes, except the `id` and `quiet` this answers itself. */
  onHarnessLine(listener: (line: Record<string, unknown>) => void): void;
  /** A line the backend wrote, for the shell. */
  fromBackend(text: string): void;
  /** A harness line: `hello`, `invoke`, `reply`, `event`, `time`, `sleep`, `stop`. */
  send(op: string, fields?: Record<string, unknown>): void;
  /** Whether it is quiet, once its timers due now have fired. */
  quiet(): Promise<CoreQuiet>;
  /** Its input closed, as the shell's quit closes the backend's; killed if it lingers. */
  close(): Promise<void>;
  /** Settles once the process has gone, however it went. */
  readonly exited: Promise<void>;
  /** Gone at once, as a crash takes the shell with the backend. */
  kill(): Promise<void>;
}

export interface CoreHostOptions {
  binary: string;
  owns: string[];
  /** Virtual wall time now. */
  start: number;
  /**
   * The prompts, the Node a module host runs on, and `moduleHost.mjs`: what the backend's own
   * launcher runs. Absent for a core host run from a bundle (`EO_CORE_HOST_PACKAGED=1`, rust/W8.md
   * N1), which reads its own bundle's and runs module hosts on the Node shipped beside it.
   */
  prompts?: string;
  node?: string;
  moduleHost?: string;
  /** The fake npm registry's address, when the scenario serves one (`--npm-registry`). */
  npmRegistry?: string;
  /** `EO_RUST_OFF` for this launch, over `owns` (`--rust-off`, owns.rs's `with_rust_off`). */
  rustOff?: string;
  /** False in `rust`: no backend at the other end (`--no-backend`). */
  backend?: boolean;
  /** Its environment, where not this process's. */
  env?: NodeJS.ProcessEnv;
}

export function startCoreHost(options: CoreHostOptions): CoreHost {
  const problems: string[] = [];
  // Its ids, from the counter the backend mints from, answered on a thread of their own: never
  // by this one, which a backend write can hold on SQLite's lock while the core holds it waiting
  // for an id (scenarioIds.mjs).
  const ids = serveIds(idState(), (error) => problems.push(`the scenario's ids stopped being served: ${error.message}`));
  const args = [
    ...["--owns", options.owns.join(","), "--clock", "virtual", "--start", String(options.start), "--ids", `harness:127.0.0.1:${String(ids.port)}`],
    ...(options.prompts === undefined ? [] : ["--prompts", options.prompts]),
    ...(options.node === undefined ? [] : ["--node", options.node]),
    ...(options.moduleHost === undefined ? [] : ["--module-host", options.moduleHost]),
    ...(options.npmRegistry === undefined ? [] : ["--npm-registry", options.npmRegistry]),
    // What the desktop calls itself in the record's Devices list, as `thisMachineName` is mocked
    // for the backend (W8 C1: `session:signIn` is the core's).
    "--machine-name",
    "scenario-desktop",
    ...(options.rustOff === undefined ? [] : ["--rust-off", options.rustOff]),
    ...(options.backend === false ? ["--no-backend"] : []),
  ];
  const child = spawn(options.binary, args, {
    stdio: ["pipe", "pipe", "inherit"],
    windowsHide: true,
    ...(options.env === undefined ? {} : { env: options.env }),
  });
  let gone = false;
  let ending = false;
  const exited = new Promise<void>((done) => {
    child.once("exit", (code, signal) => {
      gone = true;
      void ids.close();
      if (!ending) problems.push(`the core host stopped by itself (${signal ?? `code ${String(code)}`})`);
      done();
    });
    child.once("error", (error) => {
      gone = true;
      void ids.close();
      problems.push(`the core host could not start: ${error.message}`);
      done();
    });
  });
  const backendListeners: ((text: string) => void)[] = [];
  const harnessListeners: ((line: Record<string, unknown>) => void)[] = [];
  const quiets = new Map<number, (quiet: CoreQuiet) => void>();
  let nextQuiet = 1;
  let lines = 0;
  const write = (line: Record<string, unknown>): void => {
    if (gone || !child.stdin.writable) return;
    child.stdin.write(JSON.stringify(line) + "\n");
  };
  child.stdin.on("error", () => undefined);
  readLines(child.stdout).on("line", (text) => {
    if (text.trim() === "") return;
    let line: Record<string, unknown>;
    try {
      line = JSON.parse(text) as Record<string, unknown>;
    } catch {
      problems.push(`the core host wrote a line that is not JSON: ${text.slice(0, 200)}`);
      return;
    }
    if (line.t !== "harness") {
      lines += 1;
      for (const listener of backendListeners) listener(text);
      return;
    }
    if (line.op === "quiet") {
      const answered = quiets.get(line.id as number);
      quiets.delete(line.id as number);
      answered?.(line as unknown as CoreQuiet);
      return;
    }
    lines += 1;
    for (const listener of harnessListeners) listener(line);
  });
  const stopped = async (wait: number): Promise<void> => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    await Promise.race([exited, new Promise<void>((done) => (timer = realSetTimeout(done, wait)))]);
    realClearTimeout(timer);
    if (!gone) {
      child.kill("SIGKILL");
      await exited;
    }
  };
  return {
    pid: child.pid ?? -1,
    problems,
    exited,
    get lines() {
      return lines;
    },
    onBackendLine: (listener) => void backendListeners.push(listener),
    onHarnessLine: (listener) => void harnessListeners.push(listener),
    fromBackend(text) {
      lines += 1;
      if (!gone && child.stdin.writable) child.stdin.write(text + "\n");
    },
    send(op, fields = {}) {
      lines += 1;
      write({ t: "harness", op, ...fields });
    },
    quiet() {
      if (gone) return Promise.reject(new Error("the core host has stopped"));
      const id = nextQuiet++;
      return new Promise<CoreQuiet>((resolveQuiet, reject) => {
        const timer = realSetTimeout(() => {
          quiets.delete(id);
          reject(new Error("the core host never said whether it was quiet"));
        }, 30_000);
        quiets.set(id, (quiet) => {
          realClearTimeout(timer);
          resolveQuiet(quiet);
        });
        write({ t: "harness", op: "quiet", id });
      });
    },
    async close() {
      ending = true;
      child.stdin.end();
      await stopped(10_000);
    },
    async kill() {
      ending = true;
      child.kill("SIGKILL");
      await stopped(10_000);
    },
  };
}

/** The earlier of two due times, either of which may be none. */
function earliest(a: number | null, b: number | null): number | null {
  if (a === null) return b;
  if (b === null) return a;
  return Math.min(a, b);
}

// ─── The backend ───

/** The modules a backend is started from, imported afresh at every start (`vi.resetModules`), as a relaunch would. */
interface BackendModules {
  startMain: typeof import("../startMain.js").startMain;
  createShellPlatform: typeof import("../platform/shell.js").createShellPlatform;
  createShellLink: typeof import("../shell/link.js").createShellLink;
  clearHandlerRegistry: typeof import("../ipc/registry.js").clearHandlerRegistry;
}

/**
 * What the backend started that the core owns this launch (rule 1): `createEngine` while the
 * configuration says the core owns `core`. Kept on globalThis, as the ids are, because the mock
 * factory that notes it runs in a module graph of its own.
 */
const NODE_LOOPS = Symbol.for("eo.scenarioNodeLoops");
function nodeLoops(): string[] {
  const holder = globalThis as unknown as Record<symbol, string[] | undefined>;
  holder[NODE_LOOPS] ??= [];
  return holder[NODE_LOOPS];
}

/**
 * `coreOwned`: the core owns `core`, so the backend's own engine is the loop's second owner.
 * `startMain` still starts it until the spine lands (rust/W7D.md, S5), so it is noted rather
 * than refused: the scenario runs to its end and fails on that note.
 */
async function freshModules(coreOwned = false): Promise<BackendModules> {
  vi.resetModules();
  if (coreOwned) {
    vi.doMock("../engine.js", async (importOriginal) => {
      const actual = await importOriginal<typeof import("../engine.js")>();
      return {
        ...actual,
        createEngine: (...args: Parameters<typeof actual.createEngine>) => {
          nodeLoops().push("createEngine");
          return actual.createEngine(...args);
        },
      };
    });
  } else {
    vi.doUnmock("../engine.js");
  }
  // What this machine calls itself to an organisation's record (`thisMachineName`, its hostname),
  // which a recording would otherwise carry from whichever machine made it.
  vi.doMock("../managed/serverClient.js", async (importOriginal) => ({ ...(await importOriginal<typeof import("../managed/serverClient.js")>()), thisMachineName: () => "scenario-desktop" }));
  const [main, platform, link, registry] = await Promise.all([import("../startMain.js"), import("../platform/shell.js"), import("../shell/link.js"), import("../ipc/registry.js")]);
  return { startMain: main.startMain, createShellPlatform: platform.createShellPlatform, createShellLink: link.createShellLink, clearHandlerRegistry: registry.clearHandlerRegistry };
}

interface Backend {
  invoke(channel: string, payload: unknown, window: string): Promise<unknown>;
  event(event: Record<string, unknown>): void;
  /** Cuts the backend off: its link output is ignored from now on. */
  detach(): void;
  /** Resolves once every Platform call it made has been recorded (`Traffic.deferred`). */
  recorded(): Promise<void>;
  stop(): Promise<void>;
}

interface Traffic {
  pushes: { channel: string; payload: unknown }[];
  effects: unknown[];
  calls: { method: string; args: unknown }[];
  /** Every line either way, for quiescence. */
  lines: number;
  /** Platform calls made and answered but not recorded yet: work in flight, for quiescence. */
  deferred: number;
  /** What the core asked of a Node backend (`askedOfNode`), once each, in the order first asked. */
  node: string[];
}

/**
 * A line the core host wrote for a backend, named as what it asks of Node: the channel it
 * forwards (`forwarded items:list`), or the question it asks and, for the pack or an MCP tool,
 * the method, the tool or the channel (`asked pack scheduling.answers`, `asked mcpTool tickets_list`,
 * `asked mcpDispatch skills:save`); null
 * for anything else (a reply, an effect, an event). `packCalls` keeps each pack call's method by
 * its call number, so a cancel names the method it cancels. In `rust` each is a failure
 * (`headlessCore`); in `mixed` each is kept with the run (`ScenarioRun.askedOfNode`), which is what
 * `rust` meets once the core boots (rust/W8.md, H1).
 */
function askedOfNode(line: Record<string, unknown>, packCalls: Map<number, string>): string | null {
  if (line.t === "invoke") return `forwarded ${String(line.channel)}`;
  if (line.t !== "ask") return null;
  const question = String(line.question);
  const args = typeof line.args === "object" && line.args !== null ? (line.args as Record<string, unknown>) : {};
  if (question === "pack") {
    if (typeof args.cancel === "number") return `asked pack to cancel ${packCalls.get(args.cancel) ?? `call ${String(args.cancel)}`}`;
    const method = `${String(args.kind)}.${String(args.method)}`;
    if (typeof args.call === "number") packCalls.set(args.call, method);
    return `asked pack ${method}`;
  }
  if (question === "mcpTool") return `asked mcpTool ${String(args.name)}`;
  if (question === "mcpDispatch") return `asked mcpDispatch ${String(args.channel)}`;
  return `asked ${question}`;
}

/**
 * The shell's side of what the person does, which a backend's link reaches: what a Platform call
 * is answered with, what a close request was decided, and whether the backend has asked to quit.
 */
interface Person {
  /** The button pressed when the backend next asks `askQuestion`, from a `closeRequested` step: its index. */
  pressing: number | null;
  /** A `closeRequested` waiting for the backend's `decided`, by its id. */
  deciding: Map<number, (prevented: boolean) => void>;
  /** The backend called `quit` or `exit`: the shell closes its link, and it is gone. */
  quit: boolean;
}

/** A Platform call's answer, as the windows and the person give it: nothing chosen, unless a question is being answered. */
function answerCall(person: Person, method: string): unknown {
  if (method === "quit" || method === "exit") person.quit = true;
  if (method !== "askQuestion" || person.pressing === null) return null;
  const pressed = person.pressing;
  person.pressing = null;
  return pressed;
}

/** What a backend's link said of a `closeRequested`: the decision a step waits for. */
function decided(person: Person, line: Record<string, unknown>): void {
  const id = Number(line.id);
  const waiting = person.deciding.get(id);
  person.deciding.delete(id);
  waiting?.(line.prevented === true);
}

/** The buttons of "Agents are still working", in order (startMain.ts, `showActiveRunsDialog`). */
const QUIT_CHOICES: readonly QuitChoice[] = ["keep-open", "close-when-finished", "cancel-and-close"];

/**
 * A backend on the scenario's data directory, its link answered by the harness (`ts`) or run
 * through the core host (`mixed`), which then answers it as the shell does.
 */
async function startBackend(userDataPath: string, traffic: Traffic, ready: { opened: boolean }, host: CoreHost | null, keychain: ShellHello["keychain"], person: Person, coreOwned: boolean): Promise<Backend> {
  const modules = await freshModules(coreOwned);
  const toBackend = new PassThrough();
  const fromBackend = new PassThrough();
  const waiting = new Map<number, (result: unknown) => void>();
  let attached = true;
  /** Records every Platform call still waiting to be (the core host's branch below): when the core is gone. */
  let recordAll = (): void => undefined;
  /** Resolves once no Platform call is waiting to be recorded. */
  let whenRecorded = (): Promise<void> => Promise.resolve();
  const send = (line: object): void => {
    traffic.lines += 1;
    toBackend.write(JSON.stringify(line) + "\n");
  };
  if (host === null) {
    readLines(fromBackend).on("line", (text) => {
      if (!attached) return;
      traffic.lines += 1;
      const line = JSON.parse(text) as Record<string, unknown>;
      if (line.t === "call") {
        const method = String(line.method);
        traffic.calls.push({ method, args: line.args ?? null });
        // The shell's answers: no window choice is ever made, and a question is dismissed unless
        // a `closeRequested` step says which button the person presses.
        send({ t: "reply", id: line.id, value: answerCall(person, method) });
        if (method === "openUserInterface") ready.opened = true;
      }
      if (line.t === "decided") decided(person, line);
      if (line.t === "result") waiting.get(line.id as number)?.(line.result);
      if (line.t === "push") traffic.pushes.push({ channel: String(line.channel).replace(/^push:/, ""), payload: line.payload ?? null });
    });
  } else {
    // The core host is the shell: every line the backend writes goes to it, and what it writes
    // back is either for the backend, verbatim, or for the windows and the person, who are
    // this harness. The answers are the same ones.
    //
    // Except a Platform call (a dialog, a notification, the window): that is the windows' to
    // answer, and the windows are this harness, so it is answered here, as `ts` answers it, and
    // the host is told it was made (`called`). Sent through the host, its answer would come a
    // pipe's round trip later than in the recording, and the backend's startup is not
    // indifferent to that: `engine.start()` waits on `openUserInterface`, and whether the agent
    // write bridge is listening by then decides what a reconciled run is given.
    //
    // Recorded in the order the backend caused it, though. The notifier's reads are the core's
    // (`core.notifier.refresh`), and what a read shows (a badge, a notification) is a call the
    // core makes a pipe's round trip after the backend asked for it, where the TypeScript makes it
    // before its next line runs. A Platform call the backend makes after asking for a read — the
    // `quit` that follows the badge a finished run asks for, under "Close when finished" — is
    // therefore recorded once the core has answered every read asked before it, and so after
    // whatever those reads showed: the order the TypeScript records.
    const reads = new Set<unknown>();
    const unrecorded: { after: Set<unknown>; call: { method: string; args: unknown } }[] = [];
    let flushedAll: (() => void)[] = [];
    const recordWaiting = (): void => {
      while (unrecorded.length > 0 && [...(unrecorded[0]?.after ?? [])].every((id) => !reads.has(id))) {
        const next = unrecorded.shift();
        if (next === undefined) break;
        traffic.calls.push(next.call);
        traffic.deferred -= 1;
        traffic.lines += 1;
      }
      if (unrecorded.length === 0) {
        for (const done of flushedAll) done();
        flushedAll = [];
      }
    };
    recordAll = (): void => {
      reads.clear();
      recordWaiting();
    };
    whenRecorded = () => (unrecorded.length === 0 ? Promise.resolve() : new Promise<void>((done) => flushedAll.push(done)));
    readLines(fromBackend).on("line", (text) => {
      if (!attached) return;
      traffic.lines += 1;
      const line = JSON.parse(text) as Record<string, unknown>;
      if (line.t === "call" && !String(line.method).startsWith("core.")) {
        const method = String(line.method);
        const call = { method, args: line.args ?? null };
        if (reads.size === 0 && unrecorded.length === 0) {
          traffic.calls.push(call);
        } else {
          traffic.deferred += 1;
          unrecorded.push({ after: new Set(reads), call });
        }
        send({ t: "reply", id: line.id, value: answerCall(person, method) });
        if (method === "openUserInterface") ready.opened = true;
        host.send("called", { method, args: line.args ?? null });
        return;
      }
      if (line.t === "call" && String(line.method).startsWith("core.notifier.")) reads.add(line.id);
      host.fromBackend(text);
    });
    const packCalls = new Map<number, string>();
    host.onBackendLine((text) => {
      if (!attached) return;
      traffic.lines += 1;
      toBackend.write(text + "\n");
      // The core's answer to a read comes after whatever the read showed.
      const line = JSON.parse(text) as Record<string, unknown>;
      // What Node answers for the core, which `rust` will have to answer itself.
      const asked = askedOfNode(line, packCalls);
      if (asked !== null && !traffic.node.includes(asked)) traffic.node.push(asked);
      if (line.t === "reply" && reads.delete(line.id)) recordWaiting();
    });
    host.onHarnessLine((line) => {
      if (!attached) return;
      traffic.lines += 1;
      // A Platform call the core made itself (the notifier's badge, the canvas window): the
      // windows' to perform, as a backend's call is, and nothing is read back.
      if (line.op === "perform") traffic.calls.push({ method: String(line.method), args: line.args ?? null });
      if (line.op === "call") answerHostCall(host, traffic, person, line);
      if (line.op === "decided") decided(person, line);
      if (line.op === "result") waiting.get(line.id as number)?.(line.result);
      if (line.op === "push") traffic.pushes.push({ channel: String(line.channel).replace(/^push:/, ""), payload: line.payload ?? null });
      // The core's own nudge (rust/W7D.md, F1): observed here, on its side, as the backend's
      // handlers' nudges are observed on theirs, in order with the backend lines around it.
      if (line.op === "effect") traffic.effects.push(line.effect);
    });
  }
  const hello: ShellHello = {
    t: "hello",
    userDataPath,
    version: "9.9.9",
    isPackaged: false,
    resourcesPath: null,
    platform: "linux",
    keychain,
    window: { fullScreen: false, canvas: false, online: true },
  };
  const link = modules.createShellLink(toBackend, fromBackend);
  // Through the core host, which adds the `rustOwns` it was started with, as the shell does.
  if (host === null) send(hello);
  else host.send("hello", { hello });
  const loopsBefore = nodeLoops().length;
  const main = modules.startMain(modules.createShellPlatform({ link, hello: await link.hello, resources: sourceTreeResources() }));
  // Rule 1 holds a launch the core owns `core` in: one a kill switch gave the loop back to
  // (`start`'s `rustOff`) starts the backend's own engine, as it should.
  if (!main.rust.has("core")) nodeLoops().length = loopsBefore;
  const stopObserving = main.observeEffects((effect) => traffic.effects.push(effect));
  let nextId = 1;
  return {
    invoke(channel, payload, window) {
      const id = nextId++;
      return new Promise((resolveResult) => {
        waiting.set(id, resolveResult);
        const invoke = { id, window, channel, ...(payload === undefined ? {} : { payload }) };
        if (host === null) send({ t: "invoke", ...invoke });
        else host.send("invoke", invoke);
      });
    },
    event(event) {
      if (host === null) send({ t: "event", ...event });
      else host.send("event", { event });
    },
    detach() {
      attached = false;
      stopObserving();
      // Nothing will answer the reads now: what waited on them is recorded as it stands.
      recordAll();
    },
    recorded: () => whenRecorded(),
    async stop() {
      stopObserving();
      await main.stop();
      // What the backend said on its way out is still on its way through the core host: a
      // quiescence query is answered after every line before it.
      if (host !== null) await host.quiet().catch(() => undefined);
      recordAll();
      modules.clearHandlerRegistry();
      attached = false;
    },
  };
}

/**
 * A Platform call the core host hands the windows to answer (LINK.md, `call` … `reply`): one the
 * core made itself and reads back. Answered as a backend's is, and recorded the same way.
 */
function answerHostCall(host: CoreHost, traffic: Traffic, person: Person, line: Record<string, unknown>): void {
  const method = String(line.method);
  traffic.calls.push({ method, args: line.args ?? null });
  host.send("reply", { id: line.id, value: answerCall(person, method) });
}

/**
 * `rust`: the core host is the shell and the backend both, so nothing relays a backend's lines.
 * What it still writes for one is something the core does not yet do itself: each is a failure
 * that names it — the channel forwarded, the question asked and, for the pack or an MCP tool, the
 * method or the tool (rust/W8.md: a seam nothing answers fails loudly, naming the method) —
 * answered at once (an error result, an error answer, a close let through) so nothing waits on a
 * backend that is not there. Each is said once, however often it is asked (the tick asks the pack
 * for its scheduling answers every time it runs).
 */
function headlessCore(host: CoreHost, traffic: Traffic, ready: { opened: boolean }, person: Person, keychain: ShellHello["keychain"], userDataPath: string, failures: string[]): Backend {
  const waiting = new Map<number, (result: unknown) => void>();
  let attached = true;
  const absent = (what: string): string => `\`rust\`: the core host ${what}, and there is no Node backend to do it`;
  const fail = (what: string): string => {
    const failure = absent(what);
    if (!failures.includes(failure)) failures.push(failure);
    return failure;
  };
  const packCalls = new Map<number, string>();
  host.onBackendLine((text) => {
    if (!attached) return;
    traffic.lines += 1;
    const line = JSON.parse(text) as Record<string, unknown>;
    const asked = askedOfNode(line, packCalls);
    if (asked !== null && !traffic.node.includes(asked)) traffic.node.push(asked);
    switch (line.t) {
      case "invoke": {
        const failure = fail(asked ?? "forwarded a channel");
        host.fromBackend(JSON.stringify({ t: "result", id: line.id, result: { ok: false, error: { message: failure } } }));
        return;
      }
      case "ask": {
        const failure = fail(asked ?? "asked a question");
        host.fromBackend(JSON.stringify({ t: "answered", id: line.id, error: failure }));
        return;
      }
      case "event":
        if (line.name === "closeRequested") {
          fail("asked whether to close");
          host.fromBackend(JSON.stringify({ t: "decided", id: line.id, prevented: false }));
        }
        return;
      default:
        // `hello`, and replies to calls no backend made: nothing to answer.
        return;
    }
  });
  host.onHarnessLine((line) => {
    if (!attached) return;
    traffic.lines += 1;
    const method = String(line.method);
    if (line.op === "perform") traffic.calls.push({ method, args: line.args ?? null });
    // The core's own way out (rust/W8.md D1): the shell closes the host's input on it, as on a
    // backend's `quit`.
    if (line.op === "perform" && (method === "quit" || method === "exit")) person.quit = true;
    if (line.op === "call") answerHostCall(host, traffic, person, line);
    if ((line.op === "perform" || line.op === "call") && method === "openUserInterface") ready.opened = true;
    if (line.op === "decided") decided(person, line);
    if (line.op === "result") waiting.get(line.id as number)?.(line.result);
    if (line.op === "push") traffic.pushes.push({ channel: String(line.channel).replace(/^push:/, ""), payload: line.payload ?? null });
    if (line.op === "effect") traffic.effects.push(line.effect);
    if (line.op === "stopped") stopped.get(line.id as number)?.();
  });
  /** `stop`s waiting for the host's `stopped`, by id. */
  const stopped = new Map<number, () => void>();
  let nextStop = 1;
  const hello: ShellHello = { t: "hello", userDataPath, version: "9.9.9", isPackaged: false, resourcesPath: null, platform: "linux", keychain, window: { fullScreen: false, canvas: false, online: true } };
  host.send("hello", { hello });
  let nextId = 1;
  return {
    invoke(channel, payload, window) {
      const id = nextId++;
      return new Promise((resolveResult) => {
        waiting.set(id, resolveResult);
        host.send("invoke", { id, window, channel, ...(payload === undefined ? {} : { payload }) });
      });
    },
    event(event) {
      host.send("event", { event });
    },
    detach() {
      attached = false;
    },
    recorded: () => Promise.resolve(),
    // `RunningMain.stop()`, the core's (`core.quit.stop`): what it stops is observed, as a
    // backend's stop is, until the host says it has stopped, or has gone.
    async stop() {
      const id = nextStop++;
      const done = new Promise<void>((resolveStop) => stopped.set(id, resolveStop));
      host.send("stop", { id });
      await Promise.race([done, host.exited]);
      stopped.delete(id);
      attached = false;
    },
  };
}

// ─── An organisation's record server ───

/** The operator's bearer a scenario's record server is configured with: what `recordServer` `invoke`s present. */
export const RECORD_OPERATOR_TOKEN = "scenario-record-operator-token";

interface RecordServerRun {
  server: RunningServer;
  /** `http://127.0.0.1:<port>`: what `$RECORD_SERVER` stands for. */
  address: string;
  /** The port it bound first, which it binds again when it is started again. */
  port: number;
  /** The harness's own connection to its database, for observing and `$latest`. */
  side: DbHandle;
  /** Its module graph's handler registry, emptied when it stops. */
  clearHandlerRegistry: () => void;
  stopped: boolean;
}

/**
 * The network between the desktops and the record server (`$RECORD_SERVER`): every connection
 * forwarded to the server's port, unless the scenario has taken the network away (`unreachable`),
 * when a connection is closed as it opens and every open one is cut. Below HTTP, so the backend's
 * `fetch` and the Rust core's client (rust/W7D.md, S12b) both meet a network that is gone, as a
 * desktop does, rather than only a `fetch` the harness intercepts.
 */
interface RecordGate {
  server: TcpServer;
  port: number;
  open: Set<Socket>;
}

async function startRecordGate(target: () => number | null, cut: () => boolean): Promise<RecordGate> {
  const open = new Set<Socket>();
  const server = createTcpServer((socket) => {
    const port = target();
    if (cut() || port === null) {
      socket.destroy();
      return;
    }
    const upstream = tcpConnect({ host: "127.0.0.1", port });
    open.add(socket);
    open.add(upstream);
    const done = (): void => {
      socket.destroy();
      upstream.destroy();
      open.delete(socket);
      open.delete(upstream);
    };
    socket.on("error", done).on("close", done);
    upstream.on("error", done).on("close", done);
    socket.pipe(upstream);
    upstream.pipe(socket);
  });
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
  const address = server.address();
  if (address === null || typeof address === "string") throw new Error("the record gate has no port");
  return { server, port: address.port, open };
}

/** Every connection through the gate cut, as the network going does. */
function cutRecordGate(gate: RecordGate): void {
  for (const socket of [...gate.open]) socket.destroy();
  gate.open.clear();
}

async function closeRecordGate(gate: RecordGate): Promise<void> {
  cutRecordGate(gate);
  await new Promise<void>((resolve) => gate.server.close(() => resolve()));
}

// ─── A run ───

export interface ScenarioRun {
  timeline: Timeline;
  /** Every oracle's complaint, and anything else that makes the run wrong. */
  failures: string[];
  /**
   * What the core asked of a Node backend, once each, in the order first asked (`askedOfNode`):
   * in `mixed`, what Node still answers for it; in `rust`, each one is also a failure.
   */
  askedOfNode: string[];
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

/** The fake Jira's address while a scenario serves one: what `$FAKE_JIRA` stands for. */
let fakeJiraUrl = "";
/** The record server's address once a scenario has started one: what `$RECORD_SERVER` stands for. */
let recordServerUrl = "";

/**
 * Where a module run by a scenario says it is waiting on purpose (`$MODULE_WAITING`): a file named
 * after the module host's pid. A module that overruns its step's time limit is blocked in real
 * time while EO's limit is virtual, and a child process alive and unknown to the harness is work
 * still going on; one that wrote its pid here is not (`fingerprint`), as a fake CLI waiting for a
 * release is not.
 */
let moduleWaitingDir = "";
/**
 * A scenario's repository at `path` (`Scenario.repositories`): `main` with a README, and each of
 * `branches` one commit on from it adding its files, `main` checked out at the end. Git runs on
 * the harness's fixed PATH with no configuration of this machine's, under a pinned author and date.
 */
function makeScenarioRepository(path: string, branches: Record<string, Record<string, string>>, remote = false): void {
  const when = "2026-11-01T09:00:00Z";
  const env = {
    PATH: "/usr/bin:/bin",
    HOME: path,
    GIT_CONFIG_NOSYSTEM: "1",
    GIT_CONFIG_GLOBAL: "/dev/null",
    GIT_AUTHOR_NAME: "Scenario",
    GIT_AUTHOR_EMAIL: "scenario@example.com",
    GIT_AUTHOR_DATE: when,
    GIT_COMMITTER_NAME: "Scenario",
    GIT_COMMITTER_EMAIL: "scenario@example.com",
    GIT_COMMITTER_DATE: when,
  };
  const git = (...args: string[]): void => {
    execFileSync("git", ["-c", "commit.gpgsign=false", ...args], { cwd: path, env, stdio: "pipe", windowsHide: true });
  };
  mkdirSync(path, { recursive: true });
  git("init", "-q", "-b", "main");
  writeFileSync(join(path, "README.md"), "# scenario\n");
  git("add", "-A");
  git("commit", "-q", "-m", "initial");
  for (const [branch, files] of Object.entries(branches)) {
    git("checkout", "-q", "-b", branch, "main");
    for (const [file, text] of Object.entries(files)) {
      mkdirSync(dirname(join(path, file)), { recursive: true });
      writeFileSync(join(path, file), text);
    }
    git("add", "-A");
    git("commit", "-q", "-m", `work on ${branch}`);
  }
  git("checkout", "-q", "main");
  // Its `origin` (`ScenarioRepository.remote`, rust/W8.md P2b): a bare repository beside it,
  // holding `main`, for a pull request's branch to be pushed to.
  if (remote) {
    git("init", "-q", "--bare", "-b", "main", `${path}.git`);
    git("remote", "add", "origin", `${path}.git`);
    git("push", "-q", "origin", "main");
  }
}

/**
 * The stub `gh` and `glab` (`Scenario.forge`, rust/W8.md P2b), a POSIX shell script either side
 * runs through its own CLI runner: each call numbered under `$EO_SCENARIO_FORGE`, its CLI, its
 * argv one file per argument and the file `--body-file` names copied; then the answer scripted
 * for that number, or exit 97 where there is none.
 */
const FORGE_STUB = String.raw`#!/bin/sh
state="$EO_SCENARIO_FORGE"
count=0
[ -f "$state/count" ] && count=$(cat "$state/count")
count=$((count + 1))
printf '%s' "$count" > "$state/count"
call="$state/calls/$count"
mkdir -p "$call"
basename "$0" | tr -d '
' > "$call/cli"
index=0
previous=""
for arg in "$@"; do
  index=$((index + 1))
  printf '%s' "$arg" > "$call/arg.$index"
  if [ "$previous" = "--body-file" ]; then cp "$arg" "$call/body"; fi
  previous="$arg"
done
printf '%s' "$index" > "$call/argc"
answer="$state/answers/$count"
if [ ! -d "$answer" ]; then
  echo "the scenario's forge has no answer scripted for call $count" >&2
  exit 97
fi
[ -f "$answer/stdout" ] && cat "$answer/stdout"
[ -f "$answer/stderr" ] && cat "$answer/stderr" >&2
exit "$(cat "$answer/code")"
`;

/** The stub forge's answers written where it reads them, and its two CLIs in `bin`. */
function makeScenarioForge(state: string, bin: string, script: ForgeScript): void {
  mkdirSync(join(state, "calls"), { recursive: true });
  script.answers.forEach((scripted, index) => {
    const directory = join(state, "answers", String(index + 1));
    mkdirSync(directory, { recursive: true });
    if (scripted.stdout !== undefined) writeFileSync(join(directory, "stdout"), scripted.stdout);
    if (scripted.stderr !== undefined) writeFileSync(join(directory, "stderr"), scripted.stderr);
    writeFileSync(join(directory, "code"), String(scripted.code ?? 0));
  });
  for (const cli of ["gh", "glab"]) {
    writeFileSync(join(bin, cli), FORGE_STUB);
    chmodSync(join(bin, cli), 0o755);
  }
}

/** The calls the stub forge took after the first `seen`, as it kept them. */
function forgeCalls(state: string, seen: number): ForgeCall[] {
  const count = existsSync(join(state, "count")) ? Number(readFileSync(join(state, "count"), "utf8")) : 0;
  const calls: ForgeCall[] = [];
  for (let number = seen + 1; number <= count; number += 1) {
    const call = join(state, "calls", String(number));
    const argc = Number(readFileSync(join(call, "argc"), "utf8"));
    const argv = Array.from({ length: argc }, (_, arg) => readFileSync(join(call, `arg.${arg + 1}`), "utf8"));
    const body = join(call, "body");
    calls.push({
      cli: readFileSync(join(call, "cli"), "utf8"),
      // The body file's temporary path is this run's.
      argv: argv.map((arg, index) => (argv[index - 1] === "--body-file" ? "<body>" : arg)),
      body: existsSync(body) ? readFileSync(body, "utf8") : null,
    });
  }
  return calls;
}

/** The stand-in for the repository indexer's binary (`Scenario.indexer`). */
const FAKE_INDEXER = join(REPOSITORY, "apps/desktop/src/main/testing/fakeCodeWiki.mjs");

/**
 * The fake indexer where EO keeps the one it downloads: `<userData>/repositoryIntelligence`, in
 * the directory of the version the developer pack pins. Spelled here rather than asked of the
 * pack, which the harness does not reach into: when the pin moves, EO finds nothing cached,
 * asks the network for the new one, and the scenario fails on the refused request. A file of its
 * own that runs the fake where it lives, as a managed runtime's stand-in is.
 */
function plantFakeIndexer(userData: string): void {
  const directory = join(userData, "repositoryIntelligence", "codewiki@0.2.1");
  mkdirSync(directory, { recursive: true });
  const binary = join(directory, "codewiki");
  writeFileSync(binary, `#!/usr/bin/env node\nimport(${JSON.stringify(pathToFileURL(FAKE_INDEXER).href)});\n`);
  chmodSync(binary, 0o755);
}

/** The backend's home directory (`$SCENARIO_HOME`): a folder that exists, for a folder workspace to name. */
let scenarioHome = "";

/** `$FAKE_CLAUDE`, `$FAKE_CODEX`, `$FAKE_JIRA`, `$RECORD_SERVER`, `$MODULE_WAITING` and `$SCENARIO_HOME` in a scenario's rows, statements and payloads, which are this machine's. */
function placeholders(text: string): string {
  return text.split("$MODULE_WAITING").join(moduleWaitingDir).split("$SCENARIO_HOME").join(scenarioHome).split("$FAKE_CLAUDE").join(FAKE_CLAUDE).split("$FAKE_CODEX").join(FAKE_CODEX).split("$FAKE_JIRA").join(fakeJiraUrl).split("$RECORD_SERVER").join(recordServerUrl);
}

/**
 * The keychain a scenario's backend is started with: Linux's `basic_text`, which Electron reports
 * unavailable, unless the scenario talks to Jira, whose tokens need a keychain that reads — then
 * a keyring's `v11` key, as a desktop with libsecret has.
 */
/** What a spawned CLI was told of EO's administrative MCP host: its `.mcp.json`'s URL, and its bearer. */
function mcpToldTo(fake: FakeProcess): { url: string | null; bearer: string | null } {
  let launch: { argv?: unknown; env?: Record<string, string> } = {};
  try {
    launch = JSON.parse(readFileSync(join(fake.dir, "log.jsonl"), "utf8").split("\n")[0] ?? "{}") as typeof launch;
  } catch {
    // Nothing logged yet.
  }
  let url: string | null = null;
  for (const arg of Array.isArray(launch.argv) ? (launch.argv as unknown[]) : []) {
    if (typeof arg !== "string" || !arg.endsWith(".mcp.json")) continue;
    try {
      const servers = (JSON.parse(readFileSync(arg, "utf8")) as { mcpServers?: Record<string, { url?: unknown }> }).mcpServers ?? {};
      const admin = servers["eo_admin"]?.url;
      if (typeof admin === "string") url = admin;
    } catch {
      // Not one EO wrote.
    }
  }
  return { url, bearer: launch.env?.["EO_ADMIN_TOKEN"] ?? null };
}

/** One request to an MCP host (`McpStep`), and what a client reads of the answer. */
async function mcpRequest(url: string, bearer: string | null, session: string | undefined, step: McpStep): Promise<{ status: number; session?: string; events?: unknown[]; body?: unknown }> {
  const target = new URL(url);
  const method = step.method ?? "POST";
  const body = step.body === undefined ? undefined : JSON.stringify(step.body);
  const headers: Record<string, string> = { host: target.host };
  if (method !== "DELETE") headers.accept = method === "GET" ? "text/event-stream" : "application/json, text/event-stream";
  if (body !== undefined) {
    headers["content-type"] = "application/json";
    headers["content-length"] = String(Buffer.byteLength(body));
  }
  if (bearer !== null) headers.authorization = `Bearer ${bearer}`;
  if (session !== undefined) headers["mcp-session-id"] = session;
  const answer = await new Promise<{ status: number; type: string; session: string | undefined; text: string }>((resolve, reject) => {
    const req = httpRequest({ host: target.hostname, port: Number(target.port), method, path: target.pathname, headers, setHost: false }, (res) => {
      const chunks: Buffer[] = [];
      const type = String(res.headers["content-type"] ?? "");
      const opened = res.headers["mcp-session-id"];
      const named = typeof opened === "string" ? opened : undefined;
      // A GET's stream does not end: what it opened is the answer.
      if (method === "GET" && res.statusCode === 200) {
        res.destroy();
        resolve({ status: 200, type, session: named, text: "" });
        return;
      }
      res.on("data", (chunk: Buffer) => chunks.push(chunk));
      res.on("end", () => resolve({ status: res.statusCode ?? 0, type, session: named, text: Buffer.concat(chunks).toString("utf8") }));
      res.on("error", reject);
    });
    req.on("error", reject);
    if (body !== undefined) req.write(body);
    req.end();
  });
  const out: { status: number; session?: string; events?: unknown[]; body?: unknown } = { status: answer.status };
  if (answer.session !== undefined) out.session = answer.session;
  if (answer.type.startsWith("text/event-stream")) {
    out.events = answer.text
      .split("\n\n")
      .filter((block) => block.startsWith("event: message"))
      .map((block) => {
        const event = JSON.parse(block.split("\n").find((line) => line.startsWith("data: "))?.slice(6) ?? "null") as { result?: { tools?: { name: string }[] } };
        if (step.summary === "toolNames" && event.result?.tools !== undefined) return { ...event, result: { tools: event.result.tools.map((tool) => tool.name) } };
        return event;
      });
  } else if (answer.text !== "") {
    try {
      out.body = JSON.parse(answer.text) as unknown;
    } catch {
      out.body = answer.text;
    }
  }
  return out;
}

function keychainFor(scenario: Scenario): ShellHello["keychain"] {
  const v10 = linuxBasicKey().toString("base64");
  if (scenario.jira === undefined && scenario.keyring !== true) return { scheme: "linux", v10, v11: null, backend: "basic_text", available: false };
  return { scheme: "linux", v10, v11: linuxKeyringKey("scenario keyring").toString("base64"), backend: "gnome_libsecret", available: true };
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

/**
 * The tables observed: `OBSERVED_TABLES`, and what the jobs subsystem writes (rust/CORE.md W1),
 * so `mixed:jobs` is held to every row the TypeScript's loops wrote.
 */
const JOB_TABLES: Record<string, string[]> = {
  job_occurrences: ["id"],
  job_events: ["id"],
  job_watch_states: ["job_id"],
  job_watch_checks: ["id"],
  attachments: ["id"],
};
const TABLES: Record<string, string[]> = { agents: ["id"], ...OBSERVED_TABLES, ...JOB_TABLES };

/** In-flight `fetch` calls to the loopback, their bodies' reads included, for quiescence. */
const fetches = { inFlight: 0 };

/**
 * Modules the backend is loading through Vitest's module runner, for quiescence.
 *
 * Every start re-imports the backend (`vi.resetModules`), so the first time a launch takes a path
 * that imports a module lazily — the Claude Agent SDK on its first dispatch
 * (providers/claudeSdk.ts), the MCP SDK when a host starts — that `import()` is a round trip to
 * Vitest's main process for the module's transform, over the worker's RPC channel. Nothing of it
 * shows in this process's resources (the channel is a pipe that is always open), and under load
 * the main process can take tens of milliseconds to answer: long enough for three quiet rounds to
 * pass with the run's row written and its CLI not yet spawned, and for that step to be observed
 * without it (`notification-once`, rust/CORE.md's H1 note). So the runner's own calls are counted
 * while they are in flight, as `fetches` are.
 */
const moduleLoads = { inFlight: 0 };
/** The worker RPC calls the module runner makes to load a module (vitest's module runner: `rpc().fetch`, `resolve`). */
const MODULE_RPC = new Set(["fetch", "resolve", "fetchWarmModules"]);

/**
 * Counts the module runner's in-flight calls on Vitest's worker RPC until the returned function
 * puts it back. The runner reads `__vitest_worker__.rpc` afresh for every call, so a proxy put
 * there sees each one; where there is no such state (a Vitest without it), nothing is counted.
 */
function countModuleLoads(): () => void {
  const state = (globalThis as { __vitest_worker__?: { rpc?: object } }).__vitest_worker__;
  const original = state?.rpc;
  if (state === undefined || original === undefined) return () => undefined;
  moduleLoads.inFlight = 0;
  state.rpc = new Proxy(original, {
    get(target, name, receiver) {
      const value: unknown = Reflect.get(target, name, receiver);
      if (typeof name !== "string" || !MODULE_RPC.has(name) || typeof value !== "function") return value;
      const call = value as (...args: unknown[]) => unknown;
      return (...args: unknown[]): unknown => {
        const result = call(...args);
        if (result === null || typeof result !== "object" || typeof (result as { then?: unknown }).then !== "function") return result;
        moduleLoads.inFlight += 1;
        const settled = (): void => {
          moduleLoads.inFlight -= 1;
        };
        (result as Promise<unknown>).then(settled, settled);
        return result;
      };
    },
  });
  return () => {
    state.rpc = original;
    moduleLoads.inFlight = 0;
  };
}

/** libuv requests that mean an operation has not finished yet (`process.getActiveResourcesInfo`). */
const IN_FLIGHT = /^(FSReq|FileHandle|GetAddrInfo|GetNameInfo|QueryReqWrap|ConnectWrap|ShutdownWrap|WriteWrap|Immediate$)/;

/**
 * A payload's `"$latest:<table>"` strings as the id of that table's newest row: what a window
 * would have read off the screen it is showing (the run it cancels, the question it answers).
 */
function resolveLatest(db: Db, value: unknown, previous: unknown = null): unknown {
  if (typeof value === "string") {
    const answered = /^\$answer:([A-Za-z]+)$/.exec(value);
    if (answered) {
      const data = (previous as { data?: Record<string, unknown> } | null)?.data;
      const field = data?.[answered[1] ?? ""];
      if (field === undefined) throw new Error(`${value}: the previous answer has no such field`);
      return field;
    }
    const match = /^\$latest:([a-z_]+)$/.exec(value);
    if (!match) return placeholders(value);
    const row = db.get<{ id: string }>(sql.raw(`SELECT id FROM "${match[1] ?? ""}" ORDER BY rowid DESC LIMIT 1`));
    if (!row) throw new Error(`${value}: the table is empty`);
    return row.id;
  }
  if (Array.isArray(value)) return value.map((entry) => resolveLatest(db, entry, previous));
  if (value !== null && typeof value === "object") return Object.fromEntries(Object.entries(value).map(([key, entry]) => [key, resolveLatest(db, entry, previous)]));
  return value;
}

/**
 * What the harness reads to know whether anything is still happening. In `mixed`, the core host
 * too: what it last said of itself, and its children, held to the rule the backend's are.
 */
function fingerprint(side: Db, traffic: Traffic, stepDir: string, fakes: Map<string, FakeProcess>, core: { host: CoreHost; quiet: CoreQuiet } | null, jira: FakeJira | null, registry: FakeRegistry | null): { text: string; settled: boolean } {
  const version = side.get<{ data_version: number }>(sql`PRAGMA data_version`)?.data_version ?? 0;
  const parts: string[] = [String(version), String(traffic.lines), String(traffic.pushes.length), String(traffic.effects.length)];
  let settled = true;
  // A Platform call made and answered, waiting to be recorded after the reads asked before it.
  if (traffic.deferred > 0) settled = false;
  // A request to the fake Jira, from either side, is work in flight until it is answered and the
  // answer read; what the TypeScript does with an answer it has read is the next write it makes.
  if (jira !== null) {
    parts.push(`jira:${jira.busy}:${fetches.inFlight}`);
    if (jira.busy > 0 || fetches.inFlight > 0) settled = false;
  }
  // The same of the fake npm registry: a download in flight is work, whichever side fetches it.
  if (registry !== null) {
    parts.push(`registry:${registry.busy}:${fetches.inFlight}`);
    if (registry.busy > 0 || fetches.inFlight > 0) settled = false;
  }
  for (const name of readdirSync(stepDir).sort()) {
    const path = join(stepDir, name);
    if (name.endsWith(".jsonl")) parts.push(`${name}:${statSync(path).size}`);
    if (!/^(claude|codex)-\d+$/.test(name)) continue;
    let state = "starting";
    let consumed = 0;
    try {
      ({ state, consumed } = JSON.parse(readFileSync(join(path, "state"), "utf8")) as { state: string; consumed: number });
    } catch {
      // Not written yet: still starting.
    }
    // A fake polls for its releases: one released and not yet taken is a line still to come,
    // however `waiting` it says it is.
    let released = 0;
    try {
      released = statSync(join(path, "release")).size;
    } catch {
      // Nothing released yet.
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
    if (alive && !fake?.orphaned && ((state !== "idle" && state !== "waiting") || (state === "waiting" && released > consumed))) settled = false;
    // An idle or waiting fake sleeps until something wakes it (fakeStep.mjs: a release, which
    // the line above counts, or its stdin), so the kernel's running it means something arrived
    // and it has not read it yet: a line EO wrote (its handshake after a spawn, a steer, an
    // interrupt) is in the pipe, which nothing else shows, and under load the fake can wait tens
    // of milliseconds for a CPU to read it. Not quiet until it has. A steer reaches a turn that
    // is waiting for its next release, so `waiting` counts as `idle` does (rust/W8.md, H1).
    if (alive && fake !== undefined && !fake.orphaned && (state === "idle" || state === "waiting") && /^[RD]$/.test(processState(fake.pid))) settled = false;
    // A fake that has ended and is not yet reaped: whatever started it has not heard it end, and
    // what it does on hearing (the turn's failure, a CLI exiting on its own) is still to come. A
    // fake EO started is a child of this process, whose children are counted below, but one a
    // provider host started (W6) is that host's, which nothing below looks inside; and a fake
    // woken at once by its release (fakeStep.mjs) can end within the few milliseconds three
    // quiet rounds take (rust/W8.md, H1: `attempt-limit-guard` under `core`).
    if (fake !== undefined && !fake.orphaned && processState(fake.pid) === "Z") settled = false;
  }
  // A module the backend is still loading (`moduleLoads`): what it does next waits on it.
  parts.push(`modules:${moduleLoads.inFlight}`);
  if (moduleLoads.inFlight > 0) settled = false;
  // Work in flight inside this process that nothing else shows: a read of the process table
  // (process/processTree.ts) is hundreds of file reads and changes nothing until they are done.
  const resources = process.getActiveResourcesInfo();
  if (DEBUG) process.stderr.write(`resources ${JSON.stringify(resources)}\n`);
  if (resources.some((resource) => IN_FLIGHT.test(resource))) settled = false;
  const known = new Set([...fakes.values()].map((fake) => fake.pid));
  const children = childProcesses();
  // A child that has ended, been reaped and left the process table, whose end this process has
  // not finished hearing yet: its handle is still open (`ProcessWrap`) with no live child behind
  // it. What the backend does on its 'close' — a module stopped at its time limit parking its run
  // and freeing the slot — is still to come.
  const handles = resources.filter((resource) => resource === "ProcessWrap").length;
  const living = [...children.values()].filter((state) => state !== "Z").length;
  parts.push(`handles:${handles}:${living}`);
  if (handles > living) settled = false;
  if (core !== null) {
    known.add(core.host.pid);
    for (const [pid, state] of childProcesses(core.host.pid)) children.set(pid, state);
    const { busy, calls, pending, activity, nextDue } = core.quiet;
    parts.push(`core:${core.host.lines}:${activity}:${busy}:${calls}:${pending}:${String(nextDue)}`);
    if (busy > 0) settled = false;
  }
  for (const [pid, state] of children) {
    parts.push(`${pid}:${state}`);
    if (state === "Z") settled = false;
    else if (!known.has(pid) && !isProviderHost(pid) && !(state === "S" && existsSync(join(moduleWaitingDir, String(pid))))) settled = false;
  }
  return { text: parts.join("|"), settled };
}

/**
 * The Rust provider host a `provider-claude` configuration's backend starts (W6), which is a
 * child of this process as the backend is part of it: known, as the core host is. Its own
 * children are the fake CLIs, each known by its step directory.
 */
let providerHostBinary: string | null = null;

/** What every provider host the backend started says of its work in flight (W6). */
async function providerHostsQuiet(): Promise<{ text: string; busy: boolean }> {
  const hosts = (globalThis as { __EO_PROVIDER_HOSTS__?: Set<{ quiet(): Promise<{ busy: number; lines: number } | null> }> }).__EO_PROVIDER_HOSTS__;
  const said: string[] = [];
  let busy = false;
  for (const host of hosts ?? []) {
    const quiet = await host.quiet();
    if (quiet === null) continue;
    said.push(`${quiet.busy}:${quiet.lines}`);
    if (quiet.busy > 0) busy = true;
  }
  return { text: said.join(","), busy };
}

function isProviderHost(pid: number): boolean {
  if (providerHostBinary === null) return false;
  try {
    return readFileSync(`/proc/${pid}/cmdline`, "utf8").split("\0")[0] === providerHostBinary;
  } catch {
    return false;
  }
}

export interface RunOptions {
  /** `ts` unless said. */
  configuration?: Configuration;
  /** `eo-core-host`, for a `mixed` configuration (`buildCoreHost`). */
  coreHost?: string;
}

/**
 * The machine's temporary directory and environment, as this module found them. A scenario's
 * scratch directory is made in the machine's, never under the `TMPDIR` an earlier run left set:
 * a run vitest gave up on (its timeout) goes on in the background, and whenever it ends it
 * removes its own scratch directory, which must hold no other run's (rust/W8.md, H1: a timed-out
 * `decide-and-delete` took the runs after it with it). Each run's directory is `mkdtemp`'s own, so
 * no run removes another's, in this worker or beside another process's.
 */
const MACHINE_TMP = tmpdir();
const MACHINE_ENV: NodeJS.ProcessEnv = { ...process.env };
/**
 * The run that holds this worker's process-wide state — its environment, fake timers, console
 * spies and the module's own globals — and restores it when it ends. A run that started while
 * another still held it (one that timed out) takes the machine's environment as what it restores,
 * and the run it took over from, ending later, leaves all of that alone and removes only what is
 * its own.
 */
let heldBy: symbol | null = null;

export async function runScenario(scenario: Scenario, options: RunOptions = {}): Promise<ScenarioRun> {
  const owns = ownsOf(options.configuration ?? "ts");
  const coreHost = options.coreHost;
  // `rust`: no Node backend at all, unless a launch sets a kill switch (`start`'s `rustOff`).
  // A core that owns `core` owns the loop, so a backend beside it must not start its own.
  const headless = options.configuration === "rust";
  const coreOwned = owns?.includes("core") === true;
  if (owns !== null && coreHost === undefined) throw new Error(`${scenario.name}: ${String(options.configuration)} needs eo-core-host (buildCoreHost)`);
  const scratch = mkdtempSync(join(MACHINE_TMP, "eo-scenario-"));
  const userData = join(scratch, "EO");
  const home = join(scratch, "home");
  const bin = join(scratch, "bin");
  const stepDir = join(scratch, "step");
  moduleWaitingDir = join(stepDir, "module-waiting");
  scenarioHome = home;
  for (const directory of [userData, home, bin, stepDir, moduleWaitingDir]) mkdirSync(directory, { recursive: true });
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
  // The fake CLIs as EO's managed runtimes, where a scenario asks (`Scenario.managedRuntimes`):
  // what a side call runs, since it belongs to no agent and so to no agent's configured executable.
  for (const backend of scenario.managedRuntimes ?? []) {
    const spec = RUNTIMES[backend];
    const version = versionFor(spec, process.platform, process.arch);
    if (version === null) throw new Error(`${scenario.name}: no ${backend} version is pinned for this machine, so no managed runtime can stand in`);
    const directory = installDirectory(runtimeRoot(userData), spec, version);
    mkdirSync(directory, { recursive: true });
    // A file of its own, as an unpacked runtime's is (a link is not one to `resolveRuntime`),
    // that runs the fake where it lives, so the fake still finds the files beside it.
    const binary = join(directory, spec.binaryName(process.platform));
    writeFileSync(binary, `#!/usr/bin/env node\nimport(${JSON.stringify(pathToFileURL(FAKE_CLIS[backend]).href)});\n`);
    chmodSync(binary, 0o755);
  }
  // The scenario's git repositories (`Scenario.repositories`, rust/W8.md P1a), committed under a
  // pinned author and date so their commits are the recording's.
  for (const repository of scenario.repositories ?? []) makeScenarioRepository(join(home, repository.name), repository.branches, repository.remote === true);
  // The stub forge (`Scenario.forge`, rust/W8.md P2b), first on the PATH beside the fake CLIs.
  const forgeState = join(scratch, "forge");
  if (scenario.forge !== undefined) makeScenarioForge(forgeState, bin, scenario.forge);
  let forgeSeen = 0;
  // The fake indexer in EO's cache (`Scenario.indexer`, rust/W8.md P3b).
  if (scenario.indexer === true) plantFakeIndexer(userData);
  // Loaded once before anything runs: Node keeps it for the life of the worker, so the first
  // scenario does not spend a second compiling it at a moment the harness cannot see (a module
  // being evaluated holds no request open), and every scenario finds it the same way.
  await import(pathToFileURL(join(sdkPackage, "sdk.mjs")).href);

  // The Rust provider host, for a configuration that runs Claude's adapter in it (W6): found
  // before this machine's environment is put aside, and named to the backend on globalThis.
  const rustClaude = !headless && owns?.includes("provider-claude") === true;
  const rustProviders = rustClaude || (!headless && owns?.includes("provider-codex") === true);
  // In `rust` the core host starts its own, and the backend of a launch with a kill switch set
  // starts one where the switch leaves the providers Rust's (`EO_RUST_OFF=core` does, rust/W8.md,
  // L1): named, so it is the one this harness knows and asks whether it is quiet. One started by
  // this worker's earlier backends lives as long as the worker (one host per Node process): known,
  // so it is not taken for work.
  const providerHost = rustProviders || headless ? rustProviderHostPath() : null;
  if (rustProviders && providerHost === null) throw new Error(`${scenario.name}: ${String(options.configuration)} needs rust/eo-provider-host (pnpm rust:provider-host, or EO_PROVIDER_HOST)`);
  (globalThis as { __EO_PROVIDER_HOST__?: string | undefined }).__EO_PROVIDER_HOST__ = providerHost ?? undefined;
  providerHostBinary = providerHost;
  // `rust`: what a launch with no Node hands its agents, read as the launch with Node hands it, so
  // the recording holds it to the same servers (rust/W8.md L1b). A bundle's host names its own.
  const launches = headless && !PACKAGED_CORE_HOST ? nodeFreeLaunches(scenario.name, providerHost) : undefined;

  // A machine of its own: nothing of this one's environment reaches the backend or its children.
  // No SHELL, so EO asks no login shell for a PATH (process/searchPath.ts) and the agents' PATH
  // is this one plus EO's fixed folders, the same on every Linux machine.
  const savedEnv = heldBy === null ? { ...process.env } : { ...MACHINE_ENV };
  const run = Symbol(scenario.name);
  heldBy = run;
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
    // rust/W8.md R1: `ported.registryFold.test.ts`'s cases gathered from a run, by the backend's
    // `packAnswers` with the core host handing it every `registry.*` call (`shell/coreLoop.ts`).
    ...(MACHINE_ENV.EO_REGISTRY_CAPTURE ? { EO_REGISTRY_CAPTURE: MACHINE_ENV.EO_REGISTRY_CAPTURE } : {}),
    // rust/W8.md R2: the provider host's turn lines written down (`EO_PROVIDER_LINES`).
    ...(MACHINE_ENV.EO_PROVIDER_LINES ? { EO_PROVIDER_LINES: MACHINE_ENV.EO_PROVIDER_LINES } : {}),
    // Where the stub forge keeps its calls and finds its answers (rust/W8.md P2b).
    ...(scenario.forge === undefined ? {} : { EO_SCENARIO_FORGE: forgeState }),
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
  // A loopback request is counted until it is answered, and each read of its body until it is
  // read (`fetches`), so quiescence waits for the TypeScript to have heard the fake Jira out.
  const realFetch = globalThis.fetch;
  fetches.inFlight = 0;
  const counted = async (pending: Promise<Response>): Promise<Response> => {
    fetches.inFlight += 1;
    try {
      const response = await pending;
      for (const method of ["text", "json", "arrayBuffer", "blob"] as const) {
        const read = response[method].bind(response) as () => Promise<unknown>;
        Object.defineProperty(response, method, {
          value: async () => {
            fetches.inFlight += 1;
            try {
              return await read();
            } finally {
              fetches.inFlight -= 1;
            }
          },
        });
      }
      return response;
    } finally {
      fetches.inFlight -= 1;
    }
  };
  const fetchSpy = vi.spyOn(globalThis, "fetch").mockImplementation((input, init) => {
    const url = new URL(input instanceof Request ? input.url : String(input));
    const toRecord = recordServerUrl !== "" && url.origin === new URL(recordServerUrl).origin;
    // The record's push stream (`PUSH_STREAM_PATH`) is never opened: a push is a frame on a socket
    // that arrives in real time, whenever it does, and the sync it starts would land at whichever
    // virtual moment the harness had reached by then. Without it a desktop hears the record on its
    // ticks, which is what a push only hurries, and its push client backs off on virtual timers.
    if (toRecord && url.pathname === PUSH_STREAM_PATH) return Promise.reject(new TypeError("fetch failed"));
    // The record server while the network between it and the desktop is gone (`unreachable`):
    // refused as a connection that cannot be made is, with undici's words. The operator, on the
    // server's own network, still reaches it.
    const operator = (init?.headers as Record<string, string> | undefined)?.authorization === `Bearer ${RECORD_OPERATOR_TOKEN}`;
    if (recordUnreachable && !operator && toRecord) return Promise.reject(new TypeError("fetch failed"));
    if (url.hostname === "127.0.0.1" || url.hostname === "localhost" || url.hostname === "[::1]") return counted(realFetch(input, init));
    // npm's registry is the fake one when the scenario serves one, as the core host is told.
    if (url.origin === "https://registry.npmjs.org" && registry !== null) return counted(realFetch(`${registry.url}${url.pathname}${url.search}`, init));
    failures.push(`the backend reached for the network: ${url.origin}`);
    return Promise.reject(new Error(`the scenario harness allows no network (${url.origin})`));
  });
  spies.push(fetchSpy);

  const stopCountingModuleLoads = countModuleLoads();
  resetScenarioIds();
  vi.useFakeTimers({ toFake: ["Date", "setTimeout", "clearTimeout", "setInterval", "clearInterval", "setImmediate", "clearImmediate"], now: scenario.start });

  const normalise = normaliser({ scratch, repository: REPOSITORY, node: process.execPath, ...(launches === undefined ? {} : { launches }) });
  const traffic: Traffic = { pushes: [], effects: [], calls: [], lines: 0, deferred: 0, node: [] };
  const fakes = new Map<string, FakeProcess>();
  const before = new Map<string, Map<string, Row>>();
  const observations: Observation[] = [];
  let probesSeen = 0;
  // What the stub forge was asked since the last observation (rust/W8.md P2b).
  const takeForgeCalls = (): ForgeCall[] => {
    const calls = forgeCalls(forgeState, forgeSeen);
    forgeSeen += calls.length;
    return calls;
  };
  /** The previous invoke's answer, which `"$answer:<field>"` reads. */
  let lastAnswer: unknown = null;
  // The MCP hosts a scenario talks to (`McpStep`): the external one as the last `mcp:*` answer
  // described it, the administrative one as a spawned CLI was told, and each one's last session.
  let mcpExternal: { port: number; token: string } | null = null;
  let mcpAdminUrl: string | null = null;
  const mcpSessions = new Map<string, string>();
  let backend: Backend | null = null;
  let host: CoreHost | null = null;
  /** Whether this launch spawned no Node backend: `rust`, with no kill switch set (rust/W8.md, L1). */
  let nodeFree = false;
  /** What the process table under a Node-free launch's core host was found to run (`nodeDescendants`). */
  const nodeSeen = new Map<number, string | null>();
  const hostProblems: string[] = [];
  const orphans: Backend[] = [];
  const dbPath = join(userData, "eo.db");
  const person: Person = { pressing: null, deciding: new Map(), quit: false };
  let nextCloseRequest = 1;
  /** The organisation's record server, once a `recordServer` step has started one. */
  let record: RecordServerRun | null = null;
  /** Whether the desktop's requests to the record fail as though the network were gone (`unreachable`). */
  let recordUnreachable = false;
  /** The network the desktop reaches the record server over, once one is serving (`RecordGate`). */
  let gate: RecordGate | null = null;
  const recordBefore = new Map<string, Map<string, Row>>();
  nodeLoops().length = 0;

  // The fake Jira, when the scenario talks to one: served before the rows that name it are written.
  let jira: FakeJira | null = null;
  if (scenario.jira !== undefined) {
    jira = await startFakeJira(scenario.jira.routes);
    fakeJiraUrl = jira.url;
  }
  // The fake npm registry, when the scenario serves one: its tarballs built before anything asks.
  let registry: FakeRegistry | null = null;
  if (scenario.registry !== undefined) registry = await startFakeRegistry(scenario.registry.packages, scratch, placeholders);
  // What each fake CLI answers its sign-in probe with until a sign-in through it succeeds.
  if (scenario.cli.claude?.auth !== undefined) writeFileSync(join(stepDir, "auth-claude"), scenario.cli.claude.auth);
  if (scenario.cli.codex?.auth !== undefined) writeFileSync(join(stepDir, "auth-codex"), scenario.cli.codex.auth);
  const keychain = keychainFor(scenario);
  // What the scenario names besides (`Scenario.observe`), on the desktop and on a record server.
  const optional: Record<string, string[]> = {};
  for (const table of scenario.observe ?? []) {
    const columns = OPTIONAL_TABLES[table];
    if (columns === undefined) throw new Error(`${scenario.name}: ${table} is not a table a scenario can observe (OPTIONAL_TABLES)`);
    optional[table] = columns;
  }
  const observed: Record<string, string[]> = { ...TABLES, ...(scenario.jira === undefined ? {} : JIRA_TABLES), ...optional };
  const recordObserved: Record<string, string[]> = { ...OBSERVED_TABLES, ...optional };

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
  // Each Jira connection's token where `credentials.ts` keeps it, encrypted by the keychain the
  // backend is given.
  if (scenario.jira !== undefined) {
    const store = createOsCryptStore({
      scheme: "linux",
      v10: Buffer.from(keychain.v10 ?? "", "base64"),
      v11: keychain.v11 === null ? null : Buffer.from(keychain.v11, "base64"),
      backend: keychain.backend,
      available: keychain.available,
    });
    mkdirSync(join(userData, "credentials"), { recursive: true });
    for (const [connection, token] of Object.entries(scenario.jira.tokens)) writeFileSync(join(userData, "credentials", `jira-${connection}.bin`), store.encryptString(token));
  }
  const side: DbHandle = openDb(dbPath);
  for (const [table, columns] of Object.entries(observed)) before.set(table, new Map(rowsOf(side.db, table).map((row) => [keyOf(row, columns), row])));

  const discoverFakes = (): void => {
    for (const name of readdirSync(stepDir)) {
      if (!/^(claude|codex)-\d+$/.test(name) || fakes.has(name)) continue;
      const pidFile = join(stepDir, name, "pid");
      if (!existsSync(pidFile)) continue;
      // A pid that is not one yet is not taken: pid 0 would signal this whole process group.
      const pid = Number(readFileSync(pidFile, "utf8"));
      if (!Number.isInteger(pid) || pid <= 0) continue;
      const [kind, number] = name.split("-");
      fakes.set(name, { dir: join(stepDir, name), name: `${kind}#${number}`, pid, seen: 0, run: null, orphaned: false });
    }
  };

  /**
   * The backend called `quit` (or `exit`): the shell closes its link, and `shell/index.ts` exits
   * the process on that. Nothing of it runs again — its timers are gone and its link is cut, as a
   * crash's are — and the core host goes with the shell. Its agents' trees were ended on the way
   * out (the shutdown coordinator), so the fake CLIs are left as they are.
   *
   * Every fake timer in this process is cleared, as a crash clears them: a record server's too,
   * which a scenario quitting beside one starts again.
   */
  async function exitIfQuit(): Promise<void> {
    if (!person.quit) return;
    person.quit = false;
    if (backend === null) return;
    // What the backend asked of the core before it quit is done before the shell closes (the
    // core answers it while its link is still open), and recorded before the quit itself.
    await settle(backend.recorded());
    const now = Date.now();
    vi.clearAllTimers();
    vi.setSystemTime(now);
    backend.detach();
    orphans.push(backend);
    backend = null;
    await endHost("close");
  }

  async function quiesce(): Promise<void> {
    let stable = 0;
    let last = "";
    // What the last rounds saw, to say why it never went quiet: the fingerprint, whether it was
    // settled, and how far the next timer was.
    const seen: string[] = [];
    for (let round = 0; round < 4000; round++) {
      await exitIfQuit();
      await vi.advanceTimersByTimeAsync(0);
      await realDelay(round < 4 ? 1 : 5);
      // In `mixed`, the core host fires its timers due now, as the line above fires Node's.
      const core = host === null ? null : { host, quiet: await host.quiet() };
      const providers = await providerHostsQuiet();
      discoverFakes();
      const now = fingerprint(side.db, traffic, stepDir, fakes, core, jira, registry);
      now.text += `|providers:${providers.text}`;
      if (nodeFree && core !== null) strayNode(core.host.pid);
      // The record server's writes, in this process: its database moving is work going on.
      if (record !== null) now.text += `|record:${String(record.side.db.get<{ data_version: number }>(sql`PRAGMA data_version`)?.data_version ?? 0)}`;
      // A request on its way to the record server, or its answer on its way back, is work: time
      // waits for it, as it waits for the core's, which is the core's own until it is answered.
      if (record !== null && fetches.inFlight > 0) now.settled = false;
      if (providers.busy) now.settled = false;
      const due = earliest(nextTimerAt(), core?.quiet.nextDue ?? null);
      if (DEBUG) process.stderr.write(`quiesce ${String(now.settled)} ${now.text}\n`);
      seen.push(`${now.settled ? "settled" : "unsettled"}, next timer ${due === null ? "none" : `${String(due - Date.now())} ms away`}: ${now.text}`);
      if (seen.length > 6) seen.shift();
      if (now.settled && now.text === last && (due === null || due > Date.now())) {
        stable += 1;
        if (stable >= 3) return;
      } else {
        stable = 0;
      }
      last = now.text;
    }
    throw new Error(`${scenario.name}: the backend never went quiet. Its last rounds:\n${seen.join("\n")}`);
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

  /**
   * Virtual time to `target`, timer by timer. In `mixed` the next timer is whichever side's is
   * due first, and the core host's clock is moved to that instant before Node's, so a call the
   * backend makes from a timer reads the time the backend does; the host's own timers due then
   * fire at the quiescence that follows.
   */
  async function advance(ms: number): Promise<void> {
    const target = Date.now() + ms;
    for (let fired = 0; fired < 50_000; fired++) {
      const next = earliest(nextTimerAt(), host === null ? null : (await host.quiet()).nextDue);
      if (next === null || next > target) break;
      host?.send("time", { now: Math.max(next, Date.now()) });
      await vi.advanceTimersByTimeAsync(Math.max(0, next - Date.now()));
      await quiesce();
    }
    if (Date.now() < target) {
      host?.send("time", { now: target });
      await vi.advanceTimersByTimeAsync(target - Date.now());
    }
  }

  /**
   * `rust`: a failure for each Node under a Node-free launch's core host that is neither
   * `node moduleHost.mjs`, which is how a module runs (rust/W8.md, L1), nor one of this harness's
   * own: a fake CLI or step from this directory, or a script in the scenario's scratch directory
   * (a managed runtime standing in for a CLI, the stub forge).
   */
  function strayNode(root: number): void {
    const scratchReal = realpathSync(scratch);
    for (const { script } of nodeDescendants(root, nodeSeen)) {
      if (basename(script) === "moduleHost.mjs") continue;
      if ([here, scratch, scratchReal].some((allowed) => script.startsWith(allowed + "/"))) continue;
      const stray = `\`rust\`: Node ran ${script.replace(REPOSITORY, "<repo>")} beside the core, where a launch with no kill switch set runs only \`node moduleHost.mjs\` (rust/W8.md, L1)`;
      if (!failures.includes(stray)) failures.push(stray);
    }
  }

  async function start(rustOff?: string): Promise<void> {
    const ready = { opened: false };
    // `rust`: a launch spawns no Node unless a kill switch is set, when it is the launch with
    // Node it was before the lift (rust/W8.md, L1).
    nodeFree = headless && rustOff === undefined;
    // `rust`: a launch while the last one's core host still runs, which a quit nothing performed
    // would leave. The core performs its own quit since D1, and the harness closes the host on
    // it, so this is a guard: a failure that names it, and that host ended here, so it is not
    // left running beside this one, or beside the next scenario's, where a child nobody knows
    // keeps the harness from ever going quiet (rust/W8.md P3a).
    if (headless && host !== null) {
      const lingering = `\`rust\`: EO was launched again while the core host it launched before was still running: nothing ended it on quit`;
      if (!failures.includes(lingering)) failures.push(lingering);
      backend?.detach();
      backend = null;
      await endHost("kill");
    }
    if (owns !== null && coreHost !== undefined) {
      const resources = sourceTreeResources();
      host = startCoreHost({
        binary: coreHost,
        owns,
        start: Date.now(),
        // A core host run from a bundle finds its own (rust/W8.md N1).
        ...(PACKAGED_CORE_HOST ? {} : { prompts: resources.prompts, node: process.execPath, moduleHost: resources.moduleHost }),
        ...(registry === null ? {} : { npmRegistry: registry.url }),
        ...(rustOff === undefined ? {} : { rustOff }),
        ...(nodeFree ? { backend: false } : {}),
        // The shell's environment, which holds no kill switch (rust/W8.md L1b).
        ...(nodeFree && launches !== undefined ? { env: withoutKillSwitches(process.env) } : {}),
      });
    }
    if (nodeFree && host !== null) {
      // The core is the backend: it boots itself and opens the window (rust/W8.md, B1). If it
      // does not, the start is over once it has gone quiet without opening one.
      backend = headlessCore(host, traffic, ready, person, keychain, userData, failures);
      await quiesce();
      // A failure, not the end of the run: what fails behind it is what each scenario is
      // waiting on (coreNotYet.json's `rust` reasons).
      const unopened = `\`rust\`: the core host went quiet without opening the window: its boot stopped short of \`openUserInterface\` (rust/W8.md, B1)`;
      if (!ready.opened && !failures.includes(unopened)) failures.push(unopened);
      return;
    }
    backend = await startBackend(userData, traffic, ready, host, keychain, person, coreOwned);
    await settle(
      (async () => {
        while (!ready.opened) await realDelay(2);
      })(),
    );
  }

  /** Ends the core host, if there is one, and keeps what it found wrong. */
  async function endHost(how: "close" | "kill"): Promise<void> {
    if (host === null) return;
    const ending = host;
    host = null;
    await (how === "close" ? ending.close() : ending.kill());
    hostProblems.push(...ending.problems);
  }

  function fakeNamed(name: string): FakeProcess {
    discoverFakes();
    const fake = [...fakes.values()].find((candidate) => candidate.name === name);
    if (!fake) throw new Error(`${scenario.name}: no fake CLI called ${name} has started`);
    return fake;
  }

  /** What changed in the record server's observed tables since the last observation. */
  function recordDeltas(server: RecordServerRun): Record<string, TableDelta> {
    const deltas: Record<string, TableDelta> = {};
    for (const [table, columns] of Object.entries(recordObserved)) {
      const rows = rowsOf(server.side.db, table);
      deltas[table] = delta(recordBefore.get(table) ?? new Map(), rows, columns);
      recordBefore.set(table, new Map(rows.map((row) => [keyOf(row, columns), row])));
    }
    return deltas;
  }

  /** `recordServer`: an organisation's record server started, asked as its operator, or stopped. */
  async function recordServer(step: RecordServerStep): Promise<unknown> {
    switch (step.action) {
      case "start": {
        if (record !== null && !record.stopped) throw new Error(`${scenario.name}: the record server is already serving`);
        const directory = join(scratch, "record");
        const fresh = record === null;
        if (fresh) {
          mkdirSync(directory, { recursive: true });
          // As the desktop's database is made: migrated, born under today's defaults, guarded and seeded.
          const seeding = openDb(join(directory, "eo.db"));
          runMigrations(seeding.db, sourceTreeResources().migrations);
          settleDailyBudgetNotice(seeding.db);
          guardRunEvents(seeding.db);
          seeding.db.run(sql`PRAGMA foreign_keys = OFF`);
          for (const { table, rows } of step.seed ?? []) for (const row of rows) insert(seeding.db, table, row);
          for (const statement of step.sql ?? []) seeding.db.run(sql.raw(placeholders(statement)));
          for (const [key, value] of Object.entries(step.settings ?? {})) {
            seeding.db.run(sql`DELETE FROM app_settings WHERE key = ${key}`);
            insert(seeding.db, "app_settings", settingRow(key, value, Date.now()));
          }
          seeding.close();
        } else if (step.seed !== undefined || step.sql !== undefined || step.settings !== undefined) {
          throw new Error(`${scenario.name}: a record server started again keeps its database, so it takes no seed`);
        }
        // A module graph of its own, as a server is a process of its own: its registry, its
        // prompts and its providers are not the desktop's. Its engine is its own to start, so
        // the desktop's rule-1 note is not on it.
        vi.resetModules();
        vi.doUnmock("../engine.js");
        const [{ startServer }, registry] = await Promise.all([import("../server/start.js"), import("../ipc/registry.js")]);
        const started = startServer(
          // Started again, it serves where it served before, as an operator's server comes back on its
          // address: the desktops signed in to it are still pointed there.
          { host: "127.0.0.1", port: record?.port ?? 0, token: RECORD_OPERATOR_TOKEN, secretKey: Buffer.alloc(32, 7), userDataPath: directory, rendererDirectory: null, version: "9.9.9" },
          { resources: sourceTreeResources(), exit: () => undefined },
        );
        if (!started.ok) throw new Error(`${scenario.name}: the record server did not start: ${started.problem}`);
        const bound = await settle(
          (async () => {
            for (;;) {
              const address = started.server.platform.address();
              if (address !== null) return address;
              await realDelay(2);
            }
          })(),
        );
        const address = `http://${bound.host}:${String(bound.port)}`;
        // The desktop reaches it over the gate, kept across a restart as the port is.
        gate ??= await startRecordGate(
          () => (record === null || record.stopped ? null : record.port),
          () => recordUnreachable,
        );
        recordServerUrl = `http://127.0.0.1:${String(gate.port)}`;
        if (fresh) {
          record = { server: started.server, address, port: bound.port, side: openDb(join(directory, "eo.db")), clearHandlerRegistry: registry.clearHandlerRegistry, stopped: false };
          for (const [table, columns] of Object.entries(recordObserved)) recordBefore.set(table, new Map(rowsOf(record.side.db, table).map((row) => [keyOf(row, columns), row])));
        } else if (record !== null) {
          record = { ...record, server: started.server, address, clearHandlerRegistry: registry.clearHandlerRegistry, stopped: false };
        }
        return { address: recordServerUrl };
      }
      case "invoke": {
        if (record === null || record.stopped) throw new Error(`${scenario.name}: no record server is serving`);
        const payload = resolveLatest(record.side.db, step.payload, lastAnswer);
        const answer = await settle(
          fetch(`${record.address}/ipc/${step.channel}`, {
            method: "POST",
            headers: { "content-type": "application/json", authorization: `Bearer ${RECORD_OPERATOR_TOKEN}` },
            body: JSON.stringify({ payload }),
          }).then(async (response) => {
            const text = await response.text();
            try {
              return JSON.parse(text) as unknown;
            } catch {
              return { status: response.status, text };
            }
          }),
        );
        lastAnswer = answer;
        return answer;
      }
      case "stop": {
        if (record === null || record.stopped) throw new Error(`${scenario.name}: no record server is serving`);
        await stopRecordServer(record);
        return undefined;
      }
      case "unreachable":
      case "reachable": {
        if (record === null || record.stopped) throw new Error(`${scenario.name}: no record server is serving`);
        recordUnreachable = step.action === "unreachable";
        if (recordUnreachable && gate !== null) cutRecordGate(gate);
        return undefined;
      }
    }
  }

  async function stopRecordServer(server: RecordServerRun): Promise<void> {
    if (server.stopped) return;
    server.stopped = true;
    await settle(server.server.main.stop());
    await settle(server.server.platform.stopServing());
    server.server.release();
    server.clearHandlerRegistry();
  }

  function observe(index: number, answer: unknown): Observation {
    discoverFakes();
    const tables: Record<string, TableDelta> = {};
    for (const [table, columns] of Object.entries(observed)) {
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
      // A sign-in's child (`claude auth login`, `codex login`) inherits whatever its spawner's own
      // environment holds, and the Claude Agent SDK writes `CLAUDE_AGENT_SDK_VERSION` into this
      // process's environment on its first query (`process.env.CLAUDE_AGENT_SDK_VERSION = …` in
      // `query()`): the TypeScript SDK only, which the harness runs (`EO_RUST=off`) and a build
      // with the Rust bridge does not. It is the SDK's mark on the harness, not something EO
      // gives the CLI, so it is not observed there; the agents' own CLIs, which the SDK hands it
      // on purpose, still show it.
      const signIn = ["auth", "login"].includes(String((launch.argv as unknown[] | undefined)?.[0] ?? ""));
      // Where Claude's adapter runs in the Rust provider host, its CLI is started by the Rust SDK,
      // which names its own version where the TypeScript SDK named 0.3.329, as the Rust bridge in
      // production already does (claudeRustSdk.test.ts, KNOWN_DIFFERENCES): a difference in the
      // SDK's mark, not in what EO gives the CLI, so it is read as the TypeScript SDK's. In `rust`
      // the core host's own provider host starts it, the same Rust SDK (rust/W8.md P3a).
      const added = Object.fromEntries(
        Object.entries(env)
          .filter(([name, value]) => baseEnv[name] !== value && !(signIn && name === "CLAUDE_AGENT_SDK_VERSION"))
          .map(([name, value]): [string, string] => ((rustClaude || headless) && name === "CLAUDE_AGENT_SDK_VERSION" ? [name, TYPESCRIPT_SDK_VERSION] : [name, value]))
          .sort(([a], [b]) => a.localeCompare(b)),
      );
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
      ...(jira === null ? {} : { requests: jira.take() }),
      ...(record === null ? {} : { record: recordDeltas(record) }),
      ...(scenario.forge === undefined ? {} : { forge: takeForgeCalls() }),
    };
    return normalise(observation) as Observation;
  }

  async function perform(step: Step): Promise<unknown> {
    switch (step.do) {
      case "start":
        await start(step.rustOff);
        return undefined;
      case "invoke": {
        if (!backend) throw new Error("invoke before start");
        const answer = await settle(backend.invoke(step.channel, resolveLatest(side.db, step.payload, lastAnswer), step.window ?? "main"));
        lastAnswer = answer;
        const status = (answer as { data?: { listeningPort?: unknown; token?: unknown } } | null)?.data;
        if (step.channel.startsWith("mcp:") && status !== undefined) {
          mcpExternal = typeof status.listeningPort === "number" && typeof status.token === "string" ? { port: status.listeningPort, token: status.token } : null;
        }
        return answer;
      }
      case "mcp": {
        let url: string | null;
        let bearer: string | null;
        if (step.host === "external") {
          if (mcpExternal === null) throw new Error(`${scenario.name}: no mcp:* answer said the external host is listening`);
          url = `http://127.0.0.1:${mcpExternal.port}/mcp`;
          bearer = mcpExternal.token;
        } else {
          const told = mcpToldTo(fakeNamed(step.as ?? ""));
          if (told.url !== null) mcpAdminUrl = told.url;
          url = mcpAdminUrl;
          bearer = told.bearer;
          if (url === null) throw new Error(`${scenario.name}: no CLI has been told where the administrative host is`);
        }
        const session = step.session === false ? undefined : mcpSessions.get(step.host);
        const answer = await settle(mcpRequest(url, bearer, session, step));
        if (answer.session !== undefined) mcpSessions.set(step.host, answer.session);
        lastAnswer = answer;
        return answer;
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
        host?.send("sleep", { ms: step.ms });
        return undefined;
      case "wake":
        backend?.event({ name: "wake" });
        return undefined;
      case "online":
        backend?.event({ name: "state", fullScreen: false, canvas: false, online: step.online, mainWindow: true });
        return undefined;
      case "click":
        backend?.event({ name: "notificationClicked", id: step.notification });
        return undefined;
      case "window":
        backend?.event({ name: "state", fullScreen: false, canvas: step.canvas, online: true, mainWindow: step.mainWindow });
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
        // Frozen before the core goes: the provider host the core started ends with it and closes
        // the CLIs' input, and a CLI that read that close before it was frozen would have heard
        // the crash, which one in the backend's own process never does.
        discoverFakes();
        for (const fake of fakes.values()) {
          if (fake.orphaned || !running(fake.pid)) continue;
          process.kill(fake.pid, "SIGSTOP");
          fake.orphaned = true;
        }
        // The shell goes with its backend (shell.rs, `watch_exit`), and the core with the shell.
        await endHost("kill");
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
        await endHost("close");
        await start();
        return undefined;
      }
      case "closeRequested": {
        if (!backend) throw new Error("closeRequested before start");
        const id = nextCloseRequest++;
        person.pressing = QUIT_CHOICES.indexOf(step.answer);
        const prevented = new Promise<boolean>((resolveDecision) => person.deciding.set(id, resolveDecision));
        backend.event({ name: "closeRequested", id, kind: step.kind });
        return { prevented: await settle(prevented) };
      }
      case "recordServer":
        return recordServer(step);
    }
  }

  try {
    for (const [index, step] of scenario.steps.entries()) {
      let answer: unknown;
      try {
        answer = await perform(step);
      } catch (error) {
        // A step that cannot be performed — a fake CLI never started, a call never answered —
        // ends the run there: it fails, and the timeline up to it is kept to be read
        // (`EO_SCENARIO_DUMP`), observed once more as it stands.
        failures.push(`step ${index} (${step.do}) could not be performed: ${error instanceof Error ? error.message : String(error)}`);
        await quiesce().catch(() => undefined);
        observations.push(observe(index, undefined));
        break;
      }
      await quiesce();
      // A button the person meant for a question the backend never asked presses nothing later.
      person.pressing = null;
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
    await endHost("close");
    if (record !== null) {
      const server = record as RecordServerRun;
      try {
        await stopRecordServer(server);
      } catch (error) {
        failures.push(`stopping the record server failed: ${String(error)}`);
      }
      server.side.close();
    }
    side.close();
    await jira?.close();
    await registry?.close();
    if (gate !== null) await closeRecordGate(gate);
    // What the whole worker shares, only while this run still holds it (`heldBy`).
    if (heldBy === run) {
      vi.clearAllTimers();
      vi.useRealTimers();
      stopCountingModuleLoads();
      for (const spy of spies) spy.mockRestore();
      fakeJiraUrl = "";
      recordServerUrl = "";
      moduleWaitingDir = "";
      scenarioHome = "";
      vi.doUnmock("../engine.js");
      vi.doUnmock("../managed/serverClient.js");
      for (const name of Object.keys(process.env)) delete process.env[name];
      Object.assign(process.env, savedEnv);
      (globalThis as { __EO_PROVIDER_HOST__?: string | undefined }).__EO_PROVIDER_HOST__ = undefined;
      providerHostBinary = null;
      (globalThis as { __EO_PROVIDER_HOSTS__?: unknown }).__EO_PROVIDER_HOSTS__ = undefined;
      heldBy = null;
    }
    removeScratch(scratch);
  }

  const timeline: Timeline = { scenario: scenario.name, keys: observed, observations };
  failures.push(...checkTimeline(timeline));
  failures.push(...hostProblems);
  // Rule 1 (rust/CORE.md): what the core owns, the backend does not start.
  if (coreOwned && nodeLoops().length > 0) {
    failures.push(`rule 1: the backend started its own engine (${[...new Set(nodeLoops())].join(", ")}) though the core owns \`core\`: nothing in Rust owns the loop yet (rust/W7D.md, the flip)`);
  }
  nodeLoops().length = 0;
  for (const line of consoleErrors) if (line.includes(APPEND_ONLY)) failures.push(`invariant 3: ${line.split("\n")[0]}`);
  return { timeline, failures, askedOfNode: traffic.node };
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
