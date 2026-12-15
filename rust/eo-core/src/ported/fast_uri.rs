//! `fast-uri@3.1.9`, ajv's `uriResolver`, as ajv calls it: `parse` and `serialize` with no
//! options (`getFullPath`, `_getFullPath`) and `resolve(base, reference)` (`resolveUrl`).
//!
//! The port follows the JavaScript line by line, quirks included: the scheme handlers (`http`,
//! `https`, `ws`, `wss`, `urn`, `urn:uuid`), IPv6 hosts compressed, percent-encoding normalised
//! (unreserved characters decoded, hex upper-cased), dot segments removed, a host a domain
//! scheme names read through WHATWG's host parser (`new URL("http://" + host).hostname`,
//! [`url_parse::special_hostname`]), and a fragment that stops at U+2028 or U+2029 (the parsing
//! expression's `.`). What `fast-uri` throws comes back as `Err` with the message JavaScript
//! carries. Strings are read by character: every index the JavaScript compares against a length
//! either lands on ASCII or leads to the same answer it would in UTF-16 code units.
//!
//! `apps/desktop/src/main/shell/ported.fastUri.test.ts` records `fast-uri` on a few thousand
//! URIs and pairs; apps/shell's `tests/ported/fast_uri.rs` replays them.

use super::agents_writes::js_number_text;
use super::url_parse;

/// `parsed.port`: `parseInt` of the digits, or the digits as written where that is `NaN` (the
/// empty string).
#[derive(Debug, Clone, PartialEq)]
enum Port {
    Number(f64),
    Text(String),
}

/// A URI's components, each `undefined` as `None`.
#[derive(Debug, Clone, Default)]
struct Components {
    scheme: Option<String>,
    userinfo: Option<String>,
    host: Option<String>,
    port: Option<Port>,
    path: Option<String>,
    query: Option<String>,
    fragment: Option<String>,
    nid: Option<String>,
    nss: Option<String>,
    uuid: Option<String>,
    resource_name: Option<String>,
    secure: Option<bool>,
    error: Option<String>,
}

impl Components {
    /// `parsed.error = parsed.error || message`.
    fn fail(&mut self, message: &str) {
        if self.error.as_deref().is_none_or(str::is_empty) {
            self.error = Some(message.to_owned());
        }
    }

    fn has_authority(&self) -> bool {
        self.userinfo.is_some() || self.host.is_some() || self.port.is_some()
    }
}

/// `SCHEMES`.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Handler {
    Http,
    Https,
    Ws,
    Wss,
    Urn,
    UrnUuid,
}

impl Handler {
    /// `getSchemeHandler`: the scheme as written, then lower-cased.
    fn of(scheme: Option<&str>) -> Option<Self> {
        let scheme = scheme.filter(|scheme| !scheme.is_empty())?;
        let named = |name: &str| match name {
            "http" => Some(Self::Http),
            "https" => Some(Self::Https),
            "ws" => Some(Self::Ws),
            "wss" => Some(Self::Wss),
            "urn" => Some(Self::Urn),
            "urn:uuid" => Some(Self::UrnUuid),
            _ => None,
        };
        named(scheme).or_else(|| named(&scheme.to_lowercase()))
    }

    fn domain_host(self) -> bool {
        matches!(self, Self::Http | Self::Https | Self::Ws | Self::Wss)
    }

    fn skip_normalize(self) -> bool {
        matches!(self, Self::Urn | Self::UrnUuid)
    }
}

/// The options ajv's calls carry: none, or `resolve`'s `{ scheme: "null" }` (no handler) and
/// the `skipEscape` it serialises with.
#[derive(Debug, Clone, Copy, Default)]
struct Options {
    null_scheme: bool,
    skip_escape: bool,
}

impl Options {
    fn handler(self, scheme: Option<&str>) -> Option<Handler> {
        if self.null_scheme {
            None
        } else {
            Handler::of(scheme)
        }
    }
}

const MALFORMED_SCHEME: &str = "URI scheme is malformed.";
const MALFORMED_HOST: &str = "URI host is malformed.";

/// `VALID_SCHEME`.
fn valid_scheme(scheme: &str) -> bool {
    let mut chars = scheme.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
}

/// `isIPv4`: four decimal octets, no leading zeros.
fn is_ipv4(host: &str) -> bool {
    let parts: Vec<&str> = host.split('.').collect();
    parts.len() == 4
        && parts.iter().all(|part| {
            !part.is_empty()
                && part.len() <= 3
                && part.bytes().all(|b| b.is_ascii_digit())
                && (part.len() == 1 || !part.starts_with('0'))
                && part.parse::<u16>().is_ok_and(|n| n <= 255)
        })
}

fn is_hex_pair(chars: &[char]) -> bool {
    chars.len() == 2 && chars.iter().all(char::is_ascii_hexdigit)
}

/// `isUnreserved`, of a character decoded from one percent-encoded byte.
fn is_unreserved(c: char) -> bool {
    c.is_ascii_alphanumeric() || "-._~".contains(c)
}

fn is_path_character(c: char) -> bool {
    c.is_ascii_alphanumeric() || "-._~!$&'()*+,;=:@/".contains(c)
}

fn is_query_fragment_character(c: char) -> bool {
    is_path_character(c) || c == '?'
}

fn is_userinfo_character(c: char) -> bool {
    c.is_ascii_alphanumeric() || "-._~!$&'()*+,;=:".contains(c)
}

fn is_escape_safe(c: char) -> bool {
    c.is_ascii_alphanumeric() || "*+-./@_".contains(c)
}

