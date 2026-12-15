// The shell's end-to-end smoke test: the real shell binary, the real renderer build, driven over
// WebDriver by tauri-driver and WebKitWebDriver. Run it with ./run.sh beside it, which builds what
// it needs and gives it a display and a session bus; this file expects both.
//
//   node smoke.mjs fake    the fake backend (tests/fixtures/fake-backend.mjs)
//   node smoke.mjs real    EO's real TypeScript backend (apps/desktop/out/shell/index.js)
//
// Everything runs with a throwaway HOME and data directory, and a PATH holding only `node`, so
// no agent CLI on this machine can be reached. Nothing here calls a model.
//
// No WebDriver client library: the handful of endpoints used are plain fetches.

import { spawn } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const shellDir = resolve(here, "..");
const desktopDir = resolve(shellDir, "../desktop");
const mode = process.argv[2] ?? "fake";
const binary = process.env.EO_SHELL_BINARY ?? join(shellDir, "target/debug/eo-shell");
const port = Number(process.env.EO_E2E_PORT ?? 4444);
const webdriver = `http://127.0.0.1:${port}`;

const results = [];

/** Equal as JSON, whatever order the keys came back in. */
function same(a, b) {
  const sorted = (value) =>
    Array.isArray(value)
      ? value.map(sorted)
      : value !== null && typeof value === "object"
        ? Object.fromEntries(Object.keys(value).sort().map((key) => [key, sorted(value[key])]))
        : value;
  return JSON.stringify(sorted(a)) === JSON.stringify(sorted(b));
}
let failed = false;

function check(name, ok, detail = "") {
  results.push({ name, ok });
  if (!ok) failed = true;
  console.log(`${ok ? "  ok  " : "  FAIL"} ${name}${detail ? ` — ${detail}` : ""}`);
}

const sleep = (ms) => new Promise((done) => setTimeout(done, ms));

