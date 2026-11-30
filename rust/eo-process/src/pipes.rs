//! A child started with descriptors beyond the standard three, as Node's
//! `spawn(command, args, { stdio: ["pipe", "pipe", "pipe", "pipe", …], env, cwd, detached, windowsHide })`
//! starts one: the module host (`modules/runModule.ts`), whose transcript is fd 3, result fd 4,
//! and the parent's answers fds 5 and 6.
//!
//! On POSIX every descriptor is what libuv makes for a `"pipe"`: one end of a connected
//! `AF_UNIX`/`SOCK_STREAM` socket pair (`uv_socketpair`, `uv__process_init_stdio`), the child's end
//! blocking and the parent's non-blocking. The child's ends are moved onto 0, 1, 2, 3, … between
//! fork and exec, and nothing else of the parent's survives the exec (everything else here is
//! close-on-exec, as libuv's descriptors are). `detached` is `setsid(2)` in the child, Node's
//! `detached: true`, so [`crate::kill_tree::kill_tree`] reaches whatever the child starts.
//!
//! On Windows libuv hands a child descriptors past 2 through the C runtime's inheritance block
//! (`STARTUPINFO.lpReserved2`, `uv__stdio_create`), which `std::process` cannot fill. That launch
//! is not written yet, so [`spawn_with_pipes`] refuses there with [`io::ErrorKind::Unsupported`]
//! and its callers leave the work with Node.

use std::ffi::{OsStr, OsString};
use std::io;
use std::path::Path;

/// One end of a child's descriptor, the parent's: readable and writable, as a socket pair is.
#[cfg(unix)]
pub type Pipe = tokio::net::UnixStream;

/// One end of a child's descriptor: there are none on Windows, where [`spawn_with_pipes`] refuses.
#[cfg(not(unix))]
#[derive(Debug)]
pub enum Pipe {}

#[cfg(not(unix))]
impl tokio::io::AsyncRead for Pipe {
    fn poll_read(
        self: std::pin::Pin<&mut Self>,
        _cx: &mut std::task::Context<'_>,
        _buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<io::Result<()>> {
        match *self.get_mut() {}
    }
}

#[cfg(not(unix))]
impl tokio::io::AsyncWrite for Pipe {
    fn poll_write(
        self: std::pin::Pin<&mut Self>,
        _cx: &mut std::task::Context<'_>,
        _buf: &[u8],
    ) -> std::task::Poll<io::Result<usize>> {
        match *self.get_mut() {}
    }

    fn poll_flush(
        self: std::pin::Pin<&mut Self>,
        _cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<io::Result<()>> {
        match *self.get_mut() {}
    }

    fn poll_shutdown(
        self: std::pin::Pin<&mut Self>,
        _cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<io::Result<()>> {
        match *self.get_mut() {}
    }
}

/// What to start, and how.
#[derive(Debug, Clone)]
pub struct PipedCommand<'a> {
    pub program: &'a OsStr,
    pub args: &'a [OsString],
    /// The child's whole environment: Node's `env` replaces the parent's, it does not add to it.
    pub env: &'a [(OsString, OsString)],
    pub cwd: &'a Path,
    /// How many descriptors past stderr: `3` opens fds 3, 4 and 5.
    pub extra: usize,
    /// Node's `detached: true`: a session (and so a process group) of the child's own. Ignored on
    /// Windows, where Node's caller passes `false` (`detached: process.platform !== "win32"`).
    pub detached: bool,
}

/// A started child and the parent's end of each of its descriptors.
#[derive(Debug)]
pub struct PipedChild {
    pub child: tokio::process::Child,
    pub stdin: Pipe,
    pub stdout: Pipe,
    pub stderr: Pipe,
    /// fd 3 first.
    pub extra: Vec<Pipe>,
}

/// Starts `command` with stdin, stdout, stderr and `command.extra` more descriptors, each a pipe
/// to the parent (`stdio: ["pipe", …]`), its window hidden (`windowsHide: true`). Must be called
/// inside a tokio runtime, which the parent's ends are registered with.
pub fn spawn_with_pipes(command: &PipedCommand<'_>) -> io::Result<PipedChild> {
    imp::spawn_with_pipes(command)
}

#[cfg(unix)]
mod imp {
    use super::{PipedChild, PipedCommand};
    use std::io;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
    use std::os::unix::net::UnixStream;
    use std::process::Stdio;

