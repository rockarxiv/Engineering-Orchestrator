import type { Db } from "../db/client.js";
import type * as RegistryModule from "../registry.js";
import { askedOf, type Answer } from "./unportedRecorder.js";

type WithProposedActions = typeof RegistryModule.withProposedActions;
type Base = Parameters<WithProposedActions>[0];
type Result = ReturnType<WithProposedActions>;

/**
 * W7c's recordings of `roles/architect.ts` (rust/CORE.md, "W7 is developed in four dark
 * sub-steps"): the folded registry with a draft's proposed actions laid over it, written down as
 * one question.
 *
 * `withProposedActions(registryForProject(db, null), actions)` is the backend's in-memory registry
 * with the roles' own definitions compiled by ajv, so apps/shell's architect asks it rather than
 * folding it: as `withProposedActions` with the proposals as its one argument, answered with what
 * the Rust reads of it — `ok`, the `problems` or the `definitions`, and the `roleActions`
 * `validatePipeline` holds an agent step's routes to (the proposals laid over the installation's
 * where every one may be written, the installation's alone where not). The packs' own part of the
 * registry (roles, builtins, entry rule kinds) is data apps/shell reproduces, so it is not asked.
 *
 * The TypeScript is handed the real answer; only what is written down is the projection. A case
 * may answer it itself (`own`), with a `ProposedActionsResult` short of its registry, which is
 * how a case reaches a refusal the rows would make awkward to arrange.
 */
export function withProposedActionsAsked(original: typeof RegistryModule, recording: () => boolean, own: () => Answer | undefined): typeof RegistryModule {
  return {
    ...original,
    withProposedActions: (base: Base, proposed: Parameters<WithProposedActions>[1]): Result => {
      if (!recording()) return original.withProposedActions(base, proposed);
      const answer = own();
      const result = answer === undefined ? original.withProposedActions(base, proposed) : ({ registry: base, definitions: [], ...(answer as (given: unknown) => object)(proposed) } as unknown as Result);
      askedOf("withProposedActions", (_proposed: unknown) => registryAnswer(result, base))(proposed);
      return result;
    },
  };
}

/** What the Rust reads of the answer. */
function registryAnswer(result: Result, base: Base): unknown {
  const roleActions = (result.ok ? result.registry : base).roleActions ?? new Map();
  return result.ok ? { ok: true, definitions: result.definitions, roleActions } : { ok: false, problems: result.problems, roleActions };
}

/**
 * The registry `createEngine` installs, folded from the packs EO ships (`foldPacks`: the core's
 * functions, then the developer pack's), where a recording would otherwise read the developer
 * pack's registry alone — what a process that never composes an engine sees, short of the core's
 * `wait_until`. apps/shell's architect judges a draft against the installed fold
 * (`crate::ported::registry`, held to the running backend's by `ported.registry.test.ts`), so its
 * recordings are made against it too. Imported here, after the recorder's mocks are in place, so
 * that the order the room's modules load in is the recorder's own.
 */
export async function installShippedRegistry(db: Db): Promise<void> {
  // The installed packs from the composition root (`defaultPacks`), which is the one place that
  // names a pack (invariant 13).
  const [{ foldPacks }, { defaultPacks }, { useRegistry }] = await Promise.all([
    import("../packs/pack.js"),
    import("../engine.js"),
    import("../registry.js"),
  ]);
  useRegistry(foldPacks(defaultPacks({ db })).registry);
}
