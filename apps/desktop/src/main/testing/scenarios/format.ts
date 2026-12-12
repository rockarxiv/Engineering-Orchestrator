/**
 * The scenario format of the differential harness (rust/CORE.md §3): what a scenario is, what a
 * step is, and what is observed after each one. Plain data throughout, because a scenario is
 * compiled to `apps/shell/tests/scenarios/<name>.json` and its recorded timeline to
 * `<name>.expected.json`, and apps/shell's `tests/scenarios.rs` reads both into Rust types of
 * the same shape.
 *
 * Nothing here imports anything with a value: `scripts/scenarios.mjs` loads the scenario files
 * under Node's own type stripping, outside Vitest, and a scenario must compile there too.
 */

/** A column value as SQLite holds it: JSON columns are written as their text. */
export type Cell = string | number | null;
export type Row = Record<string, Cell>;

/** One stream-json message the fake Claude CLI emits, or one of its directives (testing/fakeClaudeCli.mjs). */
export type ClaudeLine = Record<string, unknown>;

/** One turn of the fake Claude CLI: started by a user message, each line emitted when released. */
export interface ClaudeTurn {
  lines: ClaudeLine[];
  /**
   * The turn goes on past EO closing the CLI's stdin, to its last line, and the process ends
   * there, as the CLI says its suggested next message after the result that closed its input
   * (EO-807). Otherwise a closed stdin ends the process at once.
   */
  lingers?: boolean;
}

/** What a stepped fake Codex app-server sends after a request, each entry when released (testing/fakeCodexAppServer.mjs). */
export type CodexEntry = Record<string, unknown>;

export interface CodexScript {
  /** What `codex login status` says until a sign-in through it succeeds; signed in when absent. */
  auth?: "signed_out";
  /** The thread `thread/start` answers with. */
  threadId?: string;
  /** The model `thread/start` and `thread/resume` answer with when EO asked for none (`gpt-6.1-sol` otherwise). */
  model?: string;
  /** What each `turn/start` sends, in order across every process. */
  turns: CodexEntry[][];
  /** What other methods send after their answer. */
  after?: Record<string, CodexEntry[]>;
}

/**
 * One step of a scenario's timeline. After each the harness waits until the backend is
 * quiescent — every fake CLI waiting for a release or gone, no other child alive, no timer due
 * at the current virtual time — and observes.
 */
export type Step =
  /**
   * Starts the backend on the scenario's database: the first step, and the one after a `crash`.
   * `rustOff`: this launch as `EO_RUST_OFF` set to it decides it (rust/W7D.md, the flip's
   * cross-launch scenario): the core host is told `--rust-off`, so the configuration's
   * subsystems it names stay with Node for this launch alone (`core` taking the loop back to the
   * TypeScript); nothing in `ts`, where the configuration owns none of them, or in `rust`, which
   * has no backend to give anything back to.
   */
  | { do: "start"; rustOff?: string }
  /**
   * A window's contract call, as the renderer makes it over the link. A string
   * `"$latest:<table>"` anywhere in the payload is the id of that table's newest row when the
   * step runs — the run a person cancels, the question they answer — since ids are made as the
   * scenario goes; `"$answer:<field>"` is that field of the previous invoke's answer (the
   * sign-in session a dialog goes on to address); and `$FAKE_CLAUDE`, `$FAKE_CODEX` are the
   * fake CLIs' paths, as in the rows.
   */
  | { do: "invoke"; channel: string; payload?: unknown; window?: string }
  /** Virtual time moves on: every timer due in between fires, each followed by quiescence. */
  | { do: "advance"; ms: number }
  /** Lets a stepped fake CLI (`claude#1`, `codex#2`: the n-th of its kind started) emit its next `n` lines. */
  | { do: "release"; cli: string; n: number }
  /** A process event: the fake CLI is sent a signal, as the OS would (a crash is SIGKILL). */
  | { do: "signal"; cli: string; signal: "SIGTERM" | "SIGKILL" }
  /** The machine sleeps: wall time jumps by `ms` and no timer sees it, as a monotonic clock would not. */
  | { do: "sleep"; ms: number }
  /** The shell's `wake` event, as `monitor.rs` sends it after a sleep. */
  | { do: "wake" }
  /** The shell reports the network gone or back. */
  | { do: "online"; online: boolean }
  /** The shell reports its windows: the canvas window out or gone, the main window there or not. */
  | { do: "window"; canvas: boolean; mainWindow: boolean }
  /** The person clicks the notification the shell was asked to show with this id. */
  | { do: "click"; notification: number }
  /**
   * The backend dies without shutting down: its timers never fire again, its link and children
   * are cut off from it, and the database and the fake CLIs' state are kept. The next step is
   * normally `start`, a relaunch on the same database.
   */
  | { do: "crash" }
  /** A clean stop of the running backend (RunningMain.stop), and a start on the same database. */
  | { do: "restart" }
  | CloseRequestedStep
  | RecordServerStep
  | McpStep;

