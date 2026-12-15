import { createRequire } from "node:module";
import { join } from "node:path";
import { describe, it, vi } from "vitest";
import { holdTo } from "../testing/portedRecorder.js";

/**
 * `fast-uri` — ajv's `uriResolver`, through which every `$id` and `$ref` a JSON Schema document
 * names is read — against the core's port of it (rust/eo-core/src/ported/fast_uri.rs): the two
 * calls ajv makes, `serialize(parse(uri))` (`getFullPath`) and `resolve(base, reference)`
 * (`resolveUrl`), each answered with the string or with the message it throws.
 *
 * The URIs: each scheme `fast-uri` reads apart (`http`, `https`, `ws`, `wss`, `urn` and
 * `urn:uuid`), one it does not, a malformed one and none; crossed with authorities (credentials,
 * IPv4, IPv6 in each spelling, a zone, an IPvFuture literal, a host percent-encoded, upper-case,
 * not ASCII, with a forbidden code point, a port in and out of range), paths (dot segments,
 * percent-encoding, a colon in the first segment, code points outside the BMP), queries and
 * fragments; the introducers it refuses (a backslash, whitespace in `//`); and `urn` forms. The
 * pairs: RFC 3986's own resolution examples, and each base crossed with each reference. A few
 * thousand more are made at random from the characters `fast-uri` reads apart: the same seed
 * makes the same cases.
 *
 * Not recorded: an all-ASCII `xn--` label that does not decode as UTS 46 would have it
 * (ported.urlParses.test.ts says why: Node 22 and 24 read those apart), and a lone surrogate,
 * which no Rust string holds.
 */
vi.mock("electron", () => {
  throw new Error("The fast-uri recorder loaded Electron.");
});

const FIXTURE = "ported-fast-uri.json";

interface FastUri {
  parse(uri: string): unknown;
  serialize(components: unknown): string;
  resolve(base: string, reference: string): string;
}

const fastUri = (
  createRequire(join(import.meta.dirname, "../../../../../packages/core/package.json"))("ajv/dist/runtime/uri") as {
    default: FastUri;
  }
).default;

type Answer = { ok: string } | { error: string };

function answer(call: () => string): Answer {
  try {
    return { ok: call() };
  } catch (error) {
    return { error: (error as Error).message };
  }
}

const SCHEMES = ["", "http:", "HTTPS:", "ws:", "WSS:", "foo:", "Foo+bar.baz-1:", "1a:", "a b:"];
const AUTHORITIES = [
  "",
  "//",
  "//example.com",
  "//Example.COM",
  "//user:pw@example.com",
  "//us%65r@example.com",
  "//us er@example.com",
  "//example.com:80",
  "//example.com:443",
  "//example.com:",
  "//example.com:0080",
  "//example.com:65536",
  "//example.com:99999999999999999999999",
  "//1.2.3.4",
  "//01.2.3.4",
  "//256.1.1.1",
  "//0x7f.1",
  "//1.2.3",
  "//[::1]",
  "//[0:0:0:0:0:0:0:1]",
  "//[1:0:0:2:0:0:0:3]",
  "//[::FFFF:1.2.3.4]",
  "//[fe80::1%25eth0]",
  "//[fe80::1%eth0]",
  "//[fe80::1%25]",
  "//[1::2::3]",
  "//[::1",
  "//::1]",
  "//[v1.Ab]",
  "//[vZ.a]",
  "//[]",
  "//ex%61mple.com",
  "//ex%2Fample.com",
  "//EX%2fAMPLE.com",
  "//ex%zzample.com",
  "//ex%4",
  "//exa_mple.com",
  "//exa mple.com",
  "//exa^mple.com",
  "//exa{mple}.com",
  "//bücher.example",
  "//BÜCHER.example",
  "//b%C3%BCcher.example",
  "//xn--bcher-kva.example",
  "//a\u3002b",
  "//a\u200db.example",
  "//\u00ad",
  "//😀.example",
  "\\\\example.com",
  "/\\example.com",
  "//exa\\mple.com",
  "/\t/example.com",
  "\t//example.com",
];
const PATHS = [
  "",
  "/",
  "/a/b",
  "a/b",
  "/a/./b/../c",
  "/a/b/..",
  "/a/b/.",
  "/..",
  "/../a",
  "./a",
  "../a",
  "a/../..",
  "a/..",
  ".",
  "..",
  "//a",
  "/a//b",
  "a:b",
  "./a:b",
  "/a:b",
  "/%7euser",
  "/%2e/a",
  "/%2E%2E/a",
  "/%41%2f%3A",
  "/%zz",
  "/%",
  "/a b",
  "/ä",
  "/😀",
  "/a\"<>`{}|\\^",
  "/*+-.@_",
];
const QUERIES = ["", "?", "?a=b", "?a b", "?%7e%2F", "?#", "?ü"];
const FRAGMENTS = ["", "#", "#/definitions/a", "#a b", "#%7e", "#a\u2028b", "#ü?/", "#%"];

const URNS = [
  "urn:isbn:0451450523",
  "URN:ISBN:0451450523",
  "urn:",
  "urn:a",
  "urn:a:",
  "urn:-a:b",
  "urn:a-b:c%2fd",
  "urn:a:b%2",
  "urn:a:b c",
  "urn:a:b#frag",
  "urn:a:b?q",
  "urn:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa:b",
  "urn:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa:b",
  "urn:\u017f:b",
  "urn:\u212a:b",
  "urn:uuid:f81d4fae-7dec-11d0-a765-00a0c91e6bf6",
  "urn:UUID:F81D4FAE-7DEC-11D0-A765-00A0C91E6BF6",
  "urn:uuid:not-a-uuid",
  "urn:uuid:",
  "urn:eo:check",
  "urn:eo:fields#/$defs/a",
  "urn://host/a",
];

