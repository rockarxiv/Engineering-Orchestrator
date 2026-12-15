//! Where EO looks for the command-line tools it runs on a person's behalf (EO-655):
//! `searchPath.ts`, ported.
//!
//! An app launched from Finder or the Dock inherits launchd's PATH and sees neither Homebrew nor
//! anything npm installed, while the agent shell, which loads the person's profile, sees both. So
//! the person's login shell is asked for its PATH once, in the background, when EO starts, and
//! every caller reads the answer at the moment it spawns. Windows runs no shell and adds nothing.

use crate::platform::Platform;
use crate::tree::BoxFuture;
use crate::warn::warn;
use crate::{Env, posix_join};
use std::process::Stdio;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::io::AsyncReadExt;

/// What a shell run came back with. `code` is `None` when it never started.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShellRun {
    pub code: Option<i32>,
    pub stdout: String,
    pub timed_out: bool,
    pub error: Option<String>,
}

/// How a shell is run: `(shell, args, timeout)`.
pub type ShellRunner =
    Arc<dyn Fn(String, Vec<String>, Duration) -> BoxFuture<ShellRun> + Send + Sync>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShellPathResult {
    Ok { path: String },
    Err { reason: String },
}

const START: &str = "__EO_LOGIN_SHELL_PATH_START__";
const END: &str = "__EO_LOGIN_SHELL_PATH_END__";

/// `printenv PATH` between two markers, from an interactive login shell.
pub fn shell_path_args() -> Vec<String> {
    vec![
        "-ilc".to_string(),
        format!("echo {START}; printenv PATH; echo {END}"),
    ]
}

pub const SHELL_PATH_TIMEOUT_MS: u64 = 10_000;

fn delimiter_for(platform: &Platform) -> &'static str {
    if *platform == Platform::Win32 {
        ";"
    } else {
        ":"
    }
}

/// The value between the markers, or `None` when there is not exactly one line there.
pub fn parse_shell_path(stdout: &str) -> Option<String> {
    let start = stdout.find(START)?;
    let after = start + START.len();
    let end = stdout.get(after..)?.find(END)? + after;
    let value = crate::table::js_trim(stdout.get(after..end)?);
    if value.is_empty() || value.contains(['\r', '\n']) {
        return None;
    }
    Some(value.to_string())
}

/// An interactive login shell in its own session, with no stdin, killed as a group on timeout.
pub async fn spawn_shell(shell: String, args: Vec<String>, timeout: Duration) -> ShellRun {
    let mut command = tokio::process::Command::new(&shell);
    command
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        // Keeps oh-my-zsh from stopping to offer an update nobody can see.
        .env("DISABLE_AUTO_UPDATE", "true");
    crate::sys::hide_window(&mut command);
    crate::sys::detach(&mut command);
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            return ShellRun {
                code: None,
                stdout: String::new(),
                timed_out: false,
                error: Some(format!("spawn {shell} {}", crate::sys::error_code(&error))),
            };
        }
    };
    let pid = child.id();
    let stdout = Arc::new(Mutex::new(String::new()));
    let reading = {
        let stdout = Arc::clone(&stdout);
        let stream = child.stdout.take();
        async move {
            let Some(mut stream) = stream else { return };
            let mut buffer = vec![0u8; 16 * 1024];
            loop {
                match stream.read(&mut buffer).await {
                    Ok(0) | Err(_) => return,
                    Ok(read) => {
                        let mut kept = stdout.lock().unwrap_or_else(PoisonError::into_inner);
                        if kept.encode_utf16().count() < 1024 * 1024 {
                            kept.push_str(&String::from_utf8_lossy(
                                buffer.get(..read).unwrap_or_default(),
                            ));
                        }
                    }
                }
            }
        }
    };
    let closed = async {
        let (status, ()) = tokio::join!(child.wait(), reading);
        status.ok().and_then(|status| status.code())
    };
    let ended = tokio::time::timeout(timeout, closed).await;
    let printed = stdout
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    match ended {
        Ok(code) => ShellRun {
            code,
            stdout: printed,
            timed_out: false,
            error: None,
        },
        Err(_) => {
            #[cfg(unix)]
            if let Some(pid) = pid {
                let _ = crate::sys::kill_group(i64::from(pid));
            }
            #[cfg(not(unix))]
            let _ = pid;
            ShellRun {
                code: None,
                stdout: printed,
                timed_out: true,
                error: None,
            }
        }
    }
}

#[derive(Clone, Default)]
pub struct ReadShellPathOptions {
    pub platform: Option<Platform>,
    /// `Some(None)`: the shell is unset, whatever `$SHELL` says.
    pub shell: Option<Option<String>>,
    pub run: Option<ShellRunner>,
    pub timeout: Option<Duration>,
}

