import { existsSync, mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { developerType } from "@eo/core";
import { openDb } from "./db/client.js";
import { getItem } from "./db/repos/index.js";
import { createTestItem, openMigratedTestDbAt } from "./db/testHelpers.js";
import { clearHandlerRegistry, dispatchIpc } from "./ipc/registry.js";
import { rememberSession } from "./managed/session.js";
import { openAssistConversation } from "./roles/assist.js";
import type { SecretStore } from "./secrets/store.js";
import { fakePlatform, sourceTreeResources } from "./testing/platform.js";
import { startMain, type RunningMain } from "./startMain.js";
import { removeScratch } from "./testing/scratch.js";

/**
 * That the whole main process runs on a fake machine (EO-318,
 * `ARCHITECTURE.md`, "The server").
 *
 * This is the story's acceptance criterion, and it is the only test that
 * can state it: handlers.test.ts proves the *handlers* need no Electron,
 * and electronConfinement.test.ts proves no file outside `platform/`
 * *names* it — but neither would catch a composition root that reached
 * for `app` on its way to building the engine, because until this story
 * there was no composition root anything could call. Now there is one,
 * it takes the machine as an argument, and this starts it: database,
 * migrations, engine, packs, schedulers, MCP hosts, handlers, and a real
 * request answered through the same `dispatchIpc` the MCP host uses.
 *
 * The mocks below are the teeth. Vitest calls a factory the first time
 * something imports the module, so a single `import "electron"` anywhere
 * in that graph — however deep, however transitive — fails this test
 * with the sentence it throws, rather than quietly resolving to the
 * package's path string and dying later at the first `app.getPath`.
 */
vi.mock("electron", () => {
  throw new Error("startMain loaded Electron. Nothing below the platform may import it.");
});
vi.mock("electron-updater", () => {
  throw new Error("startMain loaded electron-updater. Nothing in the main process may import it.");
});

/**
 * The calls startup makes that a test needs to see the order of (EO-566).
 * `sweepUnusedCodexHomes` is wrapped rather than replaced: it still
 * sweeps, and this records the moment it was called — which a folder's
 * disappearance cannot show, since an asynchronous sweep started too
 * early would leave the folder there until its first await settled.
 */
const startupCalls = vi.hoisted(() => [] as string[]);
/**
 * The loops this process can start that the Rust core owns once it owns `core` (rust/W7D.md,
 * the flip, item 2), each noted as it starts: wrapped, not replaced, so every other test starts
 * them as before.
 */
const loopsStarted = vi.hoisted(() => [] as string[]);
vi.mock("./engine.js", async (importOriginal) => {
  const actual = await importOriginal<typeof import("./engine.js")>();
  return {
    ...actual,
    createEngine: (...args: Parameters<typeof actual.createEngine>) => {
      loopsStarted.push("createEngine");
      return actual.createEngine(...args);
    },
    sweepUnusedCodexHomes: (...args: Parameters<typeof actual.sweepUnusedCodexHomes>) => {
      startupCalls.push("sweepUnusedCodexHomes");
      return actual.sweepUnusedCodexHomes(...args);
    },
  };
});
vi.mock("./jobs/scheduler.js", async (importOriginal) => {
  const actual = await importOriginal<typeof import("./jobs/scheduler.js")>();
  return {
    ...actual,
    startJobScheduler: (...args: Parameters<typeof actual.startJobScheduler>) => {
      loopsStarted.push("startJobScheduler");
      return actual.startJobScheduler(...args);
    },
  };
});
vi.mock("./record/deviceRecord.js", async (importOriginal) => {
  const actual = await importOriginal<typeof import("./record/deviceRecord.js")>();
  return {
    ...actual,
    createDeviceRecord: (...args: Parameters<typeof actual.createDeviceRecord>) => {
      loopsStarted.push("createDeviceRecord");
      return actual.createDeviceRecord(...args);
    },
  };
});
vi.mock("./trials/loop.js", async (importOriginal) => {
  const actual = await importOriginal<typeof import("./trials/loop.js")>();
  return {
    ...actual,
    installTrialLoop: (...args: Parameters<typeof actual.installTrialLoop>) => {
      // Installed without listeners, it keeps only what the handlers reach: no loop runs.
      if (args[2]?.listen !== false) loopsStarted.push("installTrialLoop");
      return actual.installTrialLoop(...args);
    },
  };
});

/**
 * The login shell is never run here (EO-655): a test machine's profile is
 * nobody's business, and the answer it would give is not what is under
 * test. The stand-in never answers, which is the slowest shell there is.
 */
const shellPathAsked = vi.hoisted(() => ({ count: 0 }));
vi.mock("./process/searchPath.js", async (importOriginal) => {
  const actual = await importOriginal<typeof import("./process/searchPath.js")>();
  return {
    ...actual,
    resolveSearchPath: () => {
      shellPathAsked.count += 1;
      return new Promise(() => {});
    },
  };
});

/**
 * The agent write bridge's bind, held where a test says so: it still
 * binds — the real one, once `hold` settles — and a `hold` that rejects
 * is a bridge that could not bind. Untouched for every other test.
 */
const bridgeGate = vi.hoisted(() => ({ hold: null as Promise<void> | null, release: null as (() => void) | null }));
vi.mock("./mcp/writeBridge.js", async (importOriginal) => {
  const actual = await importOriginal<typeof import("./mcp/writeBridge.js")>();
  return {
    ...actual,
    startAgentWriteBridge: async (...args: Parameters<typeof actual.startAgentWriteBridge>) => {
      loopsStarted.push("startAgentWriteBridge");
      if (bridgeGate.hold !== null) await bridgeGate.hold;
      return actual.startAgentWriteBridge(...args);
    },
  };
});

/**
 * Startup is chatty, and some of it arrives late.
 *
 * `checkGitAvailable()` logs whenever git answers, which can be after
 * this file's last test — and a console line written while vitest is
 * tearing the worker down is reported as an unhandled
 * `EnvironmentTeardownError` rather than as the harmless thing it is.
 * Silenced for the whole file and never restored, so nothing escapes
 * through the gap between the last `afterEach` and teardown.
 */
beforeAll(() => {
  vi.spyOn(console, "log").mockImplementation(() => {});
  vi.spyOn(console, "warn").mockImplementation(() => {});
  vi.spyOn(console, "error").mockImplementation(() => {});
});

let running: { main: RunningMain; userDataPath: string } | null = null;

afterEach(async () => {
  // A bridge still held would hold `stop()`, which waits for it to bind.
  bridgeGate.release?.();
  bridgeGate.release = null;
  bridgeGate.hold = null;
  // The registry is a module-level value for the reason registry.ts
  // gives — every reader wants the same answer — so a second `startMain`
  // in one file would find every channel already taken.
  clearHandlerRegistry();
  if (!running) return;
  const { main, userDataPath } = running;
  running = null;
  await main.stop();
  removeScratch(userDataPath);
});

/** Starts the app on a temporary machine and registers it for teardown. */
function start(overrides: Parameters<typeof fakePlatform>[0] = {}) {
  // Unpackaged, because that is what a checkout is: it settles
  // `exposeErrorDetails` and keeps the deferred updater inert, which is
  // the same answer `startAutoUpdate` gives when run from source.
  const platform = fakePlatform({ isPackaged: false, version: "7.7.7", ...overrides });
  const main = startMain(platform);
  running = { main, userDataPath: platform.userDataPath };
  return { platform, main };
}

describe("starting the main process with a fake platform", () => {
  it("serves a request over dispatchIpc without Electron", async () => {
    const { platform } = start();

    // The machine's own answer, through the handler the renderer calls:
    // `app.getVersion()` would have thrown here before KAN-127, and the
    // module holding it would not even have loaded before this story.
    await expect(dispatchIpc("app:getVersion", undefined)).resolves.toEqual({ ok: true, data: { version: "7.7.7" } });

    // And a record-half request, which is what a server will serve: this
    // one answers from tables that exist only because the migrations in
    // `platform.resources` ran a moment ago.
    await expect(dispatchIpc("projects:list", undefined)).resolves.toEqual({
      ok: true,
      data: { projects: [], activeProjectId: null },
    });

    expect(existsSync(join(platform.userDataPath, "eo.db"))).toBe(true);
  });

  it("asks for the login shell's PATH without waiting for the answer", async () => {
    const before = shellPathAsked.count;

    start();

    // The shell above never answers, and startup is done regardless.
    expect(shellPathAsked.count).toBe(before + 1);
    await expect(dispatchIpc("app:getVersion", undefined)).resolves.toEqual({ ok: true, data: { version: "7.7.7" } });
  });

  it("opens the door before the surface that knocks on it", () => {
    const order: string[] = [];
    start({
      serveIpc: () => order.push("serveIpc"),
      openUserInterface: () => {
        order.push("openUserInterface");
        return Promise.resolve();
      },
    });

    // Not a stylistic preference. A renderer invokes IPC as it loads, so
    // a window opened before the door was hung would race the app's
    // first screen against its own handlers.
    expect(order).toEqual(["serveIpc", "openUserInterface"]);
  });

  it("gives the coordinator the one way out of the process", () => {
    const onBeforeQuit = vi.fn();
    start({ onBeforeQuit });

    // One handler, registered once: the shutdown coordinator's, which is
    // what makes a second close request idempotent rather than a
    // cancellation of the first (shutdownCoordinator.ts).
    expect(onBeforeQuit).toHaveBeenCalledTimes(1);
    expect(onBeforeQuit).toHaveBeenCalledWith(expect.any(Function));
  });

  it("refuses to start on a failed migration, and says so on the machine's own terms", async () => {
    const showErrorBox = vi.fn();
    const exit = vi.fn();
    const here = dirname(fileURLToPath(import.meta.url));
    const { platform } = start({
      showErrorBox,
      exit,
      // A resource layout with no migrations in it: `runMigrations`
      // throws, which is the one startup failure EO refuses to survive —
      // a half-migrated database is worse than no app.
      resources: { ...sourceTreeResources(), migrations: join(here, "no-such-migrations") },
    });
    expect(existsSync(join(platform.userDataPath, "eo.db"))).toBe(true); // opened, then refused

    expect(showErrorBox).toHaveBeenCalledWith("EO failed to start", expect.stringContaining("A database migration failed"));
    expect(exit).toHaveBeenCalledWith(1);
    // Nothing was registered, so nothing answers — rather than half an
    // app answering from a database it could not finish upgrading.
    await expect(dispatchIpc("projects:list", undefined)).resolves.toMatchObject({ ok: false });
  });

  /**
   * EO-566: the window is not kept waiting on housekeeping no screen's
   * first read depends on.
   */
  it("opens the window before it calls sweepUnusedCodexHomes", async () => {
    startupCalls.length = 0;
    start({
      openUserInterface: () => {
        startupCalls.push("openUserInterface");
        return Promise.resolve();
      },
    });

    await vi.waitFor(() => expect(startupCalls).toContain("sweepUnusedCodexHomes"));
    expect(startupCalls).toEqual(["openUserInterface", "sweepUnusedCodexHomes"]);
  });

  it("sweeps away the Codex homes nobody uses once the window is open", async () => {
    const platform = fakePlatform({ isPackaged: false, version: "7.7.7" });
    const stale = join(platform.userDataPath, "codex-homes", "an-agent-that-was-deleted");
    mkdirSync(stale, { recursive: true });

    running = { main: startMain(platform), userDataPath: platform.userDataPath };

    await vi.waitFor(() => expect(existsSync(stale)).toBe(false));
  });

  /**
   * EO-526, through the composition root itself rather than the step on
   * its own: what a desktop starts, and what `server/start.ts` starts on
   * an organisation server. The rows are gone by the time `startMain`
   * returns, which is to say before anything could dispatch against one.
   */
  it("deletes the conversations Discussions and the Architecture panel left, and no other", () => {
    const platform = fakePlatform({ isPackaged: false, version: "7.7.7" });
    const databasePath = join(platform.userDataPath, "eo.db");
    const before = openMigratedTestDbAt(databasePath);
    const discussion = createTestItem(before.db, { type: developerType("feature"), title: "Conversation", stepId: "discussion", keyPrefix: "DISC" });
    const architecture = createTestItem(before.db, { type: developerType("feature"), title: "Pipeline configuration", stepId: "architecture", keyPrefix: "ARCH" });
    const assistant = openAssistConversation(before.db, null);
    before.close();

    running = { main: startMain(platform), userDataPath: platform.userDataPath };

    const after = openDb(databasePath);
    try {
      expect(getItem(after.db, discussion.id)).toBeUndefined();
      expect(getItem(after.db, architecture.id)).toBeUndefined();
      expect(getItem(after.db, assistant.id)).toMatchObject({ key: assistant.key });
    } finally {
      after.close();
    }
  });

  /**
   * EO-793: nothing on the way to the window reads the OS keychain.
   *
   * `safeStorage`'s reads are synchronous, and at login on KDE the first
   * one held the main thread for eleven seconds while KWallet started —
   * long enough for the window's first page load to be lost and the
   * window to stay white. So every call into the keychain waits until
   * the window has loaded, and this fails the moment one comes back
   * ahead of it: in `startMain`'s own body, in something it builds, or
   * in a loop whose launch tick it starts.
   *
   * The machine is set up so the readers EO has really would read: the
   * MCP server's token on disk (read by building its host), and a
   * signed-in organisation session (read by the push stream and the
   * record). The second half of the test is what proves that: once the
   * window says it has loaded, the reads arrive.
   */
  it("reads nothing from the keychain until the window has loaded", async () => {
    let windowLoaded = false;
    const calls: string[] = [];
    const early: string[] = [];
    const recorded = (call: string): void => {
      calls.push(call);
      // Where it came from, so a failure names the caller.
      if (!windowLoaded) early.push(`${call}\n${new Error().stack?.split("\n").slice(2, 8).join("\n") ?? ""}`);
    };
    const keychain: SecretStore = {
      isEncryptionAvailable: () => {
        recorded("isEncryptionAvailable");
        return true;
      },
      encryptString: (plainText) => {
        recorded("encryptString");
        return Buffer.from(plainText);
      },
      decryptString: (encrypted) => {
        recorded("decryptString");
        return encrypted.toString();
      },
    };
    let loadWindow = (): void => {};
    const loaded = new Promise<void>((resolve) => {
      loadWindow = resolve;
    });
    const platform = fakePlatform({ isPackaged: false, version: "7.7.7", keychain, openUserInterface: () => loaded });

    // Written with a keychain of its own, so the setup is not counted.
    const seeding: SecretStore = {
      isEncryptionAvailable: () => true,
      encryptString: (plainText) => Buffer.from(plainText),
      decryptString: (encrypted) => encrypted.toString(),
    };
    mkdirSync(join(platform.userDataPath, "mcp"), { recursive: true });
    writeFileSync(join(platform.userDataPath, "mcp", "token.bin"), "an-mcp-token");
    const before = openMigratedTestDbAt(join(platform.userDataPath, "eo.db"));
    expect(
      rememberSession(
        { db: before.db, directory: join(platform.userDataPath, "managed"), store: seeding },
        {
          // Nothing listens there: the stream and the record fail to
          // connect, after reading the token to try.
          address: "http://127.0.0.1:9",
          email: "person@example.com",
          token: "a-device-token",
          personId: "person",
          personName: "Person",
          isAdmin: false,
          deviceId: "device",
          deviceName: "Laptop",
        },
      ),
    ).toEqual({ ok: true });
    before.close();

    const logged = vi.mocked(console.log);
    const linesBefore = logged.mock.calls.length;
    running = { main: startMain(platform), userDataPath: platform.userDataPath };

    // Startup's own turns and launch ticks, given time to run.
    await new Promise((resolve) => setTimeout(resolve, 250));
    expect(early).toEqual([]);
    // The engine's first tick is one of the readers, so it waits too.
    expect(logged.mock.calls.slice(linesBefore).flat()).not.toContain("[eo] engine started");

    windowLoaded = true;
    loadWindow();

    await vi.waitFor(() => expect(calls).toContain("decryptString"));
    expect(logged.mock.calls.slice(linesBefore).flat()).toContain("[eo] engine started");
  });
});

describe("the engine and the agent write bridge", () => {
  /**
   * The engine's start reconciles what a previous process left mid-run,
   * and each turn it sends reads the bridge's address as it is sent. A
   * relaunch whose window loaded before the bridge bound would send its
   * recoveries with no bridge — their `comment`, `attachment_add` and
   * `memory_note` answering that nothing could be written — and one whose
   * bridge bound first would not. So the engine waits for the bridge.
   */
  it("does not start until the write bridge is listening", async () => {
    bridgeGate.hold = new Promise<void>((resolve) => {
      bridgeGate.release = resolve;
    });
    const logged = vi.mocked(console.log);
    const linesBefore = logged.mock.calls.length;
    start();

    // The window has loaded (the fake platform's resolves at once); the bridge has not bound.
    await new Promise((resolve) => setTimeout(resolve, 100));
    expect(logged.mock.calls.slice(linesBefore).flat()).not.toContain("[eo] engine started");

    bridgeGate.release?.();
    await vi.waitFor(() => expect(logged.mock.calls.slice(linesBefore).flat()).toContain("[eo] engine started"));
  });

  it("starts all the same when the write bridge cannot bind", async () => {
    bridgeGate.hold = Promise.reject(new Error("no port for you"));
    const logged = vi.mocked(console.log);
    const linesBefore = logged.mock.calls.length;
    start();

    await vi.waitFor(() => expect(logged.mock.calls.slice(linesBefore).flat()).toContain("[eo] engine started"));
    expect(vi.mocked(console.warn).mock.calls.flat()).toContain("[eo] EO's agent write bridge is not listening: no port for you");
  });
});

describe("with `rustOwns: core`", () => {
  /**
   * Where the Rust core owns the loop (rust/W7D.md, the flip, item 2), the loop is its
   * supervisor's, and this process starts none of it: no engine (and so no scheduler tick), no
   * job scheduler, no trial loop listening, no agent write bridge and no device record. Each
   * is noted where it starts (`loopsStarted`), so one that comes back fails here by name.
   */
  it("starts no engine loop", async () => {
    loopsStarted.length = 0;
    const asked: string[] = [];
    const closing: { request: ((event: { preventDefault: () => void }) => void) | null } = { request: null };
    const quit = vi.fn();
    start({
      // Everything `core` implies, as the shell names it (core/owns.rs, `CORE_DRIVES`).
      rustOwns: new Set(["core", "jobs", "mcp", "notifier", "outbound", "provider-claude", "provider-codex", "runtimes", "view"]),
      // A core that answers everything as having nothing to say; its MCP host as not listening.
      callCore: (method) => {
        asked.push(method);
        return Promise.resolve(method.startsWith("core.mcp.") ? { listeningPort: null, problem: null } : null);
      },
      tellCore: () => {},
      onBeforeQuit: (handler) => {
        closing.request = handler;
      },
      quit,
    });

    // Started and asked to start: the core's supervisor is the loop.
    await vi.waitFor(() => expect(asked).toContain("core.supervisor.start"));
    expect(loopsStarted).toEqual([]);

    // The shutdown coordinator is still this process's, until the shell answers `closeRequested`
    // itself (rust/W7D.md, the flip, item 2): each step it takes is asked of the core's
    // supervisor, and nothing of a loop here is started or stopped by it.
    expect(closing.request).not.toBeNull();
    closing.request?.({ preventDefault: () => {} });
    await vi.waitFor(() => expect(quit).toHaveBeenCalledTimes(1));
    expect(asked).toEqual(expect.arrayContaining(["core.supervisor.beginClose", "core.supervisor.shutdown"]));
    expect(loopsStarted).toEqual([]);
  });
});
