import { mkdirSync } from "node:fs";
import { ipcPushContract, withActingAgent, type IpcChannel, type IpcPushChannel, type IpcPushPayload } from "@eo/core";
import type { Platform } from "../ipc/platform.js";
import { canvasWindowClosed } from "../ipc/canvasWindow.js";
import { clearPublishedView } from "../ipc/currentView.js";
import { bridgePushChannels, emitRelayedPush } from "../ipc/push.js";
import { dispatchIpc } from "../ipc/registry.js";
import type { ResourcePaths } from "../resources.js";
import { createOsCryptStore } from "../secrets/osCrypt.js";
import type { ShellHello, ShellLink, ShellState } from "../shell/link.js";

/**
 * EO's machine, run by the Tauri shell (apps/shell, rust/MIGRATION.md phase 4).
 *
 * The Platform that took over from Electron's (platform/electron.ts, until rust/W8.md L2), beside
 * the server's (platform/server.ts). It is Electron's in what it promised — `hasMachine`, dialogs, windows,
 * the keychain the Electron app wrote — and the shell's in how: every native thing is a `call`
 * over the link (apps/shell/LINK.md), and every contract call from a window arrives as an
 * `invoke` and is dispatched exactly as Electron's `ipcMain.handle` dispatches it.
 *
 * The synchronous questions (`hasWindow`, `isFullScreen`, `hasCanvas`, `isOnline`) are answered
 * from the last `state` the shell reported, since a round trip cannot be synchronous.
 */
export interface ShellPlatformOptions {
  link: ShellLink;
  hello: ShellHello;
  resources: ResourcePaths;
}

