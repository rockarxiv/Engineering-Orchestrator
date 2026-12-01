import { execFileSync, spawn, type ChildProcess } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterAll, afterEach, beforeAll, describe, expect, it } from "vitest";
import { containmentAvailable } from "../process/cgroupContainment.js";
import { DESCENDANTS_SNIPPET, descendantPids, owed, running, sweepUp, type DescendantKind } from "../testing/escapingDescendants.js";
import { agentMcpLaunch, useMcpSupervisorBinary } from "./serviceConfig.js";
import { rustMcpSupervisorPath } from "./superviseStdioServerRust.js";

/**
 * `rust/eo-mcp-supervisor` is `superviseStdioServer.mjs`, ported (EO-151): both Claude and Codex
 * will launch it in that file's place around every delivered stdio server (invariant 12), so it
 * is held to that file, not to a description of it.
 *
 * Each scenario below runs the file under Node and the binary side by side, wrapping the same
 * stand-in server with the same arguments and the same environment, and drives both the same
 * way: what is sent, when stdin closes, what is killed. The two must write the same stdout and
 * stderr, byte for byte, exit the same way, hand the server the same environment and the same
 * bytes, and leave nothing running that the other would not — the server and everything it
 * started ended with them, by the backend going however it goes.
 *
 * The one difference neither can remove is Node's own: a spawn error Node *throws* rather than
 * reports (anything but EACCES, EAGAIN, EMFILE, ENFILE and ENOENT, and an empty command) reaches
 * no handler in the file, so Node prints the exception with a stack through its own sources and
 * the file's, and exits 1. The binary prints that exception's first line and exits 1; the
 * scenarios hold it to that line and that code.
 *
 * Skipped, saying so, where the binary is not built; failed instead with
 * `EO_REQUIRE_RUST_MCP_SUPERVISOR=1`. POSIX only: the scenarios check trees against a POSIX
 * process table, and on Windows the binary is opt-in (`rustMcpSupervisorPath`).
 */

const here = dirname(fileURLToPath(import.meta.url));
const SCRIPT = join(here, "superviseStdioServer.mjs");

const binary = rustMcpSupervisorPath();
if (!binary && process.env.EO_REQUIRE_RUST_MCP_SUPERVISOR === "1") {
  throw new Error("EO_REQUIRE_RUST_MCP_SUPERVISOR is set, but rust/eo-mcp-supervisor has not been built: run `node scripts/rust-mcp-supervisor.mjs`.");
}
const why = process.platform === "win32" ? "the scenarios read a POSIX process table" : !binary ? "rust/eo-mcp-supervisor is not built (node scripts/rust-mcp-supervisor.mjs)" : "";

/**
 * What runs the file: Electron's own Node, as EO runs it in production (`ELECTRON_RUN_AS_NODE=1`
 * on Electron's binary, `agentServer.ts`), so the binary is held to the Node a user's backend
 * really starts the file with; this test's Node only where Electron cannot be found.
 */
function fileRuntime(): { command: string; name: string } {
  try {
    const electron: unknown = createRequire(import.meta.url)("electron");
    if (typeof electron === "string" && existsSync(electron)) {
      const version = execFileSync(electron, ["-p", "process.version"], { env: { ...process.env, ELECTRON_RUN_AS_NODE: "1" }, encoding: "utf8", timeout: 30_000 }).trim();
      return { command: electron, name: `Electron's Node ${version}` };
    }
  } catch {
    // Not installed, or it would not start: this test's Node instead.
  }
  return { command: process.execPath, name: `this test's Node ${process.version} (Electron not found)` };
}
const runtime = why === "" ? fileRuntime() : { command: process.execPath, name: process.version };

/**
 * The environment both supervisors are started with: what a backend hands them in production,
 * where the launch carries `ELECTRON_RUN_AS_NODE=1` whichever of the two it starts — so the
 * server's environment can be compared between them.
 */
const supervisorEnv: NodeJS.ProcessEnv = { ...process.env, ELECTRON_RUN_AS_NODE: "1" };

/** dash names a failed `exec` by `$0`, which under containment is the cgroup, whose name holds the mark. */
const withoutMark = (text: string): string => text.replace(/eo-server-\d+-[0-9a-f-]{36}/g, "eo-server-<mark>");

type Implementation = "node" | "rust";
const BOTH: readonly Implementation[] = ["node", "rust"];

/** How long a supervisor gets to end what it wraps: a 500ms poll, the 2s grace, the 5s reap budget, and room. */
const REAP_BUDGET_MS = 10_000;

