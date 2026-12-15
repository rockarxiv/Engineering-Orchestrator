import { spawnSync } from "node:child_process";
import type { Page } from "playwright";
import type { App } from "./app.js";

/**
 * EO's close question, answered as a person answers it (rust/W8.md L2).
 *
 * Closing the window while an agent works asks "Agents are still working"
 * (`rust/eo-core/src/core/quit.rs`), and the shell shows it as GTK's own
 * message dialog on Linux (`apps/shell/src/dialogs.rs`): native, outside the
 * page, where no WebDriver call reaches. So it is answered with the keyboard
 * through `xdotool`, as `apps/shell/e2e/smoke.mjs` answers the shell's other
 * dialogs: the dialog found by its title, given the focus, and the answer's
 * button reached with Tab from the default one ("Keep EO open") and pressed.
 *
 * Linux only. Under the Electron build a spec stubbed `dialog.showMessageBox`
 * in the main process instead; there is no main process to stub now.
 */

/** The question's title and its buttons, in order: `quit.rs`' `question`. */
export const QUIT_QUESTION = "Agents are still working";
export const QUIT_ANSWERS = ["Keep EO open", "Close when finished", "Stop agents and close"] as const;
export type QuitAnswer = (typeof QUIT_ANSWERS)[number];

/** Why this machine cannot answer the question, or null when it can. */
export function cannotAnswerQuit(): string | null {
  if (process.platform !== "linux") return "the close question is a native dialog, answered here through xdotool on Linux only";
  if (process.env["DISPLAY"] === undefined) return "no X display to find the close question on";
  if (spawnSync("xdotool", ["version"], { stdio: "ignore" }).status !== 0) return "no xdotool to answer the close question with";
  return null;
}

function xdotool(args: string[], timeout = 5_000): string {
  const result = spawnSync("xdotool", args, { encoding: "utf8", timeout });
  if (result.status !== 0) throw new Error(`xdotool ${args.join(" ")} failed: ${result.error?.message ?? result.stderr.trim() ?? `exit ${result.status}`}`);
  return result.stdout.trim();
}

/** Presses the main window's close button, as a person does (the overlay `bridge.js` draws). */
export async function pressClose(page: Page): Promise<void> {
  const pressed = await page.evaluate(() => {
    const button = document.querySelector("[data-eo-window-controls]")?.shadowRoot?.querySelector('[data-action="close"]');
    if (!(button instanceof HTMLElement)) return false;
    button.click();
    return true;
  });
  if (!pressed) throw new Error("the main window has no close button to press");
}

/**
 * Waits for the close question and answers it with `answer`. Throws if it
 * does not appear in `timeout` ms, naming the question, so a spec whose close
 * asked nothing fails saying so.
 */
export async function answerQuit(answer: QuitAnswer, timeout = 15_000): Promise<void> {
  const started = Date.now();
  let window = "";
  while (window === "") {
    const found = spawnSync("xdotool", ["search", "--onlyvisible", "--name", `^${QUIT_QUESTION}$`], { encoding: "utf8", timeout: 5_000 });
    window = found.stdout?.trim().split("\n")[0] ?? "";
    if (window !== "") break;
    if (Date.now() - started > timeout) throw new Error(`"${QUIT_QUESTION}" was not asked within ${timeout} ms`);
    await new Promise((done) => setTimeout(done, 200));
  }
  // Drawn and mapped before it takes keys: a moment for GTK to give the default button the focus.
  await new Promise((done) => setTimeout(done, 500));
  xdotool(["windowfocus", "--sync", window]);
  for (let index = 0; index < QUIT_ANSWERS.indexOf(answer); index += 1) xdotool(["key", "--clearmodifiers", "Tab"]);
  xdotool(["key", "--clearmodifiers", "space"]);
}

/** Closes the window as a person does and answers the question it asks. */
export async function closeAnswering(page: Page, answer: QuitAnswer): Promise<void> {
  await pressClose(page);
  await answerQuit(answer);
}

/** Whether the launch's app process has gone. */
export function appExited(app: App): boolean {
  const pid = app.process().pid;
  if (pid === undefined) return true;
  try {
    process.kill(pid, 0);
    return false;
  } catch {
    return true;
  }
}
