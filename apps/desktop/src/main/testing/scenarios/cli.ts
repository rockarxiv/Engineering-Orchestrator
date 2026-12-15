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
  /**
   * The turn's `system/init`, which is where EO learns the session it resumes. `servers`: the MCP
   * servers it reports connected (the System agent's turns are given `eo_admin` too, and EO
   * says on the item when a server it gave never reported).
   */
  init(servers: string[] = ["eo"]): ClaudeLine {
    return {
      type: "system",
      subtype: "init",
      session_id: "$SESSION",
      cwd: ".",
      tools: ["Read"],
      mcp_servers: servers.map((name) => ({ name, status: "connected" })),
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
  /**
   * One streaming event of the Messages API, as the CLI passes it on when EO asked for its words as
   * they are written (`includePartialMessages`): `message_start`, a text block's
   * `content_block_start`, its `text_delta`s and its `content_block_stop`.
   */
  stream(event: Record<string, unknown>): ClaudeLine {
    return { type: "stream_event", event, parent_tool_use_id: null, session_id: "$SESSION", uuid: "00000000-0000-7000-8000-0000000000c8" };
  },
  messageStart(id = "msg_1"): ClaudeLine {
    return claude.stream({ type: "message_start", message: { id, type: "message", role: "assistant", model: "default", content: [], stop_reason: null, usage: { input_tokens: 10, output_tokens: 0 } } });
  },
  textBlockStart(index = 0): ClaudeLine {
    return claude.stream({ type: "content_block_start", index, content_block: { type: "text", text: "" } });
  },
  textDelta(text: string, index = 0): ClaudeLine {
    return claude.stream({ type: "content_block_delta", index, delta: { type: "text_delta", text } });
  },
  blockStop(index = 0): ClaudeLine {
    return claude.stream({ type: "content_block_stop", index });
  },
  /** The next message the CLI predicts the person will send (EO-807), after the turn's result: see `ClaudeTurn.lingers`. */
  suggestion(text: string): ClaudeLine {
    return { type: "prompt_suggestion", suggestion: text, session_id: "$SESSION", uuid: "00000000-0000-7000-8000-0000000000c9" };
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
  /**
   * The CLI's reading of a plan window (`rate_limit_event`): `rejected` is the backend refusing to
   * answer until `resetsAt` (seconds since the epoch), as Claude CLI reports a full five-hour
   * window (EO-172, EO-798).
   */
  rateLimit(status: "allowed" | "rejected", resetsAt: number, utilization = status === "rejected" ? 1 : 0.25): ClaudeLine {
    return {
      type: "rate_limit_event",
      rate_limit_info: { status, resetsAt, rateLimitType: "five_hour", utilization },
      session_id: "$SESSION",
      uuid: "00000000-0000-7000-8000-0000000000c7",
    };
  },
  /** A tool call on EO's `eo` MCP server, made for real by the fake, and its answer. */
  eo(tool: string, args: Record<string, unknown>): ClaudeLine {
    return { $eo: { tool, arguments: args } };
  },
  /**
   * A tool call on another stdio server EO put in `--mcp-config` (`repo`, the repository index a
   * checkout lends the run), made for real by the fake as `eo`'s are, and its answer.
   */
  tool(server: string, tool: string, args: Record<string, unknown>): ClaudeLine {
    return { $eo: { server, tool, arguments: args } };
  },
  /** The process ends here with `code`. */
  exit(code: number, stderr?: string): ClaudeLine {
    return { $exit: code, ...(stderr === undefined ? {} : { stderr }) };
  },
  /**
   * What Claude CLI 2.1.329 says when its OAuth session expired and could not be refreshed: the
   * synthetic assistant message and the error result, as recorded in
   * `providers/__fixtures__/claude-0.3.329-auth-errors.json` (EO-797), on this session.
   */
  signedOutMidRun(): ClaudeLine[] {
    const said = "Failed to authenticate: OAuth session expired and could not be refreshed";
    const usage = { input_tokens: 0, output_tokens: 0, cache_creation_input_tokens: 0, cache_read_input_tokens: 0 };
    return [
      {
        type: "assistant",
        message: { id: "msg_auth", model: "<synthetic>", role: "assistant", stop_reason: "stop_sequence", stop_sequence: "", type: "message", usage, content: [{ type: "text", text: said }] },
        parent_tool_use_id: null,
        session_id: "$SESSION",
        uuid: "00000000-0000-7000-8000-0000000000c5",
        error: "authentication_failed",
        is_api_error_message: true,
      },
      {
        type: "result",
        subtype: "success",
        is_error: true,
        duration_ms: 316,
        duration_api_ms: 0,
        num_turns: 1,
        result: said,
        stop_reason: "stop_sequence",
        terminal_reason: "api_error",
        api_error_status: null,
        session_id: "$SESSION",
        total_cost_usd: 0,
        usage,
        modelUsage: {},
        permission_denials: [],
        uuid: "00000000-0000-7000-8000-0000000000c6",
      },
    ];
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
