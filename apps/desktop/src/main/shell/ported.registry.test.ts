import { toRegistryView } from "@eo/core";
import { afterAll, beforeAll, describe, it, vi } from "vitest";
import { packConnectors } from "../connectors/declared.js";
import { registry } from "../registry.js";
import { verificationOfKind } from "../workspaceKinds.js";
import { holdTo, startPortedBackend, type PortedBackend } from "../testing/portedRecorder.js";

/**
 * The registry the backend installs at start from its packs, as `toRegistryView` writes it, for
 * rust/eo-core/src/ported/registry.rs (rust/eo-core/src/ported/PORTING.md), which builds the same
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

/**
 * The workspace kinds the packs installed beside the registry (`useWorkspaceKinds` in
 * `createEngine`), as a column head asks them (`verificationOfKind`), for registry.rs's
 * `verification_of_kind`: every kind slug a workspace row can name and one nothing installs,
 * each asked about every action a verifier is keyed under, an action none is, the wildcard key,
 * a step with no action, and a step declaring outputs (which only a kind keyed by `*` reads).
 */
describe("the workspace kinds the shell folds in Rust", () => {
  it("are the ones the TypeScript backend installed", () => {
    const slugs = ["git-worktree", "folder", "scratch", "none", "no-such-kind"];
    const actions = [null, "implement", "review", "plan_comment_response", "decompose", "open_pull_request", "*", ""];
    const asked: { slug: string; entryAction: string | null; inputs: Record<string, unknown>; verification: unknown }[] = [];
    for (const slug of slugs) {
      for (const entryAction of actions) {
        for (const inputs of [{}, { outputs: "report.md, notes.txt" }]) {
          asked.push({ slug, entryAction, inputs, verification: verificationOfKind(slug, { id: "step", entryAction, inputs }) });
        }
      }
    }
    holdTo("ported-registry-kinds.json", { asked });
  });
});

/**
 * The connectors the packs declared (`foldPacks`' `connectors`, installed by `usePackConnectors` in
 * `createEngine`), as `packConnectors()` hands them to the connector channels, for registry.rs's
 * `CONNECTORS`: each server name and its setup, in the map's order.
 */
describe("the connectors the shell folds in Rust", () => {
  it("are the ones the TypeScript backend installed", () => {
    holdTo("ported-registry-connectors.json", { connectors: [...packConnectors()] });
  });
});
