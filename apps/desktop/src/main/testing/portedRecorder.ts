import { existsSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { PassThrough } from "node:stream";
import { sql } from "drizzle-orm";
import { expect, vi } from "vitest";
import { openDb, type DbHandle } from "../db/client.js";
import type { Db } from "../db/client.js";
import { clearHandlerRegistry } from "../ipc/registry.js";
import { createShellPlatform } from "../platform/shell.js";
import { linuxBasicKey } from "../secrets/osCrypt.js";
import { createShellLink, type ShellHello } from "../shell/link.js";
import { startMain, type RunningMain } from "../startMain.js";
import { sourceTreeResources } from "./platform.js";
import { removeScratch } from "./scratch.js";

/**
 * Recording what the TypeScript backend answers, for the channels the Tauri shell answers in
 * Rust (rust/eo-core/src/ported/PORTING.md).
 *
 * A real `startMain` on the shell's Platform, driven through the link exactly as the shell
 * drives it, and a second connection to its database for the recorder to arrange the rows a
 * case needs and read them back. A recording is held to its file in
 * `apps/shell/tests/fixtures/`: the test fails when the TypeScript answers otherwise, and
 * `EO_UPDATE_PORTED=1` rewrites it. apps/shell's `cargo test` replays the same file through the
 * Rust handlers.
 *
 * The test file using this must mock `electron` itself (vi.mock is hoisted per file).
 */
export interface PortedBackend {
  /** A window's contract call; `undefined` is no payload at all. */
  invoke(channel: string, payload?: unknown): Promise<unknown>;
  /** A second connection to the backend's file, foreign keys off, for arranging rows. */
  db: Db;
  hello: ShellHello;
  /** Sends a link event (`state`, …) as the shell would. */
  event(event: Record<string, unknown>): void;
  /** The pushes the backend has sent since the last call, oldest first; and forgets them. */
  takePushes(): { channel: string; payload: unknown }[];
  /** The effects the backend's writes caused since the last call (ipc/shellEffects.ts); and forgets them. */
  takeEffects(): unknown[];
  /** The Platform calls the backend made on the shell since the last call, oldest first; and forgets them. */
  takeCalls(): { method: string; args: unknown }[];
  stop(): Promise<void>;
}

export const FIXTURES = join(import.meta.dirname, "../../../../shell/tests/fixtures");

export async function startPortedBackend(options: { keychain?: ShellHello["keychain"] } = {}): Promise<PortedBackend> {
  const scratch = mkdtempSync(join(tmpdir(), "eo-ported-"));
  const toBackend = new PassThrough();
  const fromBackend = new PassThrough();
  const waiting = new Map<number, (result: unknown) => void>();
  const pushes: { channel: string; payload: unknown }[] = [];
  const calls: { method: string; args: unknown }[] = [];
  let ready: () => void = () => {};
  const isReady = new Promise<void>((resolve) => (ready = resolve));
  const send = (line: object): void => {
    toBackend.write(JSON.stringify(line) + "\n");
  };
  createInterface({ input: fromBackend }).on("line", (text) => {
    const line = JSON.parse(text) as Record<string, unknown>;
    if (line.t === "call") {
      calls.push({ method: String(line.method), args: line.args ?? null });
      send({ t: "reply", id: line.id, value: null });
      if (line.method === "openUserInterface") setTimeout(ready, 50);
    }
    if (line.t === "result") waiting.get(line.id as number)?.(line.result);
    if (line.t === "push") pushes.push({ channel: String(line.channel).replace(/^push:/, ""), payload: line.payload ?? null });
  });

  const hello: ShellHello = {
    t: "hello",
    userDataPath: join(scratch, "EO"),
    version: "9.9.9",
    isPackaged: false,
    resourcesPath: null,
    platform: "linux",
    keychain: options.keychain ?? { scheme: "linux", v10: linuxBasicKey().toString("base64"), v11: null, backend: "basic_text", available: false },
    window: { fullScreen: false, canvas: false, online: true },
  };
  const link = createShellLink(toBackend, fromBackend);
  send(hello);
  const main: RunningMain = startMain(createShellPlatform({ link, hello: await link.hello, resources: sourceTreeResources() }));
  await isReady;
  const side: DbHandle = openDb(join(hello.userDataPath, "eo.db"));
  const effects: unknown[] = [];
  const stopObserving = main.observeEffects((effect) => effects.push(effect));
  side.db.run(sql`PRAGMA foreign_keys = OFF`);

  let nextId = 1;
  return {
    invoke(channel, payload) {
      const id = nextId++;
      return new Promise((resolve) => {
        waiting.set(id, resolve);
        send({ t: "invoke", id, window: "main", channel, ...(payload === undefined ? {} : { payload }) });
      });
    },
    db: side.db,
    hello,
    event(event) {
      send({ t: "event", ...event });
    },
    takePushes() {
      return pushes.splice(0);
    },
    takeEffects() {
      return effects.splice(0);
    },
    takeCalls() {
      return calls.splice(0);
    },
    async stop() {
      stopObserving();
      side.close();
      await main.stop();
      clearHandlerRegistry();
      removeScratch(scratch);
    },
  };
}

/** Every row of each table, raw (`SELECT *`, as SQLite holds them), in rowid order. */
export function snapshot(db: Db, tables: readonly string[]): Record<string, unknown[]> {
  return Object.fromEntries(tables.map((table) => [table, db.all(sql.raw(`SELECT * FROM "${table}" ORDER BY rowid`))]));
}

/** Empties each table, so a case starts from rows it chose rather than whatever startup made. */
export function clearTables(db: Db, tables: readonly string[]): void {
  for (const table of tables) db.run(sql.raw(`DELETE FROM "${table}"`));
}

/** One recorded call. Absent `payload` is no payload at all. */
export interface RecordedCall {
  channel: string;
  payload?: unknown;
  result: unknown;
}

/** One state of the database, and what was asked of it. */
export interface RecordedCase {
  what: string;
  tables: Record<string, unknown[]>;
  calls: RecordedCall[];
}

/**
 * Where a recorder is, call by call, on stderr, when `EO_RECORDER_TRACE=1`: a recorder that
 * stops answering on a CI runner and nowhere else names the call it stopped on.
 */
function trace(line: string): void {
  if (process.env.EO_RECORDER_TRACE === "1") process.stderr.write(`[recorder] ${line}\n`);
}

/** Asks `channel` and records the answer. */
export async function call(backend: PortedBackend, channel: string, payload?: unknown): Promise<RecordedCall> {
  trace(`call ${channel} …`);
  const result = await backend.invoke(channel, payload);
  trace(`call ${channel} answered`);
  return { channel, ...(payload === undefined ? {} : { payload }), result };
}

/**
 * A recording with the ids the backend made for itself renamed, in order of first appearance:
 * every whole UUID that `authored` does not claim becomes `0000ffff-0000-7000-8000-<n>`. For a
 * recording whose rows include what the backend minted at start (the item types it seeded) or
 * what a write minted, so the file is the same on every run; a replay that names minted ids by
 * order of first appearance (`apps/shell/tests/common`'s `minted`) reads it unchanged.
 */
export function steadyIds<T>(recorded: T, authored: (id: string) => boolean): T {
  const names = new Map<string, string>();
  const uuid = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;
  const rename = (value: unknown): unknown => {
    if (typeof value === "string") {
      if (!uuid.test(value) || authored(value)) return value;
      const name = names.get(value) ?? `0000ffff-0000-7000-8000-${String(names.size + 1).padStart(12, "0")}`;
      names.set(value, name);
      return name;
    }
    if (Array.isArray(value)) return value.map(rename);
    if (typeof value === "object" && value !== null) return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, rename(item)]));
    return value;
  };
  return rename(recorded) as T;
}

