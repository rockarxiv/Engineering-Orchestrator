//! Whether WHATWG's URL parser takes a string: `new URL(input)` with no base, as zod's `z.url()`
//! asks it (`URL.canParse` on the trimmed value) — W8 LD-3.
//!
//! The parser's states as the URL Standard writes them, kept to the question asked: nothing is
//! serialised, only where parsing returns failure. A path, a query and a fragment never fail (each
//! is percent-encoded), so what can fail is the scheme, an authority's credentials, host and port,
//! and a `file` URL's host. A host goes through the host parser: an IPv6 literal, a special
//! scheme's domain (percent-decoded, lower-cased, refused for a forbidden domain code point, read
//! as IPv4 where it ends in a number), and a non-special scheme's opaque host.
//!
//! **What is not answered** (`None`): a special scheme's domain that is not ASCII once
//! percent-decoded, or that has an `xn--` label — the Standard's domain-to-ASCII is UTS 46 there,
//! with its mapping table and Punycode, which this does not carry. Every other input is answered.

/// `URL.canParse(input)`: `Some(true)` or `Some(false)`, or `None` where the answer turns on UTS 46.
pub fn can_parse(input: &str) -> Option<bool> {
    // `z.url()` trims as JavaScript does; the parser then strips leading and trailing C0 controls
    // and spaces, and removes every tab and newline.
    let input: String = super::js_trim(input)
        .trim_matches(|c: char| c <= ' ')
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
        .collect();
    let Some((scheme, rest)) = scheme_of(&input) else {
        return Some(false);
    };
    match scheme.as_str() {
        "file" => file(rest),
        "http" | "https" | "ws" | "wss" | "ftp" => {
            // The special authority (ignore) slashes states: any run of `/` and `\` is skipped.
            authority(rest.trim_start_matches(['/', '\\']), true)
        }
        _ => match rest.strip_prefix("//") {
            Some(after) => authority(after, false),
            // A path (opaque or not), a query and a fragment: percent-encoded, never refused.
            None => Some(true),
        },
    }
}

/// The scheme start and scheme states: an ASCII letter, then letters, digits, `+`, `-` and `.`
/// up to a `:`, lower-cased; and what follows the `:`. `None` where there is none (with no base,
/// the no-scheme state fails).
fn scheme_of(input: &str) -> Option<(String, &str)> {
    if !input.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return None;
    }
    let end = input.find(|c: char| !(c.is_ascii_alphanumeric() || "+-.".contains(c)))?;
    input[end..]
        .strip_prefix(':')
        .map(|rest| (input[..end].to_ascii_lowercase(), rest))
}

/// The authority, host and port states, from just after the slashes to the end of the URL.
fn authority(after: &str, special: bool) -> Option<bool> {
    let delimiter = |c: char| c == '/' || c == '?' || c == '#' || (special && c == '\\');
    let end = after.find(delimiter).unwrap_or(after.len());
    let whole = &after[..end];
    // Credentials end at the last `@`; a host must follow them.
    let host_and_port = match whole.rfind('@') {
        Some(at) => {
            let rest = &whole[at + 1..];
            if rest.is_empty() {
                return Some(false);
            }
            rest
        }
        None => whole,
    };
    // The host state: a `:` outside brackets starts the port.
    let mut inside_brackets = false;
    let mut colon = None;
    for (index, c) in host_and_port.char_indices() {
        match c {
            '[' => inside_brackets = true,
            ']' => inside_brackets = false,
            ':' if !inside_brackets => {
                colon = Some(index);
                break;
            }
            _ => {}
        }
    }
    let (host, port) = match colon {
        Some(at) => (&host_and_port[..at], Some(&host_and_port[at + 1..])),
        None => (host_and_port, None),
    };
    if host.is_empty() && (special || port.is_some()) {
        return Some(false);
    }
    if let Some(port) = port
        && !port_parses(port)
    {
        return Some(false);
    }
    if host.is_empty() {
        return Some(true);
    }
    host_parses(host, special)
}

/// The port state: ASCII digits, the number at most 65535; empty is no port.
fn port_parses(port: &str) -> bool {
    if !port.bytes().all(|byte| byte.is_ascii_digit()) {
        return false;
    }
    let significant = port.trim_start_matches('0');
    significant.len() <= 5 && significant.parse::<u32>().unwrap_or(0) <= 65_535
}

