//! The scenario harness's files as Rust types (rust/CORE.md §3): a scenario
//! (`tests/scenarios/<name>.json`, compiled from
//! `apps/desktop/src/main/testing/scenarios/<name>.scenario.ts`) and the timeline the TypeScript
//! backend recorded for it (`<name>.expected.json`). The shapes are `scenarios/format.ts`'s, field
//! for field, and every struct refuses a field it does not know, so a change on the TypeScript
//! side that this side has not learned fails here rather than being read past.
//!
//! Every field is read in, though today's checks look at some only: they are what the Rust
//! core's runner will compare, observation for observation.
#![allow(dead_code)]

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Map, Value};

/// A column value as SQLite holds it: JSON columns arrive as their text.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum Cell {
    Integer(i64),
    Real(f64),
    Text(String),
}

/// A row, `None` for SQL NULL.
pub type Row = BTreeMap<String, Option<Cell>>;

/// A cell read for comparison: NULL is `None`, and a number compares by value.
pub fn cell<'a>(row: &'a Row, column: &str) -> Option<&'a Cell> {
    row.get(column).and_then(Option::as_ref)
}

pub fn text<'a>(row: &'a Row, column: &str) -> Option<&'a str> {
    match cell(row, column) {
        Some(Cell::Text(text)) => Some(text),
        _ => None,
    }
}

pub fn number(row: &Row, column: &str) -> Option<f64> {
    match cell(row, column) {
        #[allow(clippy::cast_precision_loss)]
        Some(Cell::Integer(value)) => Some(*value as f64),
        Some(Cell::Real(value)) => Some(*value),
        Some(Cell::Text(text)) => text.parse().ok(),
        None => None,
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Scenario {
    pub name: String,
    pub description: String,
    pub lifted_from: Vec<String>,
    /// Virtual wall time at the start, ms since the epoch.
    pub start: i64,
    pub seed: Vec<SeedTable>,
    pub sql: Vec<String>,
    pub settings: Map<String, Value>,
    pub cli: Cli,
    /// The fake Jira the harness serves (`testing/fakeJira.ts`), when the scenario talks to one.
    #[serde(default)]
    pub jira: Option<JiraScript>,
    /// The fake npm registry the harness serves (`testing/fakeRegistry.ts`), when the scenario
    /// fetches a runtime.
    #[serde(default)]
    pub registry: Option<Registry>,
    /// The fake CLIs installed as EO's managed runtimes, which side calls run on.
    #[serde(default)]
    pub managed_runtimes: Option<Vec<String>>,
    /// The backend's keychain is a usable one, as the MCP host's token needs.
    #[serde(default)]
    pub keyring: Option<bool>,
    /// Tables observed beside the usual ones (format.ts's `OPTIONAL_TABLES`): memory, side calls,
    /// skills, suggested replies, leases, the offline queue, trials.
    #[serde(default)]
    pub observe: Option<Vec<String>>,
    /// Git repositories made under the scenario's home before the backend starts (rust/W8.md P1a).
    #[serde(default)]
    pub repositories: Option<Vec<Repository>>,
    /// The stub `gh` and `glab` the harness puts first on the PATH (rust/W8.md P2b).
    #[serde(default)]
    pub forge: Option<ForgeScript>,
    /// The fake indexer in EO's cache, where EO would have downloaded the real one (rust/W8.md
    /// P3b).
    #[serde(default)]
    pub indexer: Option<bool>,
    pub steps: Vec<Step>,
}

/// A repository a scenario's items work in: `main`, and each branch's files one commit on; with
/// `remote`, a bare `origin` beside it holding `main` (rust/W8.md P2b).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Repository {
    pub name: String,
    pub branches: Map<String, Value>,
    #[serde(default)]
    pub remote: Option<bool>,
}

/// What the stub forge answers each call with, in order.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ForgeScript {
    pub answers: Vec<ForgeAnswer>,
}

/// One scripted answer: what the stub prints, and its exit code.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ForgeAnswer {
    #[serde(default)]
    pub stdout: Option<String>,
    #[serde(default)]
    pub stderr: Option<String>,
    #[serde(default)]
    pub code: Option<i64>,
}

/// One call the stub forge took.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ForgeCall {
    pub cli: String,
    pub argv: Vec<String>,
    pub body: Option<String>,
}

/// The packages the fake npm registry publishes.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Registry {
    pub packages: Vec<RegistryPackage>,
}

/// One package at one version: a tarball of these files.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct RegistryPackage {
    pub name: String,
    pub version: String,
    pub files: Vec<RegistryFile>,
    pub unpacked_size: u64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegistryFile {
    pub path: String,
    pub mode: u32,
    pub text: String,
}

/// What the fake Jira answers, and the tokens the keychain holds for each connection.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JiraScript {
    pub routes: Vec<JiraRoute>,
    pub tokens: BTreeMap<String, String>,
}

/// One answer of the fake Jira.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct JiraRoute {
    pub method: String,
    pub path: String,
    #[serde(default)]
    pub status: Option<u16>,
    #[serde(default)]
    pub json: Option<Value>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub content_type: Option<String>,
    #[serde(default)]
    pub times: Option<u32>,
}

