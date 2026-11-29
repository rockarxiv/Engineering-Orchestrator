import { defineConfig } from "vitest/config";
import { coverage } from "../../vitest.coverage.js";

export default defineConfig({
  test: {
    coverage,
    include: ["src/**/*.test.ts"],
    // Replaying every recorded case of every unit takes a few seconds.
    testTimeout: 60_000,
  },
});