/// `BYTE_HEX` and `percentEncodeNonAscii`: a character as its UTF-8 bytes, percent-encoded.
fn encode_char(c: char, out: &mut String) {
    let mut bytes = [0; 4];
    for byte in c.encode_utf8(&mut bytes).bytes() {
        out.push_str(&format!("%{byte:02X}"));
    }
}

/// The `%XX` at `chars[i]`, if `i + 2` is inside the string and the two are hex.
fn hex_at(chars: &[char], i: usize) -> Option<u8> {
    if chars[i] != '%' || i + 2 >= chars.len() {
        return None;
    }
    let pair = &chars[i + 1..i + 3];
    if !is_hex_pair(pair) {
        return None;
    }
    let text: String = pair.iter().collect();
    u8::from_str_radix(&text, 16).ok()
}

/// `normalizePercentEncoding`: each `%XX` upper-cased, and decoded where `decode_unreserved`
/// and it is unreserved.
fn normalize_percent_encoding(input: &str, decode_unreserved: bool) -> String {
    if !input.contains('%') {
        return input.to_owned();
    }
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        if let Some(byte) = hex_at(&chars, i) {
            let decoded = char::from(byte);
            if decode_unreserved && is_unreserved(decoded) {
                out.push(decoded);
            } else {
                out.push_str(&format!("%{byte:02X}"));
            }
            i += 3;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// The loop `normalizePathEncoding`, `normalizeQueryFragmentEncoding`, `serializePathEncoding`
/// and `encodeComponent` share: a `%XX` kept (decoded where `decode` says), an allowed
/// character kept, and any other written as its bytes (an ASCII one kept where `keep_ascii`).
fn encode_with(
    input: &str,
    decode: impl Fn(char) -> bool,
    allowed: impl Fn(char) -> bool,
    keep_ascii: impl Fn(char) -> bool,
) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        if let Some(byte) = hex_at(&chars, i) {
            let decoded = char::from(byte);
            if decode(decoded) {
                out.push(decoded);
            } else {
                out.push_str(&format!("%{byte:02X}"));
            }
            i += 3;
            continue;
        }
        let c = chars[i];
        if allowed(c) || (c.is_ascii() && keep_ascii(c)) {
            out.push(c);
        } else {
            encode_char(c, &mut out);
        }
        i += 1;
    }
    out
}

fn normalize_path_encoding(input: &str) -> String {
    encode_with(
        input,
        |c| c != '.' && is_unreserved(c),
        is_path_character,
        is_escape_safe,
    )
}

fn normalize_query_fragment_encoding(input: &str) -> String {
    encode_with(
        input,
        is_unreserved,
        is_query_fragment_character,
        is_escape_safe,
    )
}

/// `serializePathEncoding`: in a path with no scheme, a `:` before the first `/` is escaped.
fn serialize_path_encoding(input: &str, path_no_scheme: bool) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut first_segment = path_no_scheme && chars.first() != Some(&'/');
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        if let Some(byte) = hex_at(&chars, i) {
            out.push_str(&format!("%{byte:02X}"));
            i += 3;
            continue;
        }
        let c = chars[i];
        if c == '/' {
            first_segment = false;
        }
        if is_path_character(c) && (c != ':' || !first_segment) {
            out.push(c);
        } else {
            encode_char(c, &mut out);
        }
        i += 1;
    }
    out
}

fn encode_query(input: &str) -> String {
    encode_with(input, |_| false, is_query_fragment_character, |_| false)
}

fn encode_userinfo(input: &str) -> String {
    encode_with(input, |_| false, is_userinfo_character, |_| false)
}

/// `reescapeHostDelimiters`.
fn reescape_host_delimiters(host: &str, ip: bool) -> String {
    let mut out = String::new();
    for c in host.chars() {
        match c {
            '@' => out.push_str("%40"),
            '/' => out.push_str("%2F"),
            '?' => out.push_str("%3F"),
            '#' => out.push_str("%23"),
            ':' if !ip => out.push_str("%3A"),
            _ => out.push(c),
        }
    }
    out
}

/// What `normalizeIPv6` answers.
#[derive(Debug, Default)]
struct Ipv6 {
    host: String,
    escaped_host: Option<String>,
    is_ipv6: bool,
    is_future: bool,
    error: bool,
}

fn is_hextet(part: &str) -> bool {
    (1..=4).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_hexdigit())
}

/// `isIPvFuture`.
fn is_ipv_future(input: &str) -> bool {
    let mut chars = input.chars();
    if !matches!(chars.next(), Some('v' | 'V')) {
        return false;
    }
    let rest: String = chars.collect();
    let Some((version, address)) = rest.split_once('.') else {
        return false;
    };
    !version.is_empty()
        && version.bytes().all(|b| b.is_ascii_hexdigit())
        && !address.is_empty()
        && address
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-._~!$&'()*+,;=:".contains(c))
}

/// `isZoneIdentifier`.
fn is_zone_identifier(zone: &str) -> bool {
    let chars: Vec<char> = zone.chars().collect();
    if chars.is_empty() {
        return false;
    }
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_ascii_alphanumeric() || "-._~".contains(c) {
            i += 1;
            continue;
        }
        if c == '%' && i + 2 < chars.len() && is_hex_pair(&chars[i + 1..i + 3]) {
            i += 3;
            continue;
        }
        return false;
    }
    true
}

