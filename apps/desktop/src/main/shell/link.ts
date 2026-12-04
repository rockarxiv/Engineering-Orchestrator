import { createInterface } from "node:readline";
import type { Readable, Writable } from "node:stream";

/**
 * The backend's end of the shell link (apps/shell/LINK.md): JSON lines on stdin and stdout
 * between the Tauri shell and this process.
 *
 * Kept free of everything else so it can be driven in a test by two streams, and so
 * platform/shell.ts reads as what each Platform method does rather than how lines move.
 */
export interface ShellHello {
  t: "hello";
  userDataPath: string;
  version: string;
  isPackaged: boolean;
  resourcesPath: string | null;
  platform: string;
  keychain: {
    scheme: "linux" | "darwin" | "win32";
    v10: string | null;
    v11: string | null;
    backend: string;
    available: boolean;
  };
  window: ShellState;
  /**
   * The subsystems Rust owns this launch (rust/CORE.md, rule 1), decided by the shell. Absent
   * from a shell older than the core, which owns nothing.
   */
  rustOwns?: string[];
}

export interface ShellState {
  fullScreen: boolean;
  canvas: boolean;
  online: boolean;
  mainWindow?: boolean;
}

export interface ShellInvoke {
  id: number;
  window: string;
  channel: string;
  /** Absent when the renderer passed `undefined`. */
  payload?: unknown;
}

export type ShellEvent =
  | { name: "closeRequested"; id: number; kind: "window" | "quit" }
  | { name: "wake" }
  | ({ name: "state" } & ShellState)
  | { name: "notificationClicked"; id: number }
  /** `heard`: the newest comment the core had been told of when it pushed (LINK.md, S13b). */
  | { name: "pushed"; channel: string; payload: unknown; heard?: string }
  | { name: "effect"; effect: unknown };

export interface ShellLink {
  /** The shell's first line. */
  hello: Promise<ShellHello>;
  /** Every contract call a window makes; the answer is written back as its `result`. */
  onInvoke(handler: (invoke: ShellInvoke) => Promise<unknown>): void;
  onEvent(listener: (event: ShellEvent) => void): void;
  /**
   * A question a handler answered in Rust asks of this backend; the answer is written back as
   * `answered` — at once, or when the promise a handler returns settles.
   */
  onAsk(handler: (question: string, args: unknown) => unknown): void;
  /** A Platform method the shell performs; resolves with its reply. */
  call(method: string, args?: Record<string, unknown>): Promise<unknown>;
  push(wireChannel: string, payload: unknown): void;
  /**
   * What a write this backend made caused (ipc/shellEffects.ts, `ShellEffect`), for the Rust
   * core's subscribers to hear as this backend's own listeners did.
   */
  effect(effect: unknown): void;
  ready(): void;
  decided(id: number, prevented: boolean): void;
  /** Resolves when the shell closes the link (stdin ends). */
  closed: Promise<void>;
}

