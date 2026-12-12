import { keyActions } from "./environment.js";
import { withEngine, type ClickAnswer, type EngineApi, type Probe, type Step, type TextMatch } from "./inPage.js";
import type { WebDriverSession } from "./webdriver.js";

/**
 * The part of Playwright's `Page` and `Locator` the routed specs use, over
 * WebDriver (rust/W8.md E1): what Linux's Tauri target hands a spec as its
 * `window`. Each method behaves as Playwright's does where a spec can tell —
 * locators resolve lazily and strictly, actions wait for their element to
 * be there, visible and enabled, and a click lands on the element's centre
 * through WebDriver's pointer, so the page sees the pointer events a person
 * makes — and a method a spec reaches that is not here is a TypeError
 * naming it, never a silent no-op.
 */

/**
 * How long an action waits for its element. Playwright's waits until the
 * test's own timeout; this is shorter, so a wait that will not end fails
 * naming the locator rather than as a bare "Test timeout exceeded".
 */
const ACTION_TIMEOUT = 15_000;
/** Playwright's default `expect` timeout. */
export const EXPECT_TIMEOUT = 5_000;

const sleep = (ms: number) => new Promise<void>((done) => setTimeout(done, ms));

type NameOption = string | RegExp;

export interface RoleOptions {
  name?: NameOption;
  exact?: boolean;
  level?: number;
  includeHidden?: boolean;
  checked?: boolean;
  pressed?: boolean;
  expanded?: boolean;
  selected?: boolean;
  disabled?: boolean;
}

export interface FilterOptions {
  hasText?: string | RegExp;
  hasNotText?: string | RegExp;
  has?: TauriLocator;
  hasNot?: TauriLocator;
  visible?: boolean;
}

function textMatch(value: string | RegExp, exact: boolean | undefined): TextMatch {
  return typeof value === "string" ? { kind: "string", value, exact: exact === true } : { kind: "regex", source: value.source, flags: value.flags };
}

/** How an `undefined` crosses WebDriver's JSON, which has none: the contract tells it from `null`. */
const UNDEFINED = "__eoE2EUndefined__";

/** An argument for a page script, every `undefined` in it marked (Playwright keeps them). */
export function encodeArgument(value: unknown): unknown {
  if (value === undefined) return { [UNDEFINED]: true };
  if (Array.isArray(value)) return value.map(encodeArgument);
  if (value !== null && typeof value === "object" && Object.getPrototypeOf(value) === Object.prototype) {
    return Object.fromEntries(Object.entries(value).map(([key, inner]) => [key, encodeArgument(inner)]));
  }
  return value;
}

/** The page's half of `encodeArgument`, as script source. */
const DECODE = `const decode = (value) => {
  if (Array.isArray(value)) return value.map(decode);
  if (value !== null && typeof value === "object") {
    if (value["${UNDEFINED}"] === true && Object.keys(value).length === 1) return undefined;
    return Object.fromEntries(Object.entries(value).map(([key, inner]) => [key, decode(inner)]));
  }
  return value;
};`;

function show(value: string | RegExp): string {
  return typeof value === "string" ? JSON.stringify(value) : String(value);
}

/** An error waiting cannot cure: it ends a wait at once rather than at its timeout. */
class FinalError extends Error {}

/** A page script's own error, said once: the engine's or the spec's function threw. */
class PageScriptError extends FinalError {}

/** More than one element where an action or an assertion needs one, as Playwright's strict mode. */
export class StrictModeViolation extends FinalError {}

export class TauriPage {
  readonly keyboard: TauriKeyboard;
  readonly mouse: TauriMouse;
  /** The page itself as the root of every locator. */
  private readonly root: TauriLocator;

  constructor(readonly session: WebDriverSession) {
    this.keyboard = new TauriKeyboard(this);
    this.mouse = new TauriMouse(this);
    this.root = new TauriLocator(this, [], "page");
  }

  /** Runs `body` with the engine in scope as `eo`. */
  async run<T>(body: string, args: unknown[] = []): Promise<T> {
    return (await this.session.execute(withEngine(body), args)) as T;
  }