async function wd(method, path, body) {
  const response = await fetch(`${webdriver}${path}`, {
    method,
    headers: { "content-type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const json = await response.json().catch(() => ({}));
  if (!response.ok) throw new Error(`${method} ${path}: ${response.status} ${JSON.stringify(json.value ?? json)}`);
  return json.value;
}

let session;
const run = (script, args = []) => wd("POST", `/session/${session}/execute/sync`, { script, args });
const runAsync = (script, args = []) => wd("POST", `/session/${session}/execute/async`, { script, args });
/** `window.eo.ipc.invoke` from inside the page, answered with the IpcResult. */
const invoke = (channel, ...payload) =>
  runAsync(
    `const done = arguments[arguments.length - 1];
     const [channel, hasPayload, payload] = arguments;
     (hasPayload ? window.eo.ipc.invoke(channel, payload) : window.eo.ipc.invoke(channel)).then(done, (e) => done({ thrown: String(e) }));`,
    [channel, payload.length > 0, payload[0] ?? null],
  );

/** The shell's binary and the `node` it starts its backend with (EO_SHELL_NODE below). */
const executables = new Set([realpathSync(binary), realpathSync(process.execPath)]);

/** This run's shell and backend processes, told apart by the data directory in their environment. */
function ours() {
  const pids = [];
  for (const entry of readdirSync("/proc")) {
    if (!/^\d+$/.test(entry)) continue;
    try {
      // By executable, not by `comm`: Node names its main thread differently across versions.
      if (!executables.has(realpathSync(`/proc/${entry}/exe`))) continue;
      if (readFileSync(`/proc/${entry}/environ`, "latin1").split("\0").includes(`EO_SHELL_USER_DATA=${userData}`)) pids.push(Number(entry));
    } catch {
      // Gone, or not ours to read.
    }
  }
  return pids;
}

/** Clicks the overlay's close button, as a person would, and waits for the shell and its backend to exit. */
async function closeLikeAPerson() {
  const running = ours();
  check("the shell and its backend are running", running.length >= 2, `${running.length} processes`);
  await run("document.querySelector('[data-eo-window-controls]').shadowRoot.querySelector('[data-action=\"close\"]').click()").catch(() => {});
  const gone = await until("the shell and its backend to exit", () => ours().length === 0, 20_000).catch(() => false);
  const left = ours().map((pid) => { try { return readFileSync(`/proc/${pid}/comm`, "utf8").trim(); } catch { return String(pid); } });
  check("closing the main window asks the backend, which quits, and every process exits", gone === true, `left: ${left.join(", ")}`);
  session = undefined;
}

async function until(what, test, timeoutMs = 20_000) {
  const started = Date.now();
  let last;
  while (Date.now() - started < timeoutMs) {
    try {
      last = await test();
      if (last) return last;
    } catch (error) {
      last = error;
    }
    await sleep(250);
  }
  throw new Error(`timed out waiting for ${what} (last: ${last instanceof Error ? last.message : JSON.stringify(last)})`);
}

// ─── The throwaway machine ───

const scratch = mkdtempSync(join(tmpdir(), "eo-shell-e2e-"));
const home = join(scratch, "home");
const userData = join(scratch, "userData");
const bin = join(scratch, "bin");
for (const directory of [home, userData, bin]) mkdirSync(directory, { recursive: true });
symlinkSync(process.execPath, join(bin, "node"));

const backend = mode === "real" ? join(desktopDir, "out/shell/index.js") : join(shellDir, "tests/fixtures/fake-backend.mjs");
if (!existsSync(binary)) throw new Error(`no shell binary at ${binary}: cargo build first (run.sh does)`);
if (!existsSync(backend)) throw new Error(`no backend at ${backend}`);

const env = {
  PATH: `${bin}:/usr/bin:/bin`,
  HOME: home,
  XDG_CONFIG_HOME: join(home, ".config"),
  XDG_DATA_HOME: join(home, ".local/share"),
  XDG_CACHE_HOME: join(home, ".cache"),
  DISPLAY: process.env.DISPLAY ?? "",
  XAUTHORITY: process.env.XAUTHORITY ?? "",
  DBUS_SESSION_BUS_ADDRESS: process.env.DBUS_SESSION_BUS_ADDRESS ?? "",
  XDG_RUNTIME_DIR: process.env.XDG_RUNTIME_DIR ?? scratch,
  EO_SHELL_USER_DATA: userData,
  EO_SHELL_BACKEND: backend,
  EO_SHELL_NODE: process.execPath,
  // What this test holds is the link to a Node backend, and since L1 (rust/W8.md) a launch spawns
  // one only where a kill switch is set: this one hands the core back to Node, as Linux launched
  // before L1. The launch with no Node is the e2e suite's, against the Tauri build.
  EO_RUST_OFF: "core",
  // Chromium's plaintext store, as Playwright forces on an Electron e2e.
  EO_PASSWORD_STORE: "basic",
  EO_FAKE_BACKEND_LOG: join(scratch, "fake-backend.log"),
  WEBKIT_DISABLE_COMPOSITING_MODE: "1",
};

/** A program on the PATH this script was started with, which the shell's own PATH leaves out. */
function onPath(name) {
  for (const directory of (process.env.PATH ?? "").split(":")) {
    if (directory !== "" && existsSync(join(directory, name))) return join(directory, name);
  }
  throw new Error(`${name} is not on PATH`);
}

// A window manager, where there is one, so full screen and window placement mean something on
// a virtual display. Without one the full-screen check is skipped.
let windowManager;
try {
  windowManager = spawn(onPath("openbox"), ["--sm-disable"], { env, stdio: "ignore" });
} catch {
  console.log("  (no openbox: running without a window manager)");
}
await sleep(500);

const driver = spawn(process.env.EO_E2E_TAURI_DRIVER ?? onPath("tauri-driver"), ["--port", String(port), "--native-driver", process.env.EO_E2E_NATIVE_DRIVER ?? "/usr/bin/WebKitWebDriver"], {
  env,
  stdio: ["ignore", "inherit", "inherit"],
});

async function main() {
  console.log(`eo-shell e2e against the ${mode} backend`);
  await until("tauri-driver", async () => (await fetch(`${webdriver}/status`)).ok);
  const created = await wd("POST", "/session", {
    capabilities: { alwaysMatch: { "tauri:options": { application: binary } } },
  });
  session = created.sessionId;

  // ─── The window loads the real renderer ───

  await until("the renderer to draw", () => run("return document.readyState === 'complete' && document.getElementById('root')?.childElementCount > 0"));
  const page = await run(`return {
    href: location.href,
    title: document.title,
    script: document.querySelector('script[type="module"]')?.getAttribute('src') ?? null,
    csp: document.querySelector('meta[http-equiv="Content-Security-Policy"]')?.getAttribute('content') ?? null,
    rootChildren: document.getElementById('root').childElementCount,
  }`);
  const builtIndex = readFileSync(join(desktopDir, "out/renderer/index.html"), "utf8");
  const builtScript = builtIndex.match(/<script type="module" crossorigin src="([^"]+)"/)?.[1];
  check("the window loads the renderer build", page.href.startsWith("tauri://localhost/") && page.script === builtScript, `${page.href} ${page.script}`);
  check("the renderer drew into #root", page.rootChildren > 0);
  check(
    "the renderer's CSP is the one it was built with",
    page.csp === "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:",
    page.csp,
  );

  // ─── window.eo ───

  const eo = await run(`return {
    type: typeof window.eo,
    invoke: typeof window.eo?.ipc?.invoke,
    subscribe: typeof window.eo?.ipc?.subscribe,
    versions: typeof window.eo?.versions,
    frozen: Object.isFrozen(window.eo),
  }`);
  check("window.eo has the preload's shape", eo.type === "object" && eo.invoke === "function" && eo.subscribe === "function" && eo.versions === "object" && eo.frozen, JSON.stringify(eo));

  if (mode === "real") {
    const projects = await invoke("projects:list");
    check("a real projects:list comes back ok", projects?.ok === true && Array.isArray(projects.data?.projects), JSON.stringify(projects).slice(0, 200));
    const refused = await invoke("projects:list", "not an object");
    check("a payload the contract refuses comes back in the envelope", refused?.ok === false, JSON.stringify(refused).slice(0, 200));
    // Read in Rust from the backend's own file (rust/eo-core/src/ported/settings.rs), beside its writes.
    const before = await invoke("debug:getMode");
    check("debug:getMode is read in Rust from the backend's database", same(before, { ok: true, data: { enabled: false } }), JSON.stringify(before));
    // debug:setMode is written in Rust (rust/eo-core/src/ported/settings.rs); debug:window is still the
    // backend's, and reads the same setting itself before it opens anything.
    // One script, since WebDriver runs one command at a time: listen, write, and wait for the push.
    const { set, pushed } = await runAsync(
      `const done = arguments[arguments.length - 1];
       let pushed = "no push";
       const stop = window.eo.ipc.subscribe("config:changed", (payload) => { pushed = payload === undefined ? "undefined" : payload; });
       window.eo.ipc.invoke("debug:setMode", { enabled: true }).then((set) => setTimeout(() => { stop(); done({ set, pushed }); }, 1000));`,
      [],
    );
    const after = await invoke("debug:getMode");
    check("a write made in Rust is read back in Rust", set?.ok === true && same(after, { ok: true, data: { enabled: true } }), JSON.stringify({ set, after }));
    check("its push reaches the window through the backend", same(pushed, {}), JSON.stringify(pushed));
    const opened = await invoke("debug:window");
    check("the backend reads the write Rust made", same(opened, { ok: true, data: { opened: true } }), JSON.stringify(opened));
    await invoke("debug:setMode", { enabled: false });
    const closed = await invoke("debug:window");
    check("and reads it changing back", same(closed, { ok: true, data: { opened: false } }), JSON.stringify(closed));
    const firstRun = await invoke("firstRun:state");
    check("firstRun:state is read in Rust", same(firstRun, { ok: true, data: { done: false, mode: null } }), JSON.stringify(firstRun));
    const tour = await invoke("firstRun:tourState");
    check("firstRun:tourState is read in Rust", same(tour, { ok: true, data: { due: false } }), JSON.stringify(tour));
    const text = await run("return document.body.innerText");
    check("the renderer shows EO, not a transport error", text.length > 0 && !text.includes("could not reach") && !text.includes("has not finished starting"), text.slice(0, 120).replace(/\s+/g, " "));
    await closeLikeAPerson();
    return;
  }

  // ─── An invoke round-trips, undefined apart from null ───

  const echoed = await invoke("fake:echo", { a: 1 });
  check("an invoke round-trips with its payload", same(echoed, { ok: true, data: { window: "main", hasPayload: true, payload: { a: 1 } } }), JSON.stringify(echoed));
  const absent = await invoke("fake:echo");
  check("undefined reaches the backend as no payload", absent?.data?.hasPayload === false, JSON.stringify(absent));
  const nulled = await invoke("fake:echo", null);
  check("null reaches the backend as null", nulled?.data?.hasPayload === true && nulled.data.payload === null, JSON.stringify(nulled));
  const unknown = await invoke("items:list");
  check("a channel the backend refuses is refused in the envelope", unknown?.ok === false && typeof unknown.error?.message === "string", JSON.stringify(unknown));

  // ─── A push arrives ───

  const pushed = await runAsync(`const done = arguments[arguments.length - 1];
    const off = window.eo.ipc.subscribe('fake:pushed', (payload) => { off(); done({ payload }); });
    window.eo.ipc.invoke('fake:push', { hello: 'world' });`);
  check("a push arrives on push:<channel>", same(pushed, { payload: { hello: "world" } }), JSON.stringify(pushed));
  const bare = await runAsync(`const done = arguments[arguments.length - 1];
    const off = window.eo.ipc.subscribe('fake:pushed', (payload) => { off(); done({ undefined: payload === undefined, args: arguments.length }); });
    window.eo.ipc.invoke('fake:push');`);
  check("a push with no payload is delivered as undefined", bare?.undefined === true, JSON.stringify(bare));
  const unsubscribed = await runAsync(`const done = arguments[arguments.length - 1];
    let heard = 0;
    const off = window.eo.ipc.subscribe('fake:pushed', () => { heard += 1; });
    off();
    window.eo.ipc.invoke('fake:push', 1).then(() => setTimeout(() => done(heard), 300));`);
  check("an unsubscribed listener hears nothing", unsubscribed === 0, String(unsubscribed));

  // ─── hello ───

  const hello = (await invoke("fake:hello"))?.data;
  check("hello names the data directory the shell was given", hello?.userDataPath === userData, hello?.userDataPath);
  check(
    "hello carries linux basic_text: the peanuts v10, no v11, not available",
    hello?.keychain?.scheme === "linux" &&
      hello.keychain.backend === "basic_text" &&
      hello.keychain.v10 === "/WIf5aK0AlOd+hR8qScneA==" &&
      hello.keychain.v11 === null &&
      hello.keychain.available === false,
    JSON.stringify(hello?.keychain),
  );
  check("hello says linux and not packaged", hello?.platform === "linux" && hello.isPackaged === false && hello.resourcesPath === null);

  // ─── The main window's chrome ───

  // On Linux each end draws what the desktop's button layout puts there (ui.rs `button_layout`,
  // GNOME's `button-layout`), so how many controls there are is this machine's to say; where
  // they are and how big is the overlay's.
  const chrome = await run(`const host = document.querySelector('[data-eo-window-controls]');
    const end = (side) => {
      const group = host?.shadowRoot?.querySelector('[data-side="' + side + '"]');
      const box = group?.getBoundingClientRect();
      return { buttons: group?.querySelectorAll('button').length ?? 0, left: box?.left ?? null, right: box?.right ?? null, top: box?.top ?? null, width: box?.width ?? 0, height: box?.height ?? 0 };
    };
    return {
      leading: end('leading'),
      trailing: end('trailing'),
      viewport: document.documentElement.clientWidth,
      overlay: navigator.windowControlsOverlay?.visible ?? null,
      rect: navigator.windowControlsOverlay?.getTitlebarAreaRect().height ?? null,
    }`);
  const drawnEnd = (end) => end.buttons === 0 || (end.width === end.buttons * 32 && end.height === 51 && end.top === 0);
  check(
    "the title bar overlay draws the desktop's controls, 32×51 each, at the ends of the title bar",
    chrome.leading.buttons + chrome.trailing.buttons > 0 &&
      drawnEnd(chrome.leading) &&
      drawnEnd(chrome.trailing) &&
      (chrome.leading.buttons === 0 || chrome.leading.left === 0) &&
      (chrome.trailing.buttons === 0 || chrome.trailing.right === chrome.viewport),
    JSON.stringify(chrome),
  );
  const leadingWidth = chrome.leading.buttons * 32;
  const endsWidth = leadingWidth + chrome.trailing.buttons * 32;
  check("navigator.windowControlsOverlay answers as Electron's overlay does", chrome.overlay === true && chrome.rect === 51, JSON.stringify(chrome));
  const rewritten = await runAsync(`const done = arguments[arguments.length - 1];
    const probe = document.createElement('div');
    probe.style.paddingRight = 'calc(1rem + (100vw - env(titlebar-area-x, 0px) - env(titlebar-area-width, 100vw)))';
    probe.style.height = 'env(titlebar-area-height, 0px)';
    const kept = probe.getAttribute('style');
    document.body.appendChild(probe);
    setTimeout(() => { const text = probe.getAttribute('style'); const box = probe.getBoundingClientRect(); probe.remove(); done({ kept, text, height: box.height, padding: getComputedStyle(document.body).getPropertyValue('x') }); }, 100);`);
  check(
    "env(titlebar-area-*) in an inline style is answered with the overlay's area",
    rewritten.kept.includes("titlebar-area") &&
      rewritten.text.includes(`100vw - ${leadingWidth}px - calc(100vw - ${endsWidth}px)`) &&
      !rewritten.text.includes("titlebar-area") &&
      rewritten.height === 51,
    JSON.stringify(rewritten),
  );
  const drag = await run(`const row = document.createElement('div'); row.className = 'app-drag';
    const button = document.createElement('button'); row.appendChild(button); document.body.appendChild(row);
    const answer = { row: window.__EO_SHELL_DRAG_REGION__(row), button: window.__EO_SHELL_DRAG_REGION__(button), body: window.__EO_SHELL_DRAG_REGION__(document.body) };
    row.remove(); return answer;`);
  check("an .app-drag row drags and the controls in it do not", drag.row === true && drag.button === false && drag.body === false, JSON.stringify(drag));

  const coloured = await invoke("fake:call", { method: "setTitleBarColours", args: { color: "#123456", symbolColor: "#abcdef" } });
  const paint = await until("the controls to recolour", () =>
    run(`const host = document.querySelector('[data-eo-window-controls]'); return host.style.getPropertyValue('--eo-controls-bg') === '#123456' ? host.style.getPropertyValue('--eo-controls-ink') : null`),
  );
  check("setTitleBarColours recolours the controls and answers true", coloured?.data?.value === true && paint === "#abcdef", JSON.stringify(coloured));

  // ─── Channels answered in Rust (rust/eo-core/src/ported), which this backend does not answer at all ───

  const version = await invoke("app:getVersion");
  check("app:getVersion is answered in Rust", version?.ok === true && typeof version.data?.version === "string" && version.data.version.length > 0, JSON.stringify(version));
  const windowState = await invoke("window:state");
  check("window:state is answered in Rust, from the window itself", same(windowState, { ok: true, data: { fullScreen: false } }), JSON.stringify(windowState));
  const titleBar = await invoke("window:titleBar", { color: "#204060", symbolColor: "#f0e0d0" });
  const repainted = await until("the controls to recolour", () =>
    run(`const host = document.querySelector('[data-eo-window-controls]'); return host.style.getPropertyValue('--eo-controls-bg') === '#204060' ? host.style.getPropertyValue('--eo-controls-ink') : null`),
  );
  check("window:titleBar recolours the controls from Rust", same(titleBar, { ok: true, data: { applied: true } }) && repainted === "#f0e0d0", JSON.stringify(titleBar));
  const refusedColour = await invoke("window:titleBar", { color: "red", symbolColor: "#f0e0d0" });
  check("a colour the contract refuses is refused in its words", refusedColour?.ok === false && refusedColour.error?.issues?.[0] === "Invalid string: must match pattern /^#[0-9a-f]{6}$/i", JSON.stringify(refusedColour));

  // ─── External links never open in the app ───

  const handlesBefore = await wd("GET", `/session/${session}/window/handles`);
  const opened = await run(`const opened = window.open('https://example.com/', '_blank');
    const a = document.createElement('a'); a.href = 'https://example.com/other'; a.target = '_blank'; document.body.appendChild(a); a.click(); a.remove();
    return opened === null;`);
  await sleep(1000);
  const handlesAfter = await wd("GET", `/session/${session}/window/handles`);
  const still = await run("return location.href");
  check("window.open and target=_blank open no window in the app", opened === true && handlesAfter.length === handlesBefore.length && still.startsWith("tauri://localhost/"), `${handlesBefore.length} → ${handlesAfter.length}`);

  // ─── The canvas and debug windows ───

  const mainHandle = await wd("GET", `/session/${session}/window`);
  const canvas = await invoke("fake:call", { method: "openCanvas", args: { path: "/items/x" } });
  check("openCanvas answers true", canvas?.data?.value === true, JSON.stringify(canvas));
  const handles = await until("the canvas window", async () => {
    const all = await wd("GET", `/session/${session}/window/handles`);
    return all.length === handlesBefore.length + 1 ? all : null;
  });
  const canvasHandle = handles.find((handle) => handle !== mainHandle);
  await wd("POST", `/session/${session}/window`, { handle: canvasHandle });
  const inCanvas = await until("the canvas page", () =>
    run("return document.readyState === 'complete' ? { search: location.search, hash: location.hash, eo: typeof window.eo, chrome: document.querySelector('[data-eo-window-controls]') === null } : null"),
  );
  check("the canvas window loads ?window=canvas#<path> with window.eo and no overlay", inCanvas.search === "?window=canvas" && inCanvas.hash === "#/items/x" && inCanvas.eo === "object" && inCanvas.chrome, JSON.stringify(inCanvas));
  const fromCanvas = await invoke("fake:echo", 1);
  check("an invoke from the canvas says it came from the canvas", fromCanvas?.data?.window === "canvas", JSON.stringify(fromCanvas));
  await wd("POST", `/session/${session}/window`, { handle: mainHandle });
  await invoke("fake:call", { method: "closeCanvas", args: {} });
  await until("the canvas to close", async () => (await wd("GET", `/session/${session}/window/handles`)).length === handlesBefore.length);
  const boundsFile = join(userData, "windows", "canvas.json");
  const saved = await until("canvas.json", () => existsSync(boundsFile) && JSON.parse(readFileSync(boundsFile, "utf8")));
  check("closing the canvas saves its bounds where Electron does", saved.width > 0 && saved.height > 0 && Number.isInteger(saved.x), JSON.stringify(saved));
  const events = (await invoke("fake:events"))?.data ?? [];
  const states = events.filter((event) => event.name === "state");
  check(
    "the backend is told the canvas opened and closed, and that there is a main window",
    states.some((s) => s.canvas === true && s.mainWindow === true) && states.at(-1)?.canvas === false && states.at(-1)?.mainWindow === true,
    JSON.stringify(states),
  );

  const debug = await invoke("fake:call", { method: "openDebug", args: {} });
  const debugHandles = await until("the debug window", async () => {
    const all = await wd("GET", `/session/${session}/window/handles`);
    return all.length === handlesBefore.length + 1 ? all : null;
  });
  await wd("POST", `/session/${session}/window`, { handle: debugHandles.find((handle) => handle !== mainHandle) });
  const inDebug = await until("the debug page", () => run("return document.readyState === 'complete' ? location.search + location.hash : null"));
  check("openDebug opens ?window=debug#/", debug?.data?.value === true && inDebug === "?window=debug#/", inDebug);
  await wd("POST", `/session/${session}/window`, { handle: mainHandle });

  // ─── Full screen tells the renderer ───

  const pressF11 = () =>
    wd("POST", `/session/${session}/actions`, {
      actions: [{ type: "key", id: "keyboard", actions: [{ type: "keyDown", value: "\uE03B" }, { type: "keyUp", value: "\uE03B" }] }],
    });
  const heard = () =>
    runAsync(`const done = arguments[arguments.length - 1];
      const off = window.eo.ipc.subscribe('window:changed', (payload) => { off(); done({ payload }); });
      setTimeout(() => { off(); done({ timeout: true }); }, 8000);`);
  const lastState = async () => (await invoke("fake:events"))?.data?.filter((event) => event.name === "state").at(-1);

  const entering = heard();
  await sleep(200);
  await pressF11();
  const entered = await entering;
  if (entered.timeout && windowManager === undefined) {
    console.log("  skip full screen: no window manager to make the window full screen");
  } else {
    const state = await until("the backend to hear full screen", async () => ((await lastState())?.fullScreen === true ? lastState() : null), 5000).catch(() => null);
    const hidden = await run("return document.querySelector('[data-eo-window-controls]').style.display");
    check("F11 makes the main window full screen, pushes window:changed and tells the backend", same(entered.payload, {}) && state?.fullScreen === true, JSON.stringify(entered));
    check("full screen hides the window controls", hidden === "none", hidden);
    const leaving = heard();
    await sleep(200);
    await pressF11();
    const left = await leaving;
    const after = await until("the backend to hear the window leave full screen", async () => ((await lastState())?.fullScreen === false ? true : null), 5000).catch(() => false);
    check("F11 again leaves full screen and says so", same(left.payload, {}) && after === true, JSON.stringify(left));
  }

  // ─── The canvas reopens where it was ───

  await invoke("fake:call", { method: "openCanvas", args: { path: "/" } });
  const reopened = await until("the canvas to reopen", async () => {
    const all = await wd("GET", `/session/${session}/window/handles`);
    return all.length >= 2 ? all : null;
  });
  await sleep(1500);
  await invoke("fake:call", { method: "closeCanvas", args: {} });
  await until("the canvas to close again", async () => (await wd("GET", `/session/${session}/window/handles`)).length < reopened.length);
  const resaved = JSON.parse(readFileSync(boundsFile, "utf8"));
  check(
    "a canvas reopened from its saved bounds saves the same outer size",
    windowManager === undefined || (resaved.width === saved.width && resaved.height === saved.height),
    `${JSON.stringify(saved)} → ${JSON.stringify(resaved)}`,
  );
  check("the canvas's first outer size is Electron's default, 1100×760", windowManager === undefined || (saved.width === 1100 && saved.height === 760), JSON.stringify(saved));

  // ─── A second launch shows the first ───

  const before = ours().length;
  const second = spawn(binary, [], { env, stdio: "ignore" });
  const secondExit = await Promise.race([new Promise((done) => second.on("exit", (code) => done(code))), sleep(10_000).then(() => "still running")]);
  check("a second launch exits and leaves the first running", secondExit === 0 && ours().length === before, `exit ${secondExit}, ${before} → ${ours().length}`);

  // ─── Native dialogs answer ───

  let xdotool;
  try {
    xdotool = onPath("xdotool");
  } catch {
    console.log("  skip native dialogs: no xdotool to press their keys");
  }
  if (xdotool !== undefined) {
    /** Presses `key` in whatever window has the focus once a dialog has had time to appear. */
    const pressSoon = (key, ms = 1500) =>
      sleep(ms).then(() => new Promise((done) => spawn(xdotool, ["key", key], { env, stdio: "ignore" }).on("exit", done)));
    const question = { title: "Agents are working", message: "Close EO?", detail: "One agent is working.", buttons: ["Keep EO open", "Close when finished", "Stop agents and close"], defaultIndex: 0 };
    let [answer] = await Promise.all([invoke("fake:call", { method: "askQuestion", args: { ...question, defaultIndex: 1 } }), pressSoon("Escape")]);
    check("askQuestion dismissed answers its default index", answer?.data?.value === 1, JSON.stringify(answer));
    [answer] = await Promise.all([invoke("fake:call", { method: "askQuestion", args: { ...question, defaultIndex: 2 } }), pressSoon("Return")]);
    check("askQuestion's default button is the one Return presses", answer?.data?.value === 2, JSON.stringify(answer));
    [answer] = await Promise.all([invoke("fake:call", { method: "showErrorBox", args: { title: "EO could not start", message: "Another EO is using this data." } }), pressSoon("Return")]);
    check("showErrorBox waits for the person, then answers null", answer?.ok === true && answer.data.value === null, JSON.stringify(answer));
    // Timed, because a picker that never appeared answers the same as one cancelled.
    const timed = async (call, key, ms) => {
      const started = Date.now();
      const [result] = await Promise.all([invoke("fake:call", call), pressSoon(key, ms)]);
      return { result, waited: Date.now() - started >= ms };
    };
    let picked = await timed({ method: "pickDirectory", args: { title: "Choose a folder" } }, "Escape", 3000);
    check("pickDirectory shows a picker, and cancelled answers null", picked.waited && picked.result?.ok === true && picked.result.data.value === null, JSON.stringify(picked));
    picked = await timed({ method: "pickFile", args: { title: "Choose a file", filters: [{ name: "Text", extensions: ["txt"] }] } }, "Escape", 3000);
    check("pickFile shows a picker, and cancelled answers []", picked.waited && picked.result?.ok === true && picked.result.data.value.length === 0, JSON.stringify(picked));
  }

  // ─── Closing asks first ───

  await closeLikeAPerson();
  const sent = readFileSync(env.EO_FAKE_BACKEND_LOG, "utf8").trim().split("\n").map((line) => JSON.parse(line));
  const askedAt = sent.findIndex((line) => line.name === "closeRequested");
  const asked = sent[askedAt];
  const answered = sent.slice(askedAt + 1).some((line) => line.t === "reply" && line.value === null);
  check("the close was asked as kind \"window\", and the quit that followed was answered", asked?.kind === "window" && answered, JSON.stringify(asked));
}

let code = 0;
try {
  await main();
} catch (error) {
  console.error(`  FAIL ${error instanceof Error ? error.stack : String(error)}`);
  failed = true;
} finally {
  if (session !== undefined) await wd("DELETE", `/session/${session}`).catch(() => {});
  driver.kill();
  windowManager?.kill();
  await sleep(500);
  if (process.env.EO_E2E_KEEP !== "1") rmSync(scratch, { recursive: true, force: true });
  else console.log(`kept ${scratch}`);
  const passed = results.filter((result) => result.ok).length;
  console.log(`${passed}/${results.length} checks passed against the ${mode} backend`);
  code = failed ? 1 : 0;
}
process.exit(code);