/// Asks the login shell for its PATH. Never fails.
pub async fn read_login_shell_path(options: &ReadShellPathOptions) -> ShellPathResult {
    let platform = options.platform.clone().unwrap_or_else(Platform::current);
    let err = |reason: String| ShellPathResult::Err { reason };
    if platform == Platform::Win32 {
        return err("Windows runs no login shell; PATH is used as inherited.".to_string());
    }
    let shell = match &options.shell {
        Some(given) => given.clone(),
        None => std::env::var("SHELL").ok(),
    };
    let Some(shell) = shell.filter(|shell| !shell.is_empty()) else {
        return err("$SHELL is not set.".to_string());
    };
    let timeout = options
        .timeout
        .unwrap_or(Duration::from_millis(SHELL_PATH_TIMEOUT_MS));
    let result = match &options.run {
        Some(run) => run(shell.clone(), shell_path_args(), timeout).await,
        None => spawn_shell(shell.clone(), shell_path_args(), timeout).await,
    };
    if result.timed_out {
        return err(format!(
            "{shell} did not answer within {} ms.",
            timeout.as_millis()
        ));
    }
    let Some(code) = result.code else {
        return err(match result.error.filter(|error| !error.is_empty()) {
            Some(error) => format!("{shell} could not be run: {error}"),
            None => format!("{shell} could not be run."),
        });
    };
    if code != 0 {
        return err(format!("{shell} exited with {code}."));
    }
    match parse_shell_path(&result.stdout) {
        Some(path) => ShellPathResult::Ok { path },
        None => err(format!("{shell} did not print a PATH EO could read.")),
    }
}

/// Folders searched beyond PATH whatever the shell said.
pub fn fixed_directories(home: &str, platform: &Platform) -> Vec<String> {
    if *platform == Platform::Win32 {
        return Vec::new();
    }
    vec![
        posix_join(&[home, ".local", "bin"]),
        posix_join(&[home, "bin"]),
        posix_join(&[home, ".npm-global", "bin"]),
        posix_join(&[home, ".bun", "bin"]),
        "/opt/homebrew/bin".to_string(),
        "/usr/local/bin".to_string(),
    ]
}

/// The shell's PATH first, then what EO inherited, then the fixed folders; each directory once.
pub fn compose_search_directories(
    shell_path: Option<&str>,
    inherited: &str,
    home: &str,
    platform: &Platform,
) -> Vec<String> {
    let delimiter = delimiter_for(platform);
    let split = |value: Option<&str>| -> Vec<String> {
        value
            .unwrap_or_default()
            .split(delimiter)
            .filter(|part| !part.is_empty())
            .map(str::to_string)
            .collect()
    };
    let directories = if *platform == Platform::Win32 {
        split(Some(inherited))
    } else {
        let mut all = split(shell_path);
        all.extend(split(Some(inherited)));
        all.extend(fixed_directories(home, platform));
        all
    };
    let mut seen = std::collections::HashSet::new();
    directories
        .into_iter()
        .filter(|directory| seen.insert(directory.clone()))
        .collect()
}

static SHELL_PATH: Mutex<Option<String>> = Mutex::new(None);
static RESOLVED: Mutex<Option<ShellPathResult>> = Mutex::new(None);
static RESOLVING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Starts reading the login shell's PATH, once; a second caller gets the first answer.
pub async fn resolve_search_path(options: &ReadShellPathOptions) -> ShellPathResult {
    let _once = RESOLVING.lock().await;
    if let Some(result) = RESOLVED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
    {
        return result;
    }
    let result = read_login_shell_path(options).await;
    match &result {
        ShellPathResult::Ok { path } => {
            *SHELL_PATH.lock().unwrap_or_else(PoisonError::into_inner) = Some(path.clone());
        }
        ShellPathResult::Err { reason } => {
            if options.platform.clone().unwrap_or_else(Platform::current) != Platform::Win32 {
                warn(&format!(
                    "[eo] login shell PATH not read, using the inherited one: {reason}"
                ));
            }
        }
    }
    *RESOLVED.lock().unwrap_or_else(PoisonError::into_inner) = Some(result.clone());
    result
}

/// For tests: forget what the shell said.
pub fn reset_search_path_for_tests() {
    *SHELL_PATH.lock().unwrap_or_else(PoisonError::into_inner) = None;
    *RESOLVED.lock().unwrap_or_else(PoisonError::into_inner) = None;
}

#[derive(Clone, Default)]
pub struct SearchPathOptions {
    pub env: Option<Env>,
    pub home: Option<String>,
    pub platform: Option<Platform>,
}

/// Every directory EO searches, read now.
pub fn search_directories(options: &SearchPathOptions) -> Vec<String> {
    let platform = options.platform.clone().unwrap_or_else(Platform::current);
    let shell_path = SHELL_PATH
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let inherited = crate::env_var(options.env.as_ref(), "PATH").unwrap_or_default();
    let home = options.home.clone().unwrap_or_else(|| {
        std::env::home_dir()
            .map(|home| home.to_string_lossy().into_owned())
            .unwrap_or_default()
    });
    compose_search_directories(shell_path.as_deref(), &inherited, &home, &platform)
}

