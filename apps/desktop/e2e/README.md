# Running the e2e suite

```bash
cd apps/desktop && pnpm e2e
```

From `apps/desktop`, not the repo root. Run from the root and Playwright
loads the specs through the wrong config and reports `Cannot find module`
or the misleading *"did not expect test() to be called here"* — which
reads like a duplicate `@playwright/test` and is not one.

## Every spec runs in the chat layout

It is the only layout there is (EO-529). Launch through
`launchApp(homeEnv(home))` in `support/app.ts`, never `electron.launch`
directly: it hands back the first window, which opens on the
conversation at `/chat`. In that layout there is no `main` landmark — what is open beside
the conversation is `openView(page)` (`support/board.ts`), the board's
pipelines are links on the rail (`openPipeline`), and every other place
is behind the rail's gear (`openPlace`, `support/rail.ts`).

## On a headless Linux box

Electron needs a display. Without one every spec fails at launch with
`The platform failed to initialize`:

```bash
xvfb-run -a pnpm e2e
```

## On macOS and Windows

CI runs the same suite on both (`e2e-macos`, `e2e-windows`). Neither
needs a display. Each launch gets its own `userData` through
`--user-data-dir` (see `launchApp`), because on those two systems no
environment variable moves it. On every platform it sits at
`<home>/.config/Electron`, which is why a spec can open
`.config/Electron/eo.db` wherever it runs.

Two tests are skipped on Windows, each giving its reason in the code.
`firstRun.spec.ts` fakes a signed-in Claude, and `pullRequest.spec.ts`
fakes `gh`. Both fakes are scripts, and Windows starts only a real
`.exe` for either.

On a Mac the Jira spec stores its token through the real keychain.
Setting `EO_PASSWORD_STORE` (the spec always does) removes Playwright's
`--use-mock-keychain`, in case that switch had taken effect. macOS
finds a user's keychains under `$HOME`, which is the spec's scratch
home. So the spec links the real `~/Library/Keychains` into it and uses
the login keychain the account already has unlocked. Without that, the
app blocks on a keychain dialog nobody can answer. A keychain made in
the scratch home with `security` did not help. Run on your own Mac,
the spec leaves an "Electron Safe Storage" item in your login keychain,
as running the app unpackaged does.

A hosted Mac's screen is 1024×768, and macOS keeps a window inside its
screen. A spec that measures layout sizes the window with `sizeWindow`
(`support/app.ts`), which also pins the page's viewport to that size.

## `packagedNotification.spec.ts` launches the packaged app

It is the one spec that does not go through `launchApp`, because what it
tests is the packaged app's signature: from Electron 42 macOS refuses
notifications from an app that is not properly signed, and the
unpackaged Electron the other specs launch is unsigned. It skips unless
`EO_PACKAGED_APP` names a packaged app's executable, and off macOS.
`e2e-macos` packages the app and sets it. On your own Mac:

```bash
cd apps/desktop && pnpm exec electron-builder --mac --dir --publish never
EO_PACKAGED_APP="$PWD/release/mac-arm64/EO.app/Contents/MacOS/EO" pnpm exec playwright test e2e/packagedNotification.spec.ts
```

## `pickFromJira.spec.ts` needs a real OS keychain

**Any Secret Service will do, not only GNOME's.** `EO_PASSWORD_STORE`
names a Chromium backend, and the default `gnome-libsecret` goes
through libsecret — which talks to whatever implements
`org.freedesktop.secrets` on the bus. On a KDE desktop that is
kwallet, and the spec passes with the default unchanged. Before
assuming this spec cannot run here, ask the bus whether a service is
already there and whether its collection is unlocked:

```bash
dbus-send --session --dest=org.freedesktop.secrets --print-reply \
  /org/freedesktop/secrets org.freedesktop.DBus.Properties.Get \
  string:org.freedesktop.Secret.Service string:Collections
```

If that answers with a collection and its `Locked` property is false,
run the spec as it is. The recipe below is for a machine with **no**
Secret Service at all — a CI container — rather than for every machine
without GNOME.

This matters because skipping the spec is how a rename slipped through:
it is the only end-to-end coverage of Settings → Connectors, so a
developer who writes it off as unrunnable is a developer who cannot see
that section break.


This is the only spec that stores a secret, and J-01 refuses to put a
token anywhere that is not encrypted. Playwright forces
`--password-store=basic` on every Electron it launches — Chromium's
plaintext store, for which `safeStorage.isEncryptionAvailable()` is
false — so the spec names a real backend through `EO_PASSWORD_STORE`
(defaulting to `gnome-libsecret`) and asserts the keychain is available
before it does anything else.