/** The three answers to "Agents are still working" (shutdownCoordinator.ts's `ShutdownChoice`), in the order of its buttons. */
export type QuitChoice = "keep-open" | "close-when-finished" | "cancel-and-close";

/**
 * The person asks to close the main window (`window`) or to quit (`quit`): the shell's
 * `closeRequested` event (apps/shell/LINK.md), held until the backend says whether it prevented
 * it, which is the step's answer (`{ prevented }`). Should the backend ask the person the
 * active-agents question (`askQuestion`), `answer` is the button they press. Once the backend
 * calls `quit` the shell closes its link and the process is gone, as `shell/index.ts` exits on
 * it: nothing of it runs again, and the next step is normally `start`.
 */
export interface CloseRequestedStep {
  do: "closeRequested";
  kind: "window" | "quit";
  answer: QuitChoice;
}

/**
 * An organisation's record server (rust/CORE.md §3.1, "organisation mode"): a headless
 * `startMain` on `platform/server.ts`, as `server/start.ts` starts one, on its own data directory
 * and a loopback port, in this process and on the harness's clock and ids.
 *
 * - `start`: migrated, seeded with `seed` and `sql` (and `settings`), and serving. Its address is
 *   `$RECORD_SERVER` in every later step's payload (a desktop's `session:signIn`), and the answer
 *   is `{ address }`. From then on every observation carries the server's own observed tables
 *   (`record`).
 * - `invoke`: one of its channels over its HTTP door, as the organisation's operator (the
 *   bearer of its configuration): the answer is the `IpcResult`. `$latest:<table>` reads the
 *   server's database.
 * - `stop`: stopped and its socket closed, as an operator stopping it: a desktop's requests to
 *   it fail from now on. Started again, it binds the address it had, so a desktop signed in to
 *   it reaches it there.
 * - `unreachable`: still running, and the network between it and the desktop gone: every request
 *   the desktop makes to it fails as a connection that cannot be made does, until `reachable`.
 *   What a laptop on a train meets, where `stop` is the operator's server going down — whose
 *   engine, started again, reconciles the runs it had as its own.
 */
export type RecordServerStep =
  | { do: "recordServer"; action: "start"; seed?: { table: string; rows: Row[] }[]; sql?: string[]; settings?: Record<string, unknown> }
  | { do: "recordServer"; action: "invoke"; channel: string; payload?: unknown }
  | { do: "recordServer"; action: "stop" }
  | { do: "recordServer"; action: "unreachable" }
  | { do: "recordServer"; action: "reachable" };

/**
 * One HTTP request to one of EO's MCP hosts, as an outside client or an agent's CLI sends it
 * (rust/CORE.md W4). `external` is the listener Settings turns on: its port and bearer are the
 * ones the last `mcp:*` answer gave. `admin` is EO's administrative listener: its address is the
 * one a spawned CLI's `.mcp.json` names, and its bearer the `EO_ADMIN_TOKEN` in that CLI's
 * environment (`as`: the fake's name), none when the CLI was given none. The session is the last
 * one this host opened unless `session` is false. The answer is the status, the session it named,
 * and each server-sent event's data (or the JSON body); `summary: "toolNames"` keeps only the
 * names of a `tools/list`.
 */
export interface McpStep {
  do: "mcp";
  host: "external" | "admin";
  as?: string;
  method?: "POST" | "GET" | "DELETE";
  session?: boolean;
  body?: unknown;
  summary?: "toolNames";
}

/**
 * One answer of the fake Jira (testing/fakeJira.ts): a request with this method and path (its
 * query included) is answered with `status` (200) and `json`, or `text` of `contentType`, or no
 * body at all; `times` answers, unlimited when absent.
 */
export interface JiraRoute {
  method: string;
  path: string;
  status?: number;
  json?: unknown;
  text?: string;
  contentType?: string;
  times?: number;
}

/** The fake Jira a scenario talks to, and the tokens the keychain holds for its connections. */
export interface JiraScript {
  routes: JiraRoute[];
  /** The token stored for each Jira connection id, encrypted as `credentials.ts` stores one. */
  tokens: Record<string, string>;
}

/** One request the fake Jira received, as either side sent it (testing/fakeJira.ts says what is kept). */
export interface JiraRequest {
  method: string;
  path: string;
  headers: Record<string, string>;
  body: string;
}

