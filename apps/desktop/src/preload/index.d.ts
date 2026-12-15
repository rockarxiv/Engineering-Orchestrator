import type { IpcChannel, IpcPushChannel, IpcPushPayload, IpcRequest, IpcResponse, IpcResult } from "@eo/core";

// What a desktop window finds at `window.eo` before any page script runs: the contract the Tauri
// shell's preload (`apps/shell/src/bridge.js`) satisfies, and the renderer's desktop path
// (`renderer/src/ipc/bridge.ts`) reads. Types only: the bridge itself is the shell's.

// A plain record rather than NodeJS.ProcessVersions: the shell names what it
// runs on (`{ tauri, webview }`), and the renderer must not lean on Node's types.
export type ProcessVersions = Readonly<Record<string, string>>;

// The single generic bridge (F-04 scope) — no per-feature methods here.
export interface IpcBridge {
  invoke: <K extends IpcChannel>(channel: K, payload: IpcRequest<K>) => Promise<IpcResult<IpcResponse<K>>>;
  subscribe: <K extends IpcPushChannel>(channel: K, callback: (payload: IpcPushPayload<K>) => void) => () => void;
}

export interface EoBridge {
  versions: ProcessVersions;
  ipc: IpcBridge;
}

declare global {
  interface Window {
    eo: EoBridge;
  }
}
