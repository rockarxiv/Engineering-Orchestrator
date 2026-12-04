//! The Rust port of `packages/core/src/machineSpecific.ts`: values in a module, a pipeline
//! step, an agent's instructions or a skill that only hold on the machine they were written on.
//!
//! The original's regular expressions use one-character lookbehinds, a lookahead and JS's
//! non-Unicode `\w`, `\b` and `\s`; they are written out here as matchers over UTF-16 code
//! units, each trying one start offset the way the JS engine does, so offsets, line numbers
//! and every match are the original's.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind, is_js_whitespace, number_to_string, undefined_value};
use serde_json::{Value, json};
use std::collections::HashSet;

type Units = [u16];
/// One pattern tried at one offset: where its match ends.
type Matcher = fn(&Units, usize) -> Option<usize>;

/// Roots that only hold on one machine.
const MACHINE_ROOTS: &str = "/home/ /Users/ /root/ /tmp/ /var/folders/ /opt/homebrew/ /usr/local/";

/// The shells a `needs.bin` entry is reported for.
const SHELLS: [&str; 7] = ["sh", "bash", "zsh", "fish", "cmd", "powershell", "pwsh"];

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn at(t: &Units, i: usize) -> Option<u16> {
    t.get(i).copied()
}

fn prev(t: &Units, i: usize) -> Option<u16> {
    i.checked_sub(1).and_then(|j| at(t, j))
}

fn is(u: Option<u16>, set: &str) -> bool {
    u.is_some_and(|u| set.encode_utf16().any(|c| c == u))
}

/// JS `\w` without the `u` flag.
fn word(u: Option<u16>) -> bool {
    u.is_some_and(|u| u8::try_from(u).is_ok_and(|b| b.is_ascii_alphanumeric() || b == b'_'))
}

/// JS `\s`.
fn space(u: Option<u16>) -> bool {
    u.is_some_and(|u| char::from_u32(u32::from(u)).is_some_and(is_js_whitespace))
}

fn letter(u: Option<u16>) -> bool {
    u.is_some_and(|u| u8::try_from(u).is_ok_and(|b| b.is_ascii_alphabetic()))
}

fn digit(u: Option<u16>) -> bool {
    u.is_some_and(|u| u8::try_from(u).is_ok_and(|b| b.is_ascii_digit()))
}

/// Whether the ASCII literal `s` is at `i`; `ci` compares ignoring ASCII case, as `/i` does
/// without `u`.
fn lit(t: &Units, i: usize, s: &str, ci: bool) -> bool {
    s.bytes().enumerate().all(|(k, b)| {
        at(t, i + k).is_some_and(|u| {
            u8::try_from(u).is_ok_and(|c| {
                if ci {
                    c.eq_ignore_ascii_case(&b)
                } else {
                    c == b
                }
            })
        })
    })
}

/// `TAIL`: `[^\s"'\x60<>()\[\]{},;|]*`, greedy.
fn tail_end(t: &Units, mut i: usize) -> usize {
    while at(t, i).is_some_and(|u| !space(Some(u)) && !is(Some(u), "\"'`<>()[]{},;|")) {
        i += 1;
    }
    i
}

fn machine_path(t: &Units, i: usize) -> Option<usize> {
    if is(prev(t, i), "._-/~$%\\") || word(prev(t, i)) {
        return None;
    }
    let root = MACHINE_ROOTS
        .split(' ')
        .find(|root| lit(t, i, root, false))?;
    Some(tail_end(t, i + root.len()))
}

fn windows_path(t: &Units, i: usize) -> Option<usize> {
    let starts = !word(prev(t, i)) && !is(prev(t, i), "\\") && letter(at(t, i));
    (starts && is(at(t, i + 1), ":") && is(at(t, i + 2), "\\/")).then(|| tail_end(t, i + 3))
}

/// `[\w.$-]`.
fn host(u: Option<u16>) -> bool {
    word(u) || is(u, ".$-")
}

fn backslashes(t: &Units, i: usize, n: usize) -> bool {
    (0..n).all(|k| is(at(t, i + k), "\\"))
}

