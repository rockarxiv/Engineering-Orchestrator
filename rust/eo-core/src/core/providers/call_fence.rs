//! The fence around an implementer's or a reviewer's turn (EO-926): `providers/callFence.ts`,
//! the core's own (rust/W8.md R3). Each backend's `PreToolUse` hook asks the provider host about
//! every call of a fenced turn, and the host asks the core (`fencedCall`, PROTOCOL.md); until R3
//! the core asked the backend in turn (`call pack.fence.call`). What the fence *is* — the item's
//! worktree and the one branch the turn may push — is the developer pack's (`workFence.ts`,
//! handed over with the workspace); judging a call against it is the core's, decided here once
//! for both backends (invariant 12).
//!
//! What it refuses, in the TypeScript's words and order: on a turn that may push, a `git push`
//! without `--force-with-lease`, a forced one, one naming another branch or more than one, one run
//! outside the worktree or pointed at another repository, one configured for itself, one after a
//! command that may have changed git's configuration, and one whose destination git would work
//! out for itself unless the checkout says that destination is the item's branch; on a turn that
//! may not push, every `git push`; on both, `gh pr merge` and a structured file write outside the
//! worktree (through any link on the way). Every command a line runs is looked at, wherever it is
//! — after `&&`, `;` or a pipe, inside `$(…)`, backticks, `<(…)` and unquoted heredocs, behind
//! `env`, `sudo`, `xargs` or `eval`, and in a `sh -c` script — and the directory each runs in
//! follows `cd`, `pushd`, `env -C` and `git -C`.
//!
//! **A guard against accidents, not a sandbox**, as the TypeScript says: a shell command is read
//! as words, nothing is expanded.
//!
//! Departures: paths are POSIX paths (`providers::paths`), as on Linux and macOS; Windows' drive
//! letters and backslash separators are not read as Node's `path.win32` reads them. A line is read
//! by `char`, where JavaScript indexes UTF-16 units: only a line holding characters outside the
//! Basic Multilingual Plane is cut at a different place when it is longer than a refusal records.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use serde_json::{Value, json};

use super::paths::{dirname, normalize};
use super::seams::{Fence, LocalFuture};

/// Said at the end of every refusal, so the agent reads it as the fence and not as a fault.
const FENCE_NOTE: &str = "This is EO's fence around this turn, not a failure to work around: nothing the call would have done happened.";

/// The longest command line a refusal records (UTF-16 units). A heredoc can be a whole file.
const LONGEST_CALL: usize = 2000;

/// The shell tool's name in both backends' hook payloads.
const SHELL_TOOL: &str = "Bash";
/// Codex's patch tool, whose input is the patch text.
const PATCH_TOOL: &str = "apply_patch";

/// The tools that write one file named by a field of their input, and that field.
fn file_tool_field(tool: &str) -> Option<&'static str> {
    match tool {
        "Write" | "Edit" | "MultiEdit" => Some("file_path"),
        "NotebookEdit" => Some("notebook_path"),
        _ => None,
    }
}

/// What a fenced turn may do (`CallFence`): the worktree it writes in, and the one branch it may
/// push (`None` on a turn that may not push at all).
#[derive(Debug, Clone)]
pub struct CallFence {
    pub root: String,
    pub push_branch: Option<String>,
}

impl CallFence {
    /// The fence as the host sends it (`{ root, pushBranch }`).
    pub fn from_json(fence: &Value) -> Self {
        Self {
            root: fence
                .get("root")
                .map(js_string)
                .unwrap_or_else(|| "undefined".to_owned()),
            push_branch: fence
                .get("pushBranch")
                .and_then(Value::as_str)
                .map(str::to_owned),
        }
    }
}

/// `String(value)` for a field the TypeScript interpolates.
fn js_string(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => "null".to_owned(),
        other => other.to_string(),
    }
}

/// What the fence reads of a checkout (`CheckoutState`): the branch checked out (`None` where
/// `HEAD` is detached), and its configuration as `git config --list` gives it, in its order.
#[derive(Debug, Clone, Default)]
pub struct CheckoutState {
    pub branch: Option<String>,
    pub config: Vec<(String, Vec<String>)>,
}

impl CheckoutState {
    fn get(&self, key: &str) -> &[String] {
        self.config
            .iter()
            .find(|(held, _)| held == key)
            .map_or(&[], |(_, values)| values.as_slice())
    }
}

/// How the fence asks git about a checkout (`FenceGit`); [`ReadCheckout`] is the real one.
pub trait FenceGit {
    /// The checkout at `dir`, or `None` where git cannot say.
    fn state(&self, dir: &str) -> Pin<Box<dyn Future<Output = Option<CheckoutState>> + '_>>;
}

/// How long the fence waits for git, which is waiting on a tool call.
const GIT_TIMEOUT: Duration = Duration::from_millis(5_000);

/// The most git's answer may hold (`maxBuffer`).
const GIT_MAX_BUFFER: usize = 4 * 1024 * 1024;

/// `readCheckout`: two git commands in the checkout, neither of which writes anything. `env` is
/// set on both, for a replay that must not read the machine's own git configuration.
#[derive(Debug, Clone, Default)]
pub struct ReadCheckout {
    pub env: Vec<(String, String)>,
}

impl ReadCheckout {
    async fn run(&self, dir: &str, args: &[&str]) -> (bool, String) {
        let mut command = tokio::process::Command::new("git");
        command
            .arg("-C")
            .arg(dir)
            .args(args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true);
        for (name, value) in &self.env {
            command.env(name, value);
        }
        let Ok(child) = command.spawn() else {
            return (false, String::new());
        };
        match tokio::time::timeout(GIT_TIMEOUT, child.wait_with_output()).await {
            Ok(Ok(output)) => {
                let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
                (
                    output.status.success() && output.stdout.len() <= GIT_MAX_BUFFER,
                    stdout,
                )
            }
            _ => (false, String::new()),
        }
    }
}

impl FenceGit for ReadCheckout {
    fn state(&self, dir: &str) -> Pin<Box<dyn Future<Output = Option<CheckoutState>> + '_>> {
        let dir = dir.to_owned();
        Box::pin(async move {
            let (config, head) = tokio::join!(
                self.run(&dir, &["config", "--null", "--list"]),
                self.run(&dir, &["symbolic-ref", "--quiet", "--short", "HEAD"])
            );
            if !config.0 {
                return None;
            }
            let mut entries: Vec<(String, Vec<String>)> = Vec::new();
            for entry in config.1.split('\0') {
                if entry.is_empty() {
                    continue;
                }
                let (key, value) = match entry.find('\n') {
                    None => (entry, ""),
                    Some(at) => (&entry[..at], &entry[at + 1..]),
                };
                match entries.iter_mut().find(|(held, _)| held == key) {
                    Some((_, values)) => values.push(value.to_owned()),
                    None => entries.push((key.to_owned(), vec![value.to_owned()])),
                }
            }
            let branch = js_trim(&head.1);
            Some(CheckoutState {
                branch: (head.0 && !branch.is_empty()).then(|| branch.to_owned()),
                config: entries,
            })
        })
    }
}

