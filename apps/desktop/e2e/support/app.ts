import path from "node:path";
import type { Readable } from "node:stream";
import type { Page } from "playwright";
import { launchTauriLinux } from "./tauri/linux.js";
import { launchTauriWindows } from "./tauri/windows.js";

/**
 * A launch of the app: the Tauri shell (`apps/shell`) beside the unchanged
 * renderer, the only build there is since the Electron one went (rust/W8.md
 * L2; E1 made it a target). It answers what the specs ask of a launch —
 * Playwright's `ElectronApplication` once — and nothing of a main process:
 * there is none to evaluate in. `tauri/linux.ts`' `TauriLinuxApp` and
 * `tauri/windows.ts`' `TauriWindowsApp` are the two.
 */
export interface App {
  /** The shell's process: its pid, and on Windows its output. */
  process(): { pid?: number | undefined; stdout?: Readable | null; stderr?: Readable | null };
  firstWindow(): Promise<Page>;
  windows(): Page[];
  /** Closes the window as a person does, then stops whatever of the launch is left. */
  close(): Promise<void>;
  /** The launch's own session bus on Linux, or null where it shares the run's. */
  readonly sessionBus?: string | null;
}

/**
 * The environment that gives a launch a home of its own.
 *
 * `HOME` is the home Node and git read on Linux and macOS, `USERPROFILE`
 * the one they read on Windows, and `XDG_CONFIG_HOME` where the app's data
 * lives on Linux. The launcher names the data directory outright as well
 * (`EO_SHELL_USER_DATA` at `<home>/.config/Electron`, `tauri/environment.ts`),
 * so a spec that opens `.config/Electron/eo.db` opens the app's database
 * wherever it runs. `extra` is anything else the spec's subject needs.
 */
export function homeEnv(home: string, extra: NodeJS.ProcessEnv = {}): NodeJS.ProcessEnv {
  return { ...process.env, HOME: home, XDG_CONFIG_HOME: path.join(home, ".config"), USERPROFILE: home, ...extra };
}

/**
 * Starts the app on a home and hands back its window.
 *
 * The window is the chat layout, the only one there is (EO-529), and it
 * opens on the conversation at `/chat`: the main window loads with no
 * address, and the frame sends an address it draws nothing at to its
 * home. First run, sign-in and an invitation sit above the frame, so a
 * fresh installation still lands on first run.
 *
 * Driven three ways, one per system (rust/W8.md, "For a person to decide",
 * item 1):
 *
 * - **Linux:** `tauri-driver` in front of WebKitWebDriver, and a thin
 *   adapter (`tauri/page.ts`) answering the part of Playwright's `Page` and
 *   `Locator` the specs use. Playwright cannot attach to WebKitGTK. The page
 *   is handed back as Playwright's type, so a spec reads the same on every
 *   system.
 * - **Windows:** WebView2 opened for Chromium's debugging protocol, and
 *   Playwright's own `Page` over `connectOverCDP`.
 * - **macOS:** no driver reaches WKWebView, so only `tauriLaunch.spec.ts`
 *   runs there (`playwright.config.ts`): the app starts, its window opens, it
 *   quits with nothing left.
 */
export async function launchApp(env: NodeJS.ProcessEnv, options: LaunchOptions = {}): Promise<{ app: App; window: Page }> {
  if (process.platform === "linux") {
    const { app, window } = await launchTauriLinux(env, options);
    return { app: app as unknown as App, window: window as unknown as Page };
  }
  if (process.platform === "win32") return launchTauriWindows(env);
  throw new Error(`no driver reaches the Tauri build's webview on ${process.platform}: only tauriLaunch.spec.ts runs there`);
}

/** What a spec may ask of a launch beyond its environment. */
export interface LaunchOptions {
  /**
   * A Secret Service on the launch's own session bus, with an unlocked
   * default collection, so the shell's keychain (`apps/shell/src/keychain`)
   * has somewhere to keep the key EO encrypts secrets with. Linux only; a
   * launch on its own bus has none otherwise.
   */
  keyring?: boolean;
  /**
   * A file the launch's own output is written to: what the shell says on
   * stderr, through tauri-driver (Linux), for a spec that reads EO's log.
   */
  log?: string;
}

/**
 * Closing the app at the end of a spec, without rolling a die.
 *
 * EO asks before it exits while an agent is working — "Agents are still
 * working", three buttons, the core's quit (`core/quit.rs`) — and in a test
 * nobody is there to answer it. So the launch closes the window as a person
 * does and, if its processes have not all gone in twenty seconds, stops
 * them: no spec leaves anything behind, and none waits on a question
 * nobody can answer.
 *
 * `app.spec.ts` closes its launch itself, because its first claim is about
 * the close: that no process is left behind. `shutdown.spec.ts` answers the
 * question, because the question is its subject.
 */
export async function closeApp(app: App): Promise<void> {
  await app.close();
}

