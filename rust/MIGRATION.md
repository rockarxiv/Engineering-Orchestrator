# Moving EO to Rust

The goal is an EO whose backend is Rust. The user interface stays exactly as it is: the same React renderer, in a Tauri window instead of an Electron one. Behaviour is held to the TypeScript EO at every step by recording what it does and replaying it against the Rust. This file is the plan. `rust/README.md` describes what already exists.

## Why this shape

All of EO's backend sits behind two seams:

- **One `Platform` interface** (`apps/desktop/src/main/ipc/platform.ts`). It provides dialogs, the keychain, the data path, notifications, windows, and serving the contract. It is implemented once over Electron and once over plain Node.
- **One IPC contract**, about 423 entries in `packages/core/src/ipc.ts` and `ipc-schemas.ts`. The renderer reaches it through the preload, and the organisation server already serves it over HTTP from the same headless main process (ARCHITECTURE.md §17.2).

So the backend is an HTTP server with a contract that is already written down, and that is the shape rust-anything's whole-app workflow is built for:

1. Record the server.
2. Put a Rust front door in front of it that answers what has been ported and hands everything else to the TypeScript server.
3. Port route groups until nothing falls back.
4. Lift out the TypeScript.

The app stays runnable and shippable after every step.

## Phases

### 0. Pure modules (done: this branch)

There are 28 modules of `packages/engine` and `packages/core` in `rust/*-rs`, each gated against its recording, and they run in the main process through `@eo/rust`.

### 1. The two agent backends in Rust (Claude SDK done; adapters and Codex next)

- **Claude:** `rust/claude-agent-sdk`, vendored from `tyrchen/claude-agent-sdk-rs` (MIT) and completed to everything EO's adapter uses (`EO-REQUIREMENTS.md`, `EO-CHANGES.md`), following Anthropic's MIT Python SDK where the Rust crate fell short. It has 456 tests, among them an end-to-end turn through a real child process. It drives the same `claude` binary EO already downloads, so nothing about runtimes changes. **The Electron app already runs on it:** `rust/eo-claude-bridge` serves it to the TypeScript adapter as `query()` (ARCHITECTURE.md §21.11), held to the TypeScript SDK by `claudeRustSdk.test.ts`. The Rust adapter on top of it is `rust/eo-provider-host` (rust/CORE.md, W6): `providers/claude.ts` ported, driving the Rust SDK in the host's own process with the bridge's library, so the bridge's stdio hop is gone where it runs; it is proved on every capability of `providerParity.test.ts` (`claude-rust`) and is on by default under the Tauri shell on Linux.
- **Codex:** a Rust client for `codex app-server`'s JSON-RPC, replacing `providers/codexAppServer.ts` and `codexClient.ts`. EO already speaks this protocol itself (§21.7), so it is a straight port.
- **Exit criterion:** `providerParity.test.ts`'s capability list passes against both Rust adapters, driven by the fake CLI and the recorded streams, before either is wired in.

### 2. Record the server

- Run the headless server under `rust-anything app record --http` on the fake backend, which walks pipelines with scripted answers and spends nothing. Use `--db-dump "sqlite3 <data>/eo.db .dump"` so every request's effect on the database is part of the case, and `--effects http` for webhooks and outbound calls.
- The inputs are every contract call the desktop suite makes. These are captured by logging at the IPC layer, which is the same idea as `record --from-tests`. To those add the documented examples and generated edge cases.
- `app replay` must pass 100% against the TypeScript server before anything moves.

### 3. The Rust backend, one route group at a time

`rust-anything app front-door` scaffolds an axum server that answers the contract and proxies every route it does not handle to the TypeScript server. The fallback rate only goes down.

Groups go in dependency order. Each one goes through bridge → record → port → diff → gate, then `app wire` and `app replay`:

| Wave | Group (lines today) | Rust |
| --- | --- | --- |
| 1 | `db` (30k): Drizzle schema, repositories, the SQL migrations | `rusqlite`, with the same SQL migrations unchanged, UUIDv7 and the same schema. `run_events` stays append-only (invariant 3). |
| 1 | `secrets`, `identity`, `policy`, `platform` (3.5k) | `keyring`, `ring`/`ed25519-dalek` |
| 2 | `record`, `messages`, `outbox`, `archive`, `attachments` (10k) | |
| 2 | `roles`, `gallery`, `skills`, `memory`, `sideCalls` (25k) | side calls go through the Rust SDK with `tools: []` and `persistSession: false` |
| 3 | `supervisor`, `process`, `runtimes`, `jobs`, `schedule` (30k) | `tokio`. Process trees are killed on timeout, cancel and quit, with cgroups on Linux and job objects on Windows. Concurrency stays 1 (invariant 10). |
| 3 | `providers` (16k) | phase 1's two adapters; `backendBranching.test.ts`'s allowlist moves with them |
| 4 | `mcpHost`, `mcp` (15k) | `rmcp`, the official Rust MCP SDK |
| 4 | `packs`, `connectors`, `trials`, `managed`, `agentAttachments` (32k) | the developer pack's git and forge work: `git2` or the `git` CLI as today |
| 4 | `modules` (12k) | see "What stays JavaScript" |
| 5 | `ipc` (27k): handler wiring | falls away as groups move. The contract stays the Zod schemas in `packages/core`, with Rust types generated from their JSON Schema, so the two cannot drift |

The engine (`packages/engine`) is already Rust where it is pure. `scheduler.tick` and context assembly move once the supervisor does, because their callback inputs become plain Rust closures.

### 4. The desktop shell: Tauri

- Tauri 2 opens the existing renderer build. A small replacement for the preload defines `window.eo` over Tauri commands and events, with the same contract and the same names, so the renderer does not change.
- The Rust backend runs in the Tauri process. The server build runs the same backend headless, as today.
- Electron-specific pieces get Tauri plugins: notifications, tray, deep links, file dialogs, single instance, auto-update (`tauri-plugin-updater`), and code signing and notarisation on the same certificates.
- The renderer's CSP stays as it is. The backend is native, so nothing in the window needs WebAssembly.
- **Exit criterion:** the Playwright e2e suite passes against the Tauri build on macOS, Windows and Linux.

**Where it stands.** `apps/shell` is a Tauri 2 shell (Tauri 2.13), built and tested on Linux by CI's `shell-linux` job. Until phase 3's waves land, the backend is not yet Rust: the shell starts the same TypeScript `startMain` the Electron app runs, on plain Node, as a child process on a third `Platform` (`apps/desktop/src/main/platform/shell.ts`), and the two speak JSON lines on stdio (`apps/shell/LINK.md`). Every contract call goes through `rust/eo-core/src/router.rs` first. It answers the channels ported to Rust and forwards the rest to Node.

