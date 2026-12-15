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
//! A special scheme's domain goes through the Standard's domain-to-ASCII, which is UTS 46's
//! ToASCII with its mapping table and Punycode: the `idna` crate's `domain_to_ascii_cow` with
//! `AsciiDenyList::URL` is that algorithm as the Standard calls it (W8 LF-4).

/// `URL.canParse(input)`.
pub fn can_parse(input: &str) -> bool {
    // `z.url()` trims as JavaScript does; the parser then strips leading and trailing C0 controls
    // and spaces, and removes every tab and newline.
    let input: String = super::js_trim(input)
        .trim_matches(|c: char| c <= ' ')
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
        .collect();
    let Some((scheme, rest)) = scheme_of(&input) else {
        return false;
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
            None => true,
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
fn authority(after: &str, special: bool) -> bool {
    let delimiter = |c: char| c == '/' || c == '?' || c == '#' || (special && c == '\\');
    let end = after.find(delimiter).unwrap_or(after.len());
    let whole = &after[..end];
    // Credentials end at the last `@`; a host must follow them.
    let host_and_port = match whole.rfind('@') {
        Some(at) => {
            let rest = &whole[at + 1..];
            if rest.is_empty() {
                return false;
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
        return false;
    }
    if let Some(port) = port
        && !port_parses(port)
    {
        return false;
    }
    if host.is_empty() {
        return true;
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
fn file(rest: &str) -> bool {
    let slashes = |c: char| c == '/' || c == '\\';
    let mut chars = rest.chars();
    if !(chars.next().is_some_and(slashes) && chars.next().is_some_and(slashes)) {
        return true;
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
        return true;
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
fn host_parses(input: &str, special: bool) -> bool {
    if let Some(inside) = input.strip_prefix('[') {
        return inside.strip_suffix(']').is_some_and(ipv6_parses);
    }
    if !special {
        // The opaque-host parser: refused only for a forbidden host code point.
        return !input.chars().any(forbidden_host);
    }
    special_hostname(input).is_some()
}

/// A special scheme's host as the host parser serialises it (`new URL("http://" +
/// input).hostname` for an input with no delimiter in it): the domain in ASCII, or the IPv4
/// address it ends in as four decimal numbers. `None` where the host parser fails.
pub fn special_hostname(input: &str) -> Option<String> {
    // `UTF-8 decode without BOM` of the percent-decoded input, then domain to ASCII with
    // `beStrict` false: UTS 46's ToASCII (no hyphen or STD3 checks, Bidi and joiners checked,
    // nontransitional) and the forbidden domain code points, which `AsciiDenyList::URL` is.
    let ascii = domain_to_ascii(&percent_decode(input))?;
    if ascii.is_empty() || ascii.chars().any(forbidden_domain) {
        return None;
    }
    if ends_in_a_number(&ascii) {
        return ipv4_address(&ascii).map(|address| {
            let octets = address.to_be_bytes();
            format!("{}.{}.{}.{}", octets[0], octets[1], octets[2], octets[3])
        });
    }
    Some(ascii)
}

/// Domain to ASCII, as Node's URL (ada) answers it. That differs from the `idna` crate in one
/// place: an `xn--` label whose Punycode decodes to nothing but ASCII (`xn--abc-`, which is
/// `abc`). A later UTS 46 refuses that label; ada checks the decoded label as any other and keeps
/// the label as written. So where the crate refuses, each such label is read as what it decodes
/// to, and on success written back as it came, lower-cased.
///
/// That is the ada in Node 22, the release EO bundles. The ada in Node 24 takes any all-ASCII
/// `xn--` label undecoded, and refuses `xn--abc-。bücher.de`; the recording leaves those hosts out
/// (ported.urlParses.test.ts says why), so the cases below hold the core to Node 22 on them.
fn domain_to_ascii(domain: &[u8]) -> Option<String> {
    if let Ok(ascii) = idna::domain_to_ascii_cow(domain, idna::AsciiDenyList::URL) {
        return Some(ascii.into_owned());
    }
    let domain = std::str::from_utf8(domain).ok()?;
    // UTS 46 maps each of these to a full stop, so they part labels as `.` does.
    let labels: Vec<&str> = domain
        .split(['.', '\u{3002}', '\u{ff0e}', '\u{ff61}'])
        .collect();
    let mut kept = Vec::new();
    let read: Vec<String> = labels
        .iter()
        .enumerate()
        .map(|(at, label)| {
            let decoded = label
                .get(..4)
                .filter(|prefix| prefix.eq_ignore_ascii_case("xn--"))
                .and_then(|_| idna::punycode::decode_to_string(&label[4..]))
                .filter(|decoded| !decoded.is_empty() && decoded.is_ascii());
            if let Some(decoded) = decoded {
                kept.push(at);
                decoded
            } else {
                (*label).to_owned()
            }
        })
        .collect();
    if kept.is_empty() {
        return None;
    }
    let joined = read.join(".");
    let ascii = idna::domain_to_ascii_cow(joined.as_bytes(), idna::AsciiDenyList::URL).ok()?;
    let mut out: Vec<String> = ascii.split('.').map(str::to_owned).collect();
    if out.len() != labels.len() {
        return None;
    }
    for at in kept {
        out[at] = labels[at].to_ascii_lowercase();
    }
    Some(out.join("."))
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

/// The IPv4 parser: the address, or `None` where it fails.
fn ipv4_address(input: &str) -> Option<u32> {
    let mut parts: Vec<&str> = input.split('.').collect();
    if parts.last().is_some_and(|last| last.is_empty()) && parts.len() > 1 {
        parts.pop();
    }
    if parts.len() > 4 {
        return None;
    }
    let numbers = parts
        .iter()
        .map(|part| ipv4_number(part))
        .collect::<Option<Vec<u64>>>()?;
    let (last, rest) = numbers.split_last().expect("one part at least");
    if rest.iter().any(|number| *number > 255) {
        return None;
    }
    #[allow(clippy::cast_possible_truncation)]
    let limit = 256_u64.pow(5 - numbers.len() as u32);
    if *last >= limit {
        return None;
    }
    let mut address = *last;
    for (at, number) in rest.iter().enumerate() {
        #[allow(clippy::cast_possible_truncation)]
        let shift = 8 * (3 - at as u32);
        address += number << shift;
    }
    u32::try_from(address).ok()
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
            ("https://mcp.example.com/sse", true),
            ("http:example.com", true),
            ("http:///example.com", true),
            ("http://user:pass@example.com", true),
            ("http://user@", false),
            ("http://[::1]:8080/", true),
            ("http://[::1", false),
            ("http://[1:2:3:4:5:6:7:8:9]", false),
            ("http://[::ffff:1.2.3.4]", true),
            ("http://1.2.3", true),
            ("http://0x7f.1", true),
            ("http://256.1.1.1", false),
            ("http://1.2.3.4.5", false),
            ("http://09.1.1.1", false),
            ("http://a.0x", false),
            ("http://exa mple.com", false),
            ("http://ex%61mple.com", true),
            ("http://ex%2fample.com", false),
            ("http://exa\tmple.com", true),
            ("http://bücher.example", true),
            ("http://xn--bcher-kva.example", true),
            ("http://xn--zz.example", false),
            ("http://xn--abc-.com", true),
            ("http://XN--ABC-.com", true),
            ("http://xn--abc-\u{3002}b\u{fc}cher.de", true),
            ("http://xn--1-.com", true),
            ("http://xn---.com", false),
            ("http://xn--a.b-.com", false),
            ("http://xn--a.com", false),
            ("http://xn--.com", false),
            ("http://xn--1ug.com", false),
            ("http://a\u{200d}b.com", false),
            ("file:///tmp/x", true),
            ("file://c:/x", true),
            ("file://user@host/x", false),
            ("foo://host", true),
            ("foo://", true),
            ("foo://:80", false),
            ("foo://a b", false),
            ("foo://[x]", false),
            ("mailto:a@b", true),
            ("example.com", false),
            ("1http://x", false),
            ("https://example.com:65536", false),
        ] {
            assert_eq!(can_parse(url), parses, "{url:?}");
        }
    }
}
