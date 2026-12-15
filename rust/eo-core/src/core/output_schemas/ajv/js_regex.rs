//! `new RegExp(pattern, "u").test(text)` for the patterns the `regex` crate cannot mean: a
//! backtracking matcher over code points, as ECMAScript specifies its pattern semantics
//! (ECMA-262 §22.2.2) and V8's irregexp runs them, for lookahead and lookbehind, back-references
//! (by number and by name) and `\B`, beside everything [`super::pattern`] translates.
//!
//! Only Unicode mode without other flags is read, which is how ajv compiles a `pattern`
//! (`unicodeRegExp`). What this does not read is `None` from [`JsRegex::new`]: a property escape
//! (`\p{…}`, whose meaning turns on the Unicode version each side carries), a lone surrogate, a
//! duplicate group name, a count past [`MAX_COUNT`], and anything Unicode mode refuses. A test
//! that would take more than [`STEPS`] steps, or nest deeper than [`DEEP`] matchers, is `None`
//! from [`JsRegex::test`]: V8 would run it to the end, however long that takes, and this does not.
//!
//! The matcher recurses, a frame or more for each character a repetition takes. A test runs on
//! the caller's thread while it nests no deeper than [`SHALLOW`]; one that goes deeper is run
//! again from the start on a thread of its own, whose stack ([`STACK`]) holds [`DEEP`].

use std::cell::Cell;

/// The most steps a test may take.
pub const STEPS: u64 = 2_000_000;
/// How deep a test nests on the caller's thread before it is run on one of its own.
const SHALLOW: usize = 200;
/// How deep a test may nest at all.
pub const DEEP: usize = 100_000;
/// The stack of the thread a deeper test runs on: reserved, and only touched as deep as it goes.
const STACK: usize = 512 << 20;
/// The largest count a quantifier may name.
const MAX_COUNT: u64 = 10_000;

/// A compiled pattern.
#[derive(Debug)]
pub struct JsRegex {
    body: Disjunction,
    groups: usize,
}

type Disjunction = Vec<Vec<Node>>;

#[derive(Debug)]
enum Node {
    Char(char),
    Any,
    Class {
        negated: bool,
        items: Vec<Item>,
    },
    Start,
    End,
    Boundary {
        negated: bool,
    },
    Look {
        behind: bool,
        negative: bool,
        body: Disjunction,
    },
    Group {
        index: Option<usize>,
        body: Disjunction,
    },
    Backref(Reference),
    Repeat {
        body: Box<Node>,
        min: u64,
        max: Option<u64>,
        greedy: bool,
        groups: (usize, usize),
    },
}

#[derive(Debug)]
enum Reference {
    Index(usize),
    Name(String),
}

#[derive(Debug, Clone, Copy)]
enum Item {
    Char(char),
    Range(char, char),
    Digit(bool),
    Word(bool),
    Space(bool),
}

/// JavaScript's `WhiteSpace` and `LineTerminator`.
fn space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{B}' | '\u{C}' | '\r' | ' ' | '\u{A0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200A}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202F}'
                | '\u{205F}'
                | '\u{3000}'
                | '\u{FEFF}'
    )
}

