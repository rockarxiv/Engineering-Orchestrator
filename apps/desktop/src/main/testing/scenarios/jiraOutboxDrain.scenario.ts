import type { Scenario } from "./format.js";
import { CONNECTION, jiraSite, mirrors, NO_PULL, queued, route, TOKEN } from "./jira.js";
import { deliveryProject, ITEM, IMPLEMENTER, SECOND_ITEM, START, story } from "./seed.js";

const project = deliveryProject("claude");
const site = jiraSite({ statusMap: { review: "In Review", merge_request: "Done", pull_request_watch: "Resolved" } });
const COMMENT = "01900000-0000-7000-8000-0000000000f1";

/**
 * The outbox drain sends what it holds to Jira (J-04, rust/CORE.md W2): twenty seconds after the
 * window loads, a comment (recorded against the Jira comment it became), a status change through
 * the transition Jira offers, and a branch note land; a move to a step nothing maps is dropped
 * quietly; a move Jira's workflow refuses is dropped and said on the item; and a transition
 * whose screen asks for a field is dropped, said, and remembered on the binding for Settings.
 */
export const scenario: Scenario = {
  name: "jira-outbox-drain",
  description:
    "The outbox drain sends a comment, a status change and a branch note to the fake Jira and deletes each push; an unmapped step is dropped quietly, a refused move and a transition that needs a field are dropped with a note each, and the field is remembered on the binding.",
  liftedFrom: ["outbox/drainLoop.test.ts", "packs/developer/jira/sender.test.ts", "packs/developer/jira/client.test.ts"],
  start: START,
  seed: [
    ...project.seed,
    ...site.seed,
    { table: "comments", rows: [{ id: COMMENT, item_id: ITEM, author_type: "agent", author_id: IMPLEMENTER, body: "Implemented the fix.", kind: "note", attachments: "[]", pinned: 0, created_at: START }] },
  ],
  sql: [
    ...project.sql,
    ...site.sql,
    story(ITEM, "SC-1", "Rate limiting", "ready_to_merge"),
    story(SECOND_ITEM, "SC-2", "Quotas", "ready_to_merge"),
    mirrors(ITEM, "KAN-1"),
    mirrors(SECOND_ITEM, "KAN-2"),
    queued("01900000-0000-7000-8000-000000000101", ITEM, "comment", { commentId: COMMENT, authorType: "agent", body: "Implemented the fix." }),
    queued("01900000-0000-7000-8000-000000000102", ITEM, "status", { toStepId: "review" }),
    queued("01900000-0000-7000-8000-000000000103", ITEM, "branch", { branch: "eo/SC-1" }),
    queued("01900000-0000-7000-8000-000000000104", ITEM, "status", { toStepId: "todo" }),
    queued("01900000-0000-7000-8000-000000000105", SECOND_ITEM, "status", { toStepId: "merge_request" }),
    queued("01900000-0000-7000-8000-000000000106", SECOND_ITEM, "status", { toStepId: "pull_request_watch" }),
  ],
  settings: NO_PULL,
  cli: {},
  jira: {
    tokens: { [CONNECTION]: TOKEN },
    routes: [
      route("POST", "/rest/api/3/issue/KAN-1/comment", { status: 201, json: { id: "10101" }, times: 1 }),
      route("POST", "/rest/api/3/issue/KAN-1/comment", { status: 201, json: { id: "10102" }, times: 1 }),
      route("GET", "/rest/api/3/issue/KAN-1/transitions", { json: { transitions: [{ id: "21", name: "Start review", to: { name: "In Review" } }] } }),
      route("POST", "/rest/api/3/issue/KAN-1/transitions", { status: 204 }),
      route("GET", "/rest/api/3/issue/KAN-2/transitions", {
        json: {
          transitions: [
            { id: "11", name: "Start", to: { name: "In Progress" } },
            {
              id: "31",
              name: "Resolve",
              to: { name: "Resolved" },
              fields: {
                resolution: { required: true, name: "Resolution", schema: { type: "resolution" }, allowedValues: [{ id: "1", name: "Fixed" }] },
                summary: { required: true, name: "Summary" },
              },
            },
          ],
        },
      }),
      route("GET", "/rest/api/3/issue/KAN-2?fields=summary,description,issuetype,status,parent,updated", { json: { id: "10002", key: "KAN-2", fields: { summary: "Quotas", status: { name: "To Do" } } } }),
    ],
  },
  steps: [{ do: "start" }, { do: "advance", ms: 20_000 }, { do: "advance", ms: 20_000 }],
};