export function createShellPlatform({ link, hello, resources }: ShellPlatformOptions): Platform {
  // Electron's userData always exists by the time anything reads it; the shell's must too.
  mkdirSync(hello.userDataPath, { recursive: true });
  let state: ShellState & { mainWindow: boolean } = { mainWindow: false, ...hello.window };
  // While the core owns `view` (rust/CORE.md W2) the shell reckons the canvas and the view from
  // these same reports itself, and this side leaves both alone.
  const viewInRust = (hello.rustOwns ?? []).includes("view");
  // What the shell last said, apart from what this side assumed in the meantime (`openCanvas`
  // marks the canvas out before the shell can say so): a window going is seen against this.
  let reported = { ...state };
  const wakeListeners = new Set<() => void>();
  const notificationClicks = new Map<number, () => void>();
  let nextNotification = 0;
  let requestClose: ((event: { preventDefault: () => void }) => void) | undefined;
  let applyEffect: ((effect: unknown) => string | null) | undefined;
  const keychain = createOsCryptStore({
    scheme: hello.keychain.scheme,
    v10: hello.keychain.v10 === null ? null : Buffer.from(hello.keychain.v10, "base64"),
    v11: hello.keychain.v11 === null ? null : Buffer.from(hello.keychain.v11, "base64"),
    backend: hello.keychain.backend,
    available: hello.keychain.available,
  });

  // Said, not thrown: a native call that failed is the shell's problem to report, and every
  // caller here already has an answer for "nothing chosen".
  const ask = async <T>(method: string, args: Record<string, unknown>, fallback: T): Promise<T> => {
    try {
      return (await link.call(method, args)) as T;
    } catch (error) {
      console.warn(`[eo] the shell could not ${method}: ${error instanceof Error ? error.message : String(error)}`);
      return fallback;
    }
  };
  const tell = (method: string, args: Record<string, unknown> = {}): void => {
    void ask(method, args, null);
  };

  link.onEvent((event) => {
    switch (event.name) {
      case "state": {
        const was = reported;
        reported = {
          mainWindow: event.mainWindow ?? reported.mainWindow,
          fullScreen: event.fullScreen,
          canvas: event.canvas,
          online: event.online,
        };
        state = { ...reported };
        // What Electron's windows did on `closed`: what the window was
        // showing goes with it (EO-192), and the canvas's going is said to the main window.
        if (!viewInRust && was.canvas && !reported.canvas) {
          clearPublishedView();
          canvasWindowClosed();
        }
        if (!viewInRust && was.mainWindow && !reported.mainWindow) clearPublishedView();
        break;
      }
      case "wake":
        for (const listener of wakeListeners) listener();
        break;
      case "notificationClicked": {
        const onClick = notificationClicks.get(event.id);
        notificationClicks.delete(event.id);
        onClick?.();
        break;
      }
      case "pushed": {
        // A write the shell answered in Rust (rust/eo-core/src/ported): emitted here as if this
        // backend had made it, so its own listeners (`onPush`) hear it and every window gets it.
        if (!Object.hasOwn(ipcPushContract, event.channel)) {
          console.error(`[eo] the shell pushed a channel the contract does not have: ${event.channel}`);
          break;
        }
        try {
          emitRelayedPush(event.channel as IpcPushChannel, event.payload as IpcPushPayload<IpcPushChannel>, typeof event.heard === "string" ? event.heard : null);
        } catch (error) {
          console.error(`[eo] the shell's push was refused: ${error instanceof Error ? error.message : String(error)}`);
        }
        break;
      }
      case "effect": {
        // What a write the shell made in Rust caused: applied as this backend's own writes apply
        // it (ipc/shellEffects.ts).
        const problem = applyEffect === undefined ? "the backend is not serving yet" : applyEffect(event.effect);
        if (problem !== null) console.error(`[eo] the shell's effect was not applied: ${problem}`);
        break;
      }
      case "closeRequested": {
        // Electron's main-window `close` and `before-quit` both reach this one handler, and the
        // shell has held the close until it hears whether it was prevented.
        let prevented = false;
        requestClose?.({ preventDefault: () => (prevented = true) });
        link.decided(event.id, prevented);
        break;
      }
    }
  });

  return {
    pickDirectory: ({ title }) => ask<string | null>("pickDirectory", { title }, null),
    pickFile: (options) => ask<string[]>("pickFile", { ...options }, []),
    saveFile: (options) => ask<string | null>("saveFile", { ...options }, null),
    openPath: (path) => ask<string>("openPath", { path }, "EO's shell could not open it."),
    openExternal: async (url) => {
      await ask("openExternal", { url }, null);
    },

    userDataPath: hello.userDataPath,
    keychain,

    notify({ title, body, onClick }) {
      // The shell's notification ids are i32 (LINK.md), so they wrap well inside one.
      const id = nextNotification;
      nextNotification = (nextNotification + 1) % 0x7fffffff;
      if (onClick) notificationClicks.set(id, onClick);
      tell("notify", { title, body, id });
    },

    hasWindow: () => state.mainWindow,
    hasMachine: true,
    isPackaged: hello.isPackaged,
    version: hello.version,
    resources,
    rustOwns: new Set(hello.rustOwns ?? []),
    // Not `ask`: a core method's failure is its caller's to handle, so it rejects.
    callCore: (method, args) => link.call(method, args),
    tellCore: (effect) => link.effect(effect),

    serveIpc(door) {
      applyEffect = door?.effects;
      link.onAsk((question, args) => {
        const answer = door?.answers?.[question];
        if (answer === undefined) throw new Error(`the backend has no answer to "${question}"`);
        return answer(args);
      });
      link.onInvoke((invoke) => dispatchIpc(invoke.channel as IpcChannel, withActingAgent(invoke.channel as IpcChannel, invoke.payload, undefined)));
      // One bridge, not one per window: the shell hands every push to every window, which is what
      // Electron's per-window bridges add up to.
      bridgePushChannels({ send: (wireChannel, payload) => link.push(wireChannel, payload) });
      link.ready();
    },

    async openUserInterface() {
      await ask("openUserInterface", {}, null);
      state = { ...state, mainWindow: true };
    },

    openCanvas(path) {
      state = { ...state, canvas: true };
      tell("openCanvas", { path });
      return true;
    },
    hasCanvas: () => state.canvas,
    closeCanvas() {
      tell("closeCanvas");
    },
    openDebug() {
      tell("openDebug");
      return true;
    },
    isFullScreen: () => state.mainWindow && state.fullScreen,
    setTitleBarColours(colours) {
      if (hello.platform === "darwin" || !state.mainWindow) return false;
      tell("setTitleBarColours", { ...colours });
      return true;
    },

    loadAutoUpdater: () => Promise.resolve(undefined),

    onBeforeQuit(handler) {
      requestClose = handler;
    },
    quit() {
      // Electron's app.quit() emits before-quit once more, and the coordinator lets it through
      // once it is ready to quit; a prevented quit stays open, as there.
      let prevented = false;
      requestClose?.({ preventDefault: () => (prevented = true) });
      if (!prevented) tell("quit");
    },
    exit: (code) => tell("exit", { code }),
    showErrorBox: (title, message) => tell("showErrorBox", { title, message }),

    onWake(listener) {
      wakeListeners.add(listener);
      return () => {
        wakeListeners.delete(listener);
      };
    },
    sleeps: true,
    isOnline: () => state.online,

    askQuestion: (question) => ask<number | null>("askQuestion", { ...question, buttons: [...question.buttons] }, null),
    setBadgeCount: (count) => tell("setBadgeCount", { count }),
    showWindow: () => tell("showWindow"),
  };
}
