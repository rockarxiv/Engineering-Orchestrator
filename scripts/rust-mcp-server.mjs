#!/usr/bin/env node
// Builds rust/eo-mcp-server, EO's `eo` MCP service ported from
// apps/desktop/src/main/mcp/eoServer.mjs (ARCHITECTURE.md §21.11), and refreshes what the port
// takes from that file rather than restating by hand.
//
//   node scripts/rust-mcp-server.mjs                  the host build, target/release/, which
//                                                     unpackaged EO (pnpm dev, the tests) finds
//   node scripts/rust-mcp-server.mjs --tools          rewrites src/tools.json, every tool
//                                                     definition eoServer.mjs lists, from it
//   node scripts/rust-mcp-server.mjs --regex-corpus   rewrites tests/regex_corpus.json: what V8
//                                                     says of a corpus of patterns, and where
//                                                     each finds its first match
//   node scripts/rust-mcp-server.mjs --dist darwin-x64,darwin-arm64
//                                                     one build per platform-arch, into dist/<platform>-<arch>/
//                                                     (the Electron build shipped these as app-resources/mcp-server;
//                                                     the shell's bundle builds its own, scripts/shell-bundle.mjs)
//
// It needs cargo; with --dist it also adds the rustup targets it needs. --tools and
// --regex-corpus need no cargo, and their output is checked in: `eoServerRust.test.ts` and the
// crate's own tests fail when it no longer matches what this Node says.
import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const crate = join(root, "rust", "eo-mcp-server");
const binaryName = (os) => (os === "win32" ? "eo-mcp-server.exe" : "eo-mcp-server");

/** Node's `process.platform`-`process.arch` → the Rust target that runs there. */
const TARGETS = {
  "darwin-x64": "x86_64-apple-darwin",
  "darwin-arm64": "aarch64-apple-darwin",
  "win32-x64": "x86_64-pc-windows-msvc",
  "win32-arm64": "aarch64-pc-windows-msvc",
  "linux-x64": "x86_64-unknown-linux-gnu",
  "linux-arm64": "aarch64-unknown-linux-gnu",
};

const run = (command, args) => execFileSync(command, args, { cwd: crate, stdio: "inherit" });

/**
 * Every tool `eoToolList` can list, in groups the port puts together in the order the original
 * does: what is always listed, split where `attachment_add` goes in, and what each flag adds.
 */
async function writeTools() {
  const service = await import(pathToFileURL(join(root, "apps", "desktop", "src", "main", "mcp", "eoServer.mjs")).href);
  const base = service.eoToolList({});
  const split = base.findIndex((tool) => tool.name === "attachment_read") + 1;
  const added = (flag) => {
    const names = new Set(base.map((tool) => tool.name));
    return service.eoToolList({ [flag]: true }).filter((tool) => !names.has(tool.name));
  };
  const groups = {
    head: base.slice(0, split),
    attachmentAdd: added("enableAttachmentAdd"),
    tail: base.slice(split),
    repositoryCheckout: added("enableRepositoryCheckout"),
    skillRead: added("enableSkillRead"),
    memoryRead: added("enableMemoryRead"),
    memoryNote: added("enableMemoryNote"),
    skillTools: added("enableSkillTools"),
    moduleChanges: added("enableModuleChanges"),
    fullThread: added("enableFullThread"),
    comment: added("enableCommentTool"),
    config: added("enableConfigTools"),
  };
  const path = join(crate, "src", "tools.json");
  writeFileSync(path, `${JSON.stringify(groups, null, 2)}\n`);
  console.log(`wrote ${path}`);
}

/**
 * Patterns, and V8's word on each with the `i` flag: the message it throws, or where `search`
 * first matches in each sample. The patterns are the hand-picked ones below and a fixed-seed
 * random walk over the characters regular-expression syntax is made of.
 */
