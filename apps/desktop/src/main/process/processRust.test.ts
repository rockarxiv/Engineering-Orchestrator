import { spawn, type ChildProcess, type ChildProcessWithoutNullStreams } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";
import { afterEach, describe, expect, it, vi } from "vitest";
import { z } from "zod";
import { CONTAINMENT_EXPECTED, DESCENDANTS_SNIPPET, descendantPids, running, sweepUp } from "../testing/escapingDescendants.js";
import { nodeScript } from "../testing/nodeScript.js";
import { endAllProcessTrees, ProcessTree, readProcessTable, TREE_MARKER_VARIABLE } from "./processTree.js";
import { launchTree } from "./runScope.js";

/**
 * `rust/eo-process` is `process/**`, ported (rust/CORE.md, W0): the Rust supervisor will end
 * agents' trees with it, so it is held to this directory's TypeScript, not to a description of it.
 *
 * Each scenario starts the same stand-in agent twice — once as the TypeScript starts an agent
 * (`launchTree`, then `ProcessTree`, as `providers/claudeProcess.ts` does), once through
 * `eo-process-cli`, which starts it the same way with the Rust — and asks both the same things.
 * The trees are real and identical: the descendants a pid-kill misses (`escapingDescendants.ts`:
 * an `env -i` setsid orphan, a setsid orphan, a setsid child with an environment of its own), and,
 * on POSIX, a chain of six shells, a child that ignores SIGTERM, and a double-forked orphan that
 * kept its session. What is compared, by the role each process plays since the pids differ:
 *
 * - **the discovered set** — who the tree's own look (`sweep`) says belongs to it;
 * - **the kill outcome** — what `end`, `kill` at quit and the exit backstop's `killSync` report
 *   as survivors, how the root itself ended, and what is still running afterwards: nothing
 *   survives one that the other leaves dead, and nothing the other leaves running is ended by one;
 * - **the problems said** — the warnings both write, word for word, why a run gets no memory
 *   scope, and whether this machine contains agents;
 * - **the process table** — the same rows, parents, start times and marks, read by both at once.
 *
 * Where CI hands the suite a cgroup of its own (`EO_EXPECT_CGROUP_CONTAINMENT=1`), both must
 * contain their trees, and the one descendant nothing else can find must be found and ended by
 * both. Skipped, saying so, where the binary is not built; failed instead with
 * `EO_REQUIRE_RUST_PROCESS=1`.
 */

const here = dirname(fileURLToPath(import.meta.url));

function rustProcessCliPath(): string | null {
  const name = process.platform === "win32" ? "eo-process-cli.exe" : "eo-process-cli";
  const named = process.env.EO_PROCESS_CLI_BINARY;
  if (named) return existsSync(named) ? named : null;
  let directory = here;
  for (let depth = 0; depth < 8; depth++) {
    const built = join(directory, "rust", "eo-process", "target", "release", name);
    if (existsSync(built)) return built;
    const parent = dirname(directory);
    if (parent === directory) break;
    directory = parent;
  }
  return null;
}

const binary = rustProcessCliPath();
if (!binary && process.env.EO_REQUIRE_RUST_PROCESS === "1") {
  throw new Error("EO_REQUIRE_RUST_PROCESS is set, but rust/eo-process has not been built: run `node scripts/rust-process.mjs`.");
}
const why = binary ? "" : "rust/eo-process is not built (node scripts/rust-process.mjs)";
const posix = process.platform !== "win32";
const linux = process.platform === "linux";

// ───────────────────────────── the Rust side ─────────────────────────────

