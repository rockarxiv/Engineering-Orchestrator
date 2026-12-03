import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";
import { coverage } from "../../vitest.coverage.js";

export default defineConfig({
  test: {
    // Above `projects` rather than inside one: coverage is a root-only
    // option, and keeping it here is what makes the desktop report a
    // single merged figure over `main` and `renderer` rather than two
    // that neither add up nor compare.
    coverage,
    projects: [
      {
        plugins: [react()],
        test: {
          name: "renderer",
          environment: "jsdom",
          // Vitest's 5s default assumes a developer's machine. The release
          // runs this suite on a hosted Windows runner, where a test that
          // takes 400ms here can take ten times that — and a timeout there
          // says nothing about the code, only about the hardware.
          testTimeout: 20_000,
          // .ts as well as .tsx: a pure-logic test beside a component
          // (grouping.test.ts) matched neither project and ran nowhere,
          // silently.
          include: ["src/renderer/src/**/*.test.{ts,tsx}"],
          setupFiles: ["./src/renderer/src/setupTests.ts"],
        },
      },
      {
        test: {
          name: "main",
          environment: "node",
          // Same reason as the renderer project above, and more of it on
          // Windows: ending a real agent process there reads the process
          // table through a PowerShell start (`processTree.ts`), which
          // takes seconds on a hosted runner while the other slices'
          // workers are busy, and a test can end several turns.
          testTimeout: process.platform === "win32" ? 60_000 : 20_000,
          hookTimeout: process.platform === "win32" ? 30_000 : 10_000,
          include: ["src/main/**/*.test.ts"],
          // The recordings the Tauri shell's Rust ports are held to (src/main/shell/ported.*,
          // rust/eo-core/src/ported/PORTING.md) are Linux's, and are replayed on Linux
          // (CI's shell-linux). The TypeScript's own answers differ at the edges between
          // platforms — SQLite's bm25 scores in the last digit, file modes, paths — so a
          // recording made on one is not the answer on another, and running them elsewhere
          // would test the platform, not the port.
          //
          // On CI they run in their own job (shell-linux, EO_PORTED_RECORDERS=1) beside the Rust
          // replays they feed, rather than in the main suite: each starts a real backend and
          // records hundreds of calls, which timed out sharing a runner with the whole suite.
          //
          // The core's scenario harness (src/main/testing/scenarios.test.ts, rust/CORE.md §3)
          // does the same, for the same reason (EO_SCENARIOS=1): its quiescence checks read the
          // whole machine, and a suite of other tests beside it is noise it would wait out.
          exclude: [
            ...(process.platform !== "linux" || (process.env.CI !== undefined && process.env.EO_PORTED_RECORDERS !== "1")
              ? ["src/main/shell/ported*.test.ts"]
              : []),
            ...(process.env.CI !== undefined && process.env.EO_SCENARIOS !== "1" ? ["src/main/testing/scenarios.test.ts"] : []),
            // Recorders a job runs apart (EO_PORTED_SKIP=agentsWrites,secrets): the command
            // line's --exclude does not reach a project's own exclude list.
            ...(process.env.EO_PORTED_SKIP ?? "")
              .split(",")
              .map((name) => name.trim())
              .filter((name) => name !== "")
              .map((name) => `src/main/shell/ported.${name}.test.ts`),
          ],
        },
      },
    ],
  },
});
