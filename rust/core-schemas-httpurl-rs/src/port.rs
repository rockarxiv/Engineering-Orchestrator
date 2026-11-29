//! The Rust port of `packages/core/src/schemas/httpUrl.ts`: what is wrong with a string that
//! was supposed to be an http URL, as a fact rather than as a sentence.
//!
//! The original reads the string by hand rather than with `new URL` (this package has no
//! `URL`), so the port does the same: `URL_SCHEME_PATTERN` and the authority split are ASCII
//! patterns, matched here on bytes, and no WHATWG parsing is involved.

#![forbid(unsafe_code)]

use serde_json::{Value, json};

/// `URL_SCHEME_PATTERN.exec(url)`: `/^([A-Za-z][A-Za-z0-9+.-]*):\/\//`, the scheme and the
/// length of the whole match.
fn scheme_of(url: &str) -> Option<(&str, usize)> {
    let bytes = url.as_bytes();
    if !bytes.first().is_some_and(u8::is_ascii_alphabetic) {
        return None;
    }
    let end = bytes
        .iter()
        .position(|b| !(b.is_ascii_alphanumeric() || matches!(b, b'+' | b'.' | b'-')))
        .unwrap_or(bytes.len());
    url[end..]
        .starts_with("://")
        .then(|| (&url[..end], end + 3))
}

/// Port of `httpUrlFault` (`packages/core/src/schemas/httpUrl.ts:39`).
pub fn http_url_fault(url: String) -> Result<Option<Value>, String> {
    if url.is_empty() {
        return Ok(Some(json!({ "kind": "empty" })));
    }

    let Some((scheme, matched)) = scheme_of(&url) else {
        return Ok(Some(json!({ "kind": "no-scheme" })));
    };

    // The scheme is ASCII, so `toLowerCase` is ASCII lower-casing.
    let protocol = scheme.to_ascii_lowercase();
    if protocol != "http" && protocol != "https" {
        return Ok(Some(json!({ "kind": "not-http", "protocol": protocol })));
    }

    // `url.slice(scheme[0].length).split(/[/?#]/)[0] ?? ""`
    let authority = url[matched..].split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() {
        return Ok(Some(json!({ "kind": "no-host" })));
    }

    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fault(url: &str) -> Option<Value> {
        http_url_fault(url.into()).unwrap()
    }

    #[test]
    fn faults() {
        assert_eq!(fault(""), Some(json!({ "kind": "empty" })));
        assert_eq!(fault("example.com"), Some(json!({ "kind": "no-scheme" })));
        assert_eq!(fault("1http://x"), Some(json!({ "kind": "no-scheme" })));
        assert_eq!(fault("http:/x"), Some(json!({ "kind": "no-scheme" })));
        assert_eq!(
            fault("FTP+x.y-z://host"),
            Some(json!({ "kind": "not-http", "protocol": "ftp+x.y-z" }))
        );
        assert_eq!(fault("HTTP:///path"), Some(json!({ "kind": "no-host" })));
        assert_eq!(fault("https://?q"), Some(json!({ "kind": "no-host" })));
        assert_eq!(fault("https://#"), Some(json!({ "kind": "no-host" })));
        assert_eq!(fault("https://"), Some(json!({ "kind": "no-host" })));
        assert_eq!(fault("https://héllo/x"), None);
        assert_eq!(fault("http://localhost:8080/mcp"), None);
    }
}
