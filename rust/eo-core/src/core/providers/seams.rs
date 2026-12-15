//! What the provider client and the dispatch's preparation need that is not ported yet.
//!
//! Two kinds, as rust/W7D.md sets them apart:
//!
//! - **Questions a replay answers from a table**: a database function or a pack's judgement the
//!   synchronous preparation calls, asked through [`Unported`] by its TypeScript name ([`ask`]),
//!   as S1–S3's ports ask theirs.
//! - **Seams in live runs**: what the client must answer while a turn is running — the pack's
//!   broad-search nudge (KAN-126), the work fence (EO-926), Node's context for a turn, the
//!   demo provider. Each is a trait whose [`Unwired`] implementation panics with the function's
//!   name, so a scenario that reaches one fails loudly and stays listed.

use std::future::Future;
use std::pin::Pin;

use serde_json::Value;

use crate::core::store::Outcome;
use crate::core::unported::Unported;

/// A future on the core's single thread.
pub type LocalFuture<T> = Pin<Box<dyn Future<Output = T>>>;

/// An unported function's answer.
pub fn ask(unported: &dyn Unported, function: &str, args: Vec<Value>) -> Outcome<Value> {
    unported.call(function, args)
}

/// `repositorySearchNudge` (KAN-126): the pack's judgement about a broad search, which an
/// adapter only delivers. Asked with the turn's repository server (`repositoryMcp`, its `knows`
/// a flag here), the tool call, the checkout, and the backend that spells the repository's tools
/// (`claude` or `codex`, EO-198; [`qualify`] spells them): the interception, `null` for none, or
/// what it threw. Asynchronous, as the TypeScript's is: the last thing it does is ask the index.
pub trait SearchNudge {
    fn nudge(
        &self,
        server: &Value,
        tool: &str,
        input: &Value,
        root: &str,
        spelling: &str,
    ) -> LocalFuture<Result<Value, String>>;
}

/// A tool on the repository server `server` in the backend's own spelling (EO-198): Codex's
/// `repo/x`, Claude's `mcp__repo__x`.
pub fn qualify(server: &str, spelling: &str, tool: &str) -> String {
    if spelling == "codex" {
        format!("{server}/{tool}")
    } else {
        format!("mcp__{server}__{tool}")
    }
}

/// `callFence.ts`'s `fencedCall` (EO-926): the fence's refusal of a call, or `None`; `Err` when
/// the fence could not decide.
pub trait Fence {
    fn fenced_call(
        &self,
        tool: &str,
        input: &Value,
        fence: &Value,
        cwd: Option<&str>,
    ) -> LocalFuture<Result<Option<Value>, String>>;
}

/// PROTOCOL.md's `node`: the environment, `execPath`, working directory, home, search PATH
/// (EO-906) and chosen `eo`/supervisor binaries a turn reads at the moment it is built.
pub trait NodeContext {
    fn node(&self) -> Value;
}

/// What the live seams are, until each is ported: a panic with the function's name.
pub struct Unwired;

impl SearchNudge for Unwired {
    fn nudge(
        &self,
        _: &Value,
        _: &str,
        _: &Value,
        _: &str,
        _: &str,
    ) -> LocalFuture<Result<Value, String>> {
        panic!("repositorySearchNudge is not wired in Rust yet (rust/W7D.md S4)")
    }
}

impl Fence for Unwired {
    fn fenced_call(
        &self,
        _: &str,
        _: &Value,
        _: &Value,
        _: Option<&str>,
    ) -> LocalFuture<Result<Option<Value>, String>> {
        panic!("fencedCall is not wired in Rust yet (rust/W7D.md S4)")
    }
}

impl NodeContext for Unwired {
    fn node(&self) -> Value {
        panic!("nodeContext is not wired in Rust yet (rust/W7D.md S4)")
    }
}

impl Unported for Unwired {
    fn call(&self, function: &str, _: Vec<Value>) -> Outcome<Value> {
        panic!("{function} is not wired in Rust yet (rust/W7D.md S4)")
    }
}