const ErrorReply = z.object({ error: z.string() });
const SpawnReply = z.object({ tree: z.number(), pid: z.number(), marker: z.string(), contained: z.boolean() });
const MembersReply = z.object({ pids: z.array(z.number()) });
const ExitShape = z.object({ code: z.number().nullable(), signal: z.string().nullable() }).nullable();
const EndReply = z.object({ survivors: z.array(z.number()), exit: ExitShape, live: z.number() });
const LiveReply = z.object({ live: z.number() });
const RowShape = z.object({ ppid: z.number(), start: z.string(), zombie: z.boolean(), marked: z.boolean() });
const RowsReply = z.object({ read: z.boolean(), rows: z.record(z.string(), RowShape.nullable()) });
const LaunchReply = z.object({ wrapped: z.boolean(), warnings: z.array(z.string()) });
const ProbeReply = z.object({
  containmentAvailable: z.boolean(),
  runScopes: z.object({ applies: z.boolean(), reason: z.string().optional() }),
  warnings: z.array(z.string()),
});
const WarningsReply = z.object({ warnings: z.array(z.string()) });

/** One `eo-process-cli`, asked one JSON line at a time. */
class RustProcesses {
  private readonly child: ChildProcessWithoutNullStreams;
  private next = 1;
  private readonly waiting = new Map<number, (reply: unknown) => void>();
  private readonly exited: Promise<void>;

  constructor(path: string) {
    this.child = spawn(path, [], { stdio: ["pipe", "pipe", "pipe"], windowsHide: true });
    this.child.stdin.on("error", () => undefined);
    this.child.stderr.on("data", () => undefined);
    this.exited = new Promise((resolve) => this.child.once("exit", () => resolve()));
    createInterface({ input: this.child.stdout }).on("line", (line) => {
      const reply: unknown = JSON.parse(line);
      const id = z.object({ id: z.number() }).safeParse(reply);
      if (!id.success) return;
      this.waiting.get(id.data.id)?.(reply);
      this.waiting.delete(id.data.id);
    });
  }

  async ask<T>(schema: z.ZodType<T>, cmd: string, fields: Record<string, unknown> = {}): Promise<T> {
    const id = this.next++;
    const reply = await new Promise<unknown>((resolve) => {
      this.waiting.set(id, resolve);
      this.child.stdin.write(`${JSON.stringify({ id, cmd, ...fields })}\n`);
    });
    const failed = ErrorReply.safeParse(reply);
    if (failed.success) throw new Error(`eo-process-cli ${cmd}: ${failed.data.error}`);
    return schema.parse(reply);
  }

  /** EOF: the binary returns from `main`, and its exit backstop kills what is left. */
  async close(): Promise<void> {
    this.child.stdin.end();
    await Promise.race([this.exited, new Promise((resolve) => setTimeout(resolve, 5_000))]);
    if (this.child.exitCode === null && this.child.signalCode === null) this.child.kill("SIGKILL");
  }
}

// ───────────────────────────── the stand-in agent ─────────────────────────────

/** How many shells deep the chain goes below its top. */
const DEPTH = 5;

/**
 * Beyond `DESCENDANTS_SNIPPET`, on POSIX: a chain of shells, each the child of the last and the
 * last one sleeping; a child that ignores SIGTERM, as a test runner busy on its own terms might;
 * and a double fork that keeps its session — its shell exits, and only the mark says whose it is.
 * Expects `extraFile`; writes `<kind> <pid>` lines to it, and the chain's own to `<extraFile>.deep`.
 */
const EXTRA_SNIPPET = String.raw`
{
  const { execSync, spawn } = require("node:child_process");
  const fs = require("node:fs");
  const lines = [];
  if (process.platform !== "win32") {
    const chain = extraFile + ".sh";
    fs.writeFileSync(chain, 'if [ "$1" -gt 0 ]; then /bin/sh "$0" $(($1 - 1)) "$2" & echo "deep $!" >> "$2"; wait; else exec sleep 600; fi\n');
    const deep = spawn("/bin/sh", [chain, "${DEPTH}", extraFile + ".deep"], { stdio: "ignore" });
    const deaf = spawn("/bin/sh", ["-c", "trap '' TERM; exec sleep 600"], { stdio: "ignore" });
    const orphan = execSync("/bin/sh -c 'sleep 600 >/dev/null 2>&1 </dev/null & echo $!'", { encoding: "utf8" }).trim();
    lines.push("deep0 " + deep.pid, "deaf " + deaf.pid, "orphan " + orphan);
  }
  fs.writeFileSync(extraFile, lines.join("\n") + "\n");
}
`.replace("${DEPTH}", String(DEPTH));

