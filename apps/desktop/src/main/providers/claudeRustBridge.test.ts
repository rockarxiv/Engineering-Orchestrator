import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { rustClaudeBridgePath } from "./claudeRustBridge.js";

const binary = process.platform === "win32" ? "eo-claude-bridge.exe" : "eo-claude-bridge";
const onWindows = process.platform === "win32" ? { EO_RUST_SDK: "on" } : {};
let scratch = "";
afterEach(() => {
  if (scratch) rmSync(scratch, { recursive: true, force: true });
  scratch = "";
});

function packagedResources(): string {
  scratch = mkdtempSync(join(tmpdir(), "eo-bridge-path-"));
  mkdirSync(join(scratch, "app-resources", "claude-bridge"), { recursive: true });
  writeFileSync(join(scratch, "app-resources", "claude-bridge", binary), "");
  return scratch;
}

describe("where the Rust Claude SDK's bridge is", () => {
  it("is the packaged one when the build ships it", () => {
    const resources = packagedResources();
    expect(rustClaudeBridgePath({ ...onWindows }, resources)).toBe(join(resources, "app-resources", "claude-bridge", binary));
  });

  it("is nobody's when a switch turns it off, so the TypeScript SDK answers", () => {
    const resources = packagedResources();
    for (const env of [{ EO_RUST: "off" }, { EO_RUST_SDK: "off" }, { EO_RUST_OFF: "core-limits-rs, claude-sdk" }]) {
      expect(rustClaudeBridgePath({ ...onWindows, ...env }, resources)).toBeNull();
    }
  });

  it("is the one EO_CLAUDE_BRIDGE names, and none when that is not there", () => {
    const resources = packagedResources();
    const named = join(resources, "app-resources", "claude-bridge", binary);
    expect(rustClaudeBridgePath({ ...onWindows, EO_CLAUDE_BRIDGE: named }, undefined)).toBe(named);
    expect(rustClaudeBridgePath({ ...onWindows, EO_CLAUDE_BRIDGE: join(resources, "missing") }, resources)).toBeNull();
  });

  it.runIf(process.platform === "win32")("is off on Windows unless asked for", () => {
    expect(rustClaudeBridgePath({}, packagedResources())).toBeNull();
  });
});
