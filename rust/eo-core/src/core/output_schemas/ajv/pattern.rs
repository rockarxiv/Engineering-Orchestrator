//! A JSON Schema `pattern` as ajv compiles it (`new RegExp(pattern, "u")`, `unicodeRegExp`).
//!
//! Where JavaScript's meaning is one the `regex` crate shares, the pattern is translated into
//! `regex`'s spelling and run there: JavaScript's `.` stops at four line terminators, `\s` is its
//! own whitespace, `\d`, `\w` and `\b` are ASCII under `u` without `i`; each is written out for
//! `regex`, which reads them as Unicode. A class's contents are escaped where `regex` gives a
//! character a meaning JavaScript does not (`[`, `&&`, `--`, `~~`). What JavaScript can mean and
//! `regex` cannot (a lookaround, a back-reference, `\B`) is run by [`super::js_regex`]'s own
//! backtracking matcher instead, within its limits. A property escape, and anything JavaScript
//! refuses to compile — whose refusal is V8's sentence, not read here — is `None`: the document
//! is then not one the core can vouch for.

use regex::Regex;

use super::js_regex::JsRegex;

/// A pattern compiled to be run as JavaScript runs it.
#[derive(Debug)]
pub enum Pattern {
    /// Translated for the `regex` crate.
    Regex(Regex),
    /// Run by the backtracking matcher.
    Js(JsRegex),
}

impl Pattern {
    /// `test(text)`, or `None` where the backtracking matcher reached its limits.
    pub fn test(&self, text: &str) -> Option<bool> {
        match self {
            Pattern::Regex(regex) => Some(regex.is_match(text)),
            Pattern::Js(js) => js.test(text),
        }
    }
}

/// JavaScript's `WhiteSpace` and `LineTerminator`, as a class's contents.
const SPACE: &str = "\\t\\n\\x{B}\\x{C}\\r \\x{A0}\\x{1680}\\x{2000}-\\x{200A}\\x{2028}\\x{2029}\\x{202F}\\x{205F}\\x{3000}\\x{FEFF}";
const DIGIT: &str = "0-9";
const WORD: &str = "0-9A-Za-z_";

/// The pattern compiled as JavaScript reads it, or `None` where that is not certain (see the
/// module).
pub fn compile(pattern: &str) -> Option<Pattern> {
    let translated = translate(pattern).and_then(|translated| {
        regex::RegexBuilder::new(&translated)
            .size_limit(1 << 22)
            .build()
            .ok()
    });
    match translated {
        Some(regex) => Some(Pattern::Regex(regex)),
        None => JsRegex::new(pattern).map(Pattern::Js),
    }
}

/// `regex`'s spelling of the JavaScript pattern, or `None`.
pub fn translate(pattern: &str) -> Option<String> {
    read(pattern, None)
}

/// Whether `new RegExp(pattern, "u")` certainly compiles, which is all ajv's compile asks of a
/// `pattern` (W8 LF-1, `ajv::compiles`): what [`translate`] reads, and besides it what JavaScript
/// compiles and `regex` cannot mean — a lookaround (never quantified, as `u` requires), `\B`, a
/// back-reference to a group the pattern has (by number or by name), and a property escape whose
/// name is one of the General_Category values or the binary properties listed here. Anything else
/// is `false`, which leaves the answer to the backend as before: a name not listed here is not one
/// this can say V8 refuses.
pub fn compiles(pattern: &str) -> bool {
    let chars: Vec<char> = pattern.chars().collect();
    let groups = groups_of(&chars);
    read(pattern, Some(groups)).is_some()
}

fn read(pattern: &str, lenient: Option<Groups>) -> Option<String> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut reader = Reader {
        chars: &chars,
        at: 0,
        out: String::new(),
        names: Vec::new(),
        lenient,
    };
    reader.disjunction()?;
    (reader.at == chars.len()).then_some(reader.out)
}

/// A pattern's capturing groups, counted before it is read: what a back-reference may name.
struct Groups {
    count: usize,
    names: Vec<String>,
}