/// `compressIPv6ZeroRun`.
fn compress_zero_run(hextets: &[String]) -> String {
    let (mut best_start, mut best_length) = (0, 0);
    let (mut run_start, mut run_length) = (None, 0);
    for (i, hextet) in hextets.iter().enumerate() {
        if hextet == "0" {
            let start = *run_start.get_or_insert(i);
            run_length += 1;
            if run_length > best_length {
                best_length = run_length;
                best_start = start;
            }
        } else {
            run_start = None;
            run_length = 0;
        }
    }
    if best_length < 2 {
        return hextets.join(":");
    }
    format!(
        "{}::{}",
        hextets[..best_start].join(":"),
        hextets[best_start + best_length..].join(":")
    )
}

/// `normalizeIPv6Address`.
fn normalize_ipv6_address(input: &str) -> Option<String> {
    let compression = input.find("::");
    if let Some(at) = compression
        && input[at + 1..].contains("::")
    {
        return None;
    }
    let split = |text: &str| -> Vec<String> { text.split(':').map(str::to_owned).collect() };
    let (mut left, mut right) = match compression {
        None => (split(input), Vec::new()),
        Some(at) => (split(&input[..at]), split(&input[at + 2..])),
    };
    if compression.is_some() {
        if left.len() == 1 && left[0].is_empty() {
            left.clear();
        }
        if right.len() == 1 && right[0].is_empty() {
            right.clear();
        }
    }
    let left_length = left.len();
    let right_empty = right.is_empty();
    let mut parts: Vec<String> = left.into_iter().chain(right).collect();
    let mut count = 0;
    let last = parts.len().saturating_sub(1);
    for (i, part) in parts.iter_mut().enumerate() {
        if part.is_empty() {
            return None;
        }
        if part.contains('.') {
            if i != last || (compression.is_some() && right_empty) || !is_ipv4(part) {
                return None;
            }
            count += 2;
            continue;
        }
        if !is_hextet(part) {
            return None;
        }
        *part = format!("{:x}", u32::from_str_radix(part, 16).ok()?);
        count += 1;
    }
    if compression.is_none() {
        if count != 8 {
            return None;
        }
        return Some(compress_zero_run(&parts));
    }
    if count >= 8 {
        return None;
    }
    let mut expanded: Vec<String> = parts[..left_length].to_vec();
    for _ in count..8 {
        expanded.push("0".to_owned());
    }
    expanded.extend(parts[left_length..].iter().cloned());
    Some(compress_zero_run(&expanded))
}

/// `normalizeIPv6`.
fn normalize_ipv6(host: &str) -> Ipv6 {
    let bracketed = host.starts_with('[') && host.ends_with(']') && !host.is_empty();
    let has_bracket = host.starts_with('[') || host.ends_with(']');
    let unchanged = |error: bool| Ipv6 {
        host: host.to_owned(),
        error,
        ..Ipv6::default()
    };
    if has_bracket && !bracketed {
        return unchanged(true);
    }
    // `host.slice(1, -1)`: for a lone `[` or `]` that is the empty string.
    let mut input = if bracketed {
        let chars: Vec<char> = host.chars().collect();
        if chars.len() >= 2 {
            chars[1..chars.len() - 1].iter().collect::<String>()
        } else {
            String::new()
        }
    } else {
        host.to_owned()
    };
    if bracketed && is_ipv_future(&input) {
        let lower = input.to_lowercase();
        return Ipv6 {
            host: format!("[{lower}]"),
            escaped_host: Some(lower),
            is_future: true,
            ..Ipv6::default()
        };
    }
    if input.matches(':').count() < 2 {
        return unchanged(bracketed);
    }
    let mut zone = String::new();
    if let Some(at) = input.find('%') {
        let separator = if input[at..]
            .chars()
            .take(3)
            .collect::<String>()
            .to_lowercase()
            == "%25"
        {
            3
        } else {
            1
        };
        zone = input[at..].chars().skip(separator).collect();
        if !is_zone_identifier(&zone) {
            return unchanged(true);
        }
        input.truncate(at);
    }
    let Some(address) = normalize_ipv6_address(&input) else {
        return unchanged(true);
    };
    let (plain, escaped) = if zone.is_empty() {
        (address.clone(), address)
    } else {
        (format!("{address}%{zone}"), format!("{address}%25{zone}"))
    };
    Ipv6 {
        host: plain,
        escaped_host: Some(escaped),
        is_ipv6: true,
        ..Ipv6::default()
    }
}

/// `removeDotSegments`.
fn remove_dot_segments(path: &str) -> String {
    let chars: Vec<char> = path.chars().collect();
    let mut output: Vec<String> = Vec::new();
    let mut start = 0;
    loop {
        let input = &chars[start..];
        let at = |i: usize| input.get(i).copied();
        match input.len() {
            0 => break,
            1 => {
                if input[0] != '.' {
                    output.push(input.iter().collect());
                }
                break;
            }
            2 => {
                if input[0] == '.' {
                    if input[1] == '.' {
                        break;
                    } else if input[1] == '/' {
                        start += 2;
                        continue;
                    }
                } else if input[0] == '/' && (input[1] == '.' || input[1] == '/') {
                    output.push("/".to_owned());
                    break;
                }
            }
            3 if input == ['/', '.', '.'] => {
                output.pop();
                output.push("/".to_owned());
                break;
            }
            _ => {}
        }
        if at(0) == Some('.') {
            if at(1) == Some('.') {
                if at(2) == Some('/') {
                    start += 3;
                    continue;
                }
            } else if at(1) == Some('/') {
                start += 2;
                continue;
            }
        } else if at(0) == Some('/') && at(1) == Some('.') {
            if at(2) == Some('/') {
                start += 2;
                continue;
            } else if at(2) == Some('.') && at(3) == Some('/') {
                start += 3;
                output.pop();
                continue;
            }
        }
        match input[1..].iter().position(|c| *c == '/') {
            None => {
                output.push(input.iter().collect());
                break;
            }
            Some(found) => {
                output.push(input[..=found].iter().collect());
                start += found + 1;
            }
        }
    }
    output.concat()
}

