import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { SKILL_WRITE_TOOLS, type AgentWriteAnswer, type AgentWriteRequest } from "@eo/core";
import { afterEach, expect, it, vi } from "vitest";
import { startAgentWriteBridge, type AgentWriteBridge } from "../mcp/writeBridge.js";

/**
 * The agent write bridge's credentials and refusals (`mcp/writeBridge.ts`, EO-543, EO-717), as
 * `writeBridge.test.ts`'s token cases exercise them, recorded for the Rust core's bridge
 * (`rust/eo-core/src/core/mcp/write_bridge.rs`, rust/W7D.md S6) into `ported-write-bridge.json` and
 * replayed by `apps/shell/tests/ported/write_bridge.rs`.
 *
 * Each bridge's secret is fixed here (`randomBytes` answers the case's), so every credential is
 * recorded as it was minted and the Rust bridge, given the same secret, must mint it byte for
 * byte. Every request is posted as the `eo` server posts one, and recorded raw: its status and its
 * body. What the handler was asked is recorded beside. A bridge's URL is `<bridge#n>`.
 */

const secrets = vi.hoisted(() => ({ queue: [] as Buffer[] }));
vi.mock("node:crypto", async (importOriginal) => {
  const actual = await importOriginal<typeof import("node:crypto")>();
  return {
    ...actual,
    randomBytes: (size: number) => {
      const next = secrets.queue.shift();
      if (next === undefined || next.length !== size) throw new Error(`no secret of ${String(size)} bytes is queued`);
      return next;
    },
  };
});

const open: AgentWriteBridge[] = [];
afterEach(async () => {
  for (const bridge of open.splice(0)) await bridge.close();
});

type HandlerAnswer = { returns: AgentWriteAnswer } | { throws: string };

interface Step {
  tokenFor?: { bridge: number; itemId: string; writes?: string[] };
  address?: unknown;
  post?: { bridge: number; method: string; path: string; authorization?: string; body: string };
  status?: number;
  answer?: unknown;
  unreachable?: true;
  close?: number;
}

interface Case {
  what: string;
  secrets: string[];
  handler: HandlerAnswer;
  steps: Step[];
  asked: { itemId: string; request: AgentWriteRequest; writes: readonly string[] | null }[];
}

/** `portedRecorder.ts`'s `holdTo`, without the backend that file starts: compared, or written with `EO_UPDATE_PORTED=1`. */
function holdTo(name: string, recorded: unknown): void {
  const file = join(import.meta.dirname, "../../../../shell/tests/fixtures", name);
  const text = JSON.stringify(recorded, null, 2) + "\n";
  if (process.env.EO_UPDATE_PORTED === "1") writeFileSync(file, text);
  expect(existsSync(file), `${file} is missing: run this test with EO_UPDATE_PORTED=1`).toBe(true);
  expect(JSON.parse(readFileSync(file, "utf8")), `${name} is not what the TypeScript answers: rerun with EO_UPDATE_PORTED=1, then apps/shell's cargo test`).toEqual(recorded);
}

const NOTED: AgentWriteAnswer = { ok: true, text: "EO noted this.", data: { entryId: "m-1" } };

/** A case's bridges, each on its own fixed secret, and what it records. */
async function recording(what: string, count: number, handler: HandlerAnswer) {
  const recorded: Case = { what, secrets: [], handler, steps: [], asked: [] };
  const bridges: AgentWriteBridge[] = [];
  const urls: string[] = [];
  for (let index = 0; index < count; index++) {
    const secret = Buffer.alloc(32, 0x11 * (index + 1) + what.length);
    recorded.secrets.push(secret.toString("hex"));
    secrets.queue.push(secret);
    const bridge = await startAgentWriteBridge((itemId, request, writes) => {
      recorded.asked.push({ itemId, request, writes: writes ?? null });
      return "throws" in handler ? Promise.reject(new Error(handler.throws)) : Promise.resolve(handler.returns);
    });
    open.push(bridge);
    bridges.push(bridge);
    urls.push(bridge.tokenFor("probe").url);
  }
  const named = (text: string): string => urls.reduce((said, url, index) => said.split(url).join(`<bridge#${String(index)}>`), text);

  return {
    recorded,
    tokenFor(bridge: number, itemId: string, writes?: string[]): { url: string; token: string } {
      const address = writes === undefined ? bridges[bridge]!.tokenFor(itemId) : bridges[bridge]!.tokenFor(itemId, writes as never);
      recorded.steps.push({ tokenFor: { bridge, itemId, ...(writes === undefined ? {} : { writes }) }, address: JSON.parse(named(JSON.stringify(address))) as unknown });
      return address;
    },
    async post(bridge: number, body: string, options: { token?: string | null; method?: string; path?: string } = {}): Promise<void> {
      const method = options.method ?? "POST";
      const path = options.path ?? "/agent-write";
      const authorization = options.token === null ? undefined : `Bearer ${options.token ?? ""}`;
      const post: Step["post"] = { bridge, method, path, ...(authorization === undefined ? {} : { authorization }), body };
      const url = urls[bridge]!.replace("/agent-write", path);
      try {
        const response = await fetch(url, {
          method,
          headers: { "content-type": "application/json", ...(authorization === undefined ? {} : { authorization }) },
          ...(method === "GET" ? {} : { body }),
        });
        recorded.steps.push({ post, status: response.status, answer: JSON.parse(await response.text()) as unknown });
      } catch {
        recorded.steps.push({ post, unreachable: true });
      }
    },
    async close(bridge: number): Promise<void> {
      await bridges[bridge]!.close();
      open.splice(open.indexOf(bridges[bridge]!), 1);
      recorded.steps.push({ close: bridge });
    },
  };
}

