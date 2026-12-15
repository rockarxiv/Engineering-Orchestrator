//! [`super::spawn_with_pipes`] on Windows, as libuv's `uv_spawn` starts a child for Node's
//! `stdio: ["pipe", …]` (`src/win/process.c`, `src/win/process-stdio.c`, `src/win/pipe.c`).
//!
//! Each descriptor is a named pipe of its own, `\\.\pipe\eo\<uuid>-<pid>`, made as libuv's
//! `uv__create_pipe_pair` makes one for a `"pipe"` (Node's `process_wrap` asks for
//! `UV_CREATE_PIPE | UV_READABLE_PIPE | UV_WRITABLE_PIPE` whatever the direction): the parent's
//! end the server, duplex and overlapped, one instance only and the first of its name, with
//! `WRITE_DAC`, 64 KiB each way, registered with tokio; the child's end opened on it with
//! `GENERIC_READ | GENERIC_WRITE | WRITE_DAC`, not overlapped, as a child's C runtime expects.
//! The child's ends go to it through the C runtime's inheritance block
//! ([`super::launch::crt_inheritance_block`], `STARTUPINFOW.lpReserved2`), so a Node child sees
//! them as fds 0 to n, and stdin, stdout and stderr are also its standard handles. Where libuv
//! lets the child inherit every inheritable handle of the parent's, here it inherits exactly
//! these (`PROC_THREAD_ATTRIBUTE_HANDLE_LIST`), and they are inheritable only from just before
//! `CreateProcessW` until it returns. A `std::process::Command` spawned on another thread in that
//! window, which passes no such list, could still inherit one (the race std's own
//! `CREATE_PROCESS_LOCK` guards its handles against, which this cannot take); it would hold that
//! pipe open until it exits.
//!
//! The child's window is hidden as `windowsHide: true` hides it (`CREATE_NO_WINDOW`, `SW_HIDE`),
//! and `detached` is libuv's `DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP`. libuv also puts a
//! child that is not detached into a job object that ends it when the parent exits; this does
//! not (neither does `std::process`), so a module host outlives the core only until the core's
//! own exit backstop ends its tree.

use super::launch;
use super::{PipedChild, PipedCommand};
use std::ffi::{OsStr, OsString};
use std::future::Future;
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::ExitStatusExt;
use std::sync::Arc;
use std::task::{Context, Poll, Waker};
use tokio::net::windows::named_pipe::{NamedPipeServer, PipeMode, ServerOptions};
use tokio::sync::watch;
use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY, GENERIC_READ, GENERIC_WRITE,
    HANDLE, HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE, SetHandleInformation, WAIT_OBJECT_0,
    WAIT_TIMEOUT,
};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::Storage::FileSystem::{CreateFileW, OPEN_EXISTING, WRITE_DAC};
use windows_sys::Win32::System::Threading::{
    CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT, CreateProcessW,
    DETACHED_PROCESS, DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT,
    GetExitCodeProcess, INFINITE, InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST,
    PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROCESS_INFORMATION, STARTF_USESHOWWINDOW,
    STARTF_USESTDHANDLES, STARTUPINFOEXW, TerminateProcess, UpdateProcThreadAttribute,
    WaitForSingleObject,
};

/// `SW_HIDE` (`Win32_UI_WindowsAndMessaging`, a feature not otherwise needed here).
const SW_HIDE: u16 = 0;

/// libuv's pipe buffers, each way.
const PIPE_BUFFER: u32 = 65536;

/// Names tried before giving up, where another pipe holds the one made up (libuv retries on
/// `ERROR_PIPE_BUSY` and `ERROR_ACCESS_DENIED`, the second being what
/// `FILE_FLAG_FIRST_PIPE_INSTANCE` answers for a name already taken).
const NAME_TRIES: usize = 8;

fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().collect()
}

fn wide_nul(text: &OsStr) -> io::Result<Vec<u16>> {
    let mut units = wide(text);
    if units.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "nul byte found in provided data",
        ));
    }
    units.push(0);
    Ok(units)
}

