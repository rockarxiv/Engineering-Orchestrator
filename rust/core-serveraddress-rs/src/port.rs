//! The Rust port of `packages/core/src/serverAddress.ts`: what a desktop will and will not sign
//! in to (EO-323).
//!
//! A faithful translation, read by hand as the original is. `httpUrlFault` from
//! `./schemas/httpUrl.js` is ported here with it.

#![forbid(unsafe_code)]

use eo_js::{Js, is_js_whitespace};
use serde_json::{Value, json};

/// The length of a leading `/^[A-Za-z][A-Za-z0-9+.-]*:\/\//` match, and the scheme it names.
fn url_scheme(url: &str) -> Option<(usize, &str)> {
    let first = url.chars().next().filter(char::is_ascii_alphabetic)?;
    let rest = url[first.len_utf8()..]
        .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-')))
        .map_or(url.len(), |i| i + 1);
    url[rest..]
        .starts_with("://")
        .then(|| (rest + 3, &url[..rest]))
}

/// `s.split(/[/?#]/)[0]`.
fn before_path(s: &str) -> &str {
    s.split(['/', '?', '#']).next().unwrap_or("")
}

/// `httpUrlFault` (`packages/core/src/schemas/httpUrl.ts:38`): the fault, or null when the
/// string is an http URL EO could open.
fn http_url_fault(url: &str) -> Option<Value> {
    if url.is_empty() {
        return Some(json!({ "kind": "empty" }));
    }
    let Some((length, scheme)) = url_scheme(url) else {
        return Some(json!({ "kind": "no-scheme" }));
    };
    let protocol = scheme.to_lowercase();
    if protocol != "http" && protocol != "https" {
        return Some(json!({ "kind": "not-http", "protocol": protocol }));
    }
    before_path(&url[length..])
        .is_empty()
        .then(|| json!({ "kind": "no-host" }))
}

/// Port of `addressHost` (`packages/core/src/serverAddress.ts:48`).
pub fn address_host(url: String) -> Result<String, String> {
    let after_scheme = &url[url_scheme(&url).map_or(0, |(length, _)| length)..];
    let authority = before_path(after_scheme);
    // Userinfo first: `user:pass@host`.
    let host_and_port = &authority[authority.rfind('@').map_or(0, |i| i + 1)..];
    if let Some(bracketed) = host_and_port.strip_prefix('[') {
        let close = bracketed.find(']').unwrap_or(bracketed.len());
        return Ok(bracketed[..close].to_lowercase());
    }
    Ok(host_and_port.split(':').next().unwrap_or("").to_lowercase())
}

/// Port of `isLoopbackHost` (`packages/core/src/serverAddress.ts:73`).
pub fn is_loopback_host(host: String) -> Result<bool, String> {
    let name = host.to_lowercase();
    if name == "localhost" || name == "::1" || name == "0:0:0:0:0:0:0:1" {
        return Ok(true);
    }
    // `/^127(?:\.\d{1,3}){3}$/`
    let parts: Vec<&str> = name.split('.').collect();
    Ok(parts.len() == 4
        && parts[0] == "127"
        && parts[1..]
            .iter()
            .all(|p| (1..=3).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit())))
}

/// Port of `serverAddressFault` (`packages/core/src/serverAddress.ts:80`).
pub fn server_address_fault(address: String) -> Result<Value, String> {
    let trimmed = address.trim_matches(is_js_whitespace);
    if let Some(fault) = http_url_fault(trimmed) {
        return Ok(json!({ "kind": "not-a-url", "fault": fault }));
    }
    if trimmed.to_lowercase().starts_with("https://") {
        return Ok(Value::Null);
    }
    let host = address_host(trimmed.to_owned())?;
    Ok(if is_loopback_host(host.clone())? {
        Value::Null
    } else {
        json!({ "kind": "insecure", "host": host })
    })
}

/// Port of `serverAddressProblem` (`packages/core/src/serverAddress.ts:100`).
pub fn server_address_problem(fault: Value) -> Result<Value, String> {
    let fault = Js::of(&fault);
    if fault.get("kind")?.is_str("insecure") {
        let host = fault.get("host")?.to_js_string();
        return Ok(Value::from(format!(
            "EO will not sign in to {host} over plain http, because your password and this device's token would \
             cross the network in the clear — use https://{host} instead."
        )));
    }
    let inner = fault.get("fault")?;
    let kind = inner.get("kind")?;
    Ok(if kind.is_str("empty") {
        Value::from(
            "Type the address of your organisation's EO server, such as https://eo.example.com.",
        )
    } else if kind.is_str("no-scheme") {
        Value::from("A server address starts with https:// — such as https://eo.example.com.")
    } else if kind.is_str("not-http") {
        let protocol = inner.get("protocol")?.to_js_string();
        Value::from(format!(
            "EO talks to its server over https, not {protocol}://."
        ))
    } else if kind.is_str("no-host") {
        Value::from("That address has no server in it — such as https://eo.example.com.")
    } else {
        // No case matched: the switch falls out of the function.
        eo_js::undefined_value()
    })
}

/// Port of `serverAddressRefusal` (`packages/core/src/serverAddress.ts:119`).
pub fn server_address_refusal(address: String) -> Result<Value, String> {
    let fault = server_address_fault(address)?;
    if fault.is_null() {
        return Ok(Value::Null);
    }
    server_address_problem(fault)
}

/// Port of `normalizeServerAddress` (`packages/core/src/serverAddress.ts:128`).
pub fn normalize_server_address(address: String) -> Result<String, String> {
    Ok(address
        .trim_matches(is_js_whitespace)
        .trim_end_matches('/')
        .to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &str) -> String {
        v.to_owned()
    }

    #[test]
    fn hosts() {
        assert_eq!(
            address_host(s("http://a:p@B.example:1/c")).unwrap(),
            "b.example"
        );
        assert_eq!(address_host(s("http://[::1]:8765")).unwrap(), "::1");
        assert_eq!(address_host(s("[::1")).unwrap(), "::1");
        assert!(is_loopback_host(s("127.0.0.255")).unwrap());
        assert!(!is_loopback_host(s("127.0.0.2555")).unwrap());
        assert!(!is_loopback_host(s("0.0.0.0")).unwrap());
    }

    #[test]
    fn faults_and_sentences() {
        assert_eq!(
            server_address_fault(s(" http://127.0.0.1:8765 ")).unwrap(),
            Value::Null
        );
        assert_eq!(server_address_fault(s("HTTPS://x")).unwrap(), Value::Null);
        let insecure = server_address_fault(s("http://eo.lan")).unwrap();
        assert_eq!(insecure["host"], "eo.lan");
        let fault = server_address_fault(s("ftp://x")).unwrap();
        assert_eq!(fault["fault"]["protocol"], "ftp");
        assert!(server_address_problem(json!(null)).is_err());
        let odd = json!({ "kind": "not-a-url", "fault": { "kind": "other" } });
        assert_eq!(
            server_address_problem(odd).unwrap(),
            eo_js::undefined_value()
        );
        assert_eq!(
            normalize_server_address(s(" https://x// ")).unwrap(),
            "https://x"
        );
    }
}
