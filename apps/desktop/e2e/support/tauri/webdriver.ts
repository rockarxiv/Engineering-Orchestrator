/**
 * The few W3C WebDriver endpoints the Linux target needs, as plain `fetch`
 * calls: no client library, as `apps/shell/e2e/smoke.mjs` does it.
 */

/** How WebDriver marks an element in what a script returns (W3C, "Elements"). */
export const ELEMENT_KEY = "element-6066-11e4-a23c-4f6c50ab0f0e";

export type ElementReference = { [ELEMENT_KEY]: string };

/** A WebDriver error, with the code the remote end gave it (`no such element`, `javascript error`, …). */
export class WebDriverError extends Error {
  constructor(
    readonly code: string,
    message: string,
  ) {
    super(message);
    this.name = "WebDriverError";
  }
}

export type PointerAction =
  | { type: "pointerMove"; x: number; y: number; duration?: number; origin?: "viewport" | "pointer" }
  | { type: "pointerDown"; button: number }
  | { type: "pointerUp"; button: number }
  | { type: "pause"; duration: number };

export type WheelAction = { type: "scroll"; x: number; y: number; deltaX: number; deltaY: number; duration?: number };

export class WebDriverSession {
  private constructor(
    private readonly base: string,
    readonly id: string,
  ) {}

  /** Opens a session on the remote end at `base` with these capabilities. */
  static async open(base: string, capabilities: Record<string, unknown>): Promise<WebDriverSession> {
    const created = (await request(base, "POST", "/session", { capabilities: { alwaysMatch: capabilities } })) as { sessionId?: unknown };
    if (typeof created.sessionId !== "string") throw new WebDriverError("session not created", `no session id in ${JSON.stringify(created)}`);
    return new WebDriverSession(base, created.sessionId);
  }

  private call(method: string, path: string, body?: unknown): Promise<unknown> {
    return request(this.base, method, `/session/${this.id}${path}`, body);
  }

  timeouts(timeouts: { script?: number; pageLoad?: number; implicit?: number }): Promise<unknown> {
    return this.call("POST", "/timeouts", timeouts);
  }

  /** Runs `script` as a function body with `args`, and answers what it returns. */
  execute(script: string, args: unknown[] = []): Promise<unknown> {
    return this.call("POST", "/execute/sync", { script, args });
  }

  /** As `execute`, answered when the script calls its last argument. */
  executeAsync(script: string, args: unknown[] = []): Promise<unknown> {
    return this.call("POST", "/execute/async", { script, args });
  }

  refresh(): Promise<unknown> {
    return this.call("POST", "/refresh", {});
  }

  url(): Promise<unknown> {
    return this.call("GET", "/url");
  }

  title(): Promise<unknown> {
    return this.call("GET", "/title");
  }

  windowRect(): Promise<unknown> {
    return this.call("GET", "/window/rect");
  }

  setWindowRect(rect: { width?: number; height?: number; x?: number; y?: number }): Promise<unknown> {
    return this.call("POST", "/window/rect", rect);
  }

  pointer(actions: PointerAction[]): Promise<unknown> {
    return this.call("POST", "/actions", { actions: [{ type: "pointer", id: "mouse", parameters: { pointerType: "mouse" }, actions }] });
  }

  keys(actions: { type: "keyDown" | "keyUp"; value: string }[]): Promise<unknown> {
    return this.call("POST", "/actions", { actions: [{ type: "key", id: "keyboard", actions }] });
  }

  wheel(actions: WheelAction[]): Promise<unknown> {
    return this.call("POST", "/actions", { actions: [{ type: "wheel", id: "wheel", actions }] });
  }

  releaseActions(): Promise<unknown> {
    return this.call("DELETE", "/actions");
  }

  close(): Promise<unknown> {
    return request(this.base, "DELETE", `/session/${this.id}`);
  }
}

/** Whether the remote end at `base` answers its status. */
export async function ready(base: string): Promise<boolean> {
  try {
    const response = await fetch(`${base}/status`);
    return response.ok;
  } catch {
    return false;
  }
}

async function request(base: string, method: string, path: string, body?: unknown): Promise<unknown> {
  const response = await fetch(`${base}${path}`, {
    method,
    headers: { "content-type": "application/json; charset=utf-8" },
    ...(body === undefined ? {} : { body: JSON.stringify(body) }),
  });
  const text = await response.text();
  let json: { value?: unknown } = {};
  try {
    json = JSON.parse(text) as { value?: unknown };
  } catch {
    // An empty or non-JSON body: the status says what happened.
  }
  if (!response.ok) {
    const value = json.value as { error?: unknown; message?: unknown } | undefined;
    const code = typeof value?.error === "string" ? value.error : `HTTP ${response.status}`;
    const message = typeof value?.message === "string" ? value.message : text;
    throw new WebDriverError(code, `${method} ${path}: ${code}: ${message}`);
  }
  return json.value ?? null;
}