/// `removeDotSegmentsRelative`.
fn remove_dot_segments_relative(path: &str) -> String {
    if path.is_empty() || path.starts_with('/') {
        return remove_dot_segments(path);
    }
    let segments: Vec<&str> = path.split('/').collect();
    let last = segments.len() - 1;
    let mut output: Vec<&str> = Vec::new();
    let mut trailing_directory = false;
    for (i, segment) in segments.iter().enumerate() {
        if *segment == "." || *segment == ".." {
            if *segment == ".." {
                if output.last().is_some_and(|last| *last != "..") {
                    output.pop();
                } else {
                    output.push("..");
                }
            }
            trailing_directory = i == last;
        } else {
            output.push(segment);
        }
    }
    if trailing_directory && output.last() != Some(&"..") {
        output.push("");
    }
    if output
        .first()
        .is_none_or(|first| first.is_empty() || first.contains(':'))
    {
        output.insert(0, ".");
    }
    output.join("/")
}

/// `isIPLiteral`.
fn is_ip_literal(host: &str) -> bool {
    host.starts_with('[') && host.ends_with(']')
}

/// `hasMalformedPercentEncoding`.
fn malformed_percent(component: Option<&str>) -> bool {
    let Some(component) = component else {
        return false;
    };
    let chars: Vec<char> = component.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '%' {
            if i + 2 >= chars.len() || !is_hex_pair(&chars[i + 1..i + 3]) {
                return true;
            }
            i += 3;
        } else {
            i += 1;
        }
    }
    false
}

/// `FORBIDDEN_DOMAIN_HOST_CHARACTER`.
fn forbidden_domain_host(c: char) -> bool {
    c <= ' ' || c == '\x7f' || "\"#/:<>?@[\\]^`{|}".contains(c)
}

/// `nonSimpleDomain`.
fn non_simple_domain(host: &str) -> bool {
    host.chars()
        .any(|c| !(c.is_ascii_lowercase() || "!\"$&'()*+,-.;=_`{}~".contains(c)))
}

/// `hasForbiddenDomainHost`.
fn has_forbidden_domain_host(parsed: &Components, handler: Option<Handler>, ip: bool) -> bool {
    parsed.host.as_deref().is_some_and(|host| {
        !host.is_empty()
            && !ip
            && !is_ip_literal(host)
            && handler.is_some_and(Handler::domain_host)
            && host.chars().any(forbidden_domain_host)
    })
}

/// `canonicalizeHost`: whether the host is malformed, a non-simple domain read as WHATWG's
/// host parser reads it.
fn canonicalize_host(parsed: &mut Components, handler: Option<Handler>, ip: bool) -> bool {
    if has_forbidden_domain_host(parsed, handler, ip) {
        parsed.fail(MALFORMED_HOST);
        return true;
    }
    let Some(host) = parsed.host.clone() else {
        return false;
    };
    if !host.is_empty()
        && !is_ip_literal(&host)
        && handler.is_some_and(Handler::domain_host)
        && !ip
        && non_simple_domain(&host)
    {
        match url_parse::special_hostname(&host) {
            Some(hostname) => parsed.host = Some(hostname),
            None => {
                parsed.fail(
                    "Host's domain name can not be converted to ASCII: TypeError: Invalid URL",
                );
                return true;
            }
        }
    }
    false
}

/// The parsing expression's pieces, as `uri.match(URI_PARSE)` gives them.
struct Matches {
    scheme: Option<String>,
    authority: Option<String>,
    userinfo: Option<String>,
    host: Option<String>,
    port: Option<String>,
    path: String,
    query: Option<String>,
    fragment: Option<String>,
}

/// `(?:([^#/:?]+):)?`: the scheme's length, where one leads.
fn scheme_length(chars: &[char]) -> Option<usize> {
    let run = chars.iter().take_while(|c| !"#/:?".contains(**c)).count();
    (run > 0 && chars.get(run) == Some(&':')).then_some(run)
}

fn run(chars: &[char], from: usize, stop: &str) -> usize {
    chars[from..]
        .iter()
        .take_while(|c| !stop.contains(**c))
        .count()
}

fn text(chars: &[char]) -> String {
    chars.iter().collect()
}