export function createShellLink(input: Readable, output: Writable): ShellLink {
  let helloResolve: (hello: ShellHello) => void = () => {};
  let helloReject: (error: Error) => void = () => {};
  const hello = new Promise<ShellHello>((resolve, reject) => {
    helloResolve = resolve;
    helloReject = reject;
  });
  hello.catch(() => undefined);
  let invokeHandler: ((invoke: ShellInvoke) => Promise<unknown>) | null = null;
  let askHandler: ((question: string, args: unknown) => unknown) | null = null;
  const early: ShellInvoke[] = [];
  const eventListeners: ((event: ShellEvent) => void)[] = [];
  const replies = new Map<number, { resolve: (value: unknown) => void; reject: (error: Error) => void }>();
  let nextCall = 0;
  let open = true;

  const write = (line: Record<string, unknown>): void => {
    if (!open) return;
    output.write(JSON.stringify(line) + "\n");
  };

  const answer = (invoke: ShellInvoke, handler: (invoke: ShellInvoke) => Promise<unknown>): void => {
    void handler(invoke).then(
      (result) => write({ t: "result", id: invoke.id, result }),
      (error: unknown) => write({ t: "result", id: invoke.id, result: { ok: false, error: { message: error instanceof Error ? error.message : String(error) } } }),
    );
  };

  let closedResolve: () => void = () => {};
  const closed = new Promise<void>((resolve) => (closedResolve = resolve));

  const lines = createInterface({ input });
  lines.on("line", (text) => {
    if (text.trim() === "") return;
    let message: Record<string, unknown>;
    try {
      message = JSON.parse(text) as Record<string, unknown>;
    } catch {
      console.error(`[eo] the shell wrote a line that is not JSON: ${text.slice(0, 200)}`);
      return;
    }
    switch (message.t) {
      case "hello":
        helloResolve(message as unknown as ShellHello);
        break;
      case "invoke": {
        const invoke: ShellInvoke = {
          id: message.id as number,
          window: String(message.window ?? "main"),
          channel: String(message.channel),
          ...("payload" in message ? { payload: message.payload } : {}),
        };
        if (invokeHandler) answer(invoke, invokeHandler);
        else early.push(invoke);
        break;
      }
      case "ask": {
        // Answered from what this process holds: the questions are about its memory (whether it
        // is linked to a record), which is why the shell asks rather than knows — or, for the
        // developer pack's answers, about what only the pack can work out, which may wait on a
        // forge. A plain answer is written at once, so those keep their order; one that is a
        // promise is written when it settles.
        const id = message.id;
        const answered = (value: unknown): void => write({ t: "answered", id, value: value ?? null });
        const failed = (thrown: unknown): void => write({ t: "answered", id, error: thrown instanceof Error ? thrown.message : String(thrown) });
        if (askHandler === null) {
          failed(new Error("the backend is not serving yet"));
          break;
        }
        let value: unknown;
        try {
          value = askHandler(String(message.question), message.args ?? null);
        } catch (thrown) {
          failed(thrown);
          break;
        }
        if (value instanceof Promise) void value.then(answered, failed);
        else answered(value);
        break;
      }
      case "reply": {
        const pending = replies.get(message.id as number);
        replies.delete(message.id as number);
        if ("error" in message) pending?.reject(new Error(String(message.error)));
        else pending?.resolve(message.value ?? null);
        break;
      }
      case "event": {
        const event = Object.fromEntries(Object.entries(message).filter(([key]) => key !== "t"));
        for (const listener of eventListeners) listener(event as unknown as ShellEvent);
        break;
      }
      default:
        console.error(`[eo] the shell sent a line of an unknown kind: ${String(message.t)}`);
    }
  });
  lines.on("close", () => {
    open = false;
    helloReject(new Error("The shell closed the link before it said hello."));
    for (const pending of replies.values()) pending.reject(new Error("The shell closed the link."));
    replies.clear();
    closedResolve();
  });
  output.on("error", () => {
    open = false;
  });

  return {
    hello,
    onInvoke(handler) {
      invokeHandler = handler;
      for (const invoke of early.splice(0)) answer(invoke, handler);
    },
    onEvent(listener) {
      eventListeners.push(listener);
    },
    onAsk(handler) {
      askHandler = handler;
    },
    call(method, args = {}) {
      if (!open) return Promise.reject(new Error("The shell has closed the link."));
      const id = nextCall++;
      return new Promise((resolve, reject) => {
        replies.set(id, { resolve, reject });
        write({ t: "call", id, method, args });
      });
    },
    push(wireChannel, payload) {
      write({ t: "push", channel: wireChannel, payload });
    },
    effect(effect) {
      write({ t: "effect", effect });
    },
    ready() {
      write({ t: "ready" });
    },
    decided(id, prevented) {
      write({ t: "decided", id, prevented });
    },
    closed,
  };
}