const sleep = (ms: number): Promise<void> => new Promise((resolve) => setTimeout(resolve, ms));

async function until(condition: () => boolean, ms: number, what: string): Promise<void> {
  const deadline = Date.now() + ms;
  while (!condition()) {
    if (Date.now() > deadline) throw new Error(`timed out waiting for ${what}`);
    await sleep(10);
  }
}

let scratch: string;
let stub: string;
let backend: string;
let started: ChildProcess[] = [];
let launched: number[] = [];

beforeAll(() => {
  scratch = mkdtempSync(join(tmpdir(), "eo-supervise-rust-"));
  stub = join(scratch, "stub.cjs");
  // A stand-in stdio server. `<dir> <mode> [extra]`: it records its environment and every byte
  // it is sent in <dir>, says it is up on stderr, and publishes its pid last, which is what the
  // scenarios wait on. Then, by mode:
  // - echo: writes back what it is sent, and exits on EOF, as a polite server does.
  // - quiet: reads and exits on EOF, writing nothing back.
  // - exit: writes back the first chunk, says so on stderr, and exits with code <extra>.
  // - die: writes back the first chunk and kills itself with signal <extra>.
  // - stubborn: ignores SIGTERM and EOF, as a server busy on a request might.
  // - tree: starts the descendants a pid-kill misses (`escapingDescendants.ts`) and lingers.
  // - tree-exit: the same, and exits with code <extra> 300ms after it is up.
  writeFileSync(
    stub,
    [
      "const fs = require('node:fs');",
      "const [dir, mode, extra] = process.argv.slice(2);",
      "fs.writeFileSync(dir + '/env.json', JSON.stringify(process.env));",
      "if (mode === 'tree' || mode === 'tree-exit') { const pidFile = dir + '/descendants';",
      DESCENDANTS_SNIPPET,
      "}",
      "if (mode === 'stubborn') process.on('SIGTERM', () => {});",
      "let first = true;",
      "process.stdin.on('data', (chunk) => {",
      "  fs.appendFileSync(dir + '/received', chunk);",
      "  if (mode === 'echo' || mode === 'tree' || mode === 'stubborn') process.stdout.write(chunk);",
      "  if (mode === 'exit' && first) process.stdout.write(chunk, () => { process.stderr.write('stub: exiting ' + extra + '\\n'); process.exit(Number(extra)); });",
      "  if (mode === 'die' && first) process.stdout.write(chunk, () => process.kill(process.pid, extra));",
      "  first = false;",
      "});",
      "if (mode === 'echo' || mode === 'quiet') process.stdin.on('end', () => process.exit(0));",
      "process.stdin.resume();",
      "setInterval(() => {}, 1000);",
      "if (mode === 'tree-exit') setTimeout(() => process.exit(Number(extra)), 300);",
      "process.stderr.write('stub: ready\\n');",
      "fs.writeFileSync(dir + '/pid', String(process.pid));",
    ].join("\n"),
  );
  backend = join(scratch, "backend.cjs");
  // A backend that starts the supervisor and never tidies up after itself. `<pidFile> <stdin>
  // <command> <args…>`: stdin `pipe` is the backend's own pipe to the supervisor, which closes
  // when the backend dies; `inherit` hands over the backend's stdin, which the test holds open,
  // so only the supervisor's look at its parent's pid can notice the backend went.
  writeFileSync(
    backend,
    [
      "const { spawn } = require('node:child_process');",
      "const [pidFile, stdin, command, ...args] = process.argv.slice(2);",
      "const supervisor = spawn(command, args, { stdio: [stdin, 'inherit', 'inherit'] });",
      "require('node:fs').writeFileSync(pidFile, String(supervisor.pid));",
      "setInterval(() => {}, 1000);",
    ].join("\n"),
  );
});

afterEach(() => {
  for (const child of started) {
    try {
      child.kill("SIGKILL");
    } catch {
      // Gone, which is what most of these scenarios check for.
    }
  }
  sweepUp(launched);
  started = [];
  launched = [];
});

afterAll(() => {
  rmSync(scratch, { recursive: true, force: true });
});

/** The supervisor's command line: `node superviseStdioServer.mjs …` or `eo-mcp-supervisor …`. */
function supervisor(implementation: Implementation, argv: readonly string[]): [string, string[]] {
  return implementation === "node" ? [runtime.command, [SCRIPT, ...argv]] : [binary ?? "", [...argv]];
}