/**
 * Attaches a repository to a fresh installation, past the UI (EO-317).
 *
 * First run is no longer "point EO at a repository" — it is the flow
 * the design describes: solo or organisation, the gallery, an optional Preview,
 * the template's blanks, the needs check. `firstRun.spec.ts` drives that
 * whole order as a person does, because it is the thing under test
 * there.
 *
 * Everywhere else it is *setup*, and setup is allowed to reach past the
 * UI — the same licence `seedItem` takes for an item and `worktrees.spec`
 * takes for a checkout. Driving six screens to reach the subject of a
 * spec about something else would make every one of those specs fail
 * when the flow changed a word, which is exactly the coupling that made
 * thirteen of them go through the old panel in the first place.
 *
 * It goes through the real channels, so what it creates is what the app
 * creates. On an installation with no project yet that is the developer's
 * first run — "Software feature to merge", named after the repository,
 * with the repository as its answer — because since EO-766 a project
 * made any other way starts with no pipeline, and every spec here wants
 * the seeded Delivery board: the template adopts it, step ids and all,
 * so `todo`, `review` and `ready_to_merge` are still what a seeded step
 * or route names. First run is then left the way "Go to the board" leaves
 * it, with the tour marked seen so no callout sits over the board a spec
 * is about to press. On an installation that already has a project, the
 * repository joins it through `repositories:create`, as Settings does.
 */
export async function attachRepository(window: Page, repoPath: string): Promise<void> {
  const name = repoPath.replace(/[\\/]+$/, "").split(/[\\/]/).pop() || repoPath;
  const state = (await window.evaluate(() => window.eo.ipc.invoke("firstRun:state" as never, undefined as never))) as {
    ok: boolean;
    data?: { done: boolean };
    error?: string;
  };
  if (!state.ok) throw new Error(`attachRepository(${repoPath}): firstRun:state failed: ${state.error ?? "unknown"}`);

  if (state.data?.done !== true) {
    // The prefix `repositories:create` would have suggested for the name.
    const keyPrefix = (name.toUpperCase().replace(/[^A-Z0-9]/g, "").slice(0, 4) || "EO").replace(/^[0-9]+/, "") || "EO";
    const used = (await window.evaluate(
      ([projectName, prefix, path]) =>
        window.eo.ipc.invoke("gallery:use" as never, {
          slug: "software-feature-to-merge",
          answers: { keyPrefix: prefix, repository: path },
          roleSlots: {},
          projectName,
        } as never),
      [name, keyPrefix, repoPath],
    )) as { ok: boolean; data?: { problem: string | null }; error?: unknown };
    if (!used.ok || used.data?.problem !== null) {
      throw new Error(`attachRepository(${repoPath}) failed: ${used.data?.problem ?? JSON.stringify(used.error) ?? "unknown"}`);
    }
    await window.evaluate(async () => {
      await window.eo.ipc.invoke("firstRun:tourSeen" as never, undefined as never);
      await window.eo.ipc.invoke("firstRun:finish" as never, undefined as never);
    });
    return;
  }

  const answer = await window.evaluate(
    ([path, repoName]) =>
      window.eo.ipc.invoke("repositories:create" as never, {
        // The directory's name, which is what the first-run panel sent
        // and what the needs check sends now.
        name: repoName,
        repoPath: path,
        baseBranch: "main",
        testCommand: null,
        lintCommand: null,
        buildCommand: null,
      } as never),
    [repoPath, name],
  );

  const result = answer as { ok: boolean; data?: { ok: boolean; problem: string | null }; error?: string };
  // Thrown rather than asserted: a spec whose fixture did not land
  // should fail here, naming the reason, rather than thirty seconds
  // later on an assertion about something else.
  if (!result.ok || result.data?.ok !== true) {
    throw new Error(`attachRepository(${repoPath}) failed: ${result.data?.problem ?? result.error ?? "unknown"}`);
  }
}

/**
 * Puts first run behind an installation that is going to stay empty
 * (EO-317).
 *
 * `attachRepository` is the usual way past the flow, because most specs
 * want a project anyway. This is for the ones whose subject is a screen
 * an installation with *no* project still has — the Runtimes tab, which
 * is about what this machine has installed rather than about any work —
 * and which reach it through a rail the flow is in front of.
 *
 * It takes the same exit "Continue with Preview only" takes, and writes
 * exactly what that writes: a settings row saying somebody has been
 * through it. Nothing is created.
 */
export async function skipFirstRun(window: Page): Promise<void> {
  await window.evaluate(() => window.eo.ipc.invoke("firstRun:finish" as never, undefined as never));
}

/**
 * Lays the window out at `width` × `height`, for a spec that measures
 * where things land: the real window, resized until its viewport is the
 * size (`tauri/page.ts`, `setViewportSize`).
 */
export async function sizeWindow(_app: App, page: Page, width: number, height: number): Promise<void> {
  await page.setViewportSize({ width, height });
}