interface AgentShape {
  /** Ignores SIGTERM itself. */
  stubborn?: boolean;
  /** Goes on its own this long after it has started everything; never, when absent. */
  exitsAfterMs?: number;
}

function agentScript(shape: AgentShape): string {
  const stays = shape.exitsAfterMs === undefined ? "setInterval(() => {}, 1000);" : `setTimeout(() => process.exit(0), ${shape.exitsAfterMs});`;
  return nodeScript(`const [pidFile, extraFile] = process.argv.slice(2); ${shape.stubborn ? 'process.on("SIGTERM", () => {});' : ""} ${DESCENDANTS_SNIPPET} ${EXTRA_SNIPPET} ${stays}`);
}

async function until(condition: () => boolean, ms: number, what: string): Promise<void> {
  const deadline = Date.now() + ms;
  while (!condition()) {
    if (Date.now() > deadline) throw new Error(`timed out waiting for ${what}`);
    await new Promise((resolve) => setTimeout(resolve, 20));
  }
}

function pidLines(path: string): [string, number][] {
  if (!existsSync(path)) return [];
  return readFileSync(path, "utf8")
    .split(/\r?\n/)
    .filter(Boolean)
    .map((line) => line.split(" "))
    .map(([kind, pid]) => [kind ?? "", Number(pid)] as [string, number])
    .filter(([, pid]) => Number.isInteger(pid) && pid > 1);
}

/** Every process the stand-in started, by the role it plays: label → pid. */
async function descendantsOf(directory: string): Promise<Map<string, number>> {
  const labels = new Map<string, number>(await descendantPids(join(directory, "pids")));
  const extra = join(directory, "extra");
  if (posix) {
    await until(() => pidLines(extra).length === 3, 10_000, `the extra descendants in ${extra}`);
    await until(() => pidLines(`${extra}.deep`).length === DEPTH, 10_000, `the chain in ${extra}.deep`);
    for (const [kind, pid] of pidLines(extra)) labels.set(kind, pid);
    pidLines(`${extra}.deep`).forEach(([, pid], index) => labels.set(`deep${index + 1}`, pid));
  }
  return labels;
}

const directories: string[] = [];
const leftovers: number[] = [];
const clis: RustProcesses[] = [];
const roots: ChildProcess[] = [];

afterEach(async () => {
  sweepUp(leftovers.splice(0));
  for (const root of roots.splice(0)) if (root.exitCode === null && root.signalCode === null) root.kill("SIGKILL");
  await Promise.all(clis.splice(0).map((cli) => cli.close()));
  await endAllProcessTrees();
  for (const directory of directories.splice(0)) rmSync(directory, { recursive: true, force: true });
});

function scratch(): string {
  const directory = mkdtempSync(join(tmpdir(), "eo-process-rust-"));
  directories.push(directory);
  return directory;
}

type Contain = "default" | "off";

interface Started {
  label: Map<string, number>;
  rootPid: number;
  contained: boolean;
  marker: string;
  /** Who the tree's own look says belongs to it, by label. */
  members(): Promise<string[]>;
  end(graceMs: number): Promise<{ survivors: string[]; signal: string | null }>;
  kill(): Promise<void>;
  killSync(): Promise<void>;
  /** Takes away every signal the root's handle could send, as `processTree.test.ts` does. */
  deafen(): Promise<void>;
  rootExited(): boolean;
}

