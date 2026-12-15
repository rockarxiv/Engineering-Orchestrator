/**
 * `@eo/rust` for the preload and the renderer: no ports, and no module bytes.
 *
 * The renderer's Content-Security-Policy is `script-src 'self'` with no `'wasm-unsafe-eval'`
 * (held by `apps/desktop/src/renderer/src/contentSecurityPolicy.test.ts`), so Chromium refuses to
 * compile WebAssembly there. Shipping the module to a page that cannot run it would cost every
 * window 3.7 MB of bundle and an error at startup, so those bundles resolve `@eo/rust/browser`
 * instead (`apps/desktop/vite.renderer.config.ts`): the core modules they import run their
 * TypeScript, which is the same behaviour. The ports run where the engine and EO's logic run,
 * in the main process.
 */

import type { RustUnit } from "./index.js";

export type { RustUnit } from "./index.js";

export function rustUnitDisabled(_crate: string): boolean {
  return true;
}

export function rustUnit(_crate: string): RustUnit | null {
  return null;
}

export function rustUnits(): readonly { crate: string; source: string; exports: readonly string[] }[] {
  return [];
}
