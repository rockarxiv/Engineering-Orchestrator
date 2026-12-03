//! `agentAttachments/cliTools.ts`: a command-line tool an agent is given (EO-818) found on the
//! PATH an agent is spawned with (EO-858, only looked up), and a description drafted from its
//! `--help` (EO-859), bounded in time and in output, its process tree killed when either runs
//! out.

use std::path::Path;
use std::time::Duration;

use serde_json::{Map, Value, json};
use tokio::io::AsyncReadExt;

use super::paths::{extname, join, resolve};

/// `CLI_TOOL_PROBE_TIMEOUT_MS`.
pub const CLI_TOOL_PROBE_TIMEOUT_MS: u64 = 3_000;
/// `CLI_TOOL_PROBE_MAX_OUTPUT_BYTES`.
pub const CLI_TOOL_PROBE_MAX_OUTPUT_BYTES: usize = 64 * 1024;
const DESCRIPTION_MAX: usize = 240;
const DEFAULT_PATHEXT: &str = ".COM;.EXE;.BAT;.CMD";

/// `CliToolProbeOptions`. `env` is the environment as JSON (`NodeJS.ProcessEnv`); `platform`
/// is Node's name for one.
#[derive(Debug, Clone, Default)]
pub struct ProbeOptions {
    pub env: Option<Map<String, Value>>,
    pub platform: Option<String>,
    pub cwd: Option<String>,
    pub timeout_ms: Option<u64>,
    pub max_output_bytes: Option<usize>,
}

impl ProbeOptions {
    /// The options a recording or a caller hands over as JSON.
    pub fn from_json(options: &Value) -> Self {
        Self {
            env: options["env"].as_object().cloned(),
            platform: options["platform"].as_str().map(str::to_owned),
            cwd: options["cwd"].as_str().map(str::to_owned),
            timeout_ms: options["timeoutMs"].as_u64(),
            max_output_bytes: options["maxOutputBytes"]
                .as_u64()
                .and_then(|n| usize::try_from(n).ok()),
        }
    }

    fn platform(&self) -> String {
        self.platform
            .clone()
            .unwrap_or_else(|| eo_process::Platform::current().name().to_owned())
    }
}

fn text(env: &Map<String, Value>, name: &str) -> Option<String> {
    env.get(name).and_then(Value::as_str).map(str::to_owned)
}

fn windows_variable(env: &Map<String, Value>, name: &str) -> Option<String> {
    env.iter()
        .find(|(key, _)| key.to_uppercase() == name)
        .and_then(|(_, value)| value.as_str().map(str::to_owned))
}

/// `agentSpawnSearchDirectories(env, platform)`.
pub fn agent_spawn_search_directories(env: &Map<String, Value>, platform: &str) -> Vec<String> {
    if platform == "win32" {
        let value = windows_variable(env, "PATH").unwrap_or_default();
        return value
            .split(';')
            .filter(|entry| !entry.is_empty())
            .map(str::to_owned)
            .collect();
    }
    match text(env, "PATH") {
        None => vec!["/usr/bin".into(), "/bin".into()],
        Some(value) => value
            .split(':')
            .map(|entry| if entry.is_empty() { "." } else { entry }.to_owned())
            .collect(),
    }
}

/// `agentSpawnEnvironment(platform)`: EO's environment with its search PATH (EO-906).
pub fn agent_spawn_environment(platform: &str) -> Map<String, Value> {
    let mut env: Map<String, Value> = std::env::vars()
        .map(|(key, value)| (key, Value::String(value)))
        .collect();
    let platform = if platform == "win32" {
        eo_process::Platform::Win32
    } else {
        eo_process::Platform::current()
    };
    if let Some(path) = eo_process::search_path::agent_spawn_path(Some(platform)) {
        env.insert("PATH".into(), Value::String(path));
    }
    env
}

fn probe_directory(options: &ProbeOptions) -> String {
    let cwd = options
        .cwd
        .clone()
        .unwrap_or_else(|| std::env::temp_dir().to_string_lossy().into_owned());
    let here = std::env::current_dir()
        .map(|dir| dir.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "/".into());
    resolve(&here, &cwd)
}

