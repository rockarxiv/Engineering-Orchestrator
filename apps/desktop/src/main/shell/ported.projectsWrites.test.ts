import { sql } from "drizzle-orm";
import { afterAll, beforeAll, describe, it, vi } from "vitest";
import { clearTables, holdTo, snapshot, startPortedBackend, write, type PortedBackend, type RecordedWriteCase } from "../testing/portedRecorder.js";

/**
 * The project, item type, repository and workspace writes the shell makes in Rust, as the
 * TypeScript backend makes them: the answer, the rows they leave and the pushes they send, for
 * rust/eo-core/src/ported/projects_writes.rs (rust/eo-core/src/ported/PORTING.md). The rest of the
 * group's writes stay with the backend; projects_writes.rs says why.
 */
vi.mock("electron", () => {
  throw new Error("The shell's backend loaded Electron.");
});

/** Every table these channels read or write, and the one a workspace's delete cascades into. */
const TABLES = [
  "app_settings",
  "projects",
  "workspaces",
  "item_types",
  "items",
  "item_extensions",
  "memories",
  "skills",
  "pipelines",
  "pipeline_steps",
  "repository_indexes",
];
const NOW = 1_750_000_000_000;

const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;
const P1 = id(0x91);
const P2 = id(0x92);
const P_ARCHIVED = id(0x93);
const P_MOVING = id(0x94);
const P_MANAGED = id(0x95);
const P_PREVIEW = id(0x96);
const P_GONE = id(0x9f);
const W1 = id(0xa1);
const W2 = id(0xa2);
const W3 = id(0xa3);
const W_FREE = id(0xa4);
const W_FOLDER = id(0xa5);
const W_S3 = id(0xa6);
const W_MOVING = id(0xa7);
const W_ORPHAN = id(0xa8);
const W_GONE = id(0xaf);
const T_STORY = id(0x71);
const T_CASE = id(0x72);
const T_FEATURE = id(0x73);
const T_INSTALL = id(0x74);
const T_GONE = id(0x7f);
const PIPE = id(0x81);
const ITEM = (n: number): string => id(0x1000 + n);
const STEP = (n: number): string => id(0x2000 + n);
const MEMORY = (n: number): string => id(0x3000 + n);
const SKILL = (n: number): string => id(0x4000 + n);
const INDEX = (n: number): string => id(0x5000 + n);

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

/**
 * A case with the ids its writes minted (`uuidv7()`, random past the frozen clock) renamed, in
 * the order they first appear, to fixed ids of the same shape, so the recording is the same on
 * every run. An id the case arranged or asked with is kept: apps/shell's `replay_writes` matches
 * minted ids by order of appearance.
 */
function steadied(recorded: RecordedWriteCase): RecordedWriteCase {
  const known = new Set<string>();
  const collect = (value: unknown): void => {
    if (typeof value === "string") known.add(value);
    else if (Array.isArray(value)) value.forEach(collect);
    else if (typeof value === "object" && value !== null) Object.values(value).forEach(collect);
  };
  collect(recorded.tables);
  for (const asked of recorded.calls) collect(asked.payload);
  const names = new Map<string, string>();
  const rename = (value: unknown): unknown => {
    if (typeof value === "string") {
      if (!UUID.test(value) || known.has(value)) return value;
      const name = names.get(value) ?? `0000ffff-0000-7000-8000-${String(names.size + 1).padStart(12, "0")}`;
      names.set(value, name);
      return name;
    }
    if (Array.isArray(value)) return value.map(rename);
    if (typeof value === "object" && value !== null) return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, rename(item)]));
    return value;
  };
  return {
    ...recorded,
    calls: recorded.calls.map((asked) => ({ ...asked, result: rename(asked.result), pushes: rename(asked.pushes) as RecordedWriteCase["calls"][number]["pushes"] })),
    after: rename(recorded.after) as RecordedWriteCase["after"],
  };
}

let backend: PortedBackend;

beforeAll(async () => {
  vi.spyOn(console, "log").mockImplementation(() => {});
  vi.spyOn(console, "warn").mockImplementation(() => {});
  vi.spyOn(console, "error").mockImplementation(() => {});
  backend = await startPortedBackend();
  // Nothing may dispatch the items these cases arrange.
  await backend.invoke("engine:pause", { cancelRunning: true });
});

