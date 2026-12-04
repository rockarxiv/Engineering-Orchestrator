import { describe, it } from "vitest";
import { createInstallRequest, installUpdate, quitOrInstall } from "../ipc/updateCommands.js";
import { ACTIVE_RUNS_QUESTION, createShutdownCoordinator, shutdownChoiceOf, type ShutdownChoice } from "../shutdownCoordinator.js";
import { holdTo } from "../testing/portedRecorder.js";
import type { UpdateController } from "../updater.js";

/**
 * The way out of EO, recorded for the core's quit (rust/W8.md D1), for
 * apps/shell/tests/ported/shutdown_coordinator.rs (`ported-shutdown-coordinator.json`):
 * `createShutdownCoordinator` driven through scripts of close requests, dialog answers, the
 * engine going idle and its shutdown finishing, with every call it makes on what it was given
 * logged in order; the restart into an update riding on a close (`installUpdate`,
 * `quitOrInstall`, the install request withdrawn when EO stays open); and the question and the
 * meaning of each answer to it.
 */

type Op =
  /** `requestClose`, with an Electron close event to prevent or without one. */
  | { do: "requestClose"; event: boolean }
  /** How many runs `activeRunCount` answers from now on. */
  | { do: "runs"; count: number }
  /** The dialog asked first and not yet answered is answered, or fails to be shown. */
  | { do: "dialog"; answer: ShutdownChoice | "throws" }
  /** Everything waiting on `waitForIdle` is let go. */
  | { do: "idle" }
  /** Everything waiting on `shutdown` is let go. */
  | { do: "shutdown" }
  /** *Restart and update* pressed: `installUpdate` on the coordinator's `requestClose`. */
  | { do: "install" };

interface Case {
  name: string;
  /** Whether the updater has a download staged; `null` when there is no updater. */
  staged: boolean | null;
  runs: number;
  script: Op[];
}

const CASES: Case[] = [
  {
    name: "nothing running: closed at once, and a request after the quit let through",
    staged: null,
    runs: 0,
    script: [{ do: "requestClose", event: true }, { do: "shutdown" }, { do: "requestClose", event: true }],
  },
  {
    name: "nothing running, asked twice before the shutdown finished",
    staged: null,
    runs: 0,
    script: [{ do: "requestClose", event: false }, { do: "requestClose", event: true }, { do: "requestClose", event: false }, { do: "shutdown" }, { do: "requestClose", event: false }],
  },
  {
    name: "agents working, kept open, then closed when finished",
    staged: null,
    runs: 1,
    script: [
      { do: "requestClose", event: true },
      { do: "requestClose", event: true },
      { do: "dialog", answer: "keep-open" },
      { do: "requestClose", event: true },
      { do: "dialog", answer: "close-when-finished" },
      { do: "requestClose", event: false },
      { do: "runs", count: 0 },
      { do: "idle" },
      { do: "requestClose", event: true },
      { do: "shutdown" },
      { do: "requestClose", event: true },
    ],
  },
  {
    name: "agents working, stopped and closed",
    staged: null,
    runs: 2,
    script: [{ do: "requestClose", event: true }, { do: "dialog", answer: "cancel-and-close" }, { do: "requestClose", event: true }, { do: "shutdown" }, { do: "requestClose", event: false }],
  },
  {
    name: "the dialog could not be shown: EO stays open and asks again",
    staged: null,
    runs: 1,
    script: [{ do: "requestClose", event: true }, { do: "dialog", answer: "throws" }, { do: "requestClose", event: false }, { do: "dialog", answer: "cancel-and-close" }, { do: "shutdown" }],
  },
  {
    name: "the runs ended while the person was choosing",
    staged: null,
    runs: 3,
    script: [{ do: "requestClose", event: true }, { do: "runs", count: 0 }, { do: "requestClose", event: true }, { do: "dialog", answer: "close-when-finished" }, { do: "idle" }, { do: "shutdown" }],
  },
  {
    name: "restart and update with nothing running: installed on the way out",
    staged: true,
    runs: 0,
    script: [{ do: "install" }, { do: "install" }, { do: "shutdown" }],
  },
  {
    name: "restart and update, kept open: the request withdrawn, and a later quit only a quit",
    staged: true,
    runs: 1,
    script: [{ do: "install" }, { do: "dialog", answer: "keep-open" }, { do: "requestClose", event: true }, { do: "dialog", answer: "cancel-and-close" }, { do: "shutdown" }],
  },
  {
    name: "restart and update, closed when finished: a second press is the same request",
    staged: true,
    runs: 1,
    script: [{ do: "install" }, { do: "dialog", answer: "close-when-finished" }, { do: "install" }, { do: "idle" }, { do: "shutdown" }],
  },
  {
    name: "restart and update while a window's close is already under way: refused",
    staged: true,
    runs: 1,
    script: [{ do: "requestClose", event: true }, { do: "install" }, { do: "dialog", answer: "cancel-and-close" }, { do: "shutdown" }],
  },
  {
    name: "restart and update with nothing staged: nothing asked",
    staged: false,
    runs: 0,
    script: [{ do: "install" }, { do: "requestClose", event: true }, { do: "shutdown" }],
  },
  {
    name: "restart and update with no updater",
    staged: null,
    runs: 0,
    script: [{ do: "install" }, { do: "requestClose", event: false }, { do: "shutdown" }],
  },
];

