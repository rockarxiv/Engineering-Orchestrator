import { mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, relative } from "node:path";
import type { Agent, Item, Uuid } from "@eo/core";
import { sql } from "drizzle-orm";
import { afterAll, describe, it, vi } from "vitest";
import { AttachmentStorage } from "../attachments/storage.js";
import type { Db } from "../db/client.js";
import { saveActionDefinition } from "../db/repos/actionDefinitionsRepo.js";
import { createAgent, listAgents } from "../db/repos/agentsRepo.js";
import { postComment } from "../db/repos/commentsRepo.js";
import { addDependency } from "../db/repos/itemDepsRepo.js";
import { listStepsForPipeline } from "../db/repos/pipelineStepsRepo.js";
import { createRun, updateRun } from "../db/repos/runsRepo.js";
import { attachWorkspace, createTestItem, openMigratedTestDb } from "../db/testHelpers.js";
import { installPacks, type EngineOptions } from "../engine.js";
import { readGuards, writeGuards } from "../ipc/configCommands.js";
import { queueOutbound } from "../record/outbound.js";
import { storeVariable, trialScopeOf } from "../modules/secrets.js";
import type { SecretStore } from "../secrets/store.js";
import { RESPOND_ACTION } from "../supervisor/manualDispatch.js";
import { holdTo } from "../testing/portedRecorder.js";
import { packAnswers } from "./coreLoop.js";

/**
 * The engine's composition as the core asks it (`call pack.engine.<method>` and `call
 * pack.context.buildTurnContext`), recorded from `packAnswers` for rust/W8.md R2's port
 * (`rust/eo-core/src/core/supervisor/composition.rs`), which apps/shell/tests/ported/composition.rs
 * replays against `ported-composition.json`.
 *
 * One database, made here on a frozen clock with counted ids, and the developer pack folded over
 * the core's functions by `installPacks`, as `createEngine` folds them. The calls are made in order on it, reads
 * first and the two writes (`recordSideCall`, `postArtifacts`) last, and each is recorded with
 * what it answered or threw; a write with the rows it left. A turn's context is recorded with what
 * the core asks the pack for it where it builds the rest itself (rust/W8.md R2): each section
 * renderer's text for the render input Node's assembly handed the renderers, the pack's framing
 * of the task line and where a stacked dependency stands, each answered here by `packAnswers`'
 * own `context.*` methods.
 *
 * Paths the backend's files are under are written as `<userData>`, `<runtime>` and `<files>`; a
 * sandbox's paths are read from a home and environment named here (`surroundings`), set on this
 * process while the call runs. Nothing is run: no agent's CLI, no sandbox's probe.
 */

const { next } = vi.hoisted(() => {
  let counter = 0;
  return { next: () => `01900000-0000-7000-8000-${(++counter).toString(16).padStart(12, "0")}` };
});
vi.mock("@eo/core", async (importOriginal) => ({ ...(await importOriginal<typeof import("@eo/core")>()), uuidv7: () => next() }));
vi.mock("electron", () => {
  throw new Error("The composition's answers loaded Electron.");
});

const NOW = 1_767_225_600_000;
const SURROUNDINGS = { home: "/home/eo-person", variables: { XDG_CONFIG_HOME: "/home/eo-person/.cfg", SSH_AUTH_SOCK: "/run/agent.sock", XDG_RUNTIME_DIR: "/run/user/1000" } };
const SANDBOX_VARIABLES = ["XDG_CONFIG_HOME", "GH_CONFIG_DIR", "GLAB_CONFIG_DIR", "SSH_AUTH_SOCK", "XDG_RUNTIME_DIR", "HOME"];

/** `safeStorage`, minus the OS: no variable this test stores is a secret. */
const store: SecretStore = {
  isEncryptionAvailable: () => false,
  encryptString: () => Buffer.from(""),
  decryptString: () => "",
  getSelectedStorageBackend: () => "unknown",
};

const scratch: string[] = [];
afterAll(() => {
  vi.useRealTimers();
  for (const path of scratch.splice(0)) rmSync(path, { recursive: true, force: true });
});

