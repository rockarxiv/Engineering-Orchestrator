//! `new RegExp(pattern, "i")` as V8 reads it, and the match `String.prototype.search` finds.
//!
//! `comment_search` answers a malformed pattern with V8's own message (`Invalid regular
//! expression: /(/i: Unterminated group`), and accepts everything V8 accepts — the web-compatible
//! grammar of Annex B, where `{` alone is a character, `\8` is `8`, `\1` with no group is an octal
//! escape and `\k` is `k` until the pattern names a group. So the pattern is parsed here, on the
//! lines of V8's `regexp-parser.cc` in its non-Unicode mode, into a tree, and the tree is written
//! out again in a spelling with no Annex B left in it for `regress`, an ECMAScript engine, to
//! match over UTF-16 code units as V8 does.

use crate::jsstr::JsStr;
use std::collections::HashMap;

const END: u32 = 1 << 21;
/// `RegExpTree::kInfinity`.
const INFINITY: u32 = i32::MAX as u32;
/// `RegExpMacroAssembler::kMaxCaptures`.
const MAX_CAPTURES: u32 = 1 << 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClassEscape {
    Digit,
    NotDigit,
    Space,
    NotSpace,
    Word,
    NotWord,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ClassItem {
    Unit(u16),
    Range(u16, u16),
    Escape(ClassEscape),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    Empty,
    Unit(u16),
    Dot,
    Start,
    End,
    WordBoundary(bool),
    Class {
        negated: bool,
        items: Vec<ClassItem>,
    },
    Escape(ClassEscape),
    Group {
        capture: Option<u32>,
        body: Box<Node>,
    },
    Look {
        behind: bool,
        negative: bool,
        body: Box<Node>,
    },
    BackRef(u32),
    NamedBackRef(Vec<u16>),
    Quantified {
        body: Box<Node>,
        min: u32,
        max: u32,
        greedy: bool,
    },
    Sequence(Vec<Node>),
    Alternation(Vec<Node>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GroupKind {
    Capture,
    NonCapture,
    LookAhead(bool),
    LookBehind(bool),
}

struct OpenGroup {
    kind: GroupKind,
    capture_index: u32,
    name: Option<Vec<u16>>,
    alternatives: Vec<Node>,
    terms: Vec<Node>,
}

/// V8's `RegExpError` messages, the ones its non-Unicode parser can report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyntaxError {
    UnterminatedGroup,
    UnmatchedParen,
    EscapeAtEndOfPattern,
    InvalidEscape,
    InvalidUnicodeEscape,
    NothingToRepeat,
    RangeOutOfOrder,
    InvalidQuantifier,
    InvalidGroup,
    TooManyCaptures,
    InvalidCaptureGroupName,
    DuplicateCaptureGroupName,
    InvalidNamedReference,
    InvalidNamedCaptureReference,
    UnterminatedCharacterClass,
    OutOfOrderCharacterClass,
}

impl SyntaxError {
    pub fn reason(self) -> &'static str {
        match self {
            SyntaxError::UnterminatedGroup => "Unterminated group",
            SyntaxError::UnmatchedParen => "Unmatched ')'",
            SyntaxError::EscapeAtEndOfPattern => "\\ at end of pattern",
            SyntaxError::InvalidEscape => "Invalid escape",
            SyntaxError::InvalidUnicodeEscape => "Invalid Unicode escape",
            SyntaxError::NothingToRepeat => "Nothing to repeat",
            SyntaxError::RangeOutOfOrder => "numbers out of order in {} quantifier",
            SyntaxError::InvalidQuantifier => "Invalid quantifier",
            SyntaxError::InvalidGroup => "Invalid group",
            SyntaxError::TooManyCaptures => "Too many captures",
            SyntaxError::InvalidCaptureGroupName => "Invalid capture group name",
            SyntaxError::DuplicateCaptureGroupName => "Duplicate capture group name",
            SyntaxError::InvalidNamedReference => "Invalid named reference",
            SyntaxError::InvalidNamedCaptureReference => "Invalid named capture referenced",
            SyntaxError::UnterminatedCharacterClass => "Unterminated character class",
            SyntaxError::OutOfOrderCharacterClass => "Range out of order in character class",
        }
    }
}

/// The message `new RegExp(pattern, "i")` throws with.
pub fn error_message(pattern: &JsStr, error: SyntaxError) -> JsStr {
    crate::js![
        "Invalid regular expression: /",
        pattern,
        "/i: ",
        error.reason()
    ]
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum InClass {
    No,
    Yes,
}

struct Parser<'a> {
    pattern: &'a [u16],
    position: usize,
    captures_started: u32,
    capture_count: u32,
    scanned_for_captures: bool,
    has_named_captures: bool,
    named_captures: HashMap<Vec<u16>, u32>,
    named_references: Vec<Vec<u16>>,
}

type Parsed<T> = Result<T, SyntaxError>;

fn is_decimal(unit: u32) -> bool {
    (0x30..=0x39).contains(&unit)
}

fn is_octal(unit: u32) -> bool {
    (0x30..=0x37).contains(&unit)
}

fn hex_value(unit: u32) -> Option<u32> {
    char::from_u32(unit).and_then(|ch| ch.to_digit(16))
}

fn is_identifier_start(code_point: u32) -> bool {
    code_point == u32::from('$')
        || code_point == u32::from('_')
        || char::from_u32(code_point).is_some_and(unicode_id_start::is_id_start)
}

fn is_identifier_part(code_point: u32) -> bool {
    code_point == u32::from('$')
        || code_point == u32::from('_')
        || code_point == 0x200C
        || code_point == 0x200D
        || char::from_u32(code_point).is_some_and(unicode_id_start::is_id_continue)
}

fn push_code_point(name: &mut Vec<u16>, code_point: u32) {
    if let Some(ch) = char::from_u32(code_point) {
        let mut buffer = [0u16; 2];
        name.extend_from_slice(ch.encode_utf16(&mut buffer));
    } else if let Ok(unit) = u16::try_from(code_point) {
        name.push(unit);
    }
}

fn to_unit(value: u32) -> u16 {
    u16::try_from(value).unwrap_or(0xFFFF)
}

impl Parser<'_> {
    fn at(&self, position: usize) -> u32 {
        self.pattern
            .get(position)
            .map_or(END, |unit| u32::from(*unit))
    }

    fn current(&self) -> u32 {
        self.at(self.position)
    }

    fn next(&self) -> u32 {
        self.at(self.position + 1)
    }

    fn advance(&mut self) {
        if self.position < self.pattern.len() {
            self.position += 1;
        } else {
            self.position = self.pattern.len() + 1;
        }
    }

    fn advance_by(&mut self, count: usize) {
        for _ in 0..count {
            self.advance();
        }
    }

    fn has_more(&self) -> bool {
        self.current() != END
    }

    fn scan_for_captures(&mut self, in_class: InClass) {
        let saved = self.position;
        let mut count = self.captures_started;
        if in_class == InClass::Yes {
            loop {
                let unit = self.current();
                if unit == END {
                    break;
                }
                self.advance();
                if unit == u32::from('\\') {
                    self.advance();
                } else if unit == u32::from(']') {
                    break;
                }
            }
        }
        loop {
            let unit = self.current();
            if unit == END {
                break;
            }
            self.advance();
            if unit == u32::from('\\') {
                self.advance();
            } else if unit == u32::from('[') {
                loop {
                    let inner = self.current();
                    if inner == END {
                        break;
                    }
                    self.advance();
                    if inner == u32::from('\\') {
                        self.advance();
                    } else if inner == u32::from(']') {
                        break;
                    }
                }
            } else if unit == u32::from('(') {
                if self.current() == u32::from('?') {
                    self.advance();
                    if self.current() != u32::from('<') {
                        continue;
                    }
                    self.advance();
                    if self.current() == u32::from('=') || self.current() == u32::from('!') {
                        continue;
                    }
                    self.has_named_captures = true;
                }
                count += 1;
            }
        }
        self.capture_count = count;
        self.scanned_for_captures = true;
        self.position = saved;
    }

    fn has_named_captures(&mut self, in_class: InClass) -> bool {
        if self.has_named_captures || self.scanned_for_captures {
            return self.has_named_captures;
        }
        self.scan_for_captures(in_class);
        self.has_named_captures
    }

    /// `\` then a digit 1–9, as a back reference when the pattern has that many groups.
    fn parse_back_reference_index(&mut self) -> Option<u32> {
        let start = self.position;
        let mut value = self.next() - u32::from('0');
        self.advance_by(2);
        loop {
            let unit = self.current();
            if !is_decimal(unit) {
                break;
            }
            value = 10 * value + (unit - u32::from('0'));
            if value > MAX_CAPTURES {
                self.position = start;
                return None;
            }
            self.advance();
        }
        if value > self.captures_started {
            if !self.scanned_for_captures {
                self.scan_for_captures(InClass::No);
            }
            if value > self.capture_count {
                self.position = start;
                return None;
            }
        }
        Some(value)
    }

    fn parse_octal_literal(&mut self) -> u32 {
        let mut value = self.current() - u32::from('0');
        self.advance();
        if value < 4 && is_octal(self.current()) {
            value = value * 8 + self.current() - u32::from('0');
            self.advance();
            if value < 32 && is_octal(self.current()) {
                value = value * 8 + self.current() - u32::from('0');
                self.advance();
            }
        }
        value
    }

    fn parse_hex_escape(&mut self, length: usize) -> Option<u32> {
        let start = self.position;
        let mut value = 0;
        for _ in 0..length {
            match hex_value(self.current()) {
                Some(digit) => {
                    value = value * 16 + digit;
                    self.advance();
                }
                None => {
                    self.position = start;
                    return None;
                }
            }
        }
        Some(value)
    }

    /// After `\u`: four hex digits, or — inside a group name, which V8 reads as Unicode —
    /// `{…}` and a surrogate pair written as two escapes.
    fn parse_unicode_escape(&mut self, unicode: bool) -> Option<u32> {
        if self.current() == u32::from('{') && unicode {
            let start = self.position;
            self.advance();
            let mut value: u32 = 0;
            let mut digits = 0;
            while let Some(digit) = hex_value(self.current()) {
                value = value * 16 + digit;
                digits += 1;
                if value > 0x10FFFF {
                    self.position = start;
                    return None;
                }
                self.advance();
            }
            if digits > 0 && self.current() == u32::from('}') {
                self.advance();
                return Some(value);
            }
            self.position = start;
            return None;
        }
        let value = self.parse_hex_escape(4)?;
        if unicode && (0xD800..=0xDBFF).contains(&value) && self.current() == u32::from('\\') {
            let start = self.position;
            if self.next() == u32::from('u') {
                self.advance_by(2);
                if let Some(trail) = self.parse_hex_escape(4)
                    && (0xDC00..=0xDFFF).contains(&trail)
                {
                    return Some(0x10000 + ((value - 0xD800) << 10) + (trail - 0xDC00));
                }
            }
            self.position = start;
        }
        Some(value)
    }

    /// The code point at the cursor, a surrogate pair read as one, as V8 reads a group name.
    fn read_code_point(&mut self) -> u32 {
        let unit = self.current();
        self.advance();
        if (0xD800..=0xDBFF).contains(&unit) {
            let trail = self.current();
            if (0xDC00..=0xDFFF).contains(&trail) {
                self.advance();
                return 0x10000 + ((unit - 0xD800) << 10) + (trail - 0xDC00);
            }
        }
        unit
    }

    /// The name after `(?<` or `\k<`, through its `>`.
    fn parse_capture_group_name(&mut self) -> Parsed<Vec<u16>> {
        let mut name = Vec::new();
        let mut at_start = true;
        loop {
            let mut code_point = self.read_code_point();
            if code_point == u32::from('\\') && self.current() == u32::from('u') {
                self.advance();
                code_point = self
                    .parse_unicode_escape(true)
                    .ok_or(SyntaxError::InvalidUnicodeEscape)?;
            } else if code_point == u32::from('\\') {
                return Err(SyntaxError::InvalidCaptureGroupName);
            }
            if at_start {
                if !is_identifier_start(code_point) {
                    return Err(SyntaxError::InvalidCaptureGroupName);
                }
                push_code_point(&mut name, code_point);
                at_start = false;
            } else if code_point == u32::from('>') {
                return Ok(name);
            } else if is_identifier_part(code_point) {
                push_code_point(&mut name, code_point);
            } else {
                return Err(SyntaxError::InvalidCaptureGroupName);
            }
        }
    }

    /// After the `\`: one character escape, the cursor on its first character.
    fn parse_character_escape(&mut self, in_class: InClass) -> Parsed<u32> {
        let unit = self.current();
        match char::from_u32(unit) {
            Some('f') => {
                self.advance();
                Ok(0x0C)
            }
            Some('n') => {
                self.advance();
                Ok(0x0A)
            }
            Some('r') => {
                self.advance();
                Ok(0x0D)
            }
            Some('t') => {
                self.advance();
                Ok(0x09)
            }
            Some('v') => {
                self.advance();
                Ok(0x0B)
            }
            Some('c') => {
                let control = self.next();
                let letter = control & !(u32::from('A') ^ u32::from('a'));
                if (u32::from('A')..=u32::from('Z')).contains(&letter) {
                    self.advance_by(2);
                    return Ok(control & 0x1F);
                }
                if in_class == InClass::Yes && (is_decimal(control) || control == u32::from('_')) {
                    self.advance_by(2);
                    return Ok(control & 0x1F);
                }
                Ok(u32::from('\\'))
            }
            Some('0') if !is_decimal(self.next()) => {
                self.advance();
                Ok(0)
            }
            Some('0'..='7') => Ok(self.parse_octal_literal()),
            Some('x') => {
                self.advance();
                Ok(self.parse_hex_escape(2).unwrap_or(u32::from('x')))
            }
            Some('u') => {
                self.advance();
                Ok(self.parse_unicode_escape(false).unwrap_or(u32::from('u')))
            }
            _ => {
                if unit == u32::from('k')
                    && in_class == InClass::Yes
                    && self.has_named_captures(InClass::Yes)
                {
                    return Err(SyntaxError::InvalidEscape);
                }
                self.advance();
                Ok(unit)
            }
        }
    }

    fn class_escape(unit: u32) -> Option<ClassEscape> {
        match char::from_u32(unit) {
            Some('d') => Some(ClassEscape::Digit),
            Some('D') => Some(ClassEscape::NotDigit),
            Some('s') => Some(ClassEscape::Space),
            Some('S') => Some(ClassEscape::NotSpace),
            Some('w') => Some(ClassEscape::Word),
            Some('W') => Some(ClassEscape::NotWord),
            _ => None,
        }
    }

    /// One atom of a character class: a code unit, or a class escape.
    fn parse_class_atom(&mut self) -> Parsed<Result<u32, ClassEscape>> {
        if self.current() != u32::from('\\') {
            let unit = self.current();
            self.advance();
            return Ok(Ok(unit));
        }
        let next = self.next();
        if next == u32::from('b') {
            self.advance_by(2);
            return Ok(Ok(0x08));
        }
        if next == END {
            return Err(SyntaxError::EscapeAtEndOfPattern);
        }
        if let Some(escape) = Self::class_escape(next) {
            self.advance_by(2);
            return Ok(Err(escape));
        }
        self.advance();
        self.parse_character_escape(InClass::Yes).map(Ok)
    }

    fn parse_character_class(&mut self) -> Parsed<Node> {
        self.advance();
        let mut negated = false;
        if self.current() == u32::from('^') {
            negated = true;
            self.advance();
        }
        let mut items = Vec::new();
        let add = |items: &mut Vec<ClassItem>, atom: Result<u32, ClassEscape>| match atom {
            Ok(unit) => items.push(ClassItem::Unit(to_unit(unit))),
            Err(escape) => items.push(ClassItem::Escape(escape)),
        };
        while self.has_more() && self.current() != u32::from(']') {
            let first = self.parse_class_atom()?;
            if self.current() == u32::from('-') {
                self.advance();
                if self.current() == END {
                    break;
                }
                if self.current() == u32::from(']') {
                    add(&mut items, first);
                    items.push(ClassItem::Unit(0x2D));
                    break;
                }
                let second = self.parse_class_atom()?;
                match (first, second) {
                    (Ok(low), Ok(high)) => {
                        if low > high {
                            return Err(SyntaxError::OutOfOrderCharacterClass);
                        }
                        items.push(ClassItem::Range(to_unit(low), to_unit(high)));
                    }
                    (first, second) => {
                        add(&mut items, first);
                        items.push(ClassItem::Unit(0x2D));
                        add(&mut items, second);
                    }
                }
            } else {
                add(&mut items, first);
            }
        }
        if !self.has_more() {
            return Err(SyntaxError::UnterminatedCharacterClass);
        }
        self.advance();
        Ok(Node::Class { negated, items })
    }

    /// `{n}`, `{n,}` or `{n,m}` at the cursor; the cursor is left where it was when it is not one.
    fn parse_interval_quantifier(&mut self) -> Option<(u32, u32)> {
        let start = self.position;
        self.advance();
        if !is_decimal(self.current()) {
            self.position = start;
            return None;
        }
        let read_number = |parser: &mut Self| -> u32 {
            let mut value: u32 = 0;
            while is_decimal(parser.current()) {
                let digit = parser.current() - u32::from('0');
                if value > (INFINITY - digit) / 10 {
                    while is_decimal(parser.current()) {
                        parser.advance();
                    }
                    return INFINITY;
                }
                value = 10 * value + digit;
                parser.advance();
            }
            value
        };
        let min = read_number(self);
        let max;
        if self.current() == u32::from('}') {
            max = min;
            self.advance();
        } else if self.current() == u32::from(',') {
            self.advance();
            if self.current() == u32::from('}') {
                max = INFINITY;
                self.advance();
            } else {
                max = read_number(self);
                if self.current() != u32::from('}') {
                    self.position = start;
                    return None;
                }
                self.advance();
            }
        } else {
            self.position = start;
            return None;
        }
        Some((min, max))
    }

    fn parse_open_parenthesis(&mut self) -> Parsed<OpenGroup> {
        self.advance();
        let mut kind = GroupKind::Capture;
        let mut named = false;
        if self.current() == u32::from('?') {
            match char::from_u32(self.next()) {
                Some(':') => {
                    self.advance_by(2);
                    kind = GroupKind::NonCapture;
                }
                Some('=') => {
                    self.advance_by(2);
                    kind = GroupKind::LookAhead(false);
                }
                Some('!') => {
                    self.advance_by(2);
                    kind = GroupKind::LookAhead(true);
                }
                Some('<') => {
                    self.advance();
                    if self.next() == u32::from('=') {
                        self.advance_by(2);
                        kind = GroupKind::LookBehind(false);
                    } else if self.next() == u32::from('!') {
                        self.advance_by(2);
                        kind = GroupKind::LookBehind(true);
                    } else {
                        named = true;
                        self.has_named_captures = true;
                        self.advance();
                    }
                }
                _ => return Err(SyntaxError::InvalidGroup),
            }
        }
        let mut name = None;
        if kind == GroupKind::Capture {
            if self.captures_started >= MAX_CAPTURES {
                return Err(SyntaxError::TooManyCaptures);
            }
            self.captures_started += 1;
            if named {
                name = Some(self.parse_capture_group_name()?);
            }
        }
        Ok(OpenGroup {
            kind,
            capture_index: self.captures_started,
            name,
            alternatives: Vec::new(),
            terms: Vec::new(),
        })
    }

    fn inside_capture(stack: &[OpenGroup], index: u32) -> bool {
        stack
            .iter()
            .any(|group| group.kind == GroupKind::Capture && group.capture_index == index)
    }

    fn inside_named_capture(stack: &[OpenGroup], name: &[u16]) -> bool {
        stack
            .iter()
            .any(|group| group.kind == GroupKind::Capture && group.name.as_deref() == Some(name))
    }

    fn parse(&mut self) -> Parsed<Node> {
        let mut stack: Vec<OpenGroup> = vec![OpenGroup {
            kind: GroupKind::NonCapture,
            capture_index: 0,
            name: None,
            alternatives: Vec::new(),
            terms: Vec::new(),
        }];
        loop {
            let depth = stack.len();
            // The atom this pass adds, if it can take a quantifier.
            let atom: Node;
            let unit = self.current();
            match char::from_u32(unit) {
                _ if unit == END => {
                    if depth > 1 {
                        return Err(SyntaxError::UnterminatedGroup);
                    }
                    let Some(mut root) = stack.pop() else {
                        return Err(SyntaxError::UnterminatedGroup);
                    };
                    return Ok(close_disjunction(&mut root));
                }
                Some(')') => {
                    if depth == 1 {
                        return Err(SyntaxError::UnmatchedParen);
                    }
                    self.advance();
                    let Some(mut group) = stack.pop() else {
                        return Err(SyntaxError::UnmatchedParen);
                    };
                    let body = Box::new(close_disjunction(&mut group));
                    atom = match group.kind {
                        GroupKind::Capture => {
                            if let Some(name) = group.name.take() {
                                if self.named_captures.contains_key(&name) {
                                    return Err(SyntaxError::DuplicateCaptureGroupName);
                                }
                                self.named_captures.insert(name, group.capture_index);
                            }
                            Node::Group {
                                capture: Some(group.capture_index),
                                body,
                            }
                        }
                        GroupKind::NonCapture => Node::Group {
                            capture: None,
                            body,
                        },
                        GroupKind::LookAhead(negative) => Node::Look {
                            behind: false,
                            negative,
                            body,
                        },
                        GroupKind::LookBehind(negative) => Node::Look {
                            behind: true,
                            negative,
                            body,
                        },
                    };
                }
                Some('|') => {
                    self.advance();
                    if let Some(group) = stack.last_mut() {
                        let terms = std::mem::take(&mut group.terms);
                        group.alternatives.push(Node::Sequence(terms));
                    }
                    continue;
                }
                Some('*' | '+' | '?') => return Err(SyntaxError::NothingToRepeat),
                Some('^') => {
                    self.advance();
                    push_term(&mut stack, Node::Start);
                    continue;
                }
                Some('$') => {
                    self.advance();
                    push_term(&mut stack, Node::End);
                    continue;
                }
                Some('.') => {
                    self.advance();
                    atom = Node::Dot;
                }
                Some('(') => {
                    let group = self.parse_open_parenthesis()?;
                    stack.push(group);
                    continue;
                }
                Some('[') => atom = self.parse_character_class()?,
                Some('\\') => {
                    let next = self.next();
                    match char::from_u32(next) {
                        _ if next == END => return Err(SyntaxError::EscapeAtEndOfPattern),
                        Some('b' | 'B') => {
                            self.advance_by(2);
                            push_term(&mut stack, Node::WordBoundary(next == u32::from('b')));
                            continue;
                        }
                        Some('1'..='9') => {
                            if let Some(index) = self.parse_back_reference_index() {
                                atom = if Self::inside_capture(&stack, index) {
                                    Node::Empty
                                } else {
                                    Node::BackRef(index)
                                };
                            } else if next == u32::from('8') || next == u32::from('9') {
                                self.advance_by(2);
                                atom = Node::Unit(to_unit(next));
                            } else {
                                self.advance();
                                atom = Node::Unit(to_unit(self.parse_octal_literal()));
                            }
                        }
                        Some('0') => {
                            self.advance();
                            atom = Node::Unit(to_unit(self.parse_octal_literal()));
                        }
                        Some('d' | 'D' | 's' | 'S' | 'w' | 'W') => {
                            self.advance_by(2);
                            atom = Self::class_escape(next).map_or(Node::Empty, Node::Escape);
                        }
                        Some('k') if self.has_named_captures(InClass::No) => {
                            self.advance_by(2);
                            if self.current() != u32::from('<') {
                                return Err(SyntaxError::InvalidNamedReference);
                            }
                            self.advance();
                            let name = self.parse_capture_group_name()?;
                            if Self::inside_named_capture(&stack, &name) {
                                atom = Node::Empty;
                            } else {
                                self.named_references.push(name.clone());
                                atom = Node::NamedBackRef(name);
                            }
                        }
                        _ => {
                            self.advance();
                            atom = Node::Unit(to_unit(self.parse_character_escape(InClass::No)?));
                        }
                    }
                }
                Some('{') => {
                    if self.parse_interval_quantifier().is_some() {
                        return Err(SyntaxError::NothingToRepeat);
                    }
                    self.advance();
                    atom = Node::Unit(to_unit(unit));
                }
                _ => {
                    self.advance();
                    atom = Node::Unit(to_unit(unit));
                }
            }

            let (min, max) = match char::from_u32(self.current()) {
                Some('*') => {
                    self.advance();
                    (0, INFINITY)
                }
                Some('+') => {
                    self.advance();
                    (1, INFINITY)
                }
                Some('?') => {
                    self.advance();
                    (0, 1)
                }
                Some('{') => match self.parse_interval_quantifier() {
                    Some((min, max)) => {
                        if max < min {
                            return Err(SyntaxError::RangeOutOfOrder);
                        }
                        (min, max)
                    }
                    None => {
                        push_term(&mut stack, atom);
                        continue;
                    }
                },
                _ => {
                    push_term(&mut stack, atom);
                    continue;
                }
            };
            let mut greedy = true;
            if self.current() == u32::from('?') {
                greedy = false;
                self.advance();
            }
            if matches!(atom, Node::Look { behind: true, .. }) {
                return Err(SyntaxError::InvalidQuantifier);
            }
            push_term(
                &mut stack,
                Node::Quantified {
                    body: Box::new(atom),
                    min,
                    max,
                    greedy,
                },
            );
        }
    }
}

