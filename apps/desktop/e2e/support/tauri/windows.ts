import { spawn, spawnSync, type ChildProcess } from "node:child_process";
import { randomUUID } from "node:crypto";
import { closeSync, existsSync, mkdirSync, mkdtempSync, openSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { test } from "@playwright/test";
import { chromium, type Browser, type Page } from "playwright";
import { AGENT_CLIS, shellBinary, tauriEnvironment, userDataFor, webview2Arguments } from "./environment.js";
import { freePort, REPOSITORY } from "./linux.js";

/**
 * The Windows Tauri target: WebView2 started with Chromium's debugging port
 * open (`WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS`), and Playwright attached to
 * it over CDP, so a spec gets Playwright's own `Page` and every assertion is
 * Playwright's.
 *
 * Written and typechecked on Linux; it has not run on Windows yet (rust/W8.md E1).
 */

const sleep = (ms: number) => new Promise<void>((done) => setTimeout(done, ms));

/** The address WebView2 serves a Tauri app's pages from on Windows. */
export const WINDOWS_ORIGIN = "http://tauri.localhost";

/** Whether `url` is the main window's page rather than the canvas, the debug window or a blank one. */
export function isMainWindowUrl(url: string): boolean {
  if (!url.startsWith(WINDOWS_ORIGIN) && !url.startsWith("tauri://localhost") && !url.startsWith("https://tauri.localhost")) return false;
  return !/[?&]window=/.test(url);
}

function holdsAgentCli(directory: string): boolean {
  return AGENT_CLIS.some((name) => ["", ".exe", ".cmd", ".ps1"].some((suffix) => existsSync(path.join(directory, `${name}${suffix}`))));
}

/**
 * What WebView2 was started with, for a launch whose debugging port never answered: each
 * `msedgewebview2.exe` with its parent and command line, and the TCP ports each listens on.
 */
function webviewProcesses(): string {
  const script = [
    "$found = @(Get-CimInstance Win32_Process -Filter \"name='msedgewebview2.exe'\")",
    "foreach ($p in $found) { 'pid ' + $p.ProcessId + ' parent ' + $p.ParentProcessId + ': ' + $p.CommandLine }",
    "$ids = $found | ForEach-Object { $_.ProcessId }",
    "Get-NetTCPConnection -State Listen -ErrorAction SilentlyContinue | Where-Object { $ids -contains $_.OwningProcess } | ForEach-Object { 'listening: ' + $_.LocalAddress + ':' + $_.LocalPort + ' (pid ' + $_.OwningProcess + ')' }",
    "if ($found.Count -eq 0) { 'no msedgewebview2.exe is running' }",
  ].join("; ");
  const result = spawnSync("powershell.exe", ["-NoProfile", "-NonInteractive", "-Command", script], { encoding: "utf8", timeout: 30_000 });
  return (result.stdout ?? "").trim() || `powershell said nothing: ${result.error?.message ?? (result.stderr ?? "").trim()}`;
}

/**
 * The WebView2 processes still running on `folder`, the launch's own WebView2 profile: the
 * browser process and its helpers outlive the shell by a moment, holding files in the profile
 * as they go, so a spec that deletes its home as soon as the shell has exited is refused
 * (EPERM). Matched on the profile named in each command line, so another launch's are not
 * counted.
 */
function webviewProcessesOn(folder: string): string[] {
  const script = [
    "$folder = $env:EO_E2E_WEBVIEW2_FOLDER",
    "@(Get-CimInstance Win32_Process -Filter \"name='msedgewebview2.exe'\") | Where-Object { $_.CommandLine -and $_.CommandLine.Contains($folder) } | ForEach-Object { 'pid ' + $_.ProcessId + ': ' + $_.CommandLine }",
  ].join("; ");
  const result = spawnSync("powershell.exe", ["-NoProfile", "-NonInteractive", "-Command", script], {
    encoding: "utf8",
    timeout: 30_000,
    env: { ...process.env, EO_E2E_WEBVIEW2_FOLDER: folder },
  });
  return (result.stdout ?? "")
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter((line) => line !== "");
}

/**
 * The shell's main window's outer size in physical pixels, after resizing it to `size` if one is
 * given. Over CDP, Playwright's `setViewportSize` only emulates a viewport inside the window,
 * which no minimum reaches; and user32's SetWindowPos moves the real edge but does not ask the
 * window for its minimum either. A person dragging the edge is held to what the window answers
 * WM_GETMINMAXINFO with, so the resize asks the same and holds to it.
 */
function mainWindowSize(pid: number, size?: { width: number; height: number }): { width: number; height: number } {
  const script = [
    "Add-Type -TypeDefinition 'using System; using System.Runtime.InteropServices; public static class EoE2eWindow { [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; } [StructLayout(LayoutKind.Sequential)] public struct MINMAXINFO { public int ReservedX, ReservedY, MaxSizeX, MaxSizeY, MaxPositionX, MaxPositionY, MinTrackX, MinTrackY, MaxTrackX, MaxTrackY; } [DllImport(\"user32.dll\")] public static extern bool GetWindowRect(IntPtr h, out RECT r); [DllImport(\"user32.dll\")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags); [DllImport(\"user32.dll\")] public static extern IntPtr SendMessage(IntPtr h, uint message, IntPtr w, ref MINMAXINFO l); }'",
    "$h = (Get-Process -Id $env:EO_E2E_PID).MainWindowHandle",
    // WM_GETMINMAXINFO; a minimum the window leaves at zero is no minimum.
    "$m = New-Object EoE2eWindow+MINMAXINFO; [void][EoE2eWindow]::SendMessage($h, 0x24, [IntPtr]::Zero, [ref]$m)",
    // SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE
    "if ($env:EO_E2E_SIZE) { $w, $t = $env:EO_E2E_SIZE -split 'x'; $w = [Math]::Max([int]$w, $m.MinTrackX); $t = [Math]::Max([int]$t, $m.MinTrackY); [void][EoE2eWindow]::SetWindowPos($h, [IntPtr]::Zero, 0, 0, $w, $t, 0x16) }",
    "$r = New-Object EoE2eWindow+RECT; [void][EoE2eWindow]::GetWindowRect($h, [ref]$r)",
    "'' + ($r.Right - $r.Left) + 'x' + ($r.Bottom - $r.Top)",
  ].join("; ");
  const result = spawnSync("powershell.exe", ["-NoProfile", "-NonInteractive", "-Command", script], {
    encoding: "utf8",
    timeout: 30_000,
    env: { ...process.env, EO_E2E_PID: String(pid), EO_E2E_SIZE: size === undefined ? "" : `${size.width}x${size.height}` },
  });
  const match = /^(\d+)x(\d+)$/m.exec(result.stdout ?? "");
  if (match === null) throw new Error(`the main window's size could not be read: ${(result.stderr ?? "").trim() || result.error?.message || "nothing said"}`);
  return { width: Number(match[1]), height: Number(match[2]) };
}

/**
 * `page.setViewportSize`, made by resizing the real window until its viewport is `size`, as the
 * Linux adapter does (`page.ts`): measured, since the window's frame is not assumed. Throws, as
 * there, when the window will not reach it — a minimum it is held to.
 */
function sizeRealWindow(pid: number, page: Page): (size: { width: number; height: number }) => Promise<void> {
  const inner = () => page.evaluate(() => ({ width: window.innerWidth, height: window.innerHeight, ratio: window.devicePixelRatio }));
  return async (size) => {
    for (let attempt = 0; attempt < 5; attempt += 1) {
      const now = await inner();
      if (now.width === size.width && now.height === size.height) return;
      const outer = mainWindowSize(pid);
      mainWindowSize(pid, {
        width: Math.round(outer.width + (size.width - now.width) * now.ratio),
        height: Math.round(outer.height + (size.height - now.height) * now.ratio),
      });
      await sleep(250);
    }
    const reached = await inner();
    if (reached.width !== size.width || reached.height !== size.height) {
      throw new Error(`setViewportSize(${size.width}×${size.height}) reached ${reached.width}×${reached.height}`);
    }
  };
}

export class TauriWindowsApp {
  readonly kind = "tauri";
  private closed = false;

  constructor(
    private readonly child: ChildProcess,
    private readonly browser: Browser,
    private readonly page: Page,
    private readonly scratch: string,
    private readonly webview2Folder: string,
  ) {}

  process(): ChildProcess {
    return this.child;
  }

  async firstWindow(): Promise<Page> {
    return this.page;
  }

  windows(): Page[] {
    return this.closed ? [] : [this.page];
  }

  /** The window's close button, as a person presses it; then the process tree, if it is still there. */
  async close(): Promise<void> {
    if (this.closed) return;
    this.closed = true;
    await this.page
      .evaluate(() => {
        const host = document.querySelector("[data-eo-window-controls]");
        (host?.shadowRoot?.querySelector('[data-action="close"]') as HTMLElement | null | undefined)?.click();
      })
      .catch(() => {});
    const exited = new Promise<boolean>((done) => {
      if (this.child.exitCode !== null) done(true);
      else this.child.once("exit", () => done(true));
    });
    const gone = await Promise.race([exited, sleep(20_000).then(() => false)]);
    if (!gone && this.child.pid !== undefined) spawnSync("taskkill", ["/PID", String(this.child.pid), "/T", "/F"], { stdio: "ignore" });
    await this.browser.close().catch(() => {});
    // What the shell said, into the run's log: on a runner nothing else is left to read once the
    // scratch is gone. Written out rather than attached, since the list reporter cuts a text
    // attachment at 300 characters, and whole, since the line that explains a failure can be
    // anywhere in it.
    const output = path.join(this.scratch, "shell.log");
    if (existsSync(output)) {
      let title = "a launch";
      try {
        title = test.info().title;
      } catch {
        // Closed outside a test.
      }
      process.stdout.write(`\n── what the shell said, ${title} ──\n${readFileSync(output, "utf8").trimEnd()}\n── end of the shell's output ──\n`);
    }
    rmSync(this.scratch, { recursive: true, force: true });
    // Quit is not over until WebView2 has let go of the launch's profile: the spec's home is
    // deleted next. Twenty seconds is far past the moment it takes; past it they are left over.
    const started = Date.now();
    let left = webviewProcessesOn(this.webview2Folder);
    while (left.length > 0 && Date.now() - started < 20_000) {
      await sleep(250);
      left = webviewProcessesOn(this.webview2Folder);
    }
    if (left.length > 0) throw new Error(`WebView2 was still running on ${this.webview2Folder} 20s after the shell exited:\n${left.join("\n")}`);
  }
}

export async function launchTauriWindows(env: NodeJS.ProcessEnv): Promise<{ app: TauriWindowsApp; window: Page }> {
  const home = env["HOME"] ?? env["USERPROFILE"];
  if (home === undefined) throw new Error("launchApp needs a home (homeEnv) under the Tauri target");
  const binary = shellBinary(process.env, REPOSITORY, "win32");
  if (!existsSync(binary)) throw new Error(`no Tauri shell at ${binary}: build it with \`cargo build --bin eo-shell\` in apps/shell`);
  const backend = path.join(REPOSITORY, "apps", "desktop", "out", "shell", "index.js");
  const scratch = mkdtempSync(path.join(tmpdir(), "eo-e2e-tauri-"));
  // Windows takes no symlink without a privilege, and WebView2 needs no `node` beside it: the
  // shell is told where Node is, and the search path keeps this machine's own.
  const bin = path.join(scratch, "bin");
  mkdirSync(bin, { recursive: true });
  const userData = userDataFor(home);
  mkdirSync(userData, { recursive: true });
  const port = await freePort();
  const webview2Folder = path.join(home, "webview2");
  const environment = tauriEnvironment({
    env: {
      ...env,
      WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: webview2Arguments(port, env["WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS"]),
      // WebView2's own profile, under the launch's home, as Electron's userData is.
      WEBVIEW2_USER_DATA_FOLDER: webview2Folder,
    },
    platform: "win32",
    userData,
    node: process.execPath,
    backend,
    bin,
    marker: randomUUID(),
    holdsAgentCli,
  });
  // The shell's own output, in the error when the page never comes: a launch that stalls says
  // nothing over CDP, and on a runner nothing else is left to read once it is ended.
  const output = path.join(scratch, "shell.log");
  const said = openSync(output, "w");
  const child = spawn(binary, [], { env: environment, stdio: ["ignore", said, said] });
  closeSync(said);
  try {
    const endpoint = `http://127.0.0.1:${port}`;
    const started = Date.now();
    for (;;) {
      if (child.exitCode !== null) throw new Error(`the shell exited with ${child.exitCode} before WebView2 opened its debugging port`);
      const answered = await fetch(`${endpoint}/json/version`).then((response) => response.ok).catch(() => false);
      if (answered) break;
      if (Date.now() - started > 60_000) throw new Error(`WebView2 did not open its debugging port (${port}) in 60s`);
      await sleep(250);
    }
    const browser = await chromium.connectOverCDP(endpoint);
    let page: Page | undefined;
    while (page === undefined) {
      page = browser
        .contexts()
        .flatMap((context) => context.pages())
        .find((candidate) => isMainWindowUrl(candidate.url()));
      if (page !== undefined) break;
      if (Date.now() - started > 60_000) throw new Error("no main window appeared over CDP in 60s");
      await sleep(250);
    }
    if (child.pid !== undefined) page.setViewportSize = sizeRealWindow(child.pid, page);
    await page.waitForLoadState("domcontentloaded");
    await page.waitForFunction(() => (document.getElementById("root")?.childElementCount ?? 0) > 0, undefined, { timeout: 60_000 });
    return { app: new TauriWindowsApp(child, browser, page, scratch, webview2Folder), window: page };
  } catch (error) {
    const webviews = webviewProcesses();
    if (child.pid !== undefined) spawnSync("taskkill", ["/PID", String(child.pid), "/T", "/F"], { stdio: "ignore" });
    const tail = existsSync(output) ? readFileSync(output, "utf8").split("\n").slice(-60).join("\n") : "";
    rmSync(scratch, { recursive: true, force: true });
    const asked = environment["WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS"] ?? "";
    throw new Error(
      `${error instanceof Error ? error.message : String(error)}\nthe shell said, last 60 lines:\n${tail}\nWebView2 was asked for: ${asked}\nWebView2's processes:\n${webviews}`,
      { cause: error },
    );
  }
}
