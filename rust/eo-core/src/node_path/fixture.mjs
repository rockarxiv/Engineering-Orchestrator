// Records Node's own `path` answers for the tests in `tests.rs` (`fixture.json`).
//
// From the repository root, with Node v22.23.5 (the version `mod.rs` ports):
//
//   node rust/eo-core/src/node_path/fixture.mjs > rust/eo-core/src/node_path/fixture.json
//
// Every input goes through both flavours, whatever platform this runs on. `resolve` and
// `relative` are recorded in two ways:
// - `resolve` / `relative`: only the cases Node answers without reading the working directory or
//   a drive's `=C:` variable (this script watches `process.cwd` and `process.env` to tell), so the
//   real functions give the same answer on any machine; `null` where it read one.
// - `resolveIn` / `relativeIn`: every case again with a stand-in working directory and drive
//   variables, as `resolve_in` / `relative_in` take them, recorded off Windows (Node's
//   `isWindows` is false).

import path from "node:path";

if (process.version !== "v22.23.5") {
  throw new Error(`expected Node v22.23.5, this is ${process.version}`);
}
if (process.platform === "win32") {
  throw new Error("the cwd-injected cases assume Node's isWindows is false");
}

const PATHS = [
  "", ".", "..", "...", "/", "//", "///", "///a", "\\", "\\\\", "\\\\\\",
  "a", "a/", "a//", "a/b", "a/b/", "a//b", "/a/b/c", "/a/b/c/", "a\\b", "a\\b\\", "a/b\\c",
  "a\\b/c/", "/a\\b", "./a", "../a", "a/./b", "a/../b", "a/b/../../..", "/../a", "/a/../..",
  "./", "../", ".//", "..//", "foo/bar/../baz/./qux", "/a/b/c/./../d", "\\a", "\\a\\", "/a/",
  "//a", "//a/", "//a/b", "///a/b", "\\\\a\\b\\c\\",
  "C:", "C:\\", "C:/", "C:foo", "C:foo\\bar", "C:.", "C:..", "C:..\\..", "c:/x/../y",
  "C:\\x\\..\\..\\y", "C:\\\\x", "C:\\x\\", "c:", "1:", "1:\\x", "C:\\..", "C:\\.", "C:\\x/y\\",
  "\\\\server", "\\\\server\\", "\\\\server\\share", "\\\\server\\share\\",
  "\\\\server\\share\\dir", "\\\\server\\share\\dir\\..\\..", "\\\\server\\share\\dir\\..\\..\\..",
  "\\\\server\\share\\..", "//server/share/dir/file.txt", "\\\\server\\\\share", "\\\\\\server\\share",
  "\\\\?\\C:\\x", "\\\\?\\C:\\x\\..\\y", "\\\\?\\", "\\\\?\\COM1:", "\\\\?\\COM1:\\x", "\\\\.\\COM1:",
  "\\\\.\\pipe\\x", "\\\\.\\pipe\\x\\..", "\\\\.\\PHYSICALDRIVE0", "\\\\.\\", "\\\\?\\x:y",
  "CON", "con", "CON:", "CON:x", "CONx", "nul.txt", "NUL", "nul:", "NUL:.txt", "COM1", "COM1:",
  "COM1:x", "COM1x", "com1:\\x", "COM\u00b9:", "COM\u00b9x", "LPT9:", "LPT0:", "AUX:foo\\..\\bar",
  "PRN:\\", "a/CON:", "CON😀",
  "a:b", "ab:c", "foo:bar", "foo:", "foo:\\bar", "foo/c:bar", "./c:x", "a/b:c/..", "x/..\\c:y",
  "a:b:c", "a::", "x/../c:",
  ".gitignore", "a.", "a.b.c", "a..", ".a.b", "..a", "a/.b", "a/..b", "a/b.", "file.tar.gz",
  "/foo/bar.txt/", "dir/.", "dir/..", "...txt", "a/.", "C:.x", "C:\\.x", "C:a.b",
  "é/ü.txt", "C:\\Users\\Ünïcode\\ß", "/日本/語.md", "emoji/😀.png", "😀", "é", "a/é", "é/",
  "Ⱥ/x", "C:\\ȺB\\x", "İ", "ΑΣ\\Σ", "\u212A:\\x",
  "C:\\the api", "/the api/my file.txt", "the api\\x y.z", " ", " / ", "a /b",
  "C:\\Users\\x\\the api",
];

const SUFFIXES = [".txt", "txt", ".", "a", ".gz", "ü.txt", "\\", "/"];