fn js_trim(text: &str) -> &str {
    crate::ported::js_trim(text)
}

/// The fence as the provider client asks it (`fencedCall`), on the real git.
pub struct CoreFence;

impl Fence for CoreFence {
    fn fenced_call(
        &self,
        tool: &str,
        input: &Value,
        fence: &Value,
        cwd: Option<&str>,
    ) -> LocalFuture<Result<Option<Value>, String>> {
        let (tool, input, fence, cwd) = (
            tool.to_owned(),
            input.clone(),
            CallFence::from_json(fence),
            cwd.map(str::to_owned),
        );
        Box::pin(async move {
            Ok(fenced_call(
                &tool,
                &input,
                &fence,
                cwd.as_deref(),
                &ReadCheckout::default(),
            )
            .await)
        })
    }
}

/// A refusal: which rule, what it refused, and what the agent is told.
fn refusal(rule: &str, call: &str, reason: String) -> Value {
    json!({ "rule": rule, "call": call, "reason": reason })
}

/// `fencedCall(tool, input, fence, cwd, git)`: why the fence refuses this call, or `None`.
pub async fn fenced_call(
    tool: &str,
    input: &Value,
    fence: &CallFence,
    cwd: Option<&str>,
    git: &dyn FenceGit,
) -> Option<Value> {
    let fields = input.as_object();
    let base = cwd.unwrap_or(&fence.root).to_owned();
    if tool == SHELL_TOOL {
        let command = fields.and_then(|fields| fields.get("command"));
        if let Some(Value::String(command)) = command {
            return shell_refusal(command, fence, &base, git).await;
        }
        if let Some(Value::Array(words)) = command
            && words.iter().all(Value::is_string)
        {
            let words: Vec<String> = words
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect();
            let line = words.join(" ");
            let scope = ShellScope::new(Some(base));
            let commands = vec![ShellCommand {
                words,
                frame: Vec::new(),
                detached: false,
                targets: Vec::new(),
            }];
            return commands_refusal(&commands, &line, fence, &scope, git, 0).await;
        }
        return None;
    }
    if let Some(field) = file_tool_field(tool) {
        let path = fields.and_then(|fields| fields.get(field));
        let Some(Value::String(path)) = path else {
            return None;
        };
        if path.is_empty() {
            return None;
        }
        return write_refusal(&raw_join(&base, path), fence);
    }
    if tool == PATCH_TOOL {
        let text: Option<&str> = match input {
            Value::String(text) => Some(text),
            _ => ["command", "input", "patch"]
                .iter()
                .find_map(|key| fields.and_then(|fields| fields.get(*key)?.as_str())),
        };
        let targets = text.map(patch_targets).unwrap_or_default();
        if targets.is_empty() {
            return Some(refusal(
                "unreadable_patch",
                &utf16_slice(text.unwrap_or_default(), LONGEST_CALL),
                format!(
                    "EO refused this call: it could not tell which files this patch writes, and on this turn a patch may only write inside {}. {FENCE_NOTE}",
                    fence.root
                ),
            ));
        }
        for path in targets {
            if let Some(refused) = write_refusal(&raw_join(&base, &path), fence) {
                return Some(refused);
            }
        }
    }
    None
}

/// The first `units` UTF-16 units of `text`, as `text.slice(0, units)`.
fn utf16_slice(text: &str, units: usize) -> String {
    let encoded: Vec<u16> = text.encode_utf16().collect();
    if encoded.len() <= units {
        return text.to_owned();
    }
    String::from_utf16_lossy(&encoded[..units])
}

/// Why a write to `raw` is refused, or `None` where it lands in the worktree — judged where it
/// really lands, through any link on the way.
fn write_refusal(raw: &str, fence: &CallFence) -> Option<Value> {
    let target = resolve(raw);
    let landing = where_it_lands(raw).ok();
    let root = where_it_lands(&fence.root).unwrap_or_else(|_| resolve(&fence.root));
    if let Some(landing) = &landing
        && inside(&root, landing)
    {
        return None;
    }
    Some(outside(&target, fence, landing.as_deref()))
}

/// The most links the fence follows for one path before calling it unknowable.
const MOST_LINKS: usize = 40;

/// `whereItLands(path)`: where a path really is, every link in it followed (a dangling one
/// included), walked a component at a time as the kernel walks it; an error where it cannot be
/// told (a link loop, no access).
pub fn where_it_lands(path: &str) -> Result<String, String> {
    // Windows: the path made absolute as Node's win32 `path.resolve` makes it, then the
    // filesystem's own spelling of it, which follows every link on the way.
    if cfg!(windows) {
        return canonical(&crate::node_path::win32::resolve(&[path]));
    }
    let start = if is_absolute(path) {
        path.to_owned()
    } else {
        raw_join(&current_dir(), path)
    };
    let mut current = "/".to_owned();
    let mut pending: std::collections::VecDeque<String> =
        components(&start[root_length(&start)..]).into();
    let mut links = 0;
    while let Some(part) = pending.pop_front() {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            current = dirname(&current);
            continue;
        }
        let next = join2(&current, &part);
        let is_link = match std::fs::symlink_metadata(&next) {
            Ok(metadata) => metadata.file_type().is_symlink(),
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) =>
            {
                false
            }
            Err(error) => return Err(error.to_string()),
        };
        if !is_link {
            current = next;
            continue;
        }
        links += 1;
        if links > MOST_LINKS {
            return Err(format!("more than {MOST_LINKS} links"));
        }
        let target = std::fs::read_link(&next)
            .map_err(|error| error.to_string())?
            .to_string_lossy()
            .into_owned();
        let parts = components(&target[root_length(&target)..]);
        if is_absolute(&target) {
            current = "/".to_owned();
        }
        for part in parts.into_iter().rev() {
            pending.push_front(part);
        }
    }
    canonical(&current)
}

/// The length of a path's root: `/` for an absolute one, nothing for a relative one.
fn root_length(path: &str) -> usize {
    usize::from(path.starts_with('/'))
}

fn is_absolute(path: &str) -> bool {
    if cfg!(windows) {
        return crate::node_path::win32::is_absolute(path);
    }
    path.starts_with('/')
}

fn current_dir() -> String {
    std::env::current_dir()
        .map(|dir| dir.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "/".to_owned())
}

/// `path.join(a, b)`.
fn join2(a: &str, b: &str) -> String {
    super::paths::join(&[a, b])
}

/// `path.resolve(path)`.
fn resolve(path: &str) -> String {
    if cfg!(windows) {
        return crate::node_path::win32::resolve(&[path]);
    }
    if is_absolute(path) {
        normalize(path)
    } else {
        super::paths::resolve(&current_dir(), path)
    }
}

/// `path.relative(from, to)` on POSIX.
fn relative(from: &str, to: &str) -> String {
    if cfg!(windows) {
        return crate::node_path::win32::relative(from, to);
    }
    let from = resolve(from);
    let to = resolve(to);
    if from == to {
        return String::new();
    }
    let from_parts: Vec<&str> = from.split('/').filter(|part| !part.is_empty()).collect();
    let to_parts: Vec<&str> = to.split('/').filter(|part| !part.is_empty()).collect();
    let common = from_parts
        .iter()
        .zip(&to_parts)
        .take_while(|(a, b)| a == b)
        .count();
    let mut out: Vec<&str> = vec![".."; from_parts.len() - common];
    out.extend(&to_parts[common..]);
    out.join("/")
}

