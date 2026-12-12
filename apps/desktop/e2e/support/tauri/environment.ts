import path from "node:path";

/**
 * What a Tauri launch is started with, worked out without touching the
 * machine, so every rule here is tested on any system (`tauriTarget.spec.ts`).
 */

/** The agents' CLIs, which no e2e launch may reach (rust/W8.md: fakes only). */
export const AGENT_CLIS = ["claude", "codex"] as const;

/** The name a system gives the search path in an environment: `Path` on Windows, as often as not. */
export function pathKey(env: NodeJS.ProcessEnv, platform: NodeJS.Platform): string {
  if (platform !== "win32") return "PATH";
  return Object.keys(env).find((name) => name.toUpperCase() === "PATH") ?? "Path";
}

/**
 * A search path with every directory that holds an agent's CLI taken out,
 * and `first` put in front of what is left.
 *
 * The suite runs where no agent CLI is installed (CI), and its specs that
 * need a turn use EO's own `fake` provider. A developer's machine may well
 * have `claude` or `codex` on its PATH, and a launch that found one could
 * start a real turn. So a launch drops the directory rather than trusting
 * that no spec will dispatch: `first` holds the `node` the backend and its
 * helpers need, and nothing else.
 */
export function withoutAgentClis(
  searchPath: string,
  separator: string,
  first: string,
  holdsAgentCli: (directory: string) => boolean,
): string {
  const kept = searchPath.split(separator).filter((directory) => directory !== "" && directory !== first && !holdsAgentCli(directory));
  return [first, ...kept].join(separator);
}

export interface TauriEnvironmentInput {
  /** The spec's environment, from `homeEnv`: its HOME and anything its subject needs. */
  env: NodeJS.ProcessEnv;
  platform: NodeJS.Platform;
  /** Where the launch keeps its data: `<home>/.config/Electron`, where the specs open `eo.db` (`userDataFor`). */
  userData: string;
  /** The Node the shell starts its backend with. */
  node: string;
  /** The backend's entry, `apps/desktop/out/shell/index.js`. */
  backend: string;
  /** A directory of this launch's own, first on the PATH, holding `node`. */
  bin: string;
  /** Tells a launch's processes apart from every other's (`ours` in `linux.ts`). */
  marker: string;
  holdsAgentCli: (directory: string) => boolean;
}

/** The environment variable that marks a launch's processes. */
export const LAUNCH_MARKER = "EO_E2E_LAUNCH";

/**
 * The environment the shell is started with.
 *
 * - `EO_SHELL_USER_DATA` is `<home>/.config/Electron`, where the Electron
 *   build's e2e put `userData`, so `seedItem` and the specs that read
 *   `eo.db` find the database wherever the app runs.
 * - `EO_SHELL_NODE` and `EO_SHELL_BACKEND` name this machine's Node and the
 *   built backend, which the shell spawns under a kill switch and on
 *   Windows (L1).
 * - No `SHELL`: EO would otherwise ask a login shell for a PATH
 *   (`process/searchPath.ts`), which is this machine's and may hold an
 *   agent's CLI — the scenario harness leaves it out for the same reason.
 * - `EO_PASSWORD_STORE` is `basic` unless the spec names one: Chromium's
 *   plaintext store, which the shell's keychain reads the variable for
 *   (`apps/shell/src/keychain/linux.rs`), so no launch reaches this
 *   machine's keyring unless its spec asks (`pickFromJira.spec.ts`).
 */
export function tauriEnvironment(input: TauriEnvironmentInput): Record<string, string> {
  const strings: Record<string, string> = {};
  for (const [name, value] of Object.entries(input.env)) if (value !== undefined) strings[name] = value;
  delete strings["SHELL"];
  const key = pathKey(input.env, input.platform);
  const separator = input.platform === "win32" ? ";" : ":";
  strings[key] = withoutAgentClis(strings[key] ?? "", separator, input.bin, input.holdsAgentCli);
  strings["EO_SHELL_USER_DATA"] = input.userData;
  strings["EO_SHELL_NODE"] = input.node;
  strings["EO_SHELL_BACKEND"] = input.backend;
  strings["EO_PASSWORD_STORE"] = input.env["EO_PASSWORD_STORE"] ?? "basic";
  strings[LAUNCH_MARKER] = input.marker;
  return strings;
}

