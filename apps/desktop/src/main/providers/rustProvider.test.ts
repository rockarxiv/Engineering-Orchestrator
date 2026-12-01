import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { rustProviderBackends, rustProviderHostPath } from "./rustProvider.js";

/**
 * Which backends run in the Rust provider host, and where it is (rust/CORE.md, W6). What the
 * host's adapters do is held to the TypeScript ones by providerParity.test.ts (`claude-rust`) and
 * the scenarios' `provider-claude` configuration; this holds the switches.
 */
describe("which backends run in the provider host", () => {
  it("follows what the shell decided: `provider-claude` and `provider-codex` in rustOwns", () => {
    expect([...rustProviderBackends(new Set(["jobs", "provider-claude"]), {})]).toEqual(["claude"]);
    expect([...rustProviderBackends(new Set(["provider-codex"]), {})]).toEqual(["codex"]);
    expect([...rustProviderBackends(new Set(["jobs"]), {})]).toEqual([]);
  });

  it("does not second-guess the shell, whose kill switches made rustOwns, with this process's environment", () => {
    // The scenario harness runs the backend with EO_RUST=off for the WebAssembly ports; the
    // shell had already left `provider-claude` out of rustOwns if it was to be off.
    expect([...rustProviderBackends(new Set(["provider-claude"]), { EO_RUST: "off" })]).toEqual(["claude"]);
  });

  it("is off in the Electron app, which owns nothing in Rust, unless EO_RUST_PROVIDERS=on asks", () => {
    expect([...rustProviderBackends(new Set(), {})]).toEqual([]);
    expect([...rustProviderBackends(undefined, { EO_RUST_PROVIDERS: "on" })]).toEqual(["claude", "codex"]);
  });

  it("is turned off again by EO_RUST=off and EO_RUST_OFF=provider-claude or provider-codex where only EO_RUST_PROVIDERS asked", () => {
    expect([...rustProviderBackends(new Set(), { EO_RUST_PROVIDERS: "on", EO_RUST: "off" })]).toEqual([]);
    expect([...rustProviderBackends(new Set(), { EO_RUST_PROVIDERS: "on", EO_RUST_OFF: "jobs, provider-claude" })]).toEqual(["codex"]);
    expect([...rustProviderBackends(new Set(), { EO_RUST_PROVIDERS: "on", EO_RUST_OFF: "provider-claude,provider-codex" })]).toEqual([]);
  });
});

describe("where the provider host is", () => {
  it("is EO_PROVIDER_HOST when that names a file, and nothing when it names none", () => {
    const directory = mkdtempSync(join(tmpdir(), "eo-provider-host-path-"));
    try {
      const binary = join(directory, "eo-provider-host");
      writeFileSync(binary, "");
      expect(rustProviderHostPath({ EO_PROVIDER_HOST: binary }, undefined)).toBe(binary);
      expect(rustProviderHostPath({ EO_PROVIDER_HOST: join(directory, "missing") }, undefined)).toBeNull();
    } finally {
      rmSync(directory, { recursive: true, force: true });
    }
  });

  it("is the packaged copy beside the app's other resources", () => {
    const resources = mkdtempSync(join(tmpdir(), "eo-provider-host-resources-"));
    try {
      const directory = join(resources, "app-resources", "provider-host");
      const binary = join(directory, process.platform === "win32" ? "eo-provider-host.exe" : "eo-provider-host");
      mkdirSync(directory, { recursive: true });
      writeFileSync(binary, "");
      expect(rustProviderHostPath({}, resources)).toBe(binary);
    } finally {
      rmSync(resources, { recursive: true, force: true });
    }
  });
});