/// The same path as the filesystem spells it: its deepest existing part through `realpath`,
/// the rest as it is.
fn canonical(path: &str) -> Result<String, String> {
    let mut existing = path.to_owned();
    let mut rest: Vec<String> = Vec::new();
    loop {
        match std::fs::canonicalize(&existing) {
            Ok(real) => {
                let real = without_verbatim(&real.to_string_lossy());
                let mut parts: Vec<&str> = vec![real.as_str()];
                parts.extend(rest.iter().map(String::as_str));
                return Ok(super::paths::join(&parts));
            }
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) =>
            {
                let parent = dirname(&existing);
                if parent == existing {
                    return Ok(path.to_owned());
                }
                rest.insert(0, basename_of(&existing));
                existing = parent;
            }
            Err(error) => return Err(error.to_string()),
        }
    }
}

/// A path as `realpathSync.native` prints it: Windows' `canonicalize` answers in the verbatim
/// form (`\\?\C:\x`, `\\?\UNC\server\share`), which no path the fence is compared with is in.
fn without_verbatim(path: &str) -> String {
    if let Some(share) = path.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{share}");
    }
    path.strip_prefix(r"\\?\").unwrap_or(path).to_owned()
}

/// `path.basename(path)`.
fn basename_of(path: &str) -> String {
    if cfg!(windows) {
        return crate::node_path::win32::basename(path).to_owned();
    }
    path.trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .to_owned()
}

/// A path's components, split on `/` only: a backslash is a name's on POSIX. The empty parts a
/// run of separators leaves are skipped by the walk.
fn components(path: &str) -> Vec<String> {
    path.split('/').map(str::to_owned).collect()
}

/// `relative` under `base`, as text, with nothing collapsed.
fn raw_join(base: &str, relative: &str) -> String {
    if is_absolute(relative) {
        relative.to_owned()
    } else {
        format!("{base}/{relative}")
    }
}

/// Whether `dir` really is in the worktree, through any link on the way.
fn really_inside(root: &str, dir: &str) -> bool {
    if !inside(root, &resolve(dir)) {
        return false;
    }
    let Ok(landing) = where_it_lands(dir) else {
        return false;
    };
    let real_root = where_it_lands(root).unwrap_or_else(|_| resolve(root));
    inside(&real_root, &landing)
}

fn outside(target: &str, fence: &CallFence, landing: Option<&str>) -> Value {
    let place = match landing {
        None => ", or EO cannot tell where it lands".to_owned(),
        Some(landing) if landing == target => String::new(),
        Some(landing) => format!(" (through a link, it is `{landing}`)"),
    };
    refusal(
        "write_outside_worktree",
        target,
        format!(
            "EO refused this call: on this turn files may only be written inside the item's worktree, {}, and `{target}` is outside it{place}. {FENCE_NOTE}",
            fence.root
        ),
    )
}

/// Whether `target` is `root` or under it, as paths.
fn inside(root: &str, target: &str) -> bool {
    let rel = relative(&resolve(root), target);
    let up = if cfg!(windows) { "..\\" } else { "../" };
    rel.is_empty() || (rel != ".." && !rel.starts_with(up) && !is_absolute(&rel))
}

static PATCH_LINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\*\*\* (?:Add File|Update File|Delete File|Move to): ([^\n\r\u{2028}\u{2029}]+)$")
        .unwrap_or_else(|error| panic!("{error}"))
});

/// `patchTargets(text)`: the files a patch in Codex's format adds, updates, deletes or moves to.
pub fn patch_targets(text: &str) -> Vec<String> {
    text.split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .filter_map(|line| PATCH_LINE.captures(line))
        .filter_map(|captures| {
            captures
                .get(1)
                .map(|target| js_trim(target.as_str()).to_owned())
        })
        .collect()
}

/// `shellRefusal(command, fence, cwd, git)`: the fence's answer to one command line.
pub async fn shell_refusal(
    command: &str,
    fence: &CallFence,
    cwd: &str,
    git: &dyn FenceGit,
) -> Option<Value> {
    let scope = ShellScope::new(Some(cwd.to_owned()));
    let line: Vec<char> = command.chars().collect();
    let commands = parse_commands(&line, &[], &scope.frames);
    commands_refusal(&commands, command, fence, &scope, git, 0).await
}

/// How deep `sh -c '…'` and `eval` are read into.
const DEEPEST_NESTING: usize = 4;

/// Where each part of a shell is as a line runs (`ShellScope`).
struct ShellScope {
    base: Option<String>,
    /// Each frame's own directory, keyed by its path, once it has moved.
    dirs: RefCell<HashMap<String, Option<String>>>,
    /// Variables the line has set or exported, shared with every nested shell.
    exported: Rc<RefCell<HashSet<String>>>,
    /// Hands out frame ids, shared with every parse of this line.
    frames: Rc<Cell<usize>>,
    /// The earlier command that may have changed git's configuration or branch.
    git_changed: Rc<RefCell<Option<String>>>,
}

impl ShellScope {
    fn new(base: Option<String>) -> Self {
        Self {
            base,
            dirs: RefCell::new(HashMap::new()),
            exported: Rc::new(RefCell::new(HashSet::new())),
            frames: Rc::new(Cell::new(1)),
            git_changed: Rc::new(RefCell::new(None)),
        }
    }

    /// `dirIn(scope, frame)`.
    fn dir_in(&self, frame: &[usize]) -> Option<String> {
        let dirs = self.dirs.borrow();
        for depth in (0..=frame.len()).rev() {
            if let Some(dir) = dirs.get(&frame_key(&frame[..depth])) {
                return dir.clone();
            }
        }
        self.base.clone()
    }
}

fn frame_key(frame: &[usize]) -> String {
    frame
        .iter()
        .map(usize::to_string)
        .collect::<Vec<_>>()
        .join(".")
}

/// Programs that set a variable for the commands after them.
const EXPORTING: [&str; 5] = ["export", "declare", "typeset", "readonly", "local"];

/// The shells whose `-c` script is read as commands too.
const SHELLS: [&str; 5] = ["sh", "bash", "zsh", "dash", "ksh"];

type Refused<'a> = Pin<Box<dyn Future<Output = Option<Value>> + 'a>>;

