import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { test, type Page } from "@playwright/test";
import { closeApp, homeEnv, launchApp, skipFirstRun, type App } from "./support/app.js";
import { expect } from "./support/expect.js";

/**
 * The main window is kept from staying blank (EO-793, `apps/shell/src/recovery.rs`).
 *
 * The Electron build reloaded a main window whose renderer process had
 * gone, a little later each time, and after three reloads told the person
 * with a dialog whose "Try again" loaded the page once more. The shell does
 * the same from WebKitGTK's `web-process-terminated`, and this is asked of
 * the real thing: the window's web process killed out from under it, as a
 * crash would take it.
 *
 * WebKitWebDriver ends its session when the page's process dies ("session
 * deleted because of page crash"), so nothing after the kill is asked of the
 * page. It is watched from outside instead, as a person would see it: the
 * window's title, which the page sets and the shell copies to the window,
 * is marked before the kill and is the page's own again once a fresh load
 * has parsed it; a new web process is running; and EO's log says each step
 * in the Electron build's words, and that the reload's page loaded.
 *
 * Linux only: WebKitGTK's web process is a child of the shell there, and the
 * window and the dialog are found through `xdotool` (`support/quit.ts` says why).
 */

function cannotWatch(): string | null {
  if (process.platform !== "linux") return "the web content process is killed here only where it is WebKitGTK's, a child of the shell";
  if (process.env["DISPLAY"] === undefined) return "no X display to find the window on";
  if (spawnSync("xdotool", ["version"], { stdio: "ignore" }).status !== 0) return "no xdotool to find the window with";
  return null;
}

/** The shell's WebKit web processes: its children named WebKitWebProcess. */
function webProcesses(app: App): number[] {
  const shell = app.process().pid;
  if (shell === undefined) return [];
  const found: number[] = [];
  for (const entry of readdirSync("/proc")) {
    if (!/^\d+$/.test(entry)) continue;
    try {
      const stat = readFileSync(`/proc/${entry}/stat`, "utf8");
      // pid (comm) state ppid …; comm may hold spaces, so it is read to its closing parenthesis.
      const close = stat.lastIndexOf(")");
      const name = stat.slice(stat.indexOf("(") + 1, close);
      const [state, ppid] = stat.slice(close + 2).split(" ");
      if (state !== "Z" && Number(ppid) === shell && name.startsWith("WebKitWebProc")) found.push(Number(entry));
    } catch {
      // Gone, or not ours to read.
    }
  }
  return found;
}

/** Kills the window's web process, as a crash would end it, and says which it was. */
async function crash(app: App): Promise<number[]> {
  let killed: number[] = [];
  await expect.poll(() => (killed = webProcesses(app)).length, { message: "the shell's web process", timeout: 20_000 }).toBeGreaterThan(0);
  for (const pid of killed) process.kill(pid, "SIGKILL");
  return killed;
}

function xdotool(args: string[]): string {
  const result = spawnSync("xdotool", args, { encoding: "utf8", timeout: 5_000 });
  if (result.status !== 0) throw new Error(`xdotool ${args.join(" ")} failed: ${result.error?.message ?? result.stderr.trim()}`);
  return result.stdout.trim();
}

/** The X window whose whole title is `title`, or "" when there is none. */
function windowTitled(title: string): string {
  const found = spawnSync("xdotool", ["search", "--onlyvisible", "--name", `^${title}$`], { encoding: "utf8", timeout: 5_000 });
  return found.stdout?.trim().split("\n")[0] ?? "";
}

function titleOf(window: string): string {
  const found = spawnSync("xdotool", ["getwindowname", window], { encoding: "utf8", timeout: 5_000 });
  return found.status === 0 ? found.stdout.trim() : "";
}

/**
 * Gives the page a title of its own and finds its window by it: the window
 * shows the marked page until a fresh load sets the page's title again.
 */
async function markedWindow(page: Page, mark: string): Promise<string> {
  await page.evaluate((title) => {
    document.title = title;
  }, mark);
  let window = "";
  await expect.poll(() => (window = windowTitled(mark)), { message: `the window titled "${mark}"`, timeout: 10_000 }).not.toBe("");
  return window;
}

function logged(log: string): string {
  return existsSync(log) ? readFileSync(log, "utf8") : "";
}

/** How many of EO's log lines are exactly `line`. */
function count(log: string, line: string): number {
  return logged(log)
    .split("\n")
    .filter((said) => said.trim() === line).length;
}

