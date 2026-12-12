# EO — Engineering Orchestrator

EO is an open-source, local-first desktop app for running work through pipelines you build yourself. You describe the pipeline you want, the assistant drafts it, and you publish it; you change it the same way, at any time. A step is one of four kinds: an agent (Claude Code or Codex), a person, EO itself, or your own script, a module a person approved.

Software delivery is one template: each ticket is worked in its own git worktree, and the engine checks the implementer's claims (commits exist, the tree is clean, the tests ran) before a reviewer sees it. Other templates cover reports, inbox triage and content drafts.

![Asking the assistant for a change, and accepting the ticket it drafts](docs/media/assistant.gif)

*Ask the assistant for a change. It reads the repository, drafts one ticket, and files it when you accept.*

A piece of work is an item. It sits on a step of a pipeline, and the step says who has it right now: an agent, a person, EO itself, or a script. When that party is finished, the item moves along the route the pipeline declares for the result. When an agent gets stuck it comments and mentions you, which ends its run rather than leaving a subprocess waiting.

Pipelines are data. Start from a template — a weekly report, an inbox triage, a content draft — or describe what you want to the assistant and have it draft one.

![The Delivery board and graph, and the assistant adding a QA step to it](docs/media/pipelines.gif)

*The board and the graph behind it. Asked for a hand-checked QA step after Review, the assistant drafts the change; publishing it rewires the routes.*

Software delivery is one template among them: in **Software feature to merge** an implementer works each ticket in its own git worktree, and the engine then checks the claim independently — commits exist, the tree is clean, your tests actually ran — before a reviewer sees it.

![A ticket moving through Worktree, Index, To Do, Review and Merge Request to Done](docs/media/delivery.gif)

*One ticket through **Software feature to merge**: a worktree, an index, an implementer, a reviewer, then Done. The repository has no forge, so no pull request is opened. The agent stretches are sped up.*

A step can also be your own script. Ask for one in plain words and the assistant writes it as a module with its own tests; EO runs those tests when you approve it, and nothing is published unless they pass.

![Starting Weekly report from the gallery, and the assistant adding a word-count script step to it](docs/media/scripts.gif)

***Weekly report** from the gallery, then a script step asked for in plain words. The assistant writes a word-count module with nine tests; one fails on the first approval, so nothing is published. It fixes the module, the tests pass, and **Word count** goes in between Draft and Approve. The waits are sped up.*

[`ARCHITECTURE.md`](./ARCHITECTURE.md) is the design document.

## Running it

Requires **Node 22+**, **pnpm 10+**, **git** and a **Rust toolchain** on your PATH, and on Linux the WebKitGTK and GTK development packages Tauri builds against (`libwebkit2gtk-4.1-dev`, `libgtk-3-dev`, `libsoup-3.0-dev`, `librsvg2-dev`).

```bash
pnpm install
pnpm dev
```

`pnpm dev` builds the renderer and the debug Tauri shell (`apps/shell`) and opens it. The renderer is compiled into the shell, so there is no hot reload: stop it and run `pnpm dev` again after a change.

## Download

The releases so far are the Electron build. The desktop app is now the Tauri shell, which has no release yet: how it is packaged with its Node, signed and updated is still to be decided (ARCHITECTURE.md §21.9), so until then build it yourself (below).