fn commands_refusal<'a>(
    commands: &'a [ShellCommand],
    line: &'a str,
    fence: &'a CallFence,
    scope: &'a ShellScope,
    git: &'a dyn FenceGit,
    depth: usize,
) -> Refused<'a> {
    Box::pin(async move {
        let call = if line.encode_utf16().count() > LONGEST_CALL {
            format!("{}…", utf16_slice(line, LONGEST_CALL))
        } else {
            line.to_owned()
        };
        for command in commands {
            let (argv, assigned, chdir) = without_prefixes(&command.words);
            let here = scope.dir_in(&command.frame);
            let dir = match &chdir {
                None => here.clone(),
                Some(chdir) => moved(here.as_deref(), Some(chdir)),
            };
            let program = basename(argv.first().map_or("", String::as_str));
            if argv.is_empty() {
                scope.exported.borrow_mut().extend(assigned.iter().cloned());
            }
            if EXPORTING.contains(&program.as_str()) {
                for arg in &argv[1..] {
                    if !arg.starts_with('-') {
                        let name = arg.split('=').next().unwrap_or(arg);
                        scope.exported.borrow_mut().insert(name.to_owned());
                    }
                }
            }
            let mut environment = assigned.clone();
            environment.extend(scope.exported.borrow().iter().cloned());
            let rest: &[String] = argv.get(1..).unwrap_or_default();
            if program == "cd" || program == "pushd" || program == "popd" {
                let to = if program == "popd" {
                    None
                } else {
                    rest.iter()
                        .find(|arg| !arg.starts_with('-') || *arg == "-")
                        .cloned()
                };
                let moved_to = if command.detached {
                    None
                } else {
                    moved(here.as_deref(), to.as_deref())
                };
                scope
                    .dirs
                    .borrow_mut()
                    .insert(frame_key(&command.frame), moved_to);
            } else if program == "git" {
                let changed = scope.git_changed.borrow().clone();
                if let Some(rule) = git_refusal(
                    rest,
                    fence,
                    dir.as_deref(),
                    &environment,
                    git,
                    changed.is_some(),
                )
                .await
                {
                    return Some(refusal(
                        rule,
                        &call,
                        push_reason(rule, fence, changed.as_deref()),
                    ));
                }
            } else if program == "gh" {
                if is_pr_merge(rest) {
                    return Some(refusal(
                        "pr_merge",
                        &call,
                        format!(
                            "EO refused this call: `gh pr merge` is refused on this turn, because merging a pull request is EO's to do. {FENCE_NOTE}"
                        ),
                    ));
                }
            } else if depth < DEEPEST_NESTING && program == "eval" {
                let text: Vec<char> = rest.join(" ").chars().collect();
                let nested = parse_commands(&text, &command.frame, &scope.frames);
                if let Some(refused) =
                    commands_refusal(&nested, line, fence, scope, git, depth + 1).await
                {
                    return Some(refused);
                }
            } else if depth < DEEPEST_NESTING
                && SHELLS.contains(&program.as_str())
                && let Some(script) = shell_script(rest)
            {
                let child = ShellScope {
                    base: dir.clone(),
                    dirs: RefCell::new(HashMap::new()),
                    exported: Rc::clone(&scope.exported),
                    frames: Rc::clone(&scope.frames),
                    git_changed: Rc::clone(&scope.git_changed),
                };
                let text: Vec<char> = script.chars().collect();
                let nested = parse_commands(&text, &[], &child.frames);
                if let Some(refused) =
                    commands_refusal(&nested, line, fence, &child, git, depth + 1).await
                {
                    return Some(refused);
                }
            }
            if scope.git_changed.borrow().is_none() && changes_git(&program, rest, &command.targets)
            {
                *scope.git_changed.borrow_mut() = Some(command.words.join(" "));
            }
        }
        None
    })
}

/// git subcommands that change what a later push would meet.
const GIT_STATE_CHANGING: [&str; 9] = [
    "checkout",
    "switch",
    "update-ref",
    "init",
    "clone",
    "worktree",
    "submodule",
    "filter-branch",
    "replace",
];
/// `git config` options that only read.
const CONFIG_READING: [&str; 8] = [
    "--get",
    "--get-all",
    "--get-regexp",
    "--get-urlmatch",
    "--get-color",
    "--get-colorbool",
    "-l",
    "--list",
];
/// `git config` options that write.
const CONFIG_WRITING: [&str; 8] = [
    "--unset",
    "--unset-all",
    "--add",
    "--replace-all",
    "--rename-section",
    "--remove-section",
    "--edit",
    "-e",
];
/// `git remote` subcommands that only read.
const REMOTE_READING: [&str; 2] = ["show", "get-url"];
/// Programs that read the files they are given and write none.
const READING_PROGRAMS: [&str; 23] = [
    "cat", "less", "more", "head", "tail", "grep", "egrep", "fgrep", "rg", "ls", "stat", "wc",
    "file", "diff", "cmp", "test", "[", "echo", "printf", "cd", "pushd", "realpath", "readlink",
];

/// `git branch` options that change an upstream, a name or the current branch's ref.
fn branch_changing(arg: &str) -> bool {
    matches!(
        arg,
        "-u" | "--set-upstream-to"
            | "--set-upstream"
            | "--unset-upstream"
            | "-t"
            | "--track"
            | "-m"
            | "-M"
            | "--move"
            | "-c"
            | "-C"
            | "--copy"
            | "--edit-description"
    ) || ((arg.starts_with("--set-upstream-to=") || arg.starts_with("--track="))
        && !arg.contains(['\n', '\r', '\u{2028}', '\u{2029}']))
}

static GIT_CONFIG_PATH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(^|[/\\])\.git([/\\]|$)|\.gitconfig|(^|[/\\])git[/\\]config$")
        .unwrap_or_else(|error| panic!("{error}"))
});

/// `changesGit(program, args, targets)`: whether a command may change what a later push in the
/// same call meets. Conservative: a command it cannot tell about, it counts.
fn changes_git(program: &str, args: &[String], targets: &[String]) -> bool {
    if targets
        .iter()
        .any(|target| GIT_CONFIG_PATH.is_match(target))
    {
        return true;
    }
    if program == "git" {
        let mut index = 0;
        while index < args.len() && args[index].starts_with('-') {
            index += if GIT_VALUE_OPTIONS.contains(&args[index].as_str()) {
                2
            } else {
                1
            };
        }
        let subcommand = args.get(index).map_or("", String::as_str);
        let rest: &[String] = args.get(index + 1..).unwrap_or_default();
        let positional: Vec<&str> = rest
            .iter()
            .filter(|arg| !arg.starts_with('-'))
            .map(String::as_str)
            .collect();
        if GIT_STATE_CHANGING.contains(&subcommand) {
            return true;
        }
        if subcommand == "config" {
            if rest
                .iter()
                .any(|arg| CONFIG_READING.contains(&arg.as_str()))
                || positional.first() == Some(&"get")
                || positional.first() == Some(&"list")
            {
                return false;
            }
            return rest
                .iter()
                .any(|arg| CONFIG_WRITING.contains(&arg.as_str()))
                || positional.len() != 1;
        }
        if subcommand == "remote" {
            return !positional.is_empty() && !REMOTE_READING.contains(&positional[0]);
        }
        if subcommand == "branch" {
            return rest.iter().any(|arg| branch_changing(arg));
        }
        if subcommand == "symbolic-ref" {
            return positional.len() >= 2
                || rest.iter().any(|arg| arg == "-d" || arg == "--delete");
        }
        return false;
    }
    if READING_PROGRAMS.contains(&program) {
        return false;
    }
    args.iter().any(|arg| GIT_CONFIG_PATH.is_match(arg))
}

