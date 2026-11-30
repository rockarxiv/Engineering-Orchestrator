// Compiles the scenario harness's scenarios (rust/CORE.md §3) to the JSON apps/shell reads.
//
//   node scripts/scenarios.mjs           writes apps/shell/tests/scenarios/<name>.json for every
//                                        apps/desktop/src/main/testing/scenarios/*.scenario.ts
//   node scripts/scenarios.mjs --check   writes nothing, and fails if any file is missing or stale
//
// A scenario is TypeScript so that it is type-checked against @eo/core, and plain data so that
// Node can load it with nothing but its own type stripping and the `.js` → `.ts` resolution of
// local-typescript.mjs: no bundler, nothing fetched. The recorded timelines
// (`<name>.expected.json`) are not written here, because only running a scenario against the
// backend makes one: `EO_UPDATE_SCENARIOS=1 npx vitest run src/main/testing/scenarios.test.ts`
// in apps/desktop, which writes both. That test also fails when a compiled file is stale, so the
// two cannot drift.

import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import "./local-typescript.mjs";

const repository = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const sources = join(repository, "apps/desktop/src/main/testing/scenarios");
const target = join(repository, "apps/shell/tests/scenarios");
const check = process.argv.includes("--check");

const stale = [];
for (const file of readdirSync(sources).filter((name) => name.endsWith(".scenario.ts")).sort()) {
  const { scenario } = await import(pathToFileURL(join(sources, file)).href);
  if (scenario === undefined) throw new Error(`${file} exports no \`scenario\``);
  const text = JSON.stringify(scenario, null, 2) + "\n";
  const path = join(target, `${scenario.name}.json`);
  if (check) {
    if (!existsSync(path) || readFileSync(path, "utf8") !== text) stale.push(path);
  } else {
    writeFileSync(path, text);
    console.log(`wrote ${path}`);
  }
}
if (stale.length > 0) {
  console.error(`stale or missing: run node scripts/scenarios.mjs\n${stale.join("\n")}`);
  process.exit(1);
}
