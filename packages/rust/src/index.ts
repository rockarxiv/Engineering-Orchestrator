/**
 * EO's Rust ports, as one WebAssembly module (`rust/eo-wasm`, built by `scripts/rust-wasm.mjs`).
 *
 * A TypeScript module that has a gated port ends in a marked block that asks for its unit here
 * and, when it gets one, rebinds its functions to the Rust. The TypeScript stays where it was:
 * it is the reference every port was recorded against, and what runs when the Rust is off.
 *
 * The module is instantiated synchronously from embedded bytes the first time a unit is asked
 * for: no file is read and no `node:*` module is touched, so this package is as pure as
 * `packages/engine` and `packages/core`, which import it (invariant 2).
 *
 * `EO_RUST=off` turns every port off; `EO_RUST_OFF=routing-rs,dag-rs` turns off the ones named,
 * read from the environment of the process that loads the module.
 *
 * This entry runs in the Electron main process, the server and the tests. The preload and the
 * renderer resolve `@eo/rust/browser` instead (`./browser.ts`): their Content-Security-Policy
 * does not allow WebAssembly, so the core modules they import run their TypeScript there.
 */

import { initSync } from "./generated/glue.js";
import * as glue from "./generated/glue.js";
import { UNITS } from "./generated/units.js";
import { WASM_BASE64 } from "./generated/wasm.js";
import { decodeBase64 } from "./base64.js";

/** One unit's ported functions, by their TypeScript names. */
export type RustUnit = Readonly<Record<string, unknown>>;

interface ProcessLike {
  env?: Record<string, string | undefined>;
}

function environment(): Record<string, string | undefined> {
  return (globalThis as { process?: ProcessLike }).process?.env ?? {};
}

/** Why the module is not running, once something asked for it and it could not start. */
let loadError: unknown = null;
let loaded = false;
const bound = new Map<string, RustUnit>();

function load(): boolean {
  if (loaded) return loadError === null;
  loaded = true;
  try {
    initSync({ module: decodeBase64(WASM_BASE64) });
  } catch (error) {
    loadError = error;
    // The TypeScript runs instead and behaves the same, but nobody should be left believing
    // the Rust is running: say it once, where a developer will see it.
    (globalThis as { console?: { error: (...args: unknown[]) => void } }).console?.error("@eo/rust: the WebAssembly module did not load; every port falls back to TypeScript.", error);
  }
  return loadError === null;
}

/** Whether a unit is switched off by the environment. */
export function rustUnitDisabled(crate: string): boolean {
  const env = environment();
  if (env.EO_RUST === "off") return true;
  return (env.EO_RUST_OFF ?? "").split(",").map((name) => name.trim()).includes(crate);
}

/**
 * The ported functions of one unit (`"routing-rs"`), or null when it should not run: switched
 * off, unknown, or the module would not load.
 */
export function rustUnit(crate: string): RustUnit | null {
  const spec = UNITS[crate];
  if (!spec || rustUnitDisabled(crate) || !load()) return null;
  const cached = bound.get(crate);
  if (cached) return cached;
  const exports = glue as unknown as Record<string, unknown>;
  const native: Record<string, unknown> = {};
  for (const [name, value] of Object.entries(exports)) {
    if (name.startsWith(spec.prefix)) native[name.slice(spec.prefix.length)] = value;
  }
  const unit = Object.freeze(spec.bind(native));
  bound.set(crate, unit);
  return unit;
}

/** Every unit the module carries, with the TypeScript file it ports. */
export function rustUnits(): readonly { crate: string; source: string; exports: readonly string[] }[] {
  return Object.entries(UNITS).map(([crate, spec]) => ({ crate, source: spec.source, exports: spec.exports }));
}