/**
 * The data directory a spec's home gives a launch. Named `Electron` because
 * that is where the Electron build's e2e put `userData`, and every spec that
 * opens `.config/Electron/eo.db` reads it from there.
 */
export function userDataFor(home: string): string {
  return path.join(home, ".config", "Electron");
}

/**
 * WebView2's extra browser arguments with Chromium's debugging port opened
 * on loopback, keeping whatever the environment already asked for.
 */
export function webview2Arguments(port: number, existing: string | undefined): string {
  const opened = `--remote-debugging-port=${port}`;
  const kept = (existing ?? "")
    .split(/\s+/)
    .filter((argument) => argument !== "" && !argument.startsWith("--remote-debugging-port="));
  return [...kept, opened].join(" ");
}

/** The shell binary a debug build makes, or the one `EO_E2E_TAURI_BINARY` names. */
export function shellBinary(env: NodeJS.ProcessEnv, repository: string, platform: NodeJS.Platform): string {
  const named = env["EO_E2E_TAURI_BINARY"];
  if (named !== undefined && named !== "") return named;
  return path.join(repository, "apps", "shell", "target", "debug", platform === "win32" ? "eo-shell.exe" : "eo-shell");
}

/**
 * WebDriver's code points for the keys the specs press, by Playwright's
 * names (W3C WebDriver, "Keyboard actions").
 */
const KEYS: Readonly<Record<string, string>> = {
  Backspace: "\uE003",
  Tab: "\uE004",
  Enter: "\uE007",
  Shift: "\uE008",
  Control: "\uE009",
  Alt: "\uE00A",
  Escape: "\uE00C",
  Space: " ",
  PageUp: "\uE00E",
  PageDown: "\uE00F",
  End: "\uE010",
  Home: "\uE011",
  ArrowLeft: "\uE012",
  ArrowUp: "\uE013",
  ArrowRight: "\uE014",
  ArrowDown: "\uE015",
  Delete: "\uE017",
  F11: "\uE03B",
  Meta: "\uE03D",
};

export type KeyAction = { type: "keyDown" | "keyUp"; value: string };

/**
 * A Playwright key press (`"Enter"`, `"Control+a"`, `"Shift+ArrowDown"`) as
 * WebDriver key actions: each modifier down, the key down and up, the
 * modifiers up in reverse. Throws on a name it does not know, rather than
 * typing the name's letters.
 */
export function keyActions(press: string): KeyAction[] {
  const parts = press === "+" ? ["+"] : press.split("+").map((part, index, all) => (part === "" && index === all.length - 1 ? "+" : part));
  const values = parts
    .filter((part) => part !== "")
    .map((part) => {
      const named = KEYS[part];
      if (named !== undefined) return named;
      if ([...part].length === 1) return part;
      throw new Error(`the Tauri adapter does not know the key "${part}" (in "${press}")`);
    });
  const key = values.at(-1);
  if (key === undefined) throw new Error(`no key in "${press}"`);
  const modifiers = values.slice(0, -1);
  return [
    ...modifiers.map((value): KeyAction => ({ type: "keyDown", value })),
    { type: "keyDown", value: key },
    { type: "keyUp", value: key },
    ...modifiers.reverse().map((value): KeyAction => ({ type: "keyUp", value })),
  ];
}

/**
 * Whether macOS's window list holds a window `pid` owns on the normal layer
 * — the window a person sees — as `CGWindowListCopyWindowInfo` describes it
 * through `osascript` (`macos.ts`). Neither the owner's id nor the layer
 * needs the screen-recording permission a window's title does.
 */
export function ownsAWindow(windowList: unknown, pid: number): boolean {
  if (!Array.isArray(windowList)) return false;
  return windowList.some((entry: unknown) => {
    if (typeof entry !== "object" || entry === null) return false;
    const window = entry as Record<string, unknown>;
    const bounds = window["kCGWindowBounds"] as Record<string, unknown> | undefined;
    const sized = typeof bounds?.["Width"] === "number" && typeof bounds["Height"] === "number" && bounds["Width"] > 0 && bounds["Height"] > 0;
    return window["kCGWindowOwnerPID"] === pid && window["kCGWindowLayer"] === 0 && sized;
  });
}
