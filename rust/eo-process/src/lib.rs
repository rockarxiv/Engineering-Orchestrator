//! `apps/desktop/src/main/process/**`, ported: an agent's process and everything it started,
//! found and ended together (EO-494); one process ended and waited for (EO-493); a run's tree in
//! a systemd scope of its own (EO-738); the cgroup an agent starts inside where Linux allows one;
//! and the smaller helpers beside them — a tree killed by its process group, a check command run
//! to a timeout, the login shell's PATH (EO-655) and Windows' own programs by their System32
//! paths.
//!
//! Module for module:
//!
//! | TypeScript                  | here               |
//! |-----------------------------|--------------------|
//! | `endProcess.ts`             | [`end_process`]    |
//! | `processTree.ts`            | [`table`], [`tree`] |
//! | `cgroupContainment.ts`      | [`cgroup`]         |
//! | `runScope.ts`               | [`run_scope`]      |
//! | `killTree.ts`               | [`kill_tree`]      |
//! | `runModule.ts`'s `spawn`    | [`pipes`]          |
//! | `runCommand.ts`             | [`run_command`]    |
//! | `searchPath.ts`             | [`search_path`]    |
//! | `systemTar.ts`              | [`system_exe`]     |
//!
//! The API is async on tokio and works on either runtime flavour: what a tree keeps (who its
//! descendants are, whether it is still being polled) is its own and behind its own locks, never
//! held across an `.await`, so the single-threaded core actor (rust/CORE.md, rule 3) can hold
//! trees and end them from its `LocalSet` as the multi-threaded runtime can. Nothing blocks a
//! runtime thread for longer than the TypeScript blocked Node's event loop: the process table is
//! read on the blocking pool; the systemd probe, which the TypeScript runs with `execFileSync`,
//! is synchronous here too, once per process.
//!
//! What a person or an agent can see is worded as the TypeScript words it, byte for byte: every
//! `[eo] …` line the TypeScript writes with `console.warn` goes through [`warn::warn`], and every
//! reason a run scope or a containment gives is the same sentence. Where the TypeScript appends a
//! Node error object to such a line, the line here carries what that error would print first —
//! `ENOENT`, `spawnSync … ETIMEDOUT`, `Command failed: …` — and nothing of Node's stack.
//!
//! `apps/desktop/src/main/process/processRust.test.ts` holds this crate to the TypeScript by
//! running both against identical real process trees (the `eo-process-cli` binary, `cli`
//! feature).

pub mod cgroup;
pub mod end_process;
pub mod kill_tree;
pub mod pipes;
pub mod platform;
pub mod run_command;
pub mod run_scope;
pub mod search_path;
pub mod sys;
pub mod system_exe;
pub mod table;
pub mod tree;
pub mod warn;

pub use cgroup::{ContainedLaunch, Containment, contain, contained_launch, containment_available};
pub use end_process::{
    ChildProcess, END_PROCESS_GRACE_MS, EndableProcess, ExitStatus, Signal, end_process,
};
pub use pipes::{Pipe, PipedChild, PipedCommand, spawn_with_pipes};
pub use platform::Platform;
pub use run_scope::{RunProcessScope, RunScopes, launch_tree};
pub use table::{ProcessRow, ProcessTable, read_process_table, read_process_table_sync};
pub use tree::{
    ExitBackstop, ProcessTree, ProcessTreeOptions, TREE_MARKER_VARIABLE, end_all_process_trees,
    kill_all_process_trees_sync, live_process_trees,
};

/// An environment a child is started with, as a caller hands it over (`NodeJS.ProcessEnv`).
pub type Env = std::collections::HashMap<std::ffi::OsString, std::ffi::OsString>;

/// `(env ?? process.env)[name]`, as text.
pub(crate) fn env_var(env: Option<&Env>, name: &str) -> Option<String> {
    env_var_os(env, name).map(|value| value.to_string_lossy().into_owned())
}

/// `(env ?? process.env)[name]`.
pub(crate) fn env_var_os(env: Option<&Env>, name: &str) -> Option<std::ffi::OsString> {
    match env {
        Some(env) => env.get(std::ffi::OsStr::new(name)).cloned(),
        None => std::env::var_os(name),
    }
}

/// `path.posix.join`: joined with `/`, `.` and `..` resolved, a trailing `/` kept. Public for
/// the core's MCP clients (rust/W8.md LF-1), which join a platform's paths on any machine.
pub fn posix_join(parts: &[&str]) -> String {
    let joined = parts
        .iter()
        .filter(|part| !part.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join("/");
    if joined.is_empty() {
        return ".".to_string();
    }
    let absolute = joined.starts_with('/');
    let trailing = joined.ends_with('/');
    let mut segments: Vec<&str> = Vec::new();
    for segment in joined.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                if segments.last().is_some_and(|last| *last != "..") {
                    segments.pop();
                } else if !absolute {
                    segments.push(segment);
                }
            }
            _ => segments.push(segment),
        }
    }
    let mut out = String::new();
    if absolute {
        out.push('/');
    }
    out.push_str(&segments.join("/"));
    if out.is_empty() {
        out.push('.');
    }
    if trailing && !out.ends_with('/') {
        out.push('/');
    }
    out
}