/** A directory of the stub's own, per implementation and scenario. */
function stubDirectory(implementation: Implementation, scenario: string): string {
  const directory = join(scratch, `${scenario}-${implementation}`);
  mkdirSync(directory, { recursive: true });
  return directory;
}

interface Run {
  child: ChildProcess;
  stdout: Buffer[];
  stderr: Buffer[];
  began: number;
  /** Resolves when the supervisor has exited and its stdout and stderr have closed, or 5s after it exited. */
  done: Promise<{ code: number | null; signal: NodeJS.Signals | null; elapsed: number }>;
}

function streamEnd(stream: NodeJS.ReadableStream | null): Promise<void> {
  return new Promise((resolve) => {
    if (!stream) return resolve();
    stream.once("end", () => resolve());
    stream.once("close", () => resolve());
  });
}

/** Starts a supervisor directly: this process is its backend. */
function start(implementation: Implementation, argv: readonly string[], env: NodeJS.ProcessEnv = supervisorEnv): Run {
  const [command, args] = supervisor(implementation, argv);
  const child = spawn(command, args, { stdio: ["pipe", "pipe", "pipe"], env });
  started.push(child);
  const stdout: Buffer[] = [];
  const stderr: Buffer[] = [];
  child.stdout?.on("data", (chunk: Buffer) => stdout.push(chunk));
  child.stderr?.on("data", (chunk: Buffer) => stderr.push(chunk));
  child.stdin?.on("error", () => {});
  const began = Date.now();
  const exited = new Promise<{ code: number | null; signal: NodeJS.Signals | null }>((resolve) => child.once("exit", (code, signal) => resolve({ code, signal })));
  const done = exited.then(async (status) => {
    const elapsed = Date.now() - began;
    await Promise.race([Promise.all([streamEnd(child.stdout), streamEnd(child.stderr)]), sleep(5_000)]);
    return { ...status, elapsed };
  });
  return { child, stdout, stderr, began, done };
}

/** The stub's pid, once it has published it. */
async function stubPid(directory: string): Promise<number> {
  const file = join(directory, "pid");
  await until(() => existsSync(file) && Number(readFileSync(file, "utf8")) > 0, 10_000, `the stub's pid in ${directory}`);
  const pid = Number(readFileSync(file, "utf8"));
  launched.push(pid);
  return pid;
}

async function ended(pid: number, ms = REAP_BUDGET_MS): Promise<boolean> {
  const deadline = Date.now() + ms;
  while (running(pid)) {
    if (Date.now() > deadline) return false;
    await sleep(20);
  }
  return true;
}

const bytes = (chunks: Buffer[]): Buffer => Buffer.concat(chunks);

/** The environment the stub was started with, the mark aside, and the mark. */
function environment(directory: string): { env: Record<string, string>; mark: string | undefined } {
  const env = JSON.parse(readFileSync(join(directory, "env.json"), "utf8")) as Record<string, string>;
  const mark = env.EO_SUPERVISED_SERVER;
  delete env.EO_SUPERVISED_SERVER;
  return { env, mark };
}

/** Runs one scenario against both, side by side. */
async function both<T>(scenario: (implementation: Implementation) => Promise<T>): Promise<Record<Implementation, T>> {
  const [node, rust] = await Promise.all(BOTH.map((implementation) => scenario(implementation)));
  return { node: node as T, rust: rust as T };
}