fn unc_path(t: &Units, i: usize) -> Option<usize> {
    if word(prev(t, i)) || is(prev(t, i), "\\") {
        return None;
    }
    for open in [4, 2] {
        if !backslashes(t, i, open) {
            continue;
        }
        let mut q = i + open;
        if !host(at(t, q)) {
            continue;
        }
        while host(at(t, q)) {
            q += 1;
        }
        for sep in [2, 1] {
            if backslashes(t, q, sep) && host(at(t, q + sep)) {
                return Some(tail_end(t, q + sep));
            }
        }
    }
    None
}

fn home_reference(t: &Units, i: usize) -> Option<usize> {
    if !word(prev(t, i)) && !is(prev(t, i), "~") && lit(t, i, "~/", false) {
        return Some(tail_end(t, i + 2));
    }
    let named = if lit(t, i, "$HOME", true) && !word(at(t, i + 5)) {
        5
    } else {
        ["${HOME}", "%USERPROFILE%", "%APPDATA%"]
            .iter()
            .find(|s| lit(t, i, s, true))?
            .len()
    };
    let p = i + named;
    Some(if is(at(t, p), "\\/") {
        tail_end(t, p + 1)
    } else {
        p
    })
}

fn loopback(t: &Units, i: usize) -> Option<usize> {
    if word(prev(t, i)) || is(prev(t, i), ".-])") {
        return None;
    }
    let name = ["localhost", "127.0.0.1", "0.0.0.0", "[::1]"]
        .iter()
        .find(|s| lit(t, i, s, false))?;
    let p = i + name.len();
    let ends = |e: usize| !word(at(t, e)) && !is(at(t, e), "-");
    if is(at(t, p), ":") {
        let mut e = p + 1;
        while digit(at(t, e)) {
            e += 1;
        }
        // `\d+` gives back digits one at a time until the lookahead holds.
        if let Some(e) = (p + 2..=e).rev().find(|&e| ends(e)) {
            return Some(e);
        }
    }
    ends(p).then_some(p)
}

/// `\b` before a word character.
fn word_start(t: &Units, i: usize) -> bool {
    !word(prev(t, i)) && word(at(t, i))
}

/// `URL_PATTERN`: a URL other than `file://`.
fn url(t: &Units, i: usize) -> Option<usize> {
    if !word_start(t, i) || lit(t, i, "file:", true) || !letter(at(t, i)) {
        return None;
    }
    let mut j = i + 1;
    while at(t, j).is_some_and(|u| u8::try_from(u).is_ok_and(|b| b.is_ascii_alphanumeric()))
        || is(at(t, j), "+.-")
    {
        j += 1;
    }
    if !lit(t, j, "://", false) {
        return None;
    }
    let mut k = j + 3;
    while at(t, k).is_some_and(|u| !space(Some(u)) && !is(Some(u), "\"'`<>")) {
        k += 1;
    }
    Some(k)
}

/// `FILE_SCHEME`.
fn file_scheme(t: &Units, i: usize) -> Option<usize> {
    (word_start(t, i) && lit(t, i, "file://", true)).then_some(i + 7)
}

/// Every match of a global pattern, as `matchAll` and `replace` walk them.
fn match_all(t: &Units, pattern: Matcher) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i <= t.len() {
        match pattern(t, i) {
            Some(end) => {
                out.push((i, end));
                i = end.max(i + 1);
            }
            None => i += 1,
        }
    }
    out
}

/// `blank`: every match replaced by spaces, newlines kept.
fn blank(t: &Units, pattern: Matcher) -> Vec<u16> {
    let mut out = t.to_vec();
    for (start, end) in match_all(t, pattern) {
        for u in &mut out[start..end] {
            if *u != u16::from(b'\n') {
                *u = u16::from(b' ');
            }
        }
    }
    out
}

/// `text.replace(...)` needs a string.
fn units_of(value: &Js<'_>, name: &str, method: &str) -> Result<Vec<u16>, String> {
    match value.kind() {
        Kind::String(units) => Ok(units),
        Kind::Undefined | Kind::Null => Err(format!(
            "TypeError: Cannot read properties of {} (reading '{method}')",
            if value.is_null() { "null" } else { "undefined" }
        )),
        _ => Err(format!("TypeError: {name}.{method} is not a function")),
    }
}

