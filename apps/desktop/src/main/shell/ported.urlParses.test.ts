import { z } from "zod";
import { describe, it, vi } from "vitest";
import { holdTo } from "../testing/portedRecorder.js";

/**
 * Whether `z.url()` takes a string — WHATWG's URL parser on the trimmed value — against the
 * core's reading of it (rust/eo-core/src/ported/url_parse.rs, W8 LD-3): what an MCP server's
 * `url` is held to wherever `McpServerConfigSchema` reads one (a row on its way out, a published
 * policy's servers).
 *
 * The URLs: every scheme the parser treats apart (the special ones, `file`, any other), with and
 * without an authority, credentials, an IPv4 address in each spelling, an IPv6 literal, a port in
 * and out of range, percent-encoded and forbidden code points, and the whitespace the parser
 * strips; and each host crossed with each port and scheme. Hosts UTS 46 decides — not ASCII, an
 * `xn--` label, punycode that does not decode, the mapped and the disallowed code points — are
 * recorded beside the rest, and the core answers every one (it reads them with the `idna` crate).
 *
 * Not recorded: the hosts whose answer depends on which Node runs this file. The ada in Node 24
 * takes any all-ASCII `xn--` label without decoding it (`xn--zz`, `xn--a`, `xn--`, `xn---`,
 * `xn--1ug`, the last a joiner on its own) and refuses `xn--abc-。bücher.de`; the ada in Node 22
 * — the release EO bundles (scripts/bundled-node.json) — answers each the other way. CI records
 * on 24 and package.json allows 22, so a recording holding them could pass on only one. The core
 * answers them as Node 22 does, and url_parse.rs's own tests hold it to that.
 */
vi.mock("electron", () => {
  throw new Error("The URL recorder loaded Electron.");
});

const FIXTURE = "ported-url-parses.json";

const SCHEMES = ["http", "HTTPS", "ws", "wss", "ftp", "file", "foo", "git+ssh"];
const HOSTS = [
  "example.com",
  "EXAMPLE.com.",
  "a",
  "",
  "1.2.3.4",
  "1.2.3",
  "0x7f.1",
  "0x7F.0.0.01",
  "017.0.0.1",
  "09.0.0.1",
  "256.0.0.1",
  "1.2.3.4.5",
  "4294967295",
  "4294967296",
  "1..2",
  "a.0x",
  "a.1",
  "a.b.08",
  "[::1]",
  "[::]",
  "[1:2:3:4:5:6:7:8]",
  "[1:2:3:4:5:6:7:8:9]",
  "[1::2::3]",
  "[::ffff:1.2.3.4]",
  "[::1.2.3]",
  "[::01.2.3.4]",
  "[fe80::1%25eth0]",
  "[::1",
  "[]",
  "ex%61mple.com",
  "ex%2Fample.com",
  "ex%zzample.com",
  "ex%00ample.com",
  "exa_mple.com",
  "exa~mple.com",
  "exa^mple.com",
  "exa|mple.com",
  "exa<mple.com",
  "exa*mple.com",
  "exa$mple.com",
  "-dash-.com",
  "bücher.example",
  "xn--bcher-kva.example",
  "b%C3%BCcher.example",
  "BÜCHER.example",
  "xn--abc-.com",
  "XN--ABC-.com",
  "xn--1-.com",
  "xn--ls8h.la",
  "💩.la",
  "ｅｘａｍｐｌｅ.com",
  "a\u00adb.com",
  "日本語.jp",
  "a\u200db.com",
  "faß.de",
  "a。b.com",
  "example.com\u3002",
  "\u0301a.com",
  "a\u202eb.com",
  "Ⅷ.com",
  "%C3%BC.com",
  "ab--c.com",
  "a..b",
];
const AUTHORITIES = (host: string): string[] => [host, `${host}:80`, `${host}:`, `${host}:0080`, `${host}:65535`, `${host}:65536`, `${host}:8a`, `user@${host}`, `user:pw@${host}`, `a@b@${host}`];

const MADE = [
  "",
  " ",
  "not a url",
  "example.com",
  "1http://x",
  "+x:y",
  "x:",
  "mailto:someone@example.com",
  "urn:isbn:0451450523",
  "javascript:alert(1)",
  "data:text/plain,hi",
  "http:example.com",
  "http:/example.com",
  "http:///example.com",
  "http:\\\\example.com\\path",
  "https:////example.com",
  "http://",
  "http://@example.com",
  "http://user@",
  "http://:80",
  "http://example.com:80:90",
  "http://exa mple.com",
  "http://exa\tmple.com",
  "http://exa\nmple.com",
  "  https://mcp.example.com/sse  ",
  "\u0001https://example.com\u0002",
  "\u00a0https://example.com\u2028",
  "https://example.com/pa th?q=a b#f g",
  "https://example.com/%zz",
  "https://example.com#frag",
  "https://example.com?x",
  "https://example.com\\path",
  "foo://user@",
  "foo://:80",
  "foo://a b",
  "foo://[x]",
  "foo://ex%ample",
  "foo://bücher",
  "foo:\\\\host",
  "file:",
  "file:/x",
  "file://c:/x",
  "file://C|/x",
  "file://localhost/x",
  "file://user@host/x",
  "file://host:80/x",
  "file:///c:/x",
  "file:\\\\host\\x",
];

/** Every URL, once, in the order first made. */
function urls(): string[] {
  const made = [...MADE];
  for (const scheme of SCHEMES) {
    for (const host of HOSTS) {
      for (const authority of AUTHORITIES(host)) made.push(`${scheme}://${authority}/path`);
    }
  }
  return [...new Set(made)];
}

describe("the core's URL parser", () => {
  it("takes a URL where z.url() does", () => {
    const schema = z.url();
    holdTo(
      FIXTURE,
      urls().map((url) => ({ url, parses: schema.safeParse(url).success })),
    );
  });
});