const write = (tool: string, args: unknown = {}): string => JSON.stringify({ tool, args });

it("records the bridge's credentials and refusals for the Rust core's bridge", async () => {
  const cases: Case[] = [];

  {
    // A credential minted for some writes opens those alone, and tells the handler which (EO-717).
    const run = await recording("a scoped credential opens its writes alone", 1, { returns: NOTED });
    const scoped = run.tokenFor(0, "item-1", ["memory_note"]);
    await run.post(0, write("memory_note", { scope: "project", text: "A fact." }), { token: scoped.token });
    for (const tool of ["comment", "attachment_add", "repository_checkout", "skill_read", "module_change_prepare"]) await run.post(0, write(tool), { token: scoped.token });
    // A skill tool's refusal says why (EO-732).
    for (const tool of SKILL_WRITE_TOOLS) await run.post(0, write(tool), { token: scoped.token });
    // The list is signed: one widened by hand is not a credential this bridge minted.
    await run.post(0, write("comment", { body: "x" }), { token: scoped.token.replace("~memory_note.", "~memory_note,comment.") });
    const review = run.tokenFor(0, "item-1", ["memory_note", ...SKILL_WRITE_TOOLS]);
    await run.post(0, write("skill_patch", { slug: "s" }), { token: review.token });
    const plain = run.tokenFor(0, "item-1");
    await run.post(0, write("comment", { body: "x" }), { token: plain.token });
    cases.push(run.recorded);
  }

  {
    const run = await recording("a write is answered with the handler's answer, for the item its credential names", 1, { returns: NOTED });
    const address = run.tokenFor(0, "item-1");
    await run.post(0, write("memory_note", { scope: "project", text: "A fact." }), { token: address.token });
    await run.post(0, JSON.stringify({ tool: "comment" }), { token: run.tokenFor(0, "item-2").token });
    cases.push(run.recorded);
  }

  {
    // Nothing opens to a credential it did not mint, one for another item, or one from a bridge that has gone.
    const run = await recording("nothing opens to a forged, foreign, swapped or orphaned credential", 2, { returns: NOTED });
    run.tokenFor(0, "item-1");
    const forItem2 = run.tokenFor(0, "item-2").token;
    const elsewhere = run.tokenFor(1, "item-1").token;
    await run.post(0, write("comment", { body: "x" }), { token: `item-1.${"0".repeat(64)}` });
    await run.post(0, write("comment", { body: "x" }), { token: elsewhere });
    await run.post(0, write("comment", { body: "x" }), { token: `item-1.${forItem2.slice(forItem2.lastIndexOf(".") + 1)}` });
    await run.post(0, write("comment", { body: "x" }), { token: "item-1" });
    await run.post(0, write("comment", { body: "x" }), { token: ".abc" });
    await run.post(0, write("comment", { body: "x" }), { token: null });
    await run.close(1);
    const address = run.tokenFor(0, "item-1");
    await run.close(0);
    await run.post(0, write("comment", { body: "x" }), { token: address.token });
    cases.push(run.recorded);
  }

  {
    // A request for a tool that does not write, a body it cannot read, or the wrong door.
    const run = await recording("what is not a write is refused without asking the handler", 1, { returns: NOTED });
    const { token } = run.tokenFor(0, "item-1");
    await run.post(0, write("item_detail"), { token });
    await run.post(0, "not json", { token });
    await run.post(0, JSON.stringify(["comment"]), { token });
    await run.post(0, JSON.stringify({ args: {} }), { token });
    await run.post(0, write("comment"), { token, path: "/elsewhere" });
    await run.post(0, "", { token, method: "GET" });
    await run.post(0, JSON.stringify({ tool: "comment", args: { body: "x".repeat(1024 * 1024) } }), { token });
    cases.push(run.recorded);
  }

  {
    // A handler that threw wrote nothing, and says so rather than leaving the tool to guess.
    const run = await recording("a handler that threw wrote nothing", 1, { throws: "the record is unreachable" });
    await run.post(0, write("memory_note"), { token: run.tokenFor(0, "item-1").token });
    cases.push(run.recorded);
  }

  holdTo("ported-write-bridge.json", { cases });
});