  /** As `run`, for a body that answers by calling `done`. */
  async runAsync<T>(body: string, args: unknown[] = []): Promise<T> {
    return (await this.session.executeAsync(withEngine(`const done = arguments[arguments.length - 1];\n${body}`), args)) as T;
  }

  /** Asks the engine `method` about `chain`. */
  ask<K extends keyof EngineApi>(method: K, chain: Step[], ...rest: unknown[]): Promise<ReturnType<EngineApi[K]>> {
    return this.run(`return eo[${JSON.stringify(method)}](...arguments);`, [chain, ...rest]);
  }

  getByRole(role: string, options?: RoleOptions): TauriLocator {
    return this.root.getByRole(role, options);
  }

  getByText(text: string | RegExp, options?: { exact?: boolean }): TauriLocator {
    return this.root.getByText(text, options);
  }

  getByLabel(text: string | RegExp, options?: { exact?: boolean }): TauriLocator {
    return this.root.getByLabel(text, options);
  }

  getByPlaceholder(text: string | RegExp, options?: { exact?: boolean }): TauriLocator {
    return this.root.getByPlaceholder(text, options);
  }

  getByTitle(text: string | RegExp, options?: { exact?: boolean }): TauriLocator {
    return this.root.getByTitle(text, options);
  }

  getByTestId(id: string): TauriLocator {
    return this.root.getByTestId(id);
  }

  locator(selector: string, options?: FilterOptions): TauriLocator {
    return this.root.locator(selector, options);
  }

  /**
   * `page.evaluate`: the function's source runs in the page with its
   * argument, and what it returns (or resolves to) comes back as JSON.
   */
  async evaluate<R, A>(fn: string | ((arg: A) => R | Promise<R>), arg?: A): Promise<R> {
    const source = typeof fn === "string" ? `() => (${fn})` : fn.toString();
    const answer = await this.runAsync<{ ok: boolean; value?: R; error?: string }>(
      `${DECODE}
       const fn = (${source});
       const arg = decode(arguments[0]);
       Promise.resolve().then(() => fn(arg)).then((value) => done({ ok: true, value }), (error) => done({ ok: false, error: String(error && error.stack || error) }));`,
      [encodeArgument(arg)],
    );
    if (!answer.ok) throw new PageScriptError(`page.evaluate threw: ${answer.error ?? "unknown"}`);
    return answer.value as R;
  }

  /** Reloads the page and waits for the renderer to draw again. */
  async reload(): Promise<null> {
    await this.session.refresh();
    await this.waitForRenderer();
    return null;
  }

  async waitForLoadState(state: "load" | "domcontentloaded" | "networkidle" = "load", options?: { timeout?: number }): Promise<void> {
    const wanted = state === "domcontentloaded" ? ["interactive", "complete"] : ["complete"];
    await until(`the page's ${state}`, options?.timeout ?? ACTION_TIMEOUT, async () => wanted.includes(await this.run<string>("return document.readyState")));
  }

  /** The renderer drawn into `#root`: what a launch and a reload wait for. */
  async waitForRenderer(timeout = 60_000): Promise<void> {
    await until("the renderer to draw", timeout, () =>
      this.run<boolean>("return document.readyState === 'complete' && (document.getElementById('root')?.childElementCount ?? 0) > 0"),
    );
  }

  async waitForTimeout(ms: number): Promise<void> {
    await sleep(ms);
  }

  async title(): Promise<string> {
    return String(await this.session.title());
  }

  /**
   * The page's size, made by resizing the real window until its viewport is
   * `width` × `height`: the shell's main window has no frame on Linux, but a
   * window manager may still add one, so the difference is measured rather
   * than assumed.
   */
  async setViewportSize(size: { width: number; height: number }): Promise<void> {
    for (let attempt = 0; attempt < 5; attempt += 1) {
      const inner = await this.run<{ width: number; height: number }>("return { width: window.innerWidth, height: window.innerHeight }");
      if (inner.width === size.width && inner.height === size.height) return;
      const outer = (await this.session.windowRect()) as { width: number; height: number };
      await this.session.setWindowRect({ width: outer.width + size.width - inner.width, height: outer.height + size.height - inner.height });
      await sleep(250);
    }
    const reached = await this.run<{ width: number; height: number }>("return { width: window.innerWidth, height: window.innerHeight }");
    if (reached.width !== size.width || reached.height !== size.height) {
      throw new Error(`setViewportSize(${size.width}×${size.height}) reached ${reached.width}×${reached.height}`);
    }
  }

