import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig, externalizeDepsPlugin } from "electron-vite";

// The renderer's Content-Security-Policy does not allow WebAssembly ('wasm-unsafe-eval'), so the
// preload and renderer get `@eo/rust/browser`: @eo/core's ported modules run their TypeScript
// there, and neither bundle carries the module. The Rust runs in the main process, which loads
// @eo/rust itself (packages/rust/src/browser.ts, rust/README.md).
const RUST_STUB = [{ find: /^@eo\/rust$/, replacement: "@eo/rust/browser" }];

export default defineConfig({
  main: {
    plugins: [externalizeDepsPlugin()],
  },
  preload: {
    // Electron's sandboxed preload loader can only require() a small
    // built-in allowlist — it can't resolve external packages at all, so
    // anything the preload actually imports has to be bundled in.
    //
    // zod is here because @eo/core imports it: the moment zod became a
    // direct dependency of this app, externalizeDepsPlugin started
    // leaving it out, and the preload failed at runtime with "module not
    // found: zod" — taking window.eo, and so the whole renderer, with it.
    // Anything @eo/core gains a dependency on has to be added here too:
    // @eo/rust is the Rust ports of core's pure modules (rust/README.md).
    plugins: [externalizeDepsPlugin({ exclude: ["@eo/core", "@eo/rust", "zod"] })],
    resolve: { alias: RUST_STUB },
    build: {
      // Electron's sandboxed preload loader (sandbox: true, required by
      // this app) cannot execute ES modules — force CJS output even though
      // this package is "type": "module".
      rollupOptions: {
        output: {
          format: "cjs",
          entryFileNames: "[name].js",
        },
      },
    },
  },
  renderer: {
    plugins: [react(), tailwindcss()],
    resolve: { alias: RUST_STUB },
  },
});
