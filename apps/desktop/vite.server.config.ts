import { defineConfig } from "vite";

/**
 * The organisation server's bundle (EO-319, `ARCHITECTURE.md`,
 * "The server").
 *
 * Its own config since it was written, when the desktop app was built by
 * electron-vite (until rust/W8.md L2), whose three targets — main,
 * preload, renderer — this is none of: it is a plain Node program that happens to
 * be built from the same source tree. Nothing about the desktop build
 * changes, which is this story's third acceptance criterion.
 *
 * `ssr` is what makes it a Node bundle: ES output, Node's own module
 * resolution, and every dependency left external — which is what
 * `better-sqlite3` and `node-pty` require (they are native, and a
 * bundler cannot inline a `.node`), as the shell's backend does
 * (vite.shell.config.ts). So the artefact is one file plus the
 * `node_modules` it was built beside, exactly like `out/shell/index.js`.
 *
 * Deliberately *not* chained onto `pnpm build`. A failure here must not
 * be able to stop a desktop release, and the desktop is what `build`
 * means today. Run it with `pnpm --filter @eo/desktop build:server`
 * after `pnpm build`, and the server with `pnpm --filter @eo/desktop
 * start:server` — see `src/main/server/config.ts` for the environment it
 * wants, and `src/main/server/launch.test.ts` for why that script is not
 * called `server`.
 */
export default defineConfig({
  build: {
    // Beside `out/main`, which is where `serverResources` looks for the
    // source tree when nothing tells it otherwise.
    outDir: "out/server",
    emptyOutDir: true,
    target: "node22",
    ssr: "src/main/server/index.ts",
    rollupOptions: {
      output: { entryFileNames: "index.js", format: "es" },
    },
  },
});
