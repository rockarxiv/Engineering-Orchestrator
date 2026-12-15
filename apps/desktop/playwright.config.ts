import { defineConfig } from "@playwright/test";

// Every spec drives the Tauri shell (e2e/support/app.ts; rust/W8.md E1, L2). On macOS, where
// nothing drives its webview, the launch smoke test runs alone, beside the launcher's pure tests.
export default defineConfig({
  testDir: "./e2e",
  // Windows starts WebView2 cold for every launch, with its debugging port, before a spec can
  // begin: a minute on a hosted runner, which 30 seconds left no room for.
  timeout: process.platform === "win32" ? 180_000 : 30_000,
  fullyParallel: false,
  workers: 1,
  reporter: "list",
  ...(process.platform === "darwin" ? { testMatch: ["tauriLaunch.spec.ts", "tauriTarget.spec.ts"] } : {}),
});
