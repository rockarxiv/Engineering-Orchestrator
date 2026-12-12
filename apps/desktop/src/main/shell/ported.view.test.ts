import { afterAll, beforeAll, describe, it, vi } from "vitest";
import { holdTo, startPortedBackend, type PortedBackend } from "../testing/portedRecorder.js";

/**
 * `view:publish`, `canvas:*` and `updates:*`, as the TypeScript backend answers them, for the
 * core's `view` subsystem (rust/eo-core/src/core/view.rs, rust/CORE.md W2). Unlike a read's
 * recording, what these answer depends on what was asked before (the carried tabs, whether the
 * canvas is out), so this is one sequence on one backend, replayed in order: every invoke with
 * its answer, the pushes it made and the Platform calls it asked of the shell, and the `state`
 * events the shell reported between them.
 */
vi.mock("electron", () => {
  throw new Error("The shell's backend loaded Electron.");
});

type Step =
  | { invoke: string; payload?: unknown; result: unknown; pushes: unknown[]; calls: unknown[] }
  | { event: Record<string, unknown>; pushes: unknown[]; calls: unknown[] };

const LONG = `/${"a".repeat(2000)}`;
const TABS = (count: number): string[] => Array.from({ length: count }, (_, index) => `/t${index}`);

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

describe("the view, the canvas and the updater, as the shell answers them in Rust", () => {
  it("answer as the TypeScript backend answers", async () => {
    const steps: Step[] = [];
    backend.takePushes();
    backend.takeCalls();
    // Pushes are written before a result, and an event's push before the next invoke's result.
    const invoke = async (channel: string, payload?: unknown): Promise<void> => {
      const result = await backend.invoke(channel, payload);
      steps.push({ invoke: channel, ...(payload === undefined ? {} : { payload }), result, pushes: backend.takePushes(), calls: backend.takeCalls() });
    };
    const event = async (state: Record<string, unknown>): Promise<void> => {
      backend.event({ name: "state", fullScreen: false, online: true, ...state });
      // Answered after the event, on the same link: everything it caused is in by then.
      await backend.invoke("app:getVersion");
      steps.push({ event: state, pushes: backend.takePushes(), calls: backend.takeCalls() });
    };

    // Nothing popped out yet.
    await invoke("canvas:state");
    await invoke("canvas:state", null);
    await invoke("canvas:state", {});
    await invoke("canvas:open", { path: "/jobs" });
    await invoke("canvas:ask");
    await invoke("canvas:close", { restore: null });

    // What the contract refuses.
    for (const payload of [
      undefined,
      null,
      [],
      "x",
      {},
      { tabs: "x", active: 1 },
      { tabs: [""], active: "inbox" },
      { tabs: [1, "/b", "c", null], active: "/a" },
      { tabs: TABS(33), active: "/a" },
      { tabs: TABS(33), active: "" },
      { tabs: ["/a"], active: LONG },
      { tabs: [LONG, "/"], active: "/" },
      { tabs: ["/a"] },
      { active: "/a" },
    ]) {
      await invoke("canvas:window", payload);
    }
    for (const payload of [undefined, null, {}, { path: "" }, { path: "x" }, { path: 7 }, { path: LONG }]) await invoke("canvas:open", payload);
    for (const payload of [undefined, null, {}, { restore: { tabs: [], active: "x" } }, { restore: "x" }, { restore: { tabs: ["/a"] } }]) await invoke("canvas:close", payload);
    await invoke("canvas:ask", null);
    await invoke("canvas:ask", {});

    // Popped out, with every tab it carries, and the extra key dropped.
    await invoke("canvas:window", { tabs: ["/inbox", "/jobs"], active: "/jobs", extra: true });
    await invoke("canvas:state");
    await invoke("canvas:open", { path: "/inbox" });
    await invoke("canvas:open", { path: "/archive" });
    await invoke("canvas:state");
    await invoke("canvas:ask");
    // A second pop-out replaces what was carried.
    await invoke("canvas:window", { tabs: TABS(32), active: "/t3" });
    await invoke("canvas:state");
    await invoke("canvas:open", { path: "/t0" });
    await invoke("canvas:state");

    // The shell says the canvas is out, and a "Pop in" closes it.
    await event({ canvas: true, mainWindow: true });
    await invoke("canvas:close", { restore: { tabs: ["/a", "/b"], active: "/b" } });
    await invoke("canvas:state");
    await event({ canvas: false, mainWindow: true });
    await invoke("canvas:state");
    await invoke("canvas:close", { restore: null });
    await invoke("canvas:open", { path: "/a" });

    // Out again, and closed without restoring.
    await invoke("canvas:window", { tabs: [], active: "/x" });
    await event({ canvas: true, mainWindow: true });
    await invoke("canvas:close", { restore: null });
    await event({ canvas: false, mainWindow: true });
    await invoke("canvas:state");

    // Out, and the window closed by its own button: no restore.
    await invoke("canvas:window", { tabs: ["/q"], active: "/q" });
    await event({ canvas: true, mainWindow: true });
    await event({ canvas: false, mainWindow: false });
    await invoke("canvas:state");
    await event({ canvas: false, mainWindow: true });

    // The view.
    for (const payload of [
      undefined,
      null,
      {},
      { page: null },
      { page: {} },
      { page: { route: "" } },
      { page: { route: "/x", params: { "": "a", k: "" } } },
      { page: { route: "/x", params: { [`k${"x".repeat(64)}`]: "v", ok: "v".repeat(201) } } },
      { page: { route: "/x", params: "p" } },
      { page: { route: `/${"r".repeat(200)}` } },
      { page: { route: "/x" }, filter: { text: "t".repeat(301), facets: { "": "", ok: "f".repeat(201) } } },
      { page: { route: "/x" }, filter: { text: 1, facets: [] } },
      { page: { route: "/x" }, filter: "f" },
      { page: { route: "/x" }, selection: ["", "s".repeat(201), 3] },
      { page: { route: "/x" }, selection: Array.from({ length: 101 }, () => "s") },
      { page: { route: "/x" }, selection: "s" },
      { page: { route: "/x" }, sort: "title" },
      { page: { route: "/x" }, sort: `${"c".repeat(118)}:asc` },
      { page: { route: "/x" }, sort: 4 },
      { page: { route: "/x" }, unsavedEdits: [{ field: "", value: "v".repeat(501) }, { field: "f" }, "e"] },
      { page: { route: "/x" }, unsavedEdits: Array.from({ length: 51 }, () => ({ field: "f", value: "v" })) },
      { page: { route: "/x" }, unsavedEdits: {} },
      { sort: "bad", selection: [""], page: { route: "" }, filter: { text: 2 }, unsavedEdits: [{}] },
    ]) {
      await invoke("view:publish", payload);
    }
    await invoke("view:publish", { page: { route: "/items/:itemId", params: { itemId: "i-1" } }, ignored: 1 });
    await invoke("view:publish", {
      page: { route: "/pipelines/:pipelineId", params: { pipelineId: "p-1" } },
      filter: { text: "bug" },
      selection: ["a", "b"],
      sort: "title:desc",
      unsavedEdits: [{ field: "title", value: "draft" }],
    });
    await invoke("view:publish", { page: { route: "/inbox" }, filter: null, sort: null });

    // The updater, on a build that is not packaged.
    for (const channel of ["updates:status", "updates:check", "updates:download", "updates:install", "updates:openReleasePage"]) {
      await invoke(channel);
      await invoke(channel, null);
      await invoke(channel, {});
    }

    holdTo("ported-view.json", { steps });
  });
});
