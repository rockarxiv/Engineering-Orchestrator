import { sql } from "drizzle-orm";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterAll, beforeAll, describe, it, vi } from "vitest";
import type { Db } from "../db/client.js";
import { PREVIEW_TASK_NOTE } from "../preview.js";
import { demoScriptFor } from "../providers/demo.js";
import { defaultSmallModel, smallModelSources } from "../providers/smallModels.js";
import { usePromptsDir } from "../roles/prompts.js";
import { sourceTreeResources } from "../testing/platform.js";
import { clearTables, holdTo, snapshot, startPortedBackend, write, type PortedBackend, type RecordedWriteCase } from "../testing/portedRecorder.js";

/**
 * W8 C4b (rust/W8.md): the agents', backends' and tools' channels the core answers once it owns
 * `core`, as the TypeScript backend answers them, for `rust/eo-core/src/core/channels/backends.rs`
 * (replayed by `apps/shell/tests/ported/backends.rs`):
 *
 * - `agents:setBinding` and `agents:save` (`setAgentBindingChecked`, `saveAgentChecked`): the
 *   sandbox a sandboxed agent would start asked first (EO-935), then `setAgentBinding` and
 *   `saveAgent` — the organisation's backends, a deleted or archived agent, a system agent's
 *   scope, a project that is not there, the prompt's provenance, the `memory_note` grant a new
 *   agent is given, and the warning a disabled agent costs;
 * - `providers:sandbox`, `providers:capabilities` (the static half: a live model list spawns the
 *   CLI, which a recording never does), `planUsage:get`, `sideCalls:smallModels`, and
 *   `cliTools:detect` and `cliTools:draft` (for a command no machine has, so the recording is
 *   every machine's).
 *
 * And `demoScriptFor` (`providers/demo.ts`), the demo provider's route for an assembled context,
 * whose answers name the developer pack's item types: answered by `eo-pack-developer`'s
 * `demo::script` once the core asks it as `call pack.demo.script` (`demoScripts`).
 *
 * The sandbox is a stand-in (`sandboxAvailability`), whose every question is kept with the
 * answer it gave (`sandbox`), in order; nothing here starts a sandbox. A small model's default is
 * what `defaultSmallModel` answers where the provider host does not (`smallModelDefaults`), and
 * the replay's provider host answers the same.
 */
vi.mock("electron", () => {
  throw new Error("The shell's backend loaded Electron.");
});

const sandbox = vi.hoisted(() => ({
  asked: [] as { provider: string; executablePath: string | null; answer: unknown }[],
  /** The answer for one binary; anything else this machine can sandbox. */
  answers: new Map<string, unknown>(),
}));

vi.mock("../providers/sandboxAvailability.js", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../providers/sandboxAvailability.js")>()),
  sandboxAvailability: async (provider: string, executablePath: string | null) => {
    const answer = provider !== "claude" && provider !== "codex" ? null : (sandbox.answers.get(`${provider} ${String(executablePath)}`) ?? { available: true, how: "a stand-in" });
    sandbox.asked.push({ provider, executablePath, answer });
    return answer;
  },
}));

const NOW = 1_750_000_000_000;
const TABLES = ["app_settings", "agents", "projects", "pipelines", "pipeline_steps", "pipeline_versions", "items"];

const AGENT = "01970000-0000-7000-8000-00000000a001";
const SANDBOXED = "01970000-0000-7000-8000-00000000a002";
const ARCHIVED = "01970000-0000-7000-8000-00000000a003";
const DELETED = "01970000-0000-7000-8000-00000000a004";
const SYSTEM = "01970000-0000-7000-8000-00000000a005";
const MISSING = "01970000-0000-7000-8000-00000000a0ff";
const PROJECT = "01970000-0000-7000-8000-00000000f001";
const MISSING_PROJECT = "01970000-0000-7000-8000-00000000f0ff";
const PIPELINE = "01970000-0000-7000-8000-00000000b001";
const STEP = "01970000-0000-7000-8000-00000000b011";
const OTHER_STEP = "01970000-0000-7000-8000-00000000b012";

/** The role prompts the recording ships: trimmed when read, as `loadRolePrompt` reads them. */
const PROMPTS: Record<string, string> = {
  "implementer.md": "  You implement the work.\n\nReport what you did.\n",
  "reviewer.md": "You review the work.",
  "system-agent.md": "You are the assistant.\n",
};