/**
 * One file of a package the fake npm registry serves (testing/fakeRegistry.ts): its path under
 * `package/`, its mode, and its text (`$FAKE_CLAUDE` and `$FAKE_CODEX` are the fake CLIs' paths).
 */
export interface RegistryFile {
  path: string;
  mode: number;
  text: string;
}

/** One package at one version, as the registry publishes it: a tarball of these files, verified by its sha512. */
export interface RegistryPackage {
  name: string;
  version: string;
  files: RegistryFile[];
  /** What the packument says lands on disk. */
  unpackedSize: number;
}

/** What a scenario contains, before anything runs. */
export interface Scenario {
  /** The file stem: `apps/shell/tests/scenarios/<name>.json`. */
  name: string;
  /** What it shows, in a sentence. */
  description: string;
  /** The suites the behaviour is lifted from (rust/CORE.md §3.4). */
  liftedFrom: string[];
  /** Virtual wall time at the start, in ms since the epoch. */
  start: number;
  /** Rows inserted with raw SQL after the migrations and before the backend starts, in order. */
  seed: { table: string; rows: Row[] }[];
  /** Raw statements run after the rows (an update to a seeded row). */
  sql: string[];
  /** `app_settings` rows by key: settings and guards, the value as JSON. */
  settings: Record<string, unknown>;
  /**
   * What the stepped fake CLIs say. `auth: "signed_out"` is what each answers its sign-in probe
   * with until a sign-in through it succeeds (`claude auth login`, `codex login`).
   */
  cli: { claude?: { turns: ClaudeTurn[]; auth?: "signed_out" }; codex?: CodexScript };
  /**
   * A fake npm registry, served for the whole scenario in place of registry.npmjs.org: what a
   * runtime's install, update or description fetches (rust/CORE.md W3).
   */
  registry?: { packages: RegistryPackage[] };
  /**
   * The fake CLIs installed as EO's managed runtimes, where the runtime manager would have
   * downloaded them (runtimes/resolve.ts, "cache"). An agent runs the executable it is configured
   * with, but EO's side calls belong to no agent and run on the runtime EO resolved: without one
   * the Claude Agent SDK falls back to the CLI bundled in its own package, which is a real one.
   * A scenario whose side calls run (memory extraction, consolidation) installs the fakes here.
   */
  managedRuntimes?: ("claude" | "codex")[];
  /** The backend's keychain is a usable one, as a Jira scenario's is: what the MCP host's token needs. */
  keyring?: boolean;
  /**
   * A fake Jira, served for the whole scenario: `$FAKE_JIRA` in the rows and statements is its
   * address. With one, the keychain is available (a Linux keyring) so the stored tokens read,
   * the outbox and the Jira links are observed, and each observation carries the requests.
   */
  jira?: JiraScript;
  /**
   * Tables observed beside `OBSERVED_TABLES` (and a record server's), each one of
   * `OPTIONAL_TABLES`: what the scenario is about writes there — memory, side calls, skills,
   * suggested replies, leases, the offline queue, trials. Named per scenario rather than observed
   * always, so a table no scenario reads does not grow every recording.
   */
  observe?: string[];
  /**
   * Git repositories made at `$SCENARIO_HOME/<name>` before the backend starts, for a scenario
   * whose items work in one (rust/W8.md P1a): `main` with a README, and each named branch one
   * commit on from it adding its files. Committed under a pinned author and date, so their commits
   * are the same on every run.
   */
  repositories?: ScenarioRepository[];
  /**
   * A stub `gh` and `glab` first on the PATH (rust/W8.md P2b), for a scenario whose items open or
   * watch a pull request: each call, from either side, is answered with the next of `answers` in
   * the order the calls are made, and one with nothing scripted fails as a forge that refused.
   * Every call it took is observed (`Observation.forge`).
   */
  forge?: ForgeScript;
  /**
   * The fake indexer (testing/fakeCodeWiki.mjs) in EO's cache, where EO would have downloaded the
   * real one (rust/W8.md P3b), for a scenario whose checkouts are indexed: EO finds a binary there
   * and fetches nothing. Without it a scenario that switches the index on asks the network for
   * one, which the harness refuses.
   */
  indexer?: boolean;
  steps: Step[];
}

/**
 * One of `Scenario.repositories`: its name, and each branch's files by path. `remote`: a bare
 * repository at `$SCENARIO_HOME/<name>.git` as its `origin`, holding `main` (rust/W8.md P2b).
 */
export interface ScenarioRepository {
  name: string;
  branches: Record<string, Record<string, string>>;
  remote?: boolean;
}

