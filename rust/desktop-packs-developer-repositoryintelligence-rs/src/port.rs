//! The Rust port of the pure half of
//! `apps/desktop/src/main/packs/developer/repositoryIntelligence/`: reading a command line as
//! a broad search (`broadSearch.ts`), censusing a run's log (`measurement.ts`), bounding a
//! reason (`sayable.ts`) and the index status machine (`transitions.ts`). The service, the
//! gate, the nudge (which waits on the index) and the agent server stay in TypeScript.
//!
//! A faithful translation: values are read with JS semantics (`eo_js`), so a log row the
//! types never promised (a string where a count was, a payload that is not JSON) adds,
//! concatenates, compares and throws as the original does. Command lines are walked by
//! character: every delimiter the parser looks for is ASCII, so a surrogate pair is never
//! split and the result is the one a walk by UTF-16 code unit gives.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind, is_js_whitespace, lt, number_to_string, number_value, sort};
use regex::Regex;
use serde_json::{Map, Value, json};
use std::sync::LazyLock;

// ── broadSearch.ts ──────────────────────────────────────────────

const SEARCH_PROGRAMS: &[&str] = &[
    "grep", "egrep", "fgrep", "rg", "ripgrep", "ag", "ack", "ack-grep", "find", "fd", "fdfind",
    "ls",
];
const ALWAYS_RECURSIVE: &[&str] = &["rg", "ripgrep", "ag", "ack", "ack-grep", "fd", "fdfind"];
const FILENAME_SEARCH: &[&str] = &["fd", "fdfind"];
const TRANSPARENT: &[&str] = &["env", "time", "command", "nohup", "sudo"];

/// `SHORT_FLAGS_WITH_VALUE[FAMILY[name] ?? "grep"]`, and whether that family is `fd`.
fn short_flags_with_value(program: &str) -> (&'static [&'static str], bool) {
    match program {
        "rg" | "ripgrep" => (
            &[
                "e", "f", "m", "A", "B", "C", "g", "t", "T", "M", "r", "j", "E",
            ],
            false,
        ),
        "ag" | "ack" | "ack-grep" => (&["e", "f", "m", "A", "B", "C", "G"], false),
        "fd" | "fdfind" => (&["e", "t", "E", "d"], true),
        _ => (&["e", "f", "m", "A", "B", "C", "D", "d"], false),
    }
}

const LONG_FLAGS_WITH_VALUE: &[&str] = &[
    "regexp",
    "file",
    "max-count",
    "after-context",
    "before-context",
    "context",
    "include",
    "exclude",
    "exclude-dir",
    "exclude-from",
    "binary-files",
    "devices",
    "directories",
    "label",
    "glob",
    "iglob",
    "type",
    "type-not",
    "replace",
    "max-depth",
    "max-columns",
    "colors",
    "sort",
    "engine",
    "pre",
    "ignore-file",
    "extension",
    "threads",
    "encoding",
    "changed-within",
    "changed-before",
];
const FD_ACTIONS: &[&str] = &["-x", "-X", "--exec", "--exec-batch"];
const FIND_NAME_PREDICATES: &[&str] = &[
    "-name",
    "-iname",
    "-path",
    "-ipath",
    "-wholename",
    "-iwholename",
    "-regex",
    "-iregex",
];
const FIND_ACTIONS: &[&str] = &[
    "-exec", "-execdir", "-ok", "-okdir", "-delete", "-fprint", "-fls",
];
const WRAPPING_SHELLS: &[&str] = &["sh", "bash", "zsh", "ksh", "dash", "ash", "busybox"];
const MAX_SHELL_DEPTH: usize = 3;
const DIRECTORY_CHANGES: &[&str] = &["cd", "pushd", "popd", "chdir"];

fn trim(s: &str) -> &str {
    s.trim_matches(is_js_whitespace)
}

/// `IDENTIFIER`: `/^[A-Za-z_$][A-Za-z0-9_$]*$/`.
fn is_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || c == '$')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
}

/// `/^[A-Za-z]+$/`
fn all_letters(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| c.is_ascii_alphabetic())
}

/// `segmentsOf`: one command line as its separate commands, quote-aware.
fn segments_of(command: &str) -> Vec<String> {
    let chars: Vec<char> = command.chars().collect();
    let (mut segments, mut current, mut quote) = (Vec::new(), String::new(), None);
    let mut index = 0;
    while index < chars.len() {
        let character = chars[index];
        if let Some(q) = quote {
            current.push(character);
            if character == q {
                quote = None;
            }
        } else if character == '"' || character == '\'' {
            quote = Some(character);
            current.push(character);
        } else if character == '\\' && index + 1 < chars.len() {
            index += 1;
            current.push(character);
            current.push(chars[index]);
        } else if matches!(character, '|' | ';' | '&' | '\n') {
            if matches!(character, '|' | '&') && chars.get(index + 1) == Some(&character) {
                index += 1;
            }
            segments.push(std::mem::take(&mut current));
        } else {
            current.push(character);
        }
        index += 1;
    }
    segments.push(current);
    segments.retain(|segment| !trim(segment).is_empty());
    segments
}

/// `tokenize`: one command as words, with its quoting removed.
fn tokenize(segment: &str) -> Vec<String> {
    let chars: Vec<char> = segment.chars().collect();
    let (mut tokens, mut current, mut started, mut quote) =
        (Vec::new(), String::new(), false, None);
    let mut index = 0;
    while index < chars.len() {
        let character = chars[index];
        index += 1;
        if let Some(q) = quote {
            if character == q {
                quote = None;
                continue;
            }
            if q == '"' && character == '\\' && index < chars.len() {
                current.push(chars[index]);
                index += 1;
            } else {
                current.push(character);
            }
            started = true;
        } else if character == '"' || character == '\'' {
            quote = Some(character);
            started = true;
        } else if character == '\\' && index < chars.len() {
            current.push(chars[index]);
            index += 1;
            started = true;
        } else if is_js_whitespace(character) {
            if started {
                tokens.push(std::mem::take(&mut current));
                started = false;
            }
        } else {
            current.push(character);
            started = true;
        }
    }
    if started {
        tokens.push(current);
    }
    tokens
}

/// `programOf`: the program a command runs, and the words after it.
fn program_of(tokens: &[String]) -> Option<(String, Vec<String>)> {
    for (index, token) in tokens.iter().enumerate() {
        // `/^[A-Za-z_][A-Za-z0-9_]*=/`
        if let Some((name, _)) = token.split_once('=')
            && is_identifier(name)
            && !name.contains('$')
        {
            continue;
        }
        let name = token.rsplit('/').next().unwrap_or(token).to_owned();
        if TRANSPARENT.contains(&name.as_str()) {
            continue;
        }
        return Some((name, tokens[index + 1..].to_vec()));
    }
    None
}

/// `Parsed`: a search command's flags and operands, told apart.
struct Parsed {
    operands: Vec<String>,
    flags: Vec<String>,
    explicit_pattern: Option<String>,
}

/// `parseOptions`
fn parse_options(rest: &[String], short_with_value: &[&str]) -> Parsed {
    let mut parsed = Parsed {
        operands: Vec::new(),
        flags: Vec::new(),
        explicit_pattern: None,
    };
    let mut end_of_flags = false;
    let mut index = 0;
    while index < rest.len() {
        let token = &rest[index];
        index += 1;
        if end_of_flags || !token.starts_with('-') || token == "-" {
            parsed.operands.push(token.clone());
            continue;
        }
        if token == "--" {
            end_of_flags = true;
            continue;
        }
        parsed.flags.push(token.clone());
        if let Some(long) = token.strip_prefix("--") {
            if let Some((name, value)) = long.split_once('=') {
                if name == "regexp" {
                    parsed.explicit_pattern = Some(value.to_owned());
                }
                continue;
            }
            if LONG_FLAGS_WITH_VALUE.contains(&long) {
                let value = rest.get(index);
                index += 1;
                if long == "regexp"
                    && let Some(value) = value
                {
                    parsed.explicit_pattern = Some(value.clone());
                }
            }
            continue;
        }
        let bundle = &token[1..];
        let last = bundle.chars().last().map(String::from);
        if let Some(last) = last
            && short_with_value.contains(&last.as_str())
            && all_letters(bundle)
        {
            let value = rest.get(index);
            index += 1;
            if last == "e"
                && let Some(value) = value
            {
                parsed.explicit_pattern = Some(value.clone());
            }
        }
    }
    parsed
}

