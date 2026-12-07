import { fileURLToPath } from "node:url";
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

const here = (path: string) => fileURLToPath(new URL(path, import.meta.url));

/**
 * The renderer: what the Tauri shell embeds (apps/shell/tauri.conf.json's `frontendDist`) and
 * the organisation server serves (`server/config.ts`, `rendererDir`). It was electron-vite's
 * `renderer` target until the Electron build went (rust/W8.md L2), and it is laid out as that
 * target laid it out: `src/renderer/index.html` in, `out/renderer` out, and asset URLs relative
 * (`./assets/…`), which `server/http.ts` and the shell both rely on.
 *
 * The renderer's Content-Security-Policy does not allow WebAssembly ('wasm-unsafe-eval'), so the
 * bundle gets `@eo/rust/browser`: @eo/core's ported modules run their TypeScript here, and the
 * bundle carries no module (packages/rust/src/browser.ts, rust/README.md).
 */
export default defineConfig({
  root: here("src/renderer"),
  base: "./",
  plugins: [react(), tailwindcss()],
  resolve: { alias: [{ find: /^@eo\/rust$/, replacement: "@eo/rust/browser" }] },
  build: {
    outDir: here("out/renderer"),
    emptyOutDir: true,
    // Unminified, as electron-vite left it: what a person reads in the webview's inspector and in
    // a stack trace is the code as written.
    minify: false,
  },
});