const BASENAME_PAIRS = [
  ["ü/a/", "WXYZa"], ["aaa", "a"], ["aaa", "aa"], ["aaa", "aaa"], ["aaa", "aaaa"],
  ["a.txt", ".txt"], ["a.txt", "a.txt"], ["/a.txt", "a.txt"], ["/dir/a.txt/", "a.txt"],
  ["a.txt/", "t"], ["a.txt//", "xt"], ["file.js", ".ts"], ["file.js", "js"], ["file", ".js"],
  ["/aaa/", "a"], ["/aaa/b", "a"], ["/aaa/b", "/b"], ["a/b", "a/b"], ["a/b", "/b"],
  ["C:\\x.txt", ".TXT"], ["C:\\x.TXT", ".txt"], ["C:x", "x"], ["C:", "C:"], ["C:\\", "\\"],
  ["C:a", "C:a"], ["C:a", "a"], ["é.txt", "é.txt"], ["xé", "é"], ["xé", "Xé"], ["aé", "ũ"],
  ["éé/", "é/"], ["😀.png", "😀.png"], ["a😀", "😀"], ["a😀", "b😀"], ["😀", "a"],
  ["\\\\server\\share\\x.y", ".y"], ["a\\b.c", "b.c"], ["a\\b.c", "\\b.c"], ["a.b/", "b/"],
];

const JOINS = [
  [], [""], ["", ""], [".", "x/b", "..", "/b/c.js"], ["/.", "x/b", "..", "/b/c.js"],
  ["/foo", "../../../bar"], ["foo", "../../../bar"], ["foo/", "../../../bar"],
  ["foo/x", "../../../bar"], ["foo/x", "./bar"], ["foo/x/", "./bar"], ["foo/x/", ".", "bar"],
  ["./"], [".", "./"], [".", ".", "."], [".", "./", "."], [".", "/./", "."], [".", "/////./", "."],
  ["."], ["", "."], ["", "foo"], ["foo", "/bar"], ["", "/foo"], ["", "", "/foo"], ["", "", "foo"],
  ["foo", ""], ["foo/", ""], ["foo", "", "/bar"], ["./", "..", "/foo"], ["./", "..", "..", "/foo"],
  [".", "..", "..", "/foo"], ["", "..", "..", "/foo"], ["/"], ["/", "."], ["/", ".."],
  ["/", "..", ".."], ["", "/"], ["", "", "/"], [" /foo"], [" ", "foo"], [" ", "."], [" ", "/"],
  [" ", ""], ["/", "foo"], ["/", "/foo"], ["/", "//foo"], ["/", "", "/foo"], ["", "/", "foo"],
  ["", "/", "/foo"], ["//foo", "bar"], ["\\\\foo", "bar"], ["//foo/", "bar"], ["\\\\foo/", "bar"],
  ["//server", "share"], ["\\\\server", "share"], ["//server/", "share"], ["//", "server", "share"],
  ["\\\\", "server", "share"], ["///foo"], ["//foo//"], ["\\\\\\foo"], ["//", "foo"],
  ["c:"], ["c:."], ["c:", ""], ["", "c:"], ["c:.", "/"], ["c:.", "file"], ["c:", "/"], ["c:", "file"],
  ["C:\\a", "D:\\b"], ["C:\\a", "..", "..", "x"], ["a", "CON:", "b"], ["a", "COM1:", "b/c"],
  ["CON", "x"], ["nul.txt", "x"], ["a", "C:b"], ["a", "c:"], ["\\\\?\\C:\\", "x", ".."],
  ["\\\\.\\pipe", "x"], ["é", "ü.txt"], ["C:\\Users\\x", "the api", "src"], ["a", "", "b", "", "c"],
  ["a/", "/b/", "/c"], ["a\\", "\\b\\", "\\c"], ["foo:bar", "baz"], ["x", "a:"], ["x", "a:\\"],
  ["//", "CON:/x"], ["x/CON:", "..//y"], ["\\\\server\\share", "..", "x"],
];

