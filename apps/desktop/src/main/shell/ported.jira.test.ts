import { readdirSync } from "node:fs";
import { join } from "node:path";
import { sql } from "drizzle-orm";
import { afterAll, beforeAll, describe, it, vi } from "vitest";
import type { Db } from "../db/client.js";
import { CHANGE_PUSH_WINDOW_MS } from "../changeAnnouncers.js";
import { itemWorkDoors } from "../ipc/deleteItemCommand.js";
import { createOsCryptStore, linuxBasicKey } from "../secrets/osCrypt.js";
import { startFakeJira, type FakeJira } from "../testing/fakeJira.js";
import { clearTables, holdTo, snapshot, startPortedBackend, type PortedBackend } from "../testing/portedRecorder.js";
import type { JiraRequest, JiraRoute } from "../testing/scenarios/format.js";

/**
 * The developer pack's Jira channels (rust/W8.md P4), recorded for apps/shell/tests/ported/jira.rs
 * (`ported-jira.json`): one story told to the TypeScript backend over the shell's link, against
 * the fake Jira the scenarios serve (`testing/fakeJira.ts`) — sites saved, refused and listed,
 * a repository connected, tested, configured and disconnected, the picker's search and preview, a
 * pull asked for by hand, the outbox's depth, `jira:import` (W8 LD-2: refused, with nowhere to
 * land, planned, with its children, as written, already here) and `items.deleteJiraIssue` — each
 * step's answer beside the requests Jira received, the pushes the handler sent and what it left: the rows and
 * the token files under `<userData>/credentials`.
 *
 * The fake's address is `$JIRA` in the recording, and the replay serves the same routes on its
 * own. The keychain is Linux's with its basic key, available, so a token is really stored and
 * read back on both sides.
 *
 * What a pulled or imported comment makes the engine push (`onCommentPosted`'s `items:changed`) is
 * the listener's, not the handler's, so the pushes of a pull and of an import that posts are not
 * held (`pushes: null`); an import that finds its issue already here holds the handler's.
 */
vi.mock("electron", () => {
  throw new Error("The shell's backend loaded Electron.");
});

const NOW = 1_750_000_000_000;
const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;
const PROJECT = id(0x91);
const OTHER_PROJECT = id(0x92);
const WORKSPACE = id(0x81);
const LOOSE_WORKSPACE = id(0x82);
const OPS_WORKSPACE = id(0x83);
const TYPE = id(0x71);
const ITEM = (n: number): string => id(0x1000 + n);

/** The tables the story arranges and reads. */
const TABLES = [
  "projects",
  "workspaces",
  "item_types",
  "items",
  "item_extensions",
  "comments",
  "jira_comment_links",
  "connector_bindings",
  "jira_connections",
  "outbox",
  "attachments",
  "step_routes",
  "pipeline_versions",
  "pipeline_steps",
  "pipelines",
  "key_counters",
];

/** What each step left, by query. */
const QUERIES: Record<string, string> = {
  connections: `SELECT id, name, base_url AS baseUrl, flavour, email, created_at AS createdAt, updated_at AS updatedAt FROM jira_connections ORDER BY rowid`,
  bindings: `SELECT id, project_id AS projectId, connector, config, created_at AS createdAt, updated_at AS updatedAt FROM connector_bindings ORDER BY rowid`,
  items: `SELECT id, key, title, body, updated_at AS updatedAt FROM items ORDER BY key`,
  extensions: `SELECT item_id AS itemId, extension, data FROM item_extensions ORDER BY item_id, extension`,
  comments: `SELECT id, item_id AS itemId, author_type AS authorType, kind, body FROM comments ORDER BY rowid`,
  links: `SELECT comment_id AS commentId, jira_comment_id AS jiraCommentId FROM jira_comment_links ORDER BY rowid`,
  outbox: `SELECT item_id AS itemId, workspace_id AS workspaceId, channel, kind, attempts FROM outbox ORDER BY rowid`,
  placed: `SELECT key, type_id AS typeId, parent_id AS parentId, project_id AS projectId, workspace_id AS workspaceId, pipeline_id AS pipelineId,
    step_id AS stepId, pipeline_version_id AS versionId, created_by AS createdBy, created_at AS createdAt FROM items ORDER BY key`,
  versions: `SELECT id, pipeline_id AS pipelineId, number, entry_step_id AS entryStepId, created_at AS createdAt FROM pipeline_versions ORDER BY rowid`,
};

