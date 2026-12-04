import type { Scenario } from "./format.js";
import { CONNECTION, jiraSite, mirrors, NO_PULL, queued, route, TOKEN } from "./jira.js";
import { deliveryProject, ITEM, SECOND_ITEM, START, story } from "./seed.js";

const project = deliveryProject("claude");
const site = jiraSite({});
/** A second project, bound to a site nobody answers at. */
const OTHER_PROJECT = "01900000-0000-7000-8000-0000000000a2";
const UNREACHABLE = jiraSite({}, { id: "01900000-0000-7000-8000-0000000000e4", bindingId: "01900000-0000-7000-8000-0000000000e5", repository: "01900000-0000-7000-8000-0000000000e6", project: OTHER_PROJECT, baseUrl: "http://127.0.0.1:9/" });

/**
 * A push Jira keeps refusing is retried with its backoff — 30 s, then doubling — holding the
 * item's later pushes behind it, and after six attempts it is given up with a note on the item
 * (invariant 8); a site that cannot be reached at all is retried with what Node's fetch says of
 * it, and a file's deletion is never given up (J-04, rust/CORE.md W2).
 */
export const scenario: Scenario = {
  name: "jira-outbox-retry",
  description:
    "A comment Jira answers with a 500 is retried after 30 s, 1, 2, 4 and 8 minutes with the branch note behind it held back, then given up with a note; a push to an unreachable site records why; an attachment deletion keeps its backoff past six attempts.",
  liftedFrom: ["outbox/drainLoop.test.ts", "packs/developer/jira/sender.test.ts"],
  start: START,
  seed: [
    ...project.seed,
    { table: "projects", rows: [{ id: OTHER_PROJECT, name: "Elsewhere", key_prefix: "EL", created_at: START, updated_at: START }] },
    ...site.seed,
    ...UNREACHABLE.seed,
  ],
  sql: [
    ...project.sql,
    ...site.sql,
    ...UNREACHABLE.sql,
    story(ITEM, "SC-1", "Rate limiting", "ready_to_merge"),
    story(SECOND_ITEM, "SC-2", "Quotas", "ready_to_merge"),
    mirrors(ITEM, "KAN-1"),
    mirrors(SECOND_ITEM, "KAN-2"),
    queued("01900000-0000-7000-8000-000000000201", ITEM, "comment", { commentId: "01900000-0000-7000-8000-0000000000f9", authorType: "human", body: "Please @user look again." }),
    queued("01900000-0000-7000-8000-000000000202", ITEM, "branch", { branch: "eo/SC-1" }),
    queued("01900000-0000-7000-8000-000000000203", SECOND_ITEM, "branch", { branch: "eo/SC-2" }, "01900000-0000-7000-8000-0000000000e6"),
    queued("01900000-0000-7000-8000-000000000204", SECOND_ITEM, "attachment_delete", { attachmentId: "01900000-0000-7000-8000-0000000000f8", jiraAttachmentId: "77" }),
  ],
  settings: NO_PULL,
  cli: {},
  jira: {
    tokens: { [CONNECTION]: TOKEN, "01900000-0000-7000-8000-0000000000e4": TOKEN },
    routes: [
      route("POST", "/rest/api/3/issue/KAN-1/comment", { status: 500, json: { errorMessages: ["Jira is down"], errors: { body: "@user is not allowed" } } }),
      route("DELETE", "/rest/api/3/attachment/77", { status: 503, text: "<html>maintenance</html>", contentType: "text/html" }),
    ],
  },
  steps: [
    { do: "start" },
    { do: "advance", ms: 20_000 },
    { do: "advance", ms: 40_000 },
    { do: "advance", ms: 1_000_000 },
    { do: "advance", ms: 2_000_000 },
  ],
};
