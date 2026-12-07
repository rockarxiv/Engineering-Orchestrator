import { readdirSync, readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { expect, test } from "@playwright/test";
import { ELECTRON_ONLY } from "./support/electronOnly.js";
import { e2eTarget } from "./support/target.js";
import {
  keyActions,
  ownsAWindow,
  pathKey,
  shellBinary,
  tauriEnvironment,
  userDataFor,
  webview2Arguments,
  withoutAgentClis,
} from "./support/tauri/environment.js";
import { encodeArgument } from "./support/tauri/page.js";
import { isMainWindowUrl } from "./support/tauri/windows.js";

/**
 * The Tauri target's pure parts (rust/W8.md E1), on every system and under
 * either target: they decide what a launch is started with on Windows and
 * macOS too, where nothing here can start one.
 */

const here = path.dirname(fileURLToPath(import.meta.url));

test("the target is Electron unless the environment names Tauri", () => {
  expect(e2eTarget({})).toBe("electron");
  expect(e2eTarget({ EO_E2E_TARGET: "electron" })).toBe("electron");
  expect(e2eTarget({ EO_E2E_TARGET: "Tauri" })).toBe("electron");
  expect(e2eTarget({ EO_E2E_TARGET: "tauri" })).toBe("tauri");
});

test("every spec either runs against Tauri through the target's expect, or is named Electron-only with a reason", () => {
  const specs = readdirSync(here).filter((name) => name.endsWith(".spec.ts"));
  for (const name of Object.keys(ELECTRON_ONLY)) expect(specs, `${name} is listed Electron-only but does not exist`).toContain(name);
  for (const [name, reason] of Object.entries(ELECTRON_ONLY)) expect(reason.length, `${name}'s reason`).toBeGreaterThan(40);
  // Playwright's own expect refuses the Linux adapter's locators, so a routed spec takes the
  // target's (support/expect.ts), which is Playwright's under Electron.
  const pure = new Set(["tauriTarget.spec.ts", "tauriLaunch.spec.ts"]);
  for (const name of specs.filter((spec) => !(spec in ELECTRON_ONLY) && !pure.has(spec))) {
    const source = readFileSync(path.join(here, name), "utf8");
    expect(source, `${name} imports expect from @playwright/test`).not.toMatch(/import \{[^}]*\bexpect\b[^}]*\} from "@playwright\/test"/);
    if (/\bexpect\(/.test(source)) expect(source, `${name} uses expect without ./support/expect.js`).toContain('from "./support/expect.js"');
  }
});

test("a directory holding an agent's CLI leaves the search path, and the launch's own directory leads it", () => {
  const holds = (directory: string) => directory === "/opt/node/bin" || directory === "/home/me/.local/bin";
  expect(withoutAgentClis("/opt/node/bin:/usr/bin::/bin:/home/me/.local/bin", ":", "/tmp/launch/bin", holds)).toBe("/tmp/launch/bin:/usr/bin:/bin");
  expect(withoutAgentClis("", ":", "/tmp/launch/bin", holds)).toBe("/tmp/launch/bin");
  expect(withoutAgentClis("C:\\a;C:\\npm", ";", "C:\\launch", (directory) => directory === "C:\\npm")).toBe("C:\\launch;C:\\a");
  expect(pathKey({ Path: "x" }, "win32")).toBe("Path");
  expect(pathKey({ PATH: "x" }, "win32")).toBe("PATH");
  expect(pathKey({ Path: "x" }, "linux")).toBe("PATH");
});

test("a launch's environment names its data, its Node and backend, and no login shell", () => {
  const env = tauriEnvironment({
    env: { HOME: "/h", PATH: "/opt/node/bin:/usr/bin", SHELL: "/bin/bash", EXTRA: "kept", UNSET: undefined },
    platform: "linux",
    userData: userDataFor("/h"),
    node: "/opt/node/bin/node",
    backend: "/repo/apps/desktop/out/shell/index.js",
    bin: "/tmp/l/bin",
    marker: "m",
    holdsAgentCli: (directory) => directory === "/opt/node/bin",
  });
  expect(env).toEqual({
    HOME: "/h",
    PATH: "/tmp/l/bin:/usr/bin",
    EXTRA: "kept",
    EO_SHELL_USER_DATA: path.join("/h", ".config", "Electron"),
    EO_SHELL_NODE: "/opt/node/bin/node",
    EO_SHELL_BACKEND: "/repo/apps/desktop/out/shell/index.js",
    EO_PASSWORD_STORE: "basic",
    EO_E2E_LAUNCH: "m",
  });
  const named = tauriEnvironment({
    env: { EO_PASSWORD_STORE: "gnome-libsecret", Path: "C:\\x" },
    platform: "win32",
    userData: "C:\\h\\.config\\Electron",
    node: "C:\\node.exe",
    backend: "C:\\b.js",
    bin: "C:\\l",
    marker: "m",
    holdsAgentCli: () => false,
  });
  expect(named["EO_PASSWORD_STORE"]).toBe("gnome-libsecret");
  expect(named["Path"]).toBe("C:\\l;C:\\x");
  expect(named["PATH"]).toBeUndefined();
});