fn push_term(stack: &mut [OpenGroup], node: Node) {
    if let Some(group) = stack.last_mut() {
        group.terms.push(node);
    }
}

fn close_disjunction(group: &mut OpenGroup) -> Node {
    let terms = std::mem::take(&mut group.terms);
    if group.alternatives.is_empty() {
        return Node::Sequence(terms);
    }
    let mut alternatives = std::mem::take(&mut group.alternatives);
    alternatives.push(Node::Sequence(terms));
    Node::Alternation(alternatives)
}

/// A pattern V8 accepted: its tree, with every named reference resolved to a group number.
pub struct Compiled {
    pub tree: Node,
    names: HashMap<Vec<u16>, u32>,
}

/// `new RegExp(pattern, "i")`'s syntax check.
pub fn parse(pattern: &JsStr) -> Result<Compiled, SyntaxError> {
    let mut parser = Parser {
        pattern: pattern.units(),
        position: 0,
        captures_started: 0,
        capture_count: 0,
        scanned_for_captures: false,
        has_named_captures: false,
        named_captures: HashMap::new(),
        named_references: Vec::new(),
    };
    let tree = parser.parse()?;
    for name in &parser.named_references {
        if !parser.named_captures.contains_key(name) {
            return Err(SyntaxError::InvalidNamedCaptureReference);
        }
    }
    Ok(Compiled {
        tree,
        names: parser.named_captures,
    })
}

