import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it, vi } from "vitest";
import { GUIDES } from "./guides.js";
import { mcpCatalogData, mcpCatalogText } from "./catalogData.js";
import { toolsFor } from "./gate.js";
import { TOOLS } from "./catalog.js";

vi.mock("electron", () => {
  throw new Error("the catalogue's data loaded Electron.");
});

/**
 * The Rust core's MCP host serves the catalogue from `rust/eo-core/src/core/mcp/catalog.json`
 * (rust/CORE.md W4): this holds that file to what this directory serves, byte for byte.
 *
 *   EO_UPDATE_MCP_CATALOG=1   rewrites it
 */
const file = join(dirname(fileURLToPath(import.meta.url)), "../../../../../rust/eo-core/src/core/mcp/catalog.json");

describe("the catalogue the Rust core's MCP host serves", () => {
  it("is what this directory serves", () => {
    if (process.env.EO_UPDATE_MCP_CATALOG === "1") writeFileSync(file, mcpCatalogText());
    expect(existsSync(file), `${file} is missing: run with EO_UPDATE_MCP_CATALOG=1`).toBe(true);
    expect(readFileSync(file, "utf8"), "catalog.json is stale: rerun this test with EO_UPDATE_MCP_CATALOG=1").toBe(mcpCatalogText());
  });

  it("holds every tool once, in order, with the facts the gate reads, and every guide", () => {
    const data = mcpCatalogData();
    expect(data.tools.map((tool) => tool.listed.name)).toEqual(TOOLS.map((tool) => tool.name));
    expect(data.guides.map((guide) => guide.name)).toEqual(GUIDES.map((guide) => guide.name));
    // What each audience is offered, read off the data as the Rust host reads it.
    const offered = (dangerous: boolean, audience: "admin" | "external"): string[] =>
      data.tools
        .filter((tool) => tool.kind !== "dangerous" || dangerous)
        .filter((tool) => (audience === "admin" ? !tool.personOnly && !tool.externalOnly : !tool.adminOnly))
        .map((tool) => tool.listed.name);
    for (const dangerous of [false, true]) {
      for (const audience of ["admin", "external"] as const) {
        expect(offered(dangerous, audience)).toEqual(toolsFor(dangerous, audience).map((tool) => tool.name));
      }
    }
  });
});