  async viewportSize(): Promise<{ width: number; height: number }> {
    return this.run<{ width: number; height: number }>("return { width: window.innerWidth, height: window.innerHeight }");
  }

  /** The focused element's keys, as WebDriver's key actions. */
  async pressKeys(press: string): Promise<void> {
    await this.session.keys(keyActions(press));
  }
}

export class TauriKeyboard {
  constructor(private readonly page: TauriPage) {}

  async press(key: string): Promise<void> {
    await this.page.pressKeys(key);
  }

  async type(text: string): Promise<void> {
    await this.page.session.keys([...text].flatMap((character) => [
      { type: "keyDown" as const, value: character },
      { type: "keyUp" as const, value: character },
    ]));
  }

  async insertText(text: string): Promise<void> {
    await this.page.run("document.execCommand('insertText', false, arguments[0])", [text]);
  }
}

export class TauriMouse {
  private x = 0;
  private y = 0;

  constructor(private readonly page: TauriPage) {}

  async move(x: number, y: number): Promise<void> {
    this.x = Math.round(x);
    this.y = Math.round(y);
    await this.page.session.pointer([{ type: "pointerMove", x: this.x, y: this.y, origin: "viewport" }]);
  }

  async click(x: number, y: number, options?: { clickCount?: number }): Promise<void> {
    this.x = Math.round(x);
    this.y = Math.round(y);
    const presses = Array.from({ length: options?.clickCount ?? 1 }, () => [
      { type: "pointerDown" as const, button: 0 },
      { type: "pointerUp" as const, button: 0 },
    ]).flat();
    await this.page.session.pointer([{ type: "pointerMove", x: this.x, y: this.y, origin: "viewport" }, ...presses]);
  }

  async down(): Promise<void> {
    await this.page.session.pointer([{ type: "pointerMove", x: this.x, y: this.y, origin: "viewport" }, { type: "pointerDown", button: 0 }]);
  }

  async up(): Promise<void> {
    await this.page.session.pointer([{ type: "pointerMove", x: this.x, y: this.y, origin: "viewport" }, { type: "pointerUp", button: 0 }]);
  }

  /** A wheel turned where the pointer is, as WebDriver's wheel input source. */
  async wheel(deltaX: number, deltaY: number): Promise<void> {
    await this.page.session.wheel([{ type: "scroll", x: this.x, y: this.y, deltaX: Math.round(deltaX), deltaY: Math.round(deltaY) }]);
  }
}

/**
 * Polls `test` until it answers something truthy, or throws naming `what`
 * and the last thing it saw. A page script's own error ends it at once.
 */
async function until<T>(what: string, timeout: number, test: () => Promise<T | false | null | undefined>): Promise<T> {
  const started = Date.now();
  let last: unknown;
  for (;;) {
    try {
      const value = await test();
      if (value !== false && value !== null && value !== undefined) return value;
      last = value;
    } catch (error) {
      if (error instanceof FinalError) throw error;
      last = error;
    }
    if (Date.now() - started > timeout) {
      const seen = last instanceof Error ? last.message : JSON.stringify(last);
      throw new Error(`timed out after ${timeout}ms waiting for ${what} (last: ${seen})`);
    }
    await sleep(100);
  }
}

export class TauriLocator {
  constructor(
    readonly page: TauriPage,
    readonly chain: Step[],
    readonly description: string,
  ) {}

  private then_(step: Step, description: string): TauriLocator {
    return new TauriLocator(this.page, [...this.chain, step], this.chain.length === 0 ? description : `${this.description}.${description}`);
  }

  getByRole(role: string, options: RoleOptions = {}): TauriLocator {
    const { name, exact, ...states } = options;
    const step: Step = { kind: "role", role, ...states, ...(name === undefined ? {} : { name: textMatch(name, exact) }) };
    const shown = name === undefined ? "" : `, { name: ${show(name)}${exact === true ? ", exact: true" : ""} }`;
    return this.then_(step, `getByRole(${JSON.stringify(role)}${shown})`);
  }

