//! Kills a whole process tree by its process group: `killTree.ts`, ported.
//!
//! Killing the direct child is not enough: check commands are run through a shell, so
//! `pnpm test` is a shell whose grandchildren do the work. Each caller spawns its child into a
//! process group of its own (Node's `detached`, [`crate::sys::detach`]) so that the negative pid
//! below reaches the whole tree.
//!
//! An agent's process is not one of them: what an agent starts is free to leave any group with
//! `setsid`, so [`crate::tree`] contains or finds its tree another way (EO-494).

/// SIGKILL to `pid`'s process group, or to `pid` alone where it leads none; on Windows,
/// `taskkill /pid <pid> /T /F`, started and not waited for, found on PATH as the TypeScript finds
/// it.
pub fn kill_tree(pid: u32) {
    #[cfg(windows)]
    {
        let mut command = std::process::Command::new("taskkill");
        command
            .args(["/pid", &pid.to_string(), "/T", "/F"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        crate::sys::hide_window_std(&mut command);
        // Not waited for, and a failure to start is nothing to report.
        let _ = command.spawn();
    }
    #[cfg(not(windows))]
    {
        // Negative pid: the process group the child was started into.
        if crate::sys::kill_group(i64::from(pid)).is_err() {
            // Already gone, or no group of its own.
            let _ = crate::sys::signal(i64::from(pid), crate::Signal::Kill);
        }
    }
}
