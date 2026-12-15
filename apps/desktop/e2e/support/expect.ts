import { expect as playwrightExpect } from "@playwright/test";
import { EXPECT_TIMEOUT, StrictModeViolation, TauriLocator } from "./tauri/page.js";

/**
 * `expect`, for a spec routed through the Tauri adapter (rust/W8.md E1).
 *
 * Under Electron, and on Windows' Tauri target where the page is
 * Playwright's own, this is Playwright's `expect` and nothing else.
 * Playwright's locator assertions only accept its own `Locator`, so a
 * locator from Linux's adapter (`support/tauri/page.ts`) gets these
 * instead: the same names, the same retry until the timeout (5s unless
 * the call says), the same `.not`, strict where Playwright is strict.
 * Anything else — a value, `expect.poll` — is Playwright's.
 */
export const expect: typeof playwrightExpect = new Proxy(playwrightExpect, {
  apply(target, thisArg, args: unknown[]) {
    const [received, message] = args;
    if (received instanceof TauriLocator) return locatorAssertions(received, false, typeof message === "string" ? message : undefined);
    return Reflect.apply(target, thisArg, args) as unknown;
  },
});

type TimeoutOption = { timeout?: number };
type Expected = string | RegExp;

const sleep = (ms: number) => new Promise<void>((done) => setTimeout(done, ms));

function normalize(text: string): string {
  return text.replace(/\u200b/g, "").trim().replace(/\s+/g, " ");
}

function textMatches(received: string, expected: Expected, whole: boolean, ignoreCase: boolean): boolean {
  if (typeof expected !== "string") {
    expected.lastIndex = 0;
    if (expected.test(normalize(received))) return true;
    expected.lastIndex = 0;
    return expected.test(received);
  }
  const left = ignoreCase ? normalize(received).toLowerCase() : normalize(received);
  const right = ignoreCase ? normalize(expected).toLowerCase() : normalize(expected);
  return whole ? left === right : left.includes(right);
}

interface Check {
  pass: boolean;
  received: string;
}

