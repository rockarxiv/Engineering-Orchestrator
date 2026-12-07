import { defineConfig } from "@playwright/test";

// Every spec drives the Tauri shell (e2e/support/app.ts; rust/W8.md E1, L2). On macOS, where
// nothing drives its webview, the launch smoke test runs alone, beside the launcher's pure tests.
export default defineConfig({
  testDir: "./e2e",
  timeout: 30_000,
  fullyParallel: false,
  workers: 1,
  reporter: "list",
  ...(process.platform === "darwin" ? { testMatch: ["tauriLaunch.spec.ts", "tauriTarget.spec.ts"] } : {}),
});
