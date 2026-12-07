import { chmodSync, lstatSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { ipcContract } from "@eo/core";
import { describe, it, vi } from "vitest";
import { openMigratedTestDb } from "../db/testHelpers.js";
import { setSetting } from "../db/repos/index.js";
import { detectMcpClients, registerMcpWith, type McpContext } from "../ipc/mcpCommands.js";
import type { McpHostHandle } from "../mcpHost/index.js";
import { claudeDesktopConfig, createRunner, detectClients, manualFor, registerWith, type ClientContext, type ClientId, type Registration, type Runner } from "../mcpHost/clients.js";
import { holdTo } from "../testing/portedRecorder.js";

/**
 * Registering EO with a person's own MCP clients as the TypeScript does it (`mcpHost/clients.ts`,
 * `ipc/mcpCommands.ts`), for the core's (rust/eo-core/src/core/mcp/clients.rs, W8 LF-1).
 * apps/shell's `tests/ported/mcp_clients.rs` replays `ported-mcp-clients.json`.
 *
 * - **Path rules**: where Claude Desktop's file is and what to paste by hand, for Linux, macOS
 *   and Windows, with and without `APPDATA`, whatever machine records them.
 * - **Cases**: detection and registration with a scripted runner (each invocation's reply, and
 *   every call EO made, in order) in a scratch home, with the files there before and after,
 *   byte for byte. Windows' cases run the two CLIs only: its Claude Desktop paths are joined with
 *   `path.win32`, which `node:fs` on another machine reads as one relative name.
 * - **Channels**: `detectMcpClients` with what the MCP host recorded of the clients' calls
 *   (`mcp.aliasUse`), and `registerMcpWith` with no server listening, each through the contract.
 * - **The runner**: `createRunner` against stub CLIs, by absolute path, so no PATH is read.
 *
 * Scratch paths are recorded as `<home>` and `<bin>`. Nothing here runs a real `claude` or
 * `codex`, or touches the recorder's own home.
 */
vi.mock("electron", () => {
  throw new Error("The MCP clients recorder loaded Electron.");
});

const FIXTURE = "ported-mcp-clients.json";
const REGISTRATION: Registration = { url: "http://127.0.0.1:4319/mcp", token: "tok-123" };

type Platform = "linux" | "darwin" | "win32";

interface Reply {
  ok: boolean;
  stdout: string;
  error: string;
  notFound: boolean;
}

/** A file under the scratch home before a case, by its POSIX path relative to it. */
type Seed = { text: string; mode?: number } | { directory: true };

interface CaseInput {
  what: string;
  kind: "detect" | "register" | "detectChannel" | "registerChannel";
  platforms: Platform[];
  id?: ClientId;
  registration: Registration | null;
  appData?: string | null;
  script?: Record<string, Partial<Reply>>;
  files?: Record<string, Seed>;
  aliasUse?: unknown;
}

const NOT_FOUND: Reply = { ok: false, stdout: "", error: "spawn ENOENT", notFound: true };

function reply(partial: Partial<Reply>): Reply {
  return { ok: partial.ok ?? true, stdout: partial.stdout ?? "", error: partial.error ?? "", notFound: partial.notFound ?? false };
}

const INSTALLED_BOTH = {
  "claude --version": { stdout: "2.1.0 (Claude Code)" },
  "codex --version": { stdout: "codex-cli 0.50.0" },
};

const CONFIG = ".config/Claude/claude_desktop_config.json";
const DARWIN_CONFIG = "Library/Application Support/Claude/claude_desktop_config.json";

/** The same seed at each platform's own place for the file. */
function desktop(seed: Seed | null, platform: Platform): Record<string, Seed> {
  const file = platform === "darwin" ? DARWIN_CONFIG : CONFIG;
  const directory = file.slice(0, file.lastIndexOf("/"));
  return seed === null ? { [directory]: { directory: true } } : { [file]: seed };
}

const BOTH: Platform[] = ["linux", "darwin"];
const CLIS: Platform[] = ["linux", "darwin", "win32"];

const CASES: ((platform: Platform) => CaseInput)[] = [
  () => ({ what: "nothing installed, no server", kind: "detect", platforms: CLIS, registration: null }),
  () => ({ what: "nothing installed, a server", kind: "detect", platforms: CLIS, registration: REGISTRATION }),
  () => ({
    what: "both CLIs, Claude Code lists eo, Codex lists geo",
    kind: "detect",
    platforms: CLIS,
    registration: REGISTRATION,
    script: {
      ...INSTALLED_BOTH,
      "claude mcp list": { stdout: "Checking MCP server health...\n\neo: http://127.0.0.1:4319/mcp (HTTP) - ✓ Connected" },
      "codex mcp list": { stdout: "Name  Url\ngeo   http://x\neo_host  y\neos z" },
    },
  }),
  () => ({
    what: "Codex lists eo in its table; Claude Code's list fails",
    kind: "detect",
    platforms: CLIS,
    registration: null,
    script: {
      ...INSTALLED_BOTH,
      "claude mcp list": { ok: false, error: "Error: something broke" },
      "codex mcp list": { stdout: "Name  Url\n  eo  http://127.0.0.1:4319/mcp" },
    },
  }),
  () => ({
    what: "a --version that fails is still installed",
    kind: "detect",
    platforms: CLIS,
    registration: REGISTRATION,
    script: {
      "claude --version": { ok: false, error: "segfault" },
      "claude mcp list": { stdout: "eo-host x" },
      "codex --version": { ok: false, error: "nope" },
      "codex mcp list": { ok: false, notFound: false },
    },
  }),
  (platform) => ({ what: "Claude Desktop's directory without its file", kind: "detect", platforms: BOTH, registration: REGISTRATION, files: desktop(null, platform) }),
  (platform) => ({
    what: "Claude Desktop with EO's entry",
    kind: "detect",
    platforms: BOTH,
    registration: REGISTRATION,
    files: desktop({ text: JSON.stringify({ mcpServers: { eo: { command: "npx", args: ["-y", "mcp-remote", "u", "--header", "Authorization:${EO_MCP_HEADER}"] } } }) }, platform),
  }),
  (platform) => ({
    what: "Claude Desktop with the old entry, a bearer on the command line",
    kind: "detect",
    platforms: BOTH,
    registration: null,
    files: desktop({ text: JSON.stringify({ mcpServers: { eo: { command: "npx", args: ["mcp-remote", "u", "--header", "Authorization: bearer  old-token"] } } }) }, platform),
  }),
  (platform) => ({
    what: "Claude Desktop with the current token in an argument",
    kind: "detect",
    platforms: BOTH,
    registration: REGISTRATION,
    files: desktop({ text: JSON.stringify({ mcpServers: { eo: { args: ["--token=tok-123"] }, other: {} } }) }, platform),
  }),
  (platform) => ({
    what: "Claude Desktop's file is not JSON",
    kind: "detect",
    platforms: BOTH,
    registration: REGISTRATION,
    files: desktop({ text: "{ mcpServers: " }, platform),
  }),
  (platform) => ({
    what: "Claude Desktop's servers are an array",
    kind: "detect",
    platforms: BOTH,
    registration: REGISTRATION,
    files: desktop({ text: JSON.stringify({ mcpServers: [{ eo: 1 }] }) }, platform),
  }),
  (platform) => ({
    what: "Claude Desktop's eo entry is null",
    kind: "detect",
    platforms: BOTH,
    registration: REGISTRATION,
    files: desktop({ text: JSON.stringify({ mcpServers: { eo: null } }) }, platform),
  }),
  (platform) => ({ what: "Claude Desktop's file is a directory", kind: "detect", platforms: BOTH, registration: REGISTRATION, files: desktop({ directory: true }, platform) }),
  () => ({ what: "Claude Code added", kind: "register", id: "claude-code", platforms: CLIS, registration: REGISTRATION, script: { "claude mcp add": {} } }),
  () => ({
    what: "Claude Code refuses",
    kind: "register",
    id: "claude-code",
    platforms: CLIS,
    registration: REGISTRATION,
    script: { "claude mcp add": { ok: false, error: "MCP server eo already exists in user config" } },
  }),
  () => ({ what: "Claude Code is not installed", kind: "register", id: "claude-code", platforms: CLIS, registration: REGISTRATION }),
  () => ({ what: "Codex added", kind: "register", id: "codex", platforms: CLIS, registration: REGISTRATION, script: { "codex mcp add": {} } }),
  () => ({ what: "Codex is not installed", kind: "register", id: "codex", platforms: CLIS, registration: REGISTRATION }),
  () => ({
    what: "Codex refuses",
    kind: "register",
    id: "codex",
    platforms: CLIS,
    registration: { url: "http://127.0.0.1:5000/mcp", token: "it's a token" },
    script: { "codex mcp add": { ok: false, error: "" } },
  }),
  () => ({ what: "Claude Desktop, nothing there yet", kind: "register", id: "claude-desktop", platforms: BOTH, registration: REGISTRATION }),
  (platform) => ({
    what: "Claude Desktop keeps everything already in the file",
    kind: "register",
    id: "claude-desktop",
    platforms: BOTH,
    registration: REGISTRATION,
    files: desktop(
      {
        text: '{"globalShortcut":"Ctrl+Space","2":"two","1":{"b":1.0,"a":1e21,"z":-0},"mcpServers":{"fs":{"command":"x","args":[]},"eo":{"command":"old"},"7":true},"emoji":"é ✓ \\u2028","nested":{"deep":[1,[2,{}],[]]},"big":12345678901234567890}',
        mode: 0o644,
      },
      platform,
    ),
  }),
  (platform) => ({
    what: "Claude Desktop with servers that are not an object",
    kind: "register",
    id: "claude-desktop",
    platforms: BOTH,
    registration: REGISTRATION,
    files: desktop({ text: '{"mcpServers":["a"],"after":null}' }, platform),
  }),
  (platform) => ({
    what: "Claude Desktop whose file is an array",
    kind: "register",
    id: "claude-desktop",
    platforms: BOTH,
    registration: REGISTRATION,
    files: desktop({ text: "[1,2]" }, platform),
  }),
  (platform) => ({
    what: "Claude Desktop's file is not JSON, so it is left alone",
    kind: "register",
    id: "claude-desktop",
    platforms: BOTH,
    registration: REGISTRATION,
    files: desktop({ text: '{"mcpServers": {' }, platform),
  }),
  (platform) => ({
    what: "Claude Desktop's file is a directory",
    kind: "register",
    id: "claude-desktop",
    platforms: BOTH,
    registration: REGISTRATION,
    files: desktop({ directory: true }, platform),
  }),
  (platform) => ({
    what: "Claude Desktop's folder cannot be made",
    kind: "register",
    id: "claude-desktop",
    platforms: BOTH,
    registration: REGISTRATION,
    files: { [platform === "darwin" ? "Library" : ".config"]: { text: "a file where a folder goes" } },
  }),
  () => ({
    what: "the clients still on old names",
    kind: "detectChannel",
    platforms: ["linux"],
    registration: null,
    aliasUse: [
      { client: "claude-ai", lastToolName: "ticket_get", lastCalledAt: "2026-12-01T10:00:00.000Z", spellings: { item_get: "ticket_get", items_list: "items_list", item_move: "ticket_move" } },
      { client: "Claude Code", lastToolName: "item_get", lastCalledAt: "2026-12-03T10:00:00.000Z", spellings: { item_get: "item_get" } },
      { client: "my script", lastToolName: "tickets_list", lastCalledAt: "2026-12-02T10:00:00.000Z", spellings: { items_list: "tickets_list", work_submit_item: "work_submit_ticket" } },
      { client: "Codex_CLI", lastToolName: "x", lastCalledAt: "2026-12-04T10:00:00.000Z", spellings: ["ticket_get"] },
      { client: "broken", lastToolName: "x", lastCalledAt: 5, spellings: {} },
      { client: "no spellings", lastToolName: "x", lastCalledAt: "2026-12-05T10:00:00.000Z", spellings: null },
      "not an entry",
    ],
  }),
  () => ({ what: "nothing recorded", kind: "detectChannel", platforms: ["linux"], registration: REGISTRATION, aliasUse: { not: "a list" }, script: INSTALLED_BOTH }),
  () => ({ what: "registering with no server", kind: "registerChannel", id: "codex", platforms: ["linux"], registration: null }),
  () => ({ what: "registering through the channel", kind: "registerChannel", id: "claude-code", platforms: ["linux"], registration: REGISTRATION, script: { "claude mcp add": {} } }),
];

function scripted(script: Record<string, Partial<Reply>>, calls: { cli: string; args: string[] }[]): Runner {
  return async (cli, args) => {
    calls.push({ cli, args });
    // The longest key the invocation starts with; nothing scripted is a CLI that is not there.
    const invocation = [cli, ...args].join(" ");
    const key = Object.keys(script)
      .filter((candidate) => invocation === candidate || invocation.startsWith(`${candidate} `))
      .sort((a, b) => b.length - a.length)[0];
    return key === undefined ? NOT_FOUND : reply(script[key]!);
  };
}

function seed(home: string, files: Record<string, Seed>): void {
  for (const [relative, entry] of Object.entries(files)) {
    const path = join(home, relative);
    if ("directory" in entry) {
      mkdirSync(path, { recursive: true });
      continue;
    }
    mkdirSync(join(path, ".."), { recursive: true });
    writeFileSync(path, entry.text);
    chmodSync(path, entry.mode ?? 0o644);
  }
}

/** Every file and folder under `root`, by POSIX path, in name order. */
function tree(root: string, prefix = ""): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  for (const name of readdirSync(join(root, prefix)).sort()) {
    const relative = prefix === "" ? name : `${prefix}/${name}`;
    const stat = lstatSync(join(root, relative));
    if (stat.isDirectory()) {
      out[relative] = { directory: true };
      Object.assign(out, tree(root, relative));
    } else {
      out[relative] = { text: readFileSync(join(root, relative), "utf8"), mode: stat.mode & 0o777 };
    }
  }
  return out;
}