const ADF = (text: string): unknown => ({ type: "doc", version: 1, content: [{ type: "paragraph", content: [{ type: "text", text }] }] });

const ISSUE = {
  id: "10001",
  key: "ACME-1",
  fields: { summary: "Login page", description: ADF("Users sign in."), issuetype: { name: "Epic" }, status: { name: "To Do" }, updated: "2025-06-15T12:00:00.000+0000" },
};
const CHILD = {
  id: "10002",
  key: "ACME-2",
  fields: { summary: "Password reset", description: null, issuetype: { name: "Story" }, status: { name: "Done" }, parent: { key: "ACME-1" }, updated: "2025-06-15T12:00:00.000+0000" },
};

const DC_EPIC = {
  id: "20007",
  key: "ACME-7",
  fields: { summary: "Billing", description: "Invoices and refunds.", issuetype: { name: "Epic" }, status: { name: "Open" }, updated: "2025-06-15T12:00:00.000+0000" },
};
const DC_STORY = {
  id: "20008",
  key: "ACME-8",
  fields: { summary: "Refund a payment", description: "Full and partial.", issuetype: { name: "Story" }, status: { name: "Open" }, parent: { key: "ACME-7" }, updated: "2025-06-15T12:00:00.000+0000" },
};

/** An issue on the Data Center site, as `jira:import` reads it (W8 LD-2). */
const dcIssue = (n: number, summary: string, description: string | null, type: string, parent?: string): unknown => ({
  id: String(20000 + n),
  key: `ACME-${n}`,
  fields: { summary, description, issuetype: { name: type }, status: { name: "Open" }, ...(parent ? { parent: { key: parent } } : {}), updated: "2025-06-15T12:00:00.000+0000" },
});

/** Data Center's issue read, children search and attachment listing for `ACME-<n>`; no listing route where `attachments` is null. */
function dcImportRoutes(n: number, issue: unknown, children: unknown[], attachments: unknown[] | null): JiraRoute[] {
  const key = `ACME-${n}`;
  return [
    { method: "GET", path: `/rest/api/2/issue/${key}?fields=summary,description,issuetype,status,parent,updated`, json: issue },
    {
      method: "GET",
      path: `/rest/api/2/search?jql=%28%22Epic+Link%22+%3D+%22${key}%22+OR+parent+%3D+%22${key}%22%29+ORDER+BY+created+ASC&maxResults=100&fields=summary%2Cdescription%2Cissuetype%2Cstatus%2Cparent%2Cupdated`,
      json: { issues: children },
    },
    ...(attachments === null ? [] : [{ method: "GET", path: `/rest/api/2/issue/${key}?fields=attachment`, json: { fields: { attachment: attachments } } }]),
  ];
}

/** The issues `jira:import` brings in: an epic to plan, one with children, one written, one bare. */
const IMPORT_ROUTES: JiraRoute[] = [
  ...dcImportRoutes(30, dcIssue(30, "Reports", "  Plan the reports.\n", "Epic"), [dcIssue(31, "Daily totals", "Per day.", "Story", "ACME-30")], [
    { id: "900", filename: "huge.mov", mimeType: "video/quicktime", size: 999_999_999, content: "$FAKE_JIRA/secure/attachment/900/huge.mov", created: "2025-06-15T12:00:00.000+0000" },
  ]),
  ...dcImportRoutes(33, dcIssue(33, "Exports", "Everything out.", "Epic"), [dcIssue(34, "As CSV", "Comma separated.", "Story", "ACME-33"), dcIssue(35, "As JSON", null, "Story", "ACME-33")], []),
  { method: "GET", path: "/rest/api/2/issue/ACME-35?fields=attachment", json: { fields: { attachment: [] } } },
  ...dcImportRoutes(40, dcIssue(40, "Print a receipt", "On paper.", "Task"), [], []),
  ...dcImportRoutes(50, dcIssue(50, "Audit", null, "Epic"), [], []),
  ...dcImportRoutes(2, dcIssue(2, "Password reset", null, "Story"), [], []),
];