/// `/^-[A-Za-z]*[letters][A-Za-z]*$/`
fn letter_flag(flag: &str, letters: &[char]) -> bool {
    flag.strip_prefix('-')
        .is_some_and(|rest| all_letters(rest) && rest.contains(letters))
}

/// `isRecursiveGrep`
fn is_recursive_grep(flags: &[String]) -> bool {
    flags.iter().any(|flag| {
        letter_flag(flag, &['r', 'R'])
            || flag == "--recursive"
            || flag == "--dereference-recursive"
            || flag.starts_with("--include")
            || flag.starts_with("--exclude-dir")
            || flag == "--directories=recurse"
    })
}

/// `isRecursiveLs`
fn is_recursive_ls(flags: &[String]) -> bool {
    flags
        .iter()
        .any(|flag| letter_flag(flag, &['R']) || flag == "--recursive")
}

/// `path.replace(/[\\/]+$/, "")`
fn without_trailing_separators(path: &str) -> &str {
    path.trim_end_matches(['\\', '/'])
}

/// `ABSOLUTE`: `/^(?:\/|[A-Za-z]:[\\/])/`.
fn is_absolute(path: &str) -> bool {
    let b = path.as_bytes();
    b.first() == Some(&b'/')
        || (b.len() >= 3
            && b[0].is_ascii_alphabetic()
            && b[1] == b':'
            && matches!(b[2], b'\\' | b'/'))
}

/// `isBroadPath`: is this path the whole checkout, as far as the agent is concerned?
fn is_broad_path(path: &str, root: Option<&str>) -> bool {
    let trimmed = without_trailing_separators(path);
    if root.is_some_and(|root| trimmed == without_trailing_separators(root)) {
        return true;
    }
    if is_absolute(path) {
        return false;
    }
    if matches!(trimmed, "" | "." | "./" | "*" | "**") {
        return true;
    }
    let relative = trimmed.strip_prefix("./").unwrap_or(trimmed);
    let segments: Vec<&str> = relative.split('/').filter(|s| !s.is_empty()).collect();
    segments.len() == 1 && !segments[0].contains('.')
}

/// `isBroadScope`
fn is_broad_scope(operands: &[String], root: Option<&str>) -> bool {
    operands.is_empty() || operands.iter().any(|operand| is_broad_path(operand, root))
}

/// `namedScope`: the paths a search named, checkout-relative.
fn named_scope(operands: &[String], root: Option<&str>) -> Vec<String> {
    let bare = root.map(without_trailing_separators);
    let mut named: Vec<String> = Vec::new();
    for operand in operands {
        let mut path = without_trailing_separators(operand);
        if let Some(bare) = bare
            && let Some(inside) = path.strip_prefix(bare).and_then(|p| p.strip_prefix('/'))
        {
            path = inside;
        }
        let path = path.strip_prefix("./").unwrap_or(path);
        if matches!(path, "" | "." | "*" | "**") || Some(path) == bare {
            return Vec::new();
        }
        if !named.iter().any(|n| n == path) {
            named.push(path.to_owned());
        }
    }
    named
}

/// `symbolNeedle`: the needle, if it reads as a name a symbol index could hold.
fn symbol_needle(pattern: Option<&str>) -> Option<String> {
    let pattern = trim(pattern?);
    let stripped = pattern.strip_prefix('^').unwrap_or(pattern);
    let stripped = trim(stripped.strip_suffix('$').unwrap_or(stripped));
    if stripped.is_empty() {
        return None;
    }
    // `split(/\\\||\|/)`
    let mut parts = Vec::new();
    let mut rest = stripped;
    while let Some(at) = rest.find('|') {
        let cut = if rest[..at].ends_with('\\') {
            at - 1
        } else {
            at
        };
        parts.push(&rest[..cut]);
        rest = &rest[at + 1..];
    }
    parts.push(rest);
    let parts: Vec<&str> = parts
        .into_iter()
        .map(|part| {
            let part = trim(part);
            let part = part.strip_prefix("\\b").unwrap_or(part);
            let part = part.strip_suffix("\\b").unwrap_or(part);
            let part = part
                .strip_suffix("\\(")
                .or_else(|| part.strip_suffix('('))
                .unwrap_or(part);
            trim(part)
        })
        .filter(|part| !part.is_empty())
        .collect();
    if parts.is_empty() || !parts.iter().all(|part| is_identifier(part)) {
        return None;
    }
    Some(parts[0].to_owned())
}