function rows(db: Db, table: string): unknown[] {
  // A table without a rowid is read in its key's order.
  const keyed = db.all<{ sql: string }>(sql.raw(`SELECT sql FROM sqlite_master WHERE name = '${table}'`))[0]?.sql.includes("WITHOUT ROWID") === true;
  return db.all(sql.raw(`SELECT * FROM "${table}"${keyed ? "" : " ORDER BY rowid"}`));
}

/** Every table holding a row, as `common::load` takes them. */
function tables(db: Db): Record<string, unknown[]> {
  const names = db.all<{ name: string }>(sql.raw(`SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name NOT LIKE '__drizzle%' AND name NOT LIKE '%_fts%' ORDER BY name`));
  const held: Record<string, unknown[]> = {};
  for (const { name } of names) {
    const found = rows(db, name);
    if (found.length > 0) held[name] = found;
  }
  return held;
}

/** Every file under a directory, by its path under it. */
function filesUnder(root: string): Record<string, string> {
  const found: Record<string, string> = {};
  const walk = (directory: string): void => {
    for (const entry of readdirSync(directory).sort()) {
      const path = join(directory, entry);
      if (statSync(path).isDirectory()) walk(path);
      else found[relative(root, path)] = readFileSync(path, "utf8");
    }
  };
  walk(root);
  return found;
}

/** The section renderers' render input as the link carries it: the overrides' map as its entries. */
function carried(input: Record<string, unknown>): unknown {
  const item = input.item as Record<string, unknown>;
  return JSON.parse(JSON.stringify({ ...input, item: { ...item, actionOverrides: [...(item.actionOverrides as Map<string, unknown>)] } }));
}

/**
 * The recording made the same on every run: what the migrations stamp from SQLite's own clock
 * (seeded item types' ids, and the times they and a few seeded rows were made) is not on this
 * test's frozen clock, so each such id and time is renamed, the same everywhere it appears.
 */
function settled(recorded: unknown): unknown {
  let text = JSON.stringify(recorded);
  const ids = new Map<string, string>();
  text = text.replace(/\b01[0-9a-f]{6}-[0-9a-f]{4}-7[0-9a-f]{3}-[0-9a-f]{4}-[0-9a-f]{12}\b/g, (id) => {
    if (id.startsWith("01900000-") || id.startsWith("0190ffff-")) return id;
    if (!ids.has(id)) ids.set(id, `0190eeee-0000-7000-8000-${(ids.size + 1).toString(16).padStart(12, "0")}`);
    return ids.get(id)!;
  });
  // One time for all of them: the migrations may straddle a second.
  text = text.replace(/:(\d{13})\b/g, (whole, at: string) => (Number(at) > NOW + 30 * 86_400_000 ? `:${NOW - 86_400_000}` : whole));
  return JSON.parse(text);
}

const SIDE_CALL_COLUMNS = `SELECT purpose, project_id, item_id, run_id, backend, model, tokens_in, tokens_out, cost_microcents, started_at, duration_ms, outcome, reason, cache_read_tokens, cache_write_tokens, fork_mode, fork_fallback_reason FROM side_calls ORDER BY rowid`;
const QUEUED_COLUMNS = `SELECT item_id AS itemId, kind, payload FROM record_commands ORDER BY rowid`;
const COMMENT_COLUMNS = `SELECT item_id AS itemId, author_type AS authorType, author_id AS authorId, body, run_id AS runId, kind FROM comments WHERE kind = 'output' ORDER BY rowid`;
const ATTACHMENT_COLUMNS = `SELECT item_id AS itemId, name, mime_type AS mimeType, size, managed, comment_id IS NOT NULL AS onComment FROM attachments WHERE managed = 1 ORDER BY rowid`;

