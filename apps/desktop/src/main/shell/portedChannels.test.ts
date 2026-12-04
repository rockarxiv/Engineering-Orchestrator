import { existsSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { PassThrough } from "node:stream";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import { clearHandlerRegistry } from "../ipc/registry.js";
import { createShellPlatform } from "../platform/shell.js";
import { linuxBasicKey } from "../secrets/osCrypt.js";
import { startMain, type RunningMain } from "../startMain.js";
import { sourceTreeResources } from "../testing/platform.js";
import { removeScratch } from "../testing/scratch.js";
import { createShellLink, type ShellHello } from "./link.js";

/**
 * What the TypeScript backend answers for the channels the Tauri shell answers in Rust
 * (rust/eo-core/src/ported), recorded through the link exactly as the shell would ask, for every
 * window state those answers depend on.
 *
 * The recording is apps/shell/tests/fixtures/ported-*.json, and apps/shell/tests/ported.rs
 * replays it through the Rust handlers: so the two are held to one file, and a change to
 * either side's answers fails one of the two tests until the other matches. This test fails
 * when the file is not what the TypeScript answers today; `EO_UPDATE_PORTED=1` rewrites it.
 */
vi.mock("electron", () => {
  throw new Error("The shell's backend loaded Electron.");
});

beforeAll(() => {
  vi.spyOn(console, "log").mockImplementation(() => {});
  vi.spyOn(console, "warn").mockImplementation(() => {});
  vi.spyOn(console, "error").mockImplementation(() => {});
});

const FIXTURES = join(import.meta.dirname, "../../../../shell/tests/fixtures");

const scratch = mkdtempSync(join(tmpdir(), "eo-ported-"));
const toBackend = new PassThrough();
const fromBackend = new PassThrough();
const results = new Map<number, unknown>();
const waiting = new Map<number, (result: unknown) => void>();
let ready: () => void = () => {};
const isReady = new Promise<void>((resolve) => (ready = resolve));
let main: RunningMain | undefined;

const send = (line: object): void => {
  toBackend.write(JSON.stringify(line) + "\n");
};

createInterface({ input: fromBackend }).on("line", (text) => {
  const line = JSON.parse(text) as Record<string, unknown>;
  if (line.t === "call") {
    send({ t: "reply", id: line.id, value: null });
    if (line.method === "openUserInterface") setTimeout(ready, 50);
  }
  if (line.t === "result") {
    const id = line.id as number;
    results.set(id, line.result);
    waiting.get(id)?.(line.result);
  }
});

let nextId = 1;
function invoke(channel: string, payload: unknown): Promise<unknown> {
  const id = nextId++;
  return new Promise((resolve) => {
    waiting.set(id, resolve);
    send({ t: "invoke", id, window: "main", channel, ...(payload === undefined ? {} : { payload }) });
  });
}

const hello: ShellHello = {
  t: "hello",
  userDataPath: join(scratch, "EO"),
  version: "9.9.9",
  isPackaged: false,
  resourcesPath: null,
  platform: "linux",
  keychain: { scheme: "linux", v10: linuxBasicKey().toString("base64"), v11: null, backend: "basic_text", available: false },
  window: { fullScreen: false, canvas: false, online: true },
};

beforeAll(async () => {
  const link = createShellLink(toBackend, fromBackend);
  send(hello);
  main = startMain(createShellPlatform({ link, hello: await link.hello, resources: sourceTreeResources() }));
  await isReady;
});

afterAll(async () => {
  await main?.stop();
  clearHandlerRegistry();
  removeScratch(scratch);
});

/** Undefined is "no payload at all", which the link carries as a missing key. */
const NOT_AN_OBJECT: unknown[] = [undefined, null, {}, [], 0, "x", true];

const TITLE_BARS: unknown[] = [
  ...NOT_AN_OBJECT,
  { color: "#000000" },
  { color: "#000000", symbolColor: "#FFFFFF" },
  { color: "#abcdef", symbolColor: "#123456", extra: 1 },
  { color: "red", symbolColor: "#ffffff" },
  { color: "#000000", symbolColor: null },
  { color: 1, symbolColor: "bad" },
  { color: "#000000\n", symbolColor: "#000000" },
  { color: "#ａbcdef", symbolColor: "#000000" },
];

const STATES = [
  { mainWindow: false, fullScreen: false },
  { mainWindow: true, fullScreen: false },
  { mainWindow: true, fullScreen: true },
  // A full screen the shell has not yet said ended, after its window went.
  { mainWindow: false, fullScreen: true },
];

/** Compares a recording with the file, or writes it with `EO_UPDATE_PORTED=1`. */
function holdTo(name: string, recorded: unknown): void {
  const file = join(FIXTURES, name);
  const text = JSON.stringify(recorded, null, 2) + "\n";
  if (process.env.EO_UPDATE_PORTED === "1") writeFileSync(file, text);
  expect(existsSync(file), `${file} is missing: run this test with EO_UPDATE_PORTED=1`).toBe(true);
  expect(JSON.parse(readFileSync(file, "utf8")), `${name} is not what the TypeScript answers: rerun with EO_UPDATE_PORTED=1, then apps/shell's cargo test`).toEqual(recorded);
}

interface Case {
  state: { mainWindow: boolean; fullScreen: boolean };
  channel: string;
  payload?: unknown;
  result: unknown;
}

describe("the platform channels the shell answers in Rust", () => {
  it("answer as the TypeScript backend answers, in every window state", async () => {
    const cases: Case[] = [];
    for (const state of STATES) {
      send({ t: "event", name: "state", canvas: false, online: true, ...state });
      for (const [channel, payloads] of [
        ["app:getVersion", NOT_AN_OBJECT],
        ["window:state", NOT_AN_OBJECT],
        ["window:titleBar", TITLE_BARS],
      ] as const) {
        for (const payload of payloads) {
          const result = await invoke(channel, payload);
          cases.push({ state, channel, ...(payload === undefined ? {} : { payload }), result });
        }
      }
    }
    holdTo("ported-platform.json", { version: hello.version, platform: hello.platform, cases });
  });
});
