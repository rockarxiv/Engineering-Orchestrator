//! `forge/cli.ts`: the only place the developer pack in Rust spawns `gh` or `glab` (F-06), with an
//! argument array and never a shell — a pull request body is arbitrary markdown an agent wrote —
//! in the non-interactive environment, on the search PATH, with a hidden window, and timed out;
//! and the argv each forge wants, with how to read what it answers (`FORGE_COMMANDS`).

use std::process::Stdio;
use std::time::Duration;

use eo_core::core::supervisor::side_call_slots::AbortSignal;
use serde_json::Value;

/// `CliResult`: what one call came back with.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CliResult {
    pub ok: bool,
    pub stdout: String,
    pub error: String,
    /// The binary is not installed. Distinct from "the binary said no".
    pub not_found: bool,
}

/// `NON_INTERACTIVE_ENV`: nothing here may sit waiting on a prompt nobody can see.
pub const NON_INTERACTIVE_ENV: [(&str, &str); 11] = [
    ("GH_NO_UPDATE_NOTIFIER", "1"),
    ("GH_PAGER", ""),
    ("GH_PROMPT_DISABLED", "1"),
    ("GLAB_PAGER", ""),
    ("PAGER", "cat"),
    ("NO_COLOR", "1"),
    ("CLICOLOR", "0"),
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GIT_ASKPASS", "echo"),
    ("SSH_ASKPASS", "echo"),
    ("SSH_ASKPASS_REQUIRE", "never"),
];

/// `createCliRunner()`'s timeout.
pub const CLI_TIMEOUT_MS: u64 = 120_000;

/// `createCliRunner()`'s `maxBuffer`.
const MAX_BUFFER: usize = 8 * 1024 * 1024;

thread_local! {
    /// Variables every CLI this module runs on this thread is given beside the process's own, as
    /// a test's `process.env` gives them to the TypeScript's runner — `PATH` among them, which the
    /// search PATH starts from: a seam for the replays, empty in the app.
    static ENVIRONMENT: std::cell::RefCell<Vec<(String, String)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Sets the variables every later CLI on this thread runs with (the replay's stub forges).
pub fn set_environment(variables: Vec<(String, String)>) {
    ENVIRONMENT.with(|held| *held.borrow_mut() = variables);
}

/// The process's environment with this thread's variables over it, as `process.env` reads.
fn environment() -> eo_process::Env {
    let mut env: eo_process::Env = std::env::vars_os().collect();
    ENVIRONMENT.with(|held| {
        for (name, value) in held.borrow().iter() {
            env.insert(name.into(), value.into());
        }
    });
    env
}

/// `searchPath()`, read at the call.
fn search_options() -> eo_process::search_path::SearchPathOptions {
    eo_process::search_path::SearchPathOptions {
        env: Some(environment()),
        ..eo_process::search_path::SearchPathOptions::default()
    }
}

/// `describeSearchedDirectories()`, as a missing CLI's sentence says it.
pub fn describe_searched_directories() -> String {
    eo_process::search_path::describe_searched_directories(&search_options())
}

/// `createCliRunner()(cli, args, cwd, { signal })`: `execFile` with the argument array, its
/// stdout trimmed where it exited 0, and otherwise what Node's error carries.
pub async fn run_cli(
    cli: &str,
    args: &[String],
    cwd: &str,
    signal: Option<&AbortSignal>,
) -> CliResult {
    run_cli_within(cli, args, cwd, signal, CLI_TIMEOUT_MS).await
}

/// `createCliRunner(timeoutMs)(...)`: [`run_cli`] with a timeout of its own (`forge:detect`'s 20s).
pub async fn run_cli_within(
    cli: &str,
    args: &[String],
    cwd: &str,
    signal: Option<&AbortSignal>,
    timeout_ms: u64,
) -> CliResult {
    let mut command = tokio::process::Command::new(cli);
    command
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    ENVIRONMENT.with(|held| {
        for (name, value) in held.borrow().iter() {
            command.env(name, value);
        }
    });
    for (name, value) in NON_INTERACTIVE_ENV {
        command.env(name, value);
    }
    command.env(
        "PATH",
        eo_process::search_path::search_path(&search_options()),
    );
    eo_process::sys::hide_window(&mut command);
    let failed = |message: String, not_found: bool| CliResult {
        ok: false,
        stdout: String::new(),
        error: message,
        not_found,
    };
    if signal.is_some_and(AbortSignal::aborted) {
        return failed("The operation was aborted".to_owned(), false);
    }
    let child = match command.spawn() {
        Ok(child) => child,
        // What Node's `spawn` says of a binary, or a directory, that is not there.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return failed(format!("spawn {cli} ENOENT"), true);
        }
        Err(error) => return failed(format!("spawn {cli} {error}"), false),
    };
    let aborted = async {
        match signal {
            Some(signal) => signal.aborted_future().await,
            None => std::future::pending().await,
        }
    };
    let output = tokio::select! {
        output = child.wait_with_output() => output,
        () = aborted => return failed("The operation was aborted".to_owned(), false),
        () = tokio::time::sleep(Duration::from_millis(timeout_ms)) => {
            return failed(format!("Command failed: {cli} {}\n", args.join(" ")), false);
        }
    };
    let output = match output {
        Ok(output) => output,
        Err(error) => return failed(error.to_string(), false),
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    if output.status.success() && output.stdout.len() <= MAX_BUFFER {
        return CliResult {
            ok: true,
            stdout: eo_core::ported::js_trim(&stdout).to_owned(),
            error: String::new(),
            not_found: false,
        };
    }
    let said = eo_core::ported::js_trim(&stderr);
    CliResult {
        ok: false,
        stdout: eo_core::ported::js_trim(&stdout).to_owned(),
        error: if said.is_empty() {
            format!("Command failed: {cli} {}\n{stderr}", args.join(" "))
        } else {
            said.to_owned()
        },
        not_found: false,
    }
}

/// `CLI_FOR[forge]`.
pub fn cli_for(forge: &str) -> &'static str {
    if forge == "gitlab" { "glab" } else { "gh" }
}

/// `ExistingPullRequest`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExistingPullRequest {
    pub url: String,
    pub state: String,
    /// Who opened it, by forge handle, where the answer said.
    pub author: Option<String>,
}

