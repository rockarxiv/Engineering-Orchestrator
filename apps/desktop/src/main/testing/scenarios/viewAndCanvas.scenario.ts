import type { Scenario } from "./format.js";
import { intakePipeline } from "./scheduledJobFires.scenario.js";
import { ITEM, PROJECT, START } from "./seed.js";

/**
 * The window says what it is showing and the backend resolves it; the canvas is popped out with
 * tabs, given another, asked for the composer, and popped back in when its window goes; the
 * view goes with the window that published it; and the updater answers as a build with no feed
 * (rust/CORE.md W2, `view`: the snapshot and the canvas held by whichever side owns them, the
 * resolving always the backend's).
 */
export const scenario: Scenario = {
  name: "view-and-canvas",
  description: "A published view is resolved against the board, the canvas pops out and back in with its tabs, the view goes with its window, and the updater answers on a build with no feed.",
  liftedFrom: ["ipc/currentView.test.ts", "ipc/updateCommands.test.ts", "shell/ported.view.test.ts"],
  start: START,
  seed: intakePipeline,
  sql: [
    `INSERT INTO items (id, key, type_id, project_id, title, body, pipeline_id, step_id, created_at, updated_at) ` +
      `VALUES ('${ITEM}', 'SC-1', (SELECT id FROM item_types WHERE slug = 'story' AND project_id IS NULL), '${PROJECT}', 'Show the board', 'Scenario work.', 'intake', 'triage', ${START}, ${START})`,
  ],
  settings: {},
  cli: {},
  steps: [
    { do: "start" },
    { do: "invoke", channel: "view:current" },
    { do: "invoke", channel: "view:publish", payload: { page: { route: "/items/:itemId", params: { itemId: ITEM } }, selection: [ITEM], sort: "title:asc" } },
    { do: "invoke", channel: "view:current" },
    { do: "invoke", channel: "view:publish", payload: { page: { route: "" }, sort: "title" } },
    { do: "invoke", channel: "canvas:state" },
    { do: "invoke", channel: "canvas:open", payload: { path: "/jobs" } },
    { do: "invoke", channel: "canvas:window", payload: { tabs: ["/inbox"], active: "/inbox" } },
    { do: "invoke", channel: "canvas:open", payload: { path: "/jobs" } },
    { do: "invoke", channel: "canvas:ask" },
    { do: "window", canvas: true, mainWindow: true },
    { do: "invoke", channel: "canvas:state" },
    { do: "invoke", channel: "canvas:close", payload: { restore: { tabs: ["/inbox", "/jobs"], active: "/jobs" } } },
    { do: "window", canvas: false, mainWindow: true },
    { do: "invoke", channel: "canvas:state" },
    { do: "invoke", channel: "view:current" },
    { do: "invoke", channel: "view:publish", payload: { page: { route: "/inbox" } } },
    { do: "window", canvas: false, mainWindow: false },
    { do: "invoke", channel: "view:current" },
    { do: "invoke", channel: "updates:status" },
    { do: "invoke", channel: "updates:check" },
    { do: "invoke", channel: "updates:install" },
    { do: "invoke", channel: "updates:openReleasePage" },
  ],
};
