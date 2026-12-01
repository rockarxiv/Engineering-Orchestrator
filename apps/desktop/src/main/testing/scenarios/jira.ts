import type { JiraRoute, Scenario } from "./format.js";
import { PROJECT, START } from "./seed.js";

/**
 * The rows a scenario that talks to the fake Jira starts from (testing/fakeJira.ts): a Jira site
 * at `$FAKE_JIRA`, the project bound to its `KAN` project, and a repository on the project for
 * the outbox's rows to name. A plain function of plain data, as seed.ts is.
 */

export const CONNECTION = "01900000-0000-7000-8000-0000000000e1";
export const BINDING = "01900000-0000-7000-8000-0000000000e2";
export const REPOSITORY = "01900000-0000-7000-8000-0000000000e3";
/** The token the keychain holds for the site. */
export const TOKEN = "scenario-jira-token";

/** A step id → Jira status name map, and anything else the binding should say. */
export function jiraSite(binding: Record<string, unknown>, site: { id?: string; bindingId?: string; repository?: string; project?: string; baseUrl?: string } = {}): Pick<Scenario, "seed" | "sql"> {
  const id = site.id ?? CONNECTION;
  const project = site.project ?? PROJECT;
  const config = JSON.stringify({ connectionId: id, projectKey: "KAN", ...binding });
  return {
    seed: [
      { table: "jira_connections", rows: [{ id, name: "Fake Jira", base_url: site.baseUrl ?? "$FAKE_JIRA", flavour: "cloud", email: "dev@example.com", created_at: START, updated_at: START }] },
      { table: "connector_bindings", rows: [{ id: site.bindingId ?? BINDING, project_id: project, connector: "jira", config, created_at: START, updated_at: START }] },
    ],
    sql: [
      // A repository not on this machine: the outbox names it, and nothing is started in it.
      `INSERT INTO workspaces (id, project_id, kind, config, position, created_at, updated_at) VALUES ('${site.repository ?? REPOSITORY}', '${project}', 'git-worktree', ` +
        `'{"name":"web","repoPath":"/nonexistent/eo-scenario/web","baseBranch":"main"}', 0, ${START}, ${START})`,
    ],
  };
}

/** An item mirroring `key`, its sync on. */
export function mirrors(item: string, key: string): string {
  return `INSERT INTO item_extensions (item_id, extension, data, updated_at) VALUES ('${item}', 'jira', '{"key":"${key}","id":null,"sync":true,"pullPending":false}', ${START})`;
}

/** One queued push, due at the start. */
export function queued(id: string, item: string, kind: string, payload: Record<string, unknown>, repository = REPOSITORY): string {
  return (
    `INSERT INTO outbox (id, item_id, workspace_id, channel, kind, payload, attempts, next_attempt_at, created_at) ` +
    `VALUES ('${id}', '${item}', '${repository}', 'jira', '${kind}', '${JSON.stringify(payload).replace(/'/g, "''")}', 0, ${START}, ${START})`
  );
}

/** Jira's automatic pull switched off, so only the outbox talks to the fake Jira. */
export const NO_PULL = { "jira.pullMinutes": { minutes: null } };

export function route(method: string, path: string, answer: Omit<JiraRoute, "method" | "path"> = {}): JiraRoute {
  return { method, path, ...answer };
}