/** A promise and the hands that settle it. */
function deferred<T>(): { promise: Promise<T>; resolve: (value: T) => void; reject: (error: unknown) => void } {
  let resolve: (value: T) => void = () => {};
  let reject: (error: unknown) => void = () => {};
  const promise = new Promise<T>((done, fail) => {
    resolve = done;
    reject = fail;
  });
  return { promise, resolve, reject };
}

/** Every continuation the last step woke has run. */
async function flush(): Promise<void> {
  for (let round = 0; round < 5; round++) await new Promise((done) => setImmediate(done));
}

async function record(scripted: Case): Promise<unknown> {
  let log: string[] = [];
  let runs = scripted.runs;
  const dialogs: ReturnType<typeof deferred<ShutdownChoice>>[] = [];
  const idle: (() => void)[] = [];
  const shutdowns: (() => void)[] = [];
  const installRequest = createInstallRequest();
  const controller: UpdateController | undefined =
    scripted.staged === null
      ? undefined
      : ({
          isStaged: () => scripted.staged === true,
          installStaged: () => void log.push("installStaged"),
        } as unknown as UpdateController);
  const coordinator = createShutdownCoordinator({
    engine: {
      activeRunCount: () => {
        log.push("activeRunCount");
        return runs;
      },
      beginClose: (opts) => void log.push(opts?.cancelRunning === true ? "beginClose cancelRunning" : "beginClose"),
      waitForIdle: () => {
        log.push("waitForIdle");
        return new Promise<void>((done) => idle.push(done));
      },
      shutdown: () => {
        log.push("shutdown");
        return new Promise<void>((done) => shutdowns.push(done));
      },
    },
    showActiveRunsDialog: () => {
      log.push("showActiveRunsDialog");
      const asked = deferred<ShutdownChoice>();
      dialogs.push(asked);
      return asked.promise;
    },
    persistPause: () => void log.push("persistPause"),
    stopBackgroundServices: () => void log.push("stopBackgroundServices"),
    quit: quitOrInstall(() => controller, installRequest, () => void log.push("quit")),
    onStayOpen: () => {
      log.push("onStayOpen");
      installRequest.withdraw();
    },
  });
  const steps: unknown[] = [];
  for (const op of scripted.script) {
    let returned: unknown = null;
    switch (op.do) {
      case "requestClose":
        returned = op.event ? coordinator.requestClose({ preventDefault: () => void log.push("preventDefault") }) : coordinator.requestClose();
        break;
      case "runs":
        runs = op.count;
        break;
      case "dialog": {
        const asked = dialogs.shift();
        if (asked === undefined) throw new Error(`${scripted.name}: no dialog is waiting`);
        if (op.answer === "throws") asked.reject(new Error("the dialog could not be shown"));
        else asked.resolve(op.answer);
        break;
      }
      case "idle":
        for (const done of idle.splice(0)) done();
        break;
      case "shutdown":
        for (const done of shutdowns.splice(0)) done();
        break;
      case "install":
        returned = installUpdate({ controller: () => controller, requestClose: () => coordinator.requestClose(), installRequest });
        break;
    }
    await flush();
    steps.push({ op, returned, log, state: coordinator.state(), installRequested: installRequest.isRequested() });
    log = [];
  }
  return { name: scripted.name, staged: scripted.staged, runs: scripted.runs, steps };
}

describe("the shutdown coordinator, recorded for the core's quit (rust/W8.md D1)", () => {
  it("records every call each close makes, the update's restart riding on it, and the question", async () => {
    const coordinator: unknown[] = [];
    // A dialog that fails says so on the console, as there.
    const error = console.error;
    console.error = () => undefined;
    try {
      for (const scripted of CASES) coordinator.push(await record(scripted));
    } finally {
      console.error = error;
    }
    // `quitOrInstall` alone: what each quit does, by what is staged and whether a restart was asked for.
    const quits: unknown[] = [];
    for (const staged of [null, false, true]) {
      for (const requested of [false, true]) {
        const did: string[] = [];
        const request = createInstallRequest();
        if (requested) request.request();
        const controller = staged === null ? undefined : ({ isStaged: () => staged, installStaged: () => void did.push("installStaged") } as unknown as UpdateController);
        quitOrInstall(() => controller, request, () => void did.push("quit"))();
        quits.push({ staged, requested, did });
      }
    }
    const choices = [null, 0, 1, 2, 3, -1].map((chosen) => ({ chosen, choice: shutdownChoiceOf(chosen) }));
    holdTo("ported-shutdown-coordinator.json", { question: ACTIVE_RUNS_QUESTION, choices, quits, coordinator });
  });
});
