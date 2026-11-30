# The shell link

`apps/shell` is EO's Tauri 2 shell: a Rust process that opens the unchanged renderer and owns
everything native (windows, dialogs, notifications, the badge, the OS keychain). Until the
backend is Rust (`rust/MIGRATION.md`, phase 3), EO's TypeScript backend runs beside it as a
plain Node process: `apps/desktop/out/shell/index.js`, built from
`apps/desktop/src/main/shell/index.ts`. It runs the same `startMain` the Electron app runs, on a
third `Platform` (`apps/desktop/src/main/platform/shell.ts`), and that `Platform` reaches the
shell through this link.

## The process

- The shell starts `node <out/shell/index.js>` with stdin and stdout as pipes and stderr
  inherited. **stdin and stdout carry the link and nothing else**: the backend sends its own
  `console.log` to stderr.
- One JSON object per line, UTF-8, `\n`-terminated, in both directions.
- The backend exits when its stdin closes. The shell kills it if it has not exited 10 s after
  that.
- The environment is the shell's own, plus nothing: no secret travels in the environment.

## Shell → backend

```jsonc
// First line, exactly once, before anything else.
{ "t": "hello",
  "userDataPath": "/home/me/.config/EO",   // the same directory the Electron app uses
  "version": "0.3.0",
  "isPackaged": false,
  "resourcesPath": null,                    // packaged: the directory holding app-resources/
  "platform": "linux",
  "keychain": {
    // The key Chromium's os_crypt uses for this user, which Electron's safeStorage encrypts
    // with, so secrets the Electron app stored stay readable. See "The keychain" below.
    "scheme": "linux" | "darwin" | "win32",
    "v10": "<base64 key or null>",          // linux: PBKDF2("peanuts"); darwin: PBKDF2(keychain password, 1003); win32: the DPAPI-unwrapped AES-256 key
    "v11": "<base64 key or null>",          // linux only: PBKDF2(libsecret / kwallet password), when there is one
    "backend": "gnome_libsecret" | "kwallet" | "kwallet5" | "kwallet6" | "basic_text" | "keychain" | "dpapi",
    "available": true                       // isEncryptionAvailable(), as Electron 45 answers it: false on
                                            // linux's basic_text (EO never calls setUsePlainTextEncryption)
  },
  "window": { "fullScreen": false, "canvas": false, "online": true } }

// A renderer's contract call. `window` is which window asked ("main", "canvas", "debug").
// `payload` is absent when the renderer passed undefined.
{ "t": "invoke", "id": 7, "window": "main", "channel": "items:list", "payload": { } }

// The answer to a backend `call`.
{ "t": "reply", "id": 3, "value": "/home/me/src/thing" }
{ "t": "reply", "id": 3, "error": "message" }

// Something happened that the backend's Platform reports.
// The person asked to close the main window ("window") or to quit ("quit": the app menu,
// Cmd+Q, the dock, the OS logging out). The shell does neither yet: it asks, and the backend
// answers with `decided`. Electron's main-window `close` and `before-quit` both reach
// startMain's shutdown coordinator, which prevents the close while agents work, asks the
// person, and later calls Platform.quit itself.
{ "t": "event", "name": "closeRequested", "id": 9, "kind": "window" | "quit" }
{ "t": "event", "name": "wake" }              // the machine woke (powerMonitor "resume")
{ "t": "event", "name": "state", "fullScreen": true, "canvas": false, "online": true, "mainWindow": true }
{ "t": "event", "name": "notificationClicked", "id": 4 }
// A write the shell answered in Rust (src/ported) caused this push. The backend emits it as its
// own (`emitPush`), so its own listeners hear it and every window gets it through the backend,
// exactly as if the backend had made the write. `channel` has no `push:` prefix.
{ "t": "event", "name": "pushed", "channel": "items:changed", "payload": { … } }
// What a write the shell answered in Rust caused that the backend's own listeners and engine
// must hear (`apps/desktop/src/main/ipc/shellEffects.ts`, `ShellEffectSchema`): a comment
// posted, pinned or removed, a mention settled, the engine told that state changed. The
// backend calls the same announcer its own writes call, after the shell has committed.
{ "t": "event", "name": "effect", "effect": { "kind": "commentPosted", "commentId": "…", "staysHere": false, "endsRun": false } }
```