/// `URI_PARSE`, which matches every string.
fn matches(chars: &[char]) -> Matches {
    let mut at = 0;
    let scheme = scheme_length(chars).map(|length| {
        at = length + 1;
        text(&chars[..length])
    });
    let (mut authority, mut userinfo, mut host, mut port) = (None, None, None, None);
    if chars[at..].starts_with(&['/', '/']) {
        let begin = at + 2;
        let mut p = begin;
        let users = run(chars, p, "#/?@");
        if chars.get(p + users) == Some(&'@') {
            userinfo = Some(text(&chars[p..p + users]));
            p += users + 1;
        }
        let literal = (chars.get(p) == Some(&'[')).then(|| run(chars, p + 1, "#/?]"));
        match literal {
            Some(inside) if inside > 0 && chars.get(p + 1 + inside) == Some(&']') => {
                host = Some(text(&chars[p..p + inside + 2]));
                p += inside + 2;
            }
            _ => {
                let length = run(chars, p, "#/:?");
                host = Some(text(&chars[p..p + length]));
                p += length;
            }
        }
        if chars.get(p) == Some(&':') {
            let digits = chars[p + 1..]
                .iter()
                .take_while(|c| c.is_ascii_digit())
                .count();
            port = Some(text(&chars[p + 1..p + 1 + digits]));
            p += 1 + digits;
        }
        authority = Some(text(&chars[begin..p]));
        at = p;
    }
    let length = run(chars, at, "#?");
    let path = text(&chars[at..at + length]);
    at += length;
    let mut query = None;
    if chars.get(at) == Some(&'?') {
        let length = run(chars, at + 1, "#");
        query = Some(text(&chars[at + 1..at + 1 + length]));
        at += 1 + length;
    }
    let fragment = (chars.get(at) == Some(&'#')).then(|| {
        let length = run(chars, at + 1, "\u{2028}\u{2029}");
        text(&chars[at + 1..at + 1 + length])
    });
    Matches {
        scheme,
        authority,
        userinfo,
        host,
        port,
        path,
        query,
        fragment,
    }
}

/// `parseWithStatus`: the components, and whether any of its `malformed…` flags is set.
#[allow(clippy::too_many_lines)]
fn parse_with_status(uri: &str, options: Options) -> (Components, bool) {
    let chars: Vec<char> = uri.chars().collect();
    let mut parsed = Components {
        host: Some(String::new()),
        path: Some(String::new()),
        ..Components::default()
    };
    let mut malformed = false;
    let scheme = scheme_length(&chars);
    // `AUTHORITY_PREFIX`.
    let after_scheme = scheme.map_or(0, |length| length + 1);
    if chars[after_scheme..].starts_with(&['/', '/'])
        && chars[after_scheme + 2..]
            .iter()
            .take_while(|c| !"/?#".contains(**c))
            .any(|c| *c == '\\')
    {
        parsed.fail("URI authority must not contain a literal backslash.");
        malformed = true;
    }
    // `AUTHORITY_INTRODUCER_REGION`.
    let region: Vec<char> = chars[after_scheme..]
        .iter()
        .take_while(|c| "/\\\t\n\r".contains(**c))
        .copied()
        .collect();
    let normalized: Vec<char> = region
        .iter()
        .filter(|c| !"\t\n\r".contains(**c))
        .copied()
        .collect();
    if normalized.len() >= 2 {
        if normalized[..2] != ['/', '/'] {
            parsed.fail("URI authority must not contain a literal backslash.");
            malformed = true;
        } else if region.len() != normalized.len() {
            parsed.fail("URI authority introducer must not contain whitespace.");
            malformed = true;
        }
    }
    let found = matches(&chars);
    parsed.scheme.clone_from(&found.scheme);
    parsed.userinfo.clone_from(&found.userinfo);
    parsed.host.clone_from(&found.host);
    parsed.port = match found.port.as_deref() {
        None => None,
        Some("") => Some(Port::Text(String::new())),
        Some(digits) => Some(Port::Number(digits.parse::<f64>().unwrap_or(f64::NAN))),
    };
    parsed.path = Some(found.path.clone());
    parsed.query.clone_from(&found.query);
    parsed.fragment.clone_from(&found.fragment);
    if let Some(scheme) = &parsed.scheme {
        if valid_scheme(scheme) {
            parsed.scheme = Some(scheme.to_lowercase());
        } else {
            parsed.fail(MALFORMED_SCHEME);
            malformed = true;
        }
    }
    let malformed_percent_encoding = malformed_percent(found.userinfo.as_deref())
        || found
            .host
            .as_deref()
            .is_some_and(|host| !is_ip_literal(host) && malformed_percent(Some(host)))
        || malformed_percent(Some(&found.path))
        || malformed_percent(found.query.as_deref())
        || malformed_percent(found.fragment.as_deref());
    if malformed_percent_encoding {
        parsed.fail("URI contains malformed percent-encoding.");
        malformed = true;
    }
    // `getParseError`.
    let parse_error = if found.authority.is_some()
        && !found.path.is_empty()
        && !found.path.starts_with('/')
    {
        Some("URI path must start with \"/\" when authority is present.")
    } else if matches!(parsed.port, Some(Port::Number(port)) if !(0.0..=65535.0).contains(&port)) {
        Some("URI port is malformed.")
    } else {
        None
    };
    if let Some(error) = parse_error {
        parsed.fail(error);
        malformed = true;
    }
    let mut ip = false;
    let mut malformed_literal = false;
    if let Some(host) = parsed.host.clone().filter(|host| !host.is_empty()) {
        if is_ipv4(&host) {
            ip = true;
        } else {
            let bracketed = is_ip_literal(&host);
            let has_bracket = host.contains('[') || host.contains(']');
            let ipv6 = normalize_ipv6(&host);
            ip = ipv6.is_ipv6 || ipv6.is_future;
            malformed_literal = has_bracket && (!bracketed || ipv6.error);
            parsed.host = Some(if ip {
                ipv6.host
            } else {
                ipv6.host.to_lowercase()
            });
            if malformed_literal {
                parsed.fail(MALFORMED_HOST);
                malformed = true;
            }
        }
    }
    let handler = options.handler(parsed.scheme.as_deref());
    if !malformed_literal && canonicalize_host(&mut parsed, handler, ip) {
        malformed = true;
    }
    if uri.contains('%')
        && !malformed_literal
        && let Some(host) = parsed.host.clone()
    {
        let host = if ip {
            host
        } else {
            normalize_percent_encoding(
                &normalize_percent_encoding(&host, true).to_lowercase(),
                false,
            )
        };
        parsed.host = Some(if ip || !options.null_scheme {
            reescape_host_delimiters(&host, ip)
        } else {
            host
        });
    }
    if !handler.is_some_and(Handler::skip_normalize) {
        if let Some(path) = parsed.path.as_deref().filter(|path| !path.is_empty()) {
            parsed.path = Some(normalize_path_encoding(path));
        }
        if let Some(query) = parsed.query.as_deref().filter(|query| !query.is_empty()) {
            parsed.query = Some(normalize_query_fragment_encoding(query));
        }
        if let Some(fragment) = parsed
            .fragment
            .as_deref()
            .filter(|fragment| !fragment.is_empty())
        {
            parsed.fragment = Some(normalize_query_fragment_encoding(fragment));
        }
    }
    match handler {
        Some(Handler::Http | Handler::Https) => {
            if parsed.host.as_deref().is_none_or(str::is_empty) {
                parsed.fail("HTTP URIs must have a host.");
            }
        }
        Some(Handler::Ws | Handler::Wss) => ws_parse(&mut parsed),
        Some(Handler::Urn | Handler::UrnUuid) => {
            urn_parse(&mut parsed);
            if handler == Some(Handler::Urn) && parsed.nid.is_none() {
                malformed = true;
            }
        }
        None => {}
    }
    (parsed, malformed)
}

