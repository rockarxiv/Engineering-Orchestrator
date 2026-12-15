import { defineConfig } from "vitest/config";

/**
 * The native engine's recorder (W7b, rust/CORE.md): the engine's own suites
 * and the edge-case corpus, each call to a function `rust/eo-engine` ports
 * recorded on the way through (`src/record/`). `pnpm --filter @eo/engine
 * record:native` writes `rust/eo-engine/recordings/`; the replays hold the
 * TypeScript (`src/record/replay.test.ts`) and the Rust
 * (`rust/eo-engine/tests/replay.rs`) to it.
 *
 * With the WebAssembly ports off, so what is recorded is the TypeScript.
 */
export default defineConfig({
  test: {
    include: ["src/**/*.test.ts"],
    exclude: ["src/record/replay.test.ts", "src/domainNeutrality.test.ts"],
    setupFiles: ["src/record/setup.record.ts"],
    globalSetup: ["src/record/global.record.ts"],
    env: { EO_RUST: "off" },
  },
});
