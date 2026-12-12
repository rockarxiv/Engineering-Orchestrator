import { execFileSync } from "node:child_process";

/**
 * What the macOS launch smoke test (`tauriLaunch.spec.ts`) asks the system,
 * through `osascript`'s JavaScript: no driver reaches WKWebView (rust/W8.md
 * E1), so the window is seen from outside the app.
 *
 * Written and typechecked on Linux; it has not run on macOS yet.
 */

/**
 * The on-screen window list (`CGWindowListCopyWindowInfo`), as JSON. Each
 * entry's owner id, layer and bounds are there without the screen-recording
 * permission a window's title would need.
 */
const WINDOW_LIST = `ObjC.import("CoreGraphics");
const list = ObjC.castRefToObject($.CGWindowListCopyWindowInfo($.kCGWindowListOptionOnScreenOnly, $.kCGNullWindowID));
JSON.stringify(ObjC.deepUnwrap(list));`;

export function windowList(): unknown {
  const output = execFileSync("osascript", ["-l", "JavaScript", "-e", WINDOW_LIST], { encoding: "utf8" });
  return JSON.parse(output) as unknown;
}

/**
 * Asks the app to quit as the Dock's Quit does: a quit Apple event
 * (`NSRunningApplication.terminate`), which the shell answers as any quit,
 * asking its backend first. Answers whether the event was sent.
 */
export function quitApp(pid: number): boolean {
  const script = `ObjC.import("AppKit");
const app = $.NSRunningApplication.runningApplicationWithProcessIdentifier(${pid});
String(app.isNil() ? false : app.terminate);`;
  try {
    return execFileSync("osascript", ["-l", "JavaScript", "-e", script], { encoding: "utf8" }).trim() === "true";
  } catch {
    return false;
  }
}

/** The ids of `pid` and every process below it, from `ps`. */
export function processTree(pid: number): number[] {
  const output = execFileSync("ps", ["-A", "-o", "pid=,ppid="], { encoding: "utf8" });
  const children = new Map<number, number[]>();
  for (const line of output.split("\n")) {
    const [child, parent] = line.trim().split(/\s+/).map(Number);
    if (child === undefined || parent === undefined || Number.isNaN(child) || Number.isNaN(parent)) continue;
    children.set(parent, [...(children.get(parent) ?? []), child]);
  }
  const tree: number[] = [];
  const visit = (id: number) => {
    tree.push(id);
    for (const child of children.get(id) ?? []) visit(child);
  };
  visit(pid);
  return tree;
}

/**
 * Where `pid`'s threads are, from `sample` (two seconds, the main thread
 * first): for a launch whose window never came, what it is waiting on.
 * Answers what `sample` said, or why it could not say it.
 */
export function stacks(pid: number): string {
  try {
    return execFileSync("sample", [String(pid), "2", "-mayDie"], { encoding: "utf8", timeout: 30_000, stdio: ["ignore", "pipe", "pipe"] });
  } catch (error) {
    return `sample could not read ${pid}: ${String(error)}`;
  }
}
