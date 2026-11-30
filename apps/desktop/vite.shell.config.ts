import { defineConfig } from "vite";

/**
 * EO's backend for the Tauri shell (apps/shell/LINK.md, rust/MIGRATION.md phase 4).
 *
 * Built like the organisation server (vite.server.config.ts), for the same reasons: a plain Node
 * program from the same source tree, every dependency left external so the native modules load
 * from `node_modules`. Not chained onto `pnpm build`, so nothing about the Electron build changes:
 * run `pnpm --filter @eo/desktop build:shell` after `pnpm build`.
 */
export default defineConfig({
  build: {
    outDir: "out/shell",
    emptyOutDir: true,
    target: "node22",
    ssr: "src/main/shell/index.ts",
    rollupOptions: {
      output: { entryFileNames: "index.js", format: "es" },
    },
  },
});