afterAll(async () => {
  await backend.stop();
});

describe("the project writes the shell makes in Rust", () => {
  it("write, answer and push as the TypeScript backend does", async () => {
    const db = backend.db;
    const setting = (key: string, value: unknown): void => {
      db.run(sql`INSERT OR REPLACE INTO app_settings (key, value, updated_at) VALUES (${key}, ${JSON.stringify(value)}, 0)`);
    };
    const project = (projectId: string, name: string, prefix: string, createdAt: number, extra: { managedAt?: number; adoptingAt?: number; archivedAt?: number; keptLocalAt?: number } = {}): void => {
      db.run(
        sql`INSERT INTO projects (id, name, key_prefix, managed_at, kept_local_at, adopting_at, archived_at, created_at, updated_at)
            VALUES (${projectId}, ${name}, ${prefix}, ${extra.managedAt ?? null}, ${extra.keptLocalAt ?? null}, ${extra.adoptingAt ?? null}, ${extra.archivedAt ?? null}, ${createdAt}, ${createdAt})`,
      );
    };
    const git = (workspaceId: string, projectId: string | null, name: string, position: number): void => {
      const config = JSON.stringify({ name, repoPath: `/repos/${name}` });
      db.run(sql`INSERT INTO workspaces (id, project_id, kind, config, position, created_at, updated_at) VALUES (${workspaceId}, ${projectId}, 'git-worktree', ${config}, ${position}, 10, 10)`);
    };
    const other = (workspaceId: string, projectId: string | null, kind: string, config: unknown, position: number): void => {
      db.run(sql`INSERT INTO workspaces (id, project_id, kind, config, position, created_at, updated_at) VALUES (${workspaceId}, ${projectId}, ${kind}, ${JSON.stringify(config)}, ${position}, 10, 10)`);
    };
    const type = (typeId: string, projectId: string | null, pack: string, slug: string, label: string, plural: string, createdAt: number): void => {
      db.run(
        sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at)
            VALUES (${typeId}, ${projectId}, ${pack}, ${slug}, ${label}, ${plural}, 0, '{"type":"object","properties":{"title":{"type":"string"}},"required":[]}', '{}', ${createdAt})`,
      );
    };
    const item = (n: number, typeId: string, projectId: string | null, workspaceId: string | null, archivedAt: number | null = null): void => {
      db.run(
        sql`INSERT INTO items (id, key, type_id, title, project_id, workspace_id, spec, archived_at, created_at, updated_at)
            VALUES (${ITEM(n)}, ${`K-${n}`}, ${typeId}, ${`Item ${n}`}, ${projectId}, ${workspaceId}, '{}', ${archivedAt}, 20, 20)`,
      );
    };
    const extension = (n: number): void => {
      db.run(sql`INSERT INTO item_extensions (item_id, extension, data, updated_at) VALUES (${ITEM(n)}, 'developer', '{"branch":"b"}', 20)`);
    };
    const memory = (n: number, workspaceId: string, projectId: string | null): void => {
      db.run(
        sql`INSERT INTO memories (id, scope_kind, scope_id, body, source_kind, project_id, created_at, updated_at)
            VALUES (${MEMORY(n)}, 'workspace', ${workspaceId}, ${`memory ${n}`}, 'person', ${projectId}, 30, 30)`,
      );
    };
    const skill = (n: number, scope: string, scopeId: string, projectId: string | null): void => {
      db.run(
        sql`INSERT INTO skills (id, slug, name, description, body, scope, scope_id, project_id, created_at, updated_at)
            VALUES (${SKILL(n)}, ${`skill-${n}`}, ${`Skill ${n}`}, 'd', 'b', ${scope}, ${scopeId}, ${projectId}, 40, 40)`,
      );
    };
    const step = (n: number, workspaceId: string | null): void => {
      db.run(sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, workspace_id) VALUES (${STEP(n)}, ${PIPE}, ${n}, ${`Step ${n}`}, ${workspaceId})`);
    };
    const index = (n: number, workspaceId: string): void => {
      db.run(sql`INSERT INTO repository_indexes (id, workspace_id, provider, index_path, status) VALUES (${INDEX(n)}, ${workspaceId}, 'p', '/index', 'ready')`);
    };

    /** Two projects with repositories, the odd ones beside them, and a little of everything that follows a workspace. */
    const world = (): void => {
      project(P1, "Shop", "SHOP", 1000);
      project(P2, "Web", "WEB", 2000);
      project(P_ARCHIVED, "Old", "OLD", 500, { archivedAt: 600 });
      project(P_MOVING, "Moving", "MOVE", 3000, { adoptingAt: 3100 });
      project(P_MANAGED, "Theirs", "ORG", 4000, { managedAt: 4100 });
      project(P_PREVIEW, "Preview", "PRE", 5000);
      setting("gallery.previewProjectId", P_PREVIEW);
      git(W1, P1, "shop-api", 0);
      git(W2, P1, "shop-web", 2);
      git(W3, P2, "web", 0);
      git(W_FREE, null, "loose", 0);
      other(W_FOLDER, P2, "folder", { path: "/drive/reports" }, 1);
      other(W_S3, null, "s3", [1, 2], 0);
      git(W_MOVING, P_MOVING, "moving", 0);
      git(W_ORPHAN, P_GONE, "orphan", 0);
      type(T_STORY, P1, "developer", "story", "Story", "Stories", 100);
      type(T_CASE, P1, "local", "case", "Case", "Cases", 200);
      type(T_FEATURE, P2, "developer", "feature", "Feature", "Features", 100);
      type(T_INSTALL, null, "developer", "story", "Story", "Stories", 50);
      db.run(sql`INSERT INTO pipelines (id, name, created_at, updated_at) VALUES (${PIPE}, 'Delivery', 1, 1)`);
      item(1, T_STORY, P1, W1);
      extension(1);
      item(2, T_STORY, P1, W2, 900);
      item(3, T_FEATURE, P2, null);
      memory(1, W_FREE, null);
      memory(2, W3, P2);
      memory(3, W2, P1);
      skill(1, "workspace", W_FREE, null);
      skill(2, "workspace", W3, P2);
      skill(3, "project", W3, P2);
      skill(4, "workspace", W2, P1);
      step(1, W_FREE);
      step(2, W1);
      step(3, null);
      index(1, W_FREE);
      index(2, W1);
    };

    const refusals = (channel: string, payloads: unknown[]): [string, unknown?][] =>
      payloads.map((payload) => (payload === undefined ? [channel] : [channel, payload]));

    const cases: [string, () => void, [string, unknown?][]][] = [
      // projects:update
      ["a project renamed", world, [["projects:update", { id: P1, name: "Shop floor", extra: 1 }]]],
      ["a project updated with nothing to change", world, [["projects:update", { id: P2 }]]],
      ["a renamed project that is the preview", world, [["projects:update", { id: P_PREVIEW, name: " Rehearsal " }]]],
      ["a project updated that is not there", world, [["projects:update", { id: P_GONE, name: "x" }]]],
      [
        "projects:update refused",
        world,
        refusals("projects:update", [undefined, null, {}, [], "x", { id: 1 }, { id: P1, name: "" }, { id: P1, name: null }, { name: 5 }, { id: null, name: "" }, { id: P1, name: [] }, { id: P1, name: { length: 0 } }]),
      ],
      // projects:setActive
      ["the window moved to another project", world, [["projects:setActive", { id: P2 }]]],
      ["the window moved to the project it is on", () => (world(), setting("ui.activeProjectId", P1)), [["projects:setActive", { id: P1 }]]],
      ["not to an archived project", () => (world(), setting("ui.activeProjectId", P2)), [["projects:setActive", { id: P_ARCHIVED }]]],
      ["not to a project that is not there", world, [["projects:setActive", { id: P_GONE }]]],
      ["a stored project that is not a string falls back", () => (world(), setting("ui.activeProjectId", 7)), [["projects:setActive", { id: P_GONE }]]],
      ["no projects at all", () => {}, [["projects:setActive", { id: P1 }]]],
      ["only archived projects", () => project(P_ARCHIVED, "Old", "OLD", 500, { archivedAt: 600 }), [["projects:setActive", { id: P_ARCHIVED }]]],
      ["projects:setActive refused", world, refusals("projects:setActive", [undefined, null, {}, { id: 5 }, { id: null }, "x"])],
      // projects:addProject
      ["an unattached repository added after a gap", world, [["projects:addProject", { projectId: P1, repositoryId: W_FREE }]]],
      ["a repository moved from another project with nothing on it", world, [["projects:addProject", { projectId: P1, repositoryId: W3 }]]],
      ["a folder moved into an empty project", world, [["projects:addProject", { projectId: P_MANAGED, repositoryId: W_FOLDER }]]],
      ["a repository the project already has", world, [["projects:addProject", { projectId: P1, repositoryId: W1 }]]],
      ["a repository whose tickets would be stranded", () => (world(), item(4, T_FEATURE, P2, W3), item(5, T_FEATURE, P2, W3)), [["projects:addProject", { projectId: P1, repositoryId: W3 }]]],
      ["a repository whose project's other tickets do not stay behind", () => (world(), item(4, T_FEATURE, P2, W3, 900), item(5, T_FEATURE, P2, W_FOLDER)), [["projects:addProject", { projectId: P1, repositoryId: W3 }]]],
      ["a repository of a project that is moving", world, [["projects:addProject", { projectId: P1, repositoryId: W_MOVING }]]],
      ["a repository of a deleted project with tickets on it", () => (world(), item(4, T_INSTALL, P_GONE, W_ORPHAN)), [["projects:addProject", { projectId: P2, repositoryId: W_ORPHAN }]]],
      ["a repository of a deleted project with nothing on it", world, [["projects:addProject", { projectId: P2, repositoryId: W_ORPHAN }]]],
      ["an item of no known type does not hold a repository", () => (world(), item(4, T_GONE, P2, W3)), [["projects:addProject", { projectId: P1, repositoryId: W3 }]]],
      [
        "projects:addProject's own refusals",
        world,
        [
          ["projects:addProject", { projectId: P_GONE, repositoryId: W1 }],
          ["projects:addProject", { projectId: P_MOVING, repositoryId: W_FREE }],
          ["projects:addProject", { projectId: P_PREVIEW, repositoryId: W_FREE }],
          ["projects:addProject", { projectId: P1, repositoryId: W_GONE }],
          ["projects:addProject", { projectId: P1, repositoryId: 'a "quoted" id' }],
        ],
      ],
      ["a preview that is gone is no preview", () => (world(), setting("gallery.previewProjectId", P_GONE)), [["projects:addProject", { projectId: P_PREVIEW, repositoryId: W_FREE }]]],
      [
        "projects:addProject refused",
        world,
        refusals("projects:addProject", [undefined, null, {}, { projectId: P1 }, { repositoryId: W1 }, { projectId: 1, repositoryId: null }, [], 3]),
      ],
      // projects:removeProject
      ["a repository taken off with only archived tickets", world, [["projects:removeProject", { projectId: P1, repositoryId: W2 }]]],
      ["a folder taken off", world, [["projects:removeProject", { projectId: P2, repositoryId: W_FOLDER }]]],
      ["a repository with live tickets stays", world, [["projects:removeProject", { projectId: P1, repositoryId: W1 }]]],
      ["a repository the project does not have", world, [["projects:removeProject", { projectId: P1, repositoryId: W3 }]]],
      ["a repository that is not there", world, [["projects:removeProject", { projectId: P1, repositoryId: W_GONE }]]],
      [
        "projects:removeProject's own refusals",
        world,
        [
          ["projects:removeProject", { projectId: P_GONE, repositoryId: W1 }],
          ["projects:removeProject", { projectId: P_MOVING, repositoryId: W_MOVING }],
        ],
      ],
      ["projects:removeProject refused", world, refusals("projects:removeProject", [undefined, null, {}, { projectId: P1, repositoryId: 5 }, "x"])],
      // projects:keepLocal
      ["a project kept here", world, [["projects:keepLocal", { projectId: P1 }]]],
      ["a project kept here twice", () => (world(), project(id(0x97), "Kept", "KEPT", 6000, { keptLocalAt: 6100 })), [["projects:keepLocal", { projectId: id(0x97) }]]],
      ["a project the record has", world, [["projects:keepLocal", { projectId: P_MANAGED }]]],
      ["a project that is not there", world, [["projects:keepLocal", { projectId: P_GONE }]]],
      ["projects:keepLocal refused", world, refusals("projects:keepLocal", [undefined, null, {}, { projectId: 5 }, { id: P1 }])],
      // itemTypes:create
      [
        "a type made with every kind of field",
        world,
        [
          [
            "itemTypes:create",
            {
              projectId: P1,
              label: "  Customer Case ",
              plural: " Customer cases ",
              container: true,
              fields: [
                { name: "Customer name", kind: "string", required: true },
                { name: "Notes", kind: "string", required: false },
                { name: "Tags", kind: "string list", required: false },
                { name: "Items!", kind: "string list", required: true },
                { name: "2", kind: "number", required: true },
                { name: "10", kind: "number", required: false },
                { name: "007", kind: "boolean", required: false },
                { name: "Ärger", kind: "boolean", required: true, extra: 1 },
              ],
            },
          ],
        ],
      ],
      ["a type made on the window's project", () => (world(), setting("ui.activeProjectId", P2)), [["itemTypes:create", { label: "Case", plural: "Cases" }]]],
      ["a type made on the oldest project when none is chosen", world, [["itemTypes:create", { label: "Bug", plural: "Bugs" }]]],
      ["a type made for the installation", world, [["itemTypes:create", { projectId: null, label: "Bug", plural: "Bugs", fields: [] }]]],
      ["a type made with no project anywhere", () => {}, [["itemTypes:create", { label: "Bug", plural: "Bugs" }]]],
      ["a word another project has is free here", world, [["itemTypes:create", { projectId: P2, label: "Case", plural: "Cases" }]]],
      [
        "a word the scope already has",
        world,
        [
          ["itemTypes:create", { projectId: P1, label: "STORY", plural: "Stories" }],
          ["itemTypes:create", { projectId: P1, label: " case ", plural: "Cases" }],
          ["itemTypes:create", { projectId: null, label: "Story!", plural: "Stories" }],
        ],
      ],
      [
        "drafts that make no sense",
        world,
        [
          ["itemTypes:create", { projectId: P1, label: "   ", plural: "Bugs" }],
          ["itemTypes:create", { projectId: P1, label: "Bug", plural: " \t" }],
          ["itemTypes:create", { projectId: P1, label: " ¿¡! ", plural: "Bugs" }],
          ["itemTypes:create", { projectId: P1, label: "Bug", plural: "Bugs", fields: [{ name: "  ", kind: "string", required: false }] }],
          ["itemTypes:create", { projectId: P1, label: "Bug", plural: "Bugs", fields: [{ name: " -- ", kind: "string", required: false }] }],
          ["itemTypes:create", { projectId: P1, label: "Bug", plural: "Bugs", fields: [{ name: "Constructor", kind: "string", required: false }] }],
          ["itemTypes:create", { projectId: P1, label: "Bug", plural: "Bugs", fields: [{ name: "__proto__", kind: "string", required: false }] }],
          [
            "itemTypes:create",
            {
              projectId: P1,
              label: "Bug",
              plural: "Bugs",
              fields: [
                { name: "A b", kind: "string", required: false },
                { name: "a-B", kind: "number", required: true },
              ],
            },
          ],
          ["itemTypes:create", { projectId: P1, label: "!!", plural: "  ", fields: [{ name: " ", kind: "string", required: false }] }],
        ],
      ],
      [
        "itemTypes:create refused",
        world,
        refusals("itemTypes:create", [
          undefined,
          null,
          {},
          [],
          { label: "", plural: "" },
          { label: "Bug" },
          { label: 5, plural: "Bugs", projectId: 5 },
          { label: "Bug", plural: "Bugs", container: null },
          { label: "Bug", plural: "Bugs", container: "yes" },
          { label: "Bug", plural: "Bugs", fields: null },
          { label: "Bug", plural: "Bugs", fields: {} },
          { label: "Bug", plural: "Bugs", fields: [5, null] },
          { label: "Bug", plural: "Bugs", fields: [{}] },
          { label: "Bug", plural: "Bugs", fields: [{ name: "", kind: "date", required: "no" }] },
          { label: "Bug", plural: "Bugs", fields: [{ name: "a", kind: "string", required: true }, { name: "b", kind: "text", required: false }] },
          { projectId: {}, label: [], plural: null, container: 1, fields: "x" },
          { label: ["Bug"], plural: { length: 0 } },
          { label: { length: 2 }, plural: { length: "x" } },
          { label: { length: null }, plural: { size: 0 } },
          { label: "Bug", plural: "Bugs", fields: [{ name: [], kind: "string", required: true }] },
        ]),
      ],
      // itemTypes:delete
      ["a type nobody filed anything under", world, [["itemTypes:delete", { id: T_CASE }]]],
      ["a type with one item", () => (world(), item(4, T_CASE, P1, null)), [["itemTypes:delete", { id: T_CASE }]]],
      ["a type with items, archived ones too", () => (world(), item(4, T_CASE, P1, null), item(5, T_CASE, P1, null, 900)), [["itemTypes:delete", { id: T_CASE }]]],
      ["a pack's type", world, [["itemTypes:delete", { id: T_INSTALL }]]],
      ["a pack's type with items", world, [["itemTypes:delete", { id: T_STORY }]]],
      ["a type that is not there", world, [["itemTypes:delete", { id: T_GONE }]]],
      ["itemTypes:delete refused", world, refusals("itemTypes:delete", [undefined, null, {}, { id: 5 }, "x"])],
      // repositories:remove
      ["a repository let go, its step and index with it", world, [["repositories:remove", { id: W_FREE }]]],
      ["a repository with tickets stays", world, [["repositories:remove", { id: W1 }]]],
      ["a repository of a project that is moving", world, [["repositories:remove", { id: W_MOVING }]]],
      ["a repository of a deleted project", world, [["repositories:remove", { id: W_ORPHAN }]]],
      [
        "what is not a repository",
        world,
        [
          ["repositories:remove", { id: W_FOLDER }],
          ["repositories:remove", { id: W_GONE }],
        ],
      ],
      ["repositories:remove refused", world, refusals("repositories:remove", [undefined, null, {}, { id: 1 }, []])],
      // workspaces:remove
      ["a folder let go", world, [["workspaces:remove", { id: W_FOLDER }]]],
      ["a folder with tickets stays", () => (world(), item(4, T_FEATURE, P2, W_FOLDER), item(5, T_FEATURE, P2, W_FOLDER)), [["workspaces:remove", { id: W_FOLDER }]]],
      ["a workspace of another kind with tickets stays", () => (world(), item(4, T_FEATURE, P2, W_S3)), [["workspaces:remove", { id: W_S3 }]]],
      ["a workspace of another kind let go", world, [["workspaces:remove", { id: W_S3 }]]],
      ["a repository is a repository's removal", world, [["workspaces:remove", { id: W1 }], ["workspaces:remove", { id: W_MOVING }], ["workspaces:remove", { id: W_FREE }]]],
      [
        "the none workspace keeps the steps that name it",
        () => (world(), other("none", null, "none", {}, 0), step(4, "none")),
        [["workspaces:remove", { id: "none" }]],
      ],
      ["a workspace that is not there", world, [["workspaces:remove", { id: W_GONE }]]],
      ["workspaces:remove refused", world, refusals("workspaces:remove", [undefined, null, {}, { id: null }, "x"])],
    ];

    const recorded: RecordedWriteCase[] = [];
    for (const [what, arrange, asks] of cases) {
      clearTables(db, TABLES);
      arrange();
      const tables = snapshot(db, TABLES);
      const calls = [];
      for (const [channel, payload] of asks) calls.push(await write(backend, NOW, channel, payload));
      recorded.push(steadied({ what, now: NOW, tables, calls, after: snapshot(db, TABLES) }));
    }
    holdTo("ported-projects-writes.json", { cases: recorded });
  });
});
