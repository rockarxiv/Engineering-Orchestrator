# Milestone: the first scenarios with no Node (commit `b017e14`)

This commit is the first point where EO's Rust core runs whole scenarios with **no Node process at all**.
31 of the 65 scenarios do: an agent is dispatched, its run completes, verified or refused, items move, comments are written.
The other 34 still need slices W8 lists (`comments:post` is C3's, quit is D1's, the MCP tools are M1b/c's), and
`apps/desktop/src/main/testing/scenarios/coreNotYet.json` names what each still waits on.

What this build is and is not:

- **The app you can open** is the Tauri shell (`apps/shell`, binary `eo-shell`) with the unchanged renderer. It still
  starts EO's TypeScript backend beside it as a plain Node process (`apps/shell/LINK.md`); on Linux the Rust core owns the
  engine loop, the providers, the MCP host, Jira's outbox and the rest of `owns.rs`'s defaults, and Node answers what
  is not ported yet. Taking Node out of the app is L1, after the remaining slices.
- **The Node-free core** is `eo-core-host --no-backend`. It is what the scenario harness runs as its `rust`
  configuration, and that is the way to see it working today.

## Prerequisites

- Node 22+ and pnpm (the versions in the root `package.json`).
- Rust stable with `cargo` (`rustup` is fine).
- `git` on `PATH` (the git scenarios use it).
- Linux only, for the Tauri shell: the WebKitGTK 4.1 development packages Tauri 2 needs
  (on Debian/Ubuntu: `libwebkit2gtk-4.1-dev libgtk-3-dev librsvg2-dev libayatana-appindicator3-dev`).
- macOS: Xcode command line tools. Windows: the MSVC build tools and WebView2 (preinstalled on Windows 11).

## Build

From a fresh clone of branch `claude/sharp-shannon-t6f59c` at the milestone commit (later commits on the branch build
the same way):

```bash
git fetch origin claude/sharp-shannon-t6f59c && git checkout b017e14
pnpm install
pnpm rust:build              # the pure ports, compiled to WebAssembly for the TypeScript
pnpm rust:provider-host      # the Rust provider host the core starts agents' turns through
pnpm rust:mcp                # EO's MCP server, in Rust
pnpm rust:mcp-supervisor
cd apps/desktop && pnpm build && pnpm build:shell && cd ../..   # the renderer, and the backend the shell starts
cd apps/shell && cargo build --bin eo-shell --bin eo-core-host && cd ../..
```

## Run the app (Tauri shell)

**Use a separate data directory.** The shell uses the same data directory as the Electron app by default and migrates
it, so point it elsewhere while comparing:

```bash
EO_SHELL_USER_DATA="$HOME/eo-tauri-trial" apps/shell/target/debug/eo-shell
```

To compare, run the Electron app from `main` in another checkout with `pnpm dev`. To hand the loop back to Node in the
shell (to tell whether a difference is the core's), start it with `EO_RUST_OFF=core`.

## See the Node-free core

The scenario harness drives the same scripted scenarios through each configuration and compares every observation.
To run all 65 under `rust` (Node-free; the 34 listed in `coreNotYet.json` are expected to fail and pass as such):

```bash
cd apps/desktop
EO_CORE_HOST="$PWD/../shell/target/debug/eo-core-host" EO_SCENARIOS=1 \
  npx vitest run src/main/testing/scenarios.test.ts -t 'mixed\) > rust > '
```

And the same scenarios under the TypeScript backend, for comparison:

```bash
EO_SCENARIOS=1 npx vitest run src/main/testing/scenarios.test.ts -t "TypeScript backend"
```

Set `EO_SCENARIO_DUMP=<dir>` to keep each run's observations and timings. Each configuration takes a few minutes.

## Known gaps at this commit

- Linux is the only platform the scenarios have run on; macOS and Windows build but are untried.
- The shell's Rust core owns the loop only on Linux by default (`owns.rs`), and hands it back to Node in organisation mode.
- Nothing is packaged yet (N1): the paths to the provider host and the MCP server are the development tree's.