/// `wsIsSecure`.
fn ws_is_secure(component: &Components) -> bool {
    match component.secure {
        Some(secure) => secure,
        None => component
            .scheme
            .as_deref()
            .is_some_and(|scheme| scheme.eq_ignore_ascii_case("wss")),
    }
}

/// `wsParse`.
fn ws_parse(component: &mut Components) {
    component.secure = Some(ws_is_secure(component));
    let path = component
        .path
        .clone()
        .filter(|path| !path.is_empty())
        .unwrap_or_else(|| "/".to_owned());
    let query = component
        .query
        .as_deref()
        .filter(|query| !query.is_empty())
        .map(|query| format!("?{query}"))
        .unwrap_or_default();
    component.resource_name = Some(format!("{path}{query}"));
    component.path = None;
    component.query = None;
}

/// `URN_REG`'s case-insensitive letters: Unicode case folding adds the long s and the Kelvin
/// sign to `a-z`.
fn urn_letter(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '\u{17f}' || c == '\u{212a}'
}

/// `urnParse` (and `urnuuidParse` where the NID is `uuid`).
fn urn_parse(component: &mut Components) {
    let Some(path) = component.path.clone().filter(|path| !path.is_empty()) else {
        component.error = Some("URN can not be parsed".to_owned());
        return;
    };
    let chars: Vec<char> = path.chars().collect();
    let colon = chars.iter().position(|c| *c == ':');
    let parsed = colon.and_then(|colon| {
        let nid = &chars[..colon];
        let nss = &chars[colon + 1..];
        let nid_ok = (1..=32).contains(&nid.len())
            && urn_letter(nid[0])
            && nid[1..].iter().all(|c| urn_letter(*c) || *c == '-');
        let mut i = 0;
        let mut nss_ok = !nss.is_empty();
        while nss_ok && i < nss.len() {
            let c = nss[i];
            if urn_letter(c) || c == '_' || "!$'()*+,-./:;=@".contains(c) {
                i += 1;
            } else if c == '%' && i + 3 <= nss.len() && is_hex_pair(&nss[i + 1..i + 3]) {
                i += 3;
            } else {
                nss_ok = false;
            }
        }
        (nid_ok && nss_ok).then(|| (text(nid), text(nss)))
    });
    let Some((nid, nss)) = parsed else {
        component.fail("URN can not be parsed.");
        return;
    };
    let nid = nid.to_lowercase();
    let scheme = component
        .scheme
        .clone()
        .filter(|scheme| !scheme.is_empty())
        .unwrap_or_else(|| "urn".to_owned());
    let uuid = Handler::of(Some(&format!("{scheme}:{nid}"))) == Some(Handler::UrnUuid);
    component.nid = Some(nid);
    component.nss = Some(nss);
    component.path = None;
    if uuid {
        component.uuid = component.nss.take();
        if !component.uuid.as_deref().is_some_and(is_uuid) {
            component.fail("UUID is not valid.");
        }
    }
}

/// `isUUID`.
fn is_uuid(text: &str) -> bool {
    let groups: Vec<&str> = text.split('-').collect();
    groups.len() == 5
        && groups.iter().zip([8, 4, 4, 4, 12]).all(|(group, length)| {
            group.len() == length && group.bytes().all(|b| b.is_ascii_hexdigit())
        })
}

