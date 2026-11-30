import type { ClaudeLine, CodexEntry } from "./format.js";

/**
 * What the stepped fake CLIs say, in their own wire shapes: stream-json for Claude
 * (testing/fakeClaudeCli.mjs) and app-server notifications for Codex
 * (testing/fakeCodexAppServer.mjs). Each builder is one released line.
 *
 * No value imports, for format.ts's reason: scripts/scenarios.mjs loads scenarios under Node's
 * type stripping.
 */
export const claude = {
  /** The turn's `system/init`, which is where EO learns the session it resumes. */
  init(): ClaudeLine {
    return {
      type: "system",
      subtype: "init",
      session_id: "$SESSION",
      cwd: ".",
      tools: ["Read"],
      mcp_servers: [{ name: "eo", status: "connected" }],
      model: "default",
      permissionMode: "bypassPermissions",
      slash_commands: [],
      apiKeySource: "none",
      output_style: "default",
      uuid: "00000000-0000-7000-8000-0000000000c1",
    };
  },
  /** One assistant message of text. */
  text(text: string, id = "msg_1"): ClaudeLine {
    return {
      type: "assistant",
      message: { id, type: "message", role: "assistant", model: "default", content: [{ type: "text", text }], stop_reason: null, usage: { input_tokens: 10, output_tokens: 5 } },
      parent_tool_use_id: null,
      session_id: "$SESSION",
      uuid: "00000000-0000-7000-8000-0000000000c2",
    };
  },
  /** The turn's result, carrying the action's structured output. */
  result(structured: unknown, costUsd = 0.01): ClaudeLine {
    return {
      type: "result",
      subtype: "success",
      is_error: false,
      duration_ms: 1200,
      duration_api_ms: 1000,
      num_turns: 1,
      result: JSON.stringify(structured),
      structured_output: structured,
      stop_reason: "end_turn",
      session_id: "$SESSION",
      total_cost_usd: costUsd,
      usage: { input_tokens: 100, output_tokens: 20 },
      modelUsage: {},
      permission_denials: [],
      uuid: "00000000-0000-7000-8000-0000000000c3",
    };
  },
  /** A tool call on EO's `eo` MCP server, made for real by the fake, and its answer. */
  eo(tool: string, args: Record<string, unknown>): ClaudeLine {
    return { $eo: { tool, arguments: args } };
  },
  /** The process ends here with `code`. */
  exit(code: number, stderr?: string): ClaudeLine {
    return { $exit: code, ...(stderr === undefined ? {} : { stderr }) };
  },
};

/** App-server notifications, as `note` in testing/fakeCodexAppServer.ts builds them, on the turn being played. */
export const codex = {
  turnStarted(): CodexEntry {
    return { method: "turn/started", params: { threadId: "$THREAD", turn: { id: "$TURN", rootTurnId: "$TURN", items: [], status: "inProgress", error: null } } };
  },
  agentMessage(text: string, id = "msg-1"): CodexEntry {
    return {
      method: "item/completed",
      params: { item: { type: "agentMessage", id, text, phase: "final_answer", memoryCitation: null, delivery: null, questions: null }, threadId: "$THREAD", turnId: "$TURN", completedAtMs: 0 },
    };
  },
  tokenUsage(input: number, output: number): CodexEntry {
    const breakdown = { totalTokens: input + output, inputTokens: input, cachedInputTokens: 0, cacheWriteInputTokens: 0, outputTokens: output, reasoningOutputTokens: 0 };
    return { method: "thread/tokenUsage/updated", params: { threadId: "$THREAD", turnId: "$TURN", tokenUsage: { total: breakdown, last: breakdown, modelContextWindow: 258_400 } } };
  },
  turnCompleted(status: "completed" | "failed" | "interrupted" = "completed"): CodexEntry {
    return {
      method: "turn/completed",
      params: { threadId: "$THREAD", turn: { id: "$TURN", rootTurnId: "$TURN", items: [], status, error: null, startedAt: 0, completedAt: 0, durationMs: 0 } },
    };
  },
  exit(code: number, stderr?: string): CodexEntry {
    return { exit: code, ...(stderr === undefined ? {} : { stderr }) };
  },
};
