import type { AgentEvent } from "@eo/core";
import { claude, codex } from "./cli.js";
import type { ClaudeLine, ClaudeTurn, CodexEntry, CodexScript } from "./format.js";

/**
 * A scripted test's turns as what the stepped fake CLIs say (rust/CORE.md §3.3, "CLI mode"):
 * `scriptToCli(turns, backend)` turns each turn's `AgentEvent[]` — what a scripted provider
 * (`providers/fake.ts`, `testing/scriptedProviderHost.mjs`) plays — into the lines of the fake
 * Claude CLI (testing/fakeClaudeCli.mjs) or the notifications of the fake Codex app-server
 * (testing/fakeCodexAppServer.mjs), so a supervisor scenario gets a CLI-mode twin when it
 * matters: the same run, through the real adapter.
 *
 * It is held by a round trip (`scriptToCli.test.ts`): the TypeScript adapter reading the
 * translation must say exactly the events it was made from. So it translates only what it can
 * hold to that, and refuses the rest by name rather than saying something near it:
 *
 * - **Claude:** `thread_started` (with the `model` the CLI's init names), then optionally
 *   `server_status` (the init's MCP servers): one `system/init`. `output`: one assistant
 *   message of text. `usage` (a session's, as Claude reports it) and the `result` after it: one
 *   `result` line, its cost in dollars, its tokens and turns, and its `structured_output`.
 * - **Codex:** `thread_started` is the thread `thread/start` answers with, on the model it
 *   names, and is the same thread on every turn. Each turn is `turn/started`, an
 *   `item/completed` agent message per `output`, `thread/tokenUsage/updated` per `usage` (a
 *   turn's: the cost is the adapter's, priced from the model, so a script states what the
 *   adapter computes), and `turn/completed`. A `result` is the adapter's reading of the last
 *   message under the turn's output schema, so it must be that message's JSON.
 *
 * No value imports beyond cli.ts, for format.ts's reason: a scenario may call it, and
 * scripts/scenarios.mjs loads scenarios under Node's type stripping.
 */
export function scriptToCli(turns: readonly (readonly AgentEvent[])[], backend: "claude"): { claude: { turns: ClaudeTurn[] } };
export function scriptToCli(turns: readonly (readonly AgentEvent[])[], backend: "codex"): { codex: CodexScript };
export function scriptToCli(turns: readonly (readonly AgentEvent[])[], backend: "claude" | "codex"): { claude: { turns: ClaudeTurn[] } } | { codex: CodexScript } {
  if (backend === "claude") return { claude: { turns: turns.map((turn, index) => ({ lines: claudeTurn(turn, index) })) } };
  return { codex: codexScript(turns) };
}

/** Why an event cannot be said by a fake CLI, naming where it is. */
function refuse(backend: string, turn: number, at: number, why: string): never {
  throw new Error(`scriptToCli: ${backend} turn ${String(turn + 1)}, event ${String(at + 1)}: ${why}`);
}

function claudeTurn(events: readonly AgentEvent[], turn: number): ClaudeLine[] {
  const lines: ClaudeLine[] = [];
  let message = 0;
  for (let at = 0; at < events.length; at++) {
    const event = events[at]!;
    switch (event.type) {
      case "thread_started": {
        if (event.model === undefined) refuse("claude", turn, at, "a Claude init always names its model, so thread_started needs one");
        const next = events[at + 1];
        const servers = next?.type === "server_status" ? next.servers : [];
        if (next?.type === "server_status") at += 1;
        lines.push({ ...claude.init(), session_id: event.threadId, model: event.model, mcp_servers: servers });
        break;
      }
      case "output":
        if (event.schemaConstrained === true) refuse("claude", turn, at, "Claude constrains only the answer, never a message of text (EO-199)");
        message += 1;
        lines.push(claude.text(event.text, `msg_${String(message)}`));
        break;
      case "usage": {
        const next = events[at + 1];
        if (next?.type !== "result") refuse("claude", turn, at, "Claude reports usage only on its result, so a usage needs the result after it");
        if (event.scope !== "session") refuse("claude", turn, at, "Claude reports a session's usage");
        if (event.costMicrocents === undefined) refuse("claude", turn, at, "a Claude result always names its cost (costMicrocents)");
        at += 1;
        lines.push({
          ...claude.result(next.data, event.costMicrocents / 100_000_000),
          num_turns: event.turns ?? 1,
          usage: { input_tokens: event.tokensIn, output_tokens: event.tokensOut },
        });
        break;
      }
      case "result":
        refuse("claude", turn, at, "a Claude result always reports its usage, so a usage comes before it");
        break;
      default:
        refuse("claude", turn, at, `${event.type} has no fake Claude CLI line yet`);
    }
  }
  return lines;
}

function codexScript(turns: readonly (readonly AgentEvent[])[]): CodexScript {
  let thread: { id: string; model: string | undefined } | null = null;
  const played: CodexEntry[][] = [];
  turns.forEach((events, turn) => {
    const entries: CodexEntry[] = [codex.turnStarted()];
    let message = 0;
    let last: string | null = null;
    events.forEach((event, at) => {
      switch (event.type) {
        case "thread_started":
          if (thread === null) thread = { id: event.threadId, model: event.model };
          else if (thread.id !== event.threadId || thread.model !== event.model) refuse("codex", turn, at, "every turn of a fake app-server is on one thread and model");
          break;
        case "output":
          if (event.schemaConstrained !== true) refuse("codex", turn, at, "Codex constrains every message of a turn with a schema, and the round trip runs with one");
          message += 1;
          last = event.text;
          entries.push(codex.agentMessage(event.text, `msg-${String(message)}`));
          break;
        case "usage":
          if (event.scope !== "turn") refuse("codex", turn, at, "Codex reports a turn's usage");
          if ((event.cacheReadTokens ?? 0) !== 0 || (event.cacheWriteTokens ?? 0) !== 0) refuse("codex", turn, at, "the fake app-server's usage caches nothing");
          entries.push(codex.tokenUsage(event.tokensIn, event.tokensOut));
          break;
        case "result": {
          let said: unknown;
          try {
            said = last === null ? undefined : (JSON.parse(last) as unknown);
          } catch {
            said = undefined;
          }
          if (JSON.stringify(said) !== JSON.stringify(event.data)) refuse("codex", turn, at, "a Codex result is its last message read as JSON, so that message must say it");
          break;
        }
        default:
          refuse("codex", turn, at, `${event.type} has no fake Codex app-server notification yet`);
      }
    });
    entries.push(codex.turnCompleted());
    played.push(entries);
  });
  const opened = thread as { id: string; model: string | undefined } | null;
  return { ...(opened === null ? {} : { threadId: opened.id }), turns: played, ...(opened?.model === undefined ? {} : { model: opened.model }) };
}