/// `moved(from, to)`: where `cd <to>` leaves a shell that was at `from`; `None` where that
/// cannot be told without running it.
fn moved(from: Option<&str>, to: Option<&str>) -> Option<String> {
    let (Some(from), Some(to)) = (from, to) else {
        return None;
    };
    if to == "-" || to.contains('$') || to.contains('`') {
        return None;
    }
    if to == "~" {
        return Some(home_dir());
    }
    if let Some(rest) = to.strip_prefix("~/") {
        return Some(raw_join(&home_dir(), rest));
    }
    if to.starts_with('~') {
        return None;
    }
    Some(raw_join(from, to))
}

/// `os.homedir()`.
fn home_dir() -> String {
    std::env::var("HOME")
        .ok()
        .filter(|home| !home.is_empty())
        .unwrap_or_else(|| "/".to_owned())
}

/// `pushReason(rule, fence, gitChangedBy)`.
fn push_reason(rule: &str, fence: &CallFence, git_changed_by: Option<&str>) -> String {
    let branch = fence.push_branch.as_deref().unwrap_or_default();
    let root = &fence.root;
    match rule {
        "push_on_review" => format!(
            "EO refused this call: this turn may not push at all — EO pushes the item's branch itself. {FENCE_NOTE}"
        ),
        "push_forced" => format!(
            "EO refused this call: on this turn `git push` may only overwrite with `--force-with-lease`, so a bare `--force`, `-f` or a `+refspec` is refused. {FENCE_NOTE}"
        ),
        "push_without_lease" => format!(
            "EO refused this call: on this turn `git push` is only allowed as `git push --force-with-lease` to the item's own branch, {branch}, and only when an engine note says the remote branch diverged — otherwise EO does the pushing. {FENCE_NOTE}"
        ),
        "push_outside_worktree" => format!(
            "EO refused this call: on this turn `git push` may only be run in the item's worktree, {root}, and this one runs elsewhere, in another repository, or somewhere EO cannot tell. {FENCE_NOTE}"
        ),
        "push_after_git_change" => format!(
            "EO refused this call: an earlier command in it (`{}`) may change git's configuration, remotes or checked-out branch, so EO cannot check where this push goes before the call runs. Run the push as a call of its own. {FENCE_NOTE}",
            git_changed_by.unwrap_or_default()
        ),
        "push_reconfigured" => format!(
            "EO refused this call: this push changes git's configuration for itself — with `-c`, `--config-env` or a `GIT_*` variable set on the command or earlier in it — which can change what a push sends, and EO cannot see it. Push without the override. {FENCE_NOTE}"
        ),
        "push_unverified" => format!(
            "EO refused this call: this push leaves its destination for git to work out, and EO could not establish from this checkout's branch and configuration that it is {branch}. Name the destination instead: `git push --force-with-lease <remote> HEAD:refs/heads/{branch}`. {FENCE_NOTE}"
        ),
        _ => format!(
            "EO refused this call: on this turn `git push` may only update the item's own branch, {branch}, and this push names another branch or more than one. {FENCE_NOTE}"
        ),
    }
}

/// `shellScript(args)`: the script a shell is handed with `-c`, or `None`.
fn shell_script(args: &[String]) -> Option<String> {
    for (index, word) in args.iter().enumerate() {
        if !word.starts_with('-') || word.starts_with("--") {
            return None;
        }
        if word[1..].contains('c') {
            return args.get(index + 1).cloned();
        }
    }
    None
}

/// Words before the program that do not change which program runs.
const TRANSPARENT: [&str; 11] = [
    "{", "}", "(", "!", "then", "do", "else", "elif", "if", "while", "until",
];

/// Programs that run the rest of their words as a command, and those of their options that take
/// a value.
fn wrapper_options(program: &str) -> Option<&'static [&'static str]> {
    Some(match program {
        "env" => &["-u", "--unset", "-C", "--chdir", "-S", "--split-string"],
        "sudo" => &[
            "-u", "-g", "-h", "-p", "-C", "-D", "-r", "-t", "-U", "-T", "--user", "--group",
            "--chdir",
        ],
        "xargs" => &[
            "-I",
            "-n",
            "-L",
            "-P",
            "-d",
            "-E",
            "-s",
            "-a",
            "--max-args",
            "--max-lines",
            "--max-procs",
            "--delimiter",
            "--arg-file",
        ],
        "time" => &["-f", "-o", "--format", "--output"],
        "nohup" | "command" | "builtin" => &[],
        "exec" => &["-a"],
        "nice" => &["-n", "--adjustment"],
        "timeout" => &["-s", "-k", "--signal", "--kill-after"],
        _ => return None,
    })
}

/// Whether `word` is `NAME=…`, and the name.
fn assignment(word: &str) -> Option<&str> {
    let name_end = word.find('=')?;
    let name = &word[..name_end];
    let mut chars = name.chars();
    let first = chars.next()?;
    ((first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_'))
    .then_some(name)
}

/// `withoutPrefixes(words)`: the program and its arguments, the names assigned for it, and
/// `env -C`'s directory.
fn without_prefixes(words: &[String]) -> (Vec<String>, Vec<String>, Option<String>) {
    let mut assigned: Vec<String> = Vec::new();
    let mut chdir: Option<String> = None;
    let mut index = 0;
    while index < words.len() {
        let word = &words[index];
        if let Some(name) = assignment(word) {
            assigned.push(name.to_owned());
            index += 1;
            continue;
        }
        if TRANSPARENT.contains(&word.as_str()) {
            index += 1;
            continue;
        }
        let wrapper = basename(word);
        let Some(valued) = wrapper_options(&wrapper) else {
            break;
        };
        index += 1;
        while index < words.len() {
            let option = &words[index];
            if !option.starts_with('-') || option == "-" {
                break;
            }
            index += 1;
            if option == "--" {
                break;
            }
            let (name, value) = match option.find('=') {
                Some(at) => (&option[..at], Some(option[at + 1..].to_owned())),
                None if valued.contains(&option.as_str()) => {
                    let value = words.get(index).cloned().unwrap_or_default();
                    index += 1;
                    (option.as_str(), Some(value))
                }
                None => (option.as_str(), None),
            };
            if wrapper == "env"
                && (name == "-C" || name == "--chdir")
                && let Some(value) = value
            {
                chdir = Some(value);
            }
        }
        if wrapper == "timeout" && index < words.len() {
            index += 1;
        }
    }
    (words[index.min(words.len())..].to_vec(), assigned, chdir)
}

/// A program's name: its last path part, without `.exe`.
fn basename(program: &str) -> String {
    let name = program
        .rfind(['/', '\\'])
        .map_or(program, |slash| &program[slash + 1..]);
    let cut = name.len().saturating_sub(4);
    if name.len() >= 4 && name.is_char_boundary(cut) && name[cut..].eq_ignore_ascii_case(".exe") {
        name[..cut].to_owned()
    } else {
        name.to_owned()
    }
}

/// git's own options before the subcommand that take a value as the next word.
const GIT_VALUE_OPTIONS: [&str; 8] = [
    "-C",
    "-c",
    "--git-dir",
    "--work-tree",
    "--namespace",
    "--config-env",
    "--exec-path",
    "--super-prefix",
];
/// Those that point git at another repository or checkout.
const GIT_RELOCATING: [&str; 3] = ["--git-dir", "--work-tree", "--namespace"];
/// Those that change git's configuration for this one command.
const GIT_CONFIGURING: [&str; 2] = ["-c", "--config-env"];
/// Environment variables that point git elsewhere, set on the command itself.
const GIT_RELOCATING_ENV: [&str; 6] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_COMMON_DIR",
    "GIT_NAMESPACE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
];

static GIT_HARMLESS_ENV: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^GIT_(TRACE[A-Za-z0-9_]*|TERMINAL_PROMPT|PAGER|EDITOR|ASKPASS|SSH|SSH_COMMAND|AUTHOR_[A-Za-z0-9_]+|COMMITTER_[A-Za-z0-9_]+|MERGE_AUTOEDIT|PROGRESS_DELAY)$")
        .unwrap_or_else(|error| panic!("{error}"))
});

