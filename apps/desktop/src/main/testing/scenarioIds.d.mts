/** Types for `scenarioIds.mjs`, which stays plain JavaScript so its worker runs it untransformed. */

/** A fresh counter's memory. */
export function sharedIds(): SharedArrayBuffer;

/** The next id from `shared`, at time `now` or the last time minted, whichever is later. */
export function mintScenarioId(shared: SharedArrayBuffer, now: number): string;

/** A fresh counter, and a fresh salt. */
export function resetSharedIds(shared: SharedArrayBuffer): void;

/** The thread answering the core host's asks for ids, listening on the loopback at `port`. */
export interface IdServer {
  readonly port: number;
  close(): Promise<number>;
}

export function serveIds(shared: SharedArrayBuffer, onError: (error: Error) => void): IdServer;