/// `statSync(candidate).isFile()`, and executable where that is asked.
fn runnable(candidate: &str, executable: bool) -> bool {
    let path = Path::new(candidate);
    std::fs::metadata(path).is_ok_and(|metadata| metadata.is_file())
        && (!executable || eo_process::sys::executable(path))
}

/// `launchablePath(bin, { directories, platform, cwd })` on POSIX.
fn launchable_path(bin: &str, directories: &[String], cwd: &str) -> Option<String> {
    let bases: Vec<String> = if bin.contains('/') {
        vec![resolve(cwd, bin)]
    } else {
        directories
            .iter()
            .map(|directory| join(&[&resolve(cwd, directory), bin]))
            .collect()
    };
    bases.into_iter().find(|base| runnable(base, true))
}

fn windows_shell_lookup(
    command: &str,
    env: &Map<String, Value>,
    directories: &[String],
    cwd: &str,
) -> Option<String> {
    let bases: Vec<String> = if command.contains(['\\', '/']) {
        vec![command.to_owned()]
    } else {
        std::iter::once(cwd.to_owned())
            .chain(directories.iter().cloned())
            .map(|directory| format!("{}\\{command}", resolve(cwd, &directory)))
            .collect()
    };
    let value = windows_variable(env, "PATHEXT").filter(|value| !value.trim().is_empty());
    let extensions: Vec<String> = value
        .as_deref()
        .unwrap_or(DEFAULT_PATHEXT)
        .split(';')
        .map(|extension| extension.trim().to_lowercase())
        .filter(|extension| !extension.is_empty())
        .collect();
    for base in bases {
        let mut candidates = Vec::new();
        if !extname(command).is_empty() {
            candidates.push(base.clone());
        }
        candidates.extend(
            extensions
                .iter()
                .map(|extension| format!("{base}{extension}")),
        );
        if let Some(found) = candidates
            .into_iter()
            .find(|candidate| runnable(candidate, false))
        {
            return Some(found);
        }
    }
    None
}

/// `resolveCliToolPath(command, options)`: the absolute path a spawn with no shell would run,
/// or `None`.
pub fn resolve_cli_tool_path(command: &str, options: &ProbeOptions) -> Option<String> {
    let trimmed = command.trim_matches(eo_js::is_js_whitespace);
    let problem =
        core_schemas_clitools_rs::port::cli_tool_command_problem(trimmed.to_owned()).ok()?;
    if !problem.is_null() {
        return None;
    }
    let platform = options.platform();
    let env = options
        .env
        .clone()
        .unwrap_or_else(|| agent_spawn_environment(&platform));
    let directories = agent_spawn_search_directories(&env, &platform);
    let cwd = probe_directory(options);
    if platform == "win32" {
        return windows_shell_lookup(trimmed, &env, &directories, &cwd);
    }
    launchable_path(trimmed, &directories, &cwd)
}

/// `detectCliTool(command, options)`: `{ found: true, path } | { found: false }`.
pub fn detect_cli_tool(command: &str, options: &ProbeOptions) -> Value {
    match resolve_cli_tool_path(command, options) {
        Some(path) => json!({ "found": true, "path": path }),
        None => json!({ "found": false }),
    }
}

/// `ProbeInvocation`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeInvocation {
    pub file: String,
    pub args: Vec<String>,
    pub windows_verbatim_arguments: bool,
}

impl ProbeInvocation {
    pub fn to_json(&self) -> Value {
        json!({ "file": self.file, "args": self.args, "windowsVerbatimArguments": self.windows_verbatim_arguments })
    }
}

/// `helpInvocation(path, options)`.
pub fn help_invocation(path: &str, options: &ProbeOptions) -> ProbeInvocation {
    let platform = options.platform();
    let lower = path.to_lowercase();
    if platform == "win32" && (lower.ends_with(".cmd") || lower.ends_with(".bat")) {
        let env = options
            .env
            .clone()
            .unwrap_or_else(|| agent_spawn_environment(&platform));
        let comspec = windows_variable(&env, "COMSPEC")
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| "cmd.exe".into());
        return ProbeInvocation {
            file: comspec,
            args: vec![
                "/d".into(),
                "/s".into(),
                "/c".into(),
                format!("\"\"{path}\" --help\""),
            ],
            windows_verbatim_arguments: true,
        };
    }
    ProbeInvocation {
        file: path.to_owned(),
        args: vec!["--help".into()],
        windows_verbatim_arguments: false,
    }
}

