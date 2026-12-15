//! `apps/desktop/src/main/mcp/superviseStdioServer.mjs`, ported (EO-151): the process EO puts
//! between a backend CLI and a stdio MCP server it delivers, whose only job is to outlive
//! nothing.
//!
//! Both backends launch it the same way — `eo-mcp-supervisor <command> <args…>` where the file
//! was `node superviseStdioServer.mjs <command> <args…>` — so it is held to that file, not to a
//! description of it: the same arguments, the same environment handed on with the same mark,
//! the server's stdout and stderr inherited and its stdin relayed byte for byte, the same signal
//! that ends it (EOF on stdin, the parent's pid as the fallback), the same tree ended the same way
//! (a cgroup of its own where Linux allows one, parentage and the mark elsewhere, a detached
//! holder on Windows), and the same words on stderr and exit codes. `superviseStdioServerRust.test.ts`
//! drives both through the same scenarios and requires the same bytes.
//!
//! What a Node runtime does for the file and this binary has to do for itself — Node's own
//! wording of a spawn that failed, `Number()` of a variable — is in `js.rs`.

mod js;
#[cfg(unix)]
mod posix;
mod relay;
#[cfg(any(unix, test))]
mod tree;
#[cfg(windows)]
mod windows;
#[cfg(any(windows, test))]
mod wintree;

use std::ffi::OsString;
use std::io::Write;

/// The variable the server's tree carries, where it cannot be contained.
pub const MARK_VARIABLE: &str = "EO_SUPERVISED_SERVER";

/// How often to ask whether the process that started this one is still there.
pub const POLL_MS: u64 = 500;

/// How often the child is asked whether it has exited. Node is told at once, by SIGCHLD; a
/// binary with no event loop asks, and this is how late it can be.
pub const EXIT_POLL_MS: u64 = 25;

/// `process.stderr.write(text)`: synchronous to a pipe or a file, as Node's is.
pub fn write_stderr(text: &str) {
    let mut stderr = std::io::stderr().lock();
    let _ = stderr.write_all(text.as_bytes());
    let _ = stderr.flush();
}

/// `${process.pid}-${randomUUID()}`: what the server's tree is marked with (EO-494).
pub fn new_mark() -> String {
    format!("{}-{}", std::process::id(), js::random_uuid())
}

/// `process.ppid`: -1 where it cannot be had, as libuv answers.
fn parent_pid() -> i64 {
    #[cfg(unix)]
    {
        i64::from(std::os::unix::process::parent_id())
    }
    #[cfg(windows)]
    {
        windows::parent_pid()
    }
}

fn main() {
    // On Windows this binary is also the holder it starts (`windows::hold`); that run never
    // reaches what follows.
    #[cfg(windows)]
    windows::hold_if_asked();

    let mut argv = std::env::args_os().skip(1);
    let Some(command) = argv.next() else {
        write_stderr("eo: superviseStdioServer needs a command to run\n");
        std::process::exit(2);
    };
    let args: Vec<OsString> = argv.collect();

    // Read before anything else can change it. Once the parent dies this process is
    // re-parented — to pid 1, or on Windows to nothing at all — so the id has to be captured
    // while it still names the CLI.
    let started_by = parent_pid();

    // Already orphaned before this got going: the CLI died in the moment between spawning this
    // and this reading its own parent. Starting the server now would be starting one nobody is
    // going to stop.
    if started_by <= 1 {
        std::process::exit(0);
    }

    #[cfg(unix)]
    posix::supervise(&command, &args, started_by);
    #[cfg(windows)]
    windows::supervise(&command, &args, started_by);
}