/// `fileNeedle`
fn file_needle(pattern: Option<&str>) -> Option<String> {
    let trimmed = trim(pattern.unwrap_or(""));
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

/// A `BroadSearch`.
fn search(kind: &str, needle: Option<String>, within: Vec<String>) -> Value {
    json!({ "kind": kind, "needle": needle, "within": within })
}

/// Port of `invocationsIn` (`apps/desktop/src/main/packs/developer/repositoryIntelligence/broadSearch.ts:574`).
pub fn invocations_in(command: String) -> Result<Vec<Value>, String> {
    Ok(invocations(&command, 0)
        .into_iter()
        .map(|(name, args)| json!({ "name": name, "args": args }))
        .collect())
}

/// `invocationsInSegments`
fn invocations(command: &str, depth: usize) -> Vec<(String, Vec<String>)> {
    segments_of(command)
        .iter()
        .flat_map(|segment| {
            let Some((name, rest)) = program_of(&tokenize(segment)) else {
                return Vec::new();
            };
            if depth >= MAX_SHELL_DEPTH || !WRAPPING_SHELLS.contains(&name.as_str()) {
                return vec![(name, rest)];
            }
            match wrapped_script(&rest) {
                Some(script) => invocations(&script, depth + 1),
                None => vec![(name, rest)],
            }
        })
        .collect()
}

/// `wrappedScript`: the string a shell was told to run, if it was told to run one.
fn wrapped_script(rest: &[String]) -> Option<String> {
    for (index, token) in rest.iter().enumerate() {
        let bundled = token
            .strip_prefix('-')
            .is_some_and(|flags| all_letters(flags) && flags.contains('c'));
        if token == "-c" || bundled || token == "--command" {
            return rest.get(index + 1).cloned();
        }
    }
    None
}

/// Port of `broadSearchInCommand` (`apps/desktop/src/main/packs/developer/repositoryIntelligence/broadSearch.ts:615`).
pub fn broad_search_in_command(command: String, root: Option<String>) -> Result<Value, String> {
    Ok(broad_search_in_text(&command, root.as_deref()).unwrap_or(Value::Null))
}

fn broad_search_in_text(command: &str, root: Option<&str>) -> Option<Value> {
    for segment in segments_of(command) {
        let Some((name, rest)) = program_of(&tokenize(&segment)) else {
            continue;
        };
        if DIRECTORY_CHANGES.contains(&name.as_str()) {
            return None;
        }
        if let Some(found) = broad_search_in_invocation(&name, &rest, root) {
            return Some(found);
        }
    }
    None
}

/// `broadSearchInInvocation`
fn broad_search_in_invocation(name: &str, rest: &[String], root: Option<&str>) -> Option<Value> {
    if !SEARCH_PROGRAMS.contains(&name) {
        return None;
    }
    if name == "find" {
        return find_search(rest, root);
    }
    if name == "ls" {
        let parsed = parse_options(rest, &[]);
        if !is_recursive_ls(&parsed.flags) || !is_broad_scope(&parsed.operands, root) {
            return None;
        }
        return Some(search("layout", None, named_scope(&parsed.operands, root)));
    }
    let (short, is_fd) = short_flags_with_value(name);
    let parsed = parse_options(rest, short);
    if !ALWAYS_RECURSIVE.contains(&name) && !is_recursive_grep(&parsed.flags) {
        return None;
    }
    if is_fd
        && parsed
            .flags
            .iter()
            .any(|f| FD_ACTIONS.contains(&f.as_str()))
    {
        return None;
    }
    let pattern = parsed
        .explicit_pattern
        .clone()
        .or_else(|| parsed.operands.first().cloned());
    let paths = if parsed.explicit_pattern.is_none() {
        parsed.operands.get(1..).unwrap_or(&[])
    } else {
        &parsed.operands[..]
    };
    if !is_broad_scope(paths, root) {
        return None;
    }
    let within = named_scope(paths, root);
    if FILENAME_SEARCH.contains(&name) {
        return Some(match file_needle(pattern.as_deref()) {
            None => search("layout", None, within),
            needle => search("file", needle, within),
        });
    }
    symbol_needle(pattern.as_deref()).map(|needle| search("symbol", Some(needle), within))
}

/// `findSearch`: paths come first, predicates follow.
fn find_search(rest: &[String], root: Option<&str>) -> Option<Value> {
    let split = rest
        .iter()
        .position(|t| t.starts_with('-'))
        .unwrap_or(rest.len());
    let (paths, predicates) = rest.split_at(split);
    if predicates
        .iter()
        .any(|t| FIND_ACTIONS.contains(&t.as_str()))
        || !is_broad_scope(paths, root)
    {
        return None;
    }
    let within = named_scope(paths, root);
    let Some(at) = predicates
        .iter()
        .position(|t| FIND_NAME_PREDICATES.contains(&t.as_str()))
    else {
        return Some(search("layout", None, within));
    };
    Some(
        match file_needle(predicates.get(at + 1).map(String::as_str)) {
            None => search("layout", None, within),
            needle => search("file", needle, within),
        },
    )
}

/// Port of `broadSearchIn` (`apps/desktop/src/main/packs/developer/repositoryIntelligence/broadSearch.ts:710`).
pub fn broad_search_in(candidate: Value, root: Option<String>) -> Result<Value, String> {
    let candidate = Js::of(&candidate);
    let input = candidate.get("input")?;
    // `asRecord` / `asString`
    let field = |key: &str| match input.kind() {
        Kind::Object(o) => Js::opt(o.get(key)).as_string(),
        _ => None,
    };
    let tool = candidate.get("tool")?;
    let root = root.as_deref();
    let found = if tool.is_str("Bash") {
        field("command").and_then(|command| broad_search_in_text(&command, root))
    } else if tool.is_str("Grep") || tool.is_str("Glob") {
        let path = field("path");
        if path
            .as_deref()
            .is_some_and(|path| !is_broad_path(path, root))
        {
            return Ok(Value::Null);
        }
        let within = named_scope(path.as_slice(), root);
        if tool.is_str("Grep") {
            symbol_needle(field("pattern").as_deref())
                .map(|needle| search("symbol", Some(needle), within))
        } else {
            file_needle(field("pattern").as_deref())
                .map(|needle| search("file", Some(needle), within))
        }
    } else {
        None
    };
    Ok(found.unwrap_or(Value::Null))
}

// ── measurement.ts ──────────────────────────────────────────────

// recorded-literal: the constant REPOSITORY_MCP_SERVER_NAME from @eo/core
const REPOSITORY_MCP_SERVER_NAME: &str = "repo";
// recorded-literal: the constant SEARCH_INTERCEPTION_EVENT from @eo/core
const SEARCH_INTERCEPTION_EVENT: &str = "search_interception";

const KINDS: [&str; 4] = ["index", "search", "read", "other"];
const SEARCH_TOOLS: &[&str] = &["Grep", "Glob", "Search", "file_search"];
const READ_TOOLS: &[&str] = &["Read", "NotebookRead", "read_file", "View"];
const SHELL_TOOLS: &[&str] = &[
    "Bash",
    "command_execution",
    "shell",
    "local_shell",
    "exec_command",
];
const CENSUS_SEARCH_PROGRAMS: &[&str] = &[
    "grep", "egrep", "fgrep", "rg", "ripgrep", "ag", "ack", "ack-grep", "find", "fd", "fdfind",
    "ls", "tree", "locate",
];
const READ_PROGRAMS: &[&str] = &[
    "cat", "head", "tail", "sed", "awk", "less", "more", "bat", "nl", "od", "xxd", "strings",
];
const GIT_SEARCH_SUBCOMMANDS: &[&str] = &["grep", "ls-files"];
const GIT_FLAGS_WITH_VALUE: &[&str] = &[
    "-C",
    "-c",
    "--git-dir",
    "--work-tree",
    "--namespace",
    "--exec-path",
];
const ATTACHED_STATUSES: &[&str] = &["connected", "ok", "ready", "running"];

/// JS `\s`: WhiteSpace and LineTerminator.
const JS_SPACE: &str = r"\t\n\x0B\x0C\r \x{A0}\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}\x{FEFF}";

/// `WRITES_IN_PLACE`, only ever `test`ed: its closing lookahead `(?=\s|$)` can consume.
static WRITES_IN_PLACE: LazyLock<Result<Regex, regex::Error>> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(?-u:\b)(?:sed|perl|ruby)(?-u:\b)[^|;&]*[{JS_SPACE}]-[A-Za-z0-9]*i(?:[A-Za-z0-9]*)?(?:[{JS_SPACE}]|$)"
    ))
});

/// `gitSubcommand`: the subcommand a `git` call ran.
fn git_subcommand(args: &[String]) -> Option<&str> {
    let mut index = 0;
    while index < args.len() {
        let token = args[index].as_str();
        index += 1;
        if GIT_FLAGS_WITH_VALUE.contains(&token) {
            index += 1;
        } else if !token.starts_with('-') {
            return Some(token);
        }
    }
    None
}

/// `searches`: was this one command a search of the tree?
fn searches((name, args): &(String, Vec<String>)) -> bool {
    if name == "git" {
        return git_subcommand(args).is_some_and(|sub| GIT_SEARCH_SUBCOMMANDS.contains(&sub));
    }
    CENSUS_SEARCH_PROGRAMS.contains(&name.as_str())
}

/// Port of `isIndexToolName` (`apps/desktop/src/main/packs/developer/repositoryIntelligence/measurement.ts:195`).
pub fn is_index_tool_name(name: String) -> Result<bool, String> {
    Ok(index_tool(&name))
}

fn index_tool(name: &str) -> bool {
    [
        format!("mcp__{REPOSITORY_MCP_SERVER_NAME}__"),
        format!("{REPOSITORY_MCP_SERVER_NAME}/"),
    ]
    .iter()
    .any(|prefix| name.starts_with(prefix.as_str()))
}

/// `commandOf`
fn command_of(args: &Js<'_>) -> Result<String, String> {
    Ok(match args.kind() {
        Kind::Object(_) | Kind::Array(_) => args.get("command")?.as_string().unwrap_or_default(),
        _ => String::new(),
    })
}

/// Port of `toolCallKind` (`apps/desktop/src/main/packs/developer/repositoryIntelligence/measurement.ts:221`).
pub fn tool_call_kind(name: String, args: Value) -> Result<String, String> {
    kind_of(&name, &Js::of(&args)).map(str::to_owned)
}