describe.skipIf(why !== "")(`the Rust MCP supervisor behaves as superviseStdioServer.mjs${why ? ` (skipped: ${why})` : ` under ${runtime.name}`}`, () => {
  it("carries a JSON-RPC exchange through byte for byte, hands the server the same environment, and ends it at EOF", { timeout: 30_000 }, async () => {
    const messages = [
      Buffer.from('{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}\n'),
      // Large, multi-byte and split mid-character across two writes.
      Buffer.from(`{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"q":"${"é😀ß\\u0000".repeat(60_000)}"}}\n`),
      Buffer.from([0x7b, 0x22, 0xff, 0xfe, 0x00, 0x22, 0x7d, 0x0a]),
    ];
    const sent = Buffer.concat(messages);
    const results = await both(async (implementation) => {
      const directory = stubDirectory(implementation, "exchange");
      const run = start(implementation, [process.execPath, stub, directory, "echo"]);
      const pid = await stubPid(directory);
      let expected = 0;
      for (const message of messages) {
        const half = Math.floor(message.length / 2) + 1;
        run.child.stdin?.write(message.subarray(0, half));
        await sleep(5);
        run.child.stdin?.write(message.subarray(half));
        expected += message.length;
        await until(() => bytes(run.stdout).length >= expected, 10_000, "the echo");
      }
      run.child.stdin?.end();
      const status = await run.done;
      return { ...status, pid, stdout: bytes(run.stdout), stderr: bytes(run.stderr), received: readFileSync(join(directory, "received")), ...environment(directory), supervisorPid: run.child.pid };
    });
    for (const implementation of BOTH) {
      const result = results[implementation];
      expect(result.stdout.equals(sent), `${implementation}: what came back is what was sent`).toBe(true);
      expect(result.received.equals(sent), `${implementation}: what reached the server is what was sent`).toBe(true);
      expect(result.mark, `${implementation}: the server's mark`).toMatch(new RegExp(`^${result.supervisorPid}-[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$`));
      expect(await ended(result.pid), `${implementation}: the server outlived its supervisor`).toBe(true);
    }
    expect(results.rust.stdout.equals(results.node.stdout)).toBe(true);
    expect(results.rust.stderr.toString("latin1")).toBe(results.node.stderr.toString("latin1"));
    expect(results.rust.stderr.toString()).toBe("stub: ready\n");
    expect([results.rust.code, results.rust.signal]).toEqual([results.node.code, results.node.signal]);
    expect(results.rust.code).toBe(0);
    expect(results.rust.env).toEqual(results.node.env);
  });

  it.each([
    { exit: "3", code: 3 },
    { exit: "0", code: 0 },
  ])("exits with the code the server exited with ($code), once the server has", { timeout: 30_000 }, async ({ exit, code }) => {
    const results = await both(async (implementation) => {
      const directory = stubDirectory(implementation, `exit-${exit}`);
      const run = start(implementation, [process.execPath, stub, directory, "exit", exit]);
      const pid = await stubPid(directory);
      run.child.stdin?.write('{"jsonrpc":"2.0","id":7,"method":"ping"}\n');
      const status = await run.done;
      return { ...status, pid, stdout: bytes(run.stdout).toString("latin1"), stderr: bytes(run.stderr).toString("latin1") };
    });
    expect(results.rust.code).toBe(code);
    expect(results.node.code).toBe(code);
    expect(results.rust.signal).toBe(results.node.signal);
    expect(results.rust.stdout).toBe(results.node.stdout);
    expect(results.rust.stderr).toBe(results.node.stderr);
    expect(results.rust.stderr).toBe(`stub: ready\nstub: exiting ${exit}\n`);
    for (const implementation of BOTH) expect(running(results[implementation].pid)).toBe(false);
  });

  it.each(["SIGKILL", "SIGTERM"])("exits 0 when the server is killed by %s", { timeout: 30_000 }, async (signal) => {
    const results = await both(async (implementation) => {
      const directory = stubDirectory(implementation, `die-${signal}`);
      const run = start(implementation, [process.execPath, stub, directory, "die", signal]);
      await stubPid(directory);
      run.child.stdin?.write("x\n");
      const status = await run.done;
      return { ...status, stdout: bytes(run.stdout).toString("latin1"), stderr: bytes(run.stderr).toString("latin1") };
    });
    expect([results.rust.code, results.rust.signal]).toEqual([0, null]);
    expect([results.node.code, results.node.signal]).toEqual([0, null]);
    expect(results.rust.stdout).toBe(results.node.stdout);
    expect(results.rust.stderr).toBe(results.node.stderr);
  });

  it("ends a server that ignores SIGTERM and EOF after the grace, with SIGKILL, and exits 0", { timeout: 30_000 }, async () => {
    const results = await both(async (implementation) => {
      const directory = stubDirectory(implementation, "stubborn");
      const run = start(implementation, [process.execPath, stub, directory, "stubborn"]);
      const pid = await stubPid(directory);
      run.child.stdin?.end();
      const status = await run.done;
      return { ...status, pid, stdout: bytes(run.stdout).toString("latin1"), stderr: bytes(run.stderr).toString("latin1") };
    });
    for (const implementation of BOTH) {
      const result = results[implementation];
      expect([result.code, result.signal], implementation).toEqual([0, null]);
      // The grace was waited out, and not much more.
      expect(result.elapsed, implementation).toBeGreaterThanOrEqual(1_900);
      expect(result.elapsed, implementation).toBeLessThan(7_000);
      expect(running(result.pid), `${implementation}: the stubborn server survived`).toBe(false);
    }
    expect(results.rust.stdout).toBe(results.node.stdout);
    expect(results.rust.stderr).toBe(results.node.stderr);
  });

  it.each([
    { writes: 1, code: 0, late: false },
    { writes: 2, code: 4, late: true },
  ])("follows Node's stdin once the server has closed its own: after $writes write(s) into it, EOF ends it: $late", { timeout: 30_000 }, async ({ writes, code, late }) => {
    // Node's pipe unpipes and pauses on its destination's error, and a paused stdin still reads
    // into its buffer: its EOF ends the supervisor only while nothing has been read since. Held
    // so the binary ends a server neither earlier nor later than the file would.
    //
    // The server is one process with nothing below it, so whether it was ended early or ran to
    // its end is all its stderr can say. A shell waiting on a `sleep` (as this was) is two, and
    // both supervisors SIGTERM the server's descendants first and the server a moment after
    // (`endOnPosix`, `end_gracefully`): a shell that wakes for its `sleep`'s death in that moment
    // reports the job and runs on to its last lines before its own SIGTERM lands — on either
    // implementation, as often on one as on the other, and most often on a loaded machine.
    const results = await both(async (implementation) => {
      const directory = stubDirectory(implementation, `closes-stdin-${writes}`);
      const script = join(directory, "closes.cjs");
      writeFileSync(
        script,
        [
          "const fs = require('node:fs');",
          "fs.closeSync(0);",
          `fs.writeFileSync(${JSON.stringify(join(directory, "pid"))}, String(process.pid));`,
          "setTimeout(() => { fs.writeSync(2, 'stub: done\\n'); process.exit(4); }, 3000);",
        ].join("\n"),
      );
      const run = start(implementation, [process.execPath, script]);
      const pid = await stubPid(directory);
      await sleep(200);
      for (let write = 0; write < writes; write++) {
        run.child.stdin?.write("written into a closed pipe\n");
        await sleep(300);
      }
      run.child.stdin?.end();
      const status = await run.done;
      return { ...status, pid, stderr: bytes(run.stderr).toString("latin1") };
    });
    for (const implementation of BOTH) {
      expect(results[implementation].code, implementation).toBe(code);
      if (late) expect(results[implementation].elapsed, implementation).toBeGreaterThanOrEqual(2_500);
      else expect(results[implementation].elapsed, implementation).toBeLessThan(2_500);
      expect(await ended(results[implementation].pid), implementation).toBe(true);
      // Ended by EOF, it never got to its last line; left to its end, it did.
      expect(results[implementation].stderr, implementation).toBe(late ? "stub: done\n" : "");
    }
    expect(results.rust.stderr).toBe(results.node.stderr);
  });

  it.each(["SIGTERM", "SIGINT", "SIGHUP"] as const)("dies of %s as Node does, and the server goes with its input", { timeout: 30_000 }, async (signal) => {
    const results = await both(async (implementation) => {
      const directory = stubDirectory(implementation, `signal-${signal}`);
      const run = start(implementation, [process.execPath, stub, directory, "quiet"]);
      const pid = await stubPid(directory);
      run.child.kill(signal);
      const status = await run.done;
      return { ...status, pid, stdout: bytes(run.stdout).toString("latin1"), stderr: bytes(run.stderr).toString("latin1") };
    });
    expect([results.rust.code, results.rust.signal]).toEqual([results.node.code, results.node.signal]);
    expect(results.rust.signal).toBe(signal);
    expect(results.rust.stdout).toBe(results.node.stdout);
    expect(results.rust.stderr).toBe(results.node.stderr);
    for (const implementation of BOTH) expect(await ended(results[implementation].pid), `${implementation}: the server outlived its input`).toBe(true);
  });

  /** Starts a supervisor behind a backend, and answers the backend, the supervisor's pid and the stub's. */
  async function behindBackend(implementation: Implementation, scenario: string, stdin: "pipe" | "inherit", mode: string) {
    const directory = stubDirectory(implementation, scenario);
    const supervisorPidFile = join(directory, "supervisor.pid");
    const [command, args] = supervisor(implementation, [process.execPath, stub, directory, mode]);
    const child = spawn(process.execPath, [backend, supervisorPidFile, stdin, command, ...args], { stdio: ["pipe", "pipe", "pipe"], env: supervisorEnv });
    started.push(child);
    const output: Buffer[] = [];
    child.stdout?.on("data", (chunk: Buffer) => output.push(chunk));
    child.stderr?.on("data", (chunk: Buffer) => output.push(chunk));
    const pid = await stubPid(directory);
    await until(() => existsSync(supervisorPidFile) && Number(readFileSync(supervisorPidFile, "utf8")) > 0, 10_000, "the supervisor's pid");
    const supervisorPid = Number(readFileSync(supervisorPidFile, "utf8"));
    launched.push(supervisorPid);
    return { backend: child, directory, pid, supervisorPid, output };
  }

  /** What is still running of what a `tree` stub started, by kind. */
  function survivors(descendants: Map<DescendantKind, number>): DescendantKind[] {
    return [...descendants].filter(([, pid]) => running(pid)).map(([kind]) => kind);
  }

  it("ends the server and everything it started when the backend is killed where it stands", { timeout: 40_000 }, async () => {
    const results = await both(async (implementation) => {
      const { backend: started, directory, pid, supervisorPid, output } = await behindBackend(implementation, "backend-killed", "pipe", "tree");
      const descendants = await descendantPids(join(directory, "descendants"));
      launched.push(...descendants.values());
      await sleep(300);
      started.kill("SIGKILL");
      const supervisorGone = await ended(supervisorPid);
      const serverGone = await ended(pid);
      const owedGone = await Promise.all(owed(descendants).map((descendant) => ended(descendant)));
      return { supervisorGone, serverGone, owedGone, survivors: survivors(descendants), output: bytes(output).toString("latin1") };
    });
    for (const implementation of BOTH) {
      const result = results[implementation];
      expect(result.supervisorGone, `${implementation}: the supervisor outlived its backend`).toBe(true);
      expect(result.serverGone, `${implementation}: the server outlived its backend`).toBe(true);
      expect(result.owedGone.every(Boolean), `${implementation}: something the server started outlived it`).toBe(true);
    }
    expect(results.rust.survivors).toEqual(results.node.survivors);
    expect(results.rust.output).toBe(results.node.output);
  });

  it("ends them when the backend dies holding no pipe to it: the parent's pid is the fallback", { timeout: 40_000 }, async () => {
    const results = await both(async (implementation) => {
      const { backend: started, pid, supervisorPid } = await behindBackend(implementation, "backend-gone-stdin-open", "inherit", "quiet");
      await sleep(700);
      expect(running(pid), `${implementation}: ended while its backend was there`).toBe(true);
      started.kill("SIGKILL");
      const supervisorGone = await ended(supervisorPid);
      const serverGone = await ended(pid);
      return { supervisorGone, serverGone };
    });
    for (const implementation of BOTH) {
      expect(results[implementation].supervisorGone, implementation).toBe(true);
      expect(results[implementation].serverGone, implementation).toBe(true);
    }
  });

  it("ends what the server started at EOF, by parentage and by the mark", { timeout: 40_000 }, async () => {
    const results = await both(async (implementation) => {
      const directory = stubDirectory(implementation, "eof-tree");
      const run = start(implementation, [process.execPath, stub, directory, "tree"]);
      const pid = await stubPid(directory);
      const descendants = await descendantPids(join(directory, "descendants"));
      launched.push(...descendants.values());
      run.child.stdin?.end();
      const status = await run.done;
      const owedGone = await Promise.all(owed(descendants).map((descendant) => ended(descendant)));
      return { ...status, pid, owedGone, survivors: survivors(descendants), stderr: bytes(run.stderr).toString("latin1") };
    });
    for (const implementation of BOTH) {
      expect([results[implementation].code, results[implementation].signal], implementation).toEqual([0, null]);
      expect(running(results[implementation].pid), implementation).toBe(false);
      expect(results[implementation].owedGone.every(Boolean), `${implementation}: something the server started outlived it`).toBe(true);
    }
    expect(results.rust.survivors).toEqual(results.node.survivors);
    expect(results.rust.stderr).toBe(results.node.stderr);
  });

  it("ends what the server left when it exits on its own, then exits with its code", { timeout: 40_000 }, async () => {
    const results = await both(async (implementation) => {
      const directory = stubDirectory(implementation, "exit-tree");
      const run = start(implementation, [process.execPath, stub, directory, "tree-exit", "5"]);
      await stubPid(directory);
      const descendants = await descendantPids(join(directory, "descendants"));
      launched.push(...descendants.values());
      const status = await run.done;
      // Gone before any look could see it: the server's own child with an environment of its
      // own, and where nothing is contained, the one that also lost its parent. The rest is owed.
      const due = [...descendants].filter(([kind]) => containmentAvailable() || kind === "escaped").map(([, pid]) => pid);
      const owedGone = await Promise.all(due.map((descendant) => ended(descendant)));
      return { ...status, owedGone, survivors: survivors(descendants), stderr: bytes(run.stderr).toString("latin1") };
    });
    for (const implementation of BOTH) {
      expect([results[implementation].code, results[implementation].signal], implementation).toEqual([5, null]);
      expect(results[implementation].owedGone.every(Boolean), implementation).toBe(true);
    }
    expect(results.rust.survivors).toEqual(results.node.survivors);
    expect(results.rust.stderr).toBe(results.node.stderr);
  });

  it("leaves the server alone for as long as the backend is there", { timeout: 30_000 }, async () => {
    const results = await both(async (implementation) => {
      const directory = stubDirectory(implementation, "left-alone");
      const run = start(implementation, [process.execPath, stub, directory, "quiet"]);
      const pid = await stubPid(directory);
      await sleep(2_500);
      const stillRunning = running(pid) && run.child.exitCode === null;
      run.child.stdin?.end();
      await run.done;
      return stillRunning;
    });
    expect(results).toEqual({ node: true, rust: true });
  });

  describe("bad arguments and commands that cannot start", () => {
    // Where the server is contained (EO-494), a command that names something runnable-looking —
    // a directory, or the empty command, which PATH lookup joins into a directory — is started
    // through the cgroup trampoline, and it is the shell's `exec` that fails, with the shell's
    // words and 126. Both supervisors do that too; only the bare-spawn words below are not theirs.
    const contained = containmentAvailable();

    /**
     * Each run with its input held open until it exits, so how it ends is the spawn's doing alone
     * — not a race between a failing start and the EOF that ends a supervisor at once.
     */
    async function outcome(argv: readonly string[], options: { closeInput?: boolean } = {}) {
      return both(async (implementation) => {
        const run = start(implementation, argv);
        if (options.closeInput) run.child.stdin?.end();
        const status = await run.done;
        return { code: status.code, signal: status.signal, stdout: bytes(run.stdout).toString("latin1"), stderr: withoutMark(bytes(run.stderr).toString("latin1")) };
      });
    }

    it("refuses to run without a command, with exit 2", async () => {
      const results = await outcome([], { closeInput: true });
      expect(results.rust).toEqual(results.node);
      expect(results.rust).toEqual({ code: 2, signal: null, stdout: "", stderr: "eo: superviseStdioServer needs a command to run\n" });
    });

    it.each([
      ["a command that is not there", () => "eo-no-such-command-anywhere", false],
      ["a path that is not there", () => join(scratch, "missing", "server"), false],
      ["a directory", () => scratch, true],
      ["a file that is not executable", () => stub, false],
    ])("reports %s as Node does, with exit 127", { timeout: 20_000 }, async (_what, command, throughShellWhereContained) => {
      const results = await outcome([command(), "--flag"]);
      expect(results.rust).toEqual(results.node);
      if (contained && throughShellWhereContained) {
        expect(results.rust.code).toBe(126);
      } else {
        expect(results.rust.code).toBe(127);
        expect(results.rust.stderr).toMatch(/^eo: could not start the supervised server: spawn .+ E(NOENT|ACCES)\n$/);
      }
    });

    it.each([
      ["an empty command", () => "", "TypeError [ERR_INVALID_ARG_VALUE]: The argument 'file' cannot be empty. Received ''", true],
      ["a path through a file", () => join(stub, "server"), "Error: spawn ENOTDIR", false],
    ])("throws on %s as Node does: exit 1, and the first line of Node's exception", { timeout: 20_000 }, async (_what, command, line, throughShellWhereContained) => {
      const results = await outcome([command()]);
      if (contained && throughShellWhereContained) {
        expect(results.rust).toEqual(results.node);
        expect(results.rust.code).toBe(126);
        return;
      }
      expect([results.rust.code, results.rust.signal]).toEqual([1, null]);
      expect([results.node.code, results.node.signal]).toEqual([1, null]);
      expect(results.rust.stdout).toBe(results.node.stdout);
      expect(results.rust.stderr).toBe(`${line}\n`);
      expect(results.node.stderr.split("\n")).toContain(line);
    });

    // Linux, where libuv's exec runs such a script through /bin/sh and so does the binary; on
    // macOS libuv spawns with posix_spawn, which does not, and the two are not compared there.
    it.runIf(process.platform === "linux")("runs a script without a #! line through /bin/sh, as Node's spawn does", async () => {
      const script = join(scratch, "no-shebang");
      writeFileSync(script, 'printf "%s|" "$0" "$@"\nexit 6\n');
      chmodSync(script, 0o755);
      const results = await outcome([script, "a b", "c"]);
      expect(results.rust).toEqual(results.node);
      expect(results.rust).toEqual({ code: 6, signal: null, stdout: `${script}|a b|c|`, stderr: "" });
    });
  });
});