// ── Writing it out for regress ────────────────────────────────

/// The most a node can match, in code units; `INFINITY` where it cannot be said.
fn max_match(node: &Node) -> u32 {
    match node {
        Node::Empty | Node::Start | Node::End | Node::WordBoundary(_) | Node::Look { .. } => 0,
        Node::Unit(_) | Node::Dot | Node::Class { .. } | Node::Escape(_) => 1,
        Node::BackRef(_) | Node::NamedBackRef(_) => INFINITY,
        Node::Group { body, .. } => max_match(body),
        Node::Quantified { body, max, .. } => {
            let each = max_match(body);
            if each == 0 {
                0
            } else {
                u32::try_from(u64::from(each) * u64::from(*max))
                    .unwrap_or(INFINITY)
                    .min(INFINITY)
            }
        }
        Node::Sequence(nodes) => nodes.iter().fold(0u32, |total, node| {
            total.saturating_add(max_match(node)).min(INFINITY)
        }),
        Node::Alternation(nodes) => nodes.iter().map(max_match).max().unwrap_or(0),
    }
}

fn escape_unit(unit: u16, out: &mut String) {
    out.push_str(&format!("\\u{unit:04X}"));
}

fn escape_class(escape: ClassEscape) -> &'static str {
    match escape {
        ClassEscape::Digit => "\\d",
        ClassEscape::NotDigit => "\\D",
        ClassEscape::Space => "\\s",
        ClassEscape::NotSpace => "\\S",
        ClassEscape::Word => "\\w",
        ClassEscape::NotWord => "\\W",
    }
}

