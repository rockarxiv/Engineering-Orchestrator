import { mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, relative } from "node:path";
import { moduleReadinessRefusal, type ModuleManifest } from "@eo/core";
import { afterAll, describe, it } from "vitest";
import { resolveModuleRun } from "../modules/readiness.js";
import { storeReference, storeVariable, trialScopeOf, type ModuleSecretsOptions } from "../modules/secrets.js";
import { previewBuiltinRunner } from "../preview.js";
import type { BuiltinContext } from "../supervisor/builtins.js";
import { isOutOfMemoryStop, outOfMemoryStop } from "../supervisor/outOfMemory.js";
import type { RunOutOfMemory } from "../process/runScope.js";
import { holdTo } from "../testing/portedRecorder.js";

/**
 * The pure parts of S8 (rust/W7D.md): what a run that ran out of memory says (`outOfMemory.ts`),
 * what a preview of a builtin reports (`previewBuiltinRunner`), and what a module step's run reads
 * of its environment on a step and on a trial's redirected step, and refuses with
 * (`resolveModuleRun` over `environmentFor`, `moduleReadinessRefusal`), for
 * apps/shell/tests/ported/builtins.rs (`ported-builtins.json`).
 */

const reports: RunOutOfMemory[] = [];
for (const limitReached of [true, false, null] as const) {
  for (const killed of [
    null,
    { pid: 4242, name: "node", how: "kernel" as const },
    { pid: 17, name: "cargo build", how: "ranked" as const },
    { pid: 1_000_123, name: "moduleHost.mjs", how: "launched" as const },
  ]) {
    reports.push({ runId: "run-1", unit: "eo-run-1.scope", memoryMaxMb: 12_288, limitReached, killed } as RunOutOfMemory);
  }
}
reports.push({ runId: "run-2", unit: "eo-run-2.scope", memoryMaxMb: 512, limitReached: true, killed: null } as RunOutOfMemory);
reports.push({ runId: "run-3", unit: "eo-run-3.scope", memoryMaxMb: 1_234_567, limitReached: false, killed: null } as RunOutOfMemory);

const limits = [
  { setting: null, totalMb: 16_384, globalConcurrency: 1 },
  { setting: null, totalMb: 65_536, globalConcurrency: 4 },
  { setting: 2048, totalMb: 8192, globalConcurrency: 2 },
];

const scratch = mkdtempSync(join(tmpdir(), "eo-ported-builtins-"));
afterAll(() => rmSync(scratch, { recursive: true, force: true }));

/** Every file under `root`, as the replay writes it back. */
function filesUnder(root: string): { path: string; text: string }[] {
  const files: { path: string; text: string }[] = [];
  const walk = (directory: string): void => {
    for (const name of readdirSync(directory).sort()) {
      const path = join(directory, name);
      if (statSync(path).isDirectory()) walk(path);
      else files.push({ path: relative(root, path), text: readFileSync(path, "utf8") });
    }
  };
  walk(root);
  return files;
}

describe("S8's pure parts, recorded for the Rust core", () => {
  it("are what the TypeScript answers", async () => {
    const outOfMemory = [];
    for (const report of reports) {
      for (const who of ['"5c1d…"', "Implementer"]) {
        for (const limit of limits) outOfMemory.push({ report, who, limit, said: outOfMemoryStop(report, who, limit) });
      }
    }
    const stops = ["Ran out of memory: x", "ran out of memory: x", "Ran out of memory:", "", "The run failed", null, undefined].map((error) => ({
      error: error ?? null,
      stop: isOutOfMemoryStop(error),
    }));

    const previews = [];
    for (const [action, results] of [
      ["open_pull_request", ["opened", "failed"]],
      ["wait_until", ["reached", "failed"]],
      ["create_worktree", []],
      ["create_worktree", null],
    ] as const) {
      const reported: string[] = [];
      const context = { report: (text: string) => reported.push(text) } as unknown as BuiltinContext;
      const outcome = await previewBuiltinRunner(action, results)(context);
      previews.push({ action, results, reported, outcome });
    }

    // A module step's environment: the shared values, a step's own, and a trial's redirect.
    const root = join(scratch, "user-data");
    const options: ModuleSecretsOptions = {
      directory: join(root, "module-secrets"),
      store: {
        isAvailable: () => false,
        encrypt: () => {
          throw new Error("no keychain here");
        },
        decrypt: () => {
          throw new Error("no keychain here");
        },
      } as unknown as ModuleSecretsOptions["store"],
    };
    storeVariable(options, "REGION", "eu-west-1");
    storeVariable(options, "TOKEN", "shared-token");
    storeVariable(options, "ONLY_SHARED", "everywhere");
    storeVariable(options, "TOKEN", "step-token", "deploy");
    storeVariable(options, "REGION", "us-east-1", "deploy");
    storeVariable(options, "TOKEN", "trial-token", trialScopeOf("deploy"));
    storeReference(options, "FROM_ENV", "EO_PORTED_BUILTINS_NEVER_SET");
    mkdirSync(join(options.directory), { recursive: true });
    writeFileSync(join(options.directory, "variable-BROKEN.json"), "{ not json");
    const files = filesUnder(root);
    const declared = ["TOKEN", "REGION", "ONLY_SHARED", "FROM_ENV", "BROKEN", "MISSING"];
    const environments = [];
    for (const step of [null, { stepId: null }, { stepId: "deploy" }, { stepId: "deploy", trialScope: trialScopeOf("deploy") }, { stepId: "other", trialScope: trialScopeOf("other") }]) {
      for (const needs of [declared, ["TOKEN", "REGION"], ["ONLY_SHARED"], []]) {
        const manifest = { needs: { bin: [], env: needs } } as unknown as ModuleManifest;
        const resolved = resolveModuleRun(manifest, { secrets: options, ...(step === null ? {} : { step }), cwd: scratch });
        environments.push({ step, needs, resolved, refusal: moduleReadinessRefusal("Deploy", resolved.readiness) });
      }
    }
    holdTo("ported-builtins.json", { outOfMemory, stops, previews, files, environments });
  });
});