/// The server's connect, finished now: its client has opened it already, so `ConnectNamedPipe`
/// answers `ERROR_PIPE_CONNECTED` at once, which mio takes as connected and starts reading.
/// Without it mio never reads a pipe it registered before a client came.
fn connected_now(server: &NamedPipeServer) -> io::Result<()> {
    let connecting = server.connect();
    let mut connecting = std::pin::pin!(connecting);
    match connecting
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(connected) => connected,
        Poll::Pending => Err(io::Error::other(
            "a child's pipe did not connect to the end it was opened on",
        )),
    }
}

/// One descriptor: the parent's end, registered with tokio, and the child's, not yet inheritable.
fn pipe_pair() -> io::Result<(NamedPipeServer, OwnedHandle)> {
    let mut last = None;
    for _ in 0..NAME_TRIES {
        let name = format!(
            r"\\.\pipe\eo\{}-{}",
            uuid::Uuid::now_v7().simple(),
            std::process::id()
        );
        let created = ServerOptions::new()
            .access_inbound(true)
            .access_outbound(true)
            .first_pipe_instance(true)
            .write_dac(true)
            .max_instances(1)
            .pipe_mode(PipeMode::Byte)
            .in_buffer_size(PIPE_BUFFER)
            .out_buffer_size(PIPE_BUFFER)
            .create(&name);
        let server = match created {
            Ok(server) => server,
            Err(error)
                if error.raw_os_error() == Some(ERROR_PIPE_BUSY as i32)
                    || error.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32) =>
            {
                last = Some(error);
                continue;
            }
            Err(error) => return Err(error),
        };
        let path = wide_nul(OsStr::new(&name))?;
        let security = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: std::ptr::null_mut(),
            bInheritHandle: 0,
        };
        // SAFETY: `path` is NUL-terminated and `security` valid, both for the call; the handle
        // answered is owned below and nowhere else.
        let client = unsafe {
            CreateFileW(
                path.as_ptr(),
                GENERIC_READ | GENERIC_WRITE | WRITE_DAC,
                0,
                &raw const security,
                OPEN_EXISTING,
                0,
                std::ptr::null_mut(),
            )
        };
        if client == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `client` is a handle CreateFileW just opened, owned by nobody else.
        let client = unsafe { OwnedHandle::from_raw_handle(client) };
        connected_now(&server)?;
        return Ok((server, client));
    }
    Err(last.unwrap_or_else(|| io::Error::other("no pipe name was free")))
}

/// `PROC_THREAD_ATTRIBUTE_HANDLE_LIST` naming `handles`, deleted when dropped. The list points
/// at `handles`, which is why it holds them.
struct HandleList {
    buffer: Vec<usize>,
    handles: Box<[HANDLE]>,
}