/// One `MachineSpecificMatch`: line, text, kind.
struct Found {
    line: usize,
    text: String,
    kind: &'static str,
}

fn values(text: &Units) -> Vec<Found> {
    let outside_urls = blank(&blank(text, url), file_scheme);
    let patterns: [(&str, Matcher, bool); 5] = [
        ("machine_path", machine_path, true),
        ("windows_path", windows_path, true),
        ("unc_path", unc_path, true),
        ("home_reference", home_reference, true),
        ("loopback", loopback, false),
    ];
    let mut found = Vec::new();
    for (kind, pattern, skip_urls) in patterns {
        let scanned = if skip_urls { &outside_urls[..] } else { text };
        for (start, end) in match_all(scanned, pattern) {
            if end > start {
                found.push((start, end, kind));
            }
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));

    let mut line_starts = vec![0];
    line_starts.extend(
        (0..text.len())
            .filter(|&i| text[i] == u16::from(b'\n'))
            .map(|i| i + 1),
    );
    let mut line = 0;
    let mut matches = Vec::new();
    let mut reached = 0;
    for (start, end, kind) in found {
        if start < reached {
            continue;
        }
        reached = end;
        while line + 1 < line_starts.len() && line_starts[line + 1] <= start {
            line += 1;
        }
        let text = String::from_utf16_lossy(&text[start..end]);
        matches.push(Found {
            line: line + 1,
            text,
            kind,
        });
    }
    matches
}

/// `machineSpecificValues(text)` on any value: the errors `text.replace` throws.
fn values_of(text: &Js<'_>, name: &str) -> Result<Vec<Found>, String> {
    Ok(values(&units_of(text, name, "replace")?))
}

/// Port of `machineSpecificValues` (`packages/core/src/machineSpecific.ts:139`).
pub fn machine_specific_values(text: String) -> Result<Value, String> {
    let out = values(&units(&text))
        .into_iter()
        .map(|m| json!({ "line": m.line, "text": m.text, "kind": m.kind }));
    Ok(Value::Array(out.collect()))
}

/// `withoutScriptedOutput`: everything after `stdout:` or `stderr:` on its line blanked.
fn without_scripted_output(source: &Units) -> Vec<u16> {
    let mut out = source.to_vec();
    let mut i = 0;
    while i < source.len() {
        let named = word_start(source, i)
            && (lit(source, i, "stdout", false) || lit(source, i, "stderr", false));
        let mut q = i + 6;
        if !named || word(at(source, q)) {
            i += 1;
            continue;
        }
        if is(at(source, q), "\"'") {
            q += 1;
        }
        while space(at(source, q)) {
            q += 1;
        }
        if !is(at(source, q), ":") {
            i += 1;
            continue;
        }
        let mut end = q + 1;
        while at(source, end).is_some_and(|u| u != u16::from(b'\n')) {
            out[end] = u16::from(b' ');
            end += 1;
        }
        i = end.max(i + 1);
    }
    out
}

/// What to use instead, for this kind of value in this part of a module.
fn instead_for(kind: &str, place: &str) -> String {
    if place == "step" {
        return instead_in_step(kind, false).into();
    }
    if place == "instructions" || place == "skill" {
        return instead_in_prose(kind).into();
    }
    // A test case's working directory is `harness.cwd`; the module's is `ctx.cwd`.
    let cwd = if place == "test" {
        "harness.cwd"
    } else {
        "ctx.cwd"
    };
    match kind {
        "machine_path" | "windows_path" | "unc_path" => {
            format!("use {cwd} for the step's working directory, or take the path as a step input")
        }
        "home_reference" => format!("use {cwd}, a step input, or a declared environment variable"),
        "loopback" => {
            "take the address as a step input, or a declared environment variable or secret".into()
        }
        "absolute_binary" => "name the binary on PATH — \"git\", not \"/usr/bin/git\"".into(),
        _ => "run the program you need directly, named on PATH".into(),
    }
}