/** Compares a recording with its file, or writes it with `EO_UPDATE_PORTED=1`. */
export function holdTo(name: string, recorded: unknown): void {
  const file = join(FIXTURES, name);
  const text = JSON.stringify(recorded, null, 2) + "\n";
  if (process.env.EO_UPDATE_PORTED === "1") writeFileSync(file, text);
  expect(existsSync(file), `${file} is missing: run this test with EO_UPDATE_PORTED=1`).toBe(true);
  expect(JSON.parse(readFileSync(file, "utf8")), `${name} is not what the TypeScript answers: rerun with EO_UPDATE_PORTED=1, then apps/shell's cargo test`).toEqual(recorded);
}

/**
 * One write: what it was asked, what it answered, what it pushed, and what it announced to the
 * backend's own listeners and engine (ipc/shellEffects.ts), each in order.
 */
export interface RecordedWrite extends RecordedCall {
  pushes: { channel: string; payload: unknown }[];
  effects: unknown[];
}

/**
 * One state, one write, and what the write left (apps/shell/tests/common: `replay_writes`).
 * `now` is `Date.now()` while the write runs, frozen so a timestamp it stores is recorded.
 */
export interface RecordedWriteCase {
  what: string;
  now: number;
  tables: Record<string, unknown[]>;
  calls: RecordedWrite[];
  after: Record<string, unknown[]>;
}

/**
 * Asks `channel` with the clock stopped at `now`, and records the answer and the pushes it
 * caused. Pushes a write makes are written before its result, so every one is in.
 */
export async function write(backend: PortedBackend, now: number, channel: string, payload?: unknown): Promise<RecordedWrite> {
  backend.takePushes();
  backend.takeEffects();
  vi.useFakeTimers({ toFake: ["Date"], now });
  const started = performance.now();
  trace(`write ${channel} …`);
  try {
    const result = await backend.invoke(channel, payload);
    trace(`write ${channel} answered in ${Math.round(performance.now() - started)}ms`);
    return { channel, ...(payload === undefined ? {} : { payload }), result, pushes: backend.takePushes(), effects: backend.takeEffects() };
  } finally {
    vi.useRealTimers();
  }
}