impl HandleList {
    fn new(handles: Box<[HANDLE]>) -> io::Result<Self> {
        let mut size = 0_usize;
        // SAFETY: a null list only asks how large one with a single attribute is; it fails with
        // ERROR_INSUFFICIENT_BUFFER, as documented, and writes only `size`.
        unsafe { InitializeProcThreadAttributeList(std::ptr::null_mut(), 1, 0, &raw mut size) };
        if size == 0 {
            return Err(io::Error::last_os_error());
        }
        // Pointer-aligned, as the list is a structure of pointers.
        let mut buffer = vec![0_usize; size.div_ceil(size_of::<usize>())];
        // SAFETY: `buffer` holds at least `size` bytes, as the first call asked for.
        let initialized = unsafe {
            InitializeProcThreadAttributeList(buffer.as_mut_ptr().cast(), 1, 0, &raw mut size)
        };
        if initialized == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut list = Self { buffer, handles };
        // SAFETY: the list was initialized above; `handles` lives on the heap as long as the
        // list does, which is what UpdateProcThreadAttribute requires of the value it points at.
        let updated = unsafe {
            UpdateProcThreadAttribute(
                list.as_ptr(),
                0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                list.handles.as_ptr().cast(),
                size_of_val::<[HANDLE]>(&*list.handles),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        if updated == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(list)
    }

    fn as_ptr(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.buffer.as_mut_ptr().cast()
    }
}

impl Drop for HandleList {
    fn drop(&mut self) {
        // SAFETY: the list was initialized (`new` returns none that was not) and is deleted once.
        unsafe { DeleteProcThreadAttributeList(self.as_ptr()) };
    }
}

/// The environment's `NoDefaultCurrentDirectoryInExePath`, as `NeedCurrentDirectoryForExePathW`
/// reads it: a bare program name is looked for in the cwd unless it is set.
fn search_cwd() -> bool {
    std::env::var_os("NoDefaultCurrentDirectoryInExePath").is_none()
}

/// libuv's test of a candidate: there, and not a directory.
fn is_file(candidate: &[u16]) -> bool {
    std::fs::metadata(OsString::from_wide(candidate)).is_ok_and(|metadata| !metadata.is_dir())
}

pub fn spawn_with_pipes(command: &PipedCommand<'_>) -> io::Result<PipedChild> {
    let count = 3 + command.extra;
    // Everything the command itself can get wrong is found before any pipe is made.
    let program = wide(command.program);
    let args: Vec<Vec<u16>> = command.args.iter().map(|arg| wide(arg)).collect();
    let mut command_line = launch::command_line(&program, &args)?;
    let env: Vec<(Vec<u16>, Vec<u16>)> = command
        .env
        .iter()
        .map(|(name, value)| (wide(name), wide(value)))
        .collect();
    let environment = launch::program_environment(&env, |name| {
        std::env::var_os(name).map(|value| wide(&value))
    })?;
    let block = launch::environment_block(&environment);
    let cwd = wide_nul(command.cwd.as_os_str())?;
    let application = launch::resolve_program(
        &program,
        &cwd[..cwd.len() - 1],
        launch::find_path(&environment),
        search_cwd(),
        is_file,
    )
    .ok_or_else(|| io::Error::from_raw_os_error(ERROR_FILE_NOT_FOUND as i32))?;
    let application = wide_nul(&OsString::from_wide(&application))?;

    let mut parents = Vec::with_capacity(count);
    let mut children = Vec::with_capacity(count);
    for _ in 0..count {
        let (parent, child) = pipe_pair()?;
        parents.push(parent);
        children.push(child);
    }
    let handles: Box<[HANDLE]> = children
        .iter()
        .map(|child| child.as_raw_handle() as HANDLE)
        .collect();
    let values: Vec<u64> = handles
        .iter()
        .map(|&handle| handle as usize as u64)
        .collect();
    let mut inheritance = launch::crt_inheritance_block(&values, size_of::<HANDLE>())?;
    let reserved = u16::try_from(inheritance.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "too many descriptors"))?;

    // Inheritable from here until the children's ends close below, and inherited by this child
    // alone.
    for &handle in handles.iter() {
        // SAFETY: `handle` is one of `children`, open until they drop below.
        if unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) } == 0 {
            return Err(io::Error::last_os_error());
        }
    }
    let mut list = HandleList::new(handles)?;

    let mut startup = STARTUPINFOEXW::default();
    startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES | STARTF_USESHOWWINDOW;
    startup.StartupInfo.wShowWindow = SW_HIDE;
    startup.StartupInfo.cbReserved2 = reserved;
    startup.StartupInfo.lpReserved2 = inheritance.as_mut_ptr();
    startup.StartupInfo.hStdInput = list.handles[0];
    startup.StartupInfo.hStdOutput = list.handles[1];
    startup.StartupInfo.hStdError = list.handles[2];
    startup.lpAttributeList = list.as_ptr();

    let mut flags = CREATE_UNICODE_ENVIRONMENT | EXTENDED_STARTUPINFO_PRESENT | CREATE_NO_WINDOW;
    if command.detached {
        flags |= DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP;
    }
    let mut information = PROCESS_INFORMATION::default();
    // SAFETY: every pointer is to a NUL-terminated string, block or structure that lives past
    // the call (`command_line` writable, as CreateProcessW may write to it); `startup` is a
    // STARTUPINFOEXW, as EXTENDED_STARTUPINFO_PRESENT says, whose list and inheritance block are
    // alive; `information` is written only.
    let created = unsafe {
        CreateProcessW(
            application.as_ptr(),
            command_line.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
            flags,
            block.as_ptr().cast(),
            cwd.as_ptr(),
            (&raw const startup).cast(),
            &raw mut information,
        )
    };
    let failure = (created == 0).then(io::Error::last_os_error);
    // The child's ends close here, in the parent: its own copies are what keep them open.
    drop(list);
    drop(children);
    if let Some(failure) = failure {
        return Err(failure);
    }
    // SAFETY: both handles are CreateProcessW's, owned by nobody else; the thread's is not needed.
    let process = unsafe { OwnedHandle::from_raw_handle(information.hProcess) };
    drop(unsafe { OwnedHandle::from_raw_handle(information.hThread) });
    let child = Child::new(process, information.dwProcessId)?;

    let mut ends = parents.into_iter();
    let (Some(stdin), Some(stdout), Some(stderr)) = (ends.next(), ends.next(), ends.next()) else {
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

/// A child [`super::spawn_with_pipes`] started: what of `tokio::process::Child` its callers use
/// (`id`, `try_wait`, `start_kill`, `wait`), over the process handle `CreateProcessW` answered,
/// which `std` and tokio cannot adopt. Its exit is heard by a thread of its own, blocked in
/// `WaitForSingleObject` until then (tokio's own `Child` registers a wait with the thread pool
/// instead, which is not public). Dropping it neither ends nor waits for the process.
#[derive(Debug)]
pub struct Child {
    pid: u32,
    process: Arc<OwnedHandle>,
    exited: watch::Receiver<bool>,
    status: Option<std::process::ExitStatus>,
}

impl Child {
    fn new(process: OwnedHandle, pid: u32) -> io::Result<Self> {
        let process = Arc::new(process);
        let (exit, exited) = watch::channel(false);
        let waited = Arc::clone(&process);
        let watcher = std::thread::Builder::new()
            .name("eo-process-exit".to_owned())
            .spawn(move || {
                // SAFETY: the handle stays open while `waited` holds it, past the wait.
                unsafe { WaitForSingleObject(waited.as_raw_handle() as HANDLE, INFINITE) };
                exit.send_replace(true);
            });
        if let Err(error) = watcher {
            // Nothing would hear it exit: ended rather than left running unwatched.
            // SAFETY: the process handle is open, held by `process`.
            unsafe { TerminateProcess(process.as_raw_handle() as HANDLE, 1) };
            return Err(error);
        }
        Ok(Self {
            pid,
            process,
            exited,
            status: None,
        })
    }

    fn handle(&self) -> HANDLE {
        self.process.as_raw_handle() as HANDLE
    }

    /// Its pid, until its exit has been collected (as tokio's `Child::id`).
    pub fn id(&self) -> Option<u32> {
        self.status.is_none().then_some(self.pid)
    }

    /// How it exited, where it has.
    pub fn try_wait(&mut self) -> io::Result<Option<std::process::ExitStatus>> {
        if let Some(status) = self.status {
            return Ok(Some(status));
        }
        // SAFETY: the process handle is open, held by `self.process`.
        match unsafe { WaitForSingleObject(self.handle(), 0) } {
            WAIT_OBJECT_0 => {}
            WAIT_TIMEOUT => return Ok(None),
            _ => return Err(io::Error::last_os_error()),
        }
        let mut code = 0_u32;
        // SAFETY: as above; `code` is written only.
        if unsafe { GetExitCodeProcess(self.handle(), &raw mut code) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let status = std::process::ExitStatus::from_raw(code);
        self.status = Some(status);
        Ok(Some(status))
    }

    /// `TerminateProcess` with exit code 1, as std's `Child::kill`: not an error for a process
    /// that has exited already.
    pub fn start_kill(&mut self) -> io::Result<()> {
        if self.status.is_some() {
            return Ok(());
        }
        // SAFETY: the process handle is open, held by `self.process`.
        if unsafe { TerminateProcess(self.handle(), 1) } != 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        if error.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32)
            && matches!(self.try_wait(), Ok(Some(_)))
        {
            return Ok(());
        }
        Err(error)
    }

    /// Waits for it to exit, and says how it did.
    pub async fn wait(&mut self) -> io::Result<std::process::ExitStatus> {
        let mut exited = self.exited.clone();
        // An error is the watcher gone without hearing an exit; `try_wait` says what is true.
        let _ = exited.wait_for(|gone| *gone).await;
        self.try_wait()?
            .ok_or_else(|| io::Error::other("the process's exit could not be waited for"))
    }
}