function scrub(value: unknown, path: string, label = "<home>"): unknown {
  if (typeof value === "string") return path === "" ? value : value.split(path).join(label);
  if (Array.isArray(value)) return value.map((item) => scrub(item, path, label));
  if (value !== null && typeof value === "object") return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, scrub(item, path, label)]));
  return value;
}

const WIN32_HOME = "C:\\Users\\eo";

function withAppData<T>(appData: string | null | undefined, run: () => T): T {
  const held = process.env["APPDATA"];
  if (appData === null || appData === undefined) delete process.env["APPDATA"];
  else process.env["APPDATA"] = appData;
  try {
    return run();
  } finally {
    if (held === undefined) delete process.env["APPDATA"];
    else process.env["APPDATA"] = held;
  }
}

async function recordCase(input: CaseInput, platform: Platform): Promise<unknown> {
  const home = platform === "win32" ? WIN32_HOME : mkdtempSync(join(tmpdir(), "eo-ported-mcp-clients-"));
  const calls: { cli: string; args: string[] }[] = [];
  const context: ClientContext = { run: scripted(input.script ?? {}, calls), home, platform };
  try {
    if (platform !== "win32") seed(home, input.files ?? {});
    const before = platform === "win32" ? {} : tree(home);
    const held = process.env["APPDATA"];
    delete process.env["APPDATA"];
    let result: unknown;
    try {
      if (input.kind === "detect") {
        const found = await detectClients(context, input.registration);
        // Windows' Claude Desktop is the path rules' (above): its file is not on this machine.
        result = platform === "win32" ? found.filter((client) => client.id !== "claude-desktop") : found;
      } else if (input.kind === "register") {
        result = await registerWith(context, input.id!, input.registration!);
      } else {
        const handle = openMigratedTestDb();
        try {
          if (input.aliasUse !== undefined) setSetting(handle.db, "mcp.aliasUse", input.aliasUse);
          const mcp: McpContext = {
            host: {} as McpHostHandle,
            tokens: { directory: home, secrets: null } as unknown as McpContext["tokens"],
            clients: context,
            registration: async () => input.registration,
          };
          if (input.kind === "detectChannel") {
            result = ipcContract["mcp:detectClients"].response.parse(await detectMcpClients(handle.db, mcp));
          } else {
            result = ipcContract["mcp:registerWith"].response.parse(await registerMcpWith(mcp, { id: input.id! }));
          }
        } finally {
          handle.close();
        }
      }
    } finally {
      if (held !== undefined) process.env["APPDATA"] = held;
    }
    const after = platform === "win32" ? {} : tree(home);
    return scrub(
      {
        what: input.what,
        kind: input.kind,
        platform,
        ...(input.id === undefined ? {} : { id: input.id }),
        registration: input.registration,
        ...(input.aliasUse === undefined ? {} : { aliasUse: input.aliasUse }),
        script: Object.fromEntries(Object.entries(input.script ?? {}).map(([key, partial]) => [key, reply(partial)])),
        before,
        calls,
        result,
        after,
      },
      platform === "win32" ? "" : home,
    );
  } finally {
    if (platform !== "win32") rmSync(home, { recursive: true, force: true });
  }
}

