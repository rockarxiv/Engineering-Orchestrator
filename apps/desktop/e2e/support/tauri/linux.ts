import { spawn, type ChildProcess } from "node:child_process";
import { randomUUID } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, symlinkSync } from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { AGENT_CLIS, LAUNCH_MARKER, shellBinary, tauriEnvironment, userDataFor } from "./environment.js";
import { TauriPage } from "./page.js";
import { ready, WebDriverSession } from "./webdriver.js";

/**
 * The Linux Tauri target: the debug shell build started by WebKitWebDriver
 * through `tauri-driver`, one driver per launch so each launch has its own
 * environment, and the page handed to the spec through the adapter.
 */

const sleep = (ms: number) => new Promise<void>((done) => setTimeout(done, ms));

/** The repository root, from `apps/desktop/e2e/support/tauri`. */
export const REPOSITORY = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../../../../..");

/** A port nothing is listening on, from the system. */
export function freePort(): Promise<number> {
  return new Promise((resolve, reject) => {
    const server = createServer();
    server.unref();
    server.on("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const address = server.address();
      server.close(() => (typeof address === "object" && address !== null ? resolve(address.port) : reject(new Error("no port"))));
    });
  });
}

/** A program on the search path this process was started with. */
function onPath(name: string): string | null {
  for (const directory of (process.env["PATH"] ?? "").split(":")) {
    if (directory !== "" && existsSync(path.join(directory, name))) return path.join(directory, name);
  }
  return null;
}

function holdsAgentCli(directory: string): boolean {
  return AGENT_CLIS.some((name) => existsSync(path.join(directory, name)));
}

/**
 * A launch's processes, told apart by the marker in their environment, the
 * drivers in front of it (`except`, by executable) left out. A zombie is not
 * running.
 */
export function processesMarked(marker: string, except: ReadonlySet<string>): number[] {
  const found: number[] = [];
  for (const entry of readdirSync("/proc")) {
    if (!/^\d+$/.test(entry)) continue;
    try {
      const stat = readFileSync(`/proc/${entry}/stat`, "utf8");
      if (/^\d+ \(.*\) Z /s.test(stat)) continue;
      const executable = executableOf(Number(entry));
      if (executable !== null && except.has(executable)) continue;
      if (readFileSync(`/proc/${entry}/environ`, "latin1").split("\0").includes(`${LAUNCH_MARKER}=${marker}`)) found.push(Number(entry));
    } catch {
      // Gone, or not ours to read.
    }
  }
  return found;
}

function executableOf(pid: number): string | null {
  try {
    return realpathSync(`/proc/${pid}/exe`);
  } catch {
    return null;
  }
}

/** The click on the overlay's close button a person makes (`apps/shell/src/bridge.js`). */
export const CLOSE_LIKE_A_PERSON = `const host = document.querySelector('[data-eo-window-controls]');
const button = host && host.shadowRoot && host.shadowRoot.querySelector('[data-action="close"]');
if (button) button.click();
return button !== null && button !== undefined;`;

/** Stops each helper, gently and then not, and waits for it to go. */
async function stopAll(helpers: ChildProcess[]): Promise<void> {
  await Promise.all(
    helpers.map(
      (helper) =>
        new Promise<void>((done) => {
          if (helper.exitCode !== null || helper.signalCode !== null) {
            done();
            return;
          }
          helper.once("exit", () => done());
          helper.kill("SIGTERM");
          setTimeout(() => {
            helper.kill("SIGKILL");
            done();
          }, 5000).unref();
        }),
    ),
  );
}

/**
 * A private D-Bus session bus, from `dbus-daemon` where this machine has one,
 * or null to share the bus this run was started on.
 */
