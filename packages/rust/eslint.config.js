import { withForbiddenImports, withTypeAwareRules } from "@eo/eslint-config";

// packages/rust is imported by packages/core and packages/engine, so it is held to their rule:
// no Node, no Electron, no DB. The module loads from embedded bytes for exactly that reason.
// `src/generated` is written by scripts/rust-wasm.mjs (wasm-bindgen's glue and rust-anything's
// bindings) and is not linted.
export default [
  { ignores: ["src/generated/**"] },
  ...withForbiddenImports(["node:*", "electron", "better-sqlite3"]),
  withTypeAwareRules({ project: ["./tsconfig.json"], tsconfigRootDir: import.meta.dirname, files: ["src/**/*.ts"], ignores: ["src/generated/**"] }),
  {
    // The replay test reads every unit's recording from disk: the same exception packages/engine
    // makes for its domain-neutrality scan. `tsconfig.build.json` excludes `*.test.ts`, so nothing
    // Node-shaped reaches `dist/`.
    files: ["src/units.test.ts"],
    rules: { "no-restricted-imports": "off" },
  },
];