fn word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn line_terminator(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

impl Item {
    fn holds(self, c: char) -> bool {
        match self {
            Item::Char(one) => c == one,
            Item::Range(low, high) => (low..=high).contains(&c),
            Item::Digit(negated) => c.is_ascii_digit() != negated,
            Item::Word(negated) => word(c) != negated,
            Item::Space(negated) => space(c) != negated,
        }
    }
}

impl JsRegex {
    /// The pattern, or `None` where it is not read here (see the module).
    pub fn new(pattern: &str) -> Option<JsRegex> {
        let chars: Vec<char> = pattern.chars().collect();
        let mut parser = Parser {
            chars: &chars,
            at: 0,
            groups: 0,
            names: Vec::new(),
        };
        let mut body = parser.disjunction()?;
        if parser.at != chars.len() {
            return None;
        }
        let names = std::mem::take(&mut parser.names);
        let groups = parser.groups;
        resolve(&mut body, &names, groups, &mut Vec::new())?;
        Some(JsRegex { body, groups })
    }

    /// `test(text)`: whether the pattern matches anywhere in `text`, or `None` where that is not
    /// settled within the limits (see the module).
    pub fn test(&self, text: &str) -> Option<bool> {
        let text: Vec<char> = text.chars().collect();
        match self.run(&text, SHALLOW) {
            Ok(matched) => Some(matched),
            Err(Stop::Spent) => None,
            Err(Stop::Deep) => std::thread::scope(|scope| {
                std::thread::Builder::new()
                    .name("js-regex".to_owned())
                    .stack_size(STACK)
                    .spawn_scoped(scope, || self.run(&text, DEEP).ok())
                    .ok()?
                    .join()
                    .ok()?
            }),
        }
    }

    /// The test, nesting no deeper than `limit`. V8 tries a match from each UTF-16 index, so
    /// also from between the two halves of a character outside the BMP: there (`Run::split`)
    /// no character can be read either way, as its class reading a lone surrogate checks the one
    /// beside it, and only what reads none can match.
    fn run(&self, text: &[char], limit: usize) -> Result<bool, Stop> {
        let run = Run {
            text,
            steps: Cell::new(0),
            depth: Cell::new(0),
            limit,
            stopped: Cell::new(None),
            split: Cell::new(false),
        };
        let splits = text
            .iter()
            .enumerate()
            .filter(|(_, c)| u32::from(**c) > 0xFFFF)
            .map(|(at, _)| (at, true));
        for (start, split) in (0..=text.len()).map(|at| (at, false)).chain(splits) {
            run.split.set(split);
            let mut captures = vec![None; self.groups + 1];
            if run.disjunction(
                &self.body,
                start,
                &mut captures,
                Direction::Forward,
                &mut |_, _| true,
            ) {
                return Ok(true);
            }
            if let Some(stop) = run.stopped.get() {
                return Err(stop);
            }
        }
        Ok(false)
    }
}

/// Each back-reference by name made one by index; `None` where a name or an index names no group.
/// One inside the group it names matches nothing, as V8 compiles it (the group is never complete
/// where it runs), without the check every other back-reference makes ([`Run::matched`]).
fn resolve(
    body: &mut Disjunction,
    names: &[(String, usize)],
    groups: usize,
    inside: &mut Vec<usize>,
) -> Option<()> {
    for alternative in body {
        for node in alternative {
            resolve_node(node, names, groups, inside)?;
        }
    }
    Some(())
}

fn resolve_node(
    node: &mut Node,
    names: &[(String, usize)],
    groups: usize,
    inside: &mut Vec<usize>,
) -> Option<()> {
    match node {
        Node::Backref(reference) => {
            let index = match reference {
                Reference::Index(index) => *index,
                Reference::Name(name) => names.iter().find(|(held, _)| held == name)?.1,
            };
            (index >= 1 && index <= groups).then_some(())?;
            if inside.contains(&index) {
                *node = Node::Group {
                    index: None,
                    body: vec![Vec::new()],
                };
            } else {
                *reference = Reference::Index(index);
            }
            Some(())
        }
        Node::Group {
            index: Some(index),
            body,
        } => {
            inside.push(*index);
            let resolved = resolve(body, names, groups, inside);
            inside.pop();
            resolved
        }
        Node::Look { body, .. } | Node::Group { body, .. } => resolve(body, names, groups, inside),
        Node::Repeat { body, .. } => resolve_node(body, names, groups, inside),
        _ => Some(()),
    }
}

struct Parser<'p> {
    chars: &'p [char],
    at: usize,
    groups: usize,
    names: Vec<(String, usize)>,
}

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn peek_at(&self, ahead: usize) -> Option<char> {
        self.chars.get(self.at + ahead).copied()
    }

    fn eat(&mut self, c: char) -> bool {
        if self.peek() == Some(c) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn starts(&self, text: &str) -> bool {
        text.chars()
            .enumerate()
            .all(|(index, c)| self.peek_at(index) == Some(c))
    }

    fn disjunction(&mut self) -> Option<Disjunction> {
        let mut alternatives = vec![self.alternative()?];
        while self.eat('|') {
            alternatives.push(self.alternative()?);
        }
        Some(alternatives)
    }

    fn alternative(&mut self) -> Option<Vec<Node>> {
        let mut terms = Vec::new();
        while let Some(c) = self.peek() {
            if c == '|' || c == ')' {
                break;
            }
            terms.push(self.term()?);
        }
        Some(terms)
    }

    fn quantifier_next(&self) -> bool {
        matches!(self.peek(), Some('*' | '+' | '?' | '{'))
    }

    fn term(&mut self) -> Option<Node> {
        // Assertions, none of which Unicode mode lets a quantifier follow.
        let assertion = if self.eat('^') {
            Some(Node::Start)
        } else if self.eat('$') {
            Some(Node::End)
        } else if self.starts("\\b") || self.starts("\\B") {
            let negated = self.peek_at(1) == Some('B');
            self.at += 2;
            Some(Node::Boundary { negated })
        } else if let Some((behind, negative, skip)) = [
            ("(?=", false, false),
            ("(?!", false, true),
            ("(?<=", true, false),
            ("(?<!", true, true),
        ]
        .into_iter()
        .find(|(opening, _, _)| self.starts(opening))
        .map(|(opening, behind, negative)| (behind, negative, opening.len()))
        {
            self.at += skip;
            let body = self.disjunction()?;
            self.eat(')').then_some(())?;
            Some(Node::Look {
                behind,
                negative,
                body,
            })
        } else {
            None
        };
        if let Some(assertion) = assertion {
            return (!self.quantifier_next()).then_some(assertion);
        }
        let first_group = self.groups;
        let atom = self.atom()?;
        let Some((min, max)) = self.quantifier()? else {
            return Some(atom);
        };
        let greedy = !self.eat('?');
        Some(Node::Repeat {
            body: Box::new(atom),
            min,
            max,
            greedy,
            groups: (first_group + 1, self.groups),
        })
    }

    /// A quantifier, if one is next: `Some(None)` where none is, `None` where Unicode mode
    /// refuses what is there.
    fn quantifier(&mut self) -> Option<Option<(u64, Option<u64>)>> {
        let counts = match self.peek() {
            Some('*') => (0, None),
            Some('+') => (1, None),
            Some('?') => (0, Some(1)),
            Some('{') => {
                self.at += 1;
                let min = self.number()?;
                let max = if self.eat(',') {
                    if self.peek() == Some('}') {
                        None
                    } else {
                        Some(self.number()?)
                    }
                } else {
                    Some(min)
                };
                self.eat('}').then_some(())?;
                if max.is_some_and(|max| max < min) {
                    return None;
                }
                return Some(Some((min, max)));
            }
            _ => return Some(None),
        };
        self.at += 1;
        Some(Some(counts))
    }

    fn number(&mut self) -> Option<u64> {
        let start = self.at;
        let mut value: u64 = 0;
        while let Some(digit) = self.peek().and_then(|c| c.to_digit(10)) {
            value = value.saturating_mul(10).saturating_add(u64::from(digit));
            self.at += 1;
        }
        (self.at > start && value <= MAX_COUNT).then_some(value)
    }

    fn atom(&mut self) -> Option<Node> {
        let c = self.peek()?;
        match c {
            '.' => {
                self.at += 1;
                Some(Node::Any)
            }
            '(' => {
                self.at += 1;
                let index = if self.eat('?') {
                    if self.eat(':') {
                        None
                    } else if self.eat('<') {
                        let name = self.group_name()?;
                        if self.names.iter().any(|(held, _)| *held == name) {
                            return None;
                        }
                        self.groups += 1;
                        self.names.push((name, self.groups));
                        Some(self.groups)
                    } else {
                        return None;
                    }
                } else {
                    self.groups += 1;
                    Some(self.groups)
                };
                let body = self.disjunction()?;
                self.eat(')').then_some(())?;
                Some(Node::Group { index, body })
            }
            '[' => {
                self.at += 1;
                self.class()
            }
            '\\' => {
                self.at += 1;
                self.atom_escape()
            }
            '*' | '+' | '?' | '{' | '}' | ']' | ')' | '|' => None,
            _ => {
                self.at += 1;
                Some(Node::Char(c))
            }
        }
    }

    /// `GroupName`'s `<…>`, read past the opening `<`: ASCII identifiers only.
    fn group_name(&mut self) -> Option<String> {
        let mut name = String::new();
        while let Some(c) = self.peek() {
            self.at += 1;
            if c == '>' {
                let first = name.chars().next()?;
                return (first.is_ascii_alphabetic() || first == '_' || first == '$')
                    .then_some(name);
            }
            if !(c.is_ascii_alphanumeric() || c == '_' || c == '$') {
                return None;
            }
            name.push(c);
        }
        None
    }

    fn atom_escape(&mut self) -> Option<Node> {
        let c = self.peek()?;
        if let Some(item) = class_escape(c) {
            self.at += 1;
            return Some(Node::Class {
                negated: false,
                items: vec![item],
            });
        }
        match c {
            'k' => {
                self.at += 1;
                self.eat('<').then_some(())?;
                let name = self.group_name()?;
                Some(Node::Backref(Reference::Name(name)))
            }
            '1'..='9' => {
                let start = self.at;
                let mut index: usize = 0;
                while let Some(digit) = self.peek().and_then(|c| c.to_digit(10)) {
                    index = index.saturating_mul(10).saturating_add(digit as usize);
                    self.at += 1;
                }
                (self.at > start).then_some(())?;
                Some(Node::Backref(Reference::Index(index)))
            }
            _ => Some(Node::Char(self.character_escape(false)?)),
        }
    }

    /// A `CharacterEscape` (or, in a class, `\b` and `\-`), read from the character after `\`.
    fn character_escape(&mut self, in_class: bool) -> Option<char> {
        let c = self.peek()?;
        self.at += 1;
        match c {
            'f' => Some('\u{C}'),
            'n' => Some('\n'),
            'r' => Some('\r'),
            't' => Some('\t'),
            'v' => Some('\u{B}'),
            'b' if in_class => Some('\u{8}'),
            '-' if in_class => Some('-'),
            'c' => {
                let letter = self.peek().filter(char::is_ascii_alphabetic)?;
                self.at += 1;
                char::from_u32(u32::from(letter) % 32)
            }
            '0' => (!self.peek().is_some_and(|c| c.is_ascii_digit())).then_some('\0'),
            'x' => {
                let value = self.hex(2)?;
                char::from_u32(value)
            }
            'u' => self.unicode_escape(),
            '^' | '$' | '\\' | '.' | '*' | '+' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '|'
            | '/' => Some(c),
            _ => None,
        }
    }

    fn hex(&mut self, count: usize) -> Option<u32> {
        let mut value = 0;
        for _ in 0..count {
            let digit = self.peek()?.to_digit(16)?;
            value = value * 16 + digit;
            self.at += 1;
        }
        Some(value)
    }

    /// `\u{…}` or `\uXXXX` (a surrogate pair written as two), read past the `u`; a lone
    /// surrogate is not read.
    fn unicode_escape(&mut self) -> Option<char> {
        if self.eat('{') {
            let start = self.at;
            let mut value: u32 = 0;
            while let Some(digit) = self.peek().and_then(|c| c.to_digit(16)) {
                value = value.checked_mul(16)?.checked_add(digit)?;
                if value > 0x10FFFF {
                    return None;
                }
                self.at += 1;
            }
            (self.at > start && self.eat('}')).then_some(())?;
            return char::from_u32(value);
        }
        let lead = self.hex(4)?;
        if (0xD800..0xDC00).contains(&lead) && self.starts("\\u") {
            let back = self.at;
            self.at += 2;
            if let Some(trail) = self.hex(4).filter(|trail| (0xDC00..0xE000).contains(trail)) {
                return char::from_u32(0x10000 + ((lead - 0xD800) << 10) + (trail - 0xDC00));
            }
            self.at = back;
        }
        char::from_u32(lead)
    }

    fn class(&mut self) -> Option<Node> {
        let negated = self.eat('^');
        let mut items = Vec::new();
        loop {
            if self.eat(']') {
                return Some(Node::Class { negated, items });
            }
            let first = self.class_atom()?;
            if self.peek() == Some('-') && self.peek_at(1).is_some_and(|c| c != ']') {
                self.at += 1;
                let second = self.class_atom()?;
                let (Item::Char(low), Item::Char(high)) = (first, second) else {
                    return None;
                };
                if low > high {
                    return None;
                }
                items.push(Item::Range(low, high));
            } else {
                items.push(first);
            }
        }
    }

    fn class_atom(&mut self) -> Option<Item> {
        let c = self.peek()?;
        self.at += 1;
        if c != '\\' {
            return Some(Item::Char(c));
        }
        let escaped = self.peek()?;
        if let Some(item) = class_escape(escaped) {
            self.at += 1;
            return Some(item);
        }
        Some(Item::Char(self.character_escape(true)?))
    }
}