const UNAVAILABLE = { available: false, reason: "bubblewrap is not installed on this machine.", fix: "Install bubblewrap." };

let backend: PortedBackend;

beforeAll(async () => {
  vi.spyOn(console, "log").mockImplementation(() => {});
  vi.spyOn(console, "warn").mockImplementation(() => {});
  vi.spyOn(console, "error").mockImplementation(() => {});
  backend = await startPortedBackend();
  // Nothing may dispatch while these cases write.
  await backend.invoke("engine:pause", { cancelRunning: true });
});

afterAll(async () => {
  await backend.stop();
});

function rows(db: Db) {
  return {
    agent(
      id: string,
      name: string,
      fields: { role?: string; provider?: string; model?: string | null; instructions?: string; config?: string; enabled?: number; archivedAt?: number | null; deletedAt?: number | null; projectId?: string | null } = {},
    ): void {
      db.run(sql`INSERT INTO agents (id, name, role, provider, model, instructions, prompt_hash, config, enabled, archived_at, deleted_at, project_id, updated_at, revision)
        VALUES (${id}, ${name}, ${fields.role ?? "implementer"}, ${fields.provider ?? "codex"}, ${fields.model === undefined ? "a-model" : fields.model}, ${fields.instructions ?? "Do the work."}, ${null},
          ${fields.config ?? "{}"}, ${fields.enabled ?? 1}, ${fields.archivedAt ?? null}, ${fields.deletedAt ?? null}, ${fields.projectId ?? null}, 0, 3)`);
    },
    project(id: string, name: string): void {
      db.run(sql`INSERT INTO projects (id, name, key_prefix, created_at, updated_at) VALUES (${id}, ${name}, ${name.toUpperCase()}, 1, 1)`);
    },
    pipeline(id: string, name: string, projectId: string | null): void {
      db.run(sql`INSERT INTO pipelines (id, name, position, project_id, archived_at, trial_at, created_at, updated_at) VALUES (${id}, ${name}, 0, ${projectId}, ${null}, ${null}, 1, 1)`);
    },
    step(id: string, pipelineId: string, position: number, name: string, agentId: string | null): void {
      db.run(sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, agent_id, entry_action, is_terminal)
        VALUES (${id}, ${pipelineId}, ${position}, ${name}, ${"agent"}, ${agentId}, ${"implement"}, 0)`);
    },
    policy(value: unknown): void {
      db.run(sql`INSERT INTO app_settings (key, value, updated_at) VALUES (${"policy.published"}, ${JSON.stringify(value)}, 0)`);
    },
    setting(key: string, value: unknown): void {
      db.run(sql`INSERT INTO app_settings (key, value, updated_at) VALUES (${key}, ${JSON.stringify(value)}, 0)`);
    },
  };
}

type Case = [string, () => void, [string, unknown?][], Record<string, unknown>?];

function cases(db: Db): Case[] {
  const at = rows(db);
  const agents = (): void => {
    at.agent(AGENT, "Implementer");
    at.agent(SANDBOXED, "Sandboxed", { config: JSON.stringify({ sandboxed: true, executablePath: "/opt/codex/bin/codex", allowedTools: ["mcp__eo__memory_note"] }) });
    at.agent(ARCHIVED, "Retired", { archivedAt: 9_000 });
    at.agent(DELETED, "Gone", { deletedAt: 9_000 });
    at.agent(SYSTEM, "System", { role: "system", provider: "fake", model: null, instructions: "You are the assistant.", config: JSON.stringify({ allowedTools: ["mcp__eo_admin__agent_save"] }) });
    at.project(PROJECT, "Alpha");
  };
  const named = (): void => {
    agents();
    at.pipeline(PIPELINE, "Delivery", PROJECT);
    at.step(STEP, PIPELINE, 0, "Build", AGENT);
    at.step(OTHER_STEP, PIPELINE, 1, "Check", AGENT);
  };
  const policy = (): void => {
    agents();
    at.policy({ allowedBackends: ["codex"], perPersonDailyBudgetCents: null, secretNames: [], publishedAt: 1, publishedBy: "Ada" });
  };
  const serving = (): void => {
    agents();
    at.policy({
      allowedBackends: ["codex"],
      mcpServers: [
        { id: "srv-1", name: "Docs", config: { transport: "stdio", command: "docs-mcp", args: [] } },
        { id: "srv-2", name: "Search", config: { transport: "sse", url: "https://search.example.com/sse", headers: { "x-team": "a" }, auth: { kind: "bearer", tokenEnvName: "TOKEN" } } },
      ],
    });
  };
  const save = (fields: Record<string, unknown>): Record<string, unknown> => ({
    name: "Implementer",
    role: "implementer",
    provider: "codex",
    model: "a-model",
    instructions: "Do the work.",
    ...fields,
  });
  return [
    // ── agents:setBinding ─────────────────────────────────────────────
    ["a binding moved to another backend and model", agents, [["agents:setBinding", { agentId: AGENT, provider: "claude", model: "another-model" }]]],
    ["a binding whose model is left to the backend", agents, [["agents:setBinding", { agentId: AGENT, provider: "claude" }], ["agents:setBinding", { agentId: AGENT, provider: "claude", model: null }]]],
    [
      "a binding refused for an agent that is not here, archived or deleted",
      agents,
      [
        ["agents:setBinding", { agentId: MISSING, provider: "claude" }],
        ["agents:setBinding", { agentId: ARCHIVED, provider: "claude" }],
        ["agents:setBinding", { agentId: DELETED, provider: "claude" }],
      ],
    ],
    [
      "a binding the organisation's backends refuse, and one onto the backend it is on",
      policy,
      [
        ["agents:setBinding", { agentId: AGENT, provider: "claude" }],
        ["agents:setBinding", { agentId: AGENT, provider: "codex", model: "x" }],
        ["agents:setBinding", { agentId: AGENT, provider: "" }],
      ],
    ],
    [
      "a sandboxed agent moved onto a backend whose sandbox cannot start here",
      agents,
      [["agents:setBinding", { agentId: SANDBOXED, provider: "claude" }]],
      { "claude /opt/codex/bin/codex": UNAVAILABLE },
    ],
    [
      "a sandboxed agent moved where its sandbox starts, kept where it is, and onto a backend with none",
      agents,
      [
        ["agents:setBinding", { agentId: SANDBOXED, provider: "claude", model: "m" }],
        ["agents:setBinding", { agentId: SANDBOXED, provider: "claude", model: "n" }],
        ["agents:setBinding", { agentId: SANDBOXED, provider: "fake" }],
      ],
    ],
    [
      "a binding refused by the contract",
      agents,
      [
        ["agents:setBinding"],
        ["agents:setBinding", null],
        ["agents:setBinding", {}],
        ["agents:setBinding", { agentId: AGENT, provider: "" }],
        ["agents:setBinding", { agentId: 4, provider: 5, model: 6 }],
        ["agents:setBinding", { agentId: AGENT, provider: "claude", model: 6, actingAgentId: SYSTEM }],
      ],
    ],

    // ── agents:save ───────────────────────────────────────────────────
    [
      "an agent created, its prompt EO's own, and one in a role EO ships no prompt for",
      agents,
      [
        ["agents:save", save({ name: "Second", instructions: "You implement the work.\n\nReport what you did." })],
        ["agents:save", save({ name: "Custom", role: "custom_role", provider: "claude", model: null, config: { effort: "high" }, projectId: PROJECT })],
        ["agents:save", save({ name: "Granted", config: { allowedTools: ["memory_note", "x"] }, enabled: false })],
        ["agents:save", save({ name: "Listless", config: { allowedTools: "all" } })],
      ],
    ],
    [
      "an agent edited: config absent keeps it, sent replaces it, and its scope kept or changed",
      agents,
      [
        ["agents:save", save({ id: SANDBOXED, name: "Renamed", provider: "codex", instructions: "  You review the work.  ", role: "reviewer" })],
        ["agents:save", save({ id: AGENT, config: { effort: "low" }, projectId: PROJECT })],
        ["agents:save", save({ id: AGENT, name: "Implementer two" })],
        ["agents:save", save({ id: AGENT, projectId: null })],
      ],
    ],
    [
      "an agent disabled while steps name it, and one no step names",
      named,
      [
        ["agents:save", save({ id: AGENT, enabled: false })],
        ["agents:save", save({ id: AGENT, enabled: false })],
        ["agents:save", save({ id: SANDBOXED, name: "Sandboxed", enabled: false, config: { sandboxed: true, executablePath: "/opt/codex/bin/codex" } })],
      ],
    ],
    [
      "a save refused: deleted, a system agent in a project, a project that is not there",
      agents,
      [
        ["agents:save", save({ id: DELETED, name: "Gone" })],
        ["agents:save", save({ id: SYSTEM, name: "System", role: "system", provider: "fake", projectId: PROJECT })],
        ["agents:save", save({ name: "Assistant", role: "system", projectId: PROJECT })],
        ["agents:save", save({ name: "Elsewhere", projectId: MISSING_PROJECT })],
        // Not asked: an id that names no agent throws in `saveAgent` (`updateAgent` returns nothing), a TypeError no port should copy.
      ],
    ],
    [
      "a save the organisation's backends refuse, and one that stays where it is",
      policy,
      [
        ["agents:save", save({ name: "New", provider: "claude" })],
        ["agents:save", save({ id: AGENT, provider: "claude" })],
        ["agents:save", save({ id: AGENT, name: "Still on codex" })],
        ["agents:save", save({ name: "Blank", provider: "x", model: null })],
      ],
    ],
    [
      "a binding and a save under an organisation that publishes servers",
      serving,
      [
        ["agents:setBinding", { agentId: AGENT, provider: "claude" }],
        ["agents:setBinding", { agentId: AGENT, provider: "codex" }],
        ["agents:save", save({ name: "New", provider: "claude" })],
        ["agents:save", save({ id: AGENT, name: "Still on codex" })],
      ],
    ],
    [
      "a sandbox turned on where it cannot start: refused, and nothing saved",
      agents,
      [
        ["agents:save", save({ id: AGENT, config: { sandboxed: true } })],
        ["agents:save", save({ name: "New", provider: "claude", config: { sandboxed: true, executablePath: "/opt/claude" } })],
        ["agents:save", save({ id: SANDBOXED, name: "Sandboxed", provider: "claude", config: { sandboxed: true, executablePath: "/opt/codex/bin/codex" } })],
      ],
      { "codex null": UNAVAILABLE, "claude /opt/claude": UNAVAILABLE, "claude /opt/codex/bin/codex": UNAVAILABLE },
    ],
    [
      "a sandbox turned on where it starts, one already on, and one turned off",
      agents,
      [
        ["agents:save", save({ id: AGENT, config: { sandboxed: true } })],
        ["agents:save", save({ id: SANDBOXED, name: "Sandboxed", config: { sandboxed: true, executablePath: "/opt/codex/bin/codex" } })],
        ["agents:save", save({ id: SANDBOXED, name: "Sandboxed", config: { sandboxed: true, executablePath: "/opt/other/codex" } })],
        ["agents:save", save({ id: SANDBOXED, name: "Sandboxed", config: { sandboxed: false } })],
        ["agents:save", save({ id: DELETED, name: "Gone", config: { sandboxed: true } })],
      ],
    ],
    [
      "a save refused by the contract",
      agents,
      [
        ["agents:save"],
        ["agents:save", {}],
        ["agents:save", save({ name: "", role: "Bad Role", provider: "" })],
        ["agents:save", save({ id: 4, model: 5, instructions: null, enabled: "yes", config: "all", projectId: 7 })],
        ["agents:save", save({ config: { sandboxed: "yes" } })],
        ["agents:save", save({ config: { sandboxed: null, other: 1 } })],
      ],
    ],

    // ── the machine's ─────────────────────────────────────────────────
    [
      "a backend's sandbox, asked of the binary an agent would run",
      () => {},
      [
        ["providers:sandbox", { provider: "claude" }],
        ["providers:sandbox", { provider: "codex", executablePath: "/opt/codex/bin/codex" }],
        ["providers:sandbox", { provider: "codex", executablePath: null }],
        ["providers:sandbox", { provider: "fake" }],
        ["providers:sandbox", { provider: "claude-sdk" }],
        ["providers:sandbox", {}],
        ["providers:sandbox", { provider: "codex", executablePath: 3 }],
      ],
      { "claude null": UNAVAILABLE },
    ],
    [
      "what a backend can be configured with, short of a live model list",
      () => {},
      [
        ["providers:capabilities", { provider: "claude" }],
        ["providers:capabilities", { provider: "codex", refreshModels: false }],
        ["providers:capabilities", { provider: "fake", refreshModels: true }],
        ["providers:capabilities", { provider: "scripted" }],
        ["providers:capabilities", {}],
        ["providers:capabilities", { provider: "codex", refreshModels: "yes" }],
      ],
    ],
    ["the plan usage read so far", () => {}, [["planUsage:get"], ["planUsage:get", {}]]],
    [
      "each backend's small model: the defaults, and a choice",
      () => {
        at.setting("sideCalls.smallModel.codex", "  a-small-one ");
        at.setting("sideCalls.smallModel.claude", "   ");
      },
      [["sideCalls:smallModels"], ["sideCalls:smallModels", { backend: "claude" }]],
    ],
    ["each backend's small model, nothing chosen", () => at.setting("sideCalls.smallModel.claude", 7), [["sideCalls:smallModels"]]],
    [
      "a command-line tool no machine has",
      () => {},
      [
        ["cliTools:detect", { command: "two words" }],
        ["cliTools:detect", { command: "" }],
        ["cliTools:detect", {}],
        ["cliTools:draft", { command: "../escape" }],
        ["cliTools:draft", { command: 3 }],
      ],
    ],
  ];
}

/** Contexts for each of the demo's routes, and the refusal. */
const DEMO_CONTEXTS = [
  'You are taking the "intake" action.\n\nA login bug: the button does nothing.\n\n## Dependencies\nNone.',
  'You are taking the "intake" action.\n\nThe BUG, again.',
  'You are taking the "intake" action.\n\nDebugging and bugs are not one word.\n\n## Dependencies\nA bug elsewhere.',
  'You are taking the "intake" action.\n\nAdd a dark mode.',
  'Now the "refine" action, on a feature.',
  'Now the "review" action.',
  `${PREVIEW_TASK_NOTE}\n\nYou are taking the "implement" action.`,
  `${PREVIEW_TASK_NOTE}\n\nYou are taking the "deploy" action.`,
  `${PREVIEW_TASK_NOTE}\n\nYou are taking the "review" action.`,
  'You are taking the "implement" action.',
  "",
  "_bug_ and bug_ and xbug",
  'The "intake" action: _bug_ and bug_ and xbug, then bug.',
];

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

/** A case with the ids its writes minted renamed, in the order they first appear (`replay_writes` matches them by order). */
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

describe("the agents', backends' and tools' channels the core answers", () => {
  it("answer, write and push as the TypeScript backend does", async () => {
    const db = backend.db;
    const prompts = mkdtempSync(join(tmpdir(), "eo-prompts-"));
    const recorded: RecordedWriteCase[] = [];
    try {
      for (const [file, text] of Object.entries(PROMPTS)) writeFileSync(join(prompts, file), text);
      usePromptsDir(prompts);
      for (const [what, arrange, asks, answers] of cases(db)) {
        clearTables(db, TABLES);
        arrange();
        sandbox.answers = new Map(Object.entries(answers ?? {}));
        const tables = snapshot(db, TABLES);
        const calls = [];
        for (const [channel, payload] of asks) {
          const call = await write(backend, NOW, channel, payload);
          calls.push({ ...call, sandbox: sandbox.asked.splice(0) });
        }
        recorded.push(steadied({ what, now: NOW, tables, calls, after: snapshot(db, TABLES) }));
      }
    } finally {
      usePromptsDir(sourceTreeResources().prompts);
      rmSync(prompts, { recursive: true, force: true });
    }
    // Where the provider host does not answer, as here: no runtime is installed, so nothing is spawned.
    const sources = smallModelSources(() => null);
    const smallModelDefaults = {
      claude: await defaultSmallModel("claude", sources),
      codex: await defaultSmallModel("codex", sources),
    };
    const demoScripts = DEMO_CONTEXTS.map((context) => ({ context, script: demoScriptFor(context) }));
    holdTo("ported-backends.json", { prompts: PROMPTS, smallModelDefaults, demoScripts, cases: recorded });
  });
});