/** Data Center's reads, whose paths carry their query as `URLSearchParams` writes it. */
const DC_ROUTES: JiraRoute[] = [
  { method: "GET", path: "/rest/api/2/issue/ACME-7?fields=summary,description,issuetype,status,parent,updated", json: DC_EPIC },
  {
    method: "GET",
    path: "/rest/api/2/issue/createmeta?projectKeys=ACME&issuetypeNames=Epic&expand=projects.issuetypes.fields",
    json: { projects: [{ issuetypes: [{ name: "Epic", fields: { summary: { name: "Summary", required: true, schema: { type: "string" } }, customfield_9: { name: "Epic Name", required: true, schema: { type: "string" } } } }] }] },
  },
  {
    method: "GET",
    path: "/rest/api/2/search?jql=project+%3D+%22ACME%22+AND+%28summary+%7E+%22billing%22+OR+description+%7E+%22billing%22%29+ORDER+BY+updated+DESC&maxResults=25&fields=summary%2Cdescription%2Cissuetype%2Cstatus%2Cparent%2Cupdated",
    json: { issues: [DC_EPIC] },
  },
  {
    method: "GET",
    path: "/rest/api/2/search?jql=%28%22Epic+Link%22+%3D+%22ACME-7%22+OR+parent+%3D+%22ACME-7%22%29+ORDER+BY+created+ASC&maxResults=100&fields=summary%2Cdescription%2Cissuetype%2Cstatus%2Cparent%2Cupdated",
    json: { issues: [DC_STORY] },
  },
];

/** What the fake Jira answers, first route with answers left first, as the scenarios' routes are. */
const ROUTES: JiraRoute[] = [
  { method: "GET", path: "/rest/api/3/myself", status: 401, json: { errorMessages: ["You are not authenticated."] }, times: 1 },
  { method: "GET", path: "/rest/api/3/myself", json: { accountId: "acc-1", displayName: "Dana Smith" } },
  { method: "GET", path: "/rest/api/3/project/ACME", json: { id: "100", key: "ACME", name: "Acme" } },
  { method: "GET", path: "/rest/api/3/issue/createmeta/ACME/issuetypes", json: { issueTypes: [{ id: "1", name: "Epic" }, { id: "2", name: "Story" }] } },
  {
    method: "GET",
    path: "/rest/api/3/issue/createmeta/ACME/issuetypes/1",
    json: {
      fields: [
        { fieldId: "summary", name: "Summary", required: true, schema: { type: "string" } },
        { fieldId: "customfield_1", name: "Team", required: true, schema: { type: "option" }, allowedValues: [{ id: "7", value: "Web" }, { id: "8", name: "Mobile" }] },
      ],
    },
  },
  { method: "GET", path: "/rest/api/3/issue/createmeta/ACME/issuetypes/2", json: { fields: [{ fieldId: "summary", name: "Summary", required: true, schema: { type: "string" } }] } },
  { method: "GET", path: "/rest/api/3/project/ACME/statuses", json: [{ statuses: [{ name: "To Do" }, { name: "Done" }] }, { statuses: [{ name: "Done" }, { name: "In Progress" }, {}] }] },
  { method: "GET", path: "/rest/api/3/issue/ACME-1?fields=summary,description,issuetype,status,parent,updated", json: ISSUE },
  { method: "POST", path: "/rest/api/3/search/jql", json: { issues: [ISSUE, CHILD] } },
  {
    method: "GET",
    path: "/rest/api/3/issue/ACME-1/comment?startAt=0&maxResults=100&orderBy=created",
    json: { startAt: 0, maxResults: 100, total: 1, comments: [{ id: "500", author: { displayName: "Pat Lee", accountId: "acc-2" }, body: ADF("Can we add SSO?"), created: "2025-06-15T13:00:00.000+0000" }] },
  },
  { method: "GET", path: "/rest/api/3/issue/ACME-1?fields=attachment", json: { fields: { attachment: [] } } },
  { method: "DELETE", path: "/rest/api/3/issue/ACME-1?deleteSubtasks=true", status: 204 },
  // Data Center, as `pickFromJira.spec` meets it: a bearer token and the v2 API.
  { method: "GET", path: "/rest/api/2/myself", status: 401, json: { errorMessages: ["Unauthorised"] }, times: 1 },
  { method: "GET", path: "/rest/api/2/myself", json: { name: "dev", displayName: "Dev Ops" } },
  { method: "GET", path: "/rest/api/2/project/ACME", json: { id: "1", key: "ACME", name: "Acme API" } },
  { method: "GET", path: "/rest/api/2/project/ACME/statuses", json: [{ statuses: [{ name: "Open" }, { name: "Closed" }] }] },
  ...DC_ROUTES,
  ...IMPORT_ROUTES,
];

