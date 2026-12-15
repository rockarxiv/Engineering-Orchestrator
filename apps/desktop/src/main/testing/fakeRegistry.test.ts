import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { gunzipSync } from "node:zlib";
import { afterEach, describe, expect, it } from "vitest";
import { matchesIntegrity } from "../runtimes/install.js";
import { extractTar } from "../runtimes/tar.js";
import { startFakeRegistry, type FakeRegistry } from "../testing/fakeRegistry.js";
import { removeScratch } from "../testing/scratch.js";

/**
 * The scenario harness's fake npm registry (testing/fakeRegistry.ts): a packument naming one
 * version, whose tarball is what the system's tar made of the files and verifies against the
 * integrity it publishes, since an install on either side checks exactly that.
 */
describe.skipIf(process.platform === "win32")("the fake npm registry", () => {
  let registry: FakeRegistry | null = null;
  let scratch = "";
  afterEach(async () => {
    await registry?.close();
    registry = null;
    if (scratch !== "") removeScratch(scratch);
  });

  it("publishes each package's tarball under its integrity, and nothing else", async () => {
    scratch = mkdtempSync(join(tmpdir(), "eo-fake-registry-"));
    registry = await startFakeRegistry(
      [{ name: "@openai/codex", version: "1.0.0-linux-x64", unpackedSize: 99, files: [{ path: "bin/codex", mode: 0o755, text: "#!/bin/sh\necho $WHO\n" }] }],
      scratch,
      (text) => text.replace("$WHO", "codex"),
    );
    const packument = (await (await fetch(`${registry.url}/@openai%2Fcodex`)).json()) as { versions: Record<string, { dist: { tarball: string; integrity: string; unpackedSize: number } }> };
    const dist = packument.versions["1.0.0-linux-x64"]?.dist;
    expect(dist?.unpackedSize).toBe(99);
    const bytes = Buffer.from(await (await fetch(dist?.tarball ?? "")).arrayBuffer());
    expect(matchesIntegrity(bytes, dist?.integrity ?? "")).toBe(true);
    const files = extractTar(gunzipSync(bytes)).map((entry) => [entry.path, entry.contents.toString("utf8"), entry.mode & 0o111]);
    expect(files).toEqual([["bin/codex", "#!/bin/sh\necho codex\n", 0o111]]);
    expect((await fetch(`${registry.url}/left-pad`)).status).toBe(404);
    expect(registry.busy).toBe(0);
  });
});