fn is_high(unit: u16) -> bool {
    (0xD800..=0xDBFF).contains(&unit)
}

fn is_low(unit: u16) -> bool {
    (0xDC00..=0xDFFF).contains(&unit)
}

impl Compiled {
    fn emit(&self, node: &Node, fold: bool, out: &mut String) {
        match node {
            Node::Unit(unit) if fold => emit_set(&UnitSet::single(*unit).folded(), false, out),
            Node::Escape(escape) if fold => {
                emit_set(&UnitSet::escape(*escape).folded(), false, out)
            }
            Node::Class { negated, items } if fold => {
                emit_set(&UnitSet::class(items).folded(), *negated, out)
            }
            Node::Empty => out.push_str("(?:)"),
            // A high surrogate written as an escape would be joined with a low one after it.
            Node::Unit(unit) if is_high(*unit) => {
                out.push('[');
                escape_unit(*unit, out);
                out.push(']');
            }
            Node::Unit(unit) => escape_unit(*unit, out),
            Node::Dot => out.push('.'),
            Node::Start => out.push('^'),
            Node::End => out.push('$'),
            Node::WordBoundary(true) => out.push_str("\\b"),
            Node::WordBoundary(false) => out.push_str("\\B"),
            Node::Escape(escape) => out.push_str(escape_class(*escape)),
            Node::Class { negated, items } => {
                out.push('[');
                if *negated {
                    out.push('^');
                }
                // Every item that begins with a low surrogate first, so that none follows an
                // item that ends with a high one; their order means nothing to the set.
                let starts_low = |item: &&ClassItem| matches!(item, ClassItem::Unit(unit) | ClassItem::Range(unit, _) if is_low(*unit));
                for item in items
                    .iter()
                    .filter(starts_low)
                    .chain(items.iter().filter(|item| !starts_low(item)))
                {
                    match item {
                        ClassItem::Unit(unit) => escape_unit(*unit, out),
                        ClassItem::Range(low, high) => {
                            escape_unit(*low, out);
                            out.push('-');
                            escape_unit(*high, out);
                        }
                        ClassItem::Escape(escape) => out.push_str(escape_class(*escape)),
                    }
                }
                out.push(']');
            }
            Node::Group {
                capture: Some(_),
                body,
            } => {
                out.push('(');
                self.emit(body, fold, out);
                out.push(')');
            }
            Node::Group {
                capture: None,
                body,
            } => {
                out.push_str("(?:");
                self.emit(body, fold, out);
                out.push(')');
            }
            Node::Look {
                behind,
                negative,
                body,
            } => {
                out.push_str(match (behind, negative) {
                    (false, false) => "(?=",
                    (false, true) => "(?!",
                    (true, false) => "(?<=",
                    (true, true) => "(?<!",
                });
                self.emit(body, fold, out);
                out.push(')');
            }
            Node::BackRef(index) => out.push_str(&format!("(?:\\{index})")),
            Node::NamedBackRef(name) => match self.names.get(name) {
                Some(index) => out.push_str(&format!("(?:\\{index})")),
                None => out.push_str("(?:)"),
            },
            Node::Quantified {
                body,
                min,
                max,
                greedy,
            } => {
                // V8 drops a quantified atom that can only match the empty string where it may
                // match none, and keeps one where it must match (`AddQuantifierToAtom`).
                if max_match(body) == 0 {
                    if *min > 0 {
                        self.emit(body, fold, out);
                    }
                    return;
                }
                out.push_str("(?:");
                self.emit(body, fold, out);
                out.push(')');
                if *max == INFINITY {
                    out.push_str(&format!("{{{min},}}"));
                } else {
                    out.push_str(&format!("{{{min},{max}}}"));
                }
                if !*greedy {
                    out.push('?');
                }
            }
            Node::Sequence(nodes) => {
                for node in nodes {
                    self.emit(node, fold, out);
                }
            }
            Node::Alternation(nodes) => {
                for (index, node) in nodes.iter().enumerate() {
                    if index > 0 {
                        out.push('|');
                    }
                    out.push_str("(?:");
                    self.emit(node, fold, out);
                    out.push(')');
                }
            }
        }
    }

