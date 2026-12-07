/**
 * Which build the suite drives (rust/W8.md E1).
 *
 * `electron`, the default, is the app every spec was written against:
 * Playwright launches `out/main/index.js` and hands back its own `Page`.
 * `tauri` is the Tauri shell (`apps/shell`) beside the same renderer, set
 * with `EO_E2E_TARGET=tauri`, and driven three ways, one per system
 * (W8.md, "For a person to decide", item 1):
 *
 * - **Linux:** `tauri-driver` in front of WebKitWebDriver, and a thin
 *   adapter (`support/tauri/page.ts`) answering the part of Playwright's
 *   `Page` and `Locator` the routed specs use. Playwright cannot attach to
 *   WebKitGTK.
 * - **Windows:** WebView2 opened for Chromium's debugging protocol, and
 *   Playwright's own `Page` over `connectOverCDP`.
 * - **macOS:** no driver reaches WKWebView, so only `tauriLaunch.spec.ts`
 *   runs: the app starts, its window opens, it quits with nothing left.
 *
 * The specs that cannot go through the adapter are named, each with its
 * reason, in `support/electronOnly.ts`, which `playwright.config.ts` leaves
 * out under `tauri`.
 */
export type E2ETarget = "electron" | "tauri";

/** The target an environment names. Anything but `tauri` is the Electron build. */
export function e2eTarget(env: NodeJS.ProcessEnv = process.env): E2ETarget {
  return env["EO_E2E_TARGET"] === "tauri" ? "tauri" : "electron";
}

/** This run's target. */
export const target: E2ETarget = e2eTarget();