/// Where a push runs.
struct PushPlace {
    dir: Option<String>,
    relocated: bool,
    configured: bool,
    git_changed: bool,
}

/// `gitRefusal(args, fence, dir, assigned, git, gitChanged)`: which rule refuses this `git …`.
async fn git_refusal(
    args: &[String],
    fence: &CallFence,
    dir: Option<&str>,
    assigned: &[String],
    git: &dyn FenceGit,
    git_changed: bool,
) -> Option<&'static str> {
    let mut index = 0;
    let mut relocated = assigned
        .iter()
        .any(|name| GIT_RELOCATING_ENV.contains(&name.as_str()));
    let mut configured = assigned.iter().any(|name| {
        name.starts_with("GIT_")
            && !GIT_RELOCATING_ENV.contains(&name.as_str())
            && !GIT_HARMLESS_ENV.is_match(name)
    });
    let mut at = dir.map(str::to_owned);
    while index < args.len() && args[index].starts_with('-') {
        let option = &args[index];
        let name = option
            .split_once('=')
            .map_or(option.as_str(), |(name, _)| name);
        if GIT_RELOCATING.contains(&name) {
            relocated = true;
        }
        if GIT_CONFIGURING.contains(&name) {
            configured = true;
        }
        if option == "-C" {
            at = moved(at.as_deref(), args.get(index + 1).map(String::as_str));
        }
        index += if GIT_VALUE_OPTIONS.contains(&option.as_str()) {
            2
        } else {
            1
        };
    }
    if args.get(index).map(String::as_str) != Some("push") {
        return None;
    }
    let Some(branch) = &fence.push_branch else {
        return Some("push_on_review");
    };
    push_refusal(
        &args[index + 1..],
        branch,
        &fence.root,
        PushPlace {
            dir: at,
            relocated,
            configured,
            git_changed,
        },
        git,
    )
    .await
}

/// Push options that update refs other than the one named, or remove one.
const WIDE_PUSH: [&str; 7] = [
    "--all",
    "--branches",
    "--mirror",
    "--tags",
    "--follow-tags",
    "--delete",
    "--prune",
];
/// Push options that take a value as the next word.
const PUSH_VALUE_OPTIONS: [&str; 4] = ["-o", "--push-option", "--receive-pack", "--exec"];

static REMOTE_MIRROR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^remote\.[^\n\r\u{2028}\u{2029}]+\.mirror$")
        .unwrap_or_else(|error| panic!("{error}"))
});
static REMOTE_PUSH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^remote\.[^\n\r\u{2028}\u{2029}]+\.push$")
        .unwrap_or_else(|error| panic!("{error}"))
});

async fn push_refusal(
    args: &[String],
    branch: &str,
    root: &str,
    place: PushPlace,
    git: &dyn FenceGit,
) -> Option<&'static str> {
    let mut lease = false;
    let mut forced = false;
    let mut wide = false;
    let mut repository_named = false;
    let mut positional: Vec<&str> = Vec::new();
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        if arg == "--" {
            positional.extend(args[index + 1..].iter().map(String::as_str));
            break;
        }
        if arg == "--force" {
            forced = true;
        } else if arg == "--force-with-lease" || arg.starts_with("--force-with-lease=") {
            lease = true;
        } else if arg == "--no-force-with-lease" {
            lease = false;
        } else if WIDE_PUSH.contains(&arg) {
            wide = true;
        } else if arg == "--repo" {
            repository_named = true;
            index += 1;
        } else if arg.starts_with("--repo=") {
            repository_named = true;
        } else if PUSH_VALUE_OPTIONS.contains(&arg) {
            index += 1;
        } else if arg.starts_with("--") {
            // Another long option.
        } else if arg.starts_with('-') && arg.chars().count() > 1 {
            let flags: Vec<char> = arg.chars().collect();
            for (at, flag) in flags.iter().enumerate().skip(1) {
                match flag {
                    'f' => forced = true,
                    'd' => wide = true,
                    'o' => {
                        if at == flags.len() - 1 {
                            index += 1;
                        }
                        break;
                    }
                    _ => {}
                }
            }
        } else {
            positional.push(arg);
        }
        index += 1;
    }
    let refspecs: Vec<&str> = if repository_named {
        positional
    } else {
        positional.into_iter().skip(1).collect()
    };
    if forced || refspecs.iter().any(|refspec| refspec.starts_with('+')) {
        return Some("push_forced");
    }
    if wide {
        return Some("push_elsewhere");
    }
    if !lease {
        return Some("push_without_lease");
    }
    let dir = match (&place.dir, place.relocated) {
        (Some(dir), false) if really_inside(root, dir) => dir.clone(),
        _ => return Some("push_outside_worktree"),
    };
    if place.configured {
        return Some("push_reconfigured");
    }
    if place.git_changed {
        return Some("push_after_git_change");
    }
    for refspec in &refspecs {
        match refspec.find(':') {
            None => {
                if *refspec != "HEAD" && branch_name(refspec) != branch {
                    return Some("push_elsewhere");
                }
            }
            Some(0) => return Some("push_elsewhere"),
            Some(colon) => {
                if branch_name(&refspec[colon + 1..]) != branch {
                    return Some("push_elsewhere");
                }
            }
        }
    }
    let Some(state) = git.state(&dir).await else {
        return Some("push_unverified");
    };
    if state
        .config
        .iter()
        .any(|(key, values)| REMOTE_MIRROR.is_match(key) && values.iter().any(|v| is_true(v)))
    {
        return Some("push_elsewhere");
    }
    if state.get("push.followtags").iter().any(|v| is_true(v)) {
        return Some("push_elsewhere");
    }
    let implicit = refspecs.is_empty() || refspecs.iter().any(|refspec| !refspec.contains(':'));
    if !implicit {
        return None;
    }
    if state
        .config
        .iter()
        .any(|(key, _)| REMOTE_PUSH.is_match(key))
    {
        return Some("push_unverified");
    }
    if state.branch.as_deref() != Some(branch) {
        return (refspecs.is_empty() || refspecs.contains(&"HEAD")).then_some("push_unverified");
    }
    if !refspecs.is_empty() {
        return None;
    }
    let push_default = state
        .get("push.default")
        .last()
        .map_or("simple", String::as_str);
    let merge_key = format!("branch.{branch}.merge");
    let upstream = state.get(&merge_key).last().map(String::as_str);
    match push_default {
        "current" => None,
        "simple" => (!(upstream.is_none() || upstream.map(branch_name) == Some(branch)))
            .then_some("push_unverified"),
        "upstream" | "tracking" => {
            (upstream.map(branch_name) != Some(branch)).then_some("push_unverified")
        }
        _ => Some("push_unverified"),
    }
}