const RESOLVES = [
  [], [""], ["."], ["/"], ["/a", "b"], ["/a", "/b"], ["a", "/b", "c"], ["/a/b", "../c"],
  ["/a", "..", "..", "x"], ["/", "a//b/", "./c"], ["/a", ""], ["", "/a"], ["/foo/bar", "./baz"],
  ["/foo/bar", "/tmp/file/"], ["/var/lib", "../", "file/"], ["/some/dir", ".", "/absolute/"],
  ["/x", "é", "ü.txt"], ["/x\\y", "z"], ["C:\\"], ["C:\\a", "b"], ["C:\\a", "D:\\b"],
  ["C:\\a", "D:b"], ["C:\\a", "c:b"], ["C:\\a", "C:b"], ["c:/ignore", "d:\\a/b\\c/d", "\\e.exe"],
  ["c:/ignore", "c:/some/file"], ["d:/ignore", "d:some/dir//"], ["C:\\x", "\\y"],
  ["\\\\server\\share", "..", "relative\\"], ["\\\\server\\share\\x", "c:\\y"],
  ["c:\\y", "\\\\server\\share\\x"], ["//server/share", "a"], ["\\\\server\\share"], ["\\\\server"],
  ["\\\\?\\C:\\x", "y"], ["\\\\.\\pipe\\x", "..", "y"], ["\\\\.\\COM1:", "x"], ["C:", "foo"],
  ["C:foo"], ["C:\\", "C:foo"], ["C:\\a\\b", "..\\..\\..\\.."], ["c:\\Users", "C:\\Windows"],
  ["C:\\a", "CON"], ["C:\\a", "nul.txt"], ["C:\\a", "COM1:"], ["/", "C:\\x"], ["C:\\x", "/"],
  ["C:\\Users\\x", "the api"], ["C:\\Users\\Ünïcode", "ß", "..", "é"], ["foo", "bar"], ["a/b"],
  [".."], ["\\"], ["\\foo"], ["\\\\server\\share\\", "..\\..\\x"], ["E:"], ["E:x"], ["G:x"],
  ["D:\\", "E:x"], ["C:\\a", "E:x"], ["Ⱥ"], ["k:foo"], ["C:x", "D:y"], ["\\\\server\\share", "C:x"],
  ["C:\\a", "\\\\server\\share\\b", "c"], ["x", "C:\\a", "D:", "y"], ["//", "a"], ["///a/b"],
];

const RELATIVES = [
  ["/a/b", "/a/b"], ["/a/b", "/a/b/c"], ["/a/b/c", "/a/b"], ["/a/b", "/a/bc"], ["/a/bc", "/a/b"],
  ["/", "/a"], ["/a", "/"], ["/", "/"], ["/var/lib", "/var"], ["/var/lib", "/bin"],
  ["/var/lib", "/var/apache"], ["/var/", "/var/lib"], ["/", "/var/lib"],
  ["/foo/test", "/foo/test/bar/package.json"], ["/Users/a/web/b/test/mails", "/Users/a/web/b"],
  ["/foo/bar/baz-quux", "/foo/bar/baz"], ["/foo/bar/baz", "/foo/bar/baz-quux"],
  ["/baz-quux", "/baz"], ["/baz", "/baz-quux"], ["/page1/page2/foo", "/"], ["/é/ü", "/é/x"],
  ["/A/b", "/a/b"], ["/a//b", "/a/b/c/"], ["/the api", "/the api/src"], ["/x/..", "/y"],
  ["c:/blah\\blah", "d:/games"], ["c:/aaaa/bbbb", "c:/aaaa"], ["c:/aaaa/bbbb", "c:/cccc"],
  ["c:/aaaa/bbbb", "c:/aaaa/bbbb"], ["c:/aaaa/", "c:/aaaa/cccc"], ["c:/", "c:\\aaaa\\bbbb"],
  ["c:/aaaa/bbbb", "d:\\"], ["c:/AaAa/bbbb", "c:/aaaa/bbbb"], ["c:/aaaaa/", "c:/aaaa/cccc"],
  ["C:\\foo\\bar\\baz\\quux", "C:\\"], ["C:\\foo\\test", "C:\\foo\\test\\bar\\package.json"],
  ["C:\\foo\\bar\\baz-quux", "C:\\foo\\bar\\baz"], ["C:\\foo\\bar\\baz", "C:\\foo\\bar\\baz-quux"],
  ["\\\\foo\\bar", "\\\\foo\\bar\\baz"], ["\\\\foo\\bar\\baz", "\\\\foo\\bar"],
  ["\\\\foo\\bar\\baz-quux", "\\\\foo\\bar\\baz"], ["\\\\foo\\bar\\baz", "\\\\foo\\bar\\baz-quux"],
  ["C:\\baz-quux", "C:\\baz"], ["C:\\baz", "C:\\baz-quux"], ["\\\\foo\\baz-quux", "\\\\foo\\baz"],
  ["\\\\foo\\baz", "\\\\foo\\baz-quux"], ["C:\\baz", "\\\\foo\\bar\\baz"],
  ["\\\\foo\\bar\\baz", "C:\\baz"], ["C:\\Users\\Ünïcode\\ß", "C:\\users\\üNÏCODE"],
  ["C:\\ȺB\\x", "c:\\ⱥb\\y"], ["C:\\ȺB\\x", "C:\\ȺB\\y"], ["C:\\İ\\x", "C:\\i̇\\x"],
  ["C:\\a\\İ", "C:\\a"], ["C:\\a", "C:\\a\\İ\\b"], ["C:\\İ", "D:\\x"], ["C:\\ΑΣ\\x", "C:\\ας\\y"],
  ["C:\\a", "c:\\A"], ["C:\\x", "D:\\x"], ["C:\\x\\y", "c:\\X\\Z"], ["\\\\?\\C:\\x", "\\\\?\\C:\\y"],
  ["\\\\.\\pipe\\a", "\\\\.\\pipe\\b"], ["C:\\a\\b", "C:\\a\\b\\"], ["\\\\server\\share", "\\\\server\\share\\x"],
  ["\\\\server\\share\\x", "\\\\server\\share"], ["\\\\server\\share", "\\\\SERVER\\SHARE"],
  ["\\\\s1\\share", "\\\\s2\\share"], ["C:\\a", "C:\\a\\b c\\d"],
  ["C:\\Users\\x\\the api", "C:\\Users\\x\\the api\\src"], ["C:\\a\\b", "C:\\a\\é"],
  ["C:\\é\\b", "C:\\é\\c"], ["C:\\😀\\a", "C:\\😀\\b"], ["C:\\", "C:\\"], ["C:\\", "D:\\"],
  ["a", "b"], ["", "/x"], ["C:", "C:\\x"], ["C:foo", "C:\\x"], ["\\a", "\\b"], ["x", "x"],
  ["", ""], ["a/b", "a/c"], ["E:x", "E:\\y"], ["\u212A:\\x", "k:\\x"],
];