- **Ported so far:** 106 of 343 channels, in the modules under `rust/eo-core/src/ported/`. Each module's doc comment lists what it answers in Rust, what it hands back to the backend, and why. EO's stdio MCP service (`rust/eo-mcp-server`) and the wrapper that bounds each delivered MCP server's life (`rust/eo-mcp-supervisor`) also run as Rust binaries for both backends when they are built, each held to its Node original by a differential test.
- **The loop on Linux:** since W7d's flip (F2) the shell's Rust core runs the engine loop itself on Linux by default (`rust/eo-core/src/core/owns.rs`, `DEFAULTS`), with Node answering what the packs still own over the link; `EO_RUST_OFF=core` hands the loop back to Node, and an installation in organisation mode keeps it with Node. The two-week soak of that default is still to come (`rust/W7D.md`, "The flip").
- **What remains, and in what order:** `rust/CORE.md`. It inventories every piece of state the backend holds in memory, gives the wave order (W0–W8) for moving the engine, supervisor and their neighbours, and designs the scenario-level differential harness that has to gate them.
- **Why reads are safe before the database moves:** SQLite's WAL lets a second connection read beside the backend, and the backend commits every write as it makes it. So the Rust side sees exactly what the backend's next read would. The real-backend e2e checks this: Node writes `debug:setMode`, then Rust's `debug:getMode` reads the new value at once.
- **How the reads are tested:** `tests/ported.rs` replays each recorded state into a database built from the backend's own 190 migrations, so every read runs through real SQL on EO's real schema.
- **How each group is held to the TypeScript:** `apps/desktop/src/main/shell/portedChannels.test.ts` records the real backend's answers through the link, for every window state and for payloads both valid and invalid, into `apps/shell/tests/fixtures/ported-*.json`. Both sides are held to that one file: that test fails when the file is not what TypeScript answers, and `apps/shell/tests/ported.rs` fails when Rust answers anything differently.
- **What goes next:** more pure reads, then the writes. Channels that write, or whose reads write (`settings:get` saves a derived branch prefix on its first read), wait until the database moves. Until then a second process writing SQLite under the Node engine's in-memory state is a risk this plan does not take.

- **Same window.** The renderer build is unchanged under its own CSP. `src/bridge.js` gives it the preload's `window.eo`, and on Windows and Linux draws the title bar overlay Electron provides.
- **Same layout.** Window sizes, saved bounds, and the canvas and debug windows follow `platform/electron.ts`. The data directory is Electron's `userData`, and the shell refuses to start while the Electron app holds it.
- **Same keychain.** It reads the os_crypt key Electron wrote, so saved secrets still decrypt. On Linux this was checked against real Electron 45 output for `basic_text` and gnome-keyring.
- **Verified:** `apps/shell/e2e/run.sh` drives the shell with tauri-driver under Xvfb, against a fake backend (40 checks) and then the real one (9 checks: EO's welcome screen renders and `projects:list` answers from SQLite).
- **Not verified on macOS and Windows.** The shell type-checks and passes clippy there, but has not been run.
- **Still to do before it can ship:**
  - Bundling Node and the backend (`isPackaged` is false and `resourcesPath` null today).
  - Auto-update.
  - The Playwright suite against the Tauri build, which is the exit criterion above.

### 5. Lift

When the fallback rate is zero:

1. `rust-anything app lift` removes the proxy.
2. `apps/desktop/src/main` and the Electron dependency go.
3. The TypeScript originals of the ported modules go, with `main` and the committed recordings remaining the reference.
4. ARCHITECTURE.md §21 is rewritten to match: it records the opposite decision today, and why.

## What stays JavaScript, and why

- **The renderer**, by design, since it is the part a person sees and nothing about it changes.
- **User-written modules** (`packs` with code, `modules/moduleHost.mjs`). These are code people write in JavaScript, run in a child process. The Rust host spawns the same module host under Node, or a bundled JS engine (`rquickjs` / `deno_core`) if shipping Node is to go too. That is a decision for later, made with the size numbers in hand.
- **The agent CLIs**, which are Anthropic's and OpenAI's binaries, downloaded at run time as today.

## Decisions a person has to make

1. **Tauri, as above, or a Rust UI as well** (Dioxus or Leptos). The plan assumes Tauri, because a Rust UI means rebuilding the design system and the board from scratch, and the UI would change.
2. **Whether the server keeps serving the TypeScript fallback in production** while waves land, or each wave ships only when it is complete.
3. **The module host:** Node or an embedded JS engine.
4. **ARCHITECTURE.md §21**, which this plan overturns. It should be rewritten once phase 3's first wave is in, with the numbers it produced.

## How long

The backend is about 200k lines of TypeScript. The pure-module ports in phase 0 went at roughly 3k lines of TypeScript per session-hour, with agents working in parallel and every port gated. Stateful, I/O-heavy code will be slower. Treat phases 1–2 as the first milestone, and phase 3 as one wave per milestone after that.