/** Labels for pids: the root, a known descendant, or `other`. Sorted, so two sides compare. */
function labelsOf(pids: readonly number[], label: Map<string, number>, rootPid: number): string[] {
  const byPid = new Map([...label].map(([kind, pid]) => [pid, kind] as const));
  return pids.map((pid) => (pid === rootPid ? "root" : (byPid.get(pid) ?? "other"))).sort();
}

/** The stand-in under the TypeScript, started as both backends start an agent's CLI. */
async function underTypeScript(shape: AgentShape, contain: Contain, pollMs: number): Promise<Started> {
  const directory = scratch();
  const script = agentScript(shape);
  const args = [script, join(directory, "pids"), join(directory, "extra")];
  const marker = ProcessTree.newMarker();
  const env = { ...process.env, [TREE_MARKER_VARIABLE]: marker };
  let root: ChildProcess;
  let tree: ProcessTree;
  if (contain === "default") {
    const launch = launchTree(`eo-tree-${marker}`, process.execPath, args, env, undefined, undefined);
    root = spawn(launch.command, launch.args, { env, stdio: ["pipe", "ignore", "ignore"], windowsHide: true });
    tree = new ProcessTree(root, marker, { containment: launch.adopt(root.pid), pollMs });
  } else {
    root = spawn(process.execPath, args, { env, stdio: ["pipe", "ignore", "ignore"], windowsHide: true });
    tree = new ProcessTree(root, marker, { contain: false, pollMs });
  }
  roots.push(root);
  const rootPid = root.pid!;
  leftovers.push(rootPid);
  const label = await descendantsOf(directory);
  leftovers.push(...label.values());
  const sweep = (tree as unknown as { sweep(): Promise<{ pid: number }[]> }).sweep.bind(tree);
  return {
    label,
    rootPid,
    contained: tree.contained,
    marker,
    members: async () => labelsOf((await sweep()).map((row) => row.pid), label, rootPid),
    end: async (graceMs) => {
      const survivors = await tree.end(graceMs);
      return { survivors: labelsOf(survivors, label, rootPid), signal: root.signalCode };
    },
    kill: () => tree.kill(),
    killSync: async () => tree.killSync(),
    deafen: async () => {
      root.kill = () => true;
    },
    rootExited: () => root.exitCode !== null || root.signalCode !== null,
  };
}

/** The same stand-in under the Rust, in an `eo-process-cli` of its own. */
async function underRust(shape: AgentShape, contain: Contain, pollMs: number): Promise<Started> {
  const cli = new RustProcesses(binary ?? "");
  clis.push(cli);
  const directory = scratch();
  const args = [agentScript(shape), join(directory, "pids"), join(directory, "extra")];
  const spawned = await cli.ask(SpawnReply, "spawn", { command: process.execPath, args, contain, pollMs });
  leftovers.push(spawned.pid);
  const label = await descendantsOf(directory);
  leftovers.push(...label.values());
  const tree = spawned.tree;
  let exited = false;
  return {
    label,
    rootPid: spawned.pid,
    contained: spawned.contained,
    marker: spawned.marker,
    members: async () => labelsOf((await cli.ask(MembersReply, "members", { tree })).pids, label, spawned.pid),
    end: async (graceMs) => {
      const ended = await cli.ask(EndReply, "end", { tree, graceMs });
      exited = ended.exit !== null;
      return { survivors: labelsOf(ended.survivors, label, spawned.pid), signal: ended.exit?.signal ?? null };
    },
    kill: async () => {
      await cli.ask(EndReply.omit({ survivors: true }), "kill", { tree });
    },
    killSync: async () => {
      await cli.ask(LiveReply, "killSync", { tree });
    },
    deafen: async () => {
      await cli.ask(z.object({}), "deafen", { tree });
    },
    rootExited: () => exited || !running(spawned.pid),
  };
}

/** Both, started side by side. */
async function both(shape: AgentShape, contain: Contain, pollMs: number): Promise<{ ts: Started; rust: Started }> {
  const [ts, rust] = await Promise.all([underTypeScript(shape, contain, pollMs), underRust(shape, contain, pollMs)]);
  return { ts, rust };
}