fn class_escape(c: char) -> Option<Item> {
    match c {
        'd' => Some(Item::Digit(false)),
        'D' => Some(Item::Digit(true)),
        'w' => Some(Item::Word(false)),
        'W' => Some(Item::Word(true)),
        's' => Some(Item::Space(false)),
        'S' => Some(Item::Space(true)),
        _ => None,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Direction {
    Forward,
    Backward,
}

type Captures = Vec<Option<(usize, usize)>>;
type Continuation<'k> = &'k mut dyn FnMut(usize, &mut Captures) -> bool;

/// Why a test stopped before it was settled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stop {
    /// It took [`STEPS`].
    Spent,
    /// It nested deeper than its limit.
    Deep,
}

struct Run<'t> {
    text: &'t [char],
    steps: Cell<u64>,
    depth: Cell<usize>,
    limit: usize,
    /// Set once the test stops: every path fails from then on.
    stopped: Cell<Option<Stop>>,
    /// Whether the match was tried from inside the character at its start (see `run`): it never
    /// leaves there, reading nothing.
    split: Cell<bool>,
}

impl Run<'_> {
    fn stopped(&self) -> bool {
        self.stopped.get().is_some()
    }

    /// One step more, one level deeper; `false` once the test has stopped.
    fn step(&self) -> bool {
        let steps = self.steps.get() + 1;
        self.steps.set(steps);
        if steps > STEPS {
            self.stopped.set(Some(Stop::Spent));
        } else if self.depth.get() >= self.limit && !self.stopped() {
            self.stopped.set(Some(Stop::Deep));
        }
        !self.stopped()
    }

    fn disjunction(
        &self,
        alternatives: &Disjunction,
        at: usize,
        captures: &mut Captures,
        direction: Direction,
        then: Continuation,
    ) -> bool {
        for alternative in alternatives {
            if self.sequence(alternative, at, captures, direction, then) {
                return true;
            }
            if self.stopped() {
                return false;
            }
        }
        false
    }

    /// The terms in order (backward, from the last), then `then`.
    fn sequence(
        &self,
        terms: &[Node],
        at: usize,
        captures: &mut Captures,
        direction: Direction,
        then: Continuation,
    ) -> bool {
        let (node, rest) = match direction {
            Direction::Forward => match terms.split_first() {
                Some(split) => split,
                None => return then(at, captures),
            },
            Direction::Backward => match terms.split_last() {
                Some(split) => split,
                None => return then(at, captures),
            },
        };
        self.node(node, at, captures, direction, &mut |next, captures| {
            self.sequence(rest, next, captures, direction, then)
        })
    }

    /// One character matched by `holds`, in `direction`.
    fn character(
        &self,
        holds: impl Fn(char) -> bool,
        at: usize,
        captures: &mut Captures,
        direction: Direction,
        then: Continuation,
    ) -> bool {
        if self.split.get() {
            return false;
        }
        let (read, next) = match direction {
            Direction::Forward => (self.text.get(at).copied(), at + 1),
            Direction::Backward => (
                at.checked_sub(1)
                    .and_then(|before| self.text.get(before).copied()),
                at.wrapping_sub(1),
            ),
        };
        read.is_some_and(holds) && then(next, captures)
    }

    fn word_at(&self, at: usize) -> bool {
        self.text.get(at).is_some_and(|c| word(*c))
    }

    fn node(
        &self,
        node: &Node,
        at: usize,
        captures: &mut Captures,
        direction: Direction,
        then: Continuation,
    ) -> bool {
        if !self.step() {
            return false;
        }
        self.depth.set(self.depth.get() + 1);
        let matched = self.matched(node, at, captures, direction, then);
        self.depth.set(self.depth.get() - 1);
        matched
    }

    #[allow(clippy::too_many_lines)]
    fn matched(
        &self,
        node: &Node,
        at: usize,
        captures: &mut Captures,
        direction: Direction,
        then: Continuation,
    ) -> bool {
        match node {
            Node::Char(one) => self.character(|c| c == *one, at, captures, direction, then),
            Node::Any => self.character(|c| !line_terminator(c), at, captures, direction, then),
            Node::Class { negated, items } => self.character(
                |c| items.iter().any(|item| item.holds(c)) != *negated,
                at,
                captures,
                direction,
                then,
            ),
            Node::Start => at == 0 && !self.split.get() && then(at, captures),
            Node::End => at == self.text.len() && !self.split.get() && then(at, captures),
            Node::Boundary { negated } => {
                // Inside a character, a surrogate on each side: no word character either way.
                let split = self.split.get();
                let before = !split && at > 0 && self.word_at(at - 1);
                let after = !split && self.word_at(at);
                ((before != after) != *negated) && then(at, captures)
            }
            Node::Look {
                behind,
                negative,
                body,
            } => {
                let inner = if *behind {
                    Direction::Backward
                } else {
                    Direction::Forward
                };
                let saved = captures.clone();
                let matched = self.disjunction(body, at, captures, inner, &mut |_, _| true);
                if self.stopped() {
                    return false;
                }
                if *negative {
                    *captures = saved;
                    return !matched && then(at, captures);
                }
                if !matched {
                    *captures = saved;
                    return false;
                }
                // What the lookaround captured stands; it is not backtracked into.
                if then(at, captures) {
                    return true;
                }
                *captures = saved;
                false
            }
            Node::Group { index, body } => {
                let Some(index) = *index else {
                    return self.disjunction(body, at, captures, direction, then);
                };
                self.disjunction(body, at, captures, direction, &mut |end, captures| {
                    let saved = captures[index];
                    captures[index] = Some(match direction {
                        Direction::Forward => (at, end),
                        Direction::Backward => (end, at),
                    });
                    if then(end, captures) {
                        return true;
                    }
                    captures[index] = saved;
                    false
                })
            }
            Node::Backref(reference) => {
                // V8 checks that a back-reference does not end inside a character
                // (`CheckNotInSurrogatePair`), even one that matched nothing.
                let Reference::Index(index) = reference else {
                    return false;
                };
                if self.split.get() {
                    return false;
                }
                let Some((start, end)) = captures[*index] else {
                    return then(at, captures);
                };
                let length = end - start;
                let held = &self.text[start..end];
                match direction {
                    Direction::Forward => {
                        at + length <= self.text.len()
                            && &self.text[at..at + length] == held
                            && then(at + length, captures)
                    }
                    Direction::Backward => {
                        at >= length
                            && &self.text[at - length..at] == held
                            && then(at - length, captures)
                    }
                }
            }
            Node::Repeat {
                body,
                min,
                max,
                greedy,
                groups,
            } => self.repeat(
                body, *min, *max, *greedy, *groups, at, captures, direction, then,
            ),
        }
    }

    /// `RepeatMatcher`: each pass clears the captures inside the atom, and a pass past the
    /// minimum that matches nothing fails.
    #[allow(clippy::too_many_arguments)]
    fn repeat(
        &self,
        body: &Node,
        min: u64,
        max: Option<u64>,
        greedy: bool,
        groups: (usize, usize),
        at: usize,
        captures: &mut Captures,
        direction: Direction,
        then: Continuation,
    ) -> bool {
        if max == Some(0) {
            return then(at, captures);
        }
        let counts = (min, max, greedy, groups);
        if min > 0 {
            return self.pass(body, counts, at, captures, direction, then);
        }
        if greedy {
            self.pass(body, counts, at, captures, direction, &mut *then)
                || (!self.stopped() && then(at, captures))
        } else {
            then(at, captures)
                || (!self.stopped() && self.pass(body, counts, at, captures, direction, then))
        }
    }

    /// One more pass of a repeat's atom, then the rest of the repeat.
    fn pass(
        &self,
        body: &Node,
        (min, max, greedy, groups): (u64, Option<u64>, bool, (usize, usize)),
        at: usize,
        captures: &mut Captures,
        direction: Direction,
        then: Continuation,
    ) -> bool {
        let saved = captures.clone();
        for index in groups.0..=groups.1 {
            if index >= 1 && index < captures.len() {
                captures[index] = None;
            }
        }
        let matched = self.node(body, at, captures, direction, &mut |next, captures| {
            if min == 0 && next == at {
                return false;
            }
            self.repeat(
                body,
                min.saturating_sub(1),
                max.map(|max| max - 1),
                greedy,
                groups,
                next,
                captures,
                direction,
                then,
            )
        });
        if !matched {
            *captures = saved;
        }
        matched
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test(pattern: &str, text: &str) -> Option<bool> {
        JsRegex::new(pattern)
            .unwrap_or_else(|| panic!("{pattern}"))
            .test(text)
    }

    #[test]
    fn a_long_text_is_run_on_a_stack_of_its_own() {
        let text = "ab".repeat(10_000);
        assert_eq!(test("^(?!x)(?:a|b)*$", &text), Some(true));
        assert_eq!(test("^(?!x)(a|b)+?$", &text), Some(true));
        assert_eq!(test("^(?!x)[ab]*c", &text), Some(false));
        assert_eq!(test("^(?!x)(\\w)\\1*$", &text), Some(false));
        assert_eq!(test("^(?!x)(?:(a)|b)*?$", &text), Some(true));
        // Deeper than anything is run: not settled.
        assert_eq!(test("^(?!x)(?:a|b)*$", &"ab".repeat(DEEP)), None);
    }
}
