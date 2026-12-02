import { readdirSync, readFileSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import type { ShellEffect } from "../ipc/shellEffects.js";
import { createRemoteEngine } from "./coreLoop.js";

/**
 * The engine the IPC handlers are given while the Rust core owns the loop (rust/W7D.md, "The
 * flip", step 3): `notifyStateChange` is the link's `effect stateChanged`, and nothing else is
 * live. A handler that still reaches another method fails where it reaches it — and this file
 * holds every one that does to a list that says which slice takes its channel, so a new one is
 * caught here rather than at a person's click.
 */
const MAIN = join(dirname(fileURLToPath(import.meta.url)), "..");

/** What a handler may still reach under `core`, by file and method, and why it is never reached there. */
const STILL_REACHED: Record<string, string> = {
  // Answered by the core's channels under `core` (S13a part 1, `core::channels`): the Node handler is never asked.
  "ipc/domainCommands.ts:cancelRun": "runs:cancel, items:hold and items:resume are core.channels' under core (S13a)",
  "ipc/domainCommands.ts:pause": "engine:pause is core.channels' under core (S13a)",
  "ipc/domainCommands.ts:resume": "engine:resume is core.channels' under core (S13a)",
  "ipc/domainCommands.ts:isPaused": "engine:pause/resume/status are core.channels' under core (S13a)",
  "ipc/domainCommands.ts:activeRunCount": "engine:pause/resume/status are core.channels' under core (S13a)",
  "ipc/domainCommands.ts:finishingRunCount": "engine:pause/resume/status are core.channels' under core (S13a)",
  "ipc/domainCommands.ts:dispatchBlockerFor": "items:resume is core.channels' under core (S13a)",
  "ipc/archiveProjectCommand.ts:cancelRun": "projects:archive is core.channels' under core (S13a)",
  "ipc/configCommands.ts:cancelRun": "agents:archive and agents:delete are core.channels' under core (S13a)",
  "ipc/memoryCommands.ts:consolidateMemoryNow": "memory:consolidateNow is core.channels' under core (S13a)",
  "ipc/memoryCommands.ts:memoryConsolidationPending": "memory:consolidations is core.channels' under core (S13a part 2)",
  "ipc/domainCommands.ts:itemLock": "items:move and items:decide are core.channels' under core (S13a)",
  "ipc/deleteItemCommand.ts:cancelRun": "items:delete and projects:delete are core.channels' under core (S13a); a trial's discard is core.channels.discardTrial (S13b)",
  "ipc/assistCommands.ts:cancelRun": "assist:stop, assist:clear, assist:send, assist:remove and assist:removeMany are core.channels' under core (S13b)",
  "ipc/deleteConversationItem.ts:cancelRun": "assist:remove and assist:removeMany are core.channels' under core (S13b); retireConversationRooms has no engine",
  "ipc/scenarioCommands.ts:cancelRun": "scenario:clear and scenario:send are core.channels' under core (S13b)",
  // Still the backend's channels, each failing loudly under `core` until its slice lands.
  // Calls of the core's supervisor under `core` (S7): live methods of the RemoteEngine.
  "ipc/domainCommands.ts:resumeItem": "comments:post's resume of a parked run: core.supervisor.resumeItem (S7)",
  "ipc/domainCommands.ts:steerRun": "comments:post's delivery into a live turn: core.supervisor.steerRun (S7)",
  "ipc/handlers.ts:itemLock": "the lock repositoryIntelligence's index channels claim (initialize, sync, rebuild): a synchronous claim, which needs the indexer in the core or a lock the link can hand over",
  "ipc/handlers.ts:offerWork": "record:work, a server's (S12)",
  "ipc/repositoryIntelligenceCommands.ts:cancelRun": "repositoryIntelligence:rebuildRepositoryIndex stopping what holds the checkout: the indexer is the developer pack's (W5/W8)",
  "ipc/repositoryIntelligenceCommands.ts:itemLock": "repositoryIntelligence's index channels, as handlers.ts:itemLock",
  // Calls of the core's supervisor under `core` (S11): live methods of the RemoteEngine.
  "ipc/assistCommands.ts:prewarmConversation": "assist:prewarm: core.supervisor.prewarmConversation (S11)",
  "ipc/assistCommands.ts:suggestedReplyMade": "assist:suggestionUsed: core.supervisor.suggestedReplyMade (S11)",
};

const METHODS = [
  "resumeItem",
  "cancelRun",
  "steerRun",
  "pause",
  "resume",
  "isPaused",
  "dispatchBlockerFor",
  "activeRunCount",
  "finishingRunCount",
  "prewarmConversation",
  "suggestedReplyMade",
  "itemLock",
  "offerWork",
  "consolidateMemoryNow",
  "memoryConsolidationPending",
] as const;

function sourcesUnder(directory: string): string[] {
  return readdirSync(directory, { withFileTypes: true }).flatMap((entry) => {
    const path = join(directory, entry.name);
    if (entry.isDirectory()) return sourcesUnder(path);
    return entry.name.endsWith(".ts") && !entry.name.endsWith(".test.ts") ? [path] : [];
  });
}

/** Every `engine.<method>` a handler file reaches, as `file:method`. */
function reached(): Set<string> {
  const found = new Set<string>();
  const pattern = new RegExp(`\\bengine[?!]?\\.(${METHODS.join("|")})\\b`, "g");
  for (const file of sourcesUnder(join(MAIN, "ipc"))) {
    const text = readFileSync(file, "utf8");
    for (const match of text.matchAll(pattern)) found.add(`${relative(MAIN, file).replaceAll("\\", "/")}:${match[1]}`);
  }
  return found;
}

describe("the engine the handlers get under `core` (shell/coreLoop.ts)", () => {
  it("tells the core a nudge, as the link's effect stateChanged", () => {
    const told: ShellEffect[] = [];
    const engine = createRemoteEngine((effect) => told.push(effect));
    engine.notifyStateChange();
    engine.notifyStateChange({ promptly: true });
    expect(told).toEqual([
      { kind: "stateChanged", promptly: false },
      { kind: "stateChanged", promptly: true },
    ]);
  });

  it("asks the core's supervisor to resume an item and to steer a run (S7)", async () => {
    const asked: [string, Record<string, unknown>][] = [];
    const engine = createRemoteEngine(
      () => {},
      (method, args) => {
        asked.push([method, args]);
        return Promise.resolve(method === "core.supervisor.steerRun" ? "steered" : null);
      },
    );
    await expect(engine.resumeItem("item" as never)).resolves.toBeUndefined();
    await engine.resumeItem("item" as never, { requestedBy: "scheduler" });
    const message = { commentId: "comment" as never, body: "Use a token bucket.", delivery: "now" as const };
    await expect(engine.steerRun("run", message)).resolves.toBe("steered");
    expect(asked).toEqual([
      ["core.supervisor.resumeItem", { itemId: "item", requestedBy: null }],
      ["core.supervisor.resumeItem", { itemId: "item", requestedBy: "scheduler" }],
      ["core.supervisor.steerRun", { runId: "run", message }],
    ]);
  });

  it("asks the core's supervisor to warm a chat's backend and whether a suggestion was made (S11)", async () => {
    const asked: [string, Record<string, unknown>][] = [];
    const engine = createRemoteEngine(
      () => {},
      (method, args) => {
        asked.push([method, args]);
        return Promise.resolve(method === "core.supervisor.prewarmConversation");
      },
    );
    await expect(engine.prewarmConversation!("chat" as never, "agent" as never)).resolves.toBe(true);
    await expect(engine.suggestedReplyMade!("chat", "run")).resolves.toBe(false);
    expect(asked).toEqual([
      ["core.supervisor.prewarmConversation", { itemId: "chat", agentId: "agent" }],
      ["core.supervisor.suggestedReplyMade", { conversationId: "chat", runId: "run" }],
    ]);
  });

  it("asks the core's channels to discard a trial, whose runs are the core's to stop (S13b)", async () => {
    const asked: [string, Record<string, unknown>][] = [];
    const discarded = { ok: true, deletedItemIds: ["item"], leftoverWorktrees: [] };
    const engine = createRemoteEngine(
      () => {},
      (method, args) => {
        asked.push([method, args]);
        return Promise.resolve(discarded);
      },
    );
    await expect(engine.discardTrial!({ trialPipelineId: "trial" })).resolves.toEqual(discarded);
    expect(asked).toEqual([["core.channels.discardTrial", { trialPipelineId: "trial" }]]);
  });

  it("refuses every other method, naming it", () => {
    const engine = createRemoteEngine(() => {});
    for (const method of METHODS) {
      if (method === "resumeItem" || method === "steerRun" || method === "prewarmConversation" || method === "suggestedReplyMade") continue;
      if (method === "itemLock") {
        expect(() => engine.itemLock.isHeld("item")).toThrow(/itemLock\.isHeld is the Rust core's/);
        continue;
      }
      const call = engine[method] as unknown as (...args: unknown[]) => unknown;
      expect(() => call("x", "y"), method).toThrow(new RegExp(`^${method} is the Rust core's`));
    }
  });

  it("is reached by no Node handler but those listed, each with the slice that takes it", () => {
    const found = reached();
    const unlisted = [...found].filter((key) => STILL_REACHED[key] === undefined).sort();
    expect(unlisted, "a handler reaches an engine method other than notifyStateChange: answer its channel in the core, or list it").toEqual([]);
    const stale = Object.keys(STILL_REACHED)
      .filter((key) => !found.has(key))
      .sort();
    expect(stale, "listed, and no handler reaches it any more: take it off the list").toEqual([]);
  });
});