async function sessionBus(): Promise<{ address: string; process: ChildProcess } | null> {
  const daemon = onPath("dbus-daemon");
  if (daemon === null) return null;
  const bus = spawn(daemon, ["--session", "--nofork", "--print-address=1"], { stdio: ["ignore", "pipe", "ignore"] });
  const address = await new Promise<string | null>((done) => {
    let seen = "";
    bus.stdout?.on("data", (chunk: Buffer) => {
      seen += chunk.toString();
      const line = seen.split("\n")[0];
      if (seen.includes("\n") && line !== undefined) done(line.trim());
    });
    bus.once("exit", () => done(null));
    setTimeout(() => done(null), 10_000).unref();
  });
  if (address === null || address === "") {
    bus.kill("SIGKILL");
    return null;
  }
  return { address, process: bus };
}

export class TauriLinuxApp {
  readonly kind = "tauri";
  private closed = false;

  constructor(
    private readonly page: TauriPage,
    /** tauri-driver, and the launch's own session bus where it has one: stopped last. */
    private readonly helpers: ChildProcess[],
    private readonly marker: string,
    private readonly drivers: ReadonlySet<string>,
    private readonly binary: string,
    private readonly scratch: string,
    /** Removed once `close` has run: see `onWorkerExit`. */
    private readonly onExit: () => void,
  ) {}

  /** The shell's process, found by its binary and this launch's marker, as Playwright's `app.process()`. */
  process(): { pid: number | undefined } {
    const shell = realpathSync(this.binary);
    const pid = processesMarked(this.marker, this.drivers).find((candidate) => executableOf(candidate) === shell);
    return { pid };
  }

  async firstWindow(): Promise<TauriPage> {
    return this.page;
  }

  windows(): TauriPage[] {
    return this.closed ? [] : [this.page];
  }

  evaluate(): never {
    throw new Error("app.evaluate reaches Electron's main process, which the Tauri build does not have: this spec is Electron-only (support/electronOnly.ts)");
  }

  /**
   * Closes the app as a person does — the window's close button, which
   * asks the backend first — and waits for every process of this launch to
   * go. If they have not gone in twenty seconds (the backend asked a
   * question nobody can answer, as a teardown with an agent working can),
   * they are stopped, so no spec leaves anything behind.
   */
  async close(): Promise<void> {
    if (this.closed) return;
    this.closed = true;
    await this.page.session.execute(CLOSE_LIKE_A_PERSON).catch(() => false);
    const started = Date.now();
    while (processesMarked(this.marker, this.drivers).length > 0 && Date.now() - started < 20_000) await sleep(100);
    for (const signal of ["SIGTERM", "SIGKILL"] as const) {
      const left = processesMarked(this.marker, this.drivers);
      if (left.length === 0) break;
      for (const pid of left) {
        try {
          process.kill(pid, signal);
        } catch {
          // Already gone.
        }
      }
      await sleep(1000);
    }
    await this.page.session.close().catch(() => null);
    await stopAll(this.helpers);
    rmSync(this.scratch, { recursive: true, force: true });
    process.off("exit", this.onExit);
  }
}

/**
 * What a worker that exits before `close` has run — a test cut short by its
 * timeout, whose teardown never ran to the end — stops on its way out: the
 * launch's processes, its helpers and its scratch directory, all
 * synchronously, as an `exit` listener must. Without it tauri-driver and the
 * shell outlive the run.
 */
function onWorkerExit(helpers: readonly ChildProcess[], marker: string, drivers: ReadonlySet<string>, scratch: string): () => void {
  return () => {
    for (const pid of processesMarked(marker, drivers)) {
      try {
        process.kill(pid, "SIGKILL");
      } catch {
        // Already gone.
      }
    }
    for (const helper of helpers) if (helper.exitCode === null && helper.signalCode === null) helper.kill("SIGKILL");
    rmSync(scratch, { recursive: true, force: true });
  };
}

/**
 * Starts the Tauri build on the environment a spec built with `homeEnv`, and
 * hands back the app and its window once the renderer has drawn.
 */