fn branch_name(reference: &str) -> &str {
    reference.strip_prefix("refs/heads/").unwrap_or(reference)
}

/// git's spelling of true; a key with no value at all is true as well.
fn is_true(value: &str) -> bool {
    matches!(
        js_trim(value).to_lowercase().as_str(),
        "" | "true" | "yes" | "on" | "1"
    )
}

/// gh's options before the subcommand that take a value as the next word.
const GH_VALUE_OPTIONS: [&str; 3] = ["-R", "--repo", "--hostname"];

/// Whether `gh …` is `gh pr merge`, with any options between.
fn is_pr_merge(args: &[String]) -> bool {
    let mut words: Vec<&str> = Vec::new();
    let mut index = 0;
    while index < args.len() && words.len() < 2 {
        let arg = args[index].as_str();
        if GH_VALUE_OPTIONS.contains(&arg) {
            index += 1;
        } else if !arg.starts_with('-') {
            words.push(arg);
        }
        index += 1;
    }
    words.first() == Some(&"pr") && words.get(1) == Some(&"merge")
}

/// The index of the `)` closing the `(` at `open`, reading quotes and escapes, or the line's end.
fn closing_paren(line: &[char], open: usize) -> usize {
    let mut depth = 1;
    let mut index = open + 1;
    while index < line.len() {
        let c = line[index];
        if c == '\\' {
            index += 1;
        } else if c == '\'' {
            index = index_of(line, '\'', index + 1).unwrap_or(line.len());
        } else if c == '"' {
            index += 1;
            while index < line.len() && line[index] != '"' {
                index += if line[index] == '\\' { 2 } else { 1 };
            }
        } else if c == '(' {
            depth += 1;
        } else if c == ')' {
            depth -= 1;
            if depth == 0 {
                return index;
            }
        }
        index += 1;
    }
    line.len()
}

/// The index of the backtick closing the one before `from`, reading escapes, or the line's end.
fn closing_backtick(line: &[char], from: usize) -> usize {
    let mut index = from;
    while index < line.len() {
        if line[index] == '\\' {
            index += 1;
        } else if line[index] == '`' {
            return index;
        }
        index += 1;
    }
    line.len()
}

fn index_of(line: &[char], wanted: char, from: usize) -> Option<usize> {
    (from..line.len()).find(|&index| line[index] == wanted)
}

/// `line.slice(start, end)`, clamped as JavaScript clamps it.
fn slice(line: &[char], start: usize, end: usize) -> String {
    let end = end.min(line.len());
    if start >= end {
        return String::new();
    }
    line[start..end].iter().collect()
}

/// One simple command: its words, the shell frame it runs in, whether it runs in a pipeline or
/// the background, and the files its redirections name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellCommand {
    pub words: Vec<String>,
    pub frame: Vec<usize>,
    pub detached: bool,
    pub targets: Vec<String>,
}

/// The commands a heredoc's body runs: its `$(…)` and backticks.
fn substitutions_in(text: &[char], frame: &[usize], frames: &Cell<usize>) -> Vec<ShellCommand> {
    let mut commands = Vec::new();
    let mut index = 0;
    while index < text.len() {
        let c = text[index];
        if c == '\\' {
            index += 1;
        } else if c == '$' && text.get(index + 1) == Some(&'(') {
            let end = closing_paren(text, index + 1);
            let inner: Vec<char> =
                text[(index + 2).min(text.len())..end.max(index + 2).min(text.len())].to_vec();
            commands.extend(parse_commands(&inner, &next_frame(frame, frames), frames));
            index = end;
        } else if c == '`' {
            let end = closing_backtick(text, index + 1);
            let inner: Vec<char> = text[(index + 1).min(text.len())..end].to_vec();
            commands.extend(parse_commands(&inner, &next_frame(frame, frames), frames));
            index = end;
        }
        index += 1;
    }
    commands
}

/// `[...frame, frames.next++]`.
fn next_frame(frame: &[usize], frames: &Cell<usize>) -> Vec<usize> {
    let mut next = frame.to_vec();
    next.push(frames.get());
    frames.set(frames.get() + 1);
    next
}