fn instead_in_step(kind: &str, input: bool) -> &'static str {
    match (kind, input) {
        ("loopback", true) => {
            "leave the address to a declared environment variable or secret each installation sets"
        }
        ("loopback", false) => {
            "take the address as a step input, or a declared environment variable or secret"
        }
        (_, true) => {
            "leave it to a declared environment variable or secret each installation sets, or to something the step reads while it runs"
        }
        (_, false) => {
            "take it as a step input, or have the step read it while it runs — its working directory is the step's own"
        }
    }
}

fn instead_in_prose(kind: &str) -> &'static str {
    if kind == "loopback" {
        "name a step input or a declared environment variable or secret that holds the address"
    } else {
        "refer to the step's working directory, or to a step input or declared environment variable the agent reads while it runs"
    }
}

/// What a kind of value is, in a few words (`WHAT[kind]`).
fn what(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "machine_path" => "a path that only exists on one machine",
        "windows_path" => "a Windows drive path",
        "unc_path" => "a Windows network share",
        "home_reference" => "somebody's home directory",
        "loopback" => "a loopback address",
        "absolute_binary" => "a binary named by absolute path",
        "shell_binary" => "a shell that is not the same, or not there, on every OS",
        _ => return None,
    })
}

/// A warning for a match, at `where_`, in `place`.
fn warning(where_: Value, m: Found, instead: String) -> Value {
    json!({ "where": where_, "text": m.text, "kind": m.kind, "instead": instead })
}

fn by_line(found: Vec<Found>, place: &str) -> Vec<Value> {
    let out = found.into_iter().map(|m| {
        let instead = instead_for(m.kind, place);
        warning(json!({ "in": place, "line": m.line }), m, instead)
    });
    out.collect()
}

/// Port of `codeMachineSpecificWarnings` (`packages/core/src/machineSpecific.ts:252`).
pub fn code_machine_specific_warnings(code: String) -> Result<Value, String> {
    Ok(Value::Array(by_line(values(&units(&code)), "code")))
}

fn code_warnings(code: &Js<'_>) -> Result<Vec<Value>, String> {
    Ok(by_line(values_of(code, "text")?, "code"))
}

/// `for (const x of value)`: arrays by element, strings by code point.
fn iterate(value: &Js<'_>) -> Result<Vec<Value>, String> {
    let not_iterable = |what: String| {
        Err(format!(
            "TypeError: {what} is not iterable (cannot read property Symbol(Symbol.iterator))"
        ))
    };
    match value.kind() {
        Kind::Array(a) => Ok(a.to_vec()),
        Kind::String(units) => Ok(char::decode_utf16(units.iter().copied())
            .map(|c| match c {
                Ok(c) => Value::String(c.to_string()),
                Err(e) => json!({ "$utf16": [e.unpaired_surrogate()] }),
            })
            .collect()),
        Kind::Number(n) => not_iterable(format!("number {}", number_to_string(n))),
        Kind::Bool(b) => not_iterable(format!("boolean {b}")),
        Kind::Undefined | Kind::Null | Kind::Object(_) => not_iterable("object".into()),
    }
}

/// `ABSOLUTE_BINARY`: `^(?:\/|~[\\/]|[A-Za-z]:[\\/]|\\\\)`.
fn absolute_binary(bin: &str) -> bool {
    let t = units(bin);
    lit(&t, 0, "/", false)
        || (lit(&t, 0, "~", false) && is(at(&t, 1), "\\/"))
        || (letter(at(&t, 0)) && is(at(&t, 1), ":") && is(at(&t, 2), "\\/"))
        || backslashes(&t, 0, 2)
}

