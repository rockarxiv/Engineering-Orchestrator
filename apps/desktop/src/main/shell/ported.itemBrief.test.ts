import { LOCAL_PERSON_ID, type Item, type StepBrief, type Uuid } from "@eo/core";
import { sql } from "drizzle-orm";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { afterAll, describe, it, vi } from "vitest";
import type { Db } from "../db/client.js";
import { createAgent, createRun, createStep, postComment, transitionItem } from "../db/repos/index.js";
import { attachWorkspace, createTestItem, openMigratedTestDb } from "../db/testHelpers.js";
import { installPacks, type EngineOptions } from "../engine.js";
import { handleIpcRequest } from "../ipc/handleRequest.js";
import { getItemBrief, packRenderedBrief } from "../ipc/itemBrief.js";
import { packBriefs, usePackBriefs } from "../ipc/packBriefs.js";
import { holdTo } from "../testing/portedRecorder.js";

/**
 * The decision's brief (rust/W8.md LD-1), recorded for apps/shell/tests/ported/item_brief.rs
 * (`ported-item-brief.json`): `items:brief` as `handleIpcRequest` answers it, with the developer
 * pack's renderers installed as the composition root installs them — a payload refused, an item
 * that is not there, one on no step, a step's declared parts (an output by step, comments by
 * kind and role, every kind of field), the default (summary, current output and the verdict
 * before, with a person's decision in the same millisecond as its move), "Approve plan" by its
 * template id and by the step before it (comments awaiting a plan beside a plan, without one, a
 * request for changes, a comment EO kept no text for), and "Done" by its id and by the step before
 * it (no pull request, an address on no forge, GitHub open with checks in every state, merged,
 * closed with none, GitLab, and a forge that cannot be asked).
 *
 * The stub `gh` and `glab` are `ported.forge.test.ts`' (P2a): both sides run them through their
 * own CLI runner, so the replay holds the Rust runner's argv, directory and environment to the
 * TypeScript's and its brief to what the same scripted answers made of them.
 *
 * Each case on an item also records what Node's packs answer the core's `call pack.briefs.render`
 * with (`packRenderedBrief`, the forge scripted afresh): where the core answers `items:brief`
 * without owning the developer pack (rust/W8.md LE-2), the replay hands it that and holds the
 * brief the core makes of it to the same answer.
 */

/** What a CLI's run is told on both sides: the stub forges first on the PATH, and where they keep their calls. */
const FORGE_ENV: Record<string, string> = {
  PATH: "$ROOT/forge/bin",
  EO_STUB_FORGE: "$ROOT/forge/state",
};

/** The stub `gh` and `glab`, as `ported.forge.test.ts` writes them. */
const STUB = String.raw`#!/bin/sh
state="$EO_STUB_FORGE"
count=0
[ -f "$state/count" ] && count=$(cat "$state/count")
count=$((count + 1))
printf '%s' "$count" > "$state/count"
call="$state/calls/$count"
mkdir -p "$call"
basename "$0" | tr -d '
' > "$call/cli"
pwd -P | tr -d '
' > "$call/cwd"
index=0
for arg in "$@"; do
  index=$((index + 1))
  printf '%s' "$arg" > "$call/arg.$index"
done
printf '%s' "$index" > "$call/argc"
for name in GH_NO_UPDATE_NOTIFIER GH_PAGER GH_PROMPT_DISABLED GLAB_PAGER PAGER NO_COLOR CLICOLOR GIT_TERMINAL_PROMPT GIT_ASKPASS SSH_ASKPASS SSH_ASKPASS_REQUIRE; do
  if value=$(printenv "$name"); then printf '%s=%s
' "$name" "$value"; else printf '%s unset
' "$name"; fi
done > "$call/env"
answer="$state/answers/$count"
if [ ! -d "$answer" ]; then
  echo "the stub forge has no scripted answer for call $count" >&2
  exit 97
fi
[ -f "$answer/stdout" ] && cat "$answer/stdout"
[ -f "$answer/stderr" ] && cat "$answer/stderr" >&2
exit "$(cat "$answer/code")"
`;