/// `draftCliToolDescription(command, options)`: `{ description }`, empty where nothing usable
/// came back.
pub async fn draft_cli_tool_description(command: &str, options: &ProbeOptions) -> Value {
    let Some(path) = resolve_cli_tool_path(command, options) else {
        return json!({ "description": "" });
    };
    let help = run_bounded(&help_invocation(&path, options), options).await;
    let usable = help.code == Some(0) || help.capped;
    json!({ "description": if usable { describe_from_help(&help.output) } else { String::new() } })
}

struct BoundedRun {
    code: Option<i32>,
    output: String,
    capped: bool,
}

/// `runBounded(invocation, options)`.
async fn run_bounded(invocation: &ProbeInvocation, options: &ProbeOptions) -> BoundedRun {
    let timeout = Duration::from_millis(options.timeout_ms.unwrap_or(CLI_TOOL_PROBE_TIMEOUT_MS));
    let max = options
        .max_output_bytes
        .unwrap_or(CLI_TOOL_PROBE_MAX_OUTPUT_BYTES);
    let env = options
        .env
        .clone()
        .unwrap_or_else(|| agent_spawn_environment(&options.platform()));
    let mut command = tokio::process::Command::new(&invocation.file);
    command
        .args(&invocation.args)
        .env_clear()
        .envs(
            env.iter()
                .filter_map(|(key, value)| value.as_str().map(|value| (key, value))),
        )
        .env("NO_COLOR", "1")
        .current_dir(probe_directory(options))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    if eo_process::Platform::current() != eo_process::Platform::Win32 {
        eo_process::sys::detach(&mut command);
    }
    eo_process::sys::hide_window(&mut command);
    let Ok(mut child) = command.spawn() else {
        return BoundedRun {
            code: None,
            output: String::new(),
            capped: false,
        };
    };
    let pid = child.id();
    let (Some(mut stdout), Some(mut stderr)) = (child.stdout.take(), child.stderr.take()) else {
        return BoundedRun {
            code: None,
            output: String::new(),
            capped: false,
        };
    };
    let mut output: Vec<u8> = Vec::new();
    let read = async {
        let (mut out_open, mut err_open) = (true, true);
        let (mut out_buf, mut err_buf) = ([0_u8; 8192], [0_u8; 8192]);
        while out_open || err_open {
            let chunk = tokio::select! {
                read = stdout.read(&mut out_buf), if out_open => match read {
                    Ok(0) | Err(_) => { out_open = false; continue; }
                    Ok(n) => out_buf[..n].to_vec(),
                },
                read = stderr.read(&mut err_buf), if err_open => match read {
                    Ok(0) | Err(_) => { err_open = false; continue; }
                    Ok(n) => err_buf[..n].to_vec(),
                },
            };
            let kept = &chunk[..chunk.len().min(max - output.len())];
            output.extend_from_slice(kept);
            if output.len() >= max {
                return true;
            }
        }
        false
    };
    let capped = match tokio::time::timeout(timeout, read).await {
        Ok(capped) => capped,
        Err(_) => {
            if let Some(pid) = pid {
                eo_process::kill_tree::kill_tree(pid);
            }
            return BoundedRun {
                code: None,
                output: String::from_utf8_lossy(&output).into_owned(),
                capped: false,
            };
        }
    };
    if capped {
        if let Some(pid) = pid {
            eo_process::kill_tree::kill_tree(pid);
        }
        return BoundedRun {
            code: None,
            output: String::from_utf8_lossy(&output).into_owned(),
            capped: true,
        };
    }
    let code = match tokio::time::timeout(timeout, child.wait()).await {
        Ok(Ok(status)) => status.code(),
        _ => None,
    };
    BoundedRun {
        code,
        output: String::from_utf8_lossy(&output).into_owned(),
        capped: false,
    }
}