/// `simpleCommands(line)`: the words of the simple commands in a line.
pub fn simple_commands(line: &str) -> Vec<Vec<String>> {
    let chars: Vec<char> = line.chars().collect();
    parse_commands(&chars, &[], &Cell::new(1))
        .into_iter()
        .map(|command| command.words)
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Redirect {
    Target,
    Heredoc,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Ending {
    Sequence,
    Pipe,
    Background,
}

/// `parseCommands(line, frame, frames)`: a command line as the simple commands in it, each as its
/// words with quoting removed and the shell it runs in. Nothing is expanded.
pub fn parse_commands(line: &[char], frame: &[usize], frames: &Cell<usize>) -> Vec<ShellCommand> {
    Parser {
        line,
        frames,
        frame,
        commands: Vec::new(),
        stack: vec![frame.to_vec()],
        words: Vec::new(),
        targets: Vec::new(),
        word: String::new(),
        in_word: false,
        quoted: false,
        redirect: None,
        heredocs: Vec::new(),
        strip_next: false,
        piped: false,
    }
    .parse()
}

struct Parser<'a> {
    line: &'a [char],
    frames: &'a Cell<usize>,
    frame: &'a [usize],
    commands: Vec<ShellCommand>,
    stack: Vec<Vec<usize>>,
    words: Vec<String>,
    targets: Vec<String>,
    word: String,
    in_word: bool,
    quoted: bool,
    redirect: Option<Redirect>,
    heredocs: Vec<(String, bool, bool)>,
    strip_next: bool,
    piped: bool,
}

impl Parser<'_> {
    fn current(&self) -> Vec<usize> {
        self.stack
            .last()
            .cloned()
            .unwrap_or_else(|| self.frame.to_vec())
    }

    fn end_word(&mut self) {
        if !self.in_word {
            return;
        }
        let word = std::mem::take(&mut self.word);
        match self.redirect {
            Some(Redirect::Heredoc) => self.heredocs.push((word, self.strip_next, self.quoted)),
            None => self.words.push(word),
            Some(Redirect::Target) => self.targets.push(word),
        }
        self.redirect = None;
        self.in_word = false;
        self.quoted = false;
    }

    fn end_command(&mut self, ending: Ending) {
        self.end_word();
        self.redirect = None;
        let words = std::mem::take(&mut self.words);
        let targets = std::mem::take(&mut self.targets);
        if !words.is_empty() || !targets.is_empty() {
            self.commands.push(ShellCommand {
                words,
                frame: self.current(),
                detached: self.piped || ending != Ending::Sequence,
                targets,
            });
        }
        self.piped = ending == Ending::Pipe;
    }

    /// A substitution at `open`: its commands listed in a frame of their own, its text kept in
    /// the word.
    fn substitution(&mut self, start: usize, open: usize) -> usize {
        let end = closing_paren(self.line, open);
        let inner: Vec<char> = self.line
            [(open + 1).min(self.line.len())..end.max(open + 1).min(self.line.len())]
            .to_vec();
        let frame = next_frame(&self.current(), self.frames);
        let nested = parse_commands(&inner, &frame, self.frames);
        self.commands.extend(nested);
        self.word.push_str(&slice(self.line, start, end + 1));
        self.in_word = true;
        end
    }

    fn backticks(&mut self, start: usize) -> usize {
        let end = closing_backtick(self.line, start + 1);
        let inner: Vec<char> = self.line[(start + 1).min(self.line.len())..end].to_vec();
        let frame = next_frame(&self.current(), self.frames);
        let nested = parse_commands(&inner, &frame, self.frames);
        self.commands.extend(nested);
        self.word.push_str(&slice(self.line, start, end + 1));
        self.in_word = true;
        end
    }

    fn at(&self, index: usize) -> Option<char> {
        self.line.get(index).copied()
    }

    #[allow(clippy::too_many_lines)]
    fn parse(mut self) -> Vec<ShellCommand> {
        let line = self.line;
        let mut index = 0;
        while index < line.len() {
            let c = line[index];
            if c == '\'' {
                let end = index_of(line, '\'', index + 1).unwrap_or(line.len());
                self.word.push_str(&slice(line, index + 1, end));
                self.in_word = true;
                self.quoted = true;
                index = end;
            } else if c == '"' {
                self.in_word = true;
                self.quoted = true;
                index += 1;
                while index < line.len() && line[index] != '"' {
                    let inner = line[index];
                    if inner == '\\'
                        && index + 1 < line.len()
                        && "\"\\$`\n".contains(line[index + 1])
                    {
                        self.word.push(line[index + 1]);
                        index += 2;
                    } else if inner == '$' && self.at(index + 1) == Some('(') {
                        index = self.substitution(index, index + 1) + 1;
                    } else if inner == '`' {
                        index = self.backticks(index) + 1;
                    } else {
                        self.word.push(inner);
                        index += 1;
                    }
                }
            } else if c == '\\' {
                if index + 1 < line.len() && line[index + 1] != '\n' {
                    self.word.push(line[index + 1]);
                    self.in_word = true;
                    self.quoted = true;
                }
                index += 1;
            } else if c == '#' && !self.in_word {
                index = match index_of(line, '\n', index) {
                    None => line.len(),
                    Some(newline) => newline - 1,
                };
            } else if c == ' ' || c == '\t' {
                self.end_word();
            } else if c == '$' && self.at(index + 1) == Some('(') {
                index = self.substitution(index, index + 1);
            } else if c == '`' {
                index = self.backticks(index);
            } else if (c == '<' || c == '>') && self.at(index + 1) == Some('(') {
                index = self.substitution(index, index + 1);
            } else if c == '<' || c == '>' || (c == '&' && self.at(index + 1) == Some('>')) {
                if self.in_word
                    && !self.quoted
                    && !self.word.is_empty()
                    && self.word.chars().all(|d| d.is_ascii_digit())
                {
                    self.word.clear();
                    self.in_word = false;
                } else {
                    self.end_word();
                }
                if c == '<' && self.at(index + 1) == Some('<') && self.at(index + 2) != Some('<') {
                    index += 1;
                    self.strip_next = self.at(index + 1) == Some('-');
                    if self.strip_next {
                        index += 1;
                    }
                    self.redirect = Some(Redirect::Heredoc);
                } else {
                    while index + 1 < line.len() && "<>&|".contains(line[index + 1]) {
                        index += 1;
                    }
                    self.redirect = Some(Redirect::Target);
                }
            } else if c == '\n' {
                self.end_command(Ending::Sequence);
                for (delimiter, strip, literal) in std::mem::take(&mut self.heredocs) {
                    let mut body: Vec<String> = Vec::new();
                    let mut next = index_of(line, '\n', index + 1);
                    loop {
                        let end = next.unwrap_or(line.len());
                        let text = slice(line, index + 1, end);
                        index = end;
                        let compared = if strip {
                            text.trim_start_matches('\t')
                        } else {
                            text.as_str()
                        };
                        if compared == delimiter {
                            break;
                        }
                        body.push(text);
                        if next.is_none() {
                            break;
                        }
                        next = index_of(line, '\n', index + 1);
                    }
                    if !literal {
                        let text: Vec<char> = body.join("\n").chars().collect();
                        let current = self.current();
                        let found = substitutions_in(&text, &current, self.frames);
                        self.commands.extend(found);
                    }
                }
            } else if c == '&' {
                if self.at(index + 1) == Some('&') {
                    self.end_command(Ending::Sequence);
                    index += 1;
                } else {
                    self.end_command(Ending::Background);
                }
            } else if c == '|' {
                if self.at(index + 1) == Some('|') {
                    self.end_command(Ending::Sequence);
                    index += 1;
                } else {
                    if self.at(index + 1) == Some('&') {
                        index += 1;
                    }
                    self.end_command(Ending::Pipe);
                }
            } else if c == '(' {
                self.end_command(Ending::Sequence);
                let frame = next_frame(&self.current(), self.frames);
                self.stack.push(frame);
            } else if c == ')' {
                self.end_command(Ending::Sequence);
                if self.stack.len() > 1 {
                    self.stack.pop();
                }
            } else if c == ';' {
                self.end_command(Ending::Sequence);
            } else {
                self.word.push(c);
                self.in_word = true;
            }
            index += 1;
        }
        self.end_command(Ending::Sequence);
        self.commands
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_verbatim_path_is_spelled_as_realpath_spells_it() {
        assert_eq!(without_verbatim(r"\\?\C:\work\tree"), r"C:\work\tree");
        assert_eq!(
            without_verbatim(r"\\?\UNC\server\share\x"),
            r"\\server\share\x"
        );
        assert_eq!(without_verbatim("/home/x"), "/home/x");
    }

    #[test]
    fn a_line_is_split_into_the_commands_it_runs() {
        assert_eq!(
            simple_commands("cd sub && git push origin HEAD; echo \"$(git rev-parse HEAD)\""),
            vec![
                vec!["cd".to_owned(), "sub".to_owned()],
                vec![
                    "git".to_owned(),
                    "push".to_owned(),
                    "origin".to_owned(),
                    "HEAD".to_owned()
                ],
                vec!["git".to_owned(), "rev-parse".to_owned(), "HEAD".to_owned()],
                vec!["echo".to_owned(), "$(git rev-parse HEAD)".to_owned()],
            ]
        );
    }

    #[test]
    fn a_patch_names_its_files() {
        assert_eq!(
            patch_targets(
                "*** Begin Patch\n*** Update File: a.ts\r\n*** Add File:  b/c.ts \n*** End Patch"
            ),
            vec!["a.ts".to_owned(), "b/c.ts".to_owned()]
        );
    }
}