test("WebView2 opens its debugging port, keeping the arguments it was already given", () => {
  expect(webview2Arguments(9333, undefined)).toBe("--remote-debugging-port=9333");
  expect(webview2Arguments(9333, " --disable-gpu  --remote-debugging-port=1 ")).toBe("--disable-gpu --remote-debugging-port=9333");
});

test("the main window's page is told from the canvas, the debug window and a blank page", () => {
  expect(isMainWindowUrl("http://tauri.localhost/")).toBe(true);
  expect(isMainWindowUrl("http://tauri.localhost/#/chat")).toBe(true);
  expect(isMainWindowUrl("http://tauri.localhost/?window=canvas#/items/x")).toBe(false);
  expect(isMainWindowUrl("http://tauri.localhost/?window=debug#/")).toBe(false);
  expect(isMainWindowUrl("about:blank")).toBe(false);
});

test("the shell binary is the debug build's unless the environment names one", () => {
  expect(shellBinary({}, "/repo", "linux")).toBe(path.join("/repo", "apps", "shell", "target", "debug", "eo-shell"));
  expect(shellBinary({}, "/repo", "win32")).toBe(path.join("/repo", "apps", "shell", "target", "debug", "eo-shell.exe"));
  expect(shellBinary({ EO_E2E_TAURI_BINARY: "/opt/EO/eo-shell" }, "/repo", "linux")).toBe("/opt/EO/eo-shell");
});

test("a key press becomes WebDriver key actions, modifiers around the key", () => {
  expect(keyActions("Enter")).toEqual([
    { type: "keyDown", value: "\uE007" },
    { type: "keyUp", value: "\uE007" },
  ]);
  expect(keyActions("Control+Shift+a")).toEqual([
    { type: "keyDown", value: "\uE009" },
    { type: "keyDown", value: "\uE008" },
    { type: "keyDown", value: "a" },
    { type: "keyUp", value: "a" },
    { type: "keyUp", value: "\uE008" },
    { type: "keyUp", value: "\uE009" },
  ]);
  expect(keyActions("Control++")).toEqual([
    { type: "keyDown", value: "\uE009" },
    { type: "keyDown", value: "+" },
    { type: "keyUp", value: "+" },
    { type: "keyUp", value: "\uE009" },
  ]);
  expect(() => keyActions("Hyper")).toThrow(/does not know the key "Hyper"/);
});

test("an undefined crosses to the page as undefined, not null", () => {
  expect(encodeArgument(undefined)).toEqual({ __eoE2EUndefined__: true });
  expect(encodeArgument(["repositories:list", undefined])).toEqual(["repositories:list", { __eoE2EUndefined__: true }]);
  expect(encodeArgument({ a: null, b: undefined, c: [1, "x"] })).toEqual({ a: null, b: { __eoE2EUndefined__: true }, c: [1, "x"] });
});

test("macOS's window list says whether a process has a window on the normal layer", () => {
  const window = (pid: number, layer: number, width: number) => ({ kCGWindowOwnerPID: pid, kCGWindowLayer: layer, kCGWindowBounds: { X: 0, Y: 0, Width: width, Height: 720 } });
  expect(ownsAWindow([window(7, 0, 1100)], 7)).toBe(true);
  expect(ownsAWindow([window(7, 25, 1100)], 7)).toBe(false);
  expect(ownsAWindow([window(7, 0, 0)], 7)).toBe(false);
  expect(ownsAWindow([window(8, 0, 1100)], 7)).toBe(false);
  expect(ownsAWindow({}, 7)).toBe(false);
  expect(ownsAWindow([null, "x", window(7, 0, 1100)], 7)).toBe(true);
});