/// `ANSI`: a CSI sequence or an OSC one, gone.
fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '\u{1b}' && i + 1 < chars.len() {
            if chars[i + 1] == '[' {
                let mut j = i + 2;
                while j < chars.len()
                    && (chars[j].is_ascii_digit() || chars[j] == ';' || chars[j] == '?')
                {
                    j += 1;
                }
                if j < chars.len() && chars[j].is_ascii_alphabetic() {
                    i = j + 1;
                    continue;
                }
            } else if chars[i + 1] == ']'
                && let Some(end) = chars[i + 2..].iter().position(|c| *c == '\u{7}')
            {
                i = i + 2 + end + 1;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

fn js_trim(text: &str) -> &str {
    text.trim_matches(eo_js::is_js_whitespace)
}

/// `cleanLines(text)`.
fn clean_lines(text: &str) -> Vec<String> {
    strip_ansi(text)
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .map(|line| {
            let mut collapsed = String::with_capacity(line.len());
            let mut in_space = false;
            for c in line.chars() {
                if eo_js::is_js_whitespace(c) {
                    if !in_space {
                        collapsed.push(' ');
                    }
                    in_space = true;
                } else {
                    collapsed.push(c);
                    in_space = false;
                }
            }
            js_trim(&collapsed).to_owned()
        })
        .collect()
}

const NOT_PROSE: [&str; 9] = [
    "usage",
    "error",
    "warning",
    "unknown",
    "invalid",
    "unrecognized",
    "unrecognised",
    "illegal",
    "fatal",
];

fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// `NOT_PROSE.test(line)`: one of the words, case-insensitively, at the start, then a word
/// boundary.
fn not_prose(line: &str) -> bool {
    NOT_PROSE.iter().any(|word| {
        line.len() >= word.len()
            && line.is_char_boundary(word.len())
            && line[..word.len()].eq_ignore_ascii_case(word)
            && !line[word.len()..].chars().next().is_some_and(is_word)
    })
}

fn prose(line: &str) -> bool {
    !line.is_empty()
        && !not_prose(line)
        && !line.ends_with(':')
        && !line.starts_with(['-', '[', '<'])
        && !line
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || matches!(c, ' ' | '_' | '-'))
        && line.split(' ').count() >= 3
}

fn terminator(c: char) -> bool {
    matches!(c, '.' | '!' | '?')
}

/// `text.match(/[^.!?]+[.!?]+(?=\s|$)/g)`.
fn sentences(text: &str) -> Option<Vec<&str>> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut found = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if terminator(chars[i].1) {
            i += 1;
            continue;
        }
        let mut j = i;
        while j < chars.len() && !terminator(chars[j].1) {
            j += 1;
        }
        let mut k = j;
        while k < chars.len() && terminator(chars[k].1) {
            k += 1;
        }
        if k > j && (k == chars.len() || eo_js::is_js_whitespace(chars[k].1)) {
            let end = chars.get(k).map_or(text.len(), |(at, _)| *at);
            found.push(&text[chars[i].0..end]);
            i = k;
        } else {
            i += 1;
        }
    }
    (!found.is_empty()).then_some(found)
}

/// `describeFromHelp(help)`: the first paragraph of prose, at most two sentences, cut to 240
/// characters and ended with a stop.
pub fn describe_from_help(help: &str) -> String {
    let lines = clean_lines(help);
    let Some(start) = lines.iter().position(|line| prose(line)) else {
        return String::new();
    };
    let paragraph: Vec<&str> = lines[start..]
        .iter()
        .take_while(|line| prose(line))
        .map(String::as_str)
        .collect();
    let text = paragraph.join(" ");
    let mut description = match sentences(&text) {
        None => text.clone(),
        Some(sentences) => {
            js_trim(&sentences.iter().take(2).copied().collect::<String>()).to_owned()
        }
    };
    let units: Vec<u16> = description.encode_utf16().collect();
    if units.len() > DESCRIPTION_MAX {
        let cut = String::from_utf16_lossy(&units[..DESCRIPTION_MAX - 1]);
        description = format!("{}…", cut.trim_end_matches(eo_js::is_js_whitespace));
    }
    if !description.ends_with(['.', '!', '?', '…']) {
        description.push('.');
    }
    description
}