/// The pattern's capturing groups: each `(` outside a class and not escaped that is not `(?:`
/// or a lookaround, and the names of those spelled `(?<name>`.
fn groups_of(chars: &[char]) -> Groups {
    let mut groups = Groups {
        count: 0,
        names: Vec::new(),
    };
    let mut at = 0;
    let mut in_class = false;
    while at < chars.len() {
        match chars[at] {
            '\\' => at += 1,
            '[' if !in_class => in_class = true,
            ']' if in_class => in_class = false,
            '(' if !in_class => match (chars.get(at + 1), chars.get(at + 2)) {
                (Some('?'), Some('<')) if !matches!(chars.get(at + 3), Some('=' | '!')) => {
                    groups.count += 1;
                    let name: String = chars[at + 3..].iter().take_while(|c| **c != '>').collect();
                    groups.names.push(name);
                }
                (Some('?'), _) => {}
                _ => groups.count += 1,
            },
            _ => {}
        }
        at += 1;
    }
    groups
}

/// The property names a `\p{…}` may carry that V8 certainly reads under `u`: every
/// General_Category value, long and short, and the binary properties most often written.
const PROPERTIES: [&str; 98] = [
    "L",
    "Letter",
    "LC",
    "Cased_Letter",
    "Lu",
    "Uppercase_Letter",
    "Ll",
    "Lowercase_Letter",
    "Lt",
    "Titlecase_Letter",
    "Lm",
    "Modifier_Letter",
    "Lo",
    "Other_Letter",
    "M",
    "Mark",
    "Combining_Mark",
    "Mn",
    "Nonspacing_Mark",
    "Mc",
    "Spacing_Mark",
    "Me",
    "Enclosing_Mark",
    "N",
    "Number",
    "Nd",
    "Decimal_Number",
    "digit",
    "Nl",
    "Letter_Number",
    "No",
    "Other_Number",
    "P",
    "Punctuation",
    "punct",
    "Pc",
    "Connector_Punctuation",
    "Pd",
    "Dash_Punctuation",
    "Ps",
    "Open_Punctuation",
    "Pe",
    "Close_Punctuation",
    "Pi",
    "Initial_Punctuation",
    "Pf",
    "Final_Punctuation",
    "Po",
    "Other_Punctuation",
    "S",
    "Symbol",
    "Sm",
    "Math_Symbol",
    "Sc",
    "Currency_Symbol",
    "Sk",
    "Modifier_Symbol",
    "So",
    "Other_Symbol",
    "Z",
    "Separator",
    "Zs",
    "Space_Separator",
    "Zl",
    "Line_Separator",
    "Zp",
    "Paragraph_Separator",
    "C",
    "Other",
    "Cc",
    "Control",
    "cntrl",
    "Cf",
    "Format",
    "Cs",
    "Surrogate",
    "Co",
    "Private_Use",
    "Cn",
    "Unassigned",
    "Alphabetic",
    "Alpha",
    "Lowercase",
    "Lower",
    "Uppercase",
    "Upper",
    "White_Space",
    "space",
    "ASCII",
    "Any",
    "Assigned",
    "Emoji",
    "Emoji_Presentation",
    "Extended_Pictographic",
    "Ideographic",
    "Ideo",
    "Math",
    "Hex_Digit",
];

struct Reader<'a> {
    chars: &'a [char],
    at: usize,
    out: String,
    names: Vec<String>,
    /// For [`compiles`]: the pattern's groups, and what JavaScript compiles that `regex` does not
    /// mean is read as compiling.
    lenient: Option<Groups>,
}

/// What an atom was, which says whether a quantifier may follow it.
enum Atom {
    Quantifiable,
    Assertion,
}

