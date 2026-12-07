/**
 * The specs that do not run against the Tauri build, each with why
 * (rust/W8.md E1). `playwright.config.ts` leaves them out under
 * `EO_E2E_TARGET=tauri`; every other spec in `e2e/` runs there, through
 * Linux's adapter or Windows' CDP page, and `tauriTarget.spec.ts` holds the
 * two to the directory, so a new spec is one or the other by choice.
 *
 * On macOS the Tauri target runs `tauriLaunch.spec.ts` alone, whatever this
 * says: nothing drives WKWebView.
 */
export const ELECTRON_ONLY: Readonly<Record<string, string>> = {
  "assistantChat.live.spec.ts":
    "spends real usage against a real model, opted into with EO_LIVE_CHAT; the Tauri target runs fakes only, and the chat's wiring is the same renderer and backend the routed specs drive",
  "stepRuns.live.spec.ts":
    "spends real usage against the real CLIs, opted into with EO_LIVE_STEPS, and drives Electron's main process (`app.evaluate` on `dialog` and `BrowserWindow`) to close mid-run",
  "packagedNotification.spec.ts": "is about the packaged Electron app's ad-hoc macOS signature, without which Electron 42 shows no notification; it launches that build itself, not through launchApp",
  "pickFromJira.spec.ts":
    "asserts Electron's `safeStorage` (through `app.evaluate`) is backed by the OS keychain; the Tauri shell's keychain is its own (apps/shell/src/keychain), which apps/shell/e2e/smoke.mjs checks through the backend's hello",
  "shutdown.spec.ts":
    "answers EO's close question by stubbing Electron's `dialog.showMessageBox` in the main process; under Tauri the question is a native GTK dialog no WebDriver reaches — the `quit-*` scenarios hold the flow in `rust`, and apps/shell/e2e/smoke.mjs answers the native dialog with xdotool",
  "titleBar.spec.ts":
    "reads Chromium's `-webkit-app-region` and sizes the window through Electron's `BrowserWindow`; the Tauri shell draws its own window controls and answers drag regions through `__EO_SHELL_DRAG_REGION__`, which apps/shell/e2e/smoke.mjs checks",
};