fn kind_of(name: &str, args: &Js<'_>) -> Result<&'static str, String> {
    if index_tool(name) {
        return Ok("index");
    }
    if SEARCH_TOOLS.contains(&name) {
        return Ok("search");
    }
    if READ_TOOLS.contains(&name) {
        return Ok("read");
    }
    if !SHELL_TOOLS.contains(&name) {
        return Ok("other");
    }
    let command = command_of(args)?;
    let found = invocations(&command, 0);
    if found.iter().any(searches) {
        return Ok("search");
    }
    let writes = WRITES_IN_PLACE
        .as_ref()
        .map_err(|e| format!("SyntaxError: {e}"))?;
    if writes.is_match(&command) {
        return Ok("other");
    }
    Ok(
        if found
            .iter()
            .any(|(n, _)| READ_PROGRAMS.contains(&n.as_str()))
        {
            "read"
        } else {
            "other"
        },
    )
}

/// Port of `isIndexAnswerableSearch` (`apps/desktop/src/main/packs/developer/repositoryIntelligence/measurement.ts:243`).
pub fn is_index_answerable_search(name: String, args: Value) -> Result<bool, String> {
    answerable(&name, &Js::of(&args))
}

fn answerable(name: &str, args: &Js<'_>) -> Result<bool, String> {
    if SEARCH_TOOLS.contains(&name) {
        return Ok(true);
    }
    if !SHELL_TOOLS.contains(&name) {
        return Ok(false);
    }
    Ok(broad_search_in_text(&command_of(args)?, None).is_some())
}

/// `parsePayload`: the payload as an object, or `{}`.
fn parse_payload(event: &Js<'_>) -> Result<Value, String> {
    let payload = event.get("payload")?;
    let parsed = match payload.kind() {
        Kind::String(_) => {
            serde_json::from_str::<Value>(&payload.as_string().unwrap_or_default()).ok()
        }
        _ => payload.json().cloned(),
    };
    Ok(match parsed {
        Some(Value::Null) | None => json!({}),
        Some(value) => match Js::of(&value).kind() {
            Kind::Object(_) | Kind::Array(_) => value,
            _ => json!({}),
        },
    })
}

/// `String(value ?? "")`
fn string_of(value: &Js<'_>) -> String {
    if value.is_nullish() {
        String::new()
    } else {
        value.to_js_string()
    }
}

/// JS `a + b`: concatenation once either side is (or becomes) a string, else addition.
fn js_add(a: &Js<'_>, b: &Js<'_>) -> Value {
    let stringy =
        |v: &Js<'_>| matches!(v.kind(), Kind::String(_) | Kind::Array(_) | Kind::Object(_));
    if stringy(a) || stringy(b) {
        Value::String(a.to_js_string() + &b.to_js_string())
    } else {
        number_value(a.to_number() + b.to_number())
    }
}

/// `Math.max(a, b)`: NaN wins, and `+0` beats `-0`.
fn math_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a == b {
        if a.is_sign_positive() { a } else { b }
    } else {
        a.max(b)
    }
}

/// `a ?? b` on a read.
fn or_else<'v>(a: Js<'v>, b: Js<'v>) -> Js<'v> {
    if a.is_nullish() { b } else { a }
}

/// A `Spend`: tokens in, tokens out and cents, as the values they are.
type Spend = [Value; 3];

const SPEND_KEYS: [&str; 3] = ["tokensIn", "tokensOut", "costCents"];

fn nothing() -> Spend {
    [json!(0), json!(0), json!(0)]
}

fn spend_value(spend: &Spend) -> Value {
    let mut out = Map::new();
    for (key, value) in SPEND_KEYS.iter().zip(spend) {
        out.insert((*key).to_owned(), value.clone());
    }
    Value::Object(out)
}

/// A `Spend` read back off an object.
fn spend_of_value(value: &Js<'_>) -> Result<Spend, String> {
    Ok([
        value.get("tokensIn")?.to_value(),
        value.get("tokensOut")?.to_value(),
        value.get("costCents")?.to_value(),
    ])
}

/// `plus`
fn plus(a: &Spend, b: &Spend) -> Spend {
    [0, 1, 2].map(|i| js_add(&Js::of(&a[i]), &Js::of(&b[i])))
}

/// `spendOf`: the readings through `createUsageTally()` (`supervisor/usageTally.ts`), as one
/// stream with nothing carried in. With nothing carried, `less` and the `goesOn` test leave a
/// session reading as it stands, so the run's figure is the session's high-water mark plus
/// the turn readings' sum.
fn spend_of(events: &[&Value]) -> Result<Spend, String> {
    let (mut session, mut turns) = ([0.0; 3], [0.0; 3]);
    let mut any = false;
    for event in events {
        let event = Js::of(event);
        if !event.get("type")?.is_str("usage") {
            continue;
        }
        let payload = parse_payload(&event)?;
        let payload = Js::of(&payload);
        // `asUsageEvent`
        let scope = payload.get("scope")?;
        let number = |key: &str| -> Result<Option<f64>, String> {
            Ok(match payload.get(key)?.kind() {
                Kind::Number(n) => Some(n),
                _ => None,
            })
        };
        if !scope.is_str("turn") && !scope.is_str("session") {
            continue;
        }
        let (Some(tokens_in), Some(tokens_out)) = (number("tokensIn")?, number("tokensOut")?)
        else {
            continue;
        };
        let reading = [tokens_in, tokens_out, number("costCents")?.unwrap_or(0.0)];
        if scope.is_str("turn") {
            turns = [0, 1, 2].map(|i| turns[i] + reading[i]);
            any = true;
            continue;
        }
        if reading.iter().all(|n| *n == 0.0) && number("turns")?.is_none() {
            continue;
        }
        session = [0, 1, 2].map(|i| math_max(session[i], reading[i]));
        any = true;
    }
    if !any {
        return Ok(nothing());
    }
    Ok([0, 1, 2].map(|i| number_value(0.0 + (session[i] + turns[i]))))
}

/// `[...value]` for the values JSON holds: an array's elements, a string's code points.
fn spread(value: &Js<'_>, name: &str) -> Result<Vec<Value>, String> {
    match value.kind() {
        Kind::Array(items) => Ok(items.to_vec()),
        Kind::String(_) => Ok(value
            .as_string()
            .unwrap_or_default()
            .chars()
            .map(|c| Value::String(c.to_string()))
            .collect()),
        _ => Err(format!("TypeError: {name} is not iterable")),
    }
}

