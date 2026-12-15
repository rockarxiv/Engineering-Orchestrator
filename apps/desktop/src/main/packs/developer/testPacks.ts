import type { CodePack } from "../pack.js";
import { createBuiltinRunners } from "./builtins.js";
import { developerPack, type DeveloperPackOptions } from "./index.js";

/**
 * The developer pack as `createEngine` folds it in, except that opening a
 * pull request answers `skipped` (EO-2).
 *
 * For tests that drive work to Done through repositories with no remote
 * and no forge behind them: since EO-2 every repository opens a pull
 * request, so the real step would refuse there and leave the work on
 * Merge Request. Those tests end where the pull request begins;
 * `forge/openForItem.test.ts` is where that step is tested against a real
 * remote.
 *
 * Here rather than in each test so that only the composition root and
 * `engine.ts` import the pack as a value (`packs/boundary.test.ts`).
 */
export function developerPackWithoutAForge(options: DeveloperPackOptions): CodePack {
  const pack = developerPack(options);
  const skipped = createBuiltinRunners(async () => ({ kind: "skipped", detail: "There is no forge in this test." })).open_pull_request;
  return { ...pack, builtins: { ...pack.builtins, open_pull_request: skipped } };
}