/// `CreatePullRequestArgs`.
pub struct CreatePullRequestArgs<'a> {
    pub branch: &'a str,
    pub base: &'a str,
    pub title: &'a str,
    /// Where the body was written; GitHub reads it from a file, GitLab has no such flag.
    pub body_file: &'a str,
    pub body: &'a str,
    pub draft: bool,
}

fn owned(args: &[&str]) -> Vec<String> {
    args.iter().map(|arg| (*arg).to_owned()).collect()
}

/// `FORGE_COMMANDS[forge].find(branch, withAuthor)`.
pub fn find_args(forge: &str, branch: &str, with_author: bool) -> Vec<String> {
    if forge == "gitlab" {
        return owned(&[
            "mr",
            "list",
            "--source-branch",
            branch,
            "--all",
            "--output",
            "json",
        ]);
    }
    let fields = if with_author {
        "url,state,author"
    } else {
        "url,state"
    };
    owned(&[
        "pr", "list", "--head", branch, "--state", "all", "--json", fields, "--limit", "1",
    ])
}

/// `FORGE_COMMANDS[forge].create(args)`.
pub fn create_args(forge: &str, args: &CreatePullRequestArgs<'_>) -> Vec<String> {
    let mut argv = if forge == "gitlab" {
        owned(&[
            "mr",
            "create",
            "--source-branch",
            args.branch,
            "--target-branch",
            args.base,
            "--title",
            args.title,
            "--description",
            args.body,
            "--yes",
        ])
    } else {
        owned(&[
            "pr",
            "create",
            "--head",
            args.branch,
            "--base",
            args.base,
            "--title",
            args.title,
            "--body-file",
            args.body_file,
        ])
    };
    if args.draft {
        argv.push("--draft".to_owned());
    }
    argv
}