describe("the engine's composition, recorded for the core (rust/W8.md R2)", () => {
  it("records each engine.* answer and each turn's context with what the core asks the pack for it", async () => {
    vi.useFakeTimers({ toFake: ["Date"], now: NOW });
    vi.spyOn(console, "warn").mockImplementation(() => {});
    const root = realpathSync(mkdtempSync(join(tmpdir(), "eo-ported-composition-")));
    scratch.push(root);
    const userData = join(root, "userData");
    const runtime = join(root, "runtime");
    const files = join(root, "files");
    for (const directory of [userData, runtime, files]) mkdirSync(directory, { recursive: true });
    const swap = (value: unknown): unknown =>
      JSON.parse(JSON.stringify(value ?? null).replaceAll(userData, "<userData>").replaceAll(runtime, "<runtime>").replaceAll(files, "<files>"));

    const { db } = openMigratedTestDb();
    const moduleSecrets = { directory: join(userData, "module-secrets"), store };
    // No MCP server is started: the path is never read by the answers recorded here.
    const options: EngineOptions = { db, eoMcpServerPath: "", runtimeRoot: runtime, moduleSecrets, artifactStore: new AttachmentStorage(join(userData, "attachments")) };
    // The developer pack folded over the core's functions, by the composition root (invariant 13).
    const { installed } = installPacks(options);

    // ── The world ──
    const workspace = attachWorkspace(db, { keyPrefix: "CMP", name: "shop", repoPath: "/repos/shop", baseBranch: "main" });
    const project = db.all<{ id: string; name: string }>(sql`SELECT id, name FROM projects ORDER BY rowid`)[0]!;
    const steps = listStepsForPipeline(db, "default");
    const stepOf = (action: string) => steps.find((step) => step.entryAction === action)?.id ?? null;
    const agents = listAgents(db);
    const agentOf = (role: string) => agents.find((agent) => agent.role === role && agent.archivedAt === null)!;
    const implementer = agentOf("implementer");
    const reviewer = agentOf("reviewer");
    const system = agentOf("system");
    const codex = createAgent(db, { name: "Codex hand", role: "implementer", provider: "codex", instructions: "Build it." });
    const fake = createAgent(db, { name: "Stand-in", role: "implementer", provider: "fake", instructions: "Pretend." });
    const sandboxed = createAgent(db, { name: "Boxed", role: "implementer", provider: "fake", instructions: "Stay inside.", config: { sandboxed: true } });
    const configured = createAgent(db, { name: "Own copy", role: "implementer", provider: "claude", instructions: "Mine.", config: { executablePath: "/opt/nowhere/claude" } });
    const local = createAgent(db, { name: "Shop hand", role: "implementer", provider: "claude", instructions: "Local.", projectId: project.id as Uuid });

    const story = createTestItem(db, {
      type: "story",
      title: "Add rate limiting",
      stepId: stepOf("implement"),
      workspaceId: workspace.id,
      projectId: project.id as Uuid,
      body: "Throttle the public API.\n\nKeep `Retry-After` honest.",
      spec: { acceptance_criteria: ["429 after 100 req/min", "Retry-After header set"] },
    });
    const reviewed = createTestItem(db, { type: "story", title: "Review the limiter", stepId: stepOf("review"), workspaceId: workspace.id, projectId: project.id as Uuid, body: "Look at it." });
    const stacked = createTestItem(db, { type: "story", title: "Use the limiter", stepId: stepOf("implement"), workspaceId: workspace.id, projectId: project.id as Uuid, body: "Builds on the limiter." });
    addDependency(db, stacked.id, story.id);
    const loose = createTestItem(db, { type: "story", title: "No project", stepId: stepOf("implement"), body: null });
    const preview = createTestItem(db, { type: "story", title: "A preview", stepId: stepOf("implement"), body: "Show me.", previewAt: NOW - 1_000 });

    postComment(db, { itemId: story.id, author: { type: "human" }, body: "Use a token bucket please." });
    postComment(db, { itemId: story.id, author: { type: "agent", agentId: implementer.id }, body: "Understood, token bucket it is." });
    for (let n = 0; n < 6; n++) postComment(db, { itemId: story.id, author: { type: "agent", agentId: reviewer.id }, body: `review note ${n}` });
    postComment(db, { itemId: reviewed.id, author: { type: "agent", agentId: implementer.id }, body: "Here is the diff.", kind: "output" } as never);
    const prior = createRun(db, { itemId: story.id, agentId: implementer.id, action: "implement" });
    updateRun(db, prior.id, { status: "succeeded", startedAt: NOW - 60_000, endedAt: NOW - 30_000 });
    vi.setSystemTime(NOW + 1_000);
    postComment(db, { itemId: story.id, author: { type: "human" }, body: "Carry on, @Implementer." });
    vi.setSystemTime(NOW);

    // What a run was given (EO-718), well-formed, ill-formed, and none.
    const given = createRun(db, { itemId: story.id, agentId: implementer.id, action: "implement" });
    const malformed = createRun(db, { itemId: story.id, agentId: implementer.id, action: "implement" });
    db.run(sql`INSERT INTO skills (id, slug, name, description, body, created_at, updated_at) VALUES (${"0190ffff-0000-7000-8000-000000000001"}, ${"rate-limits"}, ${"Rate limits"}, ${"How the shop limits."}, ${"# Limits"}, ${NOW}, ${NOW})`);
    const event = (runId: string, payload: unknown) =>
      db.run(sql`INSERT INTO run_events (run_id, seq, ts, type, payload) VALUES (${runId}, ${0}, ${NOW}, ${"skills_delivered"}, ${JSON.stringify(payload)})`);
    event(given.id, { type: "skills_delivered", slugs: ["rate-limits", "gone"], skillIds: ["0190ffff-0000-7000-8000-000000000001", "0190ffff-0000-7000-8000-00000000dead"], contentHashes: ["h1", "h2"] });
    event(malformed.id, { type: "skills_delivered", slugs: "rate-limits" });

    // The guards a budget and a process scope read, and the step's environment.
    writeGuards(db, { ...readGuards(db), perItemBudgetCents: 500, dailyBudgetCents: 2_000, runMemoryMaxMb: 3_072 } as never);
    storeVariable(moduleSecrets, "SHARED", "everyone");
    storeVariable(moduleSecrets, "REGION", "eu-west");
    storeVariable(moduleSecrets, "REGION", "us-east", stepOf("implement"));
    storeVariable(moduleSecrets, "ONLY_LIVE", "live", stepOf("implement"));
    storeVariable(moduleSecrets, "REGION", "trial-region", trialScopeOf(stepOf("implement")!));

    // A role's own action (EO-422): a step dispatching it, a triager defining it.
    db.run(sql.raw(`CREATE TEMP TABLE copied AS SELECT * FROM pipeline_steps WHERE id = '${stepOf("implement")}'`));
    db.run(sql.raw(`UPDATE copied SET id = 'sort-step', name = 'Sort', position = 99, entry_action = 'sort'`));
    db.run(sql.raw(`INSERT INTO pipeline_steps SELECT * FROM copied`));
    db.run(sql.raw(`DROP TABLE copied`));
    const triager = createAgent(db, { name: "Triager", role: "triager", provider: "claude", instructions: "Sort them." });
    const defined = saveActionDefinition(db, {
      role: "triager",
      action: "sort",
      description: "Decide which queue the case belongs in.",
      results: [
        { key: "urgent", label: "Needs someone now", meaning: "A customer is blocked and nobody has answered." },
        { key: "routine", label: "Can wait", meaning: "Anything that is not blocking somebody today." },
      ],
      fields: { type: "object", properties: { queue: { type: "string", enum: ["billing", "support"] }, reason: { type: "string" } }, required: ["queue"] },
    });
    if (!defined.ok) throw new Error(defined.problems.join(" "));
    const sorted = createTestItem(db, { type: "story", title: "Sort this case", stepId: "sort-step", projectId: project.id as Uuid, body: "A customer wrote in." });
    const sortedPreview = createTestItem(db, { type: "story", title: "Sort a preview", stepId: "sort-step", body: "Pretend.", previewAt: NOW - 1_000 });

    // The files a run produced.
    writeFileSync(join(files, "report.csv"), "a,b\n1,2\n");
    const world = tables(db);
    const secretFiles = filesUnder(moduleSecrets.directory);

    // ── The calls ──
    const ask = packAnswers({ db, packs: [], installed, options, repositoryIntelligenceFingerprint: () => "off" });
    let call = 0;
    const answered = async (kind: string, method: string, args: Record<string, unknown>): Promise<{ answer?: unknown; thrown?: string }> => {
      try {
        const { value } = (await ask({ call: ++call, kind, method, args })) as { value: unknown };
        return { answer: swap(value) };
      } catch (error) {
        return { thrown: String(swap(error instanceof Error ? error.message : String(error))) };
      }
    };

    const engine: unknown[] = [];
    const engineCall = async (what: string, method: string, args: Record<string, unknown>, extra: Record<string, unknown> = {}) => {
      engine.push({ what, method, args: swap(args), ...extra, ...(await answered("engine", method, args)) });
    };
    const ids = (agent: Agent, item: Item = story) => ({ agentId: agent.id, itemId: item.id });

    for (const agent of [implementer, codex, fake, configured]) await engineCall(`available: ${agent.name}`, "isAgentAvailable", { agentId: agent.id });
    await engineCall("available: nobody", "isAgentAvailable", { agentId: "0190ffff-0000-7000-8000-00000000beef" });
    for (const agent of [fake, codex, implementer]) await engineCall(`auth: ${agent.name}`, "checkAuth", ids(agent));
    for (const agent of [implementer, codex]) await engineCall(`notices: ${agent.name}`, "dispatchNotices", { agentId: agent.id });
    for (const [agent, item] of [[implementer, story], [configured, story], [configured, preview], [fake, story], [codex, story]] as const) {
      await engineCall(`source: ${agent.name} on ${item.title}`, "runtimeSource", ids(agent, item));
    }

    const attachment = { cwd: "/repos/shop", mcpServers: [], environment: { A: "1" } };
    const previous = Object.fromEntries(SANDBOX_VARIABLES.map((name) => [name, process.env[name]]));
    const surround = () => {
      for (const name of SANDBOX_VARIABLES) delete process.env[name];
      Object.assign(process.env, SURROUNDINGS.variables, { HOME: SURROUNDINGS.home });
    };
    const restore = () => {
      for (const [name, value] of Object.entries(previous)) {
        if (value === undefined) delete process.env[name];
        else process.env[name] = value;
      }
    };
    surround();
    try {
      await engineCall("sandbox: unsandboxed", "withAgentSandbox", { attachment, ...ids(implementer), cwd: "/repos/shop", checkSandbox: true });
      await engineCall("sandbox: a prewarm is not checked", "withAgentSandbox", { attachment, ...ids(sandboxed), cwd: "/repos/shop", checkSandbox: false });
      await engineCall("sandbox: its own writable paths", "withAgentSandbox", { attachment: { ...attachment, sandboxWritable: ["/repos/shop", "/tmp/out"] }, ...ids(sandboxed), cwd: null, checkSandbox: false });
      await engineCall("sandbox: no cwd", "withAgentSandbox", { attachment, ...ids(sandboxed), cwd: null, checkSandbox: false });
      await engineCall("sandbox: fake needs no check", "withAgentSandbox", { attachment, ...ids(sandboxed), cwd: "/repos/shop", checkSandbox: true });
    } finally {
      restore();
    }

    await engineCall("attachments", "safeTurnAttachments", {
      attachments: [
        { id: "a1", kind: "file", name: "brief.txt", mimeType: "text/plain", size: 42, storagePath: "/private/brief.txt", origin: "jira", synchronizationState: "synced" },
        { id: "a2", kind: "file", name: "plan.md", mimeType: null, size: 0 },
        { id: "", name: "no id" },
        { name: "missing id" },
      ],
    });
    await engineCall("attachments: none", "safeTurnAttachments", { attachments: [] });
    for (const [what, runId] of [["given", given.id], ["ill-formed", malformed.id], ["none", prior.id]] as const) await engineCall(`skills: ${what}`, "skillsGivenBefore", { runId });
    for (const [agent, item] of [[implementer, story], [local, story], [local, loose], [implementer, loose]] as const) {
      await engineCall(`words: ${agent.name} on ${item.title}`, "outOfProjectWords", ids(agent, item));
    }
    for (const [agent, item] of [[implementer, story], [system, story], [implementer, preview], [implementer, loose], [codex, reviewed]] as const) {
      await engineCall(`options: ${agent.name} on ${item.title}`, "discussionTurnOptions", ids(agent, item));
    }
    await engineCall("options: no such item", "discussionTurnOptions", { itemId: "0190ffff-0000-7000-8000-00000000f00d", agentId: implementer.id });
    await engineCall("process scope", "processScope", { runId: prior.id });

    // ── A turn's context ──
    const inputs: unknown[] = [];
    for (const renderer of installed.sectionRenderers) {
      const render = renderer.render.bind(renderer);
      renderer.render = (input) => {
        inputs.push(carried(input as unknown as Record<string, unknown>));
        return render(input);
      };
    }
    const turns: unknown[] = [];
    const turn = async (what: string, agent: Agent, item: Item, action: string, resumingRunId: string | null = null) => {
      inputs.length = 0;
      const args = { itemId: item.id, agentId: agent.id, action, resumingRunId };
      const built = await answered("context", "buildTurnContext", args);
      const asked: unknown[] = [];
      const seen = new Set<string>();
      for (const input of inputs) {
        const key = JSON.stringify(input);
        if (seen.has(key)) continue;
        seen.add(key);
        asked.push({ method: "sections", args: { input }, ...(await answered("context", "sections", { input })) });
      }
      for (const role of new Set([agent.role, null])) {
        const framing = { itemId: item.id, action, role };
        asked.push({ method: "taskAppendix", args: framing, ...(await answered("context", "taskAppendix", framing)) });
      }
      asked.push({ method: "dependencyNotes", args: { itemId: item.id }, ...(await answered("context", "dependencyNotes", { itemId: item.id })) });
      turns.push({ what, args, asked, ...built });
    };
    await turn("seeded: the implementer", implementer, story, "implement");
    await turn("whole: the system agent", system, story, "implement");
    await turn("follow-up: carried on", implementer, story, "implement", prior.id);
    await turn("follow-up: a mention", implementer, story, RESPOND_ACTION, prior.id);
    await turn("seeded: a mention", implementer, story, RESPOND_ACTION);
    await turn("seeded: the reviewer", reviewer, reviewed, "review");
    await turn("seeded: stacked on another", implementer, stacked, "implement");
    await turn("seeded: no project, no workspace", implementer, loose, "implement");
    await turn("seeded: a preview", implementer, preview, "implement");
    await turn("whole: a preview", system, preview, "implement");
    await turn("seeded: a role's own action", triager, sorted, "sort");
    await turn("whole: a role's own action, for another role", system, sorted, "sort");
    await turn("seeded: a role's own action on a preview", triager, sortedPreview, "sort");
    const nobody = { itemId: story.id, agentId: "0190ffff-0000-7000-8000-00000000beef", action: "implement", resumingRunId: null };
    turns.push({ what: "no such agent", args: nobody, asked: [], ...(await answered("context", "buildTurnContext", nobody)) });

    // ── The writes, last ──
    // A desktop signed in to a record whose item `story` is (rust/W8.md LE-2): what a side call on
    // it cost is queued for the record, as `sideCallCosts` queues it; one on any other is not.
    const stopQueueing = queueOutbound({ db, linked: (itemId) => itemId === story.id, only: ["sideCall"], now: () => NOW });
    await engineCall("side call", "recordSideCall", {
      id: "0190ffff-0000-7000-8000-00000000ca11",
      purpose: "learning_review",
      projectId: project.id,
      itemId: story.id,
      runId: prior.id,
      backend: "claude",
      model: null,
      totals: { tokensIn: 1_200, tokensOut: 300, cacheReadTokens: 900 },
      costMicrocents: 4_500,
      startedAt: NOW - 5_000,
      durationMs: 4_000,
      outcome: "ok",
      reason: null,
      fork: { mode: "fork", fallbackReason: null },
    });
    await engineCall("side call: no fork, no ids", "recordSideCall", {
      id: "0190ffff-0000-7000-8000-00000000ca12",
      purpose: "memory_extraction",
      backend: "codex",
      model: "a-model",
      totals: { tokensIn: 10, tokensOut: 2 },
      costMicrocents: 0,
      startedAt: NOW - 1_000,
      durationMs: 900,
      outcome: "failed",
      reason: "it timed out",
      fork: null,
    });
    await engineCall("side call: on an item the record does not own", "recordSideCall", {
      id: "0190ffff-0000-7000-8000-00000000ca13",
      purpose: "suggested_reply",
      projectId: project.id,
      itemId: reviewed.id,
      runId: prior.id,
      backend: "claude",
      model: "a-model",
      totals: { tokensIn: 5, tokensOut: 1, cacheReadTokens: null, cacheWriteTokens: 3 },
      costMicrocents: 7,
      startedAt: NOW - 500,
      durationMs: 400,
      outcome: "ok",
      reason: null,
      fork: { mode: "copy", fallbackReason: "no fork" },
    });
    await engineCall("side call: on the record's item, no run, no reason", "recordSideCall", {
      id: "0190ffff-0000-7000-8000-00000000ca14",
      purpose: "suggested_reply",
      itemId: story.id,
      backend: "codex",
      totals: { tokensIn: 3, tokensOut: 4, cacheWriteTokens: 1 },
      costMicrocents: 2,
      startedAt: NOW - 200,
      durationMs: 100,
      outcome: "failed",
      fork: { mode: "copy", fallbackReason: "no fork" },
    });
    stopQueueing();
    const sideCalls = db.all(sql.raw(SIDE_CALL_COLUMNS));
    const queued = db.all<{ itemId: string; kind: string; payload: string }>(sql.raw(QUEUED_COLUMNS)).map(({ payload, ...row }) => {
      // The id the queue minted is left out, as the replay leaves out the one it mints.
      const command = JSON.parse(payload) as Record<string, unknown>;
      delete command.id;
      return { ...row, command };
    });

    const author = { type: "agent", agentId: implementer.id };
    await engineCall("artifacts: one text", "postArtifacts", { itemId: story.id, runId: prior.id, author, artifacts: [{ name: "diff", kind: "diff", mediaType: "text/x-diff", body: "+limit\n" }] });
    await engineCall("artifacts: files and texts", "postArtifacts", {
      itemId: story.id,
      runId: prior.id,
      author,
      artifacts: [
        { name: "report.csv", kind: "file", mediaType: "text/csv", path: join(files, "report.csv") },
        { name: "lost.txt", kind: "file", mediaType: "text/plain", path: join(files, "lost.txt") },
        { name: "notes", kind: "text", mediaType: "text/markdown", body: "All ```fine```." },
      ],
    });
    await engineCall("artifacts: nothing kept", "postArtifacts", { itemId: story.id, runId: prior.id, author, artifacts: [{ name: "gone.bin", kind: "file", mediaType: "application/octet-stream", path: join(files, "gone.bin") }] });
    await engineCall("artifacts: no such item", "postArtifacts", { itemId: "0190ffff-0000-7000-8000-00000000f00d", runId: prior.id, author, artifacts: [] });
    const outputs = db.all(sql.raw(COMMENT_COLUMNS));
    const kept = db.all(sql.raw(ATTACHMENT_COLUMNS));

    holdTo("ported-composition.json", settled(swap({
      now: NOW,
      surroundings: SURROUNDINGS,
      tables: world,
      secretFiles,
      engine,
      turns,
      linkedItems: [story.id],
      written: { sideCallQuery: SIDE_CALL_COLUMNS, sideCalls, queued, commentQuery: COMMENT_COLUMNS, outputs, attachmentQuery: ATTACHMENT_COLUMNS, attachments: kept },
    })));
  });
});
