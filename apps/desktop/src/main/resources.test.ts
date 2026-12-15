import { existsSync, readFileSync } from "node:fs";
import { dirname, join, relative, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { resolveResourcePaths } from "./resources.js";

const appRoot = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const repoRoot = join(appRoot, "..", "..");

/**
 * Where a packaged build looks for the files it does not bundle, and that the package ships them.
 *
 * What was `packaging.test.ts` before the Electron build went (rust/W8.md L2), less what was about
 * electron-builder alone (the asar, its targets, its artifact names, its macOS entitlements). The
 * package is the Tauri shell's now (`apps/shell/tauri.bundle.conf.json`, `scripts/shell-bundle.mjs`),
 * and it lays `app-resources/` out as electron-builder's `extraResources` did, so the resolver and
 * the Rust core (`eo_core::resources`) read one layout.
 *
 * Written over *every* field of `ResourcePaths` rather than over a list of them, and that is the
 * point rather than tidiness. Each of these checks used to name three paths by hand while the type
 * had four, so `moduleHost` was resolved, shipped and never checked — and the fourth file added
 * after that would have been the same. The failure they exist to catch is invisible in development
 * and fatal on first launch of a release.
 */
const PACKAGED_ROOT = "app-resources";

describe("resource resolution", () => {
  it("reads every one of its files from the source tree when unpackaged", () => {
    const paths = resolveResourcePaths({ isPackaged: false, resourcesPath: "/ignored", mainDir: join(appRoot, "out", "main") });

    // The real files must be there, or a dev build silently fails to
    // migrate and starts every agent with an empty prompt.
    for (const [name, path] of Object.entries(paths)) {
      expect(existsSync(path), `${name} does not exist at ${path}`).toBe(true);
    }
    // Non-vacuous: an empty object would satisfy the loop above.
    expect(Object.keys(paths).length).toBeGreaterThanOrEqual(4);
  });

  it("reads every one of them from the resource directory when packaged", () => {
    // Built with join() rather than literal separators: this same test
    // runs on Windows, where a hardcoded "/" would fail for a reason
    // that has nothing to do with the behaviour being checked.
    const resourcesPath = join("/Apps", "EO.app", "Contents", "Resources");
    const paths = resolveResourcePaths({ isPackaged: true, resourcesPath, mainDir: "/ignored" });

    for (const [name, path] of Object.entries(paths)) {
      expect(path.startsWith(join(resourcesPath, PACKAGED_ROOT)), `${name} resolves outside the shipped root: ${path}`).toBe(true);
    }
    // The two that decide whether the app starts at all, named because a
    // rule about shape would not notice one of them moving.
    expect(paths.migrations).toBe(join(resourcesPath, PACKAGED_ROOT, "migrations"));
    expect(paths.eoMcpServer).toBe(join(resourcesPath, PACKAGED_ROOT, "mcp", "eoServer.mjs"));
  });
});

describe("the shell's bundle", () => {
  const config = JSON.parse(readFileSync(join(repoRoot, "apps", "shell", "tauri.bundle.conf.json"), "utf8")) as {
    bundle?: { resources?: Record<string, string> };
  };
  const shipped = Object.values(config.bundle?.resources ?? {});

  it("ships every runtime-read file at the path the resolver expects", () => {
    // Derived from the resolver rather than listed beside it, so the two
    // cannot disagree. A file read from disk with no entry in the bundle
    // is fatal on first launch of a release build and invisible everywhere
    // else, and the way that happens is somebody adding the resolver half
    // and not this one.
    const resourcesPath = join("/Apps", "EO.app", "Contents", "Resources");
    const paths = resolveResourcePaths({ isPackaged: true, resourcesPath, mainDir: "/ignored" });

    for (const [name, path] of Object.entries(paths)) {
      // The config is written with forward slashes whatever the platform,
      // so the resolved path is put back into that spelling. A directory
      // is shipped with a trailing slash.
      const to = relative(resourcesPath, path).split(sep).join("/");
      expect(
        shipped.some((target) => target === to || target === `${to}/`),
        `the bundle does not ship ${name} (${to})`,
      ).toBe(true);
    }
    expect(Object.keys(paths).length).toBeGreaterThanOrEqual(4);
  });

  it("ships the attribution notice and EO's own licence", () => {
    // Apache-2.0 section 4: whoever receives the binary receives the
    // licence too, not only whoever clones the repository. NOTICE lives two
    // directories above the app, so nothing ships it unless asked to.
    expect(config.bundle?.resources?.["../../NOTICE"]).toBe("NOTICE");
    expect(config.bundle?.resources?.["../../LICENSE"]).toBe("LICENSE");
    expect(existsSync(join(repoRoot, "NOTICE"))).toBe(true);
    expect(existsSync(join(repoRoot, "LICENSE"))).toBe(true);
  });
});

describe("the app's package.json", () => {
  const manifest = JSON.parse(readFileSync(join(appRoot, "package.json"), "utf8")) as {
    name: string;
    productName?: string;
    dependencies?: Record<string, string>;
    devDependencies?: Record<string, string>;
  };

  it("names the app EO, not after the workspace package", () => {
    // The data directory is named after it (~/.config/EO on Linux): the
    // Electron build derived userData from productName, and the shell keeps
    // the same directory (apps/shell/src/paths.rs).
    expect(manifest.productName).toBe("EO");
    expect(manifest.name.startsWith("@"), "a scoped name would become a nested data directory").toBe(true);
  });

  it("depends on the MCP protocol library for real, not as a dev dependency", () => {
    // The shell's backend and the organisation server leave every
    // dependency external and load it from node_modules, which a
    // production install fills from `dependencies` alone.
    expect(manifest.dependencies?.["@modelcontextprotocol/sdk"]).toBeDefined();
    expect(manifest.devDependencies?.["@modelcontextprotocol/sdk"]).toBeUndefined();
  });
});

describe("the attribution notice", () => {
  it("keeps the attribution in the file NOTICE is generated from", () => {
    // `third-party-notice.mjs` writes NOTICE as notice-header.md
    // followed by the bundled-components table. Anything added to NOTICE
    // by hand is silently gone at the next regeneration — which for an
    // attribution notice is the whole failure mode. This is what proves
    // it lives in the header instead.
    const notice = readFileSync(join(repoRoot, "NOTICE"), "utf8");
    const header = readFileSync(join(repoRoot, "scripts", "notice-header.md"), "utf8");
    expect(notice.startsWith(header.trimEnd())).toBe(true);
  });
});