    /// The pattern in a spelling `regress` reads exactly as V8 read the original, and whether
    /// `regress` must fold case itself.
    ///
    /// V8's non-Unicode `i` flag folds by `Canonicalize` — a character's simple uppercase, unless
    /// that takes it from beyond ASCII into it — so `s` does not match `ſ` nor `k` the Kelvin
    /// sign, where `regress` folds as Unicode does. So the folding is done here: every character
    /// and set is written as every code unit V8 would let it match, and `regress` matches without
    /// `i`. A back reference compares what a group captured, which only the engine can fold, so a
    /// pattern with one is left to `regress`'s `i`, and differs from V8 on those few characters.
    pub fn to_regress_source(&self) -> (String, bool) {
        let engine_folds = has_back_reference(&self.tree);
        let mut out = String::new();
        self.emit(&self.tree, !engine_folds, &mut out);
        (out, engine_folds)
    }
}

fn has_back_reference(node: &Node) -> bool {
    match node {
        Node::BackRef(_) | Node::NamedBackRef(_) => true,
        Node::Group { body, .. } | Node::Look { body, .. } | Node::Quantified { body, .. } => {
            has_back_reference(body)
        }
        Node::Sequence(nodes) | Node::Alternation(nodes) => nodes.iter().any(has_back_reference),
        _ => false,
    }
}