impl Reader<'_> {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<char> {
        self.chars.get(self.at + offset).copied()
    }

    fn disjunction(&mut self) -> Option<()> {
        self.alternative()?;
        while self.peek() == Some('|') {
            self.at += 1;
            self.out.push('|');
            self.alternative()?;
        }
        Some(())
    }

    fn alternative(&mut self) -> Option<()> {
        while let Some(c) = self.peek() {
            if c == '|' || c == ')' {
                break;
            }
            let atom = self.term()?;
            if self.quantifier()? && matches!(atom, Atom::Assertion) {
                return None;
            }
        }
        Some(())
    }

    /// A quantifier after an atom, written through; `Some(false)` where there is none.
    fn quantifier(&mut self) -> Option<bool> {
        match self.peek() {
            Some(c @ ('*' | '+' | '?')) => {
                self.at += 1;
                self.out.push(c);
            }
            Some('{') => {
                let (low, high) = self.braces()?;
                if high.flatten().is_some_and(|high| high < low) {
                    return None;
                }
                self.out.push('{');
                self.out.push_str(&low.to_string());
                match high {
                    None => {}
                    Some(None) => self.out.push(','),
                    Some(Some(high)) => {
                        self.out.push(',');
                        self.out.push_str(&high.to_string());
                    }
                }
                self.out.push('}');
            }
            _ => return Some(false),
        }
        if self.peek() == Some('?') {
            self.at += 1;
            self.out.push('?');
        }
        Some(true)
    }

    /// `{n}`, `{n,}` or `{n,m}`: the bounds, `None` for a brace that is not one (an error under
    /// `u`). The second is `None` for `{n}`, `Some(None)` for `{n,}`.
    #[allow(clippy::type_complexity)]
    fn braces(&mut self) -> Option<(u64, Option<Option<u64>>)> {
        self.at += 1;
        let low = self.digits()?;
        let high = if self.peek() == Some(',') {
            self.at += 1;
            if self.peek() == Some('}') {
                Some(None)
            } else {
                Some(Some(self.digits()?))
            }
        } else {
            None
        };
        if self.peek() != Some('}') {
            return None;
        }
        self.at += 1;
        Some((low, high))
    }

    fn digits(&mut self) -> Option<u64> {
        let start = self.at;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.at += 1;
        }
        if start == self.at || self.at - start > 6 {
            return None;
        }
        self.chars[start..self.at]
            .iter()
            .collect::<String>()
            .parse()
            .ok()
    }

    fn term(&mut self) -> Option<Atom> {
        let c = self.peek()?;
        self.at += 1;
        match c {
            '^' => {
                self.out.push('^');
                Some(Atom::Assertion)
            }
            '$' => {
                self.out.push('$');
                Some(Atom::Assertion)
            }
            '.' => {
                self.out.push_str("[^\\n\\r\\x{2028}\\x{2029}]");
                Some(Atom::Quantifiable)
            }
            '(' => self.group(),
            '[' => {
                self.class()?;
                Some(Atom::Quantifiable)
            }
            '\\' => self.escape(),
            // A lone quantifier or bracket is a syntax error under `u`.
            '*' | '+' | '?' | '{' | '}' | ']' | ')' | '|' => None,
            literal => {
                self.literal(literal);
                Some(Atom::Quantifiable)
            }
        }
    }

    fn literal(&mut self, c: char) {
        self.out
            .push_str(&regex::escape(c.encode_utf8(&mut [0; 4])));
    }

    fn group(&mut self) -> Option<Atom> {
        if self.peek() == Some('?') {
            match (self.peek_at(1), self.peek_at(2)) {
                (Some(':'), _) => {
                    self.at += 2;
                    self.out.push_str("(?:");
                }
                (Some('<'), Some(c)) if c != '=' && c != '!' => {
                    self.at += 2;
                    let start = self.at;
                    while self.peek().is_some_and(|c| c != '>') {
                        self.at += 1;
                    }
                    let name: String = self.chars[start..self.at].iter().collect();
                    self.peek()?;
                    self.at += 1;
                    let mut letters = name.chars();
                    let plain = letters
                        .next()
                        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                        && letters.all(|c| c.is_ascii_alphanumeric() || c == '_');
                    if !plain || self.names.contains(&name) {
                        return None;
                    }
                    self.out.push_str(&format!("(?<{name}>"));
                    self.names.push(name);
                }
                // A lookahead or lookbehind: `regex` has none, and under `u` none is quantified.
                (Some('=' | '!'), _) | (Some('<'), Some('=' | '!')) if self.lenient.is_some() => {
                    self.at += if self.peek_at(1) == Some('<') { 3 } else { 2 };
                    self.out.push_str("(?:");
                    self.disjunction()?;
                    if self.peek() != Some(')') {
                        return None;
                    }
                    self.at += 1;
                    self.out.push(')');
                    return Some(Atom::Assertion);
                }
                // A lookahead or lookbehind: `regex` has none.
                _ => return None,
            }
        } else {
            self.out.push('(');
        }
        self.disjunction()?;
        if self.peek() != Some(')') {
            return None;
        }
        self.at += 1;
        self.out.push(')');
        Some(Atom::Quantifiable)
    }

    /// An escape outside a class.
    fn escape(&mut self) -> Option<Atom> {
        let c = self.peek()?;
        self.at += 1;
        match c {
            'b' => {
                self.out.push_str("(?-u:\\b)");
                return Some(Atom::Assertion);
            }
            'd' => self.out.push_str(&format!("[{DIGIT}]")),
            'D' => self.out.push_str(&format!("[^{DIGIT}]")),
            'w' => self.out.push_str(&format!("[{WORD}]")),
            'W' => self.out.push_str(&format!("[^{WORD}]")),
            's' => self.out.push_str(&format!("[{SPACE}]")),
            'S' => self.out.push_str(&format!("[^{SPACE}]")),
            'B' if self.lenient.is_some() => return Some(Atom::Assertion),
            '1'..='9' if self.lenient.is_some() => {
                let start = self.at - 1;
                while self.peek().is_some_and(|c| c.is_ascii_digit()) {
                    self.at += 1;
                }
                let number: usize = self.chars[start..self.at]
                    .iter()
                    .collect::<String>()
                    .parse()
                    .ok()?;
                let count = self.lenient.as_ref().map_or(0, |groups| groups.count);
                if number > count {
                    return None;
                }
            }
            'k' if self.lenient.is_some() => {
                let name = self.braced('<', '>')?;
                if !self
                    .lenient
                    .as_ref()
                    .is_some_and(|groups| groups.names.contains(&name))
                {
                    return None;
                }
            }
            'p' | 'P' if self.lenient.is_some() => self.property()?,
            _ => {
                self.at -= 1;
                let c = self.character_escape(false)?;
                self.literal(c);
            }
        }
        Some(Atom::Quantifiable)
    }

    /// A `CharacterEscape` (or, in a class, `\b` and `\-`), the reader just past the backslash:
    /// the character it stands for. `None` for anything else (a back-reference, `\B`, `\p`, `\k`,
    /// an identity escape `u` refuses).
    fn character_escape(&mut self, in_class: bool) -> Option<char> {
        let c = self.peek()?;
        self.at += 1;
        Some(match c {
            't' => '\t',
            'n' => '\n',
            'v' => '\u{B}',
            'f' => '\u{C}',
            'r' => '\r',
            'b' if in_class => '\u{8}',
            '-' if in_class => '-',
            'c' => {
                let letter = self.peek().filter(char::is_ascii_alphabetic)?;
                self.at += 1;
                char::from_u32(letter as u32 % 32)?
            }
            '0' if !self.peek().is_some_and(|c| c.is_ascii_digit()) => '\0',
            'x' => {
                let value = self.hex(2)?;
                char::from_u32(value)?
            }
            'u' => {
                if self.peek() == Some('{') {
                    self.at += 1;
                    let start = self.at;
                    while self.peek().is_some_and(|c| c.is_ascii_hexdigit()) {
                        self.at += 1;
                    }
                    if self.at == start || self.peek() != Some('}') {
                        return None;
                    }
                    let digits: String = self.chars[start..self.at].iter().collect();
                    self.at += 1;
                    char::from_u32(u32::from_str_radix(&digits, 16).ok()?)?
                } else {
                    // A surrogate (alone or paired) is left to the backend: `regex` reads no
                    // lone surrogate, and a pair is one character only under JavaScript's rules.
                    char::from_u32(self.hex(4)?)?
                }
            }
            '^' | '$' | '\\' | '.' | '*' | '+' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '|'
            | '/' => c,
            _ => return None,
        })
    }

    /// `open`name`close`, the reader at `open`: the name.
    fn braced(&mut self, open: char, close: char) -> Option<String> {
        if self.peek() != Some(open) {
            return None;
        }
        self.at += 1;
        let start = self.at;
        while self.peek().is_some_and(|c| c != close) {
            self.at += 1;
        }
        self.peek()?;
        let name = self.chars[start..self.at].iter().collect();
        self.at += 1;
        Some(name)
    }

    /// A property escape's `{name}` or `{General_Category=name}`, the reader past its `p`: `None`
    /// for a name not listed in [`PROPERTIES`].
    fn property(&mut self) -> Option<()> {
        let name = self.braced('{', '}')?;
        let value = match name.split_once('=') {
            Some(("General_Category" | "gc", value)) => value,
            Some(_) => return None,
            None => name.as_str(),
        };
        PROPERTIES.contains(&value).then_some(())
    }

    fn hex(&mut self, count: usize) -> Option<u32> {
        let digits: String = self.chars.get(self.at..self.at + count)?.iter().collect();
        if !digits.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        self.at += count;
        u32::from_str_radix(&digits, 16).ok()
    }

    /// A class, the reader just past its `[`, written as `regex` reads the same set.
    fn class(&mut self) -> Option<()> {
        let negated = self.peek() == Some('^');
        if negated {
            self.at += 1;
        }
        let mut items = String::new();
        let mut empty = true;
        loop {
            let c = self.peek()?;
            if c == ']' {
                self.at += 1;
                break;
            }
            let low = self.class_atom()?;
            if self.peek() == Some('-') && self.peek_at(1).is_some_and(|c| c != ']') {
                self.at += 1;
                let high = self.class_atom()?;
                let (ClassAtom::Char(low), ClassAtom::Char(high)) = (low, high) else {
                    return None;
                };
                if high < low {
                    return None;
                }
                items.push_str(&class_char(low));
                items.push('-');
                items.push_str(&class_char(high));
            } else {
                match low {
                    ClassAtom::Char(c) => items.push_str(&class_char(c)),
                    ClassAtom::Set(set) => items.push_str(&set),
                }
            }
            empty = false;
        }
        match (empty, negated) {
            // `[]` matches nothing, `[^]` anything.
            (true, false) => self.out.push_str("[^\\x{0}-\\x{10FFFF}]"),
            (true, true) => self.out.push_str("[\\x{0}-\\x{10FFFF}]"),
            (false, _) => {
                self.out.push('[');
                if negated {
                    self.out.push('^');
                }
                self.out.push_str(&items);
                self.out.push(']');
            }
        }
        Some(())
    }

    fn class_atom(&mut self) -> Option<ClassAtom> {
        let c = self.peek()?;
        self.at += 1;
        if c != '\\' {
            return Some(ClassAtom::Char(c));
        }
        let set = match self.peek()? {
            'd' => DIGIT.to_owned(),
            'w' => WORD.to_owned(),
            's' => SPACE.to_owned(),
            'D' => format!("[^{DIGIT}]"),
            'W' => format!("[^{WORD}]"),
            'S' => format!("[^{SPACE}]"),
            'p' | 'P' if self.lenient.is_some() => {
                self.at += 1;
                self.property()?;
                // A set, so no range may end on it, as JavaScript's `u` requires.
                String::new()
            }
            _ => return self.character_escape(true).map(ClassAtom::Char),
        };
        if set.is_empty() {
            return Some(ClassAtom::Set(set));
        }
        self.at += 1;
        Some(ClassAtom::Set(set))
    }
}

