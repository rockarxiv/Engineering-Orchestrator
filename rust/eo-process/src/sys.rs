//! The operating-system calls std does not offer, and nothing else: signalling a pid std did not
//! spawn (`process.kill(pid, sig)`), asking whether a path can be executed as `spawn` would
//! (`accessSync(path, X_OK)`), starting a child in a session of its own (Node's `detached`), the
//! machine's memory (`os.totalmem()`), the operating system's random bytes (`crypto.randomBytes`),
//! and errno's name as Node gives it (`error.code`).
//!
//! Declared by hand, as `rust/eo-mcp-supervisor` declares the same calls, so the crate carries no
//! binding crate for a handful of functions.

use std::io;

/// `process.kill(pid, 0)` not throwing, or throwing `EPERM`: there is a process behind the pid.
pub fn alive(pid: i64) -> bool {
    imp::alive(pid)
}

/// `process.kill(pid, "SIGTERM" | "SIGKILL")`. On Windows, as Node does it there, either is
/// `TerminateProcess` with exit code 1.
pub fn signal(pid: i64, signal: crate::Signal) -> io::Result<()> {
    imp::signal(pid, signal)
}

/// `process.kill(-pgid, "SIGKILL")`: every process in a process group. POSIX only.
#[cfg(unix)]
pub fn kill_group(pgid: i64) -> io::Result<()> {
    imp::signal(-pgid, crate::Signal::Kill)
}

/// `accessSync(path, constants.X_OK)` succeeding. On Windows, as libuv's `access` does it there,
/// only that the file is there.
pub fn executable(path: &std::path::Path) -> bool {
    imp::executable(path)
}

/// `accessSync(path, constants.W_OK)` succeeding.
pub fn writable(path: &std::path::Path) -> bool {
    imp::writable(path)
}

/// `os.totalmem()`, in bytes; 0 where it cannot be read.
pub fn total_memory() -> u64 {
    imp::total_memory()
}

/// Makes `command` start in a session of its own, as Node's `detached: true` does on POSIX
/// (`setsid(2)` in the child before it execs). A no-op elsewhere: Windows' `detached` is a
/// creation flag, set where it is wanted.
pub fn detach(command: &mut tokio::process::Command) {
    imp::detach(command);
}

/// `crypto.randomBytes(buffer.length)`: the operating system's own random bytes — `getrandom(2)`
/// on Linux, `arc4random_buf(3)` on macOS, `RtlGenRandom` on Windows — never a seeded generator.
pub fn random_bytes(buffer: &mut [u8]) -> io::Result<()> {
    imp::random_bytes(buffer)
}

/// `windowsHide: true` on Windows: no console window for the child. A no-op elsewhere.
pub fn hide_window(command: &mut tokio::process::Command) {
    imp::hide_window(command);
}

/// The same, for a command run synchronously.
pub fn hide_window_std(command: &mut std::process::Command) {
    imp::hide_window_std(command);
}

/// `error.code` as Node names it — `EACCES`, `EEXIST`, `ESRCH` — or, for an error without one,
/// what the error says.
pub fn error_code(error: &io::Error) -> String {
    error
        .raw_os_error()
        .and_then(errno_name)
        .map_or_else(|| error.to_string(), str::to_string)
}

/// errno's name, as libuv's `uv_err_name` gives it, for the values a file or a signal can fail
/// with. Linux's numbering: the only system whose cgroups these name.
#[cfg(target_os = "linux")]
fn errno_name(errno: i32) -> Option<&'static str> {
    Some(match errno {
        1 => "EPERM",
        2 => "ENOENT",
        3 => "ESRCH",
        4 => "EINTR",
        5 => "EIO",
        6 => "ENXIO",
        7 => "E2BIG",
        8 => "ENOEXEC",
        9 => "EBADF",
        10 => "ECHILD",
        11 => "EAGAIN",
        12 => "ENOMEM",
        13 => "EACCES",
        14 => "EFAULT",
        16 => "EBUSY",
        17 => "EEXIST",
        18 => "EXDEV",
        19 => "ENODEV",
        20 => "ENOTDIR",
        21 => "EISDIR",
        22 => "EINVAL",
        23 => "ENFILE",
        24 => "EMFILE",
        25 => "ENOTTY",
        26 => "ETXTBSY",
        27 => "EFBIG",
        28 => "ENOSPC",
        29 => "ESPIPE",
        30 => "EROFS",
        31 => "EMLINK",
        32 => "EPIPE",
        36 => "ENAMETOOLONG",
        38 => "ENOSYS",
        39 => "ENOTEMPTY",
        40 => "ELOOP",
        95 => "ENOTSUP",
        110 => "ETIMEDOUT",
        125 => "ECANCELED",
        _ => return None,
    })
}