const HOMES: Record<Platform, string[]> = {
  linux: ["/home/eo", "/home/eo/", "/home/../root/./eo", "", "relative/home"],
  darwin: ["/Users/eo", "/Users/eo name/", ""],
  win32: ["C:\\Users\\eo", "C:/Users/eo/", "\\\\server\\share\\eo", "D:", ""],
};
const APP_DATA: (string | null)[] = [null, "C:\\Users\\eo\\AppData\\Roaming", "E:/Roaming/", ""];

function pathRules(): unknown[] {
  const rules: unknown[] = [];
  for (const platform of ["linux", "darwin", "win32", "freebsd"] as const) {
    const homes = platform === "freebsd" ? ["/home/eo"] : HOMES[platform];
    for (const home of homes) {
      for (const appData of platform === "win32" ? APP_DATA : [null]) {
        withAppData(appData, () => {
          rules.push({
            platform,
            home,
            appData,
            config: claudeDesktopConfig(home, platform),
            manual: Object.fromEntries(
              (["claude-code", "codex", "claude-desktop"] as const).map((id) => [
                id,
                [manualFor(id, REGISTRATION, home, platform), manualFor(id, { url: "http://[::1]:1/mcp", token: "a b'c\n" }, home, platform), manualFor(id, null, home, platform)],
              ]),
            ),
          });
        });
      }
    }
  }
  return rules;
}