## Backend → shell

```jsonc
{ "t": "ready" }                              // startMain has served IPC; the shell may open the window
{ "t": "decided", "id": 9, "prevented": true }  // the answer to closeRequested: false means go ahead
{ "t": "result", "id": 7, "result": { "ok": true, "data": [] } }   // an IpcResult, verbatim
{ "t": "push", "channel": "push:items:changed", "payload": { } }   // to every window
// A Platform method the shell performs. Every call is answered with one reply.
{ "t": "call", "id": 3, "method": "pickDirectory", "args": { "title": "Choose a folder" } }
```

| method | args | reply value |
| --- | --- | --- |
| `pickDirectory` | `{title}` | path or `null` |
| `pickFile` | `{title, filters?, multiple?}` | `string[]` |
| `saveFile` | `{title, defaultPath?, filters?}` | path or `null` |
| `openPath` | `{path}` | `""`, or the error text, as Electron's `shell.openPath` |
| `openExternal` | `{url}` | `null` |
| `notify` | `{title, body, id}` | `null`; a click comes back as `notificationClicked` |
| `askQuestion` | `{title, message, detail, buttons, defaultIndex}` | the button index, or `null` |
| `showErrorBox` | `{title, message}` | `null` |
| `openUserInterface` | `{}` | `null`, once the main window's first page has loaded |
| `openCanvas` | `{path}` | `true` |
| `closeCanvas` | `{}` | `null` |
| `openDebug` | `{}` | `true` |
| `setTitleBarColours` | `{color, symbolColor}` | `true`, or `false` on macOS or with no window |
| `setBadgeCount` | `{count}` | `null` |
| `showWindow` | `{}` | `null` |
| `quit` | `{}` | `null`; the shell closes every window and the backend's stdin, asking nothing more |
| `exit` | `{code}` | none: the shell exits with `code` |

The `Platform`'s synchronous questions (`hasWindow`, `hasCanvas`, `isFullScreen`, `isOnline`) are
answered in the backend from the last `state` event, which the shell sends whenever one of them
changes.

## The renderer's side

The shell gives each window a `window.eo` before any page script runs, with the preload's shape
(`apps/desktop/src/preload/ipc.ts`): `ipc.invoke(channel, payload)` resolves with the
`IpcResult`, and `ipc.subscribe(channel, callback)` receives the payloads pushed on
`push:<channel>`. The renderer therefore takes its desktop path (`renderer/src/ipc/bridge.ts`,
`machineAvailable: true`) and shows exactly what the Electron app shows.

The shell itself pushes `push:window:changed` (`{}`) to every window when the main window enters
or leaves full screen, as Electron's platform does from `enter-full-screen`/`leave-full-screen`,
and sends the `state` event that says so first, so a `window:state` the push prompts is answered
from it. The backend does not push it.

## The keychain

Electron's `safeStorage` is Chromium's os_crypt. The backend implements its formats
(`apps/desktop/src/main/secrets/osCrypt.ts`); the shell only finds the key:

- **linux:** `v10` is AES-128-CBC with PBKDF2-HMAC-SHA1(`"peanuts"`, `"saltysalt"`, 1 iteration,
  16 bytes) and an IV of 16 spaces: the `basic_text` backend. `v11` is the same with the password
  libsecret (or KWallet) keeps for the app, when one exists. New secrets are written as `v11` when
  there is a `v11` key, `v10` otherwise, as Chromium does.
- **darwin:** `v10` is AES-128-CBC with PBKDF2-HMAC-SHA1(the Keychain password of
  `"EO Safe Storage"`, `"saltysalt"`, 1003 iterations, 16 bytes) and an IV of 16 spaces.
- **win32:** `v10` is AES-256-GCM with a 12-byte nonce after the prefix and the 16-byte tag at the
  end; the key is `os_crypt.encrypted_key` in `<userData>/Local State`, base64, without its
  `DPAPI` prefix, passed through `CryptUnprotectData`.
