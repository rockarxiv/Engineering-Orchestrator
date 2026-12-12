import { mkdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { createShellPlatform } from "../platform/shell.js";
import { resolveResourcePaths } from "../resources.js";
import { lockDataDirectory } from "../server/dataDirectoryLock.js";
import { startMain } from "../startMain.js";
import { electronHolds } from "./electronLock.js";
import { createShellLink } from "./link.js";

/**
 * EO's backend under the Tauri shell (apps/shell/LINK.md): the same startMain the Electron app
 * runs, on plain Node, on the shell's Platform.
 *
 * stdin and stdout are the link and nothing else, so everything this process says goes to
 * stderr — `console.log` included, which would otherwise write into the link.
 */
for (const method of ["log", "info", "debug"] as const) {
  console[method] = (...args: unknown[]) => console.error(...args);
}

async function main(): Promise<void> {
  const link = createShellLink(process.stdin, process.stdout);
  const hello = await link.hello;
  mkdirSync(hello.userDataPath, { recursive: true });

  const held = electronHolds(hello.userDataPath);
  if (held) {
    await link.call("showErrorBox", { title: "EO is already running", message: held });
    await link.call("exit", { code: 1 });
    return;
  }
  const lock = lockDataDirectory(hello.userDataPath, "EO's Tauri shell");
  if (!lock.ok) {
    await link.call("showErrorBox", { title: "EO is already running", message: lock.problem });
    await link.call("exit", { code: 1 });
    return;
  }

  const entryDir = dirname(fileURLToPath(import.meta.url));
  const resources =
    hello.resourcesPath === null
      ? resolveResourcePaths({ isPackaged: false, resourcesPath: "", mainDir: join(entryDir, "..", "main") })
      : resolveResourcePaths({ isPackaged: true, resourcesPath: hello.resourcesPath, mainDir: entryDir });

  startMain(createShellPlatform({ link, hello, resources }));

  // The shell closes the link when it is done with us, however it ended.
  await link.closed;
  lock.lock.release();
  process.exit(0);
}

main().catch((error: unknown) => {
  console.error(`[eo] the shell's backend could not start: ${error instanceof Error ? (error.stack ?? error.message) : String(error)}`);
  process.exit(1);
});
