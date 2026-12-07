import { defineConfig } from "@playwright/test";
import { ELECTRON_ONLY } from "./e2e/support/electronOnly.js";
import { e2eTarget } from "./e2e/support/target.js";

// EO_E2E_TARGET=tauri drives the Tauri build instead (e2e/support/target.ts, rust/W8.md E1):
// without the specs named Electron-only, and on macOS, where nothing drives its webview, with
// the launch smoke test alone.
const tauri = e2eTarget() === "tauri";

export default defineConfig({
  testDir: "./e2e",
  timeout: 30_000,
  fullyParallel: false,
  workers: 1,
  reporter: "list",
  ...(tauri && process.platform === "darwin" ? { testMatch: ["tauriLaunch.spec.ts", "tauriTarget.spec.ts"] } : {}),
  ...(tauri ? { testIgnore: Object.keys(ELECTRON_ONLY) } : {}),
});