/** What of a side is still running, by label, once whatever is going has had a moment to go. */
async function stillRunning(side: Started, settleMs = 1_000): Promise<string[]> {
  const all: [string, number][] = [["root", side.rootPid], ...side.label];
  const deadline = Date.now() + settleMs;
  while (Date.now() < deadline && all.some(([, pid]) => running(pid))) await new Promise((resolve) => setTimeout(resolve, 20));
  return all
    .filter(([, pid]) => running(pid))
    .map(([kind]) => kind)
    .sort();
}

const every = (side: Started): string[] => [...side.label.keys()].sort();

/**
 * What finding is held to (`owed` in `escapingDescendants.ts`), as labels: everything where the
 * tree is contained; elsewhere everything but `vanished`, which replaced its environment and lost
 * its parent before anything looked.
 */
const findable = (side: Started): string[] => every(side).filter((kind) => side.contained || kind !== "vanished");

// ───────────────────────────── the scenarios ─────────────────────────────

describe.skipIf(why !== "")(`eo-process behaves as process/**${why ? ` (skipped: ${why})` : ""}`, () => {
  it("says the same problems, word for word: whether agents are contained, why a run gets no memory scope, and the containment warning", { timeout: 30_000 }, async () => {
    const cli = new RustProcesses(binary ?? "");
    clis.push(cli);
    // Fresh modules, so what each says once is said here.
    vi.resetModules();
    const warnings: string[] = [];
    const spy = vi.spyOn(console, "warn").mockImplementation((...args: unknown[]) => {
      warnings.push(args.map(String).join(" "));
    });
    try {
      const cgroups = await import("./cgroupContainment.js");
      const scopes = await import("./runScope.js");
      const available = cgroups.containmentAvailable();
      const availability = scopes.systemdRunScopes().availability();
      const probed = [...warnings.splice(0)];
      const launch = cgroups.containedLaunch("eo-tree-probe-ts", process.execPath, [], process.env, undefined);
      const wrapped = launch.command !== process.execPath;
      launch.adopt(undefined);
      const launched = [...warnings.splice(0)];

      const rust = await cli.ask(ProbeReply, "probe");
      const rustLaunch = await cli.ask(LaunchReply, "containedLaunch", { name: "eo-tree-probe-rs", command: process.execPath });

      expect(rust.containmentAvailable).toBe(available);
      expect(rust.runScopes).toEqual(availability.applies ? { applies: true } : { applies: false, reason: availability.reason });
      expect(rust.warnings).toEqual(probed);
      expect(rustLaunch.wrapped).toBe(wrapped);
      expect(rustLaunch.warnings).toEqual(launched);
      if (CONTAINMENT_EXPECTED) {
        expect(available, "CI handed the suite a cgroup of its own").toBe(true);
        expect(rustLaunch.warnings).toEqual([]);
      }
    } finally {
      spy.mockRestore();
    }
  });

  it("reads the same process table: rows, parents, start times and marks", { timeout: 30_000 }, async () => {
    const { ts, rust } = await both({}, "off", 50);
    const cli = clis.at(-1)!;
    const pids = [ts.rootPid, ...ts.label.values(), rust.rootPid, ...rust.label.values()];
    for (const marker of [ts.marker, rust.marker]) {
      const [table, rows] = await Promise.all([readProcessTable(marker), cli.ask(RowsReply, "rows", { pids, marker })]);
      expect(table, "the TypeScript read the table").not.toBeNull();
      expect(rows.read).toBe(true);
      for (const pid of pids) {
        const row = table!.rows.get(pid);
        const expected = row === undefined ? null : { ppid: row.ppid, start: row.start, zombie: row.zombie, marked: table!.marked.has(pid) };
        expect(rows.rows[String(pid)], `pid ${pid}, marker ${marker}`).toEqual(expected);
      }
    }
  });

  it.each([
    { contain: "off" as const, case: "found by parentage and the mark" },
    { contain: "default" as const, case: "started as a backend starts it (contained where this machine allows)" },
  ])("discovers the same tree and ends it the same way — $case", { timeout: 60_000 }, async ({ contain }) => {
    const { ts, rust } = await both({}, contain, 50);
    // A few polls, so what parentage alone would lose has been seen.
    await new Promise((resolve) => setTimeout(resolve, 300));

    expect(rust.contained).toBe(ts.contained);
    if (contain === "default" && CONTAINMENT_EXPECTED && linux) expect(rust.contained, "contained where CI expects it").toBe(true);
    const [tsMembers, rustMembers] = await Promise.all([ts.members(), rust.members()]);
    expect(rustMembers).toEqual(tsMembers);
    expect(tsMembers).toEqual(findable(ts));

    const [tsEnded, rustEnded] = await Promise.all([ts.end(2_000), rust.end(2_000)]);
    expect(rustEnded).toEqual(tsEnded);
    // On Windows taskkill takes the root first, and no signal is named.
    expect(tsEnded).toEqual({ survivors: [], signal: posix ? "SIGTERM" : null });
    const [tsLeft, rustLeft] = await Promise.all([stillRunning(ts), stillRunning(rust)]);
    expect(rustLeft).toEqual(tsLeft);
    expect(tsLeft).toEqual(every(ts).filter((kind) => !findable(ts).includes(kind)));
  });

  it.skipIf(!posix)(`escalates to SIGKILL for an agent that ignores SIGTERM and a descendant that does, and leaves the same behind${posix ? "" : " (skipped: Windows has no SIGTERM for a process to ignore)"}`, { timeout: 60_000 }, async () => {
    const { ts, rust } = await both({ stubborn: true }, "default", 50);

    const [tsEnded, rustEnded] = await Promise.all([ts.end(300), rust.end(300)]);
    expect(rustEnded).toEqual(tsEnded);
    expect(tsEnded).toEqual({ survivors: [], signal: "SIGKILL" });
    const [tsLeft, rustLeft] = await Promise.all([stillRunning(ts), stillRunning(rust)]);
    expect(rustLeft).toEqual(tsLeft);
    expect(tsLeft).not.toContain("deaf");
  });

  it("finds what an agent left after it went on its own, once a poll had seen its children, and ends the same", { timeout: 60_000 }, async () => {
    const { ts, rust } = await both({ exitsAfterMs: 300 }, "off", 50);
    await until(() => ts.rootExited() && rust.rootExited(), 10_000, "both agents to go on their own");

    const [tsMembers, rustMembers] = await Promise.all([ts.members(), rust.members()]);
    expect(rustMembers).toEqual(tsMembers);
    if (posix) expect(tsMembers).toEqual(expect.arrayContaining(["bare", "escaped"]));
    else expect(tsMembers).toEqual(expect.arrayContaining(["detached"]));

    const [tsEnded, rustEnded] = await Promise.all([ts.end(500), rust.end(500)]);
    expect(rustEnded.survivors).toEqual(tsEnded.survivors);
    const [tsLeft, rustLeft] = await Promise.all([stillRunning(ts), stillRunning(rust)]);
    expect(rustLeft).toEqual(tsLeft);
  });

  it("finds by the mark alone what an agent left when it went before anything looked, and leaves the same unmarked orphans", { timeout: 60_000 }, async () => {
    // No poll in time: what is found is what carries the mark, or the cgroup.
    const { ts, rust } = await both({ exitsAfterMs: 0 }, "default", 60_000);
    await until(() => ts.rootExited() && rust.rootExited(), 10_000, "both agents to go on their own");

    const [tsMembers, rustMembers] = await Promise.all([ts.members(), rust.members()]);
    expect(rustMembers).toEqual(tsMembers);
    if (!ts.contained) expect(tsMembers).not.toContain("bare");

    const [tsEnded, rustEnded] = await Promise.all([ts.end(500), rust.end(500)]);
    expect(rustEnded.survivors).toEqual(tsEnded.survivors);
    const [tsLeft, rustLeft] = await Promise.all([stillRunning(ts), stillRunning(rust)]);
    expect(rustLeft).toEqual(tsLeft);
    if (ts.contained) expect(tsLeft).toEqual([]);
  });

  it.skipIf(!posix)(`reports the agent as the survivor when no signal reaches it, and still ends what it started${posix ? "" : " (skipped: on Windows taskkill reaches a root whatever its handle does)"}`, { timeout: 60_000 }, async () => {
    const { ts, rust } = await both({}, "default", 50);
    await Promise.all([ts.deafen(), rust.deafen()]);

    const [tsEnded, rustEnded] = await Promise.all([ts.end(50), rust.end(50)]);
    expect(rustEnded.survivors).toEqual(tsEnded.survivors);
    expect(tsEnded.survivors).toEqual(["root"]);
    // What the root started goes all the same; the root, which no handle can reach, is the test's.
    sweepUp([ts.rootPid, rust.rootPid]);
    const [tsLeft, rustLeft] = await Promise.all([stillRunning(ts), stillRunning(rust)]);
    expect(rustLeft).toEqual(tsLeft);
    expect(tsLeft).toEqual(every(ts).filter((kind) => !findable(ts).includes(kind)));
  });

  it("ends every tree outright at quit, whatever its agent would do with SIGTERM", { timeout: 60_000 }, async () => {
    const [first, second] = await Promise.all([both({ stubborn: true }, "default", 50), both({}, "default", 50)]);
    await new Promise((resolve) => setTimeout(resolve, 300));
    // Each Rust tree has a binary of its own; at quit each ends all it holds.
    await Promise.all([first.ts.kill(), second.ts.kill(), first.rust.kill(), second.rust.kill()]);

    for (const { ts, rust } of [first, second]) {
      const [tsLeft, rustLeft] = await Promise.all([stillRunning(ts, 2_000), stillRunning(rust, 2_000)]);
      expect(rustLeft).toEqual(tsLeft);
      expect(tsLeft).toEqual(every(ts).filter((kind) => !findable(ts).includes(kind)));
    }
  });

  it("is killed synchronously by the exit backstop, for a quit that never reached the shutdown path", { timeout: 60_000 }, async () => {
    const { ts, rust } = await both({ stubborn: true }, "default", 50);
    await new Promise((resolve) => setTimeout(resolve, 300));

    await Promise.all([ts.killSync(), rust.killSync()]);

    const [tsLeft, rustLeft] = await Promise.all([stillRunning(ts, 2_000), stillRunning(rust, 2_000)]);
    expect(rustLeft).toEqual(tsLeft);
    expect(tsLeft).toEqual(every(ts).filter((kind) => !findable(ts).includes(kind)));
  });
});

const uncontained = binary === null ? "the binary is not built" : !linux ? "only Linux has cgroups" : !CONTAINMENT_EXPECTED ? "EO_EXPECT_CGROUP_CONTAINMENT is not set" : "";
describe.skipIf(uncontained !== "")(`where CI has handed the suite a cgroup of its own${uncontained ? ` (skipped: ${uncontained})` : ""}`, () => {
  it("the Rust contains agents too, so no case above is quietly held to less", { timeout: 30_000 }, async () => {
    const cli = new RustProcesses(binary ?? "");
    clis.push(cli);
    const probe = await cli.ask(ProbeReply, "probe");
    expect(probe.containmentAvailable).toBe(true);
    const launch = await cli.ask(LaunchReply, "containedLaunch", { name: "eo-tree-expected", command: process.execPath });
    expect(launch).toEqual({ wrapped: true, warnings: [] });
    expect((await cli.ask(WarningsReply, "warnings")).warnings).toEqual([]);
  });
});
