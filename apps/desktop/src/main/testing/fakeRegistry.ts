import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { chmodSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer, type Server } from "node:http";
import type { AddressInfo } from "node:net";
import { dirname, join } from "node:path";
import type { RegistryPackage } from "./scenarios/format.js";
import { fixtureTar } from "./tar.js";

/**
 * The fake npm registry the scenario harness serves (rust/CORE.md §3; W3's installs).
 *
 * A real HTTP server on 127.0.0.1, as the fake Jira is, so the TypeScript's `fetch` and the Rust
 * core's client fetch the same bytes the same way: each package's packument at
 * `/<name, its slash encoded>`, naming one version whose tarball is served from
 * `/-/<n>.tgz` with the sha512 integrity of its bytes. A tarball is made by the system's tar, as
 * npm's are, from the files the scenario lists — `package/` around them, the mode each asks for —
 * so neither side unpacks an archive it wrote. `busy` counts requests not yet answered in full,
 * for the harness's quiescence.
 */
export interface FakeRegistry {
  /** `http://127.0.0.1:<port>`. */
  readonly url: string;
  readonly busy: number;
  close(): Promise<void>;
}

/** `packages`' tarballs built in `scratch`, `text` with `swap` applied, then served. */
export async function startFakeRegistry(packages: readonly RegistryPackage[], scratch: string, swap: (text: string) => string): Promise<FakeRegistry> {
  const tarballs = packages.map((pkg, index) => {
    const source = join(scratch, `registry-${index}`);
    rmSync(source, { recursive: true, force: true });
    for (const file of pkg.files) {
      const full = join(source, "package", file.path);
      mkdirSync(dirname(full), { recursive: true });
      writeFileSync(full, swap(file.text));
      chmodSync(full, file.mode);
    }
    const out = join(scratch, `registry-${index}.tgz`);
    execFileSync(fixtureTar(), ["-czf", out, "-C", source, "package"], { windowsHide: true });
    const bytes = readFileSync(out);
    return { bytes, integrity: `sha512-${createHash("sha512").update(bytes).digest("base64")}` };
  });
  let busy = 0;
  let url = "";
  const server: Server = createServer((request, response) => {
    busy += 1;
    response.once("close", () => {
      busy -= 1;
    });
    request.resume();
    request.on("end", () => {
      const path = request.url ?? "/";
      const tarball = /^\/-\/(\d+)\.tgz$/.exec(path);
      if (tarball) {
        const built = tarballs[Number(tarball[1])];
        if (built !== undefined) {
          response.writeHead(200, { "content-type": "application/octet-stream", connection: "close" });
          response.end(built.bytes);
          return;
        }
      }
      const index = packages.findIndex((pkg) => path === `/${pkg.name.replace("/", "%2F")}`);
      const pkg = packages[index];
      const built = tarballs[index];
      if (pkg === undefined || built === undefined) {
        response.writeHead(404, { "content-type": "application/json", connection: "close" });
        response.end(JSON.stringify({ error: "Not found" }));
        return;
      }
      const dist = { tarball: `${url}/-/${index}.tgz`, integrity: built.integrity, unpackedSize: pkg.unpackedSize };
      response.writeHead(200, { "content-type": "application/json", connection: "close" });
      response.end(JSON.stringify({ name: pkg.name, versions: { [pkg.version]: { name: pkg.name, version: pkg.version, dist } } }));
    });
  });
  await new Promise<void>((listening) => server.listen(0, "127.0.0.1", listening));
  url = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
  return {
    url,
    get busy() {
      return busy;
    },
    close: () =>
      new Promise<void>((closed) => {
        server.closeAllConnections();
        server.close(() => closed());
      }),
  };
}