/// The PATH to hand a child EO spawns a person's tool through, read now.
pub fn search_path(options: &SearchPathOptions) -> String {
    let platform = options.platform.clone().unwrap_or_else(Platform::current);
    search_directories(options).join(delimiter_for(&platform))
}

/// The PATH both backends spawn an agent's CLI with (EO-906); `None` on Windows, where the CLI
/// keeps the PATH EO inherited.
pub fn agent_spawn_path(platform: Option<Platform>) -> Option<String> {
    let platform = platform.unwrap_or_else(Platform::current);
    (platform != Platform::Win32).then(|| {
        search_path(&SearchPathOptions {
            platform: Some(platform),
            ..SearchPathOptions::default()
        })
    })
}

/// A sentence for an error about a tool EO did not find.
pub fn describe_searched_directories(options: &SearchPathOptions) -> String {
    let directories = search_directories(options);
    if directories.is_empty() {
        "EO had no directories to search.".to_string()
    } else {
        format!("EO looked in: {}.", directories.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_path_between_the_markers_only() {
        assert_eq!(
            parse_shell_path(&format!("banner\n{START}\n/a:/b\n{END}\n")),
            Some("/a:/b".to_string())
        );
        assert_eq!(parse_shell_path(&format!("{START}\n\n{END}")), None);
        assert_eq!(parse_shell_path(&format!("{START}\n/a\n/b\n{END}")), None);
        assert_eq!(parse_shell_path("/a:/b"), None);
    }

    #[test]
    fn composes_the_shell_then_the_inherited_then_the_fixed_once_each() {
        assert_eq!(
            compose_search_directories(Some("/s:/u"), "/u:/i", "/home/p", &Platform::Linux),
            vec![
                "/s",
                "/u",
                "/i",
                "/home/p/.local/bin",
                "/home/p/bin",
                "/home/p/.npm-global/bin",
                "/home/p/.bun/bin",
                "/opt/homebrew/bin",
                "/usr/local/bin"
            ]
        );
        assert_eq!(
            compose_search_directories(Some("/s"), "C:\\a;C:\\b;C:\\a", "C:\\h", &Platform::Win32),
            vec!["C:\\a", "C:\\b"]
        );
    }

    fn answering(run: ShellRun) -> ShellRunner {
        Arc::new(move |_, _, _| -> BoxFuture<ShellRun> {
            let run = run.clone();
            Box::pin(async move { run })
        })
    }

    #[tokio::test]
    async fn says_why_a_path_was_not_read() {
        let reason = |result: ShellPathResult| match result {
            ShellPathResult::Err { reason } => reason,
            ShellPathResult::Ok { path } => path,
        };
        let options = |run: ShellRun| ReadShellPathOptions {
            platform: Some(Platform::Linux),
            shell: Some(Some("/bin/zsh".to_string())),
            run: Some(answering(run)),
            timeout: Some(Duration::from_millis(10_000)),
        };
        let run = |code, timed_out, error: Option<&str>| ShellRun {
            code,
            stdout: String::new(),
            timed_out,
            error: error.map(str::to_string),
        };
        assert_eq!(
            reason(read_login_shell_path(&options(run(None, true, None))).await),
            "/bin/zsh did not answer within 10000 ms."
        );
        assert_eq!(
            reason(
                read_login_shell_path(&options(run(None, false, Some("spawn /bin/zsh ENOENT"))))
                    .await
            ),
            "/bin/zsh could not be run: spawn /bin/zsh ENOENT"
        );
        assert_eq!(
            reason(read_login_shell_path(&options(run(None, false, None))).await),
            "/bin/zsh could not be run."
        );
        assert_eq!(
            reason(read_login_shell_path(&options(run(Some(2), false, None))).await),
            "/bin/zsh exited with 2."
        );
        assert_eq!(
            reason(read_login_shell_path(&options(run(Some(0), false, None))).await),
            "/bin/zsh did not print a PATH EO could read."
        );
        assert_eq!(
            reason(
                read_login_shell_path(&ReadShellPathOptions {
                    shell: Some(None),
                    platform: Some(Platform::Darwin),
                    ..ReadShellPathOptions::default()
                })
                .await
            ),
            "$SHELL is not set."
        );
        assert_eq!(
            reason(
                read_login_shell_path(&ReadShellPathOptions {
                    platform: Some(Platform::Win32),
                    ..ReadShellPathOptions::default()
                })
                .await
            ),
            "Windows runs no login shell; PATH is used as inherited."
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn reads_a_real_shells_path() {
        let run = spawn_shell(
            "/bin/sh".to_string(),
            vec![
                "-c".to_string(),
                format!("echo {START}; echo /x:/y; echo {END}"),
            ],
            Duration::from_secs(10),
        )
        .await;
        assert_eq!(run.code, Some(0));
        assert_eq!(parse_shell_path(&run.stdout), Some("/x:/y".to_string()));
    }
}