#[cfg(not(target_os = "linux"))]
fn errno_name(_errno: i32) -> Option<&'static str> {
    None
}

#[cfg(unix)]
mod imp {
    use crate::Signal;
    use std::ffi::CString;
    use std::io;
    use std::os::raw::{c_char, c_int};
    use std::os::unix::ffi::OsStrExt;

    // SAFETY: kill(2), access(2) and setsid(2) as POSIX declares them; `pid_t` is `i32` on Linux
    // and macOS.
    unsafe extern "C" {
        /// Integers in and out: nothing of this process's memory is read or written.
        safe fn kill(pid: i32, sig: c_int) -> c_int;
        fn access(path: *const c_char, mode: c_int) -> c_int;
        /// No arguments; it changes only the calling process's session.
        safe fn setsid() -> i32;
    }

    #[cfg(target_os = "linux")]
    // SAFETY: getrandom(2) as glibc and musl declare it.
    unsafe extern "C" {
        fn getrandom(buffer: *mut u8, length: usize, flags: u32) -> isize;
    }

    #[cfg(not(target_os = "linux"))]
    // SAFETY: arc4random_buf(3) as macOS's libc declares it.
    unsafe extern "C" {
        fn arc4random_buf(buffer: *mut u8, length: usize);
    }

    #[cfg(target_os = "linux")]
    pub fn random_bytes(buffer: &mut [u8]) -> io::Result<()> {
        const EINTR: i32 = 4;
        let mut filled = 0;
        while filled < buffer.len() {
            let rest = &mut buffer[filled..];
            // SAFETY: `rest` is writable for `rest.len()` bytes, which is all getrandom writes.
            let got = unsafe { getrandom(rest.as_mut_ptr(), rest.len(), 0) };
            if got < 0 {
                let error = io::Error::last_os_error();
                if error.raw_os_error() == Some(EINTR) {
                    continue;
                }
                return Err(error);
            }
            filled += got.unsigned_abs();
        }
        Ok(())
    }

    #[cfg(not(target_os = "linux"))]
    pub fn random_bytes(buffer: &mut [u8]) -> io::Result<()> {
        // SAFETY: `buffer` is writable for `buffer.len()` bytes; arc4random_buf cannot fail.
        unsafe { arc4random_buf(buffer.as_mut_ptr(), buffer.len()) };
        Ok(())
    }

    const SIGTERM: c_int = 15;
    const SIGKILL: c_int = 9;
    const X_OK: c_int = 1;
    const W_OK: c_int = 2;
    const EPERM: i32 = 1;
    const ESRCH: i32 = 3;