  getByText(text: string | RegExp, options?: { exact?: boolean }): TauriLocator {
    return this.then_({ kind: "text", text: textMatch(text, options?.exact) }, `getByText(${show(text)})`);
  }

  getByLabel(text: string | RegExp, options?: { exact?: boolean }): TauriLocator {
    return this.then_({ kind: "label", text: textMatch(text, options?.exact) }, `getByLabel(${show(text)})`);
  }

  getByPlaceholder(text: string | RegExp, options?: { exact?: boolean }): TauriLocator {
    return this.then_({ kind: "placeholder", text: textMatch(text, options?.exact) }, `getByPlaceholder(${show(text)})`);
  }

  getByTitle(text: string | RegExp, options?: { exact?: boolean }): TauriLocator {
    return this.then_({ kind: "title", text: textMatch(text, options?.exact) }, `getByTitle(${show(text)})`);
  }

  getByTestId(id: string): TauriLocator {
    return this.then_({ kind: "testId", id }, `getByTestId(${JSON.stringify(id)})`);
  }

  locator(selector: string | TauriLocator, options?: FilterOptions): TauriLocator {
    const located =
      typeof selector === "string"
        ? this.then_({ kind: "css", selector }, `locator(${JSON.stringify(selector)})`)
        : new TauriLocator(this.page, [...this.chain, ...selector.chain], `${this.description}.locator(${selector.description})`);
    return options === undefined ? located : located.filter(options);
  }

  filter(options: FilterOptions): TauriLocator {
    const step: Step = {
      kind: "filter",
      ...(options.hasText === undefined ? {} : { hasText: textMatch(options.hasText, false) }),
      ...(options.hasNotText === undefined ? {} : { hasNotText: textMatch(options.hasNotText, false) }),
      ...(options.has === undefined ? {} : { has: options.has.chain }),
      ...(options.hasNot === undefined ? {} : { hasNot: options.hasNot.chain }),
      ...(options.visible === undefined ? {} : { visible: options.visible }),
    };
    const parts = [
      options.hasText === undefined ? null : `hasText: ${show(options.hasText)}`,
      options.hasNotText === undefined ? null : `hasNotText: ${show(options.hasNotText)}`,
      options.has === undefined ? null : `has: ${options.has.description}`,
      options.hasNot === undefined ? null : `hasNot: ${options.hasNot.description}`,
      options.visible === undefined ? null : `visible: ${options.visible}`,
    ].filter((part) => part !== null);
    return this.then_(step, `filter({ ${parts.join(", ")} })`);
  }

  first(): TauriLocator {
    return this.then_({ kind: "nth", index: 0 }, "first()");
  }

  last(): TauriLocator {
    return this.then_({ kind: "nth", index: -1 }, "last()");
  }

  nth(index: number): TauriLocator {
    return this.then_({ kind: "nth", index }, `nth(${index})`);
  }

  toString(): string {
    return this.description;
  }

  private strict(count: number): void {
    if (count > 1) throw new StrictModeViolation(`strict mode violation: ${this.description} resolved to ${count} elements`);
  }

  // ─── Actions ───

  /**
   * Clicks the one match once it is actionable, and again if the click
   * reached something else — the layout moved between the check and the
   * pointer's arrival, which the engine swallowed whole, or between the press
   * and the release, which sent the click to an ancestor (`clickVerdict`).
   * `position` is from the match's top left, as Playwright's is.
   */
  async click(options?: { timeout?: number; force?: boolean; clickCount?: number; position?: { x: number; y: number } }): Promise<void> {
    const force = options?.force === true;
    await until(`${this.description} to be clicked`, options?.timeout ?? ACTION_TIMEOUT, async () => {
      const point = await this.clickPoint(force, !force);
      const x = options?.position === undefined ? point.x : Math.round(point.left + options.position.x);
      const y = options?.position === undefined ? point.y : Math.round(point.top + options.position.y);
      await this.page.mouse.click(x, y, { clickCount: options?.clickCount ?? 1 });
      if (force) return true;
      // A click that reloaded the page, or closed the window, reached its match.
      const verdict = await this.page.run<string>("return eo.clickVerdict();").catch(() => "ok");
      if (verdict === "ok") return true;
      throw new Error(verdict);
    });
  }

