//! The Rust port of `packages/core/src/memory.ts`: the pure helpers of EO's memory (EO-478).
//!
//! Values are read with JS semantics (`eo_js`), so an input the types never promised answers
//! as the original answers it. `normalize("NFKC")` runs on ICU4X's data (`icu_normalizer`),
//! and `hasSkillSection` builds its pattern at run time from the section it is given, as the
//! original does: [`jsre`] is a small backtracking engine for JS regex syntax without the `u`
//! flag, so a section holding regex syntax matches, or fails to compile, as V8's would.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind, is_js_whitespace};
use icu_normalizer::ComposingNormalizerBorrowed;
use regex::Regex;
use serde_json::{Map, Value, json};
use std::sync::OnceLock;

// recorded-literal: the constant MEMORY_NOTE_PROJECT_SCOPE from @eo/core
const MEMORY_NOTE_PROJECT_SCOPE: &str = "project";
// recorded-literal: the constant MAX_MEMORY_NOTE_CHARS from @eo/core
const MAX_MEMORY_NOTE_CHARS: usize = 1_000;
// recorded-literal: the constant MEMORY_NOTE_REPLACES from @eo/core
const MEMORY_NOTE_REPLACES: &str = "replaces";
// recorded-literal: the constant MEMORY_SEARCH_MIN_WORD_CHARS from @eo/core
const MEMORY_SEARCH_MIN_WORD_CHARS: usize = 3;

/// `/[\p{L}\p{N}]+/gu`.
fn letters_and_digits() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    // INFALLIBLE: a fixed, valid pattern.
    RE.get_or_init(|| Regex::new(r"[\p{L}\p{N}]+").unwrap_or_else(|_| unreachable!()))
}

fn nfkc(value: &str) -> String {
    ComposingNormalizerBorrowed::new_nfkc()
        .normalize(value)
        .into_owned()
}

/// `value.trim()`.
fn js_trim(value: &str) -> &str {
    value.trim_matches(is_js_whitespace)
}

/// `value.method(...)` on a value that must be a string to have the method.
fn string_for(value: &Js<'_>, path: &str, method: &str) -> Result<String, String> {
    match value.kind() {
        Kind::Undefined | Kind::Null => Err(format!(
            "TypeError: Cannot read properties of {} (reading '{method}')",
            if value.is_null() { "null" } else { "undefined" }
        )),
        _ => value
            .as_string()
            .ok_or_else(|| format!("TypeError: {path}.{method} is not a function")),
    }
}