const STUBS: Record<string, string> = {
  says: '#!/bin/sh\nprintf "  eo: http://x  \\n\\n"\nprintf "a warning\\n" >&2\n',
  fails: '#!/bin/sh\nprintf "partial out\\n"\nprintf "  Error: no such server  \\n" >&2\nexit 2\n',
  silent: "#!/bin/sh\nexit 3\n",
  env: '#!/bin/sh\nprintf "%s|%s|%s|%s" "$PAGER" "$NO_COLOR" "$CLICOLOR" "$CI"\n',
  args: '#!/bin/sh\nfor a in "$@"; do printf "[%s]" "$a"; done\n',
};

async function runnerCases(): Promise<unknown[]> {
  const bin = mkdtempSync(join(tmpdir(), "eo-ported-mcp-bin-"));
  try {
    for (const [name, body] of Object.entries(STUBS)) {
      writeFileSync(join(bin, name), body);
      chmodSync(join(bin, name), 0o755);
    }
    writeFileSync(join(bin, "not-executable"), "#!/bin/sh\n");
    chmodSync(join(bin, "not-executable"), 0o644);
    const run = createRunner("/nonexistent-home", "linux", 10_000);
    const asked: [string, string[]][] = [
      ["says", ["mcp", "list"]],
      ["fails", ["mcp", "add", "eo"]],
      ["silent", ["mcp", "list"]],
      ["env", []],
      ["args", ["a b", "it's", "$HOME", "Authorization: Bearer ${EO_MCP_TOKEN}"]],
      ["missing", ["--version"]],
      ["not-executable", ["--version"]],
    ];
    const out: unknown[] = [];
    for (const [name, args] of asked) {
      const result = await run(join(bin, name), args);
      out.push(scrub({ stub: name, body: STUBS[name] ?? null, args, result }, bin, "<bin>"));
    }
    return out;
  } finally {
    rmSync(bin, { recursive: true, force: true });
  }
}

function requests(): unknown[] {
  const payloads: unknown[] = [{ id: "claude-code" }, { id: "codex", extra: 1 }, {}, { id: "vscode" }, { id: 3 }, null, "x", []];
  return payloads.map((payload) => {
    const parsed = ipcContract["mcp:registerWith"].request.safeParse(payload);
    return parsed.success ? { payload, data: parsed.data } : { payload, issues: parsed.error.issues.map((issue) => issue.message) };
  });
}

describe("the MCP clients, as the TypeScript registers EO with them", () => {
  it("records every case", async () => {
    const cases: unknown[] = [];
    for (const make of CASES) {
      for (const platform of CLIS) {
        const input = make(platform);
        if (!input.platforms.includes(platform)) continue;
        cases.push(await recordCase(input, platform));
      }
    }
    holdTo(FIXTURE, { pathRules: pathRules(), cases, runner: process.platform === "win32" ? [] : await runnerCases(), requests: requests() });
  });
});
