import path from "node:path";
import { fileURLToPath } from "node:url";
import { _electron as electron, type ElectronApplication, type Page } from "playwright";
import { target } from "./target.js";
import { launchTauriLinux, TauriLinuxApp } from "./tauri/linux.js";
import { launchTauriWindows, TauriWindowsApp } from "./tauri/windows.js";

/** The built main process every spec launches. `pnpm e2e` builds it first. */
const mainEntry = path.join(path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../.."), "out/main/index.js");

/**
 * The environment that gives a launch a home of its own.
 *
 * `HOME` is the home Node and git read on Linux and macOS, `USERPROFILE`
 * the one they read on Windows, and `XDG_CONFIG_HOME` where Electron puts
 * `userData` on Linux. On macOS and Windows no variable moves `userData`,
 * which is why `launchApp` names it outright. `extra` is anything else the
 * spec's subject needs.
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
 */
export async function launchApp(env: NodeJS.ProcessEnv): Promise<{ app: ElectronApplication; window: Page }> {
  if (target === "tauri") return launchTauri(env);
  // Only the variables that are set: Electron takes strings, and an
  // inherited variable that is unset is not one.
  const strings = Object.fromEntries(Object.entries(env).filter((entry): entry is [string, string] => entry[1] !== undefined));
  // `userData` named outright, under the launch's own home, at the place
  // XDG_CONFIG_HOME already puts it on Linux. On macOS and Windows
  // Electron finds it from the signed-in account rather than from any
  // variable, so without this every spec there shared one installation —
  // database, first-run state and the single-instance lock that makes a
  // second launch quit without a window. One place on every platform, so
  // a spec that opens `.config/Electron/eo.db` opens the app's database
  // wherever it runs.
  const home = env["HOME"];
  const userData = home ? [`--user-data-dir=${path.join(home, ".config", "Electron")}`] : [];
  const app = await electron.launch({ args: [mainEntry, ...userData], env: strings });
  const window = await app.firstWindow();
  await window.waitForLoadState("domcontentloaded");
  return { app, window };
}

/**
 * Closing the app at the end of a spec, without rolling a die.
 *
 * `app.close()` on its own is a coin flip for any spec that lets the
 * engine dispatch. EO asks before it exits while an agent is working —
 * "Agents are still working", three buttons, see
 * `shutdownCoordinator.ts` — and in a test nobody is there to answer it.
 * The app then sits on a native dialog that will never be dismissed, the
 * test burns its 30s timeout, and the worker burns another 30s on
 * teardown: one cause, two clocks, and a failure whose message names
 * neither. Measured on the archive spec at two failures in ten runs
 * before this, and none in twelve after; the same shape had already
 * turned CI red twice on changes that had nothing to do with it —
 * `configurePipeline` (a spec since removed) on one branch, `archive` on
 * the next.
 *
 * So the dialog is answered before the close, with the answer a teardown
 * means: *Stop agents and close*. Nothing is asserted about it — a
 * spec that never raises one closes exactly as it did before.
 *
 * Two specs do not use it. `shutdown.spec.ts`, because the dialog is its
 * subject: it stubs the same call itself and drives all three answers
 * through it. And `app.spec.ts`, which launches with no repository — so
 * there is no work to be mid-flight — and whose first claim is about the
 * close itself, that no process is left behind; swallowing anything
 * there would be swallowing the thing it asserts.
 */
export async function closeApp(app: ElectronApplication): Promise<void> {
  const tauri = tauriApp(app);
  if (tauri !== null) {
    await tauri.close();
    return;
  }
  // Swallowed, both of them, and only here: by this point the spec's
  // assertions have all run, and the two ways these throw are an app
  // that has already gone — which is what a spec that closed its own
  // window wanted — and a process that exited while we were asking.
  // Neither is a failure of the thing under test, and a hang is not
  // something a catch could have helped with anyway.
  await app
    .evaluate(({ dialog }) => {
      // Index 2 of the buttons index.ts passes: "Stop agents and
      // close". shutdown.spec.ts asserts that list, so a reordering
      // there fails loudly rather than silently changing what every
      // other spec's teardown answers.
      dialog.showMessageBox = (async () => ({ response: 2, checkboxChecked: false })) as typeof dialog.showMessageBox;
    })
    .catch(() => {});
  await app.close().catch(() => {});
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
    )) as { ok: boolean; data?: { problem: string | null }; error?: string };
    if (!used.ok || used.data?.problem !== null) {
      throw new Error(`attachRepository(${repoPath}) failed: ${used.data?.problem ?? used.error ?? "unknown"}`);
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
 * where things land.
 *
 * The real window is asked for that size first. But macOS keeps a window
 * inside its screen, and a hosted Mac's screen is 1024×768, so there the
 * window comes back smaller: 1024×645 on the run that found it (EO-646),
 * and a spec measuring a layout at 1100 was measuring one at 1024. So the
 * page's viewport is pinned to the size as well, which is the size CSS
 * lays out at whatever the screen allows the window. Where the window
 * did reach the size, as on Linux and Windows, the two agree and pinning
 * changes nothing.
 */
export async function sizeWindow(app: ElectronApplication, page: Page, width: number, height: number): Promise<void> {
  if (tauriApp(app) !== null) {
    // The real window, resized until its viewport is the size: nothing pins a webview's viewport.
    await page.setViewportSize({ width, height });
    return;
  }
  await app.evaluate(({ BrowserWindow }, size) => BrowserWindow.getAllWindows()[0]?.setContentSize(size.width, size.height), { width, height });
  await page.setViewportSize({ width, height });
}

/**
 * The Tauri build, under `EO_E2E_TARGET=tauri` (rust/W8.md E1; `target.ts`).
 *
 * Handed back as the types every spec already names, so a spec routed
 * through the target reads the same under both. On Windows they are
 * Playwright's own `Page` over CDP; on Linux the window is the adapter
 * (`tauri/page.ts`), which answers the part of `Page` the routed specs use,
 * and the app answers `process`, `firstWindow`, `windows` and `close` —
 * `evaluate`, Electron's main process, has no Tauri equivalent and says so.
 * macOS has no driver at all: only `tauriLaunch.spec.ts` runs there.
 */
async function launchTauri(env: NodeJS.ProcessEnv): Promise<{ app: ElectronApplication; window: Page }> {
  if (process.platform === "linux") {
    const { app, window } = await launchTauriLinux(env);
    return { app: app as unknown as ElectronApplication, window: window as unknown as Page };
  }
  if (process.platform === "win32") {
    const { app, window } = await launchTauriWindows(env);
    return { app: app as unknown as ElectronApplication, window };
  }
  throw new Error(`no driver reaches the Tauri build's webview on ${process.platform}: only tauriLaunch.spec.ts runs there`);
}

/** The app as a Tauri launch, or null for Electron's. */
function tauriApp(app: ElectronApplication): TauriLinuxApp | TauriWindowsApp | null {
  const candidate: unknown = app;
  return candidate instanceof TauriLinuxApp || candidate instanceof TauriWindowsApp ? candidate : null;
}