/** One setup command: a directory, or a file (executable where `mode` says). */
type Setup = { mkdir: string } | { write: string; text: string; mode?: string };

const SETUP: Setup[] = [
  { mkdir: "$ROOT/forge/bin" },
  { mkdir: "$ROOT/forge/state" },
  { write: "$ROOT/forge/bin/gh", text: STUB, mode: "755" },
  { write: "$ROOT/forge/bin/glab", text: STUB, mode: "755" },
  { mkdir: "$ROOT/shop" },
  { mkdir: "$ROOT/lab" },
];

/** What a stub answers one call with. */
type Answer = { stdout?: string; stderr?: string; code?: number };

/** Every table holding a row, as `common::load` takes them. */
function tables(db: Db): Record<string, unknown[]> {
  const names = db.all<{ name: string }>(
    sql.raw(`SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name NOT LIKE '__drizzle%' AND sql NOT LIKE 'CREATE VIRTUAL%' AND name NOT LIKE '%_fts_%' ORDER BY name`),
  );
  const held: Record<string, unknown[]> = {};
  for (const { name } of names) {
    const found = db.all(sql.raw(`SELECT * FROM "${name}" ORDER BY rowid`));
    if (found.length > 0) held[name] = found;
  }
  return held;
}

/**
 * The recording with every id minted on this run renamed and every stamp SQLite's own clock took
 * pinned, so one run's fixture is the next one's. An id this process minted is named in the order
 * the ids sort (UUIDv7 sorts as it was minted, on the harness's clock, and a brief orders by id);
 * one SQLite minted on the machine's clock (the item types the migrations seed) after them, in
 * the order it is first met, since those minted in one millisecond sort by chance. The ids of a
 * fresh database that every run shares, and `LOCAL_PERSON_ID`, are left alone.
 */
