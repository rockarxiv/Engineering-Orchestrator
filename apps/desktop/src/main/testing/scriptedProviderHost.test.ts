import { appendFileSync, chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import type { AgentEvent } from "@eo/core";
import { ProviderHost, rustClaudeProvider, rustCodexProvider } from "../providers/rustProvider.js";
import { removeScratch } from "./scratch.js";

/**
 * The scripted provider host (testing/scriptedProviderHost.mjs, rust/W7D.md H1), driven by the
 * client that drives `eo-provider-host` (providers/rustProvider.ts): each scripted turn read
 * back as the events it scripts, on either backend's way of reading (Claude's `read`/`over`,
 * Codex's `pull`), stepped when a step directory is given, and nothing invented where the script
 * says nothing. The Rust supervisor's client (W7d's S4) speaks the same protocol to it.
 *
 * Started through a `#!/bin/sh` wrapper, as `ProviderHost.at` starts an executable: POSIX only.
 */
const here = dirname(fileURLToPath(import.meta.url));
const HOST = join(here, "scriptedProviderHost.mjs");
const posix = process.platform !== "win32";

let scratch = "";
let hosts = 0;
beforeAll(() => {
  scratch = mkdtempSync(join(tmpdir(), "eo-scripted-host-"));
});
afterAll(() => removeScratch(scratch));

/** A host of its own on `script`: a wrapper per host, since `ProviderHost.at` keeps one per binary. */
function hostFor(script: unknown, options: { step?: string } = {}): { host: ProviderHost; log: string } {
  hosts += 1;
  const scriptPath = join(scratch, `script-${String(hosts)}.json`);
  const log = join(scratch, `log-${String(hosts)}.jsonl`);
  writeFileSync(scriptPath, JSON.stringify(script));
  const wrapper = join(scratch, `host-${String(hosts)}`);
  const env = [`SCRIPTED_PROVIDER_SCRIPT="${scriptPath}"`, options.step === undefined ? `SCRIPTED_PROVIDER_LOG="${log}"` : `SCRIPTED_PROVIDER_STEP="${options.step}"`];
  writeFileSync(wrapper, `#!/bin/sh\nexport ${env.join(" ")}\nexec "${process.execPath}" "${HOST}" "$@"\n`);
  chmodSync(wrapper, 0o755);
  return { host: ProviderHost.at(wrapper), log };
}

const START = { instructions: "You are the implementer.", context: "EO-1: do the thing", cwd: "/tmp", signal: new AbortController().signal };

async function collect(stream: AsyncIterable<AgentEvent>): Promise<AgentEvent[]> {
  const events: AgentEvent[] = [];
  for await (const event of stream) events.push(event);
  return events;
}

const claudeTurn: AgentEvent[] = [
  { type: "thread_started", threadId: "session-1", model: "default" },
  { type: "output", text: "Looking at the item." },
  { type: "usage", scope: "session", tokensIn: 100, tokensOut: 20, turns: 1, costCents: 1, costMicrocents: 1_000_000 },
  { type: "result", data: { summary: "Did the work." } },
];
const codexTurn: AgentEvent[] = [
  { type: "thread_started", threadId: "thr-1", model: "gpt-6.1-sol" },
  { type: "output", text: '{"summary":"Did the work."}', schemaConstrained: true },
  { type: "result", data: { summary: "Did the work." } },
];

describe.skipIf(!posix)("the scripted provider host", () => {
  it("plays a Claude turn to its reader, then the next turn its kind matches, and logs what it was told", async () => {
    const { host, log } = hostFor({
      turns: [
        { backend: "claude", kind: "start", events: claudeTurn },
        { backend: "codex", events: codexTurn },
        { backend: "claude", kind: "resume", events: [{ type: "output", text: "Carried on." }] },
      ],
    });
    const provider = rustClaudeProvider(host);
    expect(await collect(provider.start(START))).toEqual(claudeTurn);
    expect(await collect(provider.resume("session-1", "carry on", { signal: new AbortController().signal }))).toEqual([{ type: "output", text: "Carried on." }]);
    // `done` is sent once the reader has read the end, so the host may write it down a moment later.
    const toldNow = () =>
      readFileSync(log, "utf8")
        .trim()
        .split("\n")
        .map((line) => JSON.parse(line) as { stdin?: { t: string; message?: string } });
    for (let wait = 0; toldNow().filter((entry) => entry.stdin?.t === "done").length < 2 && wait < 400; wait++) await new Promise((done) => setTimeout(done, 5));
    const told = toldNow();
    // The registration is sent when the host starts and again as the provider registers.
    expect(told.flatMap((entry) => (entry.stdin ? [entry.stdin.t] : []))).toEqual(["provider", "provider", "start", "read", "finish", "done", "resume", "read", "finish", "done"]);
    expect(told.find((entry) => entry.stdin?.t === "resume")?.stdin?.message).toBe("carry on");
  });

  it("plays a Codex turn event by event, as its reader pulls, with the one-shot skills answered", async () => {
    const { host } = hostFor({ turns: [{ backend: "claude", events: claudeTurn }, { backend: "codex", kind: "start", events: codexTurn }] });
    const sections: string[] = [];
    const provider = rustCodexProvider(host);
    expect(await collect(provider.start({ ...START, onSkillsSection: (section) => sections.push(section) }))).toEqual(codexTurn);
    expect(sections).toEqual([""]);
  });

  it("ends a turn with the error it scripts, and one it has no script for with an error that says so", async () => {
    const { host } = hostFor({ turns: [{ backend: "claude", kind: "start", events: [{ type: "output", text: "Halfway." }], error: { message: "The CLI went away." } }] });
    const provider = rustClaudeProvider(host);
    const seen: AgentEvent[] = [];
    await expect(
      (async () => {
        for await (const event of provider.start(START)) seen.push(event);
      })(),
    ).rejects.toThrow("The CLI went away.");
    expect(seen).toEqual([{ type: "output", text: "Halfway." }]);
    await expect(collect(provider.start(START))).rejects.toThrow("The scripted provider host has no claude start turn left to play.");
  });

  it("answers what a request names from the script, refuses what it does not, and says whether it is quiet", async () => {
    const { host } = hostFor({ turns: [], answers: { planUsage: { ok: true, windows: [] } } });
    expect(await host.request({ t: "planUsage", backend: "claude" })).toEqual({ ok: true, windows: [] });
    await expect(host.request({ t: "codexModels" })).rejects.toThrow("The scripted provider host has no answer scripted for codexModels.");
    expect(await host.quiet()).toMatchObject({ busy: 0 });
  });

  it("steps each event through the harness's release file, takes a steer while playing, and ends on an abort", async () => {
    const step = join(scratch, "step");
    mkdirSync(step, { recursive: true });
    const { host } = hostFor({ turns: [{ backend: "claude", kind: "start", events: claudeTurn }] }, { step });
    const controller = new AbortController();
    const stream = rustClaudeProvider(host).start({ ...START, signal: controller.signal });
    const iterator = (stream as AsyncIterable<AgentEvent>)[Symbol.asyncIterator]();
    const first = iterator.next();
    const own = join(step, "scripted-1");
    for (let wait = 0; !existsSync(join(own, "state")) && wait < 2000; wait++) await new Promise((done) => setTimeout(done, 5));
    appendFileSync(join(own, "release"), ".");
    expect(await first).toEqual({ done: false, value: claudeTurn[0] });
    expect(await (stream as { steer(message: string): Promise<boolean> }).steer("Mind the tests.")).toBe(true);
    controller.abort();
    await expect(iterator.next()).rejects.toMatchObject({ name: "AbortError" });
    const logged = readFileSync(join(own, "log.jsonl"), "utf8");
    expect(logged).toContain('"t":"steer"');
    expect(logged).toContain("Mind the tests.");
  });
});