function writeRegexCorpus() {
  const samples = ["", "Hello WORLD, hello world", "x{2}y]}{", "aaaa!bbb\nccc", "café ſ K k é 😀 \u212a", "a-b_c d1 \\ /", "\u0000\u0008\t\u000b\f\r\u2028", "<x>(y)[z]?*+.|^$", "ß ẞ ς σ Σ ı İ i I Å å \u212b ǅ ǆ Ǆ µ Μ μ ÿ Ÿ aA Aa"];
  const fixed = [
    "(", ")", "a)", "*", "a**", "+a", "?", "{1}", "a{1}{2}", "a{2,1}", "a{", "{", "}", "]", "[", "[a", "[z-a]", "a\\", "[\\", "(?x)", "(?i:a)",
    "(?<1a>x)", "(?<a>x)(?<a>y)", "(?<a>x)|(?<a>y)", "(?<a>x)(?<a>y", "(?<a>(?<a>x))", "\\k<nope>(?<a>x)", "(?<a>x)\\k", "\\k", "(?<a>x)[\\k]", "[\\k](?<a>x)",
    "(?<=a)*", "(?=a)*", "(?!a){2}", "^*", "$+", "\\b*", "a/(", "(?<a", "(?<>a)", "(?<a>", "\\c", "[\\c_]", "\\cA", "[\\c1]", "\\c1", "\\u{41}", "\\u0041",
    "\\x4", "\\x41", "a{99999999999,5}", "a{99999999999}", "(?<$a\\u0062>x)\\k<$ab>", "(?<\\u{1F600}>x)", "(?<\\u{61}>x)\\k<a>", "(?<a\\>x)", "(?<a\\u>x)",
    "(?<\\ud835\\udc9c>x)", "[\\w-a]", "[a-\\d]", "\\p{L}", "(?:)*", "a{,5}", "(?", "(?<=a", "(?:a", "[]", "[^]", "\\1(a)", "\\2(a)", "(a)\\2", "\\8", "\\9",
    "[\\8-\\1]", "\\0", "\\00", "\\012", "\\0123", "\\377", "\\400", "[\\b]", "\\B", "[\\B]", "[\\-]", "\\-", "x*??", "x{1,2}?", "(?<é>x)", "(?<a\u200c>x)",
    "\ud800(", "hello", "WORLD", "h.llo", "^hello", "world$", "o\\b", "\\bw", "[aeiou]{2}", "(l+)\\1", "(?<!h)ello", "(?<=h)ello", "\\d+", "\\s\\S", "\\W\\w",
    "ſ", "s", "k", "\u212a", "K", "É", "é", "😀", "\\ud83d", "\\ude00", "[\\ud83d]", "[😀]", ".\\ude00", "[^a-z]", "a|", "|", "()", "(|a)+", "(a*)*b",
    "(?:a|b)*?c", "c{0}", "\\n", "\\t", "\\v", "\\f", "\\r", "[\\s]", "\\u2028", ".", "[.]", "\\/", "\\.", "a{2}", "a{2,}", "a{1,3}?!", "(?=(a))\\1", "(a)|\\1b",
    "ß", "ẞ", "σ", "ς", "Σ", "i", "I", "ı", "İ", "å", "Å", "\u212b", "ǅ", "ǆ", "µ", "μ", "ÿ", "Ÿ", "[a-z]+", "[^a-z]+", "\\w+", "\\W", "[\\w]", "[^\\W]",
    "[ſ]", "[^s]", "[k-k]", "(a)\\1", "(?<x>a)\\k<x>", "[\\u0100-\\u017f]", "[^\\u0000-\\u007f]", "\\bI\\b", "[\\s\\d]+",
  ];
  const alphabet = ["a", "b", "(", ")", "[", "]", "{", "}", "?", "*", "+", "|", "^", "$", ".", "\\", "-", ",", "<", ">", "=", "!", ":", "k", "1", "2", "0", "8", "c", "u", "x", "d", "w", "b", "B", "_", "$", "é", "\ud83d", "\ude00"];
  let seed = 7;
  const random = () => {
    seed = (seed * 1103515245 + 12345) % 2147483648;
    return seed / 2147483648;
  };
  const generated = [];
  for (let count = 0; count < 3000; count++) {
    const length = 1 + Math.floor(random() * 10);
    let pattern = "";
    for (let index = 0; index < length; index++) pattern += alphabet[Math.floor(random() * alphabet.length)];
    generated.push(pattern);
  }
  const entries = [...new Set([...fixed, ...generated])].map((pattern) => {
    let matcher;
    try {
      matcher = new RegExp(pattern, "i");
    } catch (error) {
      return { pattern, error: error.message };
    }
    return { pattern, offsets: samples.map((sample) => sample.search(matcher)) };
  });
  const path = join(crate, "tests", "regex_corpus.json");
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, `${JSON.stringify({ node: process.version, samples, entries }, null, 1)}\n`);
  console.log(`wrote ${path}: ${entries.length} patterns`);
}

const flag = process.argv.indexOf("--dist");
if (process.argv.includes("--tools")) {
  await writeTools();
} else if (process.argv.includes("--regex-corpus")) {
  writeRegexCorpus();
} else if (flag === -1) {
  run("cargo", ["build", "--release", "--locked"]);
} else {
  const wanted = (process.argv[flag + 1] ?? "").split(",").filter(Boolean);
  if (wanted.length === 0) throw new Error("--dist needs a list such as darwin-x64,darwin-arm64");
  for (const pair of wanted) {
    const target = TARGETS[pair];
    if (!target) throw new Error(`No Rust target for ${pair}; known: ${Object.keys(TARGETS).join(", ")}`);
    run("rustup", ["target", "add", target]);
    run("cargo", ["build", "--release", "--locked", "--target", target]);
    const os = pair.slice(0, pair.indexOf("-"));
    const into = join(crate, "dist", pair);
    mkdirSync(into, { recursive: true });
    copyFileSync(join(crate, "target", target, "release", binaryName(os)), join(into, binaryName(os)));
    console.log(`${pair}: ${join(into, binaryName(os))}`);
  }
}