/// `recomposeAuthority`.
fn recompose_authority(component: &Components) -> Result<Option<String>, String> {
    let mut tokens = Vec::new();
    if let Some(userinfo) = &component.userinfo {
        tokens.push(encode_userinfo(userinfo));
        tokens.push("@".to_owned());
    }
    if let Some(host) = &component.host {
        let mut host = host.clone();
        if !is_ipv4(&host) {
            let mut ipv6 = normalize_ipv6(&host);
            if !ipv6.is_ipv6 && !ipv6.is_future {
                host = normalize_percent_encoding(&host, true);
                ipv6 = normalize_ipv6(&host);
            }
            host = if ipv6.is_ipv6 || ipv6.is_future {
                format!("[{}]", ipv6.escaped_host.unwrap_or_default())
            } else {
                reescape_host_delimiters(&host, false)
            };
        }
        tokens.push(host);
    }
    if let Some(port) = &component.port {
        let port = match port {
            Port::Number(number) if number.is_infinite() => "Infinity".to_owned(),
            Port::Number(number) => js_number_text(*number),
            Port::Text(text) => text.clone(),
        };
        if !port.bytes().all(|b| b.is_ascii_digit()) {
            return Err("URI port is malformed.".to_owned());
        }
        tokens.push(":".to_owned());
        tokens.push(port);
    }
    Ok((!tokens.is_empty()).then(|| tokens.concat()))
}

/// `serialize`.
fn serialize(components: &Components, options: Options) -> Result<String, String> {
    let mut component = components.clone();
    let mut options = options;
    if let Some(scheme) = &component.scheme
        && !scheme.is_empty()
        && !valid_scheme(scheme)
    {
        return Err(MALFORMED_SCHEME.to_owned());
    }
    match options.handler(component.scheme.as_deref()) {
        Some(Handler::Http | Handler::Https) => {
            let secure = component
                .scheme
                .as_deref()
                .is_some_and(|scheme| scheme.to_lowercase() == "https");
            let default = if secure { 443.0 } else { 80.0 };
            if matches!(&component.port, Some(Port::Number(port)) if *port == default)
                || matches!(&component.port, Some(Port::Text(port)) if port.is_empty())
            {
                component.port = None;
            }
            if component.path.as_deref().is_none_or(str::is_empty) {
                component.path = Some("/".to_owned());
            }
        }
        Some(Handler::Ws | Handler::Wss) => {
            let default = if ws_is_secure(&component) {
                443.0
            } else {
                80.0
            };
            if matches!(&component.port, Some(Port::Number(port)) if *port == default)
                || matches!(&component.port, Some(Port::Text(port)) if port.is_empty())
            {
                component.port = None;
            }
            if let Some(secure) = component.secure.take() {
                component.scheme = Some(if secure { "wss" } else { "ws" }.to_owned());
            }
            if let Some(resource) = component.resource_name.take().filter(|r| !r.is_empty()) {
                let (path, query) = match resource.split_once('?') {
                    Some((path, query)) => (path.to_owned(), Some(query.to_owned())),
                    None => (resource.clone(), None),
                };
                component.path = (!path.is_empty() && path != "/").then_some(path);
                component.query = query;
            }
            component.fragment = None;
        }
        Some(Handler::Urn | Handler::UrnUuid) => {
            let Some(nid) = component.nid.clone() else {
                return Err("URN without nid cannot be serialized".to_owned());
            };
            let nid = nid.to_lowercase();
            let scheme = component
                .scheme
                .clone()
                .filter(|scheme| !scheme.is_empty())
                .unwrap_or_else(|| "urn".to_owned());
            if Handler::of(Some(&format!("{scheme}:{nid}"))) == Some(Handler::UrnUuid) {
                component.nss = Some(component.uuid.clone().unwrap_or_default().to_lowercase());
            }
            let nss = component
                .nss
                .clone()
                .unwrap_or_else(|| "undefined".to_owned());
            component.path = Some(format!("{nid}:{nss}"));
            options.skip_escape = true;
        }
        None => {}
    }
    let has_authority = component.has_authority();
    let schemeless = component.scheme.is_none() && !has_authority;
    let path_no_scheme = !options.skip_escape && schemeless;
    if let Some(path) = &component.path {
        component.path = Some(if options.skip_escape {
            normalize_percent_encoding(path, false)
        } else {
            serialize_path_encoding(path, path_no_scheme)
        });
    }
    let mut tokens = Vec::new();
    if let Some(scheme) = component
        .scheme
        .as_deref()
        .filter(|scheme| !scheme.is_empty())
    {
        if !valid_scheme(scheme) {
            return Err(MALFORMED_SCHEME.to_owned());
        }
        tokens.push(scheme.to_owned());
        tokens.push(":".to_owned());
    }
    let authority = recompose_authority(&component)?;
    if let Some(authority) = &authority {
        tokens.push("//".to_owned());
        tokens.push(authority.clone());
        if component
            .path
            .as_deref()
            .is_some_and(|path| !path.is_empty() && !path.starts_with('/'))
        {
            tokens.push("/".to_owned());
        }
    }
    if let Some(path) = &component.path {
        let mut s = if schemeless && !path.starts_with('/') {
            remove_dot_segments_relative(path)
        } else {
            remove_dot_segments(path)
        };
        if schemeless {
            s = serialize_path_encoding(&s, true);
        }
        if authority.is_none() && s.starts_with("//") {
            s = format!("/%2F{}", &s[2..]);
        }
        tokens.push(s);
    }
    if let Some(query) = &component.query {
        tokens.push(format!("?{}", encode_query(query)));
    }
    if let Some(fragment) = &component.fragment {
        tokens.push(format!("#{}", encode_query(fragment)));
    }
    Ok(tokens.concat())
}

