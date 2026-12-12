# Running the e2e suite

```bash
cd apps/desktop && pnpm e2e
```

From `apps/desktop`, not the repo root. Run from the root and Playwright
loads the specs through the wrong config and reports `Cannot find module`
or the misleading *"did not expect test() to be called here"* — which
reads like a duplicate `@playwright/test` and is not one.

Every spec drives the Tauri shell (`apps/shell`), the only desktop app
there is since the Electron build went (rust/W8.md L2). `pnpm e2e`
builds the renderer, the shell's backend and the debug shell first
(`scripts/shell.mjs build`), because the shell embeds the renderer it
was compiled with.

## Every spec runs in the chat layout

It is the only layout there is (EO-529). Launch through
`launchApp(homeEnv(home))` in `support/app.ts`: it hands back the first
window, which opens on the conversation at `/chat`. In that layout there
is no `main` landmark — what is open beside the conversation is
`openView(page)` (`support/board.ts`), the board's pipelines are links on
the rail (`openPipeline`), and every other place is behind the rail's
gear (`openPlace`, `support/rail.ts`).

Every spec takes `expect` from `support/expect.ts`, not from
`@playwright/test`: on Linux the window is the WebDriver adapter's, which
Playwright's own `expect` cannot poll. `tauriTarget.spec.ts` holds every
spec that drives the app to that.

## On Linux

The shell is driven through `tauri-driver` and WebKitWebDriver, because
Playwright cannot attach to WebKitGTK. The window a spec gets is a thin
adapter (`support/tauri/page.ts`) over plain WebDriver calls. It
implements the part of Playwright's `Page` and `Locator` the specs use:
roles, accessible names, text and labels resolved in the page by
`support/tauri/inPage.ts`, actions that wait and are strict, and clicks
through WebDriver's pointer. `tauriAdapter.spec.ts` checks that its
assertions can fail. It needs a display, a session bus to start each
launch's own from, and two tools from apt:

```bash
cargo install tauri-driver --locked   # once; and webkit2gtk-driver from apt
sudo apt-get install xdotool gnome-keyring libsecret-tools   # shutdown.spec.ts, pickFromJira.spec.ts
xvfb-run -a -s "-screen 0 1600x1000x24" dbus-run-session -- pnpm e2e
```

Each launch gets its own home, its own `userData` (`EO_SHELL_USER_DATA`
at `<home>/.config/Electron`, the directory the Electron build used, so
`seedItem` finds `eo.db`), its own `tauri-driver` and its own D-Bus
session bus. The shell's single-instance lock is a bus name per data
directory on Linux (rust/W8.md LF-3), so two launches on two homes would
not collide on a shared bus either; the bus of its own keeps anything
else a launch leaves on the bus from reaching the next. On macOS and
Windows the plugin keys its lock by the app identifier alone, so there
two shells on two data directories still cannot run side by side.

Two more things every launch gets:

- `PATH` loses any directory that holds a `claude` or `codex`, and
  `SHELL` is dropped. No spec can reach a real agent CLI this way.
- A spec that needs a turn uses EO's `fake` provider.

Set `EO_E2E_TAURI_BINARY` to drive another build, and
`EO_E2E_DRIVER_LOG=1` to see the drivers' output.

**Which backend.** A launch with no kill switch starts no Node backend
(rust/W8.md L1, LF-3), which is how CI runs the suite. Any kill switch
gives the launch its Node backend back. The specs pass `EO_RUST_OFF`
through, so `EO_RUST_OFF=dag-rs`, which turns off nothing the core owns,
runs the suite against the Node-backed shell.

## `shutdown.spec.ts` answers a native dialog

Closing the window while an agent works asks "Agents are still working"
(`rust/eo-core/src/core/quit.rs`), and on Linux the shell shows it as
GTK's own message dialog (`apps/shell/src/dialogs.rs`), outside the page,
where no WebDriver call reaches. `support/quit.ts` answers it as a person
does: the window's drawn close button pressed, the dialog found by its
title with `xdotool`, and the answer reached with Tab from the default
button. The spec skips, saying why, without `xdotool` or a display, and
off Linux. Under Electron it stubbed `dialog.showMessageBox` in the main
process; there is no main process to stub now.

## `titleBar.spec.ts` reads the shell's drag regions