/// A `file` URL: a host after two slashes (empty, a Windows drive letter, or a special host),
/// otherwise a path.
fn file(rest: &str) -> Option<bool> {
    let slashes = |c: char| c == '/' || c == '\\';
    let mut chars = rest.chars();
    if !(chars.next().is_some_and(slashes) && chars.next().is_some_and(slashes)) {
        return Some(true);
    }
    let after = &rest[2..];
    let end = after
        .find(|c: char| slashes(c) || c == '?' || c == '#')
        .unwrap_or(after.len());
    let host = &after[..end];
    let drive = {
        let mut letters = host.chars();
        host.len() == 2
            && letters.next().is_some_and(|c| c.is_ascii_alphabetic())
            && letters.next().is_some_and(|c| c == ':' || c == '|')
    };
    if host.is_empty() || drive {
        return Some(true);
    }
    host_parses(host, true)
}

/// Forbidden host code points: refused in any host.
fn forbidden_host(c: char) -> bool {
    matches!(
        c,
        '\0' | '\t'
            | '\n'
            | '\r'
            | ' '
            | '#'
            | '/'
            | ':'
            | '<'
            | '>'
            | '?'
            | '@'
            | '['
            | '\\'
            | ']'
            | '^'
            | '|'
    )
}

/// Forbidden domain code points: the host's, C0 controls, `%` and DEL.
fn forbidden_domain(c: char) -> bool {
    forbidden_host(c) || c <= '\u{1f}' || c == '%' || c == '\u{7f}'
}

/// The host parser.
fn host_parses(input: &str, special: bool) -> Option<bool> {
    if let Some(inside) = input.strip_prefix('[') {
        return Some(inside.strip_suffix(']').is_some_and(ipv6_parses));
    }
    if !special {
        // The opaque-host parser: refused only for a forbidden host code point.
        return Some(!input.chars().any(forbidden_host));
    }
    // `UTF-8 decode without BOM` of the percent-decoded input.
    let decoded = percent_decode(input);
    if !decoded.is_ascii() {
        return None;
    }
    let domain = String::from_utf8(decoded).ok()?;
    // Domain to ASCII with `beStrict` false: an ASCII domain with no `xn--` label is lower-cased.
    if domain
        .split('.')
        .any(|label| label.len() >= 4 && label[..4].eq_ignore_ascii_case("xn--"))
    {
        return None;
    }
    let ascii = domain.to_ascii_lowercase();
    if ascii.is_empty() || ascii.chars().any(forbidden_domain) {
        return Some(false);
    }
    if ends_in_a_number(&ascii) {
        return Some(ipv4_parses(&ascii));
    }
    Some(true)
}

/// Percent-decoding: `%` and two hex digits as the byte they name; anything else as it is.
fn percent_decode(input: &str) -> Vec<u8> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let hex = |at: usize| bytes.get(at).and_then(|byte| (*byte as char).to_digit(16));
        if bytes[index] == b'%'
            && let (Some(high), Some(low)) = (hex(index + 1), hex(index + 2))
        {
            #[allow(clippy::cast_possible_truncation)]
            out.push((high * 16 + low) as u8);
            index += 3;
            continue;
        }
        out.push(bytes[index]);
        index += 1;
    }
    out
}

/// The ends-in-a-number checker.
fn ends_in_a_number(domain: &str) -> bool {
    let mut parts: Vec<&str> = domain.split('.').collect();
    if parts.last().is_some_and(|last| last.is_empty()) {
        if parts.len() == 1 {
            return false;
        }
        parts.pop();
    }
    let last = parts.last().copied().unwrap_or("");
    (!last.is_empty() && last.bytes().all(|byte| byte.is_ascii_digit()))
        || ipv4_number(last).is_some()
}

/// The IPv4 number parser: decimal, `0x` hexadecimal (nothing after it is zero), or octal after a
/// leading `0`. Saturates: a number too large for any part is refused by the caller all the same.
fn ipv4_number(input: &str) -> Option<u64> {
    if input.is_empty() {
        return None;
    }
    let (digits, radix) = if input.len() >= 2 && input[..2].eq_ignore_ascii_case("0x") {
        (&input[2..], 16)
    } else if input.len() >= 2 && input.starts_with('0') {
        (&input[1..], 8)
    } else {
        (input, 10)
    };
    let mut value: u64 = 0;
    for c in digits.chars() {
        let digit = c.to_digit(radix)?;
        value = value
            .saturating_mul(u64::from(radix))
            .saturating_add(u64::from(digit));
    }
    Some(value)
}