/** What the stub forge answers a call with: what it prints, and its exit code (0 when absent). */
export interface ForgeAnswer {
  stdout?: string;
  stderr?: string;
  code?: number;
}

/** The stub forge's answers, one per call, in order. */
export interface ForgeScript {
  answers: ForgeAnswer[];
}

/**
 * One call the stub forge took: the CLI, its argv (the file a `--body-file` names as `<body>`),
 * and that file's text.
 */
export interface ForgeCall {
  cli: string;
  argv: string[];
  body: string | null;
}

/** A table's change since the previous observation, keyed by its primary key. */
export interface TableDelta {
  added: Row[];
  changed: { before: Row; after: Row }[];
  removed: Row[];
}

/** One fake CLI process as observed. */
export interface ProcessObservation {
  /** `claude#1`: the n-th process of its kind. */
  name: string;
  /** The run that was running when it was first seen, or null when none (or more than one) was. */
  run: string | null;
  argv: string[];
  /** The variables EO set or changed, against the harness's own environment. */
  env: Record<string, string>;
  cwd: string;
  /** What it read and wrote since the previous observation, in order: `{ stdin }`, `{ stdout }`, `{ eoAnswer }`, … */
  lines: unknown[];
  alive: boolean;
  /** `idle`, `waiting`, `busy`, or `gone`. */
  state: string;
}

/** What the harness saw after one step, normalised (`<id#n>`, `<data>`, `<port#n>`, `<token#n>`). */
export interface Observation {
  /** The step's index in `steps`. */
  step: number;
  /** Virtual ms since the scenario's `start`. */
  at: number;
  /** An `invoke`'s answer. */
  answer?: unknown;
  /** Per observed table, what changed. */
  tables: Record<string, TableDelta>;
  /** Pushes, in order. */
  pushes: { channel: string; payload: unknown }[];
  /** Effects (ipc/shellEffects.ts), in order. */
  effects: unknown[];
  /** Calls the backend made on the shell over the link (`notify`, `setBadgeCount`, `askQuestion`, …), in order. */
  calls: { method: string; args: unknown }[];
  /** Short-lived probes of the fake CLIs (`auth status`, `--version`), in order. */
  probes: unknown[];
  /** Every fake CLI process started so far. */
  processes: ProcessObservation[];
  /** What the fake Jira received since the previous observation, in order: only with a `jira`. */
  requests?: JiraRequest[];
  /** The organisation's record server's observed tables, what changed: only once a `recordServer` has started. */
  record?: Record<string, TableDelta>;
  /** What the stub forge was asked since the previous observation, in order: only with a `forge`. */
  forge?: ForgeCall[];
}

/** A recorded timeline: `<name>.expected.json`. */
export interface Timeline {
  scenario: string;
  /** The tables whose deltas are observed, with each one's primary key columns. */
  keys: Record<string, string[]>;
  observations: Observation[];
}

/** What a scenario with a fake Jira observes as well: the outbox, and what links EO's rows to Jira's. */
export const JIRA_TABLES: Record<string, string[]> = {
  outbox: ["id"],
  jira_comment_links: ["comment_id"],
  jira_attachment_links: ["attachment_id"],
  connector_bindings: ["id"],
  item_extensions: ["item_id", "extension"],
};

/**
 * The tables a scenario may add to what is observed (`Scenario.observe`), with their primary
 * keys. Observed on the desktop and, once one starts, on the record server, which is where an
 * organisation's leases are.
 */
export const OPTIONAL_TABLES: Record<string, string[]> = {
  memories: ["id"],
  side_calls: ["id"],
  memory_consolidations: ["id"],
  skills: ["id"],
  skill_versions: ["id"],
  suggested_reply_uses: ["id"],
  dispatch_leases: ["item_id"],
  record_commands: ["id"],
  record_pending: ["id"],
  pipelines: ["id"],
  trial_rounds: ["id"],
  trial_outcomes: ["id"],
  trial_stops: ["id"],
  module_trial_grants: ["id"],
  modules: ["id"],
  published_sections: ["section", "subject_id"],
  agent_skills: ["agent_id", "skill_id"],
  agent_mcp_servers: ["agent_id", "server_id"],
  repository_indexes: ["id"],
};

/** The tables the harness observes, with their primary keys. */
export const OBSERVED_TABLES: Record<string, string[]> = {
  items: ["id"],
  transitions: ["id"],
  runs: ["id"],
  run_events: ["run_id", "seq"],
  comments: ["id"],
  comment_mentions: ["comment_id", "target_type", "target_id"],
  messages: ["id"],
  app_settings: ["key"],
};