describe("rustMcpSupervisorPath", () => {
  it("is turned off by the switches every Rust port answers to", () => {
    expect(rustMcpSupervisorPath({ EO_RUST: "off" })).toBeNull();
    expect(rustMcpSupervisorPath({ EO_RUST_MCP: "off" })).toBeNull();
    expect(rustMcpSupervisorPath({ EO_RUST_MCP_SUPERVISOR: "off" })).toBeNull();
    expect(rustMcpSupervisorPath({ EO_RUST_OFF: "eo-mcp-server, eo-mcp-supervisor" })).toBeNull();
    expect(rustMcpSupervisorPath({ EO_MCP_SUPERVISOR_BINARY: join(tmpdir(), "no-such-binary") })).toBeNull();
  });

  it.skipIf(process.platform === "win32" || !binary)("finds the built binary, and one named explicitly", () => {
    expect(rustMcpSupervisorPath({ EO_RUST_OFF: "eo-mcp-server" })).toBe(binary);
    expect(rustMcpSupervisorPath({ EO_MCP_SUPERVISOR_BINARY: binary ?? "" })).toBe(binary);
  });

  it("finds the packaged binary under app-resources/mcp-supervisor", () => {
    const resources = mkdtempSync(join(tmpdir(), "eo-resources-"));
    try {
      const name = process.platform === "win32" ? "eo-mcp-supervisor.exe" : "eo-mcp-supervisor";
      mkdirSync(join(resources, "app-resources", "mcp-supervisor"), { recursive: true });
      writeFileSync(join(resources, "app-resources", "mcp-supervisor", name), "");
      const env = process.platform === "win32" ? { EO_RUST_MCP_SUPERVISOR: "on" } : {};
      expect(rustMcpSupervisorPath(env, resources)).toBe(join(resources, "app-resources", "mcp-supervisor", name));
    } finally {
      rmSync(resources, { recursive: true, force: true });
    }
  });
});

