import { mkdtempSync, symlinkSync } from "node:fs";
import { hostname, tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { PassThrough } from "node:stream";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import { emitPush } from "../ipc/push.js";
import { clearHandlerRegistry } from "../ipc/registry.js";
import { createShellPlatform } from "../platform/shell.js";
import { linuxBasicKey } from "../secrets/osCrypt.js";
import { rustSide, startMain, type RunningMain } from "../startMain.js";
import { sourceTreeResources } from "../testing/platform.js";
import { removeScratch } from "../testing/scratch.js";
import { electronHolds } from "./electronLock.js";
import { createShellLink, type ShellHello } from "./link.js";

/**
 * EO's backend under the Tauri shell, driven through the link exactly as apps/shell drives it
 * (apps/shell/LINK.md): a real startMain on an empty data directory, on the shell's Platform,
 * with this file playing the shell. Nothing between a window's `invoke` and SQLite is stubbed.
 *
 * As smoke.test.ts does for the server, any import of Electron fails the file: the shell's
 * backend runs on plain Node.
 */
vi.mock("electron", () => {
  throw new Error("The shell's backend loaded Electron. It runs on plain Node.");
});
vi.mock("electron-updater", () => {
  throw new Error("The shell's backend loaded electron-updater.");
});

beforeAll(() => {
  vi.spyOn(console, "log").mockImplementation(() => {});
  vi.spyOn(console, "warn").mockImplementation(() => {});
  vi.spyOn(console, "error").mockImplementation(() => {});
});

const scratch = mkdtempSync(join(tmpdir(), "eo-shell-backend-"));
const toBackend = new PassThrough();
const fromBackend = new PassThrough();
const seen: Record<string, unknown>[] = [];
const waiting: { match: (line: Record<string, unknown>) => boolean; resolve: (line: Record<string, unknown>) => void }[] = [];
let main: RunningMain | undefined;

/** What the shell would do with each Platform call. */
const answers: Record<string, unknown> = { openUserInterface: null, quit: null, setBadgeCount: null, notify: null };

createInterface({ input: fromBackend }).on("line", (text) => {
  const line = JSON.parse(text) as Record<string, unknown>;
  seen.push(line);
  if (line.t === "call") {
    const method = String(line.method);
    toBackend.write(JSON.stringify(method in answers ? { t: "reply", id: line.id, value: answers[method] } : { t: "reply", id: line.id, error: `no ${method} here` }) + "\n");
  }
  for (const wait of waiting.splice(0)) {
    if (wait.match(line)) wait.resolve(line);
    else waiting.push(wait);
  }
});

function next(match: (line: Record<string, unknown>) => boolean): Promise<Record<string, unknown>> {
  const already = seen.find(match);
  if (already) return Promise.resolve(already);
  return new Promise((resolve) => waiting.push({ match, resolve }));
}

const send = (line: object): void => {
  toBackend.write(JSON.stringify(line) + "\n");
};

const hello: ShellHello = {
  t: "hello",
  userDataPath: join(scratch, "EO"),
  version: "9.9.9",
  isPackaged: false,
  resourcesPath: null,
  platform: process.platform,
  keychain: { scheme: "linux", v10: linuxBasicKey().toString("base64"), v11: null, backend: "basic_text", available: true },
  window: { fullScreen: false, canvas: false, online: true },
};

beforeAll(async () => {
  const link = createShellLink(toBackend, fromBackend);
  send(hello);
  const said = await link.hello;
  main = startMain(createShellPlatform({ link, hello: said, resources: sourceTreeResources() }));
});

afterAll(async () => {
  await main?.stop();
  clearHandlerRegistry();
  removeScratch(scratch);
});

describe("EO's backend under the Tauri shell", () => {
  it("says it is ready once IPC is served, and asks for the window", async () => {
    await next((line) => line.t === "ready");
    expect(await next((line) => line.t === "call" && line.method === "openUserInterface")).toMatchObject({ args: {} });
  });

  it("answers a window's contract call from the real database, as Electron's ipcMain does", async () => {
    await next((line) => line.t === "ready");
    send({ t: "invoke", id: 1, window: "main", channel: "projects:list" });
    const result = await next((line) => line.t === "result" && line.id === 1);
    expect(result.result).toMatchObject({ ok: true, data: { projects: expect.any(Array) } });
  });

  it("refuses a payload the contract does not accept, in the contract's words", async () => {
    send({ t: "invoke", id: 2, window: "main", channel: "projects:list", payload: "not an object" });
    const result = await next((line) => line.t === "result" && line.id === 2);
    expect(result.result).toMatchObject({ ok: false });
  });

  it("hands every push to the shell on its wire channel", async () => {
    emitPush("config:changed", {});
    expect(await next((line) => line.t === "push" && line.channel === "push:config:changed")).toMatchObject({ payload: {} });
  });

  it("says the canvas has gone when the shell reports its window closed, as Electron's `closed` does", async () => {
    const out = { t: "event", name: "state", fullScreen: false, online: true, mainWindow: true };
    send({ ...out, canvas: true });
    send({ ...out, canvas: false });
    expect(await next((line) => line.t === "push" && line.channel === "push:canvas:changed")).toMatchObject({
      payload: { poppedOut: false, restore: null },
    });
  });

  it("emits a push a write in Rust caused as its own, and refuses a channel the contract lacks", async () => {
    send({ t: "event", name: "pushed", channel: "no:such", payload: {} });
    send({ t: "event", name: "pushed", channel: "messages:changed", payload: {} });
    expect(await next((line) => line.t === "push" && line.channel === "push:messages:changed")).toMatchObject({ payload: {} });
    expect(seen.some((line) => line.t === "push" && line.channel === "push:no:such")).toBe(false);
  });

  it("applies an effect a write in Rust caused as its own writes do, and refuses one it does not know", async () => {
    const heard: unknown[] = [];
    const stop = main?.observeEffects((effect) => heard.push(effect));
    send({ t: "event", name: "effect", effect: { kind: "no such thing" } });
    send({ t: "event", name: "effect", effect: { kind: "stateChanged", promptly: true } });
    await vi.waitFor(() => expect(heard).toEqual([{ kind: "stateChanged", promptly: true }]));
    stop?.();
  });

  it("answers what a handler in Rust asks of its memory, with its own handlers' answers", async () => {
    send({ t: "ask", id: 101, question: "isReplica", args: { itemId: null } });
    send({ t: "ask", id: 102, question: "isProjectReplica", args: { projectId: null } });
    send({ t: "ask", id: 103, question: "sectionLock", args: { channel: "agents:save", payload: {} } });
    send({ t: "ask", id: 104, question: "no such question", args: {} });
    send({ t: "ask", id: 105, question: "isReplica", args: "not the arguments" });
    expect(await next((line) => line.t === "answered" && line.id === 101)).toEqual({ t: "answered", id: 101, value: false });
    expect(await next((line) => line.t === "answered" && line.id === 102)).toEqual({ t: "answered", id: 102, value: false });
    // A solo desktop is nobody's replica, so no published section locks it.
    expect(await next((line) => line.t === "answered" && line.id === 103)).toEqual({ t: "answered", id: 103, value: null });
    expect(await next((line) => line.t === "answered" && line.id === 104)).toMatchObject({ error: expect.stringContaining("no answer") });
    expect(await next((line) => line.t === "answered" && line.id === 105)).toMatchObject({ error: expect.any(String) });
  });

  it("answers a question whose answer waits once it has it, and says why one could not be answered", async () => {
    // The developer pack's pull-request target (W1, a module's `ctx.itemByKey()` in Rust): an
    // item that is not there targets nothing, and arguments that are not the question's fail.
    send({ t: "ask", id: 106, question: "pullRequestTargetBranch", args: { itemId: "01900000-0000-7000-8000-00000000dead" } });
    send({ t: "ask", id: 107, question: "pullRequestTargetBranch", args: "not the arguments" });
    expect(await next((line) => line.t === "answered" && line.id === 106)).toEqual({ t: "answered", id: 106, value: null });
    expect(await next((line) => line.t === "answered" && line.id === 107)).toMatchObject({ error: expect.any(String) });
  });

  it("holds a close it was asked about, then asks the shell to quit once it may", async () => {
    send({ t: "event", name: "closeRequested", id: 5, kind: "quit" });
    expect(await next((line) => line.t === "decided" && line.id === 5)).toEqual({ t: "decided", id: 5, prevented: true });
    // No agent was working, so the coordinator finishes and asks to quit, without asking again.
    expect(await next((line) => line.t === "call" && line.method === "quit")).toBeDefined();
  });
});

describe("the Rust core, across the link", () => {
  /** A second link and platform, beside the running backend's, with this test as the shell. */
  function shellWith(said: ShellHello): { platform: ReturnType<typeof createShellPlatform>; lines: Record<string, unknown>[] } {
    const toShellBackend = new PassThrough();
    const fromShellBackend = new PassThrough();
    const lines: Record<string, unknown>[] = [];
    createInterface({ input: fromShellBackend }).on("line", (text) => {
      const line = JSON.parse(text) as Record<string, unknown>;
      lines.push(line);
      if (line.t !== "call") return;
      // The shell's core: `core.test.echo` answers with its arguments; any other method is
      // refused as apps/shell refuses one nobody registered.
      const answer =
        line.method === "core.test.echo"
          ? { t: "reply", id: line.id, value: line.args }
          : { t: "reply", id: line.id, error: `the shell has no core method ${String(line.method)}` };
      toShellBackend.write(JSON.stringify(answer) + "\n");
    });
    const link = createShellLink(toShellBackend, fromShellBackend);
    toShellBackend.write(JSON.stringify(said) + "\n");
    return { platform: createShellPlatform({ link, hello: said, resources: sourceTreeResources() }), lines };
  }

  it("owns nothing in Rust unless hello says so, and owns what hello.rustOwns names", () => {
    expect(main?.rust.has("jobs")).toBe(false);
    expect([...(shellWith(hello).platform.rustOwns ?? [])]).toEqual([]);
    expect([...(shellWith({ ...hello, rustOwns: [] }).platform.rustOwns ?? [])]).toEqual([]);
    const { platform } = shellWith({ ...hello, rustOwns: ["jobs", "notifier"] });
    expect([...(platform.rustOwns ?? [])].sort()).toEqual(["jobs", "notifier"]);
    const rust = rustSide(platform);
    expect(rust.has("jobs")).toBe(true);
    expect(rust.has("notifier")).toBe(true);
    expect(rust.has("core")).toBe(false);
  });

  it("calls the core as `call core.<subsystem>.<method>`, and rejects with the shell's error", async () => {
    const { platform, lines } = shellWith(hello);
    await expect(platform.callCore?.("core.test.echo", { a: [1, null], b: "x" })).resolves.toEqual({ a: [1, null], b: "x" });
    expect(lines).toContainEqual({ t: "call", id: 0, method: "core.test.echo", args: { a: [1, null], b: "x" } });
    await expect(platform.callCore?.("core.jobs.kickWatch", {})).rejects.toThrow("the shell has no core method core.jobs.kickWatch");
  });

  it("announces an effect of its own write to the shell as `effect`", async () => {
    const toShellBackend = new PassThrough();
    const fromShellBackend = new PassThrough();
    const written = new Promise<string>((resolve) => createInterface({ input: fromShellBackend }).once("line", resolve));
    const link = createShellLink(toShellBackend, fromShellBackend);
    link.effect({ kind: "stateChanged", promptly: false });
    expect(JSON.parse(await written)).toEqual({ t: "effect", effect: { kind: "stateChanged", promptly: false } });
  });
});

describe("the Electron app's hold on a data directory", () => {
  it.runIf(process.platform !== "win32")("is seen while its process lives, and not after", () => {
    const directory = mkdtempSync(join(tmpdir(), "eo-singleton-"));
    symlinkSync(`${hostname()}-${process.pid}`, join(directory, "SingletonLock"));
    expect(electronHolds(directory)).toContain(`process ${process.pid}`);
    const gone = mkdtempSync(join(tmpdir(), "eo-singleton-"));
    symlinkSync(`${hostname()}-2147483646`, join(gone, "SingletonLock"));
    expect(electronHolds(gone)).toBeNull();
    expect(electronHolds(scratch)).toBeNull();
    removeScratch(directory);
    removeScratch(gone);
  });
});