/// `FORGE_COMMANDS[forge].requestReviewers(url, reviewers)`: none where a GitLab url names no
/// merge request's iid.
pub fn request_reviewers_args(forge: &str, url: &str, reviewers: &[String]) -> Option<Vec<String>> {
    if forge != "gitlab" {
        return Some(owned(&[
            "pr",
            "edit",
            url,
            "--add-reviewer",
            &reviewers.join(","),
        ]));
    }
    let iid = merge_request_iid(url)?;
    let named: Vec<String> = reviewers
        .iter()
        .map(|reviewer| format!("+{reviewer}"))
        .collect();
    Some(owned(&[
        "mr",
        "update",
        &iid,
        "--reviewer",
        &named.join(","),
    ]))
}

/// `/\/merge_requests\/(\d+)(?:[/?#]|$)/.exec(url)?.[1]`.
fn merge_request_iid(url: &str) -> Option<String> {
    const MARK: &str = "/merge_requests/";
    let mut from = 0;
    while let Some(at) = url[from..].find(MARK) {
        let start = from + at + MARK.len();
        let digits: String = url[start..]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        if !digits.is_empty() {
            let next = url[start + digits.len()..].chars().next();
            if next.is_none_or(|c| matches!(c, '/' | '?' | '#')) {
                return Some(digits);
            }
        }
        from = from + at + 1;
    }
    None
}

/// `String(value ?? "")`.
fn js_text(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => String::new(),
        Some(value) => eo_js::Js::of(value).to_js_string(),
    }
}

/// `handleIn(author, key)`.
fn handle_in(author: Option<&Value>, key: &str) -> Option<String> {
    let handle = author?.as_object()?.get(key)?.as_str()?;
    (!handle.is_empty()).then(|| handle.to_owned())
}

/// `FORGE_COMMANDS[forge].parseFind(stdout)`: the first entry with a url, or none.
pub fn parse_find(forge: &str, stdout: &str) -> Option<ExistingPullRequest> {
    let trimmed = eo_core::ported::js_trim(stdout);
    if trimmed.is_empty() {
        return None;
    }
    let parsed: Value = serde_json::from_str(trimmed).ok()?;
    let entries = match parsed {
        Value::Array(entries) => entries,
        other => vec![other],
    };
    entries.into_iter().find_map(|entry| {
        let Value::Object(fields) = entry else {
            return None;
        };
        let found = if forge == "gitlab" {
            let url = match fields.get("web_url") {
                None | Some(Value::Null) => js_text(fields.get("url")),
                web => js_text(web),
            };
            ExistingPullRequest {
                url,
                state: js_text(fields.get("state")),
                author: handle_in(fields.get("author"), "username"),
            }
        } else {
            ExistingPullRequest {
                url: js_text(fields.get("url")),
                state: js_text(fields.get("state")),
                author: handle_in(fields.get("author"), "login"),
            }
        };
        (!found.url.is_empty()).then_some(found)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_forge_is_asked_as_the_typescript_asks_it() {
        assert_eq!(
            find_args("github", "eo/X-1", true).join(" "),
            "pr list --head eo/X-1 --state all --json url,state,author --limit 1"
        );
        assert_eq!(
            find_args("gitlab", "eo/X-1", true).join(" "),
            "mr list --source-branch eo/X-1 --all --output json"
        );
        assert_eq!(
            request_reviewers_args(
                "gitlab",
                "https://g/x/-/merge_requests/12",
                &["a".into(), "b".into()]
            )
            .map(|args| args.join(" ")),
            Some("mr update 12 --reviewer +a,+b".to_owned())
        );
        assert_eq!(
            request_reviewers_args("gitlab", "https://g/x/-/merge_requests/12x", &["a".into()]),
            None
        );
        assert_eq!(
            parse_find(
                "gitlab",
                r#"[{"url":"","web_url":null},{"url":"u","state":"opened","author":{"username":"ada"}}]"#
            ),
            Some(ExistingPullRequest {
                url: "u".into(),
                state: "opened".into(),
                author: Some("ada".into())
            })
        );
        assert_eq!(parse_find("github", "not json"), None);
    }
}