fn manifest_warnings(manifest: &Js<'_>) -> Result<Vec<Value>, String> {
    let needs = manifest.get("needs")?;
    let bins = if needs.is_nullish() {
        Js::UNDEFINED
    } else {
        needs.get("bin")?
    };
    let bins = if bins.is_nullish() {
        Vec::new()
    } else {
        iterate(&bins)?
    };
    let mut warnings = Vec::new();
    for bin in &bins {
        let bin = Js::of(bin);
        let shown = bin.to_js_string();
        let place = json!({ "in": "manifest", "entry": format!("needs.bin \"{shown}\"") });
        let push = |warnings: &mut Vec<Value>, kind: &'static str| {
            warnings.push(json!({ "where": place, "text": bin.to_value(), "kind": kind, "instead": instead_for(kind, "manifest") }));
        };
        if absolute_binary(&shown) {
            push(&mut warnings, "absolute_binary");
        }
        let Some(name) = bin.as_string() else {
            return Err(if bin.is_nullish() {
                format!("TypeError: Cannot read properties of {shown} (reading 'split')")
            } else {
                "TypeError: bin.split is not a function".into()
            });
        };
        let last = name.rsplit(['\\', '/']).next().unwrap_or(&name);
        let lower = last.to_lowercase();
        let base = lower.strip_suffix(".exe").unwrap_or(&lower);
        if SHELLS.contains(&base) {
            push(&mut warnings, "shell_binary");
        }
    }
    Ok(warnings)
}

/// Port of `manifestMachineSpecificWarnings` (`packages/core/src/machineSpecific.ts:261`).
pub fn manifest_machine_specific_warnings(manifest: Value) -> Result<Value, String> {
    Ok(Value::Array(manifest_warnings(&Js::of(&manifest))?))
}

fn test_case_warnings(test: &Js<'_>) -> Result<Vec<Value>, String> {
    let source = units_of(&test.get("source")?, "source", "replace")?;
    let mut out = Vec::new();
    for m in values(&without_scripted_output(&source)) {
        let place = json!({ "in": "test", "description": test.get("description")?.to_value(), "line": m.line });
        let instead = instead_for(m.kind, "test");
        out.push(warning(place, m, instead));
    }
    Ok(out)
}

/// Port of `testCaseMachineSpecificWarnings` (`packages/core/src/machineSpecific.ts:273`).
pub fn test_case_machine_specific_warnings(test: Value) -> Result<Value, String> {
    Ok(Value::Array(test_case_warnings(&Js::of(&test))?))
}

/// Port of `moduleMachineSpecificWarnings` (`packages/core/src/machineSpecific.ts:283`).
pub fn module_machine_specific_warnings(module: Value) -> Result<Value, String> {
    let module = Js::of(&module);
    let mut out = code_warnings(&module.get("code")?)?;
    out.extend(manifest_warnings(&module.get("manifest")?)?);
    let tests = module.get("tests")?;
    if !tests.is_nullish() {
        let Kind::Array(tests) = tests.kind() else {
            return Err("TypeError: (module.tests ?? []).flatMap is not a function".into());
        };
        for test in tests {
            out.extend(test_case_warnings(&Js::of(test))?);
        }
    }
    Ok(Value::Array(out))
}