test("a web process that dies is reloaded, and the window draws EO again", async () => {
  const reason = cannotWatch();
  test.skip(reason !== null, reason ?? "");
  test.setTimeout(120_000);
  const scratch = mkdtempSync(path.join(tmpdir(), "eo e2e recovery "));
  const home = path.join(scratch, "home");
  mkdirSync(home, { recursive: true });
  const log = path.join(scratch, "eo.log");
  const { app, window: page } = await launchApp(homeEnv(home), { log });

  try {
    await skipFirstRun(page);
    await expect(page.getByRole("region", { name: "Conversation" })).toBeVisible({ timeout: 10_000 });
    const window = await markedWindow(page, "before the crash");
    const killed = await crash(app);

    await expect.poll(() => count(log, "[eo] the main window's renderer process is gone: crashed"), { timeout: 10_000 }).toBe(1);
    expect(count(log, "[eo] reloading the main window (1 of 3)")).toBe(1);
    await expect.poll(() => count(log, "[eo] the main window loaded again (reload 1 of 3)"), { timeout: 30_000 }).toBe(1);
    // A fresh load, a second later: the page's own title on the window, in a web process of its own.
    await expect.poll(() => titleOf(window), { message: "the window's title after the reload", timeout: 30_000 }).not.toBe("before the crash");
    expect(titleOf(window)).not.toBe("");
    expect(webProcesses(app).filter((pid) => !killed.includes(pid)).length).toBeGreaterThan(0);
    expect(count(log, "[eo] reloading the main window (2 of 3)")).toBe(0);
  } finally {
    await closeApp(app);
    rmSync(scratch, { recursive: true, force: true });
  }
});

/** The dialog the shell shows once its reloads are spent (`recovery.rs` `giving_up`). */
const GAVE_UP = "EO could not load its window";

test("after three reloads the person is told, and Try again loads the page", async () => {
  const reason = cannotWatch();
  test.skip(reason !== null, reason ?? "");
  test.setTimeout(180_000);
  const scratch = mkdtempSync(path.join(tmpdir(), "eo e2e recovery gives up "));
  const home = path.join(scratch, "home");
  mkdirSync(home, { recursive: true });
  const log = path.join(scratch, "eo.log");
  const { app, window: page } = await launchApp(homeEnv(home), { log });

  try {
    await skipFirstRun(page);
    await expect(page.getByRole("region", { name: "Conversation" })).toBeVisible({ timeout: 10_000 });
    const window = await markedWindow(page, "before the crashes");
    const title = () => titleOf(window);

    // Each of the three reloads, and the web process each starts killed in its turn, once its page
    // has loaded. The window's title says so only after the first: the page set the mark itself, so
    // WebKitGTK tells the window when a fresh load puts "EO" back. After that the page's title is
    // "EO" before each crash and after each reload, and WebKitGTK says nothing of a title that has
    // not changed, so a later reload is watched through the shell's own word that EO's page, and
    // not an error page, finished loading, in a web process the crash did not take.
    let killed: number[] = [];
    for (let reload = 1; reload <= 3; reload += 1) {
      killed = await crash(app);
      await expect.poll(() => count(log, `[eo] reloading the main window (${reload} of 3)`), { timeout: 10_000 }).toBe(1);
      try {
        await expect.poll(() => count(log, `[eo] the main window loaded again (reload ${reload} of 3)`), { message: `reload ${reload}'s page loaded`, timeout: 30_000 }).toBe(1);
        if (reload === 1) await expect.poll(title, { message: "the page after reload 1", timeout: 10_000 }).not.toBe("before the crashes");
        expect(webProcesses(app).filter((pid) => !killed.includes(pid)).length).toBeGreaterThan(0);
      } catch (error) {
        // Said, since WebKitWebDriver's session is gone with the page and the window is all there is.
        const tail = logged(log).split("\n").slice(-40).join("\n");
        throw new Error(`${error instanceof Error ? error.message : String(error)}\nweb processes: ${JSON.stringify(webProcesses(app))}\nEO's log, last 40 lines:\n${tail}`, { cause: error });
      }
      expect(windowTitled(GAVE_UP)).toBe("");
    }

    // A fourth: the person is told, and nothing reloads until they answer.
    await crash(app);
    let dialog = "";
    await expect.poll(() => (dialog = windowTitled(GAVE_UP)), { message: `"${GAVE_UP}"`, timeout: 20_000 }).not.toBe("");
    expect(
      count(log, "[eo] the main window still could not load after 3 reloads (last: the renderer process crashed); telling the person rather than leaving it blank"),
    ).toBe(1);
    await new Promise((done) => setTimeout(done, 2_000));
    expect(logged(log).split("\n").filter((said) => said.startsWith("[eo] reloading the main window")).length).toBe(3);
    expect(logged(log).split("\n").filter((said) => said.startsWith("[eo] the main window loaded again")).length).toBe(3);

    // Drawn and mapped before it takes keys; "Try again" is the default button.
    await new Promise((done) => setTimeout(done, 500));
    xdotool(["windowfocus", "--sync", dialog]);
    xdotool(["key", "--clearmodifiers", "Return"]);
    await expect.poll(() => count(log, "[eo] reloading the main window, as the person asked"), { timeout: 10_000 }).toBe(1);
    await expect.poll(() => count(log, "[eo] the main window loaded again, as the person asked"), { timeout: 30_000 }).toBe(1);
    expect(webProcesses(app).length).toBeGreaterThan(0);
    expect(windowTitled(GAVE_UP)).toBe("");
  } finally {
    await closeApp(app);
    rmSync(scratch, { recursive: true, force: true });
  }
});
