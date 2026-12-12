import { defineConfig } from "vite";

/**
 * EO's backend for the Tauri shell (apps/shell/LINK.md, rust/MIGRATION.md phase 4).
 *
 * Built like the organisation server (vite.server.config.ts), for the same reasons: a plain Node
 * program from the same source tree, every dependency left external so the native modules load
 * from `node_modules`. Chained onto `pnpm build` since the Electron build went (rust/W8.md L2);
 * `pnpm --filter @eo/desktop build:shell` builds it alone.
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