/// `resolveComponent(base, relative, options, true)`.
fn resolve_component(base: &Components, relative: &Components) -> Components {
    let mut target = Components::default();
    if relative
        .scheme
        .as_deref()
        .is_some_and(|scheme| !scheme.is_empty())
    {
        target.scheme.clone_from(&relative.scheme);
        target.userinfo.clone_from(&relative.userinfo);
        target.host.clone_from(&relative.host);
        target.port.clone_from(&relative.port);
        target.path = Some(remove_dot_segments(relative.path.as_deref().unwrap_or("")));
        target.query.clone_from(&relative.query);
    } else {
        if relative.has_authority() {
            target.userinfo.clone_from(&relative.userinfo);
            target.host.clone_from(&relative.host);
            target.port.clone_from(&relative.port);
            target.path = Some(remove_dot_segments(relative.path.as_deref().unwrap_or("")));
            target.query.clone_from(&relative.query);
        } else {
            match relative.path.as_deref().filter(|path| !path.is_empty()) {
                None => {
                    target.path.clone_from(&base.path);
                    target.query = if relative.query.is_some() {
                        relative.query.clone()
                    } else {
                        base.query.clone()
                    };
                }
                Some(path) if path.starts_with('/') => {
                    target.path = Some(remove_dot_segments(path));
                    target.query.clone_from(&relative.query);
                }
                Some(path) => {
                    let base_authority = base.has_authority();
                    let base_path = base.path.as_deref().filter(|path| !path.is_empty());
                    let merged = match base_path {
                        None if base_authority => format!("/{path}"),
                        None => path.to_owned(),
                        Some(base_path) => {
                            let cut = base_path.rfind('/').map_or(0, |at| at + 1);
                            format!("{}{path}", &base_path[..cut])
                        }
                    };
                    target.path = Some(
                        if base.scheme.is_none() && !base_authority && !merged.starts_with('/') {
                            remove_dot_segments_relative(&merged)
                        } else {
                            remove_dot_segments(&merged)
                        },
                    );
                    target.query.clone_from(&relative.query);
                }
            }
            target.userinfo.clone_from(&base.userinfo);
            target.host.clone_from(&base.host);
            target.port.clone_from(&base.port);
        }
        target.scheme.clone_from(&base.scheme);
    }
    target.fragment.clone_from(&relative.fragment);
    target
}

/// `parse(uri)` then `serialize` of what it gives, with no options: `_getFullPath`'s first
/// step. `Err` is what `serialize` throws.
pub fn parse_serialize(uri: &str) -> Result<String, String> {
    let (parsed, _) = parse_with_status(uri, Options::default());
    serialize(&parsed, Options::default())
}

/// `parse(uri).fragment`, with no options.
pub fn parse_fragment(uri: &str) -> Option<String> {
    parse_with_status(uri, Options::default()).0.fragment
}

/// `resolve(base, reference)`, or the message it throws.
pub fn resolve(base: &str, reference: &str) -> Result<String, String> {
    let options = Options {
        null_scheme: true,
        skip_escape: false,
    };
    let (base, base_malformed) = parse_with_status(base, options);
    let (relative, relative_malformed) = parse_with_status(reference, options);
    if base_malformed || relative_malformed {
        return Err(base
            .error
            .clone()
            .filter(|error| !error.is_empty())
            .or_else(|| relative.error.clone().filter(|error| !error.is_empty()))
            .unwrap_or_else(|| "URI is malformed.".to_owned()));
    }
    let mut resolved = resolve_component(&base, &relative);
    let handler = Handler::of(resolved.scheme.as_deref());
    let original = resolved.host.clone();
    let ip = original
        .as_deref()
        .is_some_and(|host| !host.is_empty() && (is_ipv4(host) || normalize_ipv6(host).is_ipv6));
    if has_forbidden_domain_host(&resolved, handler, ip) {
        return Err(MALFORMED_HOST.to_owned());
    }
    canonicalize_host(&mut resolved, handler, ip);
    let encoded_ascii = original
        .as_deref()
        .is_some_and(|host| !host.is_empty() && host.contains('%') && host.is_ascii());
    if let Some(error) = resolved.error.clone().filter(|error| !error.is_empty())
        && !encoded_ascii
    {
        return Err(error);
    }
    serialize(
        &resolved,
        Options {
            null_scheme: true,
            skip_escape: true,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_and_serialises_as_fast_uri_does() {
        assert_eq!(
            parse_serialize("HTTP://Example.COM:80/a/./b/../c"),
            Ok("http://example.com/a/c".into())
        );
        assert_eq!(
            parse_serialize("http://[::0:1]/"),
            Ok("http://[::1]/".into())
        );
        assert_eq!(
            parse_serialize("urn:ISBN:0451450523"),
            Ok("urn:isbn:0451450523".into())
        );
        assert_eq!(
            parse_serialize("urn:"),
            Err("URN without nid cannot be serialized".into())
        );
        assert_eq!(
            parse_serialize("1a:b"),
            Err("URI scheme is malformed.".into())
        );
        assert_eq!(
            resolve("http://a/b/c/d;p?q", "../g"),
            Ok("http://a/b/g".into())
        );
        assert_eq!(
            resolve("http://a/b/c/d;p?q", "g?y#s"),
            Ok("http://a/b/c/g?y#s".into())
        );
        assert_eq!(resolve("", "a/../../b"), Ok("../b".into()));
        assert_eq!(
            resolve("http://a/b", "http://x y/"),
            Err(MALFORMED_HOST.into())
        );
    }

    #[test]
    fn removes_dot_segments_as_rfc_3986_does() {
        assert_eq!(remove_dot_segments("/a/b/c/./../../g"), "/a/g");
        assert_eq!(remove_dot_segments("mid/content=5/../6"), "mid/6");
        assert_eq!(remove_dot_segments_relative("a/.."), "./");
        assert_eq!(remove_dot_segments_relative("../a"), "../a");
    }
}