/// A set of UTF-16 code units.
struct UnitSet(Vec<u64>);

/// `Canonicalize(ch)` for a non-Unicode pattern with the `i` flag, for every code unit.
fn canonical_table() -> &'static [u16] {
    static TABLE: std::sync::OnceLock<Vec<u16>> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        (0..=0xFFFFu16)
            .map(|unit| {
                let Some(ch) = char::from_u32(u32::from(unit)) else {
                    return unit;
                };
                let mut upper = [0u16; 2];
                let mut units = Vec::new();
                for upper_ch in ch.to_uppercase() {
                    units.extend_from_slice(upper_ch.encode_utf16(&mut upper));
                }
                match units.as_slice() {
                    [single] if !(unit >= 128 && *single < 128) => *single,
                    _ => unit,
                }
            })
            .collect()
    })
}

impl UnitSet {
    fn empty() -> UnitSet {
        UnitSet(vec![0; 1024])
    }

    fn insert(&mut self, unit: u16) {
        self.0[usize::from(unit) / 64] |= 1 << (unit % 64);
    }

    fn insert_range(&mut self, low: u16, high: u16) {
        for unit in low..=high {
            self.insert(unit);
        }
    }

    fn contains(&self, unit: u16) -> bool {
        self.0[usize::from(unit) / 64] & (1 << (unit % 64)) != 0
    }

