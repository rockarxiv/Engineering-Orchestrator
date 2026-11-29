//! The Rust port of `packages/core/src/identity.ts`: invitation paths and links.
//!
//! The schemas stay in TypeScript; these are the three functions the file exports. The
//! original reads a pasted link with a regular expression, not `URL`, so this does too, by
//! hand: JS `\s` is exactly the set `trim` strips (`eo_js::is_js_whitespace`), which Rust's
//! `\s` is not (it adds U+0085 and drops U+FEFF).

#![forbid(unsafe_code)]

use eo_js::is_js_whitespace;
use serde_json::{Value, json};

// recorded-literal: the constant INVITATION_PATH_PREFIX from @eo/core
const INVITATION_PATH_PREFIX: &str = "/invite/";

/// JS `encodeURIComponent` for a well-formed string (a Rust `String` holds no lone surrogate,
/// the one input it throws on).
fn encode_uri_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c.is_ascii_alphanumeric() || "-_.!~*'()".contains(c) {
            out.push(c);
        } else {
            let mut buf = [0u8; 4];
            for b in c.encode_utf8(&mut buf).bytes() {
                out.push_str(&format!("%{b:02X}"));
            }
        }
    }
    out
}

/// One `%XX` at `i`, as `Decode` reads it: `None` where it is not one.
fn percent_byte(b: &[u8], i: usize) -> Option<u8> {
    if b.get(i) != Some(&b'%') {
        return None;
    }
    let hex = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
    if !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    u8::from_str_radix(hex, 16).ok()
}

/// JS `decodeURIComponent`: `Err` where it throws a `URIError`.
fn decode_uri_component(s: &str) -> Result<String, String> {
    const MALFORMED: &str = "URIError: URI malformed";
    let b = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] != b'%' {
            out.push(b[i]);
            i += 1;
            continue;
        }
        let first = percent_byte(b, i).ok_or(MALFORMED)?;
        i += 3;
        let n = first.leading_ones() as usize;
        if n == 0 {
            out.push(first);
            continue;
        }
        if n == 1 || n > 4 {
            return Err(MALFORMED.into());
        }
        let mut octets = vec![first];
        for _ in 1..n {
            let next = percent_byte(b, i).ok_or(MALFORMED)?;
            if next & 0xC0 != 0x80 {
                return Err(MALFORMED.into());
            }
            octets.push(next);
            i += 3;
        }
        // Overlong forms, surrogates and code points past U+10FFFF are refused, as by JS.
        std::str::from_utf8(&octets).map_err(|_| MALFORMED)?;
        out.extend_from_slice(&octets);
    }
    String::from_utf8(out).map_err(|_| MALFORMED.into())
}

/// Port of `invitationPath` (`packages/core/src/identity.ts:139`).
pub fn invitation_path(code: String) -> Result<String, String> {
    Ok(format!(
        "{INVITATION_PATH_PREFIX}{}",
        encode_uri_component(&code)
    ))
}

/// Port of `invitationCodeFrom` (`packages/core/src/identity.ts:144`).
pub fn invitation_code_from(pathname: String) -> Result<Value, String> {
    Ok(code_from(&pathname).map_or(Value::Null, Value::String))
}

/// `invitationCodeFrom`, with `null` as `None`.
fn code_from(pathname: &str) -> Option<String> {
    let raw = pathname.strip_prefix(INVITATION_PATH_PREFIX)?;
    if raw.is_empty() {
        return None;
    }
    decode_uri_component(raw).ok()
}

/// `/^(https?:\/\/[^/\\?#@\s]+)(\/[^?#\s]*)(?:[?#]\S*)?$/i`: the origin and the path.
fn match_link(link: &str) -> Option<(&str, &str)> {
    let lower = |n: usize| link.get(..n).map(str::to_ascii_lowercase);
    let scheme = if lower(8).as_deref() == Some("https://") {
        8
    } else if lower(7).as_deref() == Some("http://") {
        7
    } else {
        return None;
    };
    let authority = link[scheme..]
        .find(|c: char| "/\\?#@".contains(c) || is_js_whitespace(c))
        .map_or(link.len(), |i| scheme + i);
    if authority == scheme || link.as_bytes().get(authority) != Some(&b'/') {
        return None;
    }
    let path_end = link[authority..]
        .find(|c: char| c == '?' || c == '#' || is_js_whitespace(c))
        .map_or(link.len(), |i| authority + i);
    let tail = &link[path_end..];
    // The path stopped at `?`, `#` or whitespace; only the first two may run on to the end.
    if tail.contains(is_js_whitespace) {
        return None;
    }
    Some((&link[..authority], &link[authority..path_end]))
}

/// Port of `invitationLinkFrom` (`packages/core/src/identity.ts:165`).
pub fn invitation_link_from(link: String) -> Result<Value, String> {
    let Some((origin, path)) = match_link(link.trim_matches(is_js_whitespace)) else {
        return Ok(Value::Null);
    };
    let Some(code) = code_from(path) else {
        return Ok(Value::Null);
    };
    if code.contains('/') || code.contains('\\') || code == "." || code == ".." {
        return Ok(Value::Null);
    }
    Ok(json!({ "address": origin, "code": code }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_round_trips_through_encoding() {
        let path = invitation_path("a b/ü".into()).unwrap();
        assert_eq!(path, "/invite/a%20b%2F%C3%BC");
        assert_eq!(invitation_code_from(path).unwrap(), json!("a b/ü"));
        assert_eq!(
            invitation_code_from("/invite/".into()).unwrap(),
            Value::Null
        );
        assert_eq!(code_from("/invite/%E0%A4"), None);
        assert_eq!(code_from("/invite/%ED%A0%80"), None);
        assert_eq!(code_from("/invite/%41%zz"), None);
    }

    #[test]
    fn links_split_into_origin_and_code() {
        let link = invitation_link_from(" HTTPS://eo.acme.com/invite/a1?x#y ".into()).unwrap();
        assert_eq!(
            link,
            json!({ "address": "HTTPS://eo.acme.com", "code": "a1" })
        );
        for bad in [
            "ftp://x/invite/a",
            "https://u@x/invite/a",
            "https://x/invite/%2e%2e",
            "https://x/invite/a b",
            "https://x/invite/a?b c",
            "https:///invite/a",
        ] {
            assert_eq!(
                invitation_link_from(bad.into()).unwrap(),
                Value::Null,
                "{bad}"
            );
        }
    }
}
