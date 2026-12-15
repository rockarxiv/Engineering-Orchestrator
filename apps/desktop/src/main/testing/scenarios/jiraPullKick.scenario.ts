import type { Scenario } from "./format.js";
import { CONNECTION, jiraSite, route } from "./jira.js";
import { deliveryProject, ITEM, START, story } from "./seed.js";

const project = deliveryProject("claude");
const DATA_CENTER = "01900000-0000-7000-8000-0000000000e7";
const site = jiraSite({}, { id: DATA_CENTER });

/**
 * A key attached to an item is read in at once (EO-127, rust/CORE.md W2's `core.jira.kick`):
 * attaching writes the pull-pending marker and kicks the pull schedule, which reads that issue by
 * name — here from a Data Center site, so REST v2 and a bearer token — takes its summary, brings
 * in its comment and its file, and clears the marker. The sweep itself is off.
 */
export const scenario: Scenario = {
  name: "jira-pull-kick",
  description:
    "With the sweep off, attaching KAN-7 to SC-1 kicks the pull, which reads KAN-7 from a Data Center Jira by name, takes its summary with a note, brings in its comment and its file, and clears the pull-pending marker; a minute later nothing is pending.",
  liftedFrom: ["packs/developer/jira/pullSchedule.test.ts", "packs/developer/jira/pull.test.ts", "ipc/domainCommands.test.ts"],
  start: START,
  seed: [...project.seed, ...site.seed],
  sql: [...project.sql, ...site.sql, `UPDATE jira_connections SET flavour = 'datacenter', email = NULL WHERE id = '${DATA_CENTER}'`, story(ITEM, "SC-1", "Rate limiting", "ready_to_merge")],
  settings: { "jira.pullMinutes": { minutes: null } },
  cli: {},
  jira: {
    tokens: { [CONNECTION]: "unused", [DATA_CENTER]: "data-center-personal-token" },
    routes: [
      route("GET", "/rest/api/2/issue/KAN-7?fields=summary,description,issuetype,status,parent,updated", {
        json: { id: "70", key: "KAN-7", fields: { summary: "Rate limiting, per key", description: "  Scenario work.\r\n\r\nAcceptance criteria:\r\n- It is done.  ", status: { name: "Open" } } },
      }),
      route("GET", "/rest/api/2/issue/KAN-7/comment?startAt=0&maxResults=100&orderBy=created", { json: { total: 1, comments: [{ id: "70001", author: { name: "jdoe" }, body: "  Wiki *markup* stays.  " }] } }),
      route("GET", "/rest/api/2/issue/KAN-7?fields=attachment", { json: { fields: { attachment: [{ id: "70002", filename: "../trace.log", mimeType: " ", size: 4, content: "$FAKE_JIRA/secure/attachment/70002/trace.log" }] } } }),
      route("GET", "/secure/attachment/70002/trace.log", { text: "boom", contentType: "text/plain" }),
    ],
  },
  steps: [{ do: "start" }, { do: "invoke", channel: "items:update", payload: { itemId: ITEM, jiraKey: "KAN-7" } }, { do: "advance", ms: 60_000 }],
};