  async dblclick(options?: { timeout?: number; force?: boolean }): Promise<void> {
    await this.click({ ...options, clickCount: 2 });
  }

  async hover(options?: { timeout?: number; force?: boolean }): Promise<void> {
    const point = await this.actionable("hover", options?.timeout, options?.force === true);
    await this.page.mouse.move(point.x, point.y);
  }

  /** Waits until a click on the one element would land on it, and says where. */
  private async actionable(action: string, timeout: number | undefined, force: boolean): Promise<{ x: number; y: number }> {
    return until(`${this.description} to be ready for ${action}`, timeout ?? ACTION_TIMEOUT, () => this.clickPoint(force, false));
  }

  /** Where a click on the one element lands, if it would land on it now; throws why not. */
  private async clickPoint(force: boolean, guard: boolean): Promise<{ x: number; y: number; left: number; top: number }> {
    const answer = await this.page.runAsync<ClickAnswer>("eo.clickPoint(arguments[0], arguments[1], arguments[2], done);", [
      this.chain,
      force,
      guard,
    ]);
    if (answer.ok) return answer;
    this.strict(answer.count);
    throw new Error(answer.reason);
  }

  async fill(value: string, options?: { timeout?: number }): Promise<void> {
    await until(`${this.description} to be fillable`, options?.timeout ?? ACTION_TIMEOUT, async () => {
      const answer = await this.page.ask("fill", this.chain, value);
      if (answer.ok) return true;
      this.strict(answer.count);
      throw new Error(answer.reason ?? "not fillable");
    });
  }

  async clear(options?: { timeout?: number }): Promise<void> {
    await this.fill("", options);
  }

  async focus(options?: { timeout?: number }): Promise<void> {
    await until(`${this.description} to be focusable`, options?.timeout ?? ACTION_TIMEOUT, async () => {
      const answer = await this.page.ask("focus", this.chain);
      if (answer.ok) return true;
      this.strict(answer.count);
      throw new Error(answer.reason ?? "not focusable");
    });
  }

  async press(key: string, options?: { timeout?: number }): Promise<void> {
    await this.focus(options);
    await this.page.pressKeys(key);
  }

  async pressSequentially(text: string, options?: { timeout?: number }): Promise<void> {
    await this.focus(options);
    await this.page.keyboard.type(text);
  }

  async type(text: string, options?: { timeout?: number }): Promise<void> {
    await this.pressSequentially(text, options);
  }

  async selectOption(values: string | string[], options?: { timeout?: number }): Promise<string[]> {
    const wanted = Array.isArray(values) ? values : [values];
    return until(`${this.description} to offer ${wanted.join(", ")}`, options?.timeout ?? ACTION_TIMEOUT, async () => {
      const answer = await this.page.ask("selectOption", this.chain, wanted);
      if (answer.ok) return answer.selected ?? [];
      this.strict(answer.count);
      throw new Error(answer.reason ?? "no such option");
    });
  }

  async scrollIntoViewIfNeeded(options?: { timeout?: number }): Promise<void> {
    await this.evaluate((element: Element) => element.scrollIntoView({ block: "center", inline: "center", behavior: "instant" }), undefined, options);
  }

  // ─── Reading ───

  async count(): Promise<number> {
    return this.page.ask("count", this.chain);
  }

  async all(): Promise<TauriLocator[]> {
    const count = await this.count();
    return Array.from({ length: count }, (_, index) => this.nth(index));
  }

  private async one(timeout: number | undefined): Promise<Probe> {
    return until(`${this.description}`, timeout ?? ACTION_TIMEOUT, async () => {
      const answer = await this.page.ask("probe", this.chain);
      this.strict(answer.count);
      return answer.first;
    });
  }

  async textContent(options?: { timeout?: number }): Promise<string> {
    return (await this.one(options?.timeout)).textContent;
  }

  async innerText(options?: { timeout?: number }): Promise<string> {
    return (await this.one(options?.timeout)).innerText;
  }

  async inputValue(options?: { timeout?: number }): Promise<string> {
    const value = (await this.one(options?.timeout)).value;
    if (value === null) throw new Error(`${this.description} is not an <input>, <textarea> or <select>`);
    return value;
  }