    // SAFETY: fcntl(2) with an integer argument, dup2(2) and setsid(2) as POSIX declares them.
    unsafe extern "C" {
        /// Integers in and out (`F_DUPFD_CLOEXEC` takes the lowest number to use).
        safe fn fcntl(fd: i32, command: i32, arg: i32) -> i32;
        /// Integers in and out; async-signal-safe, so callable between fork and exec.
        safe fn dup2(from: i32, to: i32) -> i32;
        /// No arguments; it changes only the calling process's session.
        safe fn setsid() -> i32;
    }

    #[cfg(target_os = "linux")]
    const F_DUPFD_CLOEXEC: i32 = 1030;
    #[cfg(not(target_os = "linux"))]
    const F_DUPFD_CLOEXEC: i32 = 67;

    /// A close-on-exec copy of `fd` numbered `at_least` or above.
    fn moved_above(fd: &OwnedFd, at_least: i32) -> io::Result<OwnedFd> {
        let copy = fcntl(fd.as_raw_fd(), F_DUPFD_CLOEXEC, at_least);
        if copy == -1 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `copy` is a descriptor fcntl just opened for this process, owned by nobody else.
        Ok(unsafe { OwnedFd::from_raw_fd(copy) })
    }

    pub fn spawn_with_pipes(command: &PipedCommand<'_>) -> io::Result<PipedChild> {
        let count = 3 + command.extra;
        let first_free = i32::try_from(count)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "too many descriptors"))?;
        let mut parents = Vec::with_capacity(count);
        let mut children: Vec<OwnedFd> = Vec::with_capacity(count);
        for _ in 0..count {
            // Close-on-exec on both ends, as std makes every socket.
            let (parent, child) = UnixStream::pair()?;
            parents.push(parent);
            // Numbered past every descriptor the child is given, so moving one onto its number
            // never closes another still to be moved.
            children.push(moved_above(&OwnedFd::from(child), first_free)?);
        }