    fn raw(pid: i64, sig: c_int) -> io::Result<()> {
        let Ok(pid) = i32::try_from(pid) else {
            return Err(io::Error::from_raw_os_error(ESRCH));
        };
        if kill(pid, sig) == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    pub fn alive(pid: i64) -> bool {
        match raw(pid, 0) {
            Ok(()) => true,
            Err(error) => error.raw_os_error() == Some(EPERM),
        }
    }

    pub fn signal(pid: i64, signal: Signal) -> io::Result<()> {
        raw(
            pid,
            match signal {
                Signal::Term => SIGTERM,
                Signal::Kill => SIGKILL,
            },
        )
    }

    fn accessible(path: &std::path::Path, mode: c_int) -> bool {
        let Ok(path) = CString::new(path.as_os_str().as_bytes()) else {
            return false;
        };
        // SAFETY: `path` is NUL-terminated and outlives the call, which is all access(2) reads.
        unsafe { access(path.as_ptr(), mode) == 0 }
    }

    pub fn executable(path: &std::path::Path) -> bool {
        accessible(path, X_OK)
    }

    pub fn writable(path: &std::path::Path) -> bool {
        accessible(path, W_OK)
    }

    pub fn detach(command: &mut tokio::process::Command) {
        // SAFETY: the closure runs in the child between fork and exec, and calls only setsid(2),
        // which is async-signal-safe and touches no memory of the parent's.
        unsafe {
            command.pre_exec(|| {
                if setsid() == -1 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }

    pub fn hide_window(_command: &mut tokio::process::Command) {}

    pub fn hide_window_std(_command: &mut std::process::Command) {}

    #[cfg(target_os = "linux")]
    pub fn total_memory() -> u64 {
        // What libuv's uv_get_total_memory reads: MemTotal, in kB.
        let Ok(text) = std::fs::read_to_string("/proc/meminfo") else {
            return 0;
        };
        text.lines()
            .find_map(|line| line.strip_prefix("MemTotal:"))
            .and_then(|rest| {
                rest.trim()
                    .trim_end_matches("kB")
                    .trim()
                    .parse::<u64>()
                    .ok()
            })
            .map_or(0, |kb| kb.saturating_mul(1024))
    }

    #[cfg(target_os = "macos")]
    pub fn total_memory() -> u64 {
        // SAFETY: sysctlbyname(3) as Darwin declares it.
        unsafe extern "C" {
            fn sysctlbyname(
                name: *const c_char,
                old: *mut std::ffi::c_void,
                old_length: *mut usize,
                new: *mut std::ffi::c_void,
                new_length: usize,
            ) -> c_int;
        }
        let mut memory: u64 = 0;
        let mut length = std::mem::size_of::<u64>();
        // SAFETY: the name is a NUL-terminated literal; `memory` is a u64 that `hw.memsize`
        // fills, `length` says so, and both live for the call. Nothing is written.
        let status = unsafe {
            sysctlbyname(
                c"hw.memsize".as_ptr(),
                (&raw mut memory).cast(),
                &raw mut length,
                std::ptr::null_mut(),
                0,
            )
        };
        if status == 0 { memory } else { 0 }
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    pub fn total_memory() -> u64 {
        0
    }
}

#[cfg(windows)]
mod imp {
    use crate::Signal;
    use std::ffi::c_void;
    use std::io;
    use std::os::windows::process::CommandExt;

    type Handle = *mut c_void;

    const PROCESS_TERMINATE: u32 = 0x0001;
    const PROCESS_QUERY_INFORMATION: u32 = 0x0400;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const STILL_ACTIVE: u32 = 259;
    const ERROR_ACCESS_DENIED: i32 = 5;
    const ERROR_INVALID_PARAMETER: i32 = 87;
    /// `windowsHide`: no console window at all.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    #[repr(C)]
    struct MemoryStatusEx {
        length: u32,
        memory_load: u32,
        total_physical: u64,
        available_physical: u64,
        total_page_file: u64,
        available_page_file: u64,
        total_virtual: u64,
        available_virtual: u64,
        available_extended_virtual: u64,
    }

    // SAFETY: the kernel32 functions below, declared as the Windows SDK declares them.
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> Handle;
        fn TerminateProcess(handle: Handle, code: u32) -> i32;
        fn GetExitCodeProcess(handle: Handle, code: *mut u32) -> i32;
        fn CloseHandle(handle: Handle) -> i32;
        fn GlobalMemoryStatusEx(status: *mut MemoryStatusEx) -> i32;
    }

    // SAFETY: RtlGenRandom, exported by advapi32 as SystemFunction036, as the Windows SDK
    // declares it.
    #[link(name = "advapi32")]
    unsafe extern "system" {
        #[link_name = "SystemFunction036"]
        fn RtlGenRandom(buffer: *mut u8, length: u32) -> u8;
    }

    pub fn random_bytes(buffer: &mut [u8]) -> io::Result<()> {
        for chunk in buffer.chunks_mut(u32::MAX as usize) {
            let length = u32::try_from(chunk.len()).unwrap_or(u32::MAX);
            // SAFETY: `chunk` is writable for `length` bytes, which is all RtlGenRandom writes.
            if unsafe { RtlGenRandom(chunk.as_mut_ptr(), length) } == 0 {
                return Err(io::Error::other("RtlGenRandom failed"));
            }
        }
        Ok(())
    }

    /// Opens `pid` as libuv's `uv_kill` does, runs `act` on it, and closes it; the error the
    /// open failed with otherwise.
    fn with_process<T>(pid: i64, act: impl FnOnce(Handle) -> T) -> Result<T, i32> {
        let Ok(pid) = u32::try_from(pid) else {
            return Err(ERROR_INVALID_PARAMETER);
        };
        // SAFETY: plain values in; the handle answered is closed below and nowhere else.
        let handle = unsafe {
            OpenProcess(
                PROCESS_TERMINATE | PROCESS_QUERY_INFORMATION | SYNCHRONIZE,
                0,
                pid,
            )
        };
        if handle.is_null() {
            return Err(io::Error::last_os_error().raw_os_error().unwrap_or(0));
        }
        let answer = act(handle);
        // SAFETY: `handle` was opened above and is closed once.
        unsafe {
            CloseHandle(handle);
        }
        Ok(answer)
    }

    pub fn alive(pid: i64) -> bool {
        match with_process(pid, |handle| {
            let mut status = 0u32;
            // SAFETY: `handle` is open for the call, and `status` is a u32 it writes.
            if unsafe { GetExitCodeProcess(handle, &raw mut status) } == 0 {
                return io::Error::last_os_error().raw_os_error() == Some(ERROR_ACCESS_DENIED);
            }
            status == STILL_ACTIVE
        }) {
            Ok(alive) => alive,
            Err(code) => code == ERROR_ACCESS_DENIED,
        }
    }

    pub fn signal(pid: i64, _signal: Signal) -> io::Result<()> {
        match with_process(pid, |handle| {
            // SAFETY: `handle` is open for the call, with PROCESS_TERMINATE.
            unsafe { TerminateProcess(handle, 1) }
        }) {
            Ok(0) => Err(io::Error::last_os_error()),
            Ok(_) => Ok(()),
            Err(code) => Err(io::Error::from_raw_os_error(code)),
        }
    }

    pub fn executable(path: &std::path::Path) -> bool {
        path.exists()
    }

    pub fn writable(path: &std::path::Path) -> bool {
        std::fs::metadata(path).is_ok_and(|metadata| !metadata.permissions().readonly())
    }

    pub fn detach(_command: &mut tokio::process::Command) {}

    pub fn hide_window(command: &mut tokio::process::Command) {
        command.creation_flags(CREATE_NO_WINDOW);
    }

    pub fn hide_window_std(command: &mut std::process::Command) {
        command.creation_flags(CREATE_NO_WINDOW);
    }

    pub fn total_memory() -> u64 {
        let mut status = MemoryStatusEx {
            length: u32::try_from(std::mem::size_of::<MemoryStatusEx>()).unwrap_or(0),
            memory_load: 0,
            total_physical: 0,
            available_physical: 0,
            total_page_file: 0,
            available_page_file: 0,
            total_virtual: 0,
            available_virtual: 0,
            available_extended_virtual: 0,
        };
        // SAFETY: `status` is the struct the call fills, its `length` set as the call requires,
        // and it lives for the call.
        if unsafe { GlobalMemoryStatusEx(&raw mut status) } != 0 {
            status.total_physical
        } else {
            0
        }
    }
}

#[cfg(test)]
mod random_tests {
    #[test]
    fn random_bytes_fill_the_buffer_differently_each_time() {
        let mut first = [0_u8; 32];
        let mut second = [0_u8; 32];
        assert!(super::random_bytes(&mut first).is_ok());
        assert!(super::random_bytes(&mut second).is_ok());
        assert_ne!(first, second);
        assert_ne!(first, [0_u8; 32]);
    }
}