/// One request the fake Jira received.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JiraRequest {
    pub method: String,
    pub path: String,
    pub headers: BTreeMap<String, String>,
    pub body: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SeedTable {
    pub table: String,
    pub rows: Vec<Row>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cli {
    pub claude: Option<ClaudeScript>,
    pub codex: Option<CodexScript>,
}

/// What the stepped fake Claude CLI says (testing/fakeClaudeCli.mjs): a turn per user message,
/// each line a stream-json message or a directive (`$exit`, `$eo`, `$ignoreSigterm`).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClaudeScript {
    pub turns: Vec<ClaudeTurn>,
    /// `signed_out`: what `auth status` says until a sign-in through it succeeds.
    #[serde(default)]
    pub auth: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClaudeTurn {
    pub lines: Vec<Map<String, Value>>,
    /// The turn goes on past its stdin closing, to its last line (the CLI's suggested next
    /// message after the result, EO-807).
    #[serde(default)]
    pub lingers: Option<bool>,
}

/// What the stepped fake Codex app-server says (testing/fakeCodexAppServer.mjs).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct CodexScript {
    /// `signed_out`: what `login status` says until a sign-in through it succeeds.
    #[serde(default)]
    pub auth: Option<String>,
    pub thread_id: Option<String>,
    /// The model `thread/start` answers with when EO asked for none.
    #[serde(default)]
    pub model: Option<String>,
    pub turns: Vec<Vec<Map<String, Value>>>,
    pub after: Option<BTreeMap<String, Vec<Map<String, Value>>>>,
}

/// One step of a timeline (format.ts's `Step`).
#[derive(Debug, Deserialize)]
#[serde(tag = "do", rename_all = "camelCase", deny_unknown_fields)]
pub enum Step {
    /// `rustOff`: this launch as `EO_RUST_OFF` set to it decides it (format.ts's `start`).
    Start {
        #[serde(rename = "rustOff")]
        rust_off: Option<String>,
    },
    Invoke {
        channel: String,
        payload: Option<Value>,
        window: Option<String>,
    },
    Advance {
        ms: u64,
    },
    Release {
        cli: String,
        n: u32,
    },
    Signal {
        cli: String,
        signal: Signal,
    },
    Sleep {
        ms: u64,
    },
    Wake,
    Online {
        online: bool,
    },
    Window {
        canvas: bool,
        #[serde(rename = "mainWindow")]
        main_window: bool,
    },
    Click {
        notification: i64,
    },
    Crash,
    Restart,
    /// The person asks to close the window or to quit, and answers the active-agents question
    /// with `answer` if they are asked it (format.ts's `CloseRequestedStep`).
    CloseRequested {
        kind: CloseKind,
        answer: QuitChoice,
    },
    /// The organisation's record server: started, asked as its operator, or stopped (format.ts's
    /// `RecordServerStep`).
    RecordServer {
        action: RecordServerAction,
        #[serde(default)]
        seed: Option<Vec<SeedTable>>,
        #[serde(default)]
        sql: Option<Vec<String>>,
        #[serde(default)]
        settings: Option<Map<String, Value>>,
        #[serde(default)]
        channel: Option<String>,
        #[serde(default)]
        payload: Option<Value>,
    },
    /// One HTTP request to one of EO's MCP hosts (format.ts's `McpStep`).
    Mcp {
        host: McpHost,
        #[serde(rename = "as")]
        cli: Option<String>,
        method: Option<String>,
        session: Option<bool>,
        body: Option<Value>,
        summary: Option<String>,
    },
}

/// What the person asked to close: the main window, or the app.
#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum CloseKind {
    Window,
    Quit,
}

/// The person's answer to "Agents are still working" (`ShutdownChoice`).
#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum QuitChoice {
    KeepOpen,
    CloseWhenFinished,
    CancelAndClose,
}

/// What a `recordServer` step does to the organisation's record server.
#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum RecordServerAction {
    Start,
    Invoke,
    Stop,
    /// The record still running, and no request from the desktop reaching it.
    Unreachable,
    /// The desktop's requests reach it again.
    Reachable,
}

/// Which of EO's MCP listeners a step reaches.
#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum McpHost {
    External,
    Admin,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
pub enum Signal {
    #[serde(rename = "SIGTERM")]
    Term,
    #[serde(rename = "SIGKILL")]
    Kill,
}

/// A recorded timeline: one observation per step.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Timeline {
    pub scenario: String,
    /// The observed tables, each with its primary key's columns.
    pub keys: BTreeMap<String, Vec<String>>,
    pub observations: Vec<Observation>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Observation {
    pub step: usize,
    /// Virtual ms since the scenario's start.
    pub at: i64,
    #[serde(default)]
    pub answer: Option<Value>,
    pub tables: BTreeMap<String, TableDelta>,
    pub pushes: Vec<Push>,
    pub effects: Vec<Value>,
    pub calls: Vec<Call>,
    pub probes: Vec<Value>,
    pub processes: Vec<ProcessObservation>,
    /// What the fake Jira received since the previous observation: only with a `jira`.
    #[serde(default)]
    pub requests: Option<Vec<JiraRequest>>,
    /// The organisation's record server's observed tables: only once a `recordServer` started.
    #[serde(default)]
    pub record: Option<BTreeMap<String, TableDelta>>,
    /// What the stub forge was asked since the previous observation: only with a `forge`.
    #[serde(default)]
    pub forge: Option<Vec<ForgeCall>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TableDelta {
    pub added: Vec<Row>,
    pub changed: Vec<Change>,
    pub removed: Vec<Row>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    pub before: Row,
    pub after: Row,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Push {
    pub channel: String,
    pub payload: Value,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Call {
    pub method: String,
    pub args: Value,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProcessObservation {
    /// `claude#1`: the n-th process of its kind.
    pub name: String,
    /// The run that was running when it was first seen.
    pub run: Option<String>,
    pub argv: Vec<String>,
    /// What EO set or changed against the harness's own environment.
    pub env: BTreeMap<String, String>,
    pub cwd: String,
    /// What it read and wrote since the previous observation.
    pub lines: Vec<Value>,
    pub alive: bool,
    /// `idle`, `waiting`, `busy`, `starting`, `gone` or `orphaned`.
    pub state: String,
}