function locatorAssertions(locator: TauriLocator, isNot: boolean, message: string | undefined) {
  /**
   * Retries `check` until it passes (or, under `.not`, fails) or the
   * timeout runs out, then throws saying what was last received. A strict
   * mode violation ends it at once, as in Playwright.
   */
  const poll = async (name: string, expected: string, options: TimeoutOption | undefined, check: () => Promise<Check>): Promise<void> => {
    const timeout = options?.timeout ?? EXPECT_TIMEOUT;
    const started = Date.now();
    let last: Check | undefined;
    let lastError: unknown;
    for (;;) {
      try {
        last = await check();
        lastError = undefined;
        if (last.pass !== isNot) return;
      } catch (error) {
        if (error instanceof StrictModeViolation) throw error;
        lastError = error;
      }
      if (Date.now() - started > timeout) break;
      await sleep(100);
    }
    const matches = await locator.describeMatches();
    // What Playwright's error context would have shown: the page, as text.
    const page = await locator.page.run<string>("return document.body.innerText").catch(() => "");
    const lines = [
      ...(message === undefined ? [] : [message]),
      `expect(${locator.description}).${isNot ? "not." : ""}${name}(${expected}) failed after ${timeout}ms`,
      `received: ${lastError instanceof Error ? lastError.message : (last?.received ?? "nothing")}`,
      `matches: ${matches.length === 0 ? "none" : matches.join("\n  ")}`,
      `page text: ${page.replace(/\s+/g, " ").slice(0, 1500)}`,
    ];
    throw new Error(lines.join("\n"));
  };

  const state = async (read: (probe: NonNullable<Awaited<ReturnType<TauriLocator["probeStrict"]>>["first"]>) => Check): Promise<Check> => {
    const answer = await locator.probeStrict();
    if (answer.first === null) return { pass: false, received: "no element" };
    return read(answer.first);
  };

  const text = (expected: Expected, whole: boolean, options?: { ignoreCase?: boolean; useInnerText?: boolean }) =>
    state((probe) => {
      const received = options?.useInnerText === true ? probe.innerText : probe.textContent;
      return { pass: textMatches(received, expected, whole, options?.ignoreCase === true), received: JSON.stringify(normalize(received)) };
    });

  /**
   * A list of texts against every match, as Playwright's array form: for
   * `toHaveText` one each, in order; for `toContainText` each in turn in a
   * later match than the last.
   */
  const texts = async (expected: Expected[], whole: boolean, options?: { ignoreCase?: boolean; useInnerText?: boolean }): Promise<Check> => {
    const received = options?.useInnerText === true ? await locator.allInnerTexts() : await locator.allTextContents();
    const shownReceived = JSON.stringify(received.map(normalize));
    if (whole) {
      const pass = received.length === expected.length && expected.every((wanted, index) => textMatches(received[index] ?? "", wanted, true, options?.ignoreCase === true));
      return { pass, received: shownReceived };
    }
    let from = 0;
    for (const wanted of expected) {
      const at = received.findIndex((candidate, index) => index >= from && textMatches(candidate, wanted, false, options?.ignoreCase === true));
      if (at === -1) return { pass: false, received: shownReceived };
      from = at + 1;
    }
    return { pass: true, received: shownReceived };
  };

  const shown = (value: unknown): string =>
    Array.isArray(value) ? `[${value.map(shown).join(", ")}]` : value instanceof RegExp ? String(value) : JSON.stringify(value);

  return {
    get not() {
      return locatorAssertions(locator, !isNot, message);
    },
    toBeVisible: (options?: TimeoutOption & { visible?: boolean }): Promise<void> =>
      options?.visible === false
        ? locatorAssertions(locator, !isNot, message).toBeVisible({ ...options, visible: true })
        : poll("toBeVisible", "", options, async () => {
            const answer = await locator.probeStrict();
            return { pass: answer.first?.visible === true, received: answer.first === null ? "no element" : answer.first.visible ? "visible" : "hidden" };
          }),
    toBeHidden: (options?: TimeoutOption) =>
      poll("toBeHidden", "", options, async () => {
        const answer = await locator.probeStrict();
        return { pass: answer.first === null || !answer.first.visible, received: answer.first === null ? "no element" : answer.first.visible ? "visible" : "hidden" };
      }),
    toBeAttached: (options?: TimeoutOption & { attached?: boolean }) =>
      poll("toBeAttached", "", options, async () => {
        const answer = await locator.probeStrict();
        const attached = answer.count === 1;
        return { pass: options?.attached === false ? !attached : attached, received: `${answer.count} elements` };
      }),
    toHaveCount: (count: number, options?: TimeoutOption) =>
      poll("toHaveCount", String(count), options, async () => {
        const received = await locator.count();
        return { pass: received === count, received: String(received) };
      }),
    toContainText: (expected: Expected | Expected[], options?: TimeoutOption & { ignoreCase?: boolean; useInnerText?: boolean }) =>
      poll("toContainText", shown(expected), options, () => (Array.isArray(expected) ? texts(expected, false, options) : text(expected, false, options))),
    toHaveText: (expected: Expected | Expected[], options?: TimeoutOption & { ignoreCase?: boolean; useInnerText?: boolean }) =>
      poll("toHaveText", shown(expected), options, () => (Array.isArray(expected) ? texts(expected, true, options) : text(expected, true, options))),
    toHaveAttribute: (name: string, value?: Expected, options?: TimeoutOption) =>
      poll("toHaveAttribute", `${JSON.stringify(name)}${value === undefined ? "" : `, ${shown(value)}`}`, options, () =>
        state((probe) => {
          const received = probe.attributes[name];
          if (received === undefined) return { pass: false, received: "no such attribute" };
          if (value === undefined) return { pass: true, received: JSON.stringify(received) };
          return { pass: typeof value === "string" ? received === value : value.test(received), received: JSON.stringify(received) };
        }),
      ),
    toHaveValue: (value: Expected, options?: TimeoutOption) =>
      poll("toHaveValue", shown(value), options, () =>
        state((probe) => {
          const received = probe.value ?? "";
          return { pass: typeof value === "string" ? received === value : value.test(received), received: JSON.stringify(received) };
        }),
      ),
    toBeFocused: (options?: TimeoutOption) => poll("toBeFocused", "", options, () => state((probe) => ({ pass: probe.focused, received: probe.focused ? "focused" : "not focused" }))),
    toBeEnabled: (options?: TimeoutOption) => poll("toBeEnabled", "", options, () => state((probe) => ({ pass: probe.enabled, received: probe.enabled ? "enabled" : "disabled" }))),
    toBeDisabled: (options?: TimeoutOption) => poll("toBeDisabled", "", options, () => state((probe) => ({ pass: !probe.enabled, received: probe.enabled ? "enabled" : "disabled" }))),
    toBeEditable: (options?: TimeoutOption) => poll("toBeEditable", "", options, () => state((probe) => ({ pass: probe.editable, received: probe.editable ? "editable" : "read-only" }))),
    toBeEmpty: (options?: TimeoutOption) => poll("toBeEmpty", "", options, () => state((probe) => ({ pass: probe.empty, received: JSON.stringify(normalize(probe.textContent)) }))),
    toBeInViewport: (options?: TimeoutOption & { ratio?: number }) =>
      poll("toBeInViewport", "", options, async () => {
        const answer = await locator.viewportRatio();
        if (answer.count === 0) return { pass: false, received: "no element" };
        const pass = options?.ratio === undefined ? answer.ratio > 0 : answer.ratio >= options.ratio;
        return { pass, received: `ratio ${answer.ratio}` };
      }),
  };
}