describe("agentMcpLaunch", () => {
  const SUPERVISOR_SCRIPT = "/opt/eo/app-resources/mcp/superviseStdioServer.mjs";
  const supervised = {
    command: process.execPath,
    args: [SUPERVISOR_SCRIPT, "/opt/eo/index-tool", "serve", "--mcp", "--path", "/work/tree"],
    env: { ELECTRON_RUN_AS_NODE: "1", INDEX_HOME: "/x" },
  };

  afterEach(() => useMcpSupervisorBinary(null, SUPERVISOR_SCRIPT));

  it("hands over the configuration untouched when no binary was chosen", () => {
    useMcpSupervisorBinary(null, SUPERVISOR_SCRIPT);
    expect(agentMcpLaunch(supervised)).toEqual({ command: supervised.command, args: supervised.args, env: supervised.env });
    expect(agentMcpLaunch({ command: "/bin/server", args: [] })).toEqual({ command: "/bin/server", args: [] });
  });

  it("runs the chosen binary in place of node and the script, with the same command line and environment after it", () => {
    useMcpSupervisorBinary("/opt/eo/app-resources/mcp-supervisor/eo-mcp-supervisor", SUPERVISOR_SCRIPT);
    expect(agentMcpLaunch(supervised)).toEqual({
      command: "/opt/eo/app-resources/mcp-supervisor/eo-mcp-supervisor",
      args: ["/opt/eo/index-tool", "serve", "--mcp", "--path", "/work/tree"],
      env: { ELECTRON_RUN_AS_NODE: "1", INDEX_HOME: "/x" },
    });
  });

  it("leaves a server that is not wrapped in the supervisor as it is", () => {
    useMcpSupervisorBinary("/opt/eo/eo-mcp-supervisor", SUPERVISOR_SCRIPT);
    const unwrapped = { command: "/bin/server", args: ["--stdio"] };
    expect(agentMcpLaunch(unwrapped)).toEqual(unwrapped);
    const otherScript = { command: process.execPath, args: ["/elsewhere/superviseStdioServer.mjs", "/bin/server"] };
    expect(agentMcpLaunch(otherScript)).toEqual(otherScript);
  });
});