That assertion is the *good* failure. The bad one is a hang: if the
Secret Service is on the bus but has no unlocked default collection,
`isEncryptionAvailable()` blocks forever waiting on a `gcr-prompter`
that cannot reach the session bus, and the spec dies on a 30s timeout
with worker teardown timing out after it. Nothing in the output says
"keyring".

What it takes, and every part is load-bearing:

```bash
xvfb-run -a dbus-run-session -- bash -c '
  eval "$(printf "any-non-empty-password" \
    | gnome-keyring-daemon --unlock --components=secrets --daemonize)"
  export GNOME_KEYRING_CONTROL
  pnpm e2e
'
```

- **`xvfb-run` outside `dbus-run-session`.** The keyring daemon spawns a
  GTK prompter; with no `DISPLAY` already set it dies before the bus is
  reachable.
- **`eval` and exporting `GNOME_KEYRING_CONTROL`.** The daemon prints the
  variables that point at it. Without them in the environment the app
  process never finds the daemon this session started.
- **A non-empty password.** An empty one leaves the daemon with only the
  temporary `session` collection, and Chromium wants a *default* one. The
  password is meaningless — it just has to be something, so that
  `login.keyring` is created and left unlocked.

To check the state rather than guess at it:

```bash
dbus-send --session --dest=org.freedesktop.secrets --print-reply \
  /org/freedesktop/secrets org.freedesktop.DBus.Properties.Get \
  string:org.freedesktop.Secret.Service string:Collections
```

Both `collection/session` and `collection/login` should be listed. If
only `session` is, the spec will hang. `collection/login`'s `Locked`
property must be `false`.

## Against the Tauri build

`EO_E2E_TARGET=tauri` runs the suite against the Tauri shell
(`apps/shell`) instead of Electron (rust/W8.md E1, `support/target.ts`).
Electron stays the default, and nothing about it changes. The specs
that cannot run there are named in `support/electronOnly.ts`, each with
its reason, and `playwright.config.ts` leaves them out.
`tauriTarget.spec.ts` holds every other spec to importing `expect` from
`support/expect.ts`, which is Playwright's own under Electron.

**Linux** drives the debug build through `tauri-driver` and
WebKitWebDriver, because Playwright cannot attach to WebKitGTK. The
window a spec gets is a thin adapter (`support/tauri/page.ts`) over
plain WebDriver calls. It implements the part of Playwright's `Page` and
`Locator` the routed specs use: roles, accessible names, text and labels
resolved in the page by `support/tauri/inPage.ts`, actions that wait
and are strict, and clicks through WebDriver's pointer.
`tauriAdapter.spec.ts` checks that its assertions can fail.

```bash
cargo install tauri-driver --locked        # once; and webkit2gtk-driver from apt
cd apps/desktop && pnpm build && pnpm build:shell
(cd ../shell && cargo build --bin eo-shell) # the renderer is compiled into it
EO_E2E_TARGET=tauri xvfb-run -a dbus-run-session -- pnpm exec playwright test
```

Each launch gets its own home, its own `userData` (`EO_SHELL_USER_DATA`
at `<home>/.config/Electron`, so `seedItem` finds `eo.db`), its own
`tauri-driver` and its own D-Bus session bus. The shell's
single-instance lock is a bus name per data directory on Linux, as
Electron's lock is per `userData` (rust/W8.md LF-3), so two launches on
two homes would not collide on a shared bus either; the bus of its own
keeps anything else a launch leaves on the bus from reaching the next.
On macOS and Windows the plugin keys its lock by the app identifier
alone, so there two shells on two data directories still cannot run
side by side.

Two more things the target does to every launch:

- It removes from `PATH` any directory that holds a `claude` or `codex`,
  and it drops `SHELL`. No spec can reach a real agent CLI this way.
- A spec that needs a turn uses EO's `fake` provider, as it does under
  Electron.

Set `EO_E2E_TAURI_BINARY` to drive another build, and
`EO_E2E_DRIVER_LOG=1` to see the drivers' output.

**Which backend.** Until L1 the shell spawns the Node backend. Since
L1, a launch with no kill switch spawns none, and since LF-3 every
routed spec passes that way, which is how CI runs them. Any kill switch
gives the launch its Node backend back. The specs pass `EO_RUST_OFF`
through, so `EO_RUST_OFF=dag-rs`, which turns off nothing the core
owns, runs the suite against the Node-backed shell.

**Windows** opens WebView2's Chromium debugging port
(`WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS`) and attaches Playwright over
CDP (`support/tauri/windows.ts`). Specs get Playwright's own `Page`
there. It has been written and typechecked, but has not yet run on
Windows.

**macOS** has no driver for WKWebView. `EO_E2E_TARGET=tauri` there runs
only `tauriLaunch.spec.ts`, which checks three things: the shell starts,
its window appears in the system's window list, and a quit Apple event
ends it and everything it started. This has also been written but not
yet run.
