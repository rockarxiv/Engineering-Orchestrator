import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { describe, expect, it } from "vitest";

const repoRoot = join(dirname(fileURLToPath(import.meta.url)), "..", "..", "..", "..");

/**
 * The Node the Tauri bundle ships beside the app (`scripts/bundled-node.json`, fetched by
 * `scripts/bundled-node.mjs` and staged by `scripts/shell-bundle.mjs`): the official nodejs.org
 * release, pinned by version and by the SHA-256 nodejs.org publishes for each archive.
 *
 * Nothing here downloads. What it holds is the pin's shape, since the pin is edited by hand when
 * Node moves: one archive for every platform a bundle is built on, each named for the pinned
 * version, each with a checksum that is one; and a version `engines.node` accepts, so a bundle
 * never ships a Node the source tree says it cannot run on.
 */
interface Pin {
  version: string;
  archives: Record<string, { file: string; sha256: string }>;
}
interface BundledNode {
  platformKey: (platform?: string, arch?: string) => string;
  members: (file: string) => { node: string; license: string };
  checkEngines: (version: string, wanted: string) => void;
  enginesNode: () => string;
  readPin: () => Pin;
}

const script = (await import(pathToFileURL(join(repoRoot, "scripts", "bundled-node.mjs")).href)) as unknown as BundledNode;
const pin = script.readPin();

describe("the bundled Node's pin", () => {
  it("names an archive for every platform a bundle is built on", () => {
    expect(Object.keys(pin.archives).sort()).toEqual(["darwin-arm64", "darwin-x64", "linux-arm64", "linux-x64", "win-arm64", "win-x64"]);
    expect(script.platformKey("win32", "x64")).toBe("win-x64");
    expect(script.platformKey("darwin", "arm64")).toBe("darwin-arm64");
    expect(script.platformKey("linux", "x64")).toBe("linux-x64");
  });

  it("names each archive for the pinned version, as nodejs.org does", () => {
    for (const [key, archive] of Object.entries(pin.archives)) {
      const extension = key.startsWith("win-") ? "zip" : "tar.gz";
      expect(archive.file).toBe(`node-v${pin.version}-${key}.${extension}`);
    }
  });

  it("holds a distinct SHA-256 for each archive", () => {
    const sums = Object.values(pin.archives).map((archive) => archive.sha256);
    for (const sum of sums) expect(sum).toMatch(/^[0-9a-f]{64}$/);
    expect(new Set(sums).size).toBe(sums.length);
  });

  it("pins a version package.json's engines.node accepts", () => {
    expect(() => script.checkEngines(pin.version, script.enginesNode())).not.toThrow();
    const manifest = JSON.parse(readFileSync(join(repoRoot, "package.json"), "utf8")) as { engines: { node: string } };
    expect(script.enginesNode()).toBe(manifest.engines.node);
  });

  it("holds a version to engines.node's lower bound", () => {
    expect(() => script.checkEngines("v22.15.0", ">=22.15")).not.toThrow();
    expect(() => script.checkEngines("23.0.0", ">=22.15")).not.toThrow();
    expect(() => script.checkEngines("v22.14.9", ">=22.15")).toThrow(/below/);
    expect(() => script.checkEngines("v21.99.0", ">=22.15")).toThrow(/below/);
    expect(() => script.checkEngines("v22.15.0", "^22")).toThrow(/cannot compare/);
  });

  it("takes only the binary and its licence out of an archive", () => {
    expect(script.members("node-v22.23.5-linux-x64.tar.gz")).toEqual({
      node: "node-v22.23.5-linux-x64/bin/node",
      license: "node-v22.23.5-linux-x64/LICENSE",
    });
    expect(script.members("node-v22.23.5-win-x64.zip")).toEqual({
      node: "node-v22.23.5-win-x64/node.exe",
      license: "node-v22.23.5-win-x64/LICENSE",
    });
  });

  it("is what shell-bundle.mjs ships unless EO_BUNDLE_NODE names another", () => {
    const bundle = readFileSync(join(repoRoot, "scripts", "shell-bundle.mjs"), "utf8");
    expect(bundle).toMatch(/override === undefined \? bundledNode\(\)/);
    expect(bundle).toContain('place(bundled.license, "node", "LICENSE", false)');
  });
});