/// The IPv4 parser.
fn ipv4_parses(input: &str) -> bool {
    let mut parts: Vec<&str> = input.split('.').collect();
    if parts.last().is_some_and(|last| last.is_empty()) && parts.len() > 1 {
        parts.pop();
    }
    if parts.len() > 4 {
        return false;
    }
    let Some(numbers) = parts
        .iter()
        .map(|part| ipv4_number(part))
        .collect::<Option<Vec<u64>>>()
    else {
        return false;
    };
    let (last, rest) = numbers.split_last().expect("one part at least");
    if rest.iter().any(|number| *number > 255) {
        return false;
    }
    #[allow(clippy::cast_possible_truncation)]
    let limit = 256_u64.pow(5 - numbers.len() as u32);
    *last < limit
}

/// The IPv6 parser, over what is inside the brackets.
fn ipv6_parses(input: &str) -> bool {
    let chars: Vec<char> = input.chars().collect();
    let mut pieces = 0_usize;
    let mut compress = false;
    let mut pointer = 0;
    if chars.first() == Some(&':') {
        if chars.get(1) != Some(&':') {
            return false;
        }
        pointer = 2;
        pieces = 1;
        compress = true;
    }
    while pointer < chars.len() {
        if pieces == 8 {
            return false;
        }
        if chars[pointer] == ':' {
            if compress {
                return false;
            }
            pointer += 1;
            pieces += 1;
            compress = true;
            continue;
        }
        let mut length = 0;
        while length < 4 && chars.get(pointer).is_some_and(char::is_ascii_hexdigit) {
            pointer += 1;
            length += 1;
        }
        if chars.get(pointer) == Some(&'.') {
            if length == 0 {
                return false;
            }
            pointer -= length;
            if pieces > 6 {
                return false;
            }
            // An IPv4 address in the last two pieces.
            let mut numbers_seen = 0;
            while pointer < chars.len() {
                if numbers_seen > 0 {
                    if chars[pointer] == '.' && numbers_seen < 4 {
                        pointer += 1;
                    } else {
                        return false;
                    }
                }
                if !chars.get(pointer).is_some_and(char::is_ascii_digit) {
                    return false;
                }
                let mut value: Option<u32> = None;
                while let Some(digit) = chars.get(pointer).and_then(|c| c.to_digit(10)) {
                    value = match value {
                        None => Some(digit),
                        Some(0) => return false,
                        Some(held) => Some(held * 10 + digit),
                    };
                    if value.is_some_and(|value| value > 255) {
                        return false;
                    }
                    pointer += 1;
                }
                numbers_seen += 1;
                if numbers_seen == 2 || numbers_seen == 4 {
                    pieces += 1;
                }
            }
            if numbers_seen != 4 {
                return false;
            }
            break;
        }
        if chars.get(pointer) == Some(&':') {
            pointer += 1;
            if pointer >= chars.len() {
                return false;
            }
        } else if pointer < chars.len() {
            return false;
        }
        pieces += 1;
    }
    compress || pieces == 8
}

#[cfg(test)]
mod tests {
    use super::can_parse;

    #[test]
    fn reads_urls_as_the_url_standard_does() {
        for (url, parses) in [
            ("https://mcp.example.com/sse", Some(true)),
            ("http:example.com", Some(true)),
            ("http:///example.com", Some(true)),
            ("http://user:pass@example.com", Some(true)),
            ("http://user@", Some(false)),
            ("http://[::1]:8080/", Some(true)),
            ("http://[::1", Some(false)),
            ("http://[1:2:3:4:5:6:7:8:9]", Some(false)),
            ("http://[::ffff:1.2.3.4]", Some(true)),
            ("http://1.2.3", Some(true)),
            ("http://0x7f.1", Some(true)),
            ("http://256.1.1.1", Some(false)),
            ("http://1.2.3.4.5", Some(false)),
            ("http://09.1.1.1", Some(false)),
            ("http://a.0x", Some(false)),
            ("http://exa mple.com", Some(false)),
            ("http://ex%61mple.com", Some(true)),
            ("http://ex%2fample.com", Some(false)),
            ("http://exa\tmple.com", Some(true)),
            ("http://bücher.example", None),
            ("http://xn--bcher-kva.example", None),
            ("file:///tmp/x", Some(true)),
            ("file://c:/x", Some(true)),
            ("file://user@host/x", Some(false)),
            ("foo://host", Some(true)),
            ("foo://", Some(true)),
            ("foo://:80", Some(false)),
            ("foo://a b", Some(false)),
            ("foo://[x]", Some(false)),
            ("mailto:a@b", Some(true)),
            ("example.com", Some(false)),
            ("1http://x", Some(false)),
            ("https://example.com:65536", Some(false)),
        ] {
            assert_eq!(can_parse(url), parses, "{url:?}");
        }
    }
}
