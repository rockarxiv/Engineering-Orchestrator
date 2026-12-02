import type { CustomModule, Item, ModuleCreation, StepInputs, Uuid } from "@eo/core";
import { builtinResults, isBuiltinAction } from "@eo/core";
import type { Db } from "../db/client.js";
import { createRun, getItem, getModule, updateRun, type CreateRunInput } from "../db/repos/index.js";
import { postModuleAttachment, postModuleComment } from "../modules/moduleComments.js";
import { trialGrantRefusal } from "../modules/registry.js";
import type { ModuleHostLauncher } from "../modules/runModule.js";
import { recordFor } from "../record/localRecord.js";
import type { ItemRecord } from "../record/record.js";
import { registry } from "../registry.js";
import type { RunFileStore } from "../supervisor/runAttachments.js";
import type { BuiltinOutcome } from "../supervisor/builtins.js";
import { resolveItemWorkspace } from "../supervisor/workspaceResolution.js";
import type { InstalledPacks } from "../engine.js";

/**
 * What the Rust core's builtin and module steps still ask of this process while it owns the loop
 * (rust/W7D.md, S8), as answers to its `ask` of `pack` (`shell/coreLoop.ts`).
 *
 * The steps themselves are the core's: the run row, the transcript, the result's route, a watch's
 * checks, and a module's host on the core's own launcher. What stays here is what only this
 * process can do until W5 and W8 move it: a pack's own functions (`open_pull_request` and the
 * rest) run against the pack's workspace kinds, the registry's word on which actions are
 * functions, a module's trial grant, its `ctx.workspace` snapshot (which asks git for a forge
 * where the repository names none), and the three writes a module asks for — a comment, a file
 * and an item — through the record that owns the item.
 */
export interface ModuleStepDeps {
  db: Db;
  installed: InstalledPacks["installed"];
  moduleLauncher?: ModuleHostLauncher | undefined;
  /** Where a file a module attaches is kept (EO-414). */
  artifactStore?: RunFileStore | undefined;
  /** Who a module's creation is asked of (EO-433); this database where absent. */
  record?: Pick<ItemRecord, "createItemFromModule"> | undefined;
}

function requireItem(db: Db, itemId: unknown): Item {
  const item = getItem(db, String(itemId) as Uuid);
  if (!item) throw new Error(`item ${String(itemId)} not found`);
  return item;
}

function requireModule(db: Db, moduleId: unknown): CustomModule {
  const module = getModule(db, String(moduleId));
  if (!module) throw new Error(`module ${String(moduleId)} not found`);
  return module;
}

export function moduleStepAnswers(deps: ModuleStepDeps): Record<string, (args: Record<string, unknown>, signal: AbortSignal) => unknown> {
  const { db, installed } = deps;
  return {
    // `isBuiltinAction(registry, action)` and `builtinResults(registry, action)`.
    "registry.builtin": ({ action }) => {
      const named = typeof action === "string" ? action : null;
      return { builtin: isBuiltinAction(registry, named), results: builtinResults(registry, named) };
    },
    // A pack's own function, run here with its context: the transcript is handed back with the
    // outcome, a check's row is made here when the function names it first (`ensureRun`, with the
    // row the core would have made), and the directory it prepared is said so the run keeps it.
    "builtins.run": async ({ action, itemId, runId, inputs, ensure }, signal) => {
      const runner = installed.builtins[String(action)];
      const lines: string[] = [];
      let cwd: string | null = null;
      let ensured = false;
      if (runner === undefined) {
        return { outcome: { ok: false, reason: `"${String(action)}" is not one of EO's built-in functions.` }, lines, cwd, ensured };
      }
      const item = requireItem(db, itemId);
      const row = (ensure ?? null) as (CreateRunInput & { startedAt: number }) | null;
      const outcome: BuiltinOutcome = await runner({
        db,
        item,
        runId: String(runId) as Uuid,
        signal,
        report: (text) => {
          lines.push(text);
        },
        prepareWorkspace: async (forItem, forAction, request) => {
          const slug = resolveItemWorkspace(db, forItem).kind;
          const kind = installed.kinds.get(slug);
          if (kind === undefined) {
            return { ok: false, reason: `"${String(action)}" cannot prepare a "${slug}" workspace: that kind is the core's, and a pack's function works in its own pack's.` };
          }
          const prepared = await kind.prepare(forItem, forAction, { ...request, signal });
          if (prepared.ok) {
            cwd = prepared.workspace.cwd;
            if (row === null || ensured) updateRun(db, String(runId) as Uuid, { cwd });
          }
          return prepared;
        },
        ...(row === null
          ? {}
          : {
              ensureRun: () => {
                if (ensured) return;
                const { startedAt, ...input } = row;
                createRun(db, { ...input, ...(cwd === null ? {} : { cwd }) });
                updateRun(db, String(runId) as Uuid, { startedAt });
                ensured = true;
              },
            }),
        ...(inputs !== undefined && inputs !== null ? { inputs: inputs as StepInputs } : {}),
      }).catch((error: unknown) => ({ ok: false as const, reason: error instanceof Error ? error.message : String(error) }));
      return { outcome, lines, cwd, ensured };
    },
    // `trialGrantRefusal(db, module, item)` (EO-583).
    "modules.trialGrantRefusal": ({ moduleId, itemId }) => trialGrantRefusal(db, requireModule(db, moduleId), requireItem(db, itemId)),
    // `launcher.items.context({ item, runId, workspace })` (EO-711), or null with no launcher.
    "modules.runContext": async ({ itemId, runId, workspace }) => {
      const reader = deps.moduleLauncher?.items;
      if (reader === undefined) return null;
      return reader.context({ item: requireItem(db, itemId), runId: String(runId), workspace: workspace as { cwd: string; kind: string; workspaceId: string | null } });
    },
    // `onComment`: `postModuleComment`, null when posted.
    "modules.comment": ({ moduleId, itemId, runId, key, body }) =>
      postModuleComment(db, { module: requireModule(db, moduleId), item: requireItem(db, itemId), runId: String(runId) as Uuid }, { key: String(key), body: String(body) }),
    // `onAttach`: `postModuleAttachment`, null when attached.
    "modules.attach": ({ moduleId, itemId, runId, paths, caption, directory }) =>
      postModuleAttachment(
        db,
        deps.artifactStore,
        { module: requireModule(db, moduleId), item: requireItem(db, itemId), runId: String(runId) as Uuid },
        { paths: paths as string[], caption: String(caption), directory: String(directory) },
      ),
    // `onCreate`: asked of the record that owns the item.
    "modules.create": ({ moduleId, itemId, runId, creation, atCap }) =>
      (deps.record ?? recordFor(db)).createItemFromModule({
        module: requireModule(db, moduleId),
        item: requireItem(db, itemId),
        runId: String(runId) as Uuid,
        creation: creation as ModuleCreation,
        atCap: atCap === true,
      }),
  };
}
