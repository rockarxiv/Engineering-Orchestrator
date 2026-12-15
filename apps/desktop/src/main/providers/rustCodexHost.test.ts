import { chmodSync, existsSync, lstatSync, mkdirSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { DEFAULT_CLAUDE_SMALL_MODEL } from "@eo/core";
import { afterEach, describe, expect, it, vi } from "vitest";
import { fetchClaudeModels } from "./capabilities.js";
import { claudeUsageAnswer } from "./claudeUsage.js";
import { chooseCodexHome, sweepCodexHomes, type CodexHomeChoice } from "./codexHome.js";
import { fetchCodexModels } from "./codexModels.js";
import { readCodexPlanUsage } from "./codexUsage.js";
import { ProviderHost, rustCodexHomeChoice, rustProviderHostPath } from "./rustProvider.js";
import { defaultAgentModel, defaultSmallModel } from "./smallModels.js";

/**
 * What the provider host answers about Codex outside a turn (rust/CORE.md W6, PROTOCOL.md "Codex
 * outside a turn"), held to what the TypeScript answers from the same CLI and the same files: the
 * models it lists and the defaults priced from them, Claude's live models, the plan usage both
 * backends read, and a Codex home made ready and swept. The four backends' parity proofs (`providerParity.test.ts`)
 * hold the turns; these hold what no turn asks.
 */

const HOST = rustProviderHostPath();
if (!HOST && process.env.EO_REQUIRE_RUST_PROVIDER_HOST === "1") {
  throw new Error("EO_REQUIRE_RUST_PROVIDER_HOST is set, but rust/eo-provider-host has not been built: run `pnpm rust:provider-host`.");
}

const here = dirname(fileURLToPath(import.meta.url));
const FAKE_APP_SERVER = join(here, "../testing/fakeCodexAppServer.mjs");
const FAKE_CLAUDE = join(here, "../testing/fakeClaudeCli.mjs");

const scratch: string[] = [];
const directory = (prefix: string): string => {
  const made = mkdtempSync(join(tmpdir(), prefix));
  scratch.push(made);
  return made;
};

afterEach(() => {
  vi.unstubAllEnvs();
  for (const made of scratch.splice(0)) rmSync(made, { recursive: true, force: true });
});

/** A `codex` on disk that is the fake app-server playing `scenario`, as a runtime's binary is spawned. */
function stubCodex(scenario: Record<string, unknown>): string {
  const path = join(directory("eo-codex-stub-"), "codex");
  const quoted = (text: string) => `'${text.replaceAll("'", `'\\''`)}'`;
  writeFileSync(path, `#!/bin/sh\nexec ${quoted(process.execPath)} ${quoted(FAKE_APP_SERVER)} ${quoted(JSON.stringify(scenario))} "$@"\n`);
  chmodSync(path, 0o755);
  return path;
}

const MODELS = {
  data: [
    { id: "gpt-5.5", model: "gpt-5.5", displayName: "GPT-5.5", description: "The big one.", hidden: false, supportedReasoningEfforts: [{ reasoningEffort: "low" }, { reasoningEffort: "high" }], isDefault: true },
    { id: "gpt-6-luna", model: "gpt-6-luna", displayName: "", hidden: false, supportedReasoningEfforts: [] },
    { id: "secret", model: "secret", hidden: true },
  ],
  nextCursor: null,
};

const RATE_LIMITS = {
  rateLimits: { limitId: "codex", limitName: null, primary: { usedPercent: 42, windowDurationMins: 300, resetsAt: 1_767_225_600 }, secondary: { usedPercent: 100, windowDurationMins: 10_080, resetsAt: null } },
  rateLimitsByLimitId: {},
};

/** Every file and link under `root`, by its path there, with what kind each is. */
function tree(root: string, under = ""): string[] {
  const at = join(root, under);
  if (!existsSync(at)) return [];
  return readdirSync(at)
    .sort()
    .flatMap((name) => {
      const path = under === "" ? name : `${under}/${name}`;
      const stat = lstatSync(join(root, path));
      if (stat.isSymbolicLink()) return [`${path} -> link`];
      if (stat.isDirectory()) return [`${path}/`, ...tree(root, path)];
      return [path];
    })
    .map((entry) => entry.replace(/\.retiring-[^/]*/, ".retiring-*"));
}

/** A choice with `root` written as `<root>`, so two roots' choices compare. */
function rooted(choice: CodexHomeChoice, root: string): unknown {
  return JSON.parse(JSON.stringify(choice, (key, value: unknown) => (typeof value === "string" ? value.replaceAll(root, "<root>") : key === "notice" ? "<notice>" : value)));
}

describe.skipIf(!HOST || process.platform === "win32")("Codex outside a turn, in the provider host (W6)", () => {
  const host = () => ProviderHost.at(HOST!);

  it("lists the models the TypeScript lists, and prices the same smallest and the same default from them", async () => {
    const codex = stubCodex({ replies: { "model/list": { result: MODELS } } });
    const listed = await fetchCodexModels(codex);
    expect(listed.ok).toBe(true);
    expect(await host().ask("codexModels", { executablePath: codex })).toEqual(listed);
    expect(await host().ask("codexModels", { executablePath: null })).toEqual(await fetchCodexModels(null));
    const sources = { codexModels: async () => listed };
    expect(await host().ask("smallModelDefault", { backend: "codex", claudeDefault: DEFAULT_CLAUDE_SMALL_MODEL, executablePath: codex })).toEqual(await defaultSmallModel("codex", sources));
    expect(await host().ask("smallModelDefault", { backend: "claude", claudeDefault: DEFAULT_CLAUDE_SMALL_MODEL, executablePath: null })).toEqual(await defaultSmallModel("claude", sources));
    expect(await host().ask("smallModelDefault", { backend: "fake", claudeDefault: DEFAULT_CLAUDE_SMALL_MODEL, executablePath: null })).toEqual(await defaultSmallModel("fake", sources));
    expect(await host().ask("defaultAgentModel", { backend: "codex", executablePath: codex })).toEqual(await defaultAgentModel("codex", sources));
    // A Codex that cannot be asked says so the same way.
    const broken = stubCodex({ replies: { "model/list": { error: { code: -32600, message: "not signed in" } } } });
    expect(await host().ask("codexModels", { executablePath: broken })).toEqual(await fetchCodexModels(broken));
  }, 60_000);

  it("reads Codex's plan usage as the TypeScript reads it", async () => {
    const codex = stubCodex({ replies: { "account/rateLimits/read": { result: RATE_LIMITS } } });
    const read = await readCodexPlanUsage(codex);
    expect(read.ok).toBe(true);
    expect(await host().ask("planUsage", { backend: "codex", executablePath: codex })).toEqual(read);
    expect(await host().ask("planUsage", { backend: "codex", executablePath: null })).toEqual(await readCodexPlanUsage(null));
  }, 60_000);

  it("reads Claude's plan usage from the CLI's `get_usage`, as `claudeUsageAnswer` reads the answer", async () => {
    vi.stubEnv("FAKE_CLAUDE_LOG", join(directory("eo-fake-claude-"), "log.jsonl"));
    const answer = { rate_limits_available: true, rate_limits: { five_hour: { utilization: 30, resets_at: "2026-12-01T15:00:00Z" }, seven_day: { utilization: 100, resets_at: "2026-12-05T00:00:00Z" }, odd: "not a window" } };
    vi.stubEnv("EO_FAKE_CLAUDE_USAGE", JSON.stringify(answer));
    expect(await host().ask("planUsage", { backend: "claude", executablePath: FAKE_CLAUDE })).toEqual(claudeUsageAnswer(answer));
    vi.stubEnv("EO_FAKE_CLAUDE_USAGE", JSON.stringify({ rate_limits_available: false }));
    expect(await host().ask("planUsage", { backend: "claude", executablePath: FAKE_CLAUDE })).toEqual(claudeUsageAnswer({ rate_limits_available: false }));
  }, 60_000);

  it("lists Claude's models from the CLI's `initialize` answer, as `fetchClaudeModels` lists them", async () => {
    vi.stubEnv("FAKE_CLAUDE_LOG", join(directory("eo-fake-claude-"), "log.jsonl"));
    const { query } = await import("@anthropic-ai/claude-agent-sdk");
    const models = [
      { value: "default", displayName: "Default", description: "The default model", supportsEffort: true, supportedEffortLevels: ["low", "high"] },
      { value: "other", displayName: "", description: "" },
      { value: "third", supportsEffort: null, supportedEffortLevels: null },
    ];
    vi.stubEnv("FAKE_CLAUDE_MODELS", JSON.stringify(models));
    const listed = await fetchClaudeModels(query, FAKE_CLAUDE);
    expect(listed.ok).toBe(true);
    expect(await host().ask("claudeModels", { executablePath: FAKE_CLAUDE })).toEqual(listed);
    // An unauthenticated CLI answers with an empty list: a failure to answer, said the same way.
    vi.stubEnv("FAKE_CLAUDE_MODELS", "[]");
    const none = await fetchClaudeModels(query, FAKE_CLAUDE);
    expect(none.ok).toBe(false);
    expect(await host().ask("claudeModels", { executablePath: FAKE_CLAUDE })).toEqual(none);
  }, 60_000);

  it("makes a Codex home ready as the TypeScript makes one: the sign-in and sessions linked, and what a turn left cleared", async () => {
    const person = directory("eo-codex-person-");
    writeFileSync(join(person, "auth.json"), "{}");
    vi.stubEnv("CODEX_HOME", person);
    const [ours, theirs] = [directory("eo-codex-homes-ts-"), directory("eo-codex-homes-rust-")];
    const choose = async (agentId: string, itemId: string | null) => ({
      ts: rooted(chooseCodexHome({ roots: [ours], agentId, itemId }), ours),
      rust: rooted(await rustCodexHomeChoice(host(), [theirs], agentId, itemId), theirs),
    });
    const first = await choose("agent-1", "item-1");
    expect(first.rust).toEqual(first.ts);
    expect(first.ts).toMatchObject({ kind: "own", credential: "carried" });
    // What a turn left that Codex would read as configuration, and its own state, which stays.
    for (const root of [ours, theirs]) {
      writeFileSync(join(root, "agent-1", "item-1", "config.toml"), "model = 'x'");
      writeFileSync(join(root, "agent-1", "item-1", "history.jsonl"), "");
      mkdirSync(join(root, "agent-1", "item-1", "skills"));
    }
    const again = await choose("agent-1", "item-1");
    expect(again.rust).toEqual(again.ts);
    expect(tree(theirs)).toEqual(tree(ours));
    // A home for no item, and an id no directory may be named after.
    expect((await choose("agent-1", null)).rust).toEqual((await choose("agent-1", null)).ts);
    expect(tree(theirs)).toEqual(tree(ours));
    expect(() => chooseCodexHome({ roots: [ours], agentId: "../escape" })).toThrow(/Not an agent id/);
    await expect(rustCodexHomeChoice(host(), [theirs], "../escape", null)).rejects.toThrow(/Not an agent id/);
    // The sign-in kept in the keyring: the person's own home, and nothing made.
    writeFileSync(join(person, "config.toml"), 'cli_auth_credentials_store = "keyring"\n');
    const keyring = await choose("agent-2", null);
    expect(keyring.rust).toEqual(keyring.ts);
    expect(keyring.ts).toMatchObject({ kind: "person" });
  }, 60_000);

  it("sweeps the homes nobody uses as the TypeScript sweeps them, asking Node which are kept", async () => {
    const person = directory("eo-codex-person-");
    writeFileSync(join(person, "auth.json"), "{}");
    vi.stubEnv("CODEX_HOME", person);
    const [ours, theirs] = [directory("eo-codex-homes-ts-"), directory("eo-codex-homes-rust-")];
    for (const root of [ours, theirs]) {
      for (const [agentId, itemId] of [["kept", "live"], ["kept", "archived"], ["kept", null], ["deleted", "any"]] as const) chooseCodexHome({ roots: [root], agentId, itemId });
      // A home of the kind before EO-829 left where an agent's directory goes, and one a crash left mid-removal.
      chooseCodexHome({ roots: [root], agentId: "side-calls", itemId: null });
      mkdirSync(join(root, ".retiring-old-0"));
    }
    const asked: [string, string | null][] = [];
    const keep = (agentId: string, itemId: string | null) => {
      asked.push([agentId, itemId]);
      return agentId === "kept" && itemId !== "archived";
    };
    const swept = await sweepCodexHomes(ours, keep);
    const askedOfTheTypeScript = asked.splice(0);
    const sweptInRust = await host().sweepCodexHomes([theirs], keep);
    expect(sweptInRust.sort()).toEqual([...swept].sort());
    expect(new Set(asked.map((pair) => pair.join("/")))).toEqual(new Set(askedOfTheTypeScript.map((pair) => pair.join("/"))));
    expect(tree(theirs)).toEqual(tree(ours));
    expect(existsSync(join(person, "auth.json"))).toBe(true);
  }, 60_000);
});