Every release attaches installers for all three platforms: [Releases](https://github.com/rockarxiv/Engineering-Orchestrator/releases).

| | |
|---|---|
| **Windows** | `EO-<version>-win.exe` — one installer, x64 and arm64 |
| **macOS** | `EO-<version>-mac-arm64.dmg` for Apple silicon, `-x64` for Intel |
| **Linux** | `EO-<version>-linux-x86_64.AppImage` — `chmod +x` it and run it |

**They are not code-signed.** Certificates are still outstanding, and until they exist your operating system will say so:

- **Windows** shows *"Windows protected your PC"*. Click **More info → Run anyway**.
- **macOS** refuses outright — *"EO is damaged and can't be opened"* is what Gatekeeper says about any unsigned, un-notarized app, and it is not true. Either right-click the app → **Open** → **Open**, or run `xattr -cr /Applications/EO.app` once after dragging it across.
- **Linux** has no such gate. The AppImage needs FUSE, which every current desktop already has; on a headless box, `./EO-*.AppImage --appimage-extract-and-run` skips it.

Checksums are attached to each release as `SHA256SUMS-*.txt`. Updates come from the same releases and need no setup: an installed EO checks at start and every six hours, and a small card in the corner of the window says when a newer release is out. On Windows and Linux, press **Download** on the card or in *Settings → Updates*, then **Restart and update** once it has downloaded: EO closes, installs it, and reopens. Nothing installs until you press that button, and an ordinary quit leaves the download for later. **On macOS, EO can't install updates itself:** the Mac build is not code-signed, and automatic updates need a signed app. EO still tells you about the new version, and the card's **Download from GitHub** opens that version's page on [Releases](https://github.com/rockarxiv/Engineering-Orchestrator/releases), where you download the new `.dmg` and install it over the old one. *Settings → Updates* is not shown on a Mac.

## Building your own

If you would rather build it than download it:

```bash
pnpm build --filter=@eo/desktop
node scripts/shell-bundle.mjs
```

That runs `cargo tauri build` (install the Tauri CLI with `cargo install tauri-cli`) and leaves this platform's bundles under `apps/shell/target/release/bundle/`, with Node shipped beside the app to run modules: the official nodejs.org release `scripts/bundled-node.json` pins, downloaded once and checked against the SHA-256 nodejs.org publishes for it (set `EO_BUNDLE_NODE` to a `node` binary to ship that one instead). It needs curl and tar. Note that each platform's bundle has to be built on that platform, and nothing is signed.

Your data lives in the standard place for your OS: `~/.config/EO` on Linux, `~/Library/Application Support/EO` on macOS, `%APPDATA%/EO` on Windows. Worktrees are cut into `~/.eo/worktrees/<TICKET-KEY>`.

## First run

1. **Just me, or my organisation.** One question before anything else. Choosing your organisation takes its server's address; EO keeps it, and you sign in from **Settings → Organisation** once you have been invited. Everything else works on this machine on its own.
2. **Choose a template.** A gallery, not an empty board: a weekly report, an inbox triage, a content draft — and **Software feature to merge**, which is the pipeline EO ships for its own work and the one a developer wants. **Preview** walks an example through every step for free, before anything is signed in.
3. **Answer the template's own blanks** — for the developer template, the ticket prefix; for the others, a folder, a day, a channel.
4. **The needs check.** One line per thing that still has to be true — a repository, a coding agent signed in, a connector authorised — each red line saying why it is red and carrying the one button that fixes it. A developer attaches their checkout here. If a line cannot go green, **Continue with Preview only** leaves with a rehearsal rather than a locked door.
5. Then the board, with the first item running. **Settings → Projects** takes more than one repository; each gets its own board, its own ticket keys and its own branches. **Agents → Edit** picks the backend per agent: `claude`, `codex`, or `fake`, which walks the whole pipeline without spending anything.

Agents authenticate with whatever you already have: EO reads your existing `claude` or `codex` login and says so plainly if you are signed out.

EO does not ship the agent command-line tools themselves. If the backend you pick has no CLI on this machine, the Agents screen says so and offers to fetch it — naming the package, the publisher, the size and whose terms apply before anything is downloaded, and checking what arrives against the checksum npm publishes for it. Anthropic's components carry no redistribution grant, so EO fetches them from Anthropic rather than passing on a copy. If you already have Claude Code or Codex installed, EO uses that and downloads nothing.

## Licence

EO is open source under the [Apache License 2.0](./LICENSE). Anyone may use, modify and distribute it, including commercially, under that licence's terms.

The licence does not grant use of the EO name or logo.

Third-party components are listed in [NOTICE](./NOTICE).

## Working on EO itself

```bash
pnpm dev         # run the desktop app
pnpm typecheck   # must pass before any story is done
pnpm lint
pnpm test
pnpm --filter=@eo/desktop exec playwright test   # end-to-end, needs a display
```

Read [`CLAUDE.md`](./CLAUDE.md) first — it has the thirteen invariants that hold across every story, and code that breaks one of them is wrong even if its own tests pass.

[`CONTRIBUTING.md`](./CONTRIBUTING.md) covers the rest of what a pull request needs: where outside work starts, what the issue keys in the history refer to, and the checks it must pass.

Found a vulnerability? Don't open an issue — [`SECURITY.md`](./SECURITY.md) says how to report it privately.