const MISC = [
  "",
  "#",
  "#a",
  "?",
  "https://json-schema.org/draft/2020-12/schema",
  "http://json-schema.org/draft-07/schema#",
  "https://example.com/schemas/a.json#/$defs/b",
  "HTTP://EXAMPLE.com:80/A/./B/../C?Q#F",
  "ws://example.com",
  "wss://example.com:443/a?b",
  "ws://example.com:443",
  "http:",
  "http:a",
  "http://",
  "http:///a",
  "mailto:someone@example.com",
  "file:///etc/passwd",
  "a\u2029b",
];

/** Every URI, once, in the order first made. */
function uris(): string[] {
  const made = [...MISC, ...URNS];
  for (const scheme of SCHEMES) {
    for (const authority of AUTHORITIES) made.push(`${scheme}${authority}/a`);
    for (const path of PATHS) made.push(`${scheme}//example.com${path.startsWith("/") || path === "" ? path : `/${path}`}`, `${scheme}${path}`);
    for (const query of QUERIES) for (const fragment of FRAGMENTS) made.push(`${scheme}//h/p${query}${fragment}`);
  }
  return [...new Set(made)];
}

const RFC_BASE = "http://a/b/c/d;p?q";
const RFC_REFERENCES = [
  "g:h", "g", "./g", "g/", "/g", "//g", "?y", "g?y", "#s", "g#s", "g?y#s", ";x", "g;x", "g;x?y#s", "", ".", "./", "..",
  "../", "../g", "../..", "../../", "../../g", "../../../g", "../../../../g", "/./g", "/../g", "g.", ".g", "g..", "..g",
  "./../g", "./g/.", "g/./h", "g/../h", "g;x=1/./y", "g;x=1/../y", "g?y/./x", "g?y/../x", "g#s/./x", "g#s/../x", "http:g",
];
const BASES = [
  "",
  "#",
  "http://example.com/root.json",
  "https://Example.com/a/b/c.json?x#frag",
  "urn:eo:check",
  "urn:uuid:f81d4fae-7dec-11d0-a765-00a0c91e6bf6",
  "foo:a/b",
  "a/b/c",
  "../a",
  "/a/b",
  "//host/a",
  "http://[::1]/a",
  "ws://example.com/a",
  "http://a b/",
  "http://ex%41mple.com/",
  "http://bücher.example/a",
  "1a://x",
  "http://h/%zz",
];
const REFERENCES = [
  "",
  "#",
  "#/$defs/a",
  "#anchor",
  "b.json",
  "./b.json",
  "../b.json",
  "../../../b.json",
  "/b.json",
  "//other/b.json",
  "?q",
  "b.json#/x",
  "http://other.com/x",
  "HTTP://OTHER.com:80/./x",
  "urn:eo:fields",
  "urn:",
  "a:b",
  "./a:b",
  "b c",
  "ä",
  "%41",
  "//bücher.example/",
  "//exa mple/",
  "//ex%2Fample/",
  "//EX%41MPLE/",
  "//[::1]/",
  "//[v1.x]/",
  "//1.2.3/",
  "//\u00ad/",
  "//a\u200db.example/",
  "//h:70000/",
  "//h:/",
  "//u@h:8080/",
  "\\\\x",
];

function pairs(): { base: string; reference: string }[] {
  const made = RFC_REFERENCES.map((reference) => ({ base: RFC_BASE, reference }));
  for (const base of BASES) for (const reference of REFERENCES) made.push({ base, reference });
  return made;
}

/** URIs made at random from the characters fast-uri reads apart. */
function generated(count: number, start: number): string[] {
  let seed = start;
  const random = (): number => {
    seed = (seed + 0x6d2b79f5) | 0;
    let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
  const pick = <T>(list: readonly T[]): T => list[Math.floor(random() * list.length)] as T;
  const pieces = [
    "a", "B", "1", "0", ".", "..", "/", "//", ":", "::", "?", "#", "@", "[", "]", "%", "%2", "%2e", "%41", "%2F", "%C3%BC",
    "\\", "\t", " ", "~", "-", "_", "!", "$", "&", "'", "(", ")", "*", "+", ",", ";", "=", "ü", "😀", "\u2028", "v1.",
    "http:", "https:", "ws:", "urn:", "uuid:", "f81d4fae-7dec-11d0-a765-00a0c91e6bf6", "255", "256", "0x", "ffff",
  ];
  const made: string[] = [];
  for (let i = 0; i < count; i++) {
    const length = 1 + Math.floor(random() * 10);
    let uri = "";
    for (let j = 0; j < length; j++) uri += pick(pieces);
    made.push(uri);
  }
  return made;
}

describe("the core's fast-uri", () => {
  it("parses, serialises and resolves as fast-uri does", () => {
    const all = [...new Set([...uris(), ...generated(3000, 0xf457)])];
    const random = generated(4000, 0xba5e);
    const resolved = [
      ...pairs(),
      ...random.slice(0, 2000).map((reference, at) => ({ base: random[2000 + at] as string, reference })),
    ];
    holdTo(FIXTURE, {
      serialized: all.map((uri) => ({ uri, answer: answer(() => fastUri.serialize(fastUri.parse(uri))) })),
      resolved: resolved.map(({ base, reference }) => ({ base, reference, answer: answer(() => fastUri.resolve(base, reference)) })),
    });
  });
});