/// `n.toLocaleString("en-US")` for a whole number of characters.
fn grouped(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Port of `containerScopeName` (`packages/core/src/memory.ts:40`).
pub fn container_scope_name(item: Value) -> Result<String, String> {
    let item = Js::of(&item);
    Ok(format!(
        "{} {}",
        item.get("key")?.to_js_string(),
        item.get("title")?.to_js_string()
    ))
}

fn refused(problem: String) -> Value {
    json!({ "ok": false, "problem": problem })
}

/// Port of `checkMemoryNote` (`packages/core/src/memory.ts:396`).
pub fn check_memory_note(note: Value, scopes: Value) -> Result<Value, String> {
    let note = Js::of(&note);
    let scopes = Js::of(&scopes);
    let scope_arg = note.get("scope")?;
    let Some(wanted_raw) = scope_arg.as_string().filter(|s| !js_trim(s).is_empty()) else {
        return Ok(refused(format!(
            "A note needs a scope: \"{MEMORY_NOTE_PROJECT_SCOPE}\", or the id of a workspace or container this run works in."
        )));
    };
    let Some(text) = note
        .get("text")?
        .as_string()
        .filter(|s| !js_trim(s).is_empty())
    else {
        return Ok(refused(
            "A note needs some text. Nothing was written.".into(),
        ));
    };
    let Some(replaces) = note_replaces(&note.get("replaces")?) else {
        return Ok(refused(format!(
            "`{MEMORY_NOTE_REPLACES}` is a list of the ids of memory entries this note replaces, each a non-empty string. Nothing was written."
        )));
    };
    let body = js_trim(&text);
    let length = body.encode_utf16().count();
    if length > MAX_MEMORY_NOTE_CHARS {
        return Ok(refused(format!(
            "The note is {} characters, and a note may be at most {}. Nothing was written; shorten it to the one fact worth keeping.",
            grouped(length),
            grouped(MAX_MEMORY_NOTE_CHARS)
        )));
    }
    let wanted = js_trim(&wanted_raw);
    let wanted_js = Value::String(wanted.to_owned());
    let is_project = |candidate: &Js<'_>| Ok(candidate.get("kind")?.is_str("project"));
    let scope = if wanted == MEMORY_NOTE_PROJECT_SCOPE {
        scopes.find("scopes", is_project)?
    } else {
        scopes.find("scopes", |candidate| {
            Ok(candidate.get("id")?.strict_eq(&Js::of(&wanted_js)))
        })?
    };
    let Some(scope) = scope.map(Js::of).filter(Js::truthy) else {
        let others = scopes.filter("scopes", |candidate| Ok(!is_project(candidate)?))?;
        let mut choices = Vec::new();
        if scopes.some("scopes", is_project)? {
            choices.push(format!("\"{MEMORY_NOTE_PROJECT_SCOPE}\""));
        }
        for candidate in others {
            let candidate = Js::of(candidate);
            choices.push(format!(
                "\"{}\" ({})",
                candidate.get("id")?.to_js_string(),
                candidate.get("name")?.to_js_string()
            ));
        }
        return Ok(refused(if choices.is_empty() {
            "This run has no memory to write to. Nothing was written.".into()
        } else {
            format!(
                "\"{wanted}\" is not a scope this run works in, so nothing was written. Use {}.",
                choices.join(" or ")
            )
        }));
    };
    Ok(json!({
        "ok": true,
        "scope": { "kind": scope.get("kind")?.to_value(), "id": scope.get("id")?.to_value() },
        "body": body,
        "replaces": replaces,
    }))
}

/// Port of `noteReplaces`: trimmed and each id once, empty where absent, `None` where it is
/// not a list of ids.
fn note_replaces(value: &Js<'_>) -> Option<Vec<String>> {
    match value.kind() {
        Kind::Undefined | Kind::Null => Some(Vec::new()),
        Kind::Array(items) => {
            let mut ids: Vec<String> = Vec::new();
            for id in items {
                let id = Js::of(id).as_string()?;
                let id = js_trim(&id);
                if id.is_empty() {
                    return None;
                }
                if !ids.iter().any(|seen| seen == id) {
                    ids.push(id.to_owned());
                }
            }
            Some(ids)
        }
        _ => None,
    }
}

/// Port of `hasSkillSection` (`packages/core/src/memory.ts:854`).
pub fn has_skill_section(body: String, section: String) -> Result<bool, String> {
    let source = format!("^#{{1,6}}[ \\t]+{section}[ \\t]*:?[ \\t]*$");
    let pattern = jsre::Pattern::compile(&source, true, true).map_err(|message| {
        format!("SyntaxError: Invalid regular expression: /{source}/im: {message}")
    })?;
    let units: Vec<u16> = body.encode_utf16().collect();
    Ok(pattern.test(&units))
}

/// Port of `skillProposalFingerprint` (`packages/core/src/memory.ts:931`).
pub fn skill_proposal_fingerprint(proposal: Value) -> Result<String, String> {
    let proposal = Js::of(&proposal);
    let description = string_for(
        &proposal.get("description")?,
        "proposal.description",
        "normalize",
    )?;
    let folded = nfkc(&description).to_lowercase();
    let folded = replace_non_word(&folded);
    let scope = proposal.get("scope")?;
    let kind = scope.get("kind")?.to_js_string();
    let id = scope.get("id")?.to_js_string();
    let slug = string_for(&proposal.get("slug")?, "proposal.slug", "trim")?;
    Ok(format!(
        "{kind}:{id}:{}:{}",
        js_trim(&slug).to_lowercase(),
        js_trim(&folded)
    ))
}

/// `value.replace(/[^\p{L}\p{N}]+/gu, " ")`.
fn replace_non_word(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut last = 0;
    for word in letters_and_digits().find_iter(value) {
        if word.start() > last {
            out.push(' ');
        }
        out.push_str(word.as_str());
        last = word.end();
    }
    if last < value.len() {
        out.push(' ');
    }
    out
}

/// A key JS orders before the others: an array index, ascending.
/// (Copied from `rust/core-itemextensions-rs`.)
fn array_index(key: &str) -> Option<u32> {
    let n = key.parse::<u32>().ok()?;
    (n != u32::MAX && n.to_string() == key).then_some(n)
}

/// A property defined on an object literal, in JS property order.
fn define(object: &mut Map<String, Value>, key: String, value: Value) {
    if let Some(slot) = object.get_mut(&key) {
        *slot = value;
        return;
    }
    let at = array_index(&key).map_or(object.len(), |n| {
        object
            .keys()
            .take_while(|k| array_index(k).is_some_and(|m| m < n))
            .count()
    });
    object.shift_insert(at, key, value);
}

/// `...value` in an object literal: own enumerable properties, a string's code units.
fn spread_into(object: &mut Map<String, Value>, value: &Js<'_>) {
    match value.kind() {
        Kind::Object(o) => o
            .iter()
            .for_each(|(k, v)| define(object, k.clone(), v.clone())),
        Kind::Array(a) => a
            .iter()
            .enumerate()
            .for_each(|(i, v)| define(object, i.to_string(), v.clone())),
        Kind::String(u) => u.iter().enumerate().for_each(|(i, unit)| {
            let s = String::from_utf16(&[*unit])
                .map_or_else(|_| json!({ "$utf16": [unit] }), Value::String);
            define(object, i.to_string(), s);
        }),
        _ => {}
    }
}

/// Port of `summariseConsolidation` (`packages/core/src/memory.ts:1038`).
pub fn summarise_consolidation(view: Value) -> Result<Value, String> {
    let view = Js::of(&view);
    let mut out = Map::new();
    spread_into(&mut out, &view);
    let replaced = view.get("retiredIds")?.get("length")?.to_value();
    define(&mut out, "replacedCount".into(), replaced);
    let produced = view.get("writtenIds")?.get("length")?.to_value();
    define(&mut out, "producedCount".into(), produced);
    let restored = !view.get("restoredAt")?.is_null();
    define(&mut out, "restored".into(), Value::Bool(restored));
    Ok(Value::Object(out))
}

/// Port of `memoryEntryState` (`packages/core/src/memory.ts:1154`).
pub fn memory_entry_state(entry: Value) -> Result<Value, String> {
    let entry = Js::of(&entry);
    if entry.get("retiredAt")?.is_null() {
        return Ok(json!("active"));
    }
    Ok(json!(
        if entry.get("retiredReason")?.is_str("consolidated") {
            "consolidated"
        } else {
            "retired"
        }
    ))
}

/// Port of `memorySearchWords` (`packages/core/src/memory.ts:1172`).
pub fn memory_search_words(query: String) -> Result<Vec<String>, String> {
    let folded = nfkc(&query).to_uppercase().to_lowercase();
    let mut words: Vec<String> = Vec::new();
    for word in letters_and_digits().find_iter(&folded) {
        let word = word.as_str();
        if word.chars().count() >= MEMORY_SEARCH_MIN_WORD_CHARS && !words.iter().any(|w| w == word)
        {
            words.push(word.to_owned());
        }
    }
    Ok(words)
}

/// A JS regular expression without the `u` flag (Annex B syntax), over UTF-16 code units.
mod jsre {
    use std::collections::HashMap;
    use std::sync::OnceLock;

    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Esc {
        Digit,
        Word,
        Space,
    }

    #[derive(Debug, Clone)]
    enum Item {
        Range(u16, u16),
        Class(Esc, bool),
    }

    #[derive(Debug, Clone)]
    enum Node {
        Unit(u16),
        Any,
        Set(Vec<Item>, bool),
        Start,
        End,
        Boundary(bool),
        Group(Box<Node>, Option<usize>),
        Look(Box<Node>, bool, bool),
        Back(usize),
        Named(Vec<u16>),
        Seq(Vec<Node>),
        Alt(Vec<Node>),
        Repeat(Box<Node>, u32, Option<u32>, bool, (usize, usize)),
    }

    pub struct Pattern {
        root: Node,
        groups: usize,
        icase: bool,
        multiline: bool,
    }

    fn is_line_terminator(u: u16) -> bool {
        matches!(u, 0x0A | 0x0D | 0x2028 | 0x2029)
    }

    fn is_word(u: u16) -> bool {
        u < 128 && (u8::try_from(u).is_ok_and(|b| b.is_ascii_alphanumeric() || b == b'_'))
    }

    fn class_has(esc: Esc, u: u16) -> bool {
        match esc {
            Esc::Digit => (0x30..=0x39).contains(&u),
            Esc::Word => is_word(u),
            Esc::Space => char::from_u32(u32::from(u)).is_some_and(eo_js::is_js_whitespace),
        }
    }

    /// `Canonicalize(ch)` without `u`: the simple upper case, unless it is several units or
    /// takes a non-ASCII unit to an ASCII one.
    fn canonicalize(u: u16) -> u16 {
        let Some(c) = char::from_u32(u32::from(u)) else {
            return u;
        };
        let mut upper = c.to_uppercase();
        let (Some(first), None) = (upper.next(), upper.next()) else {
            return u;
        };
        match u16::try_from(u32::from(first)) {
            Ok(cu) if !(u >= 128 && cu < 128) => cu,
            _ => u,
        }
    }

    /// Every unit by its canonical form, and the units that share each.
    type CaseTable = (Vec<u16>, HashMap<u16, Vec<u16>>);

    fn case_table() -> &'static CaseTable {
        static TABLE: OnceLock<CaseTable> = OnceLock::new();
        TABLE.get_or_init(|| {
            let canon: Vec<u16> = (0..=u16::MAX).map(canonicalize).collect();
            let mut classes: HashMap<u16, Vec<u16>> = HashMap::new();
            for (u, c) in (0..=u16::MAX).zip(canon.iter()) {
                classes.entry(*c).or_default().push(u);
            }
            (canon, classes)
        })
    }

    struct Parser<'s> {
        src: &'s [u16],
        at: usize,
        groups: usize,
        names: Vec<(Vec<u16>, usize)>,
        total_groups: usize,
        has_names: bool,
    }

    type Parsed<T> = Result<T, &'static str>;

    impl Parser<'_> {
        fn peek(&self) -> Option<u16> {
            self.src.get(self.at).copied()
        }

        fn peek_at(&self, offset: usize) -> Option<u16> {
            self.src.get(self.at + offset).copied()
        }

        fn eat(&mut self, unit: u8) -> bool {
            if self.peek() == Some(u16::from(unit)) {
                self.at += 1;
                true
            } else {
                false
            }
        }

        fn disjunction(&mut self) -> Parsed<Node> {
            let mut alternatives = vec![self.alternative()?];
            while self.eat(b'|') {
                alternatives.push(self.alternative()?);
            }
            Ok(if alternatives.len() == 1 {
                alternatives.remove(0)
            } else {
                Node::Alt(alternatives)
            })
        }

        fn alternative(&mut self) -> Parsed<Node> {
            let mut terms = Vec::new();
            while let Some(u) = self.peek() {
                if u == u16::from(b'|') || u == u16::from(b')') {
                    break;
                }
                let groups_before = self.groups;
                let (atom, quantifiable) = self.term()?;
                terms.push(if quantifiable {
                    self.quantified(atom, groups_before)?
                } else {
                    if self.quantifier_ahead() {
                        return Err(if matches!(atom, Node::Look(_, false, _)) {
                            "Invalid quantifier"
                        } else {
                            "Nothing to repeat"
                        });
                    }
                    atom
                });
            }
            Ok(Node::Seq(terms))
        }

        /// A braced quantifier at the cursor, without consuming it: `(min, max, length)`.
        fn braced(&self) -> Option<(u32, Option<u32>, usize)> {
            let mut i = self.at;
            if self.src.get(i) != Some(&u16::from(b'{')) {
                return None;
            }
            i += 1;
            let number = |i: &mut usize| {
                let start = *i;
                let mut n: u32 = 0;
                while let Some(d) = self.src.get(*i).filter(|d| (0x30..=0x39).contains(*d)) {
                    n = n.saturating_mul(10).saturating_add(u32::from(*d - 0x30));
                    *i += 1;
                }
                (*i > start).then_some(n)
            };
            let min = number(&mut i)?;
            let max = if self.src.get(i) == Some(&u16::from(b',')) {
                i += 1;
                number(&mut i)
            } else {
                Some(min)
            };
            (self.src.get(i) == Some(&u16::from(b'}'))).then_some((min, max, i + 1 - self.at))
        }

        fn quantifier_ahead(&self) -> bool {
            matches!(self.peek(), Some(0x2A | 0x2B | 0x3F)) || self.braced().is_some()
        }

        fn quantified(&mut self, atom: Node, groups_before: usize) -> Parsed<Node> {
            let (min, max) = match self.peek() {
                Some(0x2A) => (0, None),
                Some(0x2B) => (1, None),
                Some(0x3F) => (0, Some(1)),
                _ => match self.braced() {
                    Some((min, max, length)) => {
                        if max.is_some_and(|max| max < min) {
                            return Err("numbers out of order in {} quantifier");
                        }
                        self.at += length - 1;
                        (min, max)
                    }
                    None => return Ok(atom),
                },
            };
            self.at += 1;
            let greedy = !self.eat(b'?');
            Ok(Node::Repeat(
                Box::new(atom),
                min,
                max,
                greedy,
                (groups_before, self.groups),
            ))
        }

        /// One term, and whether a quantifier may follow it.
        fn term(&mut self) -> Parsed<(Node, bool)> {
            let Some(u) = self.peek() else {
                return Err("Unterminated group");
            };
            self.at += 1;
            Ok(match u {
                0x5E => (Node::Start, false),
                0x24 => (Node::End, false),
                0x2E => (Node::Any, true),
                0x2A | 0x2B | 0x3F => return Err("Nothing to repeat"),
                0x7B => {
                    self.at -= 1;
                    if self.braced().is_some() {
                        return Err("Nothing to repeat");
                    }
                    self.at += 1;
                    (Node::Unit(u), true)
                }
                0x5B => (self.class()?, true),
                0x28 => self.group()?,
                0x5C => self.atom_escape()?,
                _ => (Node::Unit(u), true),
            })
        }

        fn group(&mut self) -> Parsed<(Node, bool)> {
            let mut capture = None;
            let mut look = None;
            let mut named = None;
            if self.eat(b'?') {
                match self.peek() {
                    Some(0x3A) => self.at += 1,
                    Some(0x3D) => look = Some((true, false)),
                    Some(0x21) => look = Some((true, true)),
                    Some(0x3C) if matches!(self.peek_at(1), Some(0x3D | 0x21)) => {
                        self.at += 1;
                        look = Some((false, self.peek() == Some(0x21)));
                    }
                    Some(0x3C) => {
                        self.at += 1;
                        let name = self.group_name()?;
                        self.groups += 1;
                        named = Some(name);
                        capture = Some(self.groups);
                    }
                    _ => return Err("Invalid group"),
                }
                if look.is_some() {
                    self.at += 1;
                }
            } else {
                self.groups += 1;
                capture = Some(self.groups);
            }
            let inner = self.disjunction()?;
            if !self.eat(b')') {
                return Err("Unterminated group");
            }
            // V8 finds a name used twice as the second group closes.
            if let (Some(name), Some(n)) = (named, capture) {
                if self.names.iter().any(|(seen, _)| *seen == name) {
                    return Err("Duplicate capture group name");
                }
                self.names.push((name, n));
            }
            Ok(match look {
                // Annex B: a lookahead may be quantified, a lookbehind may not.
                Some((ahead, negative)) => (Node::Look(Box::new(inner), ahead, negative), ahead),
                None => (Node::Group(Box::new(inner), capture), true),
            })
        }

        fn group_name(&mut self) -> Parsed<Vec<u16>> {
            let start = self.at;
            while let Some(u) = self.peek() {
                if u == u16::from(b'>') {
                    let name = self.src[start..self.at].to_vec();
                    self.at += 1;
                    let valid = name.first().is_some_and(|f| {
                        char::from_u32(u32::from(*f))
                            .is_some_and(|c| c == '$' || c == '_' || c.is_alphabetic())
                    }) && name.iter().all(|u| {
                        char::from_u32(u32::from(*u))
                            .is_some_and(|c| c == '$' || c == '_' || c.is_alphanumeric())
                    });
                    return if valid {
                        Ok(name)
                    } else {
                        Err("Invalid capture group name")
                    };
                }
                self.at += 1;
            }
            Err("Invalid capture group name")
        }

        fn class_escape(&mut self, in_class: bool) -> Parsed<Result<u16, (Esc, bool)>> {
            let Some(u) = self.peek() else {
                return Err("\\ at end of pattern");
            };
            self.at += 1;
            let esc = |e, negated| Ok(Err((e, negated)));
            match u8::try_from(u).unwrap_or(0) {
                b'd' => esc(Esc::Digit, false),
                b'D' => esc(Esc::Digit, true),
                b'w' => esc(Esc::Word, false),
                b'W' => esc(Esc::Word, true),
                b's' => esc(Esc::Space, false),
                b'S' => esc(Esc::Space, true),
                b'b' if in_class => Ok(Ok(0x08)),
                b'k' if in_class && self.has_names => Err("Invalid escape"),
                b'f' => Ok(Ok(0x0C)),
                b'n' => Ok(Ok(0x0A)),
                b'r' => Ok(Ok(0x0D)),
                b't' => Ok(Ok(0x09)),
                b'v' => Ok(Ok(0x0B)),
                b'c' => {
                    let control = self.peek().filter(|c| {
                        u8::try_from(*c).is_ok_and(|b| {
                            b.is_ascii_alphabetic()
                                || (in_class && (b.is_ascii_digit() || b == b'_'))
                        })
                    });
                    Ok(Ok(match control {
                        Some(c) => {
                            self.at += 1;
                            c % 32
                        }
                        None => {
                            self.at -= 1;
                            0x5C
                        }
                    }))
                }
                b'x' => Ok(Ok(self.hex(2).unwrap_or(u))),
                b'u' => Ok(Ok(self.hex(4).unwrap_or(u))),
                b'0'..=b'7' => {
                    // A legacy octal escape: up to three digits, at most \377.
                    let mut n = u32::from(u - 0x30);
                    for _ in 0..2 {
                        match self.peek().filter(|d| (0x30..=0x37).contains(d)) {
                            Some(d) if n * 8 + u32::from(d - 0x30) <= 0o377 => {
                                n = n * 8 + u32::from(d - 0x30);
                                self.at += 1;
                            }
                            _ => break,
                        }
                    }
                    Ok(Ok(u16::try_from(n).unwrap_or(0)))
                }
                _ => Ok(Ok(u)),
            }
        }

        fn hex(&mut self, digits: usize) -> Option<u16> {
            let text = self.src.get(self.at..self.at + digits)?;
            let text = String::from_utf16(text).ok()?;
            if !text.chars().all(|c| c.is_ascii_hexdigit()) {
                return None;
            }
            let n = u16::from_str_radix(&text, 16).ok()?;
            self.at += digits;
            Some(n)
        }

        fn atom_escape(&mut self) -> Parsed<(Node, bool)> {
            match self.peek() {
                None => Err("\\ at end of pattern"),
                Some(0x62) | Some(0x42) => {
                    self.at += 1;
                    Ok((Node::Boundary(self.src[self.at - 1] == 0x42), false))
                }
                Some(d @ 0x31..=0x39) => {
                    let start = self.at;
                    let mut n: usize = 0;
                    while let Some(d) = self.peek().filter(|d| (0x30..=0x39).contains(d)) {
                        n = n.saturating_mul(10).saturating_add(usize::from(d - 0x30));
                        self.at += 1;
                    }
                    if n <= self.total_groups {
                        return Ok((Node::Back(n), true));
                    }
                    self.at = start;
                    if d >= 0x38 {
                        self.at += 1;
                        return Ok((Node::Unit(d), true));
                    }
                    let unit = self.class_escape(false)?.unwrap_or(d);
                    Ok((Node::Unit(unit), true))
                }
                Some(0x6B) if self.has_names => {
                    self.at += 1;
                    if !self.eat(b'<') {
                        return Err("Invalid named reference");
                    }
                    let name = self.group_name().map_err(|_| "Invalid named reference")?;
                    Ok((Node::Named(name), true))
                }
                _ => Ok(match self.class_escape(false)? {
                    Ok(unit) => (Node::Unit(unit), true),
                    Err((esc, negated)) => {
                        (Node::Set(vec![Item::Class(esc, false)], negated), true)
                    }
                }),
            }
        }

        fn class(&mut self) -> Parsed<Node> {
            let negated = self.eat(b'^');
            let mut items = Vec::new();
            loop {
                let Some(u) = self.peek() else {
                    return Err("Unterminated character class");
                };
                if u == u16::from(b']') {
                    self.at += 1;
                    return Ok(Node::Set(items, negated));
                }
                let first = self.class_atom()?;
                if self.peek() == Some(u16::from(b'-'))
                    && self.peek_at(1).is_some_and(|n| n != u16::from(b']'))
                {
                    self.at += 1;
                    let second = self.class_atom()?;
                    match (first, second) {
                        (Ok(a), Ok(b)) => {
                            if b < a {
                                return Err("Range out of order in character class");
                            }
                            items.push(Item::Range(a, b));
                        }
                        // Annex B: a range with a class escape at either end is its parts and `-`.
                        (a, b) => {
                            for part in [a, Ok(u16::from(b'-')), b] {
                                items.push(match part {
                                    Ok(u) => Item::Range(u, u),
                                    Err((e, n)) => Item::Class(e, n),
                                });
                            }
                        }
                    }
                } else {
                    items.push(match first {
                        Ok(u) => Item::Range(u, u),
                        Err((e, n)) => Item::Class(e, n),
                    });
                }
            }
        }

        fn class_atom(&mut self) -> Parsed<Result<u16, (Esc, bool)>> {
            let Some(u) = self.peek() else {
                return Err("Unterminated character class");
            };
            self.at += 1;
            if u == u16::from(b'\\') {
                if self.peek().is_none() {
                    return Err("\\ at end of pattern");
                }
                return self.class_escape(true);
            }
            Ok(Ok(u))
        }
    }

    fn resolve_names(node: &mut Node, names: &[(Vec<u16>, usize)]) -> Result<(), &'static str> {
        match node {
            Node::Named(name) => {
                let found = names.iter().find(|(n, _)| n == name);
                *node = Node::Back(found.ok_or("Invalid named capture referenced")?.1);
                Ok(())
            }
            Node::Group(inner, _) | Node::Look(inner, _, _) | Node::Repeat(inner, ..) => {
                resolve_names(inner, names)
            }
            Node::Seq(nodes) | Node::Alt(nodes) => {
                nodes.iter_mut().try_for_each(|n| resolve_names(n, names))
            }
            _ => Ok(()),
        }
    }

    /// How many groups the pattern opens, and whether any is named: a `\N` is a reference
    /// only when N is at most the first, and `\k` is one only with the second.
    fn number_names(src: &[u16]) -> (usize, bool) {
        let (mut groups, mut named, mut i, mut in_class) = (0, false, 0, false);
        while i < src.len() {
            match src[i] {
                0x5C => i += 1,
                0x5B => in_class = true,
                0x5D => in_class = false,
                0x28 if !in_class => {
                    if src.get(i + 1) != Some(&0x3F) {
                        groups += 1;
                    } else if src.get(i + 2) == Some(&0x3C)
                        && !matches!(src.get(i + 3), Some(0x3D | 0x21))
                    {
                        groups += 1;
                        named = true;
                    }
                }
                _ => {}
            }
            i += 1;
        }
        (groups, named)
    }

    type Caps = Vec<Option<(usize, usize)>>;

    impl Pattern {
        pub fn compile(
            source: &str,
            icase: bool,
            multiline: bool,
        ) -> Result<Pattern, &'static str> {
            let src: Vec<u16> = source.encode_utf16().collect();
            let (total_groups, has_names) = number_names(&src);
            let mut parser = Parser {
                src: &src,
                at: 0,
                groups: 0,
                names: Vec::new(),
                total_groups,
                has_names,
            };
            let mut root = parser.disjunction()?;
            if parser.at < src.len() {
                return Err("Unmatched ')'");
            }
            resolve_names(&mut root, &parser.names)?;
            Ok(Pattern {
                root,
                groups: parser.groups,
                icase,
                multiline,
            })
        }

        /// `regex.test(text)`.
        pub fn test(&self, text: &[u16]) -> bool {
            (0..=text.len()).any(|start| {
                let mut caps: Caps = vec![None; self.groups + 1];
                self.matches(&self.root, text, start, &mut caps, &mut |_, _| true)
            })
        }

        fn eq_unit(&self, a: u16, b: u16) -> bool {
            a == b
                || (self.icase && case_table().0[usize::from(a)] == case_table().0[usize::from(b)])
        }

        fn in_set(&self, items: &[Item], negated: bool, u: u16) -> bool {
            let hit = |u: u16| {
                items.iter().any(|item| match item {
                    Item::Range(a, b) => (*a..=*b).contains(&u),
                    Item::Class(e, n) => class_has(*e, u) != *n,
                })
            };
            let found = if self.icase {
                let (canon, classes) = case_table();
                classes
                    .get(&canon[usize::from(u)])
                    .map_or_else(|| hit(u), |same| same.iter().any(|u| hit(*u)))
            } else {
                hit(u)
            };
            found != negated
        }

        /// Whether `node` matches the single unit `u`, for the nodes that match one unit.
        fn single(&self, node: &Node, u: u16) -> Option<bool> {
            match node {
                Node::Unit(c) => Some(self.eq_unit(*c, u)),
                Node::Any => Some(!is_line_terminator(u)),
                Node::Set(items, negated) => Some(self.in_set(items, *negated, u)),
                _ => None,
            }
        }

        fn at_word(text: &[u16], i: usize) -> bool {
            i < text.len() && is_word(text[i])
        }

        fn matches(
            &self,
            node: &Node,
            text: &[u16],
            i: usize,
            caps: &mut Caps,
            k: &mut dyn FnMut(usize, &mut Caps) -> bool,
        ) -> bool {
            if let Some(hit) = text.get(i).and_then(|u| self.single(node, *u)) {
                return hit && k(i + 1, caps);
            }
            match node {
                Node::Unit(_) | Node::Any | Node::Set(..) | Node::Named(_) => false,
                Node::Start => {
                    (i == 0 || (self.multiline && is_line_terminator(text[i - 1]))) && k(i, caps)
                }
                Node::End => {
                    (i == text.len() || (self.multiline && is_line_terminator(text[i])))
                        && k(i, caps)
                }
                Node::Boundary(negated) => {
                    let at = (i > 0 && Self::at_word(text, i - 1)) != Self::at_word(text, i);
                    at != *negated && k(i, caps)
                }
                Node::Group(inner, capture) => {
                    let capture = *capture;
                    self.matches(inner, text, i, caps, &mut |end, caps| {
                        let Some(n) = capture else {
                            return k(end, caps);
                        };
                        let saved = caps[n];
                        caps[n] = Some((i, end));
                        if k(end, caps) {
                            return true;
                        }
                        caps[n] = saved;
                        false
                    })
                }
                Node::Look(inner, ahead, negative) => {
                    let mut trial = caps.clone();
                    let found = if *ahead {
                        self.matches(inner, text, i, &mut trial, &mut |_, _| true)
                    } else {
                        (0..=i).rev().any(|start| {
                            trial = caps.clone();
                            self.matches(inner, text, start, &mut trial, &mut |end, _| end == i)
                        })
                    };
                    if *negative {
                        !found && k(i, caps)
                    } else if found {
                        let saved = std::mem::replace(caps, trial);
                        k(i, caps) || {
                            *caps = saved;
                            false
                        }
                    } else {
                        false
                    }
                }
                Node::Back(n) => {
                    let Some((s, e)) = caps.get(*n).copied().flatten() else {
                        return k(i, caps);
                    };
                    let length = e - s;
                    i + length <= text.len()
                        && (0..length).all(|j| self.eq_unit(text[s + j], text[i + j]))
                        && k(i + length, caps)
                }
                Node::Seq(nodes) => self.sequence(nodes, text, i, caps, k),
                Node::Alt(nodes) => nodes
                    .iter()
                    .any(|alternative| self.matches(alternative, text, i, caps, k)),
                Node::Repeat(inner, min, max, greedy, groups) => {
                    if *greedy && self.single(inner, 0).is_some() {
                        let limit = max.map_or(usize::MAX, |m| m as usize);
                        let mut count = 0;
                        while count < limit
                            && text
                                .get(i + count)
                                .is_some_and(|u| self.single(inner, *u) == Some(true))
                        {
                            count += 1;
                        }
                        return (*min as usize..=count).rev().any(|c| k(i + c, caps));
                    }
                    self.repeat(inner, *min, *max, *greedy, *groups, 0, text, i, caps, k)
                }
            }
        }

        fn sequence(
            &self,
            nodes: &[Node],
            text: &[u16],
            i: usize,
            caps: &mut Caps,
            k: &mut dyn FnMut(usize, &mut Caps) -> bool,
        ) -> bool {
            match nodes.split_first() {
                None => k(i, caps),
                Some((first, rest)) => self.matches(first, text, i, caps, &mut |j, caps| {
                    self.sequence(rest, text, j, caps, k)
                }),
            }
        }

        #[expect(clippy::too_many_arguments, reason = "one quantifier's whole state")]
        fn repeat(
            &self,
            inner: &Node,
            min: u32,
            max: Option<u32>,
            greedy: bool,
            groups: (usize, usize),
            count: u32,
            text: &[u16],
            i: usize,
            caps: &mut Caps,
            k: &mut dyn FnMut(usize, &mut Caps) -> bool,
        ) -> bool {
            let more = |caps: &mut Caps, k: &mut dyn FnMut(usize, &mut Caps) -> bool| {
                if max.is_some_and(|m| count >= m) {
                    return false;
                }
                let saved = caps.clone();
                for slot in &mut caps[groups.0 + 1..=groups.1] {
                    *slot = None;
                }
                let hit = self.matches(inner, text, i, caps, &mut |j, caps| {
                    // An iteration past the minimum that matched nothing ends the loop.
                    if j == i && count >= min {
                        return false;
                    }
                    self.repeat(
                        inner,
                        min,
                        max,
                        greedy,
                        groups,
                        count.saturating_add(1),
                        text,
                        j,
                        caps,
                        k,
                    )
                });
                if !hit {
                    *caps = saved;
                }
                hit
            };
            if count < min {
                return more(caps, k);
            }
            // Greedy tries one more iteration before the rest of the pattern; lazy, after.
            if greedy {
                if more(caps, k) {
                    return true;
                }
                k(i, caps)
            } else {
                if k(i, caps) {
                    return true;
                }
                more(caps, k)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scopes() -> Value {
        json!([
            { "kind": "project", "id": "project-p", "name": "Payments" },
            { "kind": "workspace", "id": "workspace-w", "name": "api" },
        ])
    }

    #[test]
    fn notes_find_their_scope() {
        let out =
            check_memory_note(json!({ "scope": " project ", "text": " x " }), scopes()).unwrap();
        assert_eq!(
            out,
            json!({ "ok": true, "scope": { "kind": "project", "id": "project-p" }, "body": "x", "replaces": [] })
        );
        let out = check_memory_note(json!({ "scope": "nope", "text": "x" }), scopes()).unwrap();
        assert_eq!(
            out["problem"],
            json!(
                "\"nope\" is not a scope this run works in, so nothing was written. Use \"project\" or \"workspace-w\" (api)."
            )
        );
        let long = "a".repeat(1234);
        let out = check_memory_note(json!({ "scope": "project", "text": long }), scopes()).unwrap();
        assert!(
            out["problem"]
                .as_str()
                .unwrap()
                .starts_with("The note is 1,234 characters")
        );
        let out = check_memory_note(
            json!({ "scope": "project", "text": "x", "replaces": [" a", "a ", "b"] }),
            scopes(),
        )
        .unwrap();
        assert_eq!(out["replaces"], json!(["a", "b"]));
        assert!(check_memory_note(Value::Null, scopes()).is_err());
        assert!(check_memory_note(json!({ "scope": "p", "text": "x" }), json!(3)).is_err());
    }

    #[test]
    fn skill_sections() {
        let body = "Intro\n## Trigger:\nwhen\n#### steps \t\r#Verification".to_string();
        assert!(has_skill_section(body.clone(), "Trigger".into()).unwrap());
        assert!(has_skill_section(body.clone(), "Steps".into()).unwrap());
        assert!(!has_skill_section(body.clone(), "Verification".into()).unwrap());
        assert!(has_skill_section(body.clone(), "Trig(?:ger)?".into()).unwrap());
        assert!(has_skill_section(body.clone(), "x|when".into()).unwrap());
        assert!(has_skill_section("## (a)".into(), "\\(A\\)".into()).unwrap());
        assert!(has_skill_section("# aa".into(), "(a)\\1".into()).unwrap());
        assert!(!has_skill_section("# ſ".into(), "s".into()).unwrap());
        assert!(has_skill_section("# É".into(), "é".into()).unwrap());
        let err = has_skill_section(body, "x/**/".into()).unwrap_err();
        assert_eq!(
            err,
            "SyntaxError: Invalid regular expression: /^#{1,6}[ \\t]+x/**/[ \\t]*:?[ \\t]*$/im: Nothing to repeat"
        );
        assert!(has_skill_section(String::new(), "(".into()).is_err());
        assert!(has_skill_section(String::new(), ")".into()).is_err());
        assert!(has_skill_section(String::new(), "[b-a]".into()).is_err());
        assert!(has_skill_section(String::new(), "a{2,1}".into()).is_err());
    }

    #[test]
    fn words_and_fingerprints() {
        assert_eq!(
            memory_search_words("Ｗindows re-run ab ﬁle windows".into()).unwrap(),
            vec!["windows", "run", "file"]
        );
        let fp = skill_proposal_fingerprint(json!({
            "scope": { "kind": "project", "id": "p" }, "slug": " Deploy ", "description": " Ship it — NOW! ",
        }))
        .unwrap();
        assert_eq!(fp, "project:p:deploy:ship it now");
        assert!(skill_proposal_fingerprint(json!({ "description": 3 })).is_err());
    }

    #[test]
    fn states_and_summaries() {
        assert_eq!(
            memory_entry_state(json!({ "retiredAt": null })).unwrap(),
            json!("active")
        );
        assert_eq!(
            memory_entry_state(json!({ "retiredAt": 1, "retiredReason": "consolidated" })).unwrap(),
            json!("consolidated")
        );
        let out = summarise_consolidation(
            json!({ "id": "c", "retiredIds": ["a"], "writtenIds": [], "restoredAt": null }),
        )
        .unwrap();
        assert_eq!(
            out,
            json!({ "id": "c", "retiredIds": ["a"], "writtenIds": [], "restoredAt": null, "replacedCount": 1, "producedCount": 0, "restored": false })
        );
        assert_eq!(
            container_scope_name(json!({ "key": "K-1", "title": "T" })).unwrap(),
            "K-1 T"
        );
        assert!(container_scope_name(Value::Null).is_err());
    }
}