    fn single(unit: u16) -> UnitSet {
        let mut set = UnitSet::empty();
        set.insert(unit);
        set
    }

    fn escape(escape: ClassEscape) -> UnitSet {
        let mut set = UnitSet::empty();
        let (base, negated) = match escape {
            ClassEscape::Digit => ("d", false),
            ClassEscape::NotDigit => ("d", true),
            ClassEscape::Space => ("s", false),
            ClassEscape::NotSpace => ("s", true),
            ClassEscape::Word => ("w", false),
            ClassEscape::NotWord => ("w", true),
        };
        match base {
            "d" => set.insert_range(0x30, 0x39),
            "s" => {
                for unit in [
                    0x09, 0x0A, 0x0B, 0x0C, 0x0D, 0x20, 0xA0, 0x1680, 0x2028, 0x2029, 0x202F,
                    0x205F, 0x3000, 0xFEFF,
                ] {
                    set.insert(unit);
                }
                set.insert_range(0x2000, 0x200A);
            }
            _ => {
                set.insert_range(0x30, 0x39);
                set.insert_range(0x41, 0x5A);
                set.insert_range(0x61, 0x7A);
                set.insert(0x5F);
            }
        }
        if negated {
            for word in &mut set.0 {
                *word = !*word;
            }
        }
        set
    }

    fn class(items: &[ClassItem]) -> UnitSet {
        let mut set = UnitSet::empty();
        for item in items {
            match item {
                ClassItem::Unit(unit) => set.insert(*unit),
                ClassItem::Range(low, high) => set.insert_range(*low, *high),
                ClassItem::Escape(escape) => {
                    let other = UnitSet::escape(*escape);
                    for (word, extra) in set.0.iter_mut().zip(&other.0) {
                        *word |= *extra;
                    }
                }
            }
        }
        set
    }

    /// Every code unit whose canonical form is that of a member: what a set matches under `i`.
    fn folded(&self) -> UnitSet {
        let table = canonical_table();
        let mut canonical = UnitSet::empty();
        for unit in 0..=0xFFFFu16 {
            if self.contains(unit) {
                canonical.insert(table[usize::from(unit)]);
            }
        }
        let mut out = UnitSet::empty();
        for unit in 0..=0xFFFFu16 {
            if canonical.contains(table[usize::from(unit)]) {
                out.insert(unit);
            }
        }
        out
    }

    fn ranges(&self) -> Vec<(u16, u16)> {
        let mut ranges: Vec<(u16, u16)> = Vec::new();
        for unit in 0..=0xFFFFu16 {
            if !self.contains(unit) {
                continue;
            }
            match ranges.last_mut() {
                Some((_, high)) if u32::from(*high) + 1 == u32::from(unit) => *high = unit,
                _ => ranges.push((unit, unit)),
            }
        }
        ranges
    }
}