/// `Object.entries(value)` for the values JSON holds.
fn object_entries(value: &Js<'_>) -> Vec<(String, Value)> {
    match value.kind() {
        Kind::Object(o) => o.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        Kind::Array(a) => a
            .iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v.clone()))
            .collect(),
        Kind::String(units) => units
            .iter()
            .enumerate()
            .map(|(i, u)| {
                let unit = String::from_utf16(&[*u])
                    .map_or_else(|_| json!({ "$utf16": [u] }), Value::String);
                (i.to_string(), unit)
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn step_warnings(step: &Js<'_>) -> Result<Vec<Value>, String> {
    let mut fields = vec![("name".to_owned(), step.get("name")?.to_value(), false)];
    let summary = step.get("instructionsSummary")?;
    if summary.truthy() {
        fields.push(("instructions summary".into(), summary.to_value(), false));
    }
    let inputs = step.get("inputs")?;
    for (key, value) in object_entries(&inputs) {
        if matches!(Js::of(&value).kind(), Kind::String(_)) {
            fields.push((format!("input \"{key}\""), value, true));
        }
    }
    let mut out = Vec::new();
    for (field, value, input) in fields {
        let value = Js::of(&value);
        let multiline = match value.kind() {
            Kind::String(units) => units.contains(&u16::from(b'\n')),
            Kind::Array(_) => false,
            _ => {
                return Err(units_of(&value, "value", "includes")
                    .err()
                    .unwrap_or_default());
            }
        };
        for m in values_of(&value, "text")? {
            let line = if multiline {
                json!(m.line)
            } else {
                Value::Null
            };
            let place = json!({ "in": "step", "step": step.get("name")?.to_value(), "field": field, "line": line });
            let instead = instead_in_step(m.kind, input).into();
            out.push(warning(place, m, instead));
        }
    }
    Ok(out)
}

/// Port of `pipelineStepMachineSpecificWarnings` (`packages/core/src/machineSpecific.ts:304`).
pub fn pipeline_step_machine_specific_warnings(step: Value) -> Result<Value, String> {
    Ok(Value::Array(step_warnings(&Js::of(&step))?))
}

/// Port of `pipelineMachineSpecificWarnings` (`packages/core/src/machineSpecific.ts:326`).
pub fn pipeline_machine_specific_warnings(steps: Value) -> Result<Value, String> {
    let mut out = Vec::new();
    for step in Js::of(&steps).array_for("flatMap", "steps")? {
        out.extend(step_warnings(&Js::of(step))?);
    }
    Ok(Value::Array(out))
}

/// Port of `instructionsMachineSpecificWarnings` (`packages/core/src/machineSpecific.ts:342`).
pub fn instructions_machine_specific_warnings(
    instructions: String,
    shipped: Value,
) -> Result<Value, String> {
    let shipped = Js::of(&shipped);
    let trim = |s: &str| s.trim_matches(is_js_whitespace).to_owned();
    let theirs: Option<HashSet<String>> = if shipped.is_nullish() {
        None
    } else {
        let text = shipped
            .as_string()
            .ok_or("TypeError: shipped.split is not a function")?;
        Some(text.split('\n').map(trim).collect())
    };
    let lines: Vec<&str> = instructions.split('\n').collect();
    let found = values(&units(&instructions));
    let kept = found.into_iter().filter(|m| {
        theirs.as_ref().is_none_or(|theirs| {
            !theirs.contains(&trim(lines.get(m.line - 1).copied().unwrap_or("")))
        })
    });
    Ok(Value::Array(by_line(kept.collect(), "instructions")))
}

/// Port of `skillMachineSpecificWarnings` (`packages/core/src/machineSpecific.ts:351`).
pub fn skill_machine_specific_warnings(body: String) -> Result<Value, String> {
    Ok(Value::Array(by_line(values(&units(&body)), "skill")))
}

fn describe_place(where_: &Js<'_>) -> Result<Value, String> {
    let inn = where_.get("in")?;
    let field = |key: &str| -> Result<String, String> { Ok(where_.get(key)?.to_js_string()) };
    let text = if inn.is_str("code") {
        format!("code line {}", field("line")?)
    } else if inn.is_str("manifest") {
        format!("manifest {}", field("entry")?)
    } else if inn.is_str("test") {
        format!(
            "test case \"{}\" line {}",
            field("description")?,
            field("line")?
        )
    } else if inn.is_str("step") {
        let name = where_.get("step")?;
        let raw = units_of(&name, "where.step", "trim")?;
        let step = if String::from_utf16_lossy(&raw)
            .trim_matches(is_js_whitespace)
            .is_empty()
        {
            "an unnamed step".to_owned()
        } else {
            format!("step \"{}\"", name.to_js_string())
        };
        let line = where_.get("line")?;
        let line = if line.is_null() {
            String::new()
        } else {
            format!(" line {}", line.to_js_string())
        };
        format!("{step} {}{line}", field("field")?)
    } else if inn.is_str("instructions") {
        format!("instructions line {}", field("line")?)
    } else if inn.is_str("skill") {
        format!("skill body line {}", field("line")?)
    } else {
        return Ok(undefined_value());
    };
    Ok(Value::String(text))
}

/// Port of `describeMachineSpecificPlace` (`packages/core/src/machineSpecific.ts:360`).
pub fn describe_machine_specific_place(r#where: Value) -> Result<Value, String> {
    describe_place(&Js::of(&r#where))
}

/// `WHAT[key]` for a key `WHAT` does not own: what `Object.prototype` answers, as a string.
fn inherited(key: &str) -> String {
    const METHODS: &str = "toString toLocaleString valueOf hasOwnProperty isPrototypeOf propertyIsEnumerable __defineGetter__ __defineSetter__ __lookupGetter__ __lookupSetter__";
    match key {
        "constructor" => "function Object() { [native code] }".into(),
        "__proto__" => "[object Object]".into(),
        k if METHODS.split(' ').any(|m| m == k) => format!("function {k}() {{ [native code] }}"),
        _ => "undefined".into(),
    }
}

/// Port of `describeMachineSpecificWarning` (`packages/core/src/machineSpecific.ts:380`).
pub fn describe_machine_specific_warning(warning: Value) -> Result<String, String> {
    let warning = Js::of(&warning);
    let place = describe_place(&warning.get("where")?)?;
    let text = warning.get("text")?.to_js_string();
    let kind = warning.get("kind")?.to_js_string();
    let what = what(&kind).map_or_else(|| inherited(&kind), String::from);
    let instead = warning.get("instead")?.to_js_string();
    Ok(format!(
        "{}: \"{text}\" is {what} — {instead}.",
        Js::of(&place).to_js_string()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The matches as `line:text:kind`, joined by ` | `.
    fn found(text: &str) -> String {
        let all = values(&units(text)).into_iter();
        let all: Vec<_> = all
            .map(|m| format!("{}:{}:{}", m.line, m.text, m.kind))
            .collect();
        all.join(" | ")
    }

    #[test]
    fn paths_outside_urls_only() {
        let text = "see https://example.com/home/docs\nand /home/dev/app.";
        assert_eq!(found(text), "2:/home/dev/app.:machine_path");
        assert_eq!(found("file:///home/dev"), "1:/home/dev:machine_path");
        assert_eq!(found("src/home/x"), "");
    }

    #[test]
    fn windows_paths_win_over_home_directories() {
        assert_eq!(found("C:/Users/dev"), "1:C:/Users/dev:windows_path");
        assert_eq!(found(r"\\host\share\x"), r"1:\\host\share\x:unc_path");
    }

    #[test]
    fn loopback_ports_give_back_digits() {
        let local = "1:localhost:3000:loopback";
        assert_eq!(found("http://localhost:3000/x"), local);
        assert_eq!(found("localhost:3000abc"), "1:localhost:loopback");
        let home = "1:$home/x:home_reference | 1:${HOME}:home_reference";
        assert_eq!(found("$home/x ${HOME}"), home);
    }

    #[test]
    fn scripted_output_is_skipped() {
        let test = json!({ "description": "d", "source": "stderr: \"/home/dev\"\n/tmp/x" });
        let out = test_case_machine_specific_warnings(test).unwrap();
        assert_eq!(out.as_array().unwrap().len(), 1);
        assert_eq!(out[0]["text"], "/tmp/x");
    }

    #[test]
    fn manifests_name_shells_and_absolute_binaries() {
        let out = manifest_machine_specific_warnings(
            json!({ "needs": { "bin": ["/bin/BASH.exe", "git"] } }),
        )
        .unwrap();
        let kinds: Vec<_> = out
            .as_array()
            .unwrap()
            .iter()
            .map(|w| w["kind"].clone())
            .collect();
        assert_eq!(kinds, vec![json!("absolute_binary"), json!("shell_binary")]);
        assert!(manifest_machine_specific_warnings(json!({ "needs": { "bin": 5 } })).is_err());
    }

    #[test]
    fn warnings_read_as_sentences() {
        let w = json!({ "where": { "in": "step", "step": " ", "field": "name", "line": null }, "text": "~/x", "kind": "toString", "instead": "i" });
        assert_eq!(
            describe_machine_specific_warning(w).unwrap(),
            "an unnamed step name: \"~/x\" is function toString() { [native code] } — i."
        );
    }
}
