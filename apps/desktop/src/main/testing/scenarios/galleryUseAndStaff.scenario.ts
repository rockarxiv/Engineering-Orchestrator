import type { Scenario } from "./format.js";
import { PROJECT, START } from "./seed.js";

const SLUG = "content-draft-and-approve";

/**
 * The gallery's "Use this" and the needs check's buttons (rust/W8.md C6): a bundled template
 * added to the project the window shows, its drafts folder the backend's home, which makes its
 * pipeline, its Writer (pointed at nothing, as a pack's role is), its item type and its folder
 * workspace; the needs check read; a second folder attached, and a repository refused; the Writer
 * staffed on the signed-in Claude and named on the template's steps; the assistant pointed at
 * Claude; and the needs check read again with those lines green.
 */
export const scenario: Scenario = {
  name: "gallery-use-and-staff",
  description:
    "Content draft and approve is added to the Scenarios project with its drafts in a folder; the needs check says the Writer has nobody and the assistant is on no signed-in backend; a folder is attached and a path that is no repository refused; the Writer is staffed on Claude and named on its steps, the assistant pointed at Claude, and the needs check read again.",
  liftedFrom: ["gallery/use.test.ts", "gallery/needs.test.ts", "ipc/galleryCommands.test.ts"],
  start: START,
  seed: [{ table: "projects", rows: [{ id: PROJECT, name: "Scenarios", key_prefix: "SC", created_at: START, updated_at: START }] }],
  sql: [],
  settings: {},
  // Claude signed in, which is what a role is staffed on.
  managedRuntimes: ["claude"],
  cli: {},
  steps: [
    { do: "start" },
    { do: "invoke", channel: "gallery:use", payload: { slug: SLUG, answers: { folder: "$SCENARIO_HOME", keyPrefix: "DOC" }, projectId: PROJECT } },
    { do: "invoke", channel: "gallery:needs", payload: { projectId: PROJECT, slug: SLUG } },
    { do: "invoke", channel: "gallery:attachWorkspace", payload: { projectId: PROJECT, path: "$SCENARIO_HOME", kind: "folder" } },
    { do: "invoke", channel: "gallery:attachWorkspace", payload: { projectId: PROJECT, path: "$SCENARIO_HOME/nowhere", kind: "git" } },
    { do: "invoke", channel: "gallery:staffRole", payload: { slug: SLUG, role: "writer", projectId: PROJECT } },
    { do: "invoke", channel: "gallery:staffAssistant", payload: { backend: "codex" } },
    { do: "invoke", channel: "gallery:staffAssistant", payload: { backend: "claude" } },
    { do: "invoke", channel: "gallery:needs", payload: { projectId: PROJECT, slug: SLUG } },
    { do: "advance", ms: 1000 },
  ],
};