/// A set as a class, its ranges that begin with a low surrogate first (see `Node::Class`).
fn emit_set(set: &UnitSet, negated: bool, out: &mut String) {
    let ranges = set.ranges();
    out.push('[');
    if negated {
        out.push('^');
    }
    let starts_low = |range: &&(u16, u16)| is_low(range.0);
    for (low, high) in ranges
        .iter()
        .filter(starts_low)
        .chain(ranges.iter().filter(|range| !starts_low(range)))
    {
        escape_unit(*low, out);
        if high != low {
            out.push('-');
            escape_unit(*high, out);
        }
    }
    out.push(']');
}

/// `body.search(new RegExp(pattern, "i"))` for each body: the code-unit offset of the first match,
/// or -1. Errors where the pattern does not compile, here or in `regress`.
pub fn search_offsets(pattern: &JsStr, bodies: &[JsStr]) -> Result<Vec<i64>, String> {
    let compiled = parse(pattern).map_err(|error| error.reason().to_string())?;
    let (source, engine_folds) = compiled.to_regress_source();
    let flags = regress::Flags {
        icase: engine_folds,
        ..regress::Flags::default()
    };
    let regex = regress::Regex::with_flags(&source, flags).map_err(|error| error.to_string())?;
    Ok(bodies
        .iter()
        .map(|body| {
            regex
                .find_from_ucs2(body.units(), 0)
                .next()
                .map_or(-1, |found| i64::try_from(found.start()).unwrap_or(-1))
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn verdict(pattern: &str) -> String {
        match parse(&JsStr::from(pattern)) {
            Ok(_) => "OK".to_string(),
            Err(error) => error.reason().to_string(),
        }
    }

    #[test]
    fn reports_what_v8_reports() {
        for (pattern, expected) in [
            ("(", "Unterminated group"),
            ("a)", "Unmatched ')'"),
            ("a**", "Nothing to repeat"),
            ("{1}", "Nothing to repeat"),
            ("a{2,1}", "numbers out of order in {} quantifier"),
            ("a{", "OK"),
            ("[z-a]", "Range out of order in character class"),
            ("a\\", "\\ at end of pattern"),
            ("(?i:a)", "Invalid group"),
            ("(?<a>x)(?<a>y)", "Duplicate capture group name"),
            ("\\k<nope>(?<a>x)", "Invalid named capture referenced"),
            ("(?<a>x)\\k", "Invalid named reference"),
            ("\\k", "OK"),
            ("(?<a>x)[\\k]", "Invalid escape"),
            ("(?<=a)*", "Invalid quantifier"),
            ("(?=a)*", "OK"),
            ("[\\8-\\1]", "Range out of order in character class"),
            ("(?<$a\\u0062>x)\\k<$ab>", "OK"),
            ("(?<\\u{1F600}>x)", "Invalid capture group name"),
        ] {
            assert_eq!(verdict(pattern), expected, "{pattern}");
        }
    }

    #[test]
    fn finds_what_v8_finds() {
        let bodies = [
            JsStr::from("Hello WORLD"),
            JsStr::from("x{2}y"),
            JsStr::from("é😀a"),
        ];
        let search =
            |pattern: &str| search_offsets(&JsStr::from(pattern), &bodies).unwrap_or_default();
        assert_eq!(search("world"), vec![6, -1, -1]);
        assert_eq!(search("\\{2\\}"), vec![-1, 1, -1]);
        assert_eq!(search("\\uDE00"), vec![-1, -1, 2]);
        assert_eq!(search("a$"), vec![-1, -1, 3]);
        assert_eq!(search("(o)\\1|\\1x"), vec![-1, 0, -1]);
    }

    /// Every pattern `scripts/rust-mcp-server.mjs --regex-corpus` put to V8: the same verdict,
    /// and the same first match in every sample.
    #[test]
    fn agrees_with_v8_over_the_corpus() {
        let corpus = crate::json::parse(&JsStr::from(include_str!("../tests/regex_corpus.json")))
            .unwrap_or(crate::json::Json::Null);
        let samples: Vec<JsStr> = match corpus.prop("samples") {
            Some(crate::json::Json::Arr(samples)) => samples
                .iter()
                .filter_map(|sample| sample.as_str().cloned())
                .collect(),
            _ => Vec::new(),
        };
        let Some(crate::json::Json::Arr(entries)) = corpus.prop("entries") else {
            panic!("no corpus")
        };
        assert!(entries.len() > 1000);
        let mut failures = Vec::new();
        for entry in entries {
            let Some(pattern) = entry.prop("pattern").and_then(crate::json::Json::as_str) else {
                continue;
            };
            let expected = match (entry.prop("error"), entry.prop("offsets")) {
                (Some(error), _) => format!(
                    "error {}",
                    error.as_str().map(JsStr::to_lossy).unwrap_or_default()
                ),
                (None, Some(crate::json::Json::Arr(offsets))) => format!(
                    "{:?}",
                    offsets
                        .iter()
                        .map(|offset| match offset {
                            crate::json::Json::Num(number) => *number as i64,
                            _ => -2,
                        })
                        .collect::<Vec<_>>()
                ),
                _ => continue,
            };
            let actual = match parse(pattern) {
                Err(error) => format!("error {}", error_message(pattern, error).to_lossy()),
                Ok(_) => match search_offsets(pattern, &samples) {
                    Ok(offsets) => format!("{offsets:?}"),
                    Err(error) => format!(
                        "regress refused {}: {error}",
                        parse(pattern)
                            .map(|compiled| compiled.to_regress_source().0)
                            .unwrap_or_default()
                    ),
                },
            };
            if actual != expected {
                failures.push(format!("{pattern:?}: V8 {expected}, here {actual}"));
            }
        }
        assert!(
            failures.is_empty(),
            "{} of {} differ:\n{}",
            failures.len(),
            entries.len(),
            failures.join("\n")
        );
    }
}