const CWDS = [
  "/home/u/proj", "C:\\Users\\Ünï\\proj", "\\\\srv\\share\\proj", "e:\\", "", "relative\\dir",
  "\u212A:\\kelvin",
];
const ENV = { "=C:": "C:\\from\\env", "=D:": "d:\\Elsewhere", "=E:": "F:\\wrong-drive", "=G:": "" };

// Runs `fn` with `process.cwd` and the `=X:` variables replaced, and says whether it read them.
const realCwd = process.cwd;
const realEnv = process.env;
function withProcess(cwd, env, fn) {
  let consulted = false;
  process.cwd = () => {
    consulted = true;
    return cwd ?? realCwd();
  };
  process.env = new Proxy(env ?? realEnv, {
    get(target, key) {
      if (typeof key === "string" && key.startsWith("=")) consulted = true;
      return target[key];
    },
  });
  try {
    return { value: fn(), consulted };
  } finally {
    process.cwd = realCwd;
    process.env = realEnv;
  }
}

function independent(fn) {
  const { value, consulted } = withProcess(undefined, undefined, fn);
  return consulted ? null : value;
}

const flavours = { posix: path.posix, win32: path.win32 };
const both = (fn) => ({ posix: fn(flavours.posix), win32: fn(flavours.win32) });

const fixture = {
  node: process.version,
  single: PATHS.map((p) => ({
    path: p,
    ...both((f) => [f.normalize(p), f.isAbsolute(p), f.dirname(p), f.basename(p), f.extname(p)]),
  })),
  basename: [
    ...PATHS.flatMap((p) => SUFFIXES.map((s) => [p, s])),
    ...BASENAME_PAIRS,
  ].map(([p, s]) => ({ path: p, suffix: s, ...both((f) => f.basename(p, s)) })),
  join: JOINS.map((args) => ({ args, ...both((f) => f.join(...args)) })),
  resolve: RESOLVES.map((args) => ({ args, ...both((f) => independent(() => f.resolve(...args))) })),
  relative: RELATIVES.map(([from, to]) => ({
    from,
    to,
    ...both((f) => independent(() => f.relative(from, to))),
  })),
  env: ENV,
  resolveIn: CWDS.flatMap((cwd) =>
    RESOLVES.map((args) => ({
      cwd,
      args,
      ...both((f) => withProcess(cwd, ENV, () => f.resolve(...args)).value),
    })),
  ),
  relativeIn: CWDS.flatMap((cwd) =>
    RELATIVES.map(([from, to]) => ({
      cwd,
      from,
      to,
      ...both((f) => withProcess(cwd, ENV, () => f.relative(from, to)).value),
    })),
  ),
};

// One case per line, so a change to Node's answers reads as a diff of the cases it touched.
const lines = [];
for (const [key, value] of Object.entries(fixture)) {
  if (Array.isArray(value)) {
    lines.push(`  ${JSON.stringify(key)}: [\n${value.map((c) => `    ${JSON.stringify(c)}`).join(",\n")}\n  ]`);
  } else {
    lines.push(`  ${JSON.stringify(key)}: ${JSON.stringify(value)}`);
  }
}
process.stdout.write(`{\n${lines.join(",\n")}\n}\n`);
