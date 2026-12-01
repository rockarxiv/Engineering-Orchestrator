import type { Scenario } from "./format.js";
import { CONNECTION, jiraSite, mirrors, route, TOKEN } from "./jira.js";
import { deliveryProject, ITEM, SECOND_ITEM, START, story } from "./seed.js";

const project = deliveryProject("claude");
const site = jiraSite({});
const LOCAL_PERSON = "01a0a0af-6d78-73d8-9954-953391d30f68";
const KNOWN = "01900000-0000-7000-8000-000000000401";
const QUESTION = "01900000-0000-7000-8000-000000000402";
const GONE = "01900000-0000-7000-8000-000000000403";

/** Plain text as Jira Cloud's ADF holds it: one paragraph per block. */
const adf = (...paragraphs: string[]) => ({ type: "doc", version: 1, content: paragraphs.map((text) => ({ type: "paragraph", content: [{ type: "text", text }] })) });

/**
 * The Jira pull's launch sweep (rust/CORE.md W2; pull.ts, attachments.ts): one search for what
 * moved, then for each mirrored issue in it the comments EO does not hold (paged, each a person's
 * comment that may mention someone or answer an open question), the summary, description and
 * criteria Jira changed (what they replaced said in a note), and the issue's files — a new one
 * stored, one over the size limit skipped, one Jira no longer has taken off. Statuses are not
 * pulled: the map is EO's to Jira's. A minute later nothing is due.
 */
export const scenario: Scenario = {
  name: "jira-pull-mirrors",
  description:
    "The launch sweep searches KAN, brings in KAN-1's new comments over two pages (one mentioning the person) and KAN-2's (answering SC-2's open question), takes KAN-1's changed summary, description and criteria with a note, stores its new file, skips one over 20 MB and removes one Jira no longer has; a minute later nothing is due.",
  liftedFrom: ["packs/developer/jira/pull.test.ts", "packs/developer/jira/attachments.test.ts", "packs/developer/jira/pullSchedule.test.ts"],
  start: START,
  seed: [
    ...project.seed,
    ...site.seed,
    {
      table: "comments",
      rows: [
        { id: KNOWN, item_id: ITEM, author_type: "human", author_id: LOCAL_PERSON, body: "Sent to Jira earlier.", kind: "note", attachments: "[]", pinned: 0, created_at: START - 60_000 },
        { id: QUESTION, item_id: SECOND_ITEM, author_type: "engine", author_id: null, body: "@user Which quota applies?", kind: "escalation", attachments: "[]", pinned: 0, created_at: START - 60_000 },
      ],
    },
    { table: "comment_mentions", rows: [{ comment_id: QUESTION, target_type: "human", target_id: LOCAL_PERSON, status: "open", addressed_by: null }] },
    { table: "jira_comment_links", rows: [{ comment_id: KNOWN, jira_comment_id: "10001" }] },
    { table: "attachments", rows: [{ id: GONE, item_id: ITEM, comment_id: null, storage_path: "/nonexistent/eo-scenario/old.txt", name: "old.txt", mime_type: "text/plain", size: 3, managed: 1, created_at: START - 60_000 }] },
    { table: "jira_attachment_links", rows: [{ attachment_id: GONE, jira_attachment_id: "39999" }] },
  ],
  sql: [
    ...project.sql,
    ...site.sql,
    story(ITEM, "SC-1", "Rate limiting", "ready_to_merge"),
    story(SECOND_ITEM, "SC-2", "Quotas", "ready_to_merge"),
    mirrors(ITEM, "KAN-1"),
    mirrors(SECOND_ITEM, "KAN-2"),
  ],
  settings: {},
  cli: {},
  jira: {
    tokens: { [CONNECTION]: TOKEN },
    routes: [
      route("POST", "/rest/api/3/search/jql", {
        json: {
          issues: [
            { id: "10", key: "KAN-1", fields: { summary: "Rate limiting per key", description: adf("Limit each API key.", "Acceptance criteria:\n- It is done.\n- Keys are counted per minute."), status: { name: "In Progress" } } },
            { id: "11", key: "KAN-3", fields: { summary: "Someone else's", status: { name: "To Do" } } },
            { id: "12", key: "KAN-2", fields: { summary: "Quotas", description: adf("Scenario work.", "Acceptance criteria:\n- It is done."), status: { name: "Done" } } },
          ],
        },
      }),
      route("GET", "/rest/api/3/issue/KAN-1/comment?startAt=0&maxResults=100&orderBy=created", {
        json: {
          total: 3,
          comments: [
            { id: "10001", author: { displayName: "Dev" }, body: adf("Sent to Jira earlier.") },
            { id: "10002", author: { displayName: "Grace Hopper" }, body: adf("@user Could the limit be per key?") },
          ],
        },
      }),
      route("GET", "/rest/api/3/issue/KAN-1/comment?startAt=2&maxResults=100&orderBy=created", { json: { total: 3, comments: [{ id: "10003", body: adf("No name on this one.") }] } }),
      route("GET", "/rest/api/3/issue/KAN-2/comment?startAt=0&maxResults=100&orderBy=created", { json: { total: 1, comments: [{ id: "20001", author: { displayName: "Ada" }, body: adf("The monthly one.") }] } }),
      route("GET", "/rest/api/3/issue/KAN-1?fields=attachment", {
        json: {
          fields: {
            attachment: [
              { id: "30001", filename: "notes.txt", mimeType: "text/plain", size: 5, content: "$FAKE_JIRA/secure/attachment/30001/notes.txt" },
              { id: "30002", filename: "huge.bin", mimeType: "application/octet-stream", size: 30_000_000, content: "$FAKE_JIRA/secure/attachment/30002/huge.bin" },
              { filename: "no id" },
            ],
          },
        },
      }),
      route("GET", "/rest/api/3/issue/KAN-2?fields=attachment", { json: { fields: { attachment: [] } } }),
      route("GET", "/secure/attachment/30001/notes.txt", { text: "hello", contentType: "text/plain" }),
    ],
  },
  steps: [{ do: "start" }, { do: "advance", ms: 60_000 }],
};