The shell draws its own window controls (`apps/shell/src/bridge.js`) and
answers which parts of the title bar drag the window through
`__EO_SHELL_DRAG_REGION__`, which the spec reads in place of Chromium's
`-webkit-app-region`. It sizes the real window through WebDriver; the
shell keeps the main window at least 760 px wide. The widths case runs
twice: once as the desktop comes, and once with GNOME's
`org.gnome.desktop.wm.preferences button-layout` set to
`close,minimize:maximize` through GLib's keyfile backend
(`GSETTINGS_BACKEND=keyfile`, under the launch's own `~/.config`), where
the shell draws close and minimize on the left, as Electron's overlay did.

## `rendererRecovery.spec.ts` kills the window's web process

The spec kills WebKitGTK's web process, a child of the shell, and watches
the shell reload the page and, after three reloads, show its dialog
(`apps/shell/src/recovery.rs`). WebKitWebDriver ends its session when the
page's process dies, so the spec watches from outside: the window's title
through `xdotool`, and the shell's log, which `launchApp`'s `log` option
writes to a file. It needs `xdotool` and an X display, and skips without
them.

## `pickFromJira.spec.ts` needs a real OS keychain

This is the only spec that stores a secret, and J-01 refuses to put a
token anywhere that is not encrypted. The shell keeps it in the
operating system's keychain (`apps/shell/src/keychain`); on Linux that
is the Secret Service, through libsecret, chosen with
`EO_PASSWORD_STORE` (the spec defaults it to `gnome-libsecret`).

**Any Secret Service will do, not only GNOME's** — on a KDE desktop it is
kwallet. But each launch runs on a session bus of its own, so the spec
does not use the desktop's: it launches with `{ keyring: true }`, and
`support/tauri/linux.ts` starts a `gnome-keyring-daemon` on that bus
before the shell, with a throwaway `login` collection unlocked and set as
the default. What that takes, every part load-bearing:

- **`--foreground --unlock --components=secrets`, the password on
  stdin.** `--daemonize` hung or left only the temporary `session`
  collection, and the shell wants a *default* one.
- **A non-empty password.** With an empty one gnome-keyring asks for
  confirmation before creating the keyring, and nothing can answer.
- **`<home>/.local/share/keyrings/default` reading `login`**, so libsecret
  finds a default collection instead of asking to create one.
- **`XDG_RUNTIME_DIR` of its own.** Without it the daemon collides with
  any other on its control socket.

The helper waits for `/org/freedesktop/secrets/collection/login` to
appear on the bus, and the daemon ends with the bus. If the spec hangs
rather than fails, the collection is what to check:

```bash
dbus-send --session --dest=org.freedesktop.secrets --print-reply \
  /org/freedesktop/secrets org.freedesktop.DBus.Properties.Get \
  string:org.freedesktop.Secret.Service string:Collections
```

Both `collection/session` and `collection/login` should be listed, and
`collection/login`'s `Locked` property must be `false`. The spec reads
the stored item back with `secret-tool` (`libsecret-tools`).

This spec matters because skipping it is how a rename slipped through:
it is the only end-to-end coverage of Settings → Connectors.

## Windows and macOS

**Windows** opens WebView2's Chromium debugging port
(`WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS`) and attaches Playwright over
CDP (`support/tauri/windows.ts`). Specs get Playwright's own `Page`
there. It has been written and typechecked, but has not yet run on
Windows, and CI does not run it.

**macOS** has no driver for WKWebView. There `playwright.config.ts` runs
only `tauriLaunch.spec.ts`, which checks three things: the shell starts,
its window appears in the system's window list, and a quit Apple event
ends it and everything it started, beside `tauriTarget.spec.ts`'s pure
checks. This has also been written but not yet run.

## The live specs

`assistantChat.live.spec.ts` and `stepRuns.live.spec.ts` spend real
usage against a real model and the real CLIs. They skip unless opted into
(`EO_LIVE_CHAT`, `EO_LIVE_STEPS`), CI never opts in, and they drive the
same Tauri shell as every other spec. `stepRuns.live.spec.ts` closes the
window mid-run through `support/quit.ts`, so it needs what
`shutdown.spec.ts` needs.

## What went with the Electron build

- **`packagedNotification.spec.ts`** launched the packaged, ad-hoc signed
  macOS app, because from Electron 42 macOS refuses notifications from an
  app that is not properly signed. It tested electron-builder's signature,
  and there is no electron-builder package now; how the Tauri app is
  signed and packaged is not decided yet (rust/CORE.md, "Where W8 stands
  (L2)"). It was deleted rather than ported.
- **`support/electronOnly.ts`, `support/target.ts` and
  `EO_E2E_TARGET`**: there is one target.
- **CI's `e2e-macos` and `e2e-windows`**, which ran the Electron suite on
  those systems. Neither Tauri path has run there yet (above), so `e2e`
  is Linux only.
