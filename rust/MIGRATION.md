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

- **Claude:** `rust/claude-agent-sdk`, vendored from `tyrchen/claude-agent-sdk-rs` (MIT) and completed to everything EO's adapter uses (`EO-REQUIREMENTS.md`, `EO-CHANGES.md`), following Anthropic's MIT Python SDK where the Rust crate fell short. It has 456 tests, among them an end-to-end turn through a real child process. It drives the same `claude` binary EO already downloads, so nothing about runtimes changes. **The Electron app already runs on it:** `rust/eo-claude-bridge` serves it to the TypeScript adapter as `query()` (ARCHITECTURE.md §21.11), held to the TypeScript SDK by `claudeRustSdk.test.ts`. What remains is the Rust adapter on top of it, which is the TypeScript `providers/claude*.ts` ported to this crate's types; with that, the bridge's stdio hop goes away.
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

**Where it stands.** `apps/shell` is a Tauri 2 shell (Tauri 2.13), built and tested on Linux by CI's `shell-linux` job. Until phase 3's waves land, the backend is not yet Rust: the shell starts the same TypeScript `startMain` the Electron app runs, on plain Node, as a child process on a third `Platform` (`apps/desktop/src/main/platform/shell.ts`), and the two speak JSON lines on stdio (`apps/shell/LINK.md`). Every contract call goes through `apps/shell/src/router.rs` first. It answers the channels ported to Rust and forwards the rest to Node.

- **Ported so far, 6 channels in two groups:**
  - **Platform** (`apps/shell/src/ported/platform.rs`): `app:getVersion`, `window:state` and `window:titleBar`. They are answered from the shell's own windows, with no round trip to Node.
  - **Settings reads** (`apps/shell/src/ported/settings.rs`): `debug:getMode`, `firstRun:state` and `firstRun:tourState`. They are read in Rust from the backend's own `eo.db`, through a read-only connection (`apps/shell/src/ported/store.rs`).
- **Agents, runs, pipelines and projects groups:** 15 pure reads across them, each recorded from the TypeScript over many database states. The channels each group left with the backend, and why, are in each module's doc comment.
- **Writes have started (phase 3b),** with `debug:setMode`, `firstRun:setMode` and `firstRun:tourSeen` (`apps/shell/src/ported/write.rs`). Such a write is made in Rust only when its handler does nothing but write the database and emit pushes. Rust makes the write in its own `BEGIN IMMEDIATE` transaction and commits it before answering. Each push goes back to the backend as a `pushed` event (LINK.md), and the backend emits it as its own, so its listeners and every window hear it.
  - **Recorded:** the recorder freezes `Date.now()` and records the tables before and after, the answer and every push. The replay must reproduce all of them, with ids minted during the write matched by order of first appearance.
  - **Checked in the running app:** the real-backend e2e checks that a Rust write is pushed to the window through the backend, and that the backend's own reads see it.
- **Write groups (phase 3b):** six agents classified every write channel. 17 more writes moved to Rust:
  - the CLI tool catalogue and its assignments;
  - nine project, workspace, repository and item-type writes;
  - `guards:set`, `sideCalls:setSmallModel` and `pipelines:discardEdits`.

  Each other write names, in its group's module, what keeps it with the backend. The blockers that recur are:
  - comments, whose listeners and outbound queue live in the backend's memory;
  - the engine;
  - section locks that depend on `isReplica`;
  - the organisation's record;
  - the keychain and the file system.
- **The effects relay** lifts the first of those blockers. Rust can tell the backend what a write caused (LINK.md, `effect`): a comment posted, pinned or removed, a mention settled, the engine told that state changed. The backend then calls the announcer its own writes call (`ipc/shellEffects.ts`). The recorder observes the same announcements from the TypeScript, and the replay requires Rust to make them. No ported channel announces anything yet; the comment-posting writes are next.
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