  async getAttribute(name: string, options?: { timeout?: number }): Promise<string | null> {
    return (await this.one(options?.timeout)).attributes[name] ?? null;
  }

  async allTextContents(): Promise<string[]> {
    return this.page.run<string[]>("return eo.all(arguments[0]).map((element) => element.textContent ?? '');", [this.chain]);
  }

  async allInnerTexts(): Promise<string[]> {
    return this.page.run<string[]>("return eo.all(arguments[0]).map((element) => element.innerText ?? element.textContent ?? '');", [this.chain]);
  }

  async isVisible(): Promise<boolean> {
    const answer = await this.page.ask("probe", this.chain);
    this.strict(answer.count);
    return answer.first?.visible === true;
  }

  async isHidden(): Promise<boolean> {
    return !(await this.isVisible());
  }

  async isEnabled(options?: { timeout?: number }): Promise<boolean> {
    return (await this.one(options?.timeout)).enabled;
  }

  async isDisabled(options?: { timeout?: number }): Promise<boolean> {
    return !(await this.isEnabled(options));
  }

  async isEditable(options?: { timeout?: number }): Promise<boolean> {
    return (await this.one(options?.timeout)).editable;
  }

  async boundingBox(options?: { timeout?: number }): Promise<{ x: number; y: number; width: number; height: number } | null> {
    return until(`${this.description}`, options?.timeout ?? ACTION_TIMEOUT, async () => {
      const answer = await this.page.ask("box", this.chain);
      this.strict(answer.count);
      return answer.count === 1 ? { box: answer.box } : null;
    }).then((answer) => answer.box);
  }

  /** `locator.evaluate`: the function runs on the one element, as Playwright's does. */
  async evaluate<R, A>(fn: (element: never, arg: A) => R | Promise<R>, arg?: A, options?: { timeout?: number }): Promise<R> {
    const source = fn.toString();
    const answer = await until(`${this.description}`, options?.timeout ?? ACTION_TIMEOUT, async () => {
      const result = await this.page.runAsync<{ ok: boolean; count: number; value?: R; error?: string }>(
        `const found = eo.one(arguments[0]);
         if (found.element === null) { done({ ok: false, count: found.count }); return; }
         ${DECODE}
         const fn = (${source});
         const arg = decode(arguments[1]);
         Promise.resolve().then(() => fn(found.element, arg)).then((value) => done({ ok: true, count: 1, value }), (error) => done({ ok: false, count: 1, error: String(error && error.stack || error) }));`,
        [this.chain, encodeArgument(arg)],
      );
      this.strict(result.count);
      if (result.error !== undefined) throw new PageScriptError(`${this.description}.evaluate threw: ${result.error}`);
      return result.ok ? { value: result.value } : null;
    });
    return answer.value as R;
  }

  async waitFor(options?: { state?: "attached" | "detached" | "visible" | "hidden"; timeout?: number }): Promise<void> {
    const state = options?.state ?? "visible";
    await until(`${this.description} to be ${state}`, options?.timeout ?? ACTION_TIMEOUT, async () => {
      const answer = await this.page.ask("probe", this.chain);
      if (state === "detached") return answer.count === 0;
      if (state === "hidden") return answer.count === 0 || (answer.count === 1 && answer.first?.visible === false);
      this.strict(answer.count);
      if (state === "attached") return answer.count === 1;
      return answer.first?.visible === true;
    });
  }

  // ─── What `expect` reads (support/expect.ts) ───

  /** The one element's state, or null while there is none; throws on more than one. */
  async probeStrict(): Promise<{ count: number; first: Probe | null }> {
    const answer = await this.page.ask("probe", this.chain);
    this.strict(answer.count);
    return answer;
  }

  /** How much of the one element is in the viewport, by an IntersectionObserver, as Playwright reads it. */
  async viewportRatio(): Promise<{ count: number; ratio: number }> {
    const answer = await this.page.runAsync<{ count: number; ratio: number }>("eo.inViewport(arguments[0], done);", [this.chain]);
    this.strict(answer.count);
    return answer;
  }

  /** What the locator matches, for a failure message. */
  async describeMatches(): Promise<string[]> {
    return this.page.ask("describe", this.chain).catch(() => []);
  }
}