        let mut spawning = tokio::process::Command::new(command.program);
        spawning
            .args(command.args)
            .env_clear()
            .envs(command.env.iter().map(|(name, value)| (name, value)))
            .current_dir(command.cwd)
            .kill_on_drop(false);
        let mut standard = children.drain(..3);
        let (Some(stdin), Some(stdout), Some(stderr)) =
            (standard.next(), standard.next(), standard.next())
        else {
            return Err(io::Error::other("the standard descriptors were not made"));
        };
        drop(standard);
        spawning
            .stdin(Stdio::from(stdin))
            .stdout(Stdio::from(stdout))
            .stderr(Stdio::from(stderr));
        let moves: Vec<(RawFd, RawFd)> = children
            .iter()
            .enumerate()
            .map(|(index, fd)| (fd.as_raw_fd(), 3 + index as RawFd))
            .collect();
        let detached = command.detached;
        // SAFETY: the closure runs in the child between fork and exec. It calls only dup2(2) and
        // setsid(2), both async-signal-safe, on integers it owns; it allocates nothing and
        // touches no memory of the parent's but the `moves` captured before the fork.
        unsafe {
            spawning.pre_exec(move || {
                for &(from, to) in &moves {
                    if dup2(from, to) == -1 {
                        return Err(io::Error::last_os_error());
                    }
                }
                if detached && setsid() == -1 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let child = spawning.spawn()?;
        // The child's ends close here, in the parent: its own copies are what keep them open.
        drop(children);

        let mut ends = Vec::with_capacity(count);
        for parent in parents {
            parent.set_nonblocking(true)?;
            ends.push(tokio::net::UnixStream::from_std(parent)?);
        }
        let mut ends = ends.into_iter();
        let (Some(stdin), Some(stdout), Some(stderr)) = (ends.next(), ends.next(), ends.next())
        else {
            return Err(io::Error::other("the standard descriptors were not made"));
        };
        Ok(PipedChild {
            child,
            stdin,
            stdout,
            stderr,
            extra: ends.collect(),
        })
    }
}

#[cfg(not(unix))]
mod imp {
    use super::{PipedChild, PipedCommand};
    use std::io;

    pub fn spawn_with_pipes(command: &PipedCommand<'_>) -> io::Result<PipedChild> {
        let _ = command;
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "a child with descriptors past stderr cannot be started from Rust on Windows yet",
        ))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn sh(script: &str, extra: usize, detached: bool) -> io::Result<PipedChild> {
        let args = [OsString::from("-c"), OsString::from(script)];
        let env = [(OsString::from("ONLY"), OsString::from("this"))];
        spawn_with_pipes(&PipedCommand {
            program: OsStr::new("/bin/sh"),
            args: &args,
            env: &env,
            cwd: Path::new("/"),
            extra,
            detached,
        })
    }

    async fn all(pipe: &mut Pipe) -> String {
        let mut text = String::new();
        let _ = pipe.read_to_string(&mut text).await;
        text
    }

    #[tokio::test]
    async fn the_child_has_every_descriptor_asked_for_and_only_its_own_environment() {
        let started = sh(
            "read line; echo \"out $line\"; echo err >&2; echo three >&3; echo four >&4; \
             read five <&5; echo \"$five\" >&3; echo \"env $(env | grep -c .) $ONLY $PWD\"",
            3,
            false,
        );
        assert!(started.is_ok(), "sh did not start");
        let Ok(mut spawned) = started else { return };
        assert_eq!(spawned.extra.len(), 3);
        let _ = spawned.stdin.write_all(b"in\n").await;
        let _ = spawned.stdin.shutdown().await;
        let _ = spawned.extra[2].write_all(b"five\n").await;
        let out = all(&mut spawned.stdout).await;
        let err = all(&mut spawned.stderr).await;
        let three = all(&mut spawned.extra[0]).await;
        let four = all(&mut spawned.extra[1]).await;
        let status = spawned
            .child
            .wait()
            .await
            .ok()
            .and_then(|status| status.code());
        assert_eq!(status, Some(0));
        assert_eq!(err, "err\n");
        assert_eq!(three, "three\nfive\n");
        assert_eq!(four, "four\n");
        // sh adds PWD, SHLVL and `_` to what it was given; nothing of the parent's arrives.
        assert!(out.starts_with("out in\nenv "), "{out}");
        assert!(out.ends_with(" this /\n"), "{out}");
        let count: usize = out
            .trim_end()
            .rsplit(' ')
            .nth(2)
            .and_then(|n| n.parse().ok())
            .unwrap_or(99);
        assert!(count <= 4, "{out}");
    }

    #[tokio::test]
    async fn a_detached_child_leads_a_process_group_of_its_own() {
        let started = sh("ps -o pgid= -p $$ >&3", 1, true);
        assert!(started.is_ok(), "sh did not start");
        let Ok(mut spawned) = started else { return };
        let pid = spawned.child.id().unwrap_or_default();
        let pgid = all(&mut spawned.extra[0]).await;
        let _ = spawned.child.wait().await;
        assert_eq!(pgid.trim(), pid.to_string());
    }

    #[tokio::test]
    async fn descriptors_past_those_asked_for_are_closed_in_the_child() {
        let started = sh(
            "if (echo x >&5) 2>/dev/null; then echo open; else echo closed; fi",
            2,
            false,
        );
        assert!(started.is_ok(), "sh did not start");
        let Ok(mut spawned) = started else { return };
        assert_eq!(all(&mut spawned.stdout).await, "closed\n");
        let _ = spawned.child.wait().await;
    }

    #[tokio::test]
    async fn a_program_that_is_not_there_is_an_error() {
        let args: [OsString; 0] = [];
        let started = spawn_with_pipes(&PipedCommand {
            program: OsStr::new("/no/such/program"),
            args: &args,
            env: &[],
            cwd: Path::new("/"),
            extra: 4,
            detached: true,
        });
        assert_eq!(
            started.map(|_| ()).map_err(|error| error.kind()),
            Err(io::ErrorKind::NotFound)
        );
    }
}