enum ClassAtom {
    Char(char),
    /// A class escape (`\d`, `\W`, …), as `regex` writes its set inside a class.
    Set(String),
}

/// One character inside a `regex` class: escaped where `regex` would read it otherwise.
fn class_char(c: char) -> String {
    match c {
        '\\' | ']' | '[' | '-' | '^' | '&' | '~' => format!("\\{c}"),
        c if c.is_control() || c.is_whitespace() => format!("\\x{{{:X}}}", c as u32),
        c => c.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matches(pattern: &str, text: &str) -> bool {
        compile(pattern)
            .unwrap_or_else(|| panic!("{pattern}"))
            .test(text)
            .expect("settled")
    }

    #[test]
    fn javascripts_meaning_is_kept() {
        assert!(matches("^\\S+$", "abc"));
        assert!(!matches("^\\S+$", "a\u{A0}c"));
        assert!(!matches("^\\d+$", "١٢"));
        assert!(matches("^\\w+$", "a_1"));
        assert!(!matches("^\\w+$", "é"));
        assert!(!matches("^.$", "\u{2028}"));
        assert!(matches("^.$", "😀"));
        assert!(matches("[a&&b]", "&"));
        assert!(matches("^[^]$", "\n"));
        assert!(!matches("[]", "a"));
        assert!(matches("^[\\d.-]+$", "1.2-3"));
        assert!(matches("^[A-Za-z_][-A-Za-z0-9._]*$", "a-b.c"));
        assert!(matches("^[^#]*#?$", "x#"));
        assert!(matches("a{2,}", "baab"));
        assert!(matches("\\bcat\\b", "a cat."));
        assert!(matches("^(?<year>\\d{4})-\\d{2}$", "2026-12"));
        assert!(matches("\\u{1F600}", "😀"));
        assert!(matches("^\\/x$", "/x"));
    }

    #[test]
    fn what_regex_cannot_mean_is_run_by_the_backtracking_matcher() {
        for pattern in [
            "(?=a)",
            "(?!a)",
            "(?<=a)b",
            "(a)\\1",
            "(?<a>x)\\k<a>",
            "\\B",
        ] {
            assert!(translate(pattern).is_none(), "{pattern}");
            assert!(
                matches!(compile(pattern), Some(Pattern::Js(_))),
                "{pattern}"
            );
        }
        assert!(matches("^(?=.*\\d)(?=.*[a-z]).{6,}$", "abc123"));
        assert!(!matches("^(?=.*\\d)(?=.*[a-z]).{6,}$", "abcdef"));
        assert!(matches("(?<!\\$)\\b\\d+", "x 42"));
        assert!(!matches("^(?<!\\$)\\d+$", "42x"));
        assert!(matches("^(\\w)\\1$", "aa"));
        assert!(!matches("^(\\w)\\1$", "ab"));
        assert!(matches("^(?<q>[\"'])\\w*\\k<q>$", "'ab'"));
        assert!(!matches("^(?<q>[\"'])\\w*\\k<q>$", "'ab\""));
        assert!(matches("\\Bb", "ab"));
        assert!(!matches("\\Ba", "a"));
    }

    #[test]
    fn what_neither_reads_or_javascript_refuses_is_not_read() {
        for pattern in [
            "(?=a)*", "\\k<a>", "(a)\\2", "\\p{L}", "[", "a{2,1}", "{", "a]", "*", "\\-", "\\a",
            "[\\d-z]", "[z-a]", "\\uD83D", "^*",
        ] {
            assert!(compile(pattern).is_none(), "{pattern}");
        }
    }

    #[test]
    fn what_javascript_compiles_and_regex_cannot_mean_still_compiles() {
        for pattern in [
            "(?=a)b",
            "^(?!x).*$",
            "(?<=a)b",
            "(?<!a)b",
            "(a)\\1",
            "(?<y>a)\\k<y>",
            "\\k<y>(?<y>a)",
            "\\Bx",
            "\\p{L}+",
            "\\P{Lu}",
            "[\\p{N}_]",
            "\\p{General_Category=Letter}",
            "^\\S+$",
        ] {
            assert!(compiles(pattern), "{pattern}");
        }
        for pattern in [
            "(?=a)*",
            "(a)\\2",
            "\\k<z>(?<y>a)",
            "\\p{Nonsense}",
            "\\p{Script=Latin}",
            "[\\p{L}-z]",
            "[",
            "a{2,1}",
            "\\a",
            "\\uD83D",
            "\\p",
            "\\p{L",
        ] {
            assert!(!compiles(pattern), "{pattern}");
        }
    }
}
