import { spawn } from "node:child_process";
import { closeSync, existsSync, mkdirSync, mkdtempSync, openSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { expect, test } from "@playwright/test";
import { homeEnv } from "./support/app.js";
import { AGENT_CLIS, ownsAWindow, shellBinary, tauriEnvironment, userDataFor } from "./support/tauri/environment.js";
import { REPOSITORY } from "./support/tauri/linux.js";
import { processTree, quitApp, stacks, windowList } from "./support/tauri/macos.js";

/**
 * The Tauri build on macOS, where nothing can drive its webview (rust/W8.md
 * E1, decided): it starts, its window opens, its core starts, and it quits
 * with nothing left running. Behaviour is Linux's and Windows' to prove — the renderer is the
 * same code on all three.
 *
 * Only here: on macOS (`playwright.config.ts` runs nothing else there), and
 * skipped everywhere else.
 */

const sleep = (ms: number) => new Promise<void>((done) => setTimeout(done, ms));

test("the Tauri build starts, opens its window, and quits leaving nothing running", async () => {
  test.skip(process.platform !== "darwin", "the macOS launch smoke test: macOS only");
  test.setTimeout(120_000);

  const scratch = mkdtempSync(path.join(tmpdir(), "eo e2e tauri launch "));
  const home = path.join(scratch, "home");
  const bin = path.join(scratch, "bin");
  mkdirSync(home, { recursive: true });
  mkdirSync(bin, { recursive: true });
  const binary = shellBinary(process.env, REPOSITORY, "darwin");
  expect(existsSync(binary), `a debug shell build at ${binary}`).toBe(true);

  const env = tauriEnvironment({
    env: homeEnv(home),
    platform: "darwin",
    userData: userDataFor(home),
    node: process.execPath,
    backend: path.join(REPOSITORY, "apps", "desktop", "out", "shell", "index.js"),
    bin,
    marker: "launch-smoke",
    holdsAgentCli: (directory) => AGENT_CLIS.some((name) => existsSync(path.join(directory, name))),
  });
  // The shell's own output, kept for the failure's message: nothing drives this launch, so what
  // it said is all there is to go on when its window does not come.
  const output = path.join(scratch, "shell.log");
  const said = openSync(output, "w");
  const shell = spawn(binary, [], { env, stdio: ["ignore", said, said] });
  closeSync(said);
  const exited = new Promise<number | null>((done) => shell.once("exit", (code) => done(code)));
  const seen = (pid: number): string => {
    let windows: unknown;
    try {
      windows = windowList();
    } catch (error) {
      windows = `the window list could not be read: ${String(error)}`;
    }
    const its = Array.isArray(windows) ? windows.filter((entry: unknown) => (entry as Record<string, unknown> | null)?.["kCGWindowOwnerPID"] === pid) : windows;
    const tail = existsSync(output) ? readFileSync(output, "utf8").split("\n").slice(-60).join("\n") : "";
    // Its threads' stacks, the main thread's first, cut to what fits a failure's message.
    const where = shell.exitCode === null ? stacks(pid).split("\n").slice(0, 120).join("\n") : "(it has exited)";
    return [`exit code: ${String(shell.exitCode)}`, `its windows: ${JSON.stringify(its)}`, "what it said, last 60 lines:", tail, "where it is:", where].join("\n");
  };

  try {
    const pid = shell.pid;
    expect(pid, "the shell started").toBeDefined();
    try {
      await expect.poll(() => ownsAWindow(windowList(), pid!), { timeout: 60_000, message: "the shell's window is on screen" }).toBe(true);
    } catch (error) {
      throw new Error(`${error instanceof Error ? error.message : String(error)}\n${seen(pid!)}`, { cause: error });
    }

    // The core started behind it: a launch that opened a window over a core that never ran has not
    // started. Since L1 no Node backend is spawned, and WKWebView's helpers are launchd's XPC
    // services rather than the shell's children, so the shell's own word is what says so.
    const said = () => (existsSync(output) ? readFileSync(output, "utf8") : "");
    await expect.poll(() => said().includes("[eo] engine started"), { timeout: 30_000, message: "the core's engine started" }).toBe(true);
    const running = processTree(pid!);

    expect(quitApp(pid!), "the quit was sent").toBe(true);
    const code = await Promise.race([exited, sleep(30_000).then(() => "still running" as const)]);
    expect(code, "the shell quit when asked").toBe(0);
    await expect
      .poll(
        () =>
          running.filter((id) => {
            try {
              process.kill(id, 0);
              return true;
            } catch {
              return false;
            }
          }),
        { timeout: 15_000, message: "nothing the launch started is left running" },
      )
      .toEqual([]);
  } finally {
    if (shell.exitCode === null) shell.kill("SIGKILL");
    rmSync(scratch, { recursive: true, force: true });
  }
});