export async function launchTauriLinux(env: NodeJS.ProcessEnv): Promise<{ app: TauriLinuxApp; window: TauriPage }> {
  const home = env["HOME"];
  if (home === undefined) throw new Error("launchApp needs a HOME (homeEnv) under the Tauri target");
  const binary = shellBinary(process.env, REPOSITORY, "linux");
  if (!existsSync(binary)) throw new Error(`no Tauri shell at ${binary}: build it with \`cargo build --bin eo-shell\` in apps/shell`);
  const backend = path.join(REPOSITORY, "apps", "desktop", "out", "shell", "index.js");
  if (!existsSync(backend)) throw new Error(`no backend at ${backend}: \`pnpm build:shell\` in apps/desktop`);
  const tauriDriver = process.env["EO_E2E_TAURI_DRIVER"] ?? onPath("tauri-driver") ?? path.join(process.env["HOME"] ?? "", ".cargo", "bin", "tauri-driver");
  const nativeDriver = process.env["EO_E2E_NATIVE_DRIVER"] ?? onPath("WebKitWebDriver") ?? "/usr/bin/WebKitWebDriver";
  for (const [what, where] of [
    ["tauri-driver", tauriDriver],
    ["WebKitWebDriver", nativeDriver],
  ] as const) {
    if (!existsSync(where)) throw new Error(`no ${what} at ${where}: see apps/desktop/e2e/README.md, "Against the Tauri build"`);
  }

  // A directory of this launch's own, outside its home: the `node` the backend's helpers find.
  const scratch = mkdtempSync(path.join(tmpdir(), "eo-e2e-tauri-"));
  const bin = path.join(scratch, "bin");
  mkdirSync(bin, { recursive: true });
  symlinkSync(process.execPath, path.join(bin, "node"));
  const userData = userDataFor(home);
  mkdirSync(userData, { recursive: true });
  const marker = randomUUID();
  // A session bus of the launch's own, so nothing one launch leaves on the bus reaches the next.
  // It was first for the shell's single-instance lock, a name on the session bus that was one
  // per app identifier (rust/W8.md E1); since LF-3 the name is one per data directory, as
  // Electron's lock is per userData, so two launches on two homes no longer collide on it.
  const bus = await sessionBus();
  const environment = tauriEnvironment({
    env: {
      ...env,
      WEBKIT_DISABLE_COMPOSITING_MODE: env["WEBKIT_DISABLE_COMPOSITING_MODE"] ?? "1",
      ...(bus === null ? {} : { DBUS_SESSION_BUS_ADDRESS: bus.address }),
    },
    platform: "linux",
    userData,
    node: process.execPath,
    backend,
    bin,
    marker,
    holdsAgentCli,
  });

  // The drivers carry the marker too (it is how it reaches the app), and are not the app.
  const drivers = new Set([realpathSync(tauriDriver), realpathSync(nativeDriver)]);
  const port = await freePort();
  const nativePort = await freePort();
  const helpers: ChildProcess[] = bus === null ? [] : [bus.process];
  const driver = spawn(tauriDriver, ["--port", String(port), "--native-port", String(nativePort), "--native-driver", nativeDriver], {
    env: environment,
    stdio: ["ignore", "ignore", process.env["EO_E2E_DRIVER_LOG"] === "1" ? "inherit" : "ignore"],
  });
  helpers.unshift(driver);
  const onExit = onWorkerExit(helpers, marker, drivers, scratch);
  process.once("exit", onExit);
  const base = `http://127.0.0.1:${port}`;
  try {
    const started = Date.now();
    while (!(await ready(base))) {
      if (driver.exitCode !== null) throw new Error(`tauri-driver exited with ${driver.exitCode}`);
      if (Date.now() - started > 20_000) throw new Error("tauri-driver did not answer in 20s");
      await sleep(100);
    }
    const session = await WebDriverSession.open(base, { "tauri:options": { application: binary } });
    await session.timeouts({ script: 60_000 });
    const window = new TauriPage(session);
    await window.waitForRenderer();
    return { app: new TauriLinuxApp(window, helpers, marker, drivers, binary, scratch, onExit), window };
  } catch (error) {
    await stopAll(helpers);
    for (const pid of processesMarked(marker, drivers)) {
      try {
        process.kill(pid, "SIGKILL");
      } catch {
        // Already gone.
      }
    }
    rmSync(scratch, { recursive: true, force: true });
    process.off("exit", onExit);
    throw error;
  }
}
