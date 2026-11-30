import { toRegistryView } from "@eo/core";
import { afterAll, beforeAll, describe, it, vi } from "vitest";
import { registry } from "../registry.js";
import { holdTo, startPortedBackend, type PortedBackend } from "../testing/portedRecorder.js";

/**
 * The registry the backend installs at start from its packs, as `toRegistryView` writes it, for
 * apps/shell/src/ported/registry.rs (apps/shell/src/ported/PORTING.md), which builds the same
 * registry from the same contributions. Recorded from a running backend, so what is held is the
 * fold `createEngine` made — the core's functions and the developer pack's — and not a copy of
 * either constant.
 */
vi.mock("electron", () => {
  throw new Error("The shell's backend loaded Electron.");
});

let backend: PortedBackend;

beforeAll(async () => {
  vi.spyOn(console, "log").mockImplementation(() => {});
  vi.spyOn(console, "warn").mockImplementation(() => {});
  vi.spyOn(console, "error").mockImplementation(() => {});
  backend = await startPortedBackend();
});

afterAll(async () => {
  await backend.stop();
});

describe("the registry the shell builds in Rust", () => {
  it("is the one the TypeScript backend installed", () => {
    holdTo("ported-registry.json", {
      view: toRegistryView(registry),
      // What `roleShipsAction` asks: the actions each shipped role declares a schema for.
      schemas: Object.fromEntries([...registry.roles].map(([slug, role]) => [slug, [...role.schemasByAction.keys()]])),
    });
  });
});
