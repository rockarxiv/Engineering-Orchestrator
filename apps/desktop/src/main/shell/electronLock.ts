import { readlinkSync } from "node:fs";
import { hostname } from "node:os";
import { join } from "node:path";

/**
 * Whether the Electron app has this data directory open: Chromium's process singleton is a
 * `SingletonLock` symlink in it, to `<hostname>-<pid>` (macOS and Linux; Windows has no file).
 * Two EOs on one database is what neither may ever be.
 */
export function electronHolds(userDataPath: string): string | null {
  let target: string;
  try {
    target = readlinkSync(join(userDataPath, "SingletonLock"));
  } catch {
    return null;
  }
  const at = target.lastIndexOf("-");
  const host = target.slice(0, at);
  const pid = Number(target.slice(at + 1));
  if (host !== hostname() || !Number.isInteger(pid)) return null;
  try {
    process.kill(pid, 0);
    return `EO's Electron app (process ${pid}) has this data open. Quit it before starting EO's Tauri shell on the same data.`;
  } catch {
    return null;
  }
}