/** A step's call: a channel, the item-delete door, or a row change made beside the channels. */
type Call = { channel: string; payload?: unknown } | { items: "deleteJiraIssue"; args: { projectId: string; jiraKey: string } } | { sql: string };

/**
 * The recording with every id this run minted (a site's, a binding's, a pulled comment's) named
 * by the order it is first met, so one run's fixture is the next one's; the arranged rows' ids
 * are kept. The replay names the ids it mints the same way, on its side.
 */
function canonical<T>(value: T, arranged: unknown): T {
  const known = new Set(JSON.stringify(arranged).match(/[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/g) ?? []);
  const seen = new Map<string, string>();
  const text = JSON.stringify(value).replace(/[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[0-9a-f]{4}-[0-9a-f]{12}/g, (found) => {
    if (known.has(found)) return found;
    let named = seen.get(found);
    if (named === undefined) {
      named = `0198c000-0000-7000-8000-${String(seen.size + 1).padStart(12, "0")}`;
      seen.set(found, named);
    }
    return named;
  });
  return JSON.parse(text) as T;
}

let backend: PortedBackend;
let jira: FakeJira;

beforeAll(async () => {
  vi.spyOn(console, "log").mockImplementation(() => {});
  vi.spyOn(console, "warn").mockImplementation(() => {});
  vi.spyOn(console, "error").mockImplementation(() => {});
  backend = await startPortedBackend({ keychain: { scheme: "linux", v10: linuxBasicKey().toString("base64"), v11: null, backend: "basic_text", available: true } });
  await backend.invoke("engine:pause", { cancelRunning: true });
  jira = await startFakeJira(ROUTES);
});

afterAll(async () => {
  await jira.close();
  await backend.stop();
});

/** The arranged rows: two projects, a repository on one and a repository on none, and three items. */
function arrange(db: Db): void {
  clearTables(db, TABLES);
  db.run(sql`INSERT INTO projects (id, name, key_prefix, managed_at, created_at, updated_at) VALUES (${PROJECT}, 'Shop', 'SHOP', ${null}, 1, 1)`);
  db.run(sql`INSERT INTO projects (id, name, key_prefix, managed_at, created_at, updated_at) VALUES (${OTHER_PROJECT}, 'Ops', 'OPS', ${null}, 1, 1)`);
  db.run(sql`INSERT INTO workspaces (id, project_id, kind, config, position, created_at, updated_at) VALUES (${WORKSPACE}, ${PROJECT}, 'git-worktree', '{"name":"shop","repoPath":"/repos/shop"}', 0, 10, 10)`);
  db.run(sql`INSERT INTO workspaces (id, project_id, kind, config, position, created_at, updated_at) VALUES (${OPS_WORKSPACE}, ${OTHER_PROJECT}, 'git-worktree', '{"name":"ops","repoPath":"/repos/ops"}', 1, 10, 10)`);
  db.run(sql`INSERT INTO workspaces (id, project_id, kind, config, position, created_at, updated_at) VALUES (${LOOSE_WORKSPACE}, ${null}, 'git-worktree', '{"name":"loose","repoPath":"/repos/loose"}', 0, 10, 10)`);
  db.run(
    sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at)
        VALUES (${TYPE}, ${PROJECT}, 'developer', 'story', 'Story', 'Stories', 0, '[]', '{}', 1)`,
  );
  for (const n of [1, 2, 3]) {
    db.run(
      sql`INSERT INTO items (id, key, type_id, title, project_id, workspace_id, spec, created_at, updated_at)
          VALUES (${ITEM(n)}, ${`SHOP-${n}`}, ${TYPE}, ${`Item ${n}`}, ${PROJECT}, ${WORKSPACE}, '{}', 20, 20)`,
    );
  }
  db.run(sql`INSERT INTO item_extensions (item_id, extension, data, updated_at) VALUES (${ITEM(1)}, 'jira', '{"key":"ACME-1","id":"10001","sync":true,"pullPending":false}', 20)`);
  db.run(sql`INSERT INTO item_extensions (item_id, extension, data, updated_at) VALUES (${ITEM(2)}, 'jira', '{"key":"ACME-2","id":"10002","sync":false,"pullPending":false}', 20)`);
  db.run(sql`INSERT INTO key_counters (prefix, next_value) VALUES ('SHOP', 3)`);
}

describe("the developer pack's Jira channels, recorded for the pack (rust/W8.md P4)", () => {
  it("records each channel's answer, the requests Jira received and what it left", { timeout: 120_000 }, async () => {
    const db = backend.db;
    arrange(db);
    const tables = snapshot(db, TABLES);
    const credentials = join(backend.hello.userDataPath, "credentials");
    const doors = itemWorkDoors(db, {
      credentials: {
        directory: credentials,
        store: createOsCryptStore({ scheme: "linux", v10: linuxBasicKey(), v11: null, backend: "basic_text", available: true }),
      },
    });
    const normalised = <T>(value: T): T =>
      JSON.parse(JSON.stringify(value ?? null).split(jira.url).join("$JIRA").split(jira.url.replace("http://", "")).join("$JIRA_HOST")) as T;
    const withJira = <T>(value: T): T => (value === undefined ? value : (JSON.parse(JSON.stringify(value).split("$JIRA").join(jira.url)) as T));
    const files = (): string[] => {
      try {
        return readdirSync(credentials).sort();
      } catch {
        return [];
      }
    };

    const steps: unknown[] = [];
    const step = async (what: string, call: Call, options: { pushes?: boolean } = {}): Promise<unknown> => {
      backend.takePushes();
      jira.take();
      vi.useFakeTimers({ toFake: ["Date"], now: NOW });
      let answer: unknown;
      try {
        if ("channel" in call) answer = await backend.invoke(call.channel, withJira(call.payload));
        else if ("items" in call) answer = await doors.deleteJiraIssue(call.args.projectId, call.args.jiraKey);
        else {
          db.run(sql.raw(call.sql));
          answer = null;
        }
      } finally {
        vi.useRealTimers();
      }
      const requests: JiraRequest[] = jira.take();
      // The listener's pushes are coalesced over `CHANGE_PUSH_WINDOW_MS` of real time: waited out
      // here, so none lands in a later step's.
      if (options.pushes === false) await new Promise((resolve) => setTimeout(resolve, CHANGE_PUSH_WINDOW_MS + 100));
      const pushes = options.pushes === false ? null : backend.takePushes();
      const left = Object.fromEntries(Object.entries(QUERIES).map(([name, query]) => [name, db.all(sql.raw(query))]));
      steps.push(normalised({ what, call, answer, requests, pushes, left: { ...left, credentials: files() } }));
      return answer;
    };
    const data = (answer: unknown): Record<string, unknown> => (answer as { data: Record<string, unknown> }).data;

    await step("no sites yet", { channel: "jiraConnections:list" });
    await step("a site refused by its schema", { channel: "jiraConnections:save", payload: { baseUrl: "", flavour: "server", email: 3 } });
    await step("a site without a token", { channel: "jiraConnections:save", payload: { name: "Acme", baseUrl: "$JIRA", flavour: "cloud", email: "dana@example.com" } });
    await step("a site whose token Jira refuses", {
      channel: "jiraConnections:save",
      payload: { name: "Acme", baseUrl: "$JIRA", flavour: "cloud", email: "dana@example.com", token: "wrong" },
    });
    await step("a Data Center token Jira refuses", { channel: "jiraConnections:save", payload: { baseUrl: "$JIRA", flavour: "datacenter", token: "pat" } });
    const saved = data(await step("a site saved, its token proved and stored", {
      channel: "jiraConnections:save",
      payload: { name: "  Acme  ", baseUrl: "$JIRA", flavour: "cloud", email: "dana@example.com", token: " secret " },
    }));
    const site = (saved.connection as { id: string }).id;
    await step("renamed, keeping the token it has", { channel: "jiraConnections:save", payload: { id: site, name: "Acme Cloud", baseUrl: "$JIRA", flavour: "cloud", email: "dana@example.com" } });
    await step("a site that is not there, updated", { channel: "jiraConnections:save", payload: { id: id(0xbad), name: "x", baseUrl: "$JIRA", flavour: "cloud" } });
    await step("a second site, named after its host", { channel: "jiraConnections:save", payload: { baseUrl: "$JIRA/", flavour: "cloud", email: null, token: "other" } });
    await step("both sites", { channel: "jiraConnections:list" });
    await step("the list refused a payload", { channel: "jiraConnections:list", payload: {} });

    await step("a repository on no project, connected", { channel: "jira:connect", payload: { repositoryId: LOOSE_WORKSPACE, connectionId: site, projectKey: "ACME" } });
    await step("a site that is not there, connected", { channel: "jira:connect", payload: { repositoryId: WORKSPACE, connectionId: id(0xbad), projectKey: "ACME" } });
    await step("a connection refused by its schema", { channel: "jira:connect", payload: { repositoryId: WORKSPACE, connectionId: site, projectKey: "" } });
    await step("the test of a repository not yet connected", { channel: "jira:test", payload: { repositoryId: WORKSPACE } });
    await step("an issue type Jira does not have, connected", { channel: "jira:connect", payload: { repositoryId: WORKSPACE, connectionId: site, projectKey: "ACME", featureIssueType: "Saga" } });
    await step("the repository connected", { channel: "jira:connect", payload: { repositoryId: WORKSPACE, connectionId: site, projectKey: "ACME" } });
    await step("the repository tested", { channel: "jira:test", payload: { repositoryId: WORKSPACE } });
    await step("what a story needs", { channel: "jira:fields", payload: { repositoryId: WORKSPACE, issueType: "story" } });
    await step("what a type Jira does not have needs", { channel: "jira:fields", payload: { repositoryId: WORKSPACE, issueType: "Saga" } });
    await step("the fields of a repository on no project", { channel: "jira:fields", payload: { repositoryId: LOOSE_WORKSPACE, issueType: "Story" } });
    await step("the project's statuses", { channel: "jira:statuses", payload: { repositoryId: WORKSPACE } });
    await step("the configuration saved", {
      channel: "jira:saveConfig",
      payload: { repositoryId: WORKSPACE, fields: { customfield_1: { id: "7" } }, createByDefault: false, featureIssueType: "Epic", storyIssueType: "Story" },
    });
    await step("a configuration refused by its schema", { channel: "jira:saveConfig", payload: { repositoryId: WORKSPACE, fields: [], createByDefault: "no", featureIssueType: "", storyIssueType: "Story" } });
    await step("the status map saved", { channel: "jira:saveStatusMap", payload: { repositoryId: WORKSPACE, statusMap: { done: "Done", review: "In Progress" } } });
    await step("a status map refused by its schema", { channel: "jira:saveStatusMap", payload: { repositoryId: WORKSPACE, statusMap: { done: 4 } } });
    await step("the values for a status nothing is known about", { channel: "jira:saveTransitionFields", payload: { repositoryId: WORKSPACE, status: "Done", values: { resolution: "Fixed" } } });
    const config = (db.all<{ config: string }>(sql`SELECT config FROM connector_bindings WHERE project_id = ${PROJECT}`)[0]?.config ?? "{}").replaceAll("'", "''");
    await step("a transition's requirement discovered", {
      sql: `UPDATE connector_bindings SET config = json_set('${config}', '$.transitionFields', json('{"Done":{"requires":[{"id":"resolution","name":"Resolution","schemaType":"resolution","allowedValues":[]}],"values":{}}}')) WHERE project_id = '${PROJECT}'`,
    });
    await step("the values for it saved", { channel: "jira:saveTransitionFields", payload: { repositoryId: WORKSPACE, status: "Done", values: { resolution: { name: "Fixed" } } } });
    await step("the configuration of a repository on no project", { channel: "jira:saveStatusMap", payload: { repositoryId: LOOSE_WORKSPACE, statusMap: {} } });

    const dc = (data(await step("a Data Center site saved", { channel: "jiraConnections:save", payload: { name: "Acme DC", baseUrl: "$JIRA", flavour: "datacenter", token: "pat" } })).connection as { id: string }).id;
    await step("another project's repository connected to it", { channel: "jira:connect", payload: { repositoryId: OPS_WORKSPACE, connectionId: dc, projectKey: "ACME" } });
    await step("what an epic needs there", { channel: "jira:fields", payload: { repositoryId: OPS_WORKSPACE, issueType: "Epic" } });
    await step("its statuses", { channel: "jira:statuses", payload: { repositoryId: OPS_WORKSPACE } });
    await step("words searched for there", { channel: "jira:search", payload: { repositoryId: OPS_WORKSPACE, query: "billing" } });
    await step("an epic previewed there", { channel: "jira:preview", payload: { repositoryId: OPS_WORKSPACE, key: "ACME-7" } });

    await step("an empty queue", { channel: "jira:outbox", payload: { repositoryId: WORKSPACE } });
    await step("two pushes queued, one failing", {
      sql: `INSERT INTO outbox (id, item_id, workspace_id, channel, kind, payload, attempts, next_attempt_at, last_error, created_at) VALUES
        ('${id(0x6001)}', '${ITEM(1)}', '${WORKSPACE}', 'jira', 'comment', '{}', 0, 9000000000000, NULL, 30),
        ('${id(0x6002)}', '${ITEM(1)}', '${WORKSPACE}', 'jira', 'status', '{}', 2, 9000000000000, 'down', 31),
        ('${id(0x6003)}', '${ITEM(1)}', '${LOOSE_WORKSPACE}', 'jira', 'status', '{}', 1, 9000000000000, 'down', 32)`,
    });
    await step("the queue's depth", { channel: "jira:outbox", payload: { repositoryId: WORKSPACE } });

    await step("a key typed in full", { channel: "jira:search", payload: { repositoryId: WORKSPACE, query: " acme-1 " } });
    await step("words searched for", { channel: "jira:search", payload: { repositoryId: WORKSPACE, query: 'login "page"' } });
    await step("JQL searched for", { channel: "jira:search", payload: { repositoryId: WORKSPACE, query: "status = Done" } });
    await step("an issue Jira does not have", { channel: "jira:search", payload: { repositoryId: WORKSPACE, query: "ACME-404" } });
    await step("a search from a repository on no project", { channel: "jira:search", payload: { repositoryId: LOOSE_WORKSPACE, query: "x" } });
    await step("an issue previewed, already an item", { channel: "jira:preview", payload: { repositoryId: WORKSPACE, key: "ACME-1" } });
    await step("an issue Jira does not have, previewed", { channel: "jira:preview", payload: { repositoryId: WORKSPACE, key: "ACME-404" } });

    await step("an item pulled by hand", { channel: "jira:pull", payload: { itemId: ITEM(1) } }, { pushes: false });
    await step("the same item pulled again", { channel: "jira:pull", payload: { itemId: ITEM(1) } }, { pushes: false });
    await step("an item whose sync is off, pulled", { channel: "jira:pull", payload: { itemId: ITEM(2) } });
    await step("an item not mirrored, pulled", { channel: "jira:pull", payload: { itemId: ITEM(3) } });
    await step("an item that is not there, pulled", { channel: "jira:pull", payload: { itemId: ITEM(9) } });

    // `jira:import` (W8 LD-2), through the Data Center site the Ops repository is connected to.
    await step("an import refused by its schema", { channel: "jira:import", payload: { repositoryId: OPS_WORKSPACE, key: 7, mode: "all" } });
    await step("an import from a repository on no project", { channel: "jira:import", payload: { repositoryId: LOOSE_WORKSPACE, key: "ACME-30", mode: "plan" } });
    await step("an issue Jira does not have, imported", { channel: "jira:import", payload: { repositoryId: OPS_WORKSPACE, key: "ACME-404", mode: "plan" } });
    await step("an import with no pipeline to land on", { channel: "jira:import", payload: { repositoryId: OPS_WORKSPACE, key: "ACME-40", mode: "asWritten" } });
    await step("a pipeline with an entry step", {
      sql: `INSERT INTO pipelines (id, name, project_id, entry_step_id, position, created_at, updated_at) VALUES ('${id(0x5001)}', 'Delivery', '${PROJECT}', '${id(0x5101)}', 0, 40, 40)`,
    });
    await step("its steps", {
      sql: `INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, is_terminal) VALUES ('${id(0x5101)}', '${id(0x5001)}', 0, 'To do', 'user', 0), ('${id(0x5102)}', '${id(0x5001)}', 1, 'Done', 'user', 1)`,
    });
    await step("an import with no container type", { channel: "jira:import", payload: { repositoryId: OPS_WORKSPACE, key: "ACME-50", mode: "plan" } });
    await step("the container type", {
      sql: `INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at) VALUES ('${id(0x72)}', '${PROJECT}', 'developer', 'feature', 'Feature', 'Features', 1, '[]', '{}', 1)`,
    });
    await step("an epic imported to be planned", { channel: "jira:import", payload: { repositoryId: OPS_WORKSPACE, key: "ACME-30", mode: "plan", targetProjectId: WORKSPACE } }, { pushes: false });
    await step("the same epic imported again", { channel: "jira:import", payload: { repositoryId: OPS_WORKSPACE, key: "ACME-30", mode: "children" } });
    await step("an epic imported with its children", { channel: "jira:import", payload: { repositoryId: OPS_WORKSPACE, key: "ACME-33", mode: "children" } }, { pushes: false });
    await step("an issue imported as written, to a repository on no project", {
      channel: "jira:import",
      payload: { repositoryId: OPS_WORKSPACE, key: "ACME-40", mode: "asWritten", targetProjectId: LOOSE_WORKSPACE },
    }, { pushes: false });
    await step("an epic with no description imported", { channel: "jira:import", payload: { repositoryId: OPS_WORKSPACE, key: "ACME-50", mode: "plan", targetProjectId: WORKSPACE } }, { pushes: false });
    await step("an issue whose item has sync off, imported again", { channel: "jira:import", payload: { repositoryId: OPS_WORKSPACE, key: "ACME-2", mode: "asWritten" } });

    await step("an issue deleted for its item", { items: "deleteJiraIssue", args: { projectId: PROJECT, jiraKey: "ACME-1" } });
    await step("an issue Jira will not delete", { items: "deleteJiraIssue", args: { projectId: PROJECT, jiraKey: "ACME-9" } });
    await step("an issue on a project with no Jira", { items: "deleteJiraIssue", args: { projectId: OTHER_PROJECT, jiraKey: "OPS-1" } });

    await step("a site still in use, removed", { channel: "jiraConnections:remove", payload: { id: site } });
    await step("a repository on no project, disconnected", { channel: "jira:disconnect", payload: { repositoryId: LOOSE_WORKSPACE } });
    await step("the repository disconnected", { channel: "jira:disconnect", payload: { repositoryId: WORKSPACE } });
    await step("the repository disconnected again", { channel: "jira:disconnect", payload: { repositoryId: WORKSPACE } });
    await step("the site removed", { channel: "jiraConnections:remove", payload: { id: site } });
    await step("the site removed again", { channel: "jiraConnections:remove", payload: { id: site } });
    await step("what is left", { channel: "jiraConnections:list" });

    holdTo("ported-jira.json", canonical({ routes: ROUTES, queries: QUERIES, tables, steps }, tables));
  });
});