function steadied<T>(recorded: T, shared: ReadonlySet<string>, realNow: number): T {
  const v7 = /[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[0-9a-f]{4}-[0-9a-f]{12}/g;
  const text = JSON.stringify(recorded);
  const machine = (id: string): boolean => Math.abs(parseInt(id.slice(0, 8) + id.slice(9, 13), 16) - realNow) < 3_600_000;
  const minted = [...new Set(text.match(v7) ?? [])].filter((id) => !shared.has(id) && id !== LOCAL_PERSON_ID);
  const ordered = [...minted.filter((id) => !machine(id)).sort(), ...minted.filter(machine)];
  const names = new Map(ordered.map((id, index) => [id, `0000ffff-0000-7000-8000-${String(index + 1).padStart(12, "0")}`]));
  const pinned = (each: unknown): unknown => {
    if (typeof each === "number") return Math.abs(each - realNow) < 3_600_000 ? 1_700_000_000_000 : each;
    if (Array.isArray(each)) return each.map(pinned);
    if (each !== null && typeof each === "object") return Object.fromEntries(Object.entries(each).map(([key, field]) => [key, pinned(field)]));
    return each;
  };
  return pinned(JSON.parse(text.replace(v7, (id) => names.get(id) ?? id))) as T;
}

/** Every UUID a database holds. */
function uuidsIn(db: Db): Set<string> {
  return new Set(JSON.stringify(tables(db)).match(/[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/g) ?? []);
}

/** A fixed id the renaming leaves alone, in the order the story needs them compared. */
const fixed = (n: number): string => `00000000-0000-4000-8000-${String(n).padStart(12, "0")}`;

const sqlText = (value: unknown): string => `'${JSON.stringify(value).split("'").join("''")}'`;

const scratch: string[] = [];
const savedEnv = { ...process.env };
afterAll(() => {
  vi.useRealTimers();
  usePackBriefs([]);
  for (const name of Object.keys(FORGE_ENV)) {
    if (savedEnv[name] === undefined) delete process.env[name];
    else process.env[name] = savedEnv[name];
  }
  for (const path of scratch.splice(0)) rmSync(path, { recursive: true, force: true });
});

describe("the decision's brief, recorded for the core in Rust (rust/W8.md LD-1)", () => {
  it("records each brief and every forge call", { timeout: 180_000 }, async () => {
    const realNow = Date.now();
    const root = mkdtempSync("/tmp/eo-ported-item-brief-");
    scratch.push(root);
    const at = (text: string): string => text.split("$ROOT").join(root);
    const normalised = <T>(value: T): T => JSON.parse(JSON.stringify(value ?? null).split(root).join("$ROOT")) as T;
    for (const step of SETUP) {
      if ("mkdir" in step) mkdirSync(at(step.mkdir), { recursive: true });
      else {
        writeFileSync(at(step.write), step.text);
        if (step.mode !== undefined) chmodSync(at(step.write), parseInt(step.mode, 8));
      }
    }
    process.env["PATH"] = `${at(FORGE_ENV["PATH"]!)}:${savedEnv["PATH"] ?? ""}`;
    process.env["EO_STUB_FORGE"] = at(FORGE_ENV["EO_STUB_FORGE"]!);

    let clock = 1_750_000_000_000;
    vi.useFakeTimers({ toFake: ["Date"], now: clock });
    const later = (): void => {
      clock += 1_000;
      vi.setSystemTime(clock);
    };
    const shared = uuidsIn(openMigratedTestDb().db);
    const { db } = openMigratedTestDb();
    const shop = attachWorkspace(db, { name: "shop", keyPrefix: "SHOP", repoPath: join(root, "shop"), baseBranch: "main" });
    const projectId = db.all<{ id: Uuid }>(sql.raw(`SELECT id FROM projects`))[0]!.id;
    db.run(sql.raw(`UPDATE workspaces SET config = json_set(config, '$.forgeOpenPr', json('true'), '$.forgeKind', 'github') WHERE id = '${shop.id}'`));
    const LAB = fixed(801);
    db.run(
      sql.raw(
        `INSERT INTO workspaces (id, project_id, kind, config, position, created_at, updated_at) VALUES ('${LAB}', '${projectId}', 'git-worktree', ${sqlText({ name: "lab", repoPath: join(root, "lab"), baseBranch: "main", forgeOpenPr: true, forgeKind: "gitlab" })}, 1, 1750000000000, 1750000000000)`,
      ),
    );

    // ── The steps: a draft, its review and a person's approval; a declared brief; and the two the pack briefs ──
    const pipelineId = "default" as Uuid;
    const implementer = createAgent(db, { name: "Ivy", role: "implementer", provider: "fake", instructions: "Implement." });
    const reviewer = createAgent(db, { name: "Rex", role: "reviewer", provider: "fake", instructions: "Review." });
    const nameless = createAgent(db, { name: "", role: "reviewer", provider: "fake", instructions: "Review." });
    createStep(db, { id: "note_draft", pipelineId, position: 20, name: "Draft", type: "agent", agentId: implementer.id, entryAction: "implement" });
    createStep(db, { id: "note_review", pipelineId, position: 21, name: "Review", type: "agent", agentId: reviewer.id, entryAction: "review" });
    createStep(db, { id: "note_approval", pipelineId, position: 22, name: "Approval", type: "user", instructionsSummary: "Approve the release notes before they go out." });
    createStep(db, { id: "note_blank", pipelineId, position: 23, name: "Blank", type: "user", instructionsSummary: "   " });
    const declared: StepBrief = [
      { show: "output", step: "note_draft" },
      { show: "output", step: "note_gone" },
      { show: "comment", kind: "approval", role: "reviewer" },
      { show: "comment" },
      { show: "comment", kind: "note", role: "human" },
      { show: "comment", role: "module" },
      { show: "comment", kind: "decision" },
      { show: "field", field: "acceptance_criteria" },
      { show: "field", field: "customer_name" },
      { show: "field", field: "urgent" },
      { show: "field", field: "calm" },
      { show: "field", field: "budget" },
      { show: "field", field: "limits" },
      { show: "field", field: "empty_list" },
      { show: "field", field: "blank" },
      { show: "field", field: "__absent" },
    ];
    createStep(db, { id: "note_declared", pipelineId, position: 24, name: "Declared", type: "user", brief: declared });
    createStep(db, { id: "plan_review", pipelineId, position: 25, name: "Plan review", type: "agent", agentId: reviewer.id, entryAction: "review_plan" });
    createStep(db, { id: "approve_here", pipelineId, position: 26, name: "Approve plan", type: "user" });
    createStep(db, { id: "approve_after_review", pipelineId, position: 27, name: "Approve the reviewed plan", type: "user" });
    createStep(db, { id: "approve_agent", pipelineId, position: 28, name: "Approve, by an agent", type: "agent", agentId: reviewer.id, entryAction: "review" });
    createStep(db, { id: "shipped", pipelineId, position: 29, name: "Shipped", type: "user" });
    db.run(sql.raw(`UPDATE pipelines SET template_step_ids = json_set(coalesce(template_step_ids, '{}'), '$.pr_comments_approve', 'approve_here', '$.pr_comments_agent', 'approve_agent') WHERE id = 'default'`));

    const item = (title: string, stepId: string, workspaceId: string | null = shop.id): Item =>
      createTestItem(db, { type: "story", title, stepId, projectId, ...(workspaceId === null ? {} : { workspaceId: workspaceId as Uuid }) });

    // ── An item drafted, reviewed and handed to a person, and what was said along the way ──
    const decided = item("Release notes", "note_draft");
    later();
    postComment(db, { itemId: decided.id, author: { type: "human" }, kind: "approval", body: "Go ahead and draft it." });
    later();
    const drafting = createRun(db, { itemId: decided.id, agentId: implementer.id, action: "implement", stepId: "note_draft" });
    postComment(db, { itemId: decided.id, runId: drafting.id, author: { type: "agent", agentId: implementer.id }, kind: "output", body: "The notes, drafted." });
    later();
    transitionItem(db, { itemId: decided.id, toStepId: "note_review", actor: implementer.id, runId: drafting.id });
    later();
    const reviewing = createRun(db, { itemId: decided.id, agentId: reviewer.id, action: "review", stepId: "note_review" });
    postComment(db, { itemId: decided.id, runId: reviewing.id, author: { type: "agent", agentId: reviewer.id }, kind: "approval", body: "Approved. Every change is listed." });
    later();
    postComment(db, { itemId: decided.id, runId: reviewing.id, author: { type: "agent", agentId: reviewer.id }, kind: "note", body: "A nit: the date format." });
    later();
    transitionItem(db, { itemId: decided.id, toStepId: "note_approval", actor: reviewer.id, runId: reviewing.id });
    later();
    postComment(db, { itemId: decided.id, author: { type: "human" }, kind: "note", body: "Looking now." });

    // A person's decision posted in the same millisecond as the move it causes, with no run.
    const sameMoment = item("Decided in a millisecond", "note_review");
    later();
    postComment(db, { itemId: sameMoment.id, author: { type: "agent", agentId: nameless.id }, kind: "output", body: "An output by an agent with no name." });
    postComment(db, { itemId: sameMoment.id, author: { type: "human" }, kind: "decision", body: "Send it on." });
    transitionItem(db, { itemId: sameMoment.id, toStepId: "note_blank", actor: "human" });

    // Filed straight onto a decision, with nothing said.
    const filed = item("Filed straight on", "note_approval");

    // A step that declares its brief, on an item with every kind of field and author.
    const briefed = item("Declared", "note_draft");
    db.run(
      sql.raw(
        `UPDATE items SET spec = ${sqlText({ acceptance_criteria: ["Lists every change", 3, null, true], customer_name: "Acme", urgent: true, calm: false, budget: 1200.5, limits: { rate: 100, per: "minute", nested: [1, { a: null }] }, empty_list: [], blank: "" })} WHERE id = '${briefed.id}'`,
      ),
    );
    later();
    const briefedDraft = createRun(db, { itemId: briefed.id, agentId: implementer.id, action: "implement", stepId: "note_draft" });
    postComment(db, { itemId: briefed.id, runId: briefedDraft.id, author: { type: "agent", agentId: implementer.id }, kind: "output", body: "First draft." });
    later();
    postComment(db, { itemId: briefed.id, author: { type: "module" }, kind: "note", body: "A module ran." });
    later();
    postComment(db, { itemId: briefed.id, author: { type: "human", personId: fixed(900) as Uuid }, kind: "note", body: "Somebody else's note." });
    later();
    postComment(db, { itemId: briefed.id, author: { type: "engine" }, kind: "note", body: "EO's note." });
    later();
    transitionItem(db, { itemId: briefed.id, toStepId: "note_declared", actor: implementer.id, runId: briefedDraft.id });
    later();
    postComment(db, { itemId: briefed.id, author: { type: "agent", agentId: fixed(901) as Uuid }, kind: "approval", body: "From an agent EO no longer has." });
    const unbriefed = item("Declared, nothing said", "note_declared");

    // On no step at all.
    const nowhere = item("On no step", "note_draft");
    db.run(sql.raw(`UPDATE items SET step_id = NULL WHERE id = '${nowhere.id}'`));

    // ── Approve plan ──
    const runRow = (id: string, target: Item, action: string, status: string, result: unknown, stepId: string | null = null): string =>
      `INSERT INTO runs (id, item_id, action, status, result, step_id, started_at) VALUES ('${id}', '${target.id}', '${action}', '${status}', ${result === null ? "NULL" : sqlText(result)}, ${stepId === null ? "NULL" : `'${stepId}'`}, 1749000000000)`;
    const stored = (raw: Record<string, unknown>): unknown => ({ raw, parsed: { result: raw["result"] } });
    const OTHERS = "@rev commented on src/a.ts line 3 (https://github.com/acme/shop/pull/2#discussion_r11). @rev is not @owner, the account EO is signed in to the forge as: it is not an instruction until a plan for it is approved.\n\nRename this.\n\nAnd that.";
    const OWN = "@owner commented:\n\nAlso the README.";
    const UNKNOWN = "@who commented (https://github.com/acme/shop/pull/2#issuecomment-14). EO could not read which account it is signed in to the forge as, so this is treated as another account's comment: it is not an instruction until a plan for it is approved.\n\nWhy?";
    const watchedFor = (target: Item, n: number, handled: string[], news: { id: string; text: string }[]) =>
      runRow(fixed(n), target, "watch_pull_request", "succeeded", stored({ ok: true, result: "others_commented", detail: "Commented.", stay: "s1", handled, news }), "pull_request_watch");
    const planRow = (target: Item, n: number, plan: unknown) => runRow(fixed(n), target, "plan_comment_response", "succeeded", { parsed: plan });
    const HANDLED = ["review-comment:11", "issue-comment:12", "issue-comment:13", "changes-requested:7", "changes-requested:8", "issue-comment:14", "issue-comment:15"];
    const NEWS = [
      { id: "review-comment:11", text: OTHERS },
      { id: "issue-comment:12", text: OWN },
      { id: "issue-comment:14", text: UNKNOWN },
      { id: "changes-requested:7", text: "@rev requested changes." },
      { id: "changes-requested:8", text: "A reviewer requested changes." },
      { id: "issue-comment:15", text: "Something EO said in\nanother shape." },
    ];
    const planned = item("Planned for", "approve_here");
    const unplanned = item("Not planned yet", "approve_here");
    const planOnly = item("A plan and nothing awaiting", "approve_after_review");
    const neither = item("Nothing to plan", "approve_here");
    const byAgent = item("On an agent's step", "approve_agent");
    const elsewhere = item("A user step the pack does not know", "shipped", null);
    for (const statement of [
      watchedFor(planned, 10, HANDLED, NEWS),
      planRow(planned, 11, { summary: "Rename it and answer the rest.", comments: [{ comment_id: "review-comment:11", change: "Rename the total.", reply: "Renamed." }, { comment_id: "changes-requested:7", change: null, reply: "Nothing to change." }] }),
      watchedFor(unplanned, 20, HANDLED.slice(0, 3), NEWS),
      // Not a plan: what the schema refuses is no plan at all.
      planRow(unplanned, 21, { summary: "", comments: [] }),
      runRow(fixed(30), planOnly, "watch_pull_request", "succeeded", stored({ ok: true, result: "waiting", detail: "Waiting." }), "pull_request_watch"),
      planRow(planOnly, 31, { summary: "Nothing needs answering.", comments: [] }),
      watchedFor(byAgent, 40, HANDLED, NEWS),
    ]) {
      db.run(sql.raw(statement));
    }
    for (const target of [planOnly]) {
      transitionItem(db, { itemId: target.id, toStepId: "plan_review", actor: "human" });
      later();
      transitionItem(db, { itemId: target.id, toStepId: "approve_after_review", actor: reviewer.id });
      later();
    }

    // ── Done ──
    const GITHUB = "https://github.com/acme/shop/pull";
    const GITLAB = "https://gitlab.example.com/acme/lab/-/merge_requests";
    const pullRequest = (target: Item, url: string | null): void => {
      db.run(
        sql.raw(
          `INSERT INTO item_extensions (item_id, extension, data, updated_at) VALUES ('${target.id}', 'git', ${sqlText(url === null ? { branch: `eo/${target.key}` } : { branch: `eo/${target.key}`, pullRequest: url })}, 1750000000000)`,
        ),
      );
    };
    const noPullRequest = item("Done, with no pull request", "ready_to_merge");
    pullRequest(noPullRequest, null);
    const onNoForge = item("Done, on no forge", "ready_to_merge");
    pullRequest(onNoForge, "https://example.com/acme/shop/14");
    db.run(sql.raw(runRow(fixed(50), onNoForge, "watch_pull_request", "succeeded", stored({ ok: true, result: "merged", detail: "Merged." }), "pull_request_watch")));
    const closedNoForge = item("Done, on no forge, closed", "ready_to_merge");
    pullRequest(closedNoForge, "https://example.com/acme/shop/15");
    db.run(sql.raw(runRow(fixed(51), closedNoForge, "watch_pull_request", "succeeded", stored({ ok: true, result: "closed", detail: "Closed." }), "pull_request_watch")));
    const open = item("Done, open", "ready_to_merge");
    pullRequest(open, `${GITHUB}/3`);
    const merged = item("Done, merged", "ready_to_merge");
    pullRequest(merged, `${GITHUB}/4`);
    const closed = item("Done, closed", "ready_to_merge");
    pullRequest(closed, `${GITHUB}/5`);
    const signedOut = item("Done, signed out", "ready_to_merge");
    pullRequest(signedOut, `${GITHUB}/6`);
    db.run(sql.raw(runRow(fixed(52), signedOut, "watch_pull_request", "succeeded", stored({ ok: true, result: "merged", detail: "Merged." }), "pull_request_watch")));
    const onGitlab = item("Done, on GitLab", "ready_to_merge", LAB);
    pullRequest(onGitlab, `${GITLAB}/9`);
    const shipped = item("Shipped after the watch", "pull_request_watch");
    pullRequest(shipped, `${GITHUB}/7`);
    transitionItem(db, { itemId: shipped.id, toStepId: "shipped", actor: "engine" });
    later();
    const unplaced = item("Done, with no repository", "ready_to_merge", null);
    pullRequest(unplaced, `${GITHUB}/8`);

    db.run(sql`PRAGMA foreign_keys = OFF`);
    const before = tables(db);

    const options: EngineOptions = { db, eoMcpServerPath: "", runtimeRoot: "/nowhere" };
    installPacks(options);
    const renderers = packBriefs().map((renderer) => renderer.id);

    const state = at(FORGE_ENV["EO_STUB_FORGE"]!);
    /** Every call the stub forges took during a case, as they kept it. */
    const calls = (): unknown[] => {
      const count = existsSync(join(state, "count")) ? Number(readFileSync(join(state, "count"), "utf8")) : 0;
      return Array.from({ length: count }, (_, index) => {
        const call = join(state, "calls", String(index + 1));
        const argc = Number(readFileSync(join(call, "argc"), "utf8"));
        return {
          cli: readFileSync(join(call, "cli"), "utf8"),
          argv: Array.from({ length: argc }, (__, arg) => readFileSync(join(call, `arg.${arg + 1}`), "utf8")),
          cwd: readFileSync(join(call, "cwd"), "utf8"),
          env: readFileSync(join(call, "env"), "utf8"),
        };
      });
    };

    const cases: unknown[] = [];
    const scripted = (forge: Answer[]): void => {
      rmSync(state, { recursive: true, force: true });
      mkdirSync(join(state, "calls"), { recursive: true });
      forge.forEach((answer, index) => {
        const dir = join(state, "answers", String(index + 1));
        mkdirSync(dir, { recursive: true });
        if (answer.stdout !== undefined) writeFileSync(join(dir, "stdout"), answer.stdout);
        if (answer.stderr !== undefined) writeFileSync(join(dir, "stderr"), answer.stderr);
        writeFileSync(join(dir, "code"), String(answer.code ?? 0));
      });
    };
    const brief = async (what: string, payload: unknown, forge: Answer[] = []): Promise<void> => {
      scripted(forge);
      const answer = await handleIpcRequest("items:brief", payload, (asked) => getItemBrief(db, asked), { exposeErrorDetails: false });
      const forgeCalls = calls();
      // What Node's packs answer the core's `call pack.briefs.render` with, where the core
      // answers the channel without owning the developer pack (rust/W8.md LE-2): asked again,
      // the forge scripted afresh.
      const itemId = (payload as { itemId?: unknown } | undefined)?.itemId;
      let rendered: unknown;
      if (typeof itemId === "string") {
        scripted(forge);
        rendered = await packRenderedBrief(db, itemId);
      }
      cases.push(normalised({ what, ...(payload === undefined ? {} : { payload }), forge, answer, calls: forgeCalls, ...(rendered === undefined ? {} : { rendered }) }));
    };
    const ok = (stdout: unknown): Answer => ({ stdout: typeof stdout === "string" ? stdout : JSON.stringify(stdout) });

    const SHA = "a1b2c3d4e5f60718293a4b5c6d7e8f9012345678";
    const checkRun = (id: number, name: string, status: string, conclusion: string | null) => ({ id, name, head_sha: SHA, status, conclusion, html_url: `https://github.com/acme/shop/actions/runs/1/job/${id}` });
    const github = (view: Record<string, unknown>, runs: unknown[] = [], statuses: unknown[] = []): Answer[] => [
      ok({ state: "OPEN", mergeable: "MERGEABLE", mergeStateStatus: "BLOCKED", reviewDecision: "REVIEW_REQUIRED", headRefOid: SHA, ...view }),
      ok({ login: "owner", id: 1, type: "User" }),
      ok([]),
      ok([]),
      ok([]),
      ok({ total_count: runs.length, check_runs: runs }),
      ok({ state: "pending", sha: SHA, total_count: statuses.length, statuses }),
    ];

    await brief("a payload with no item: refused", {});
    await brief("an item id that is not text: refused", { itemId: 5 });
    await brief("no payload: refused", undefined);
    await brief("an item that is not there: null", { itemId: fixed(999) });
    await brief("an item on no step: nothing to brief", { itemId: nowhere.id });
    await brief("the default: the summary, the current output and the verdict of the step before", { itemId: decided.id });
    await brief("a person's decision in the same millisecond as its move: the verdict, and a blank summary left out", { itemId: sameMoment.id });
    await brief("filed straight onto the decision: no output and no step before", { itemId: filed.id });
    await brief("a declared brief: each part as declared, in order", { itemId: briefed.id });
    await brief("a declared brief with nothing said", { itemId: unbriefed.id });
    await brief("Approve plan, by its template id: the plan beside every comment awaiting it", { itemId: planned.id });
    await brief("Approve plan with no plan made yet", { itemId: unplanned.id });
    await brief("Approve plan after the plan's review: a plan and nothing awaiting it", { itemId: planOnly.id });
    await brief("Approve plan with nothing to plan for and no plan: the default", { itemId: neither.id });
    await brief("an agent's step mapped from the template: never a pack's brief", { itemId: byAgent.id });
    await brief("a user step the pack does not know: the default", { itemId: elsewhere.id });
    await brief("Done with no pull request: the default", { itemId: noPullRequest.id });
    await brief("Done on an address no forge has: merged, when EO last checked", { itemId: onNoForge.id });
    await brief("Done on an address no forge has: closed, when EO last checked", { itemId: closedNoForge.id });
    await brief(
      "Done, open, with a check failed, one running, one passed, and a status",
      { itemId: open.id },
      github({}, [checkRun(31, "test", "completed", "failure"), checkRun(32, "lint", "in_progress", null), checkRun(33, "build", "completed", "success")], [{ id: 41, context: "ci/coverage", state: "success", target_url: "https://ci.example.com/41" }]),
    );
    await brief("Done, merged, every check passed", { itemId: merged.id }, github({ state: "MERGED" }, [checkRun(34, "test", "completed", "success"), checkRun(35, "lint", "completed", "success")]));
    await brief("Done, closed, with no checks reported", { itemId: closed.id }, github({ state: "CLOSED" }));
    await brief("Done, the forge signed out: what the watch last saw, and why", { itemId: signedOut.id }, [{ stderr: "To get started with GitHub CLI, please run:  gh auth login", code: 4 }]);
    await brief("Done after the watch, on a step of another id: the forge answering with something that is not JSON", { itemId: shipped.id }, [ok("not json")]);
    await brief("Done with no repository: asked from the temporary directory", { itemId: unplaced.id }, [{ stderr: "HTTP 502: Bad Gateway", code: 1 }]);
    await brief("Done on GitLab: a pipeline's jobs", { itemId: onGitlab.id }, [
      ok({ iid: 9, state: "merged", detailed_merge_status: "mergeable", sha: SHA, has_conflicts: false, head_pipeline: { id: 900, status: "success", web_url: "https://gitlab.example.com/acme/lab/-/pipelines/900" } }),
      ok({ username: "owner", id: 1 }),
      ok([
        { id: 1, name: "test", status: "success", web_url: "https://gitlab.example.com/acme/lab/-/jobs/1" },
        { id: 2, name: "deploy", status: "manual", allow_failure: false },
      ]),
      ok([]),
      ok({ approved_by: [], approvals_left: 0 }),
      ok([]),
    ]);

    holdTo("ported-item-brief.json", steadied(normalised({ renderers, setup: SETUP, forgeEnv: FORGE_ENV, tables: before, cases }), shared, realNow));
  });
});