/// `indexAttachedIn`
fn index_attached_in(events: &[Value]) -> Result<bool, String> {
    for event in events {
        let event = Js::of(event);
        if event.get("type")?.is_str("tool_call") {
            let payload = parse_payload(&event)?;
            if index_tool(&string_of(&Js::of(&payload).get("name")?)) {
                return Ok(true);
            }
        }
        if !event.get("type")?.is_str("server_status") {
            continue;
        }
        let payload = parse_payload(&event)?;
        let servers = Js::of(&payload);
        let servers = servers.get("servers")?;
        let Kind::Array(servers) = servers.kind() else {
            continue;
        };
        for server in servers {
            let server = Js::of(server);
            if !server.get("name")?.is_str(REPOSITORY_MCP_SERVER_NAME) {
                continue;
            }
            let status = string_of(&server.get("status")?).to_lowercase();
            if ATTACHED_STATUSES.contains(&status.as_str()) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// `values.sort((a, b) => a.key - b.key)`
fn sort_by_key(items: &mut [Value], key: &str) -> Result<(), String> {
    sort(items, |a, b| {
        Ok(Js::of(a).get(key)?.to_number() - Js::of(b).get(key)?.to_number())
    })
}

/// `{ index: 0, search: 0, read: 0, other: 0 }` as counts.
fn calls_value(calls: &[f64; 4]) -> Value {
    let mut out = Map::new();
    for (kind, n) in KINDS.iter().zip(calls) {
        out.insert((*kind).to_owned(), number_value(*n));
    }
    Value::Object(out)
}

fn kind_index(kind: &str) -> usize {
    KINDS.iter().position(|k| *k == kind).unwrap_or(3)
}

/// `firstEdit?.key ?? null`
fn of_first_edit(first_edit: Option<&Value>, key: &str) -> Result<Value, String> {
    let Some(edit) = first_edit else {
        return Ok(Value::Null);
    };
    let edit = Js::of(edit);
    let value = edit.get(key)?;
    Ok(if value.is_nullish() {
        Value::Null
    } else {
        value.to_value()
    })
}

/// Port of `measureRun` (`apps/desktop/src/main/packs/developer/repositoryIntelligence/measurement.ts:444`).
pub fn measure_run(run: Value) -> Result<Value, String> {
    let run = Js::of(&run);
    let mut events = spread(&run.get("events")?, "run.events")?;
    sort_by_key(&mut events, "seq")?;
    let mut first_edit = None;
    for event in &events {
        if Js::of(event).get("type")?.is_str("file_edit") {
            first_edit = Some(event);
            break;
        }
    }
    let first_seq = first_edit.map(|e| Js::of(e).get("seq").map(|s| s.to_value()));
    let first_seq = first_seq.transpose()?;

    let (mut calls, mut before) = ([0.0; 4], [0.0; 4]);
    let mut index_tools = Map::new();
    let (mut answerable_searches, mut interceptions, mut taken_up) = (0.0, 0.0, 0.0);
    let mut taken_up_after: Vec<Value> = Vec::new();
    let mut pending: Option<f64> = None;

    for event in &events {
        let event = Js::of(event);
        let kind_of_event = event.get("type")?;
        if kind_of_event.is_str(SEARCH_INTERCEPTION_EVENT) {
            interceptions += 1.0;
            pending = Some(0.0);
            continue;
        }
        if !kind_of_event.is_str("tool_call") {
            continue;
        }
        let payload = parse_payload(&event)?;
        let payload = Js::of(&payload);
        let name = string_of(&payload.get("name")?);
        let args = payload.get("args")?;
        let kind = kind_of(&name, &args)?;
        calls[kind_index(kind)] += 1.0;
        if kind == "index" {
            let count = index_tools
                .get(&name)
                .map_or(0.0, |v| Js::of(v).to_number());
            index_tools.insert(name.clone(), number_value(count + 1.0));
        }
        if answerable(&name, &args)? {
            answerable_searches += 1.0;
        }
        let earlier = match &first_seq {
            None => true,
            Some(seq) => lt(&event.get("seq")?, &Js::of(seq)),
        };
        if earlier {
            before[kind_index(kind)] += 1.0;
        }
        if let Some(since) = pending.as_mut() {
            *since += 1.0;
            if kind == "index" {
                taken_up += 1.0;
                taken_up_after.push(number_value(*since));
                pending = None;
            }
        }
    }

    let spent_before = match &first_seq {
        None => None,
        Some(seq) => {
            let mut earlier = Vec::new();
            for event in &events {
                if lt(&Js::of(event).get("seq")?, &Js::of(seq)) {
                    earlier.push(event);
                }
            }
            Some(spend_of(&earlier)?)
        }
    };
    let zero = Js::owned(json!(0));
    let spend_before = match spent_before {
        Some(s) if !(Js::of(&s[0]).strict_eq(&zero) && Js::of(&s[1]).strict_eq(&zero)) => {
            spend_value(&s)
        }
        _ => Value::Null,
    };
    let total = SPEND_KEYS.map(|key| {
        run.get(key)
            .map(|v| or_else(v, Js::owned(json!(0))).to_value())
    });
    let [a, b, c] = total;
    let total = [a?, b?, c?];
    Ok(json!({
        "runId": run.get("id")?.to_value(),
        "action": run.get("action")?.to_value(),
        "indexAttached": index_attached_in(&events)?,
        "calls": calls_value(&calls),
        "answerableSearches": number_value(answerable_searches),
        "indexTools": index_tools,
        "firstEditAt": of_first_edit(first_edit, "ts")?,
        "firstEditSeq": of_first_edit(first_edit, "seq")?,
        "callsBeforeFirstEdit": calls_value(&before),
        "interceptions": number_value(interceptions),
        "interceptionsTakenUp": number_value(taken_up),
        "takenUpAfter": taken_up_after,
        "total": spend_value(&total),
        "spendBeforeFirstEdit": spend_before,
    }))
}

/// A field of a measurement this port made, as a number.
fn count_of(value: &Value, key: &str) -> f64 {
    Js::opt(value.get(key)).to_number()
}

/// Port of `measureItem` (`apps/desktop/src/main/packs/developer/repositoryIntelligence/measurement.ts:573`).
pub fn measure_item(item: Value) -> Result<Value, String> {
    let item = Js::of(&item);
    let mut ordered = spread(&item.get("runs")?, "item.runs")?;
    sort_by_key(&mut ordered, "startedAt")?;
    let measured = ordered
        .iter()
        .map(|run| measure_run(run.clone()))
        .collect::<Result<Vec<_>, String>>()?;
    let opening_at = measured
        .iter()
        .position(|run| !run.get("firstEditAt").is_some_and(Value::is_null));
    let opening = opening_at.map(|at| &measured[at]);

    let (mut calls, mut before) = ([0.0; 4], [0.0; 4]);
    let mut index_tools = Map::new();
    let (mut answerable_searches, mut interceptions, mut taken_up) = (0.0, 0.0, 0.0);
    let mut taken_up_after = Vec::new();
    let mut total = nothing();
    for (at, run) in measured.iter().enumerate() {
        for (k, kind) in KINDS.iter().enumerate() {
            calls[k] += count_of(&run["calls"], kind);
            if opening_at.is_none_or(|opening| at <= opening) {
                before[k] += count_of(&run["callsBeforeFirstEdit"], kind);
            }
        }
        if let Some(tools) = run["indexTools"].as_object() {
            for (name, count) in tools {
                let had = index_tools.get(name).map_or(0.0, |v| Js::of(v).to_number());
                index_tools.insert(name.clone(), number_value(had + Js::of(count).to_number()));
            }
        }
        answerable_searches += count_of(run, "answerableSearches");
        interceptions += count_of(run, "interceptions");
        taken_up += count_of(run, "interceptionsTakenUp");
        if let Some(after) = run["takenUpAfter"].as_array() {
            taken_up_after.extend(after.iter().cloned());
        }
        total = plus(&total, &spend_of_value(&Js::of(&run["total"]))?);
    }

    let agent_runs = measured
        .iter()
        .filter(|run| {
            KINDS
                .iter()
                .map(|k| count_of(&run["calls"], k))
                .sum::<f64>()
                > 0.0
        })
        .count();
    let elapsed = match opening {
        None => Value::Null,
        Some(opening) => number_value(
            Js::of(&opening["firstEditAt"]).to_number()
                - Js::of(&ordered[0]).get("startedAt")?.to_number(),
        ),
    };
    Ok(json!({
        "key": item.get("key")?.to_value(),
        "arm": if measured.iter().any(|run| run["indexAttached"] == json!(true)) { "on" } else { "off" },
        "runs": ordered.len(),
        "agentRuns": agent_runs,
        "calls": calls_value(&calls),
        "answerableSearches": number_value(answerable_searches),
        "indexTools": index_tools,
        "interceptions": number_value(interceptions),
        "interceptionsTakenUp": number_value(taken_up),
        "takenUpAfter": taken_up_after,
        "callsBeforeFirstEdit": calls_value(&before),
        "firstEditAt": opening.map_or(Value::Null, |o| o["firstEditAt"].clone()),
        "workingMsBeforeFirstEdit": working_ms_before(&ordered, &measured, opening_at)?,
        "elapsedMsBeforeFirstEdit": elapsed,
        "spendBeforeFirstEdit": opening_spend_of(&measured, opening_at)?,
        "total": spend_value(&total),
        "index": item.get("index")?.to_value(),
    }))
}

/// `workingMsBefore`: time inside runs before the first change.
fn working_ms_before(
    ordered: &[Value],
    measured: &[Value],
    opening_at: Option<usize>,
) -> Result<Value, String> {
    let Some(opening_at) = opening_at else {
        return Ok(Value::Null);
    };
    let mut elapsed = 0.0;
    for (at, run) in ordered.iter().enumerate().take(opening_at + 1) {
        let run = Js::of(run);
        let started = run.get("startedAt")?;
        let until = if at == opening_at {
            Js::of(&measured[at]["firstEditAt"])
        } else {
            or_else(run.get("endedAt")?, run.get("startedAt")?)
        };
        let until = or_else(until, started.clone());
        elapsed += math_max(0.0, until.to_number() - started.to_number());
    }
    Ok(number_value(elapsed))
}

/// `openingSpendOf`: what had been spent before the item first changed a file.
fn opening_spend_of(measured: &[Value], opening_at: Option<usize>) -> Result<Value, String> {
    let Some(opening_at) = opening_at else {
        return Ok(Value::Null);
    };
    let mut closed = nothing();
    for run in &measured[..opening_at] {
        closed = plus(&closed, &spend_of_value(&Js::of(&run["total"]))?);
    }
    let opening = &measured[opening_at];
    let spent = Js::of(&opening["spendBeforeFirstEdit"]);
    if !spent.is_null() {
        let exact = spend_value(&plus(&closed, &spend_of_value(&spent)?));
        return Ok(json!({ "atLeast": exact, "atMost": exact, "exact": true }));
    }
    let at_most = plus(&closed, &spend_of_value(&Js::of(&opening["total"]))?);
    Ok(json!({ "atLeast": spend_value(&closed), "atMost": spend_value(&at_most), "exact": false }))
}

/// A `Spread`, its values as they were.
struct Spread {
    n: usize,
    total: Value,
    mean: f64,
    median: Value,
    min: Value,
    max: Value,
}

impl Spread {
    fn value(&self) -> Value {
        json!({
            "n": self.n,
            "total": self.total,
            "mean": number_value(self.mean),
            "median": self.median,
            "min": self.min,
            "max": self.max,
        })
    }
}

/// `spreadOf`, over any values: sorted by `a - b`, summed by `+`.
fn spread_of_values(mut sorted: Vec<Value>) -> Result<Spread, String> {
    if sorted.is_empty() {
        return Ok(Spread {
            n: 0,
            total: json!(0),
            mean: 0.0,
            median: json!(0),
            min: json!(0),
            max: json!(0),
        });
    }
    sort(&mut sorted, |a, b| {
        Ok(Js::of(a).to_number() - Js::of(b).to_number())
    })?;
    let n = sorted.len();
    let middle = n / 2;
    let total = sorted
        .iter()
        .fold(json!(0), |sum, value| js_add(&Js::of(&sum), &Js::of(value)));
    let median = if n % 2 == 1 {
        sorted[middle].clone()
    } else {
        let pair = js_add(&Js::of(&sorted[middle - 1]), &Js::of(&sorted[middle]));
        number_value(Js::of(&pair).to_number() / 2.0)
    };
    Ok(Spread {
        n,
        mean: Js::of(&total).to_number() / n as f64,
        total,
        median,
        min: sorted[0].clone(),
        max: sorted[n - 1].clone(),
    })
}

/// Port of `spreadOf` (`apps/desktop/src/main/packs/developer/repositoryIntelligence/measurement.ts:665`).
pub fn spread_of(values: Vec<f64>) -> Result<Value, String> {
    Ok(spread_of_values(values.into_iter().map(number_value).collect())?.value())
}

/// `x.toFixed(digits)`: the nearest multiple, the larger on an exact tie.
fn to_fixed(x: f64, digits: usize) -> String {
    if !x.is_finite() || x.abs() >= 1e21 {
        return number_to_string(x);
    }
    let sign = if x < 0.0 { "-" } else { "" };
    let exact = format!("{:.80}", x.abs());
    let point = exact.find('.').unwrap_or(exact.len());
    let tail = exact.get(point + 1 + digits..).unwrap_or("");
    if !(tail.starts_with('5') && tail[1..].bytes().all(|b| b == b'0')) {
        return format!("{sign}{:.*}", digits, x.abs());
    }
    // An exact tie, which Rust rounds to even: take the larger.
    let mut kept: Vec<u8> = exact[..point + 1 + digits]
        .bytes()
        .filter(u8::is_ascii_digit)
        .collect();
    let mut i = kept.len();
    loop {
        if i == 0 {
            kept.insert(0, b'1');
            break;
        }
        i -= 1;
        if kept[i] == b'9' {
            kept[i] = b'0';
        } else {
            kept[i] += 1;
            break;
        }
    }
    let kept = String::from_utf8_lossy(&kept).into_owned();
    let (int, frac) = kept.split_at(kept.len() - digits);
    format!("{sign}{int}.{frac}")
}

/// `round`: an integer as it prints, anything else to two places under ten and one above.
fn round(value: &Js<'_>) -> Result<String, String> {
    match value.kind() {
        Kind::Number(n) if n.is_finite() && n == n.trunc() => Ok(number_to_string(n)),
        Kind::Number(n) => Ok(to_fixed(n, if n < 10.0 { 2 } else { 1 })),
        Kind::Undefined | Kind::Null => Err(format!(
            "TypeError: Cannot read properties of {} (reading 'toFixed')",
            value.to_js_string()
        )),
        _ => Err("TypeError: value.toFixed is not a function".to_owned()),
    }
}

/// JS `a <= b`.
fn le(a: &Js<'_>, b: &Js<'_>) -> bool {
    let stringy =
        |v: &Js<'_>| matches!(v.kind(), Kind::String(_) | Kind::Array(_) | Kind::Object(_));
    if stringy(a) && stringy(b) {
        !lt(b, a)
    } else {
        a.to_number() <= b.to_number()
    }
}

/// `Math.sign`
fn sign(x: f64) -> f64 {
    if x.is_nan() || x == 0.0 {
        x
    } else {
        x.signum()
    }
}

/// Port of `difference` (`apps/desktop/src/main/packs/developer/repositoryIntelligence/measurement.ts:718`).
pub fn difference(
    label: String,
    unit: String,
    on_values: Vec<f64>,
    off_values: Vec<f64>,
) -> Result<Value, String> {
    let values = |v: Vec<f64>| v.into_iter().map(number_value).collect();
    difference_of(&label, &unit, values(on_values), values(off_values))
}

fn difference_of(
    label: &str,
    unit: &str,
    on: Vec<Value>,
    off: Vec<Value>,
) -> Result<Value, String> {
    let (on, off) = (spread_of_values(on)?, spread_of_values(off)?);
    let delta = on.mean - off.mean;
    let median_delta = Js::of(&on.median).to_number() - Js::of(&off.median).to_number();
    let share = (off.mean != 0.0).then(|| delta / off.mean);
    let both = on.n > 0 && off.n > 0;
    let overlapping =
        both && le(&Js::of(&on.min), &Js::of(&off.max)) && le(&Js::of(&off.min), &Js::of(&on.max));
    let carried =
        both && delta != 0.0 && (median_delta == 0.0 || sign(median_delta) != sign(delta));
    let num = |n: f64| Js::owned(number_value(n));

    let direction = if delta == 0.0 {
        "the same".to_owned()
    } else if delta < 0.0 {
        format!("{} fewer", round(&num(delta.abs()))?)
    } else {
        format!("{} more", round(&num(delta))?)
    };
    let percent = match share {
        Some(share) if delta != 0.0 => format!(
            " ({}{}%)",
            if share > 0.0 { "+" } else { "−" },
            number_to_string(crate::js::math_round(share.abs() * 100.0))
        ),
        _ => String::new(),
    };
    let (heads, spreads) = if !both {
        (
            format!(
                "{label}: nothing to compare — {} ticket(s) with the feature on, {} with it off.",
                on.n, off.n
            ),
            String::new(),
        )
    } else {
        let r = |v: &Value| round(&Js::of(v));
        (
            format!(
                "{label}: {} {unit} with it on against {} with it off — {direction}{percent}.",
                round(&num(on.mean))?,
                round(&num(off.mean))?
            ),
            format!(
                " On: median {}, range {}–{} over {}. Off: median {}, range {}–{} over {}.",
                r(&on.median)?,
                r(&on.min)?,
                r(&on.max)?,
                on.n,
                r(&off.median)?,
                r(&off.min)?,
                r(&off.max)?,
                off.n
            ),
        )
    };
    let caution = if overlapping {
        " The ranges overlap, so this is a direction and not a result."
    } else {
        ""
    };
    let outliers = if carried {
        format!(
            " The medians do not move with the means ({} against {}), so this difference is carried by outliers rather than by the set.",
            round(&Js::of(&on.median))?,
            round(&Js::of(&off.median))?
        )
    } else {
        String::new()
    };
    Ok(json!({
        "label": label,
        "unit": unit,
        "on": on.value(),
        "off": off.value(),
        "delta": number_value(delta),
        "medianDelta": number_value(median_delta),
        "share": share.map_or(Value::Null, number_value),
        "overlapping": overlapping,
        "stated": format!("{heads}{spreads}{caution}{outliers}"),
    }))
}

/// `items.map(read)` and `items.flatMap(read)` over item measurements.
fn each(
    items: &[&Value],
    read: impl Fn(&Js<'_>) -> Result<Option<Value>, String>,
) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    for item in items {
        if let Some(value) = read(&Js::of(item))? {
            out.push(value);
        }
    }
    Ok(out)
}

/// `(t) => t.a.b`
fn path(t: &Js<'_>, keys: &[&str]) -> Result<Option<Value>, String> {
    let mut at = t.clone();
    for key in keys {
        at = Js::owned(at.get(key)?.to_value());
    }
    Ok(Some(at.to_value()))
}

/// `(t) => t.a === null ? [] : [read(t.a)]`
fn unless_null(
    t: &Js<'_>,
    key: &str,
    read: impl Fn(&Js<'_>) -> Result<Value, String>,
) -> Result<Option<Value>, String> {
    let value = t.get(key)?;
    if value.is_null() {
        return Ok(None);
    }
    read(&value).map(Some)
}

/// Port of `compare` (`apps/desktop/src/main/packs/developer/repositoryIntelligence/measurement.ts:773`).
pub fn compare(items: Vec<Value>) -> Result<Value, String> {
    let arm = |name: &str| -> Result<Vec<&Value>, String> {
        let mut kept = Vec::new();
        for item in &items {
            if Js::of(item).get("arm")?.is_str(name) {
                kept.push(item);
            }
        }
        Ok(kept)
    };
    let (on, off) = (arm("on")?, arm("off")?);
    let discovery = |t: &Js<'_>| -> Result<Option<Value>, String> {
        let before = t.get("callsBeforeFirstEdit")?;
        Ok(Some(js_add(&before.get("search")?, &before.get("read")?)))
    };
    let tokens = |t: &Js<'_>| {
        unless_null(t, "spendBeforeFirstEdit", |s| {
            Ok(s.get("atMost")?.get("tokensIn")?.to_value())
        })
    };
    let minutes = |t: &Js<'_>| {
        unless_null(t, "workingMsBeforeFirstEdit", |ms| {
            Ok(number_value(ms.to_number() / 60_000.0))
        })
    };
    let searches = |t: &Js<'_>| path(t, &["callsBeforeFirstEdit", "search"]);
    let index_calls = |t: &Js<'_>| path(t, &["calls", "index"]);
    let answerable = |t: &Js<'_>| path(t, &["answerableSearches"]);
    let metric =
        |label: &str, unit: &str, read: &dyn Fn(&Js<'_>) -> Result<Option<Value>, String>| {
            difference_of(label, unit, each(&on, read)?, each(&off, read)?)
        };
    let differences = vec![
        metric(
            "Filesystem reads and searches before the first change",
            "calls",
            &discovery,
        )?,
        metric("Searches before the first change", "calls", &searches)?,
        metric("Index calls", "calls", &index_calls)?,
        metric(
            "Searches the index could have answered",
            "calls",
            &answerable,
        )?,
        metric(
            "Tokens in before the first change, at most",
            "tokens",
            &tokens,
        )?,
        metric(
            "Working minutes before the first change",
            "minutes",
            &minutes,
        )?,
    ];
    let sum = |key: &str| -> Result<Value, String> {
        items.iter().try_fold(json!(0), |sum, item| {
            Ok(js_add(&Js::of(&sum), &Js::of(item).get(key)?))
        })
    };
    let interceptions = sum("interceptions")?;
    let taken_up = sum("interceptionsTakenUp")?;
    let compliance = if Js::of(&interceptions).strict_eq(&Js::owned(json!(0))) {
        Value::Null
    } else {
        let share = Js::of(&taken_up).to_number() / Js::of(&interceptions).to_number();
        json!({ "interceptions": interceptions, "takenUp": taken_up, "share": number_value(share) })
    };
    Ok(json!({ "on": on, "off": off, "differences": differences, "compliance": compliance }))
}

/// Port of `indexCostOf` (`apps/desktop/src/main/packs/developer/repositoryIntelligence/measurement.ts:834`).
pub fn index_cost_of(items: Vec<Value>) -> Result<Value, String> {
    let mut rows = Vec::new();
    for item in &items {
        let item = Js::of(item);
        let index = item.get("index")?;
        if !index.is_null() {
            rows.push(index.to_value());
        }
    }
    let collect = |key: &str| -> Result<Vec<Value>, String> {
        let mut values = Vec::new();
        for row in &rows {
            let row = Js::of(row);
            let value = row.get(key)?;
            if !value.is_null() {
                values.push(value.to_value());
            }
        }
        Ok(values)
    };
    let builds = spread_of_values(collect("lastIndexDurationMs")?)?.value();
    let syncs = spread_of_values(collect("lastSyncDurationMs")?)?.value();
    let changed = spread_of_values(collect("lastSyncChangedFiles")?)?.value();
    let size = spread_of_values(collect("indexSizeBytes")?)?.value();
    let mut unrecorded = 0;
    for row in &rows {
        let row = Js::of(row);
        if row.get("lastIndexDurationMs")?.is_null()
            && row.get("lastSyncDurationMs")?.is_null()
            && row.get("indexSizeBytes")?.is_null()
        {
            unrecorded += 1;
        }
    }
    Ok(
        json!({ "builds": builds, "syncs": syncs, "changedFiles": changed, "sizeBytes": size, "unrecorded": unrecorded }),
    )
}

// ── sayable.ts and codeSpan.ts ──────────────────────────────────

// recorded-literal: the constant REASON_LIMIT from sayable.ts
const REASON_LIMIT: usize = 500;

const BACKTICK: u16 = b'`' as u16;

/// `.replace(/`+$/, "")` on code units.
fn without_trailing_ticks(units: &[u16]) -> &[u16] {
    let end = units
        .iter()
        .rposition(|u| *u != BACKTICK)
        .map_or(0, |at| at + 1);
    &units[..end]
}

fn is_blank(units: &[u16]) -> bool {
    char::decode_utf16(units.iter().copied()).all(|c| c.is_ok_and(is_js_whitespace))
}

/// `runAt`
fn run_at(line: &[u16], at: usize) -> usize {
    line[at..].iter().take_while(|u| **u == BACKTICK).count()
}

/// `codeSpans`: `(open, contentStart, contentEnd, end)` for each span, as CommonMark reads it.
fn code_spans(line: &[u16]) -> Vec<(usize, usize, usize, usize)> {
    let mut spans = Vec::new();
    let mut at = 0;
    while at < line.len() {
        if line[at] == u16::from(b'\\') {
            at += 2;
            continue;
        }
        if line[at] != BACKTICK {
            at += 1;
            continue;
        }
        let fence = run_at(line, at);
        let mut close = at + fence;
        while close < line.len() {
            if line[close] == BACKTICK {
                let run = run_at(line, close);
                if run == fence {
                    break;
                }
                close += run;
            } else {
                close += 1;
            }
        }
        if close >= line.len() {
            at += fence;
            continue;
        }
        spans.push((at, at + fence, close, close + fence));
        at = close + fence;
    }
    spans
}

/// `cutKeepingCodeSpans` (`apps/desktop/src/main/codeSpan.ts`), on code units.
fn cut_keeping_code_spans(line: &[u16], limit: usize) -> Vec<u16> {
    if line.len() <= limit {
        return line.to_vec();
    }
    let span = code_spans(line)
        .into_iter()
        .find(|(open, _, _, end)| *open < limit && limit < *end);
    let Some((open, content_start, content_end, _)) = span else {
        return without_trailing_ticks(crate::utf16::slice_units(line, 0, limit)).to_vec();
    };
    let fence = content_start - open;
    // `Math.min(limit - fence, contentEnd)`, which `slice` counts from the end when negative.
    let end = match limit.checked_sub(fence) {
        Some(end) => end.min(content_end),
        None => line.len().saturating_sub(fence - limit),
    };
    let kept = crate::utf16::slice_units(line, content_start, end);
    let kept = without_trailing_ticks(kept);
    if is_blank(kept) {
        return without_trailing_ticks(&line[..open]).to_vec();
    }
    let mut out = line[..content_start].to_vec();
    out.extend_from_slice(kept);
    out.extend(std::iter::repeat_n(BACKTICK, fence));
    out
}

/// Port of `sayable` (`apps/desktop/src/main/packs/developer/repositoryIntelligence/sayable.ts:46`).
pub fn sayable(reason: String, fallback: String) -> Result<Value, String> {
    let line = trim(reason.split('\n').next().unwrap_or(""));
    if line.is_empty() {
        return Ok(Value::String(fallback));
    }
    let units: Vec<u16> = line.encode_utf16().collect();
    if units.len() <= REASON_LIMIT {
        return Ok(Value::String(line.to_owned()));
    }
    let mut cut = cut_keeping_code_spans(&units, REASON_LIMIT);
    cut.extend("…".encode_utf16());
    Ok(crate::js::utf16_string(&cut))
}

// ── transitions.ts ──────────────────────────────────────────────

/// `LEGAL_INDEX_TRANSITIONS[from]`: an own key of the table, or what reading any other
/// property off it does to `.includes` and `.join`.
fn legal_from(from: &Js<'_>, method: &str) -> Result<&'static [&'static str], String> {
    Ok(match from.to_js_string().as_str() {
        "not_indexed" => &["indexing", "failed"],
        "indexing" => &["ready", "failed"],
        "ready" => &["updating", "indexing", "stale"],
        "updating" => &["ready", "stale"],
        "stale" | "failed" => &["indexing"],
        _ => {
            return Err(format!(
                "TypeError: LEGAL_INDEX_TRANSITIONS[from].{method} is not a function"
            ));
        }
    })
}

/// Port of `canTransitionIndex` (`apps/desktop/src/main/packs/developer/repositoryIntelligence/transitions.ts:77`).
pub fn can_transition_index(from: Value, to: Value) -> Result<bool, String> {
    let to = Js::of(&to);
    Ok(legal_from(&Js::of(&from), "includes")?
        .iter()
        .any(|legal| to.is_str(legal)))
}

/// Port of `refuseIndexTransition` (`apps/desktop/src/main/packs/developer/repositoryIntelligence/transitions.ts:90`).
pub fn refuse_index_transition(from: Value, to: Value) -> Result<String, String> {
    let (from, to) = (Js::of(&from), Js::of(&to));
    let legal = legal_from(&from, "join")?.join(", ");
    let from = from.to_js_string();
    Ok(format!(
        "An index cannot move from {from} to {}. From {from} the legal moves are: {legal}.",
        to.to_js_string()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmd(command: &str) -> Value {
        broad_search_in_command(command.into(), Some("/w/EO-1".into())).unwrap()
    }

    #[test]
    fn broad_searches_are_recognised() {
        assert_eq!(
            cmd("grep -rn transitionItem ."),
            search("symbol", Some("transitionItem".into()), vec![])
        );
        assert_eq!(
            cmd("rg -e Foo apps packages")["within"],
            json!(["apps", "packages"])
        );
        assert_eq!(cmd("rg Foo apps/desktop/src"), Value::Null);
        assert_eq!(cmd("grep -rn \"every agent\" ."), Value::Null);
        assert_eq!(
            cmd("find . -name '*.test.ts'")["needle"],
            json!("*.test.ts")
        );
        assert_eq!(cmd("find / -name x"), Value::Null);
        assert_eq!(cmd("find . -delete"), Value::Null);
        assert_eq!(cmd("ls -R /w/EO-1/"), search("layout", None, vec![]));
        assert_eq!(cmd("cd x && grep -r Foo ."), Value::Null);
        assert_eq!(cmd("grep -rn 'a|b' . | head")["needle"], json!("a"));
        assert_eq!(
            cmd("FOO=1 /usr/bin/rg 'fooBar\\(' ")["needle"],
            json!("fooBar")
        );
    }

    #[test]
    fn shells_are_unwrapped() {
        let found = invocations_in("bash -lc \"sed -n '1,8p' f && git grep x\"".into()).unwrap();
        assert_eq!(
            found[0],
            json!({ "name": "sed", "args": ["-n", "1,8p", "f"] })
        );
        assert_eq!(found[1]["name"], json!("git"));
        let kind = |name: &str, command: &str| {
            tool_call_kind(name.into(), json!({ "command": command })).unwrap()
        };
        assert_eq!(kind("Bash", "git -C /x grep foo"), "search");
        assert_eq!(kind("Bash", "sed -i 's/a/b/' f"), "other");
        assert_eq!(kind("Bash", "cat f"), "read");
        assert_eq!(kind("mcp__repo__search", ""), "index");
        assert!(
            !is_index_answerable_search("Bash".into(), json!({ "command": "git grep x" })).unwrap()
        );
    }

    #[test]
    fn candidates_from_tools() {
        let grep = json!({ "tool": "Grep", "input": { "pattern": "Foo", "path": "apps" } });
        assert_eq!(
            broad_search_in(grep, None).unwrap()["within"],
            json!(["apps"])
        );
        let glob = json!({ "tool": "Glob", "input": { "pattern": "*.ts", "path": "a/b" } });
        assert_eq!(broad_search_in(glob, None).unwrap(), Value::Null);
        assert!(broad_search_in(Value::Null, None).is_err());
    }

    #[test]
    fn runs_are_measured() {
        let run = json!({ "id": "r", "action": "implement", "startedAt": 0, "endedAt": 10,
            "tokensIn": 5, "tokensOut": null, "costCents": 1, "events": [
            { "seq": 2, "ts": 7, "type": "file_edit", "payload": {} },
            { "seq": 1, "ts": 3, "type": "tool_call", "payload": "{\"name\":\"mcp__repo__q\"}" },
            { "seq": 0, "ts": 1, "type": "search_interception", "payload": {} },
            { "seq": 1, "ts": 2, "type": "usage", "payload": { "scope": "session", "tokensIn": 4, "tokensOut": 1 } },
        ]});
        let measured = measure_run(run.clone()).unwrap();
        assert_eq!(measured["indexTools"], json!({ "mcp__repo__q": 1 }));
        assert_eq!(measured["takenUpAfter"], json!([1]));
        assert_eq!(
            measured["spendBeforeFirstEdit"],
            json!({ "tokensIn": 4, "tokensOut": 1, "costCents": 0 })
        );
        let item = measure_item(json!({ "key": "EO-1", "runs": [run], "index": null })).unwrap();
        assert_eq!(item["workingMsBeforeFirstEdit"], json!(7));
        assert_eq!(item["spendBeforeFirstEdit"]["exact"], json!(true));
        assert_eq!(item["arm"], json!("on"));
    }

    #[test]
    fn differences_are_stated() {
        let d = difference("X".into(), "calls".into(), vec![1.0, 2.0], vec![3.0, 4.5]).unwrap();
        assert_eq!(d["delta"], json!(-2.25));
        assert!(d["stated"].as_str().unwrap().contains("2.25 fewer (−60%)"));
        assert_eq!(to_fixed(0.125, 2), "0.13");
        assert_eq!(to_fixed(-0.001, 2), "-0.00");
        let empty = compare(vec![]).unwrap();
        assert_eq!(empty["compliance"], Value::Null);
        let concatenated = spread_of_values(vec![json!("1"), json!(2)]).unwrap();
        assert_eq!(concatenated.total, json!("012"));
    }

    #[test]
    fn reasons_and_transitions() {
        assert_eq!(sayable("\nx".into(), "f".into()).unwrap(), json!("f"));
        let long = format!("`{}`", "a".repeat(600));
        let said = sayable(long, "f".into()).unwrap();
        assert!(said.as_str().unwrap().ends_with("a`…"));
        assert!(can_transition_index(json!("ready"), json!("stale")).unwrap());
        assert!(!can_transition_index(json!("stale"), json!("updating")).unwrap());
        assert!(can_transition_index(json!("toString"), json!("x")).is_err());
        assert!(
            refuse_index_transition(json!("stale"), json!("updating"))
                .unwrap()
                .ends_with("are: indexing.")
        );
    }
}
