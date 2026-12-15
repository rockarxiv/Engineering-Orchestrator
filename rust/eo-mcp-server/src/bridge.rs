//! The one request this service makes: a write, handed to the EO process that started the turn
//! (`writeThroughEo` in `eoServer.mjs`, `mcp/writeBridge.ts` on the other end).
//!
//! The request is the one Node's `fetch` makes — the same method, path, body and headers, its
//! own defaults (`accept`, `user-agent: node`, …) included — and every way it can fail is told in
//! the words `fetch` throws with, since those words are what the agent reads.

use crate::json::{self, Json, Thrown};
use crate::jsstr::JsStr;
use std::time::Duration;

/// `WRITE_BRIDGE_TIMEOUT_MS`.
const WRITE_BRIDGE_TIMEOUT: Duration = Duration::from_millis(60_000);

/// `{ url, token, writes?, moduleChanges? }` from `EO_MCP_WRITE_BRIDGE`.
#[derive(Clone, Debug)]
pub struct WriteBridge {
    pub url: JsStr,
    pub token: JsStr,
    pub writes: Option<Vec<JsStr>>,
    pub module_changes: bool,
}

/// What came back: the status, and the body as `response.json()` read it, or None where it
/// could not be read.
pub struct Answer {
    pub status: u16,
    pub body: Option<Json>,
}

fn is_http_whitespace(unit: u16) -> bool {
    matches!(unit, 0x09 | 0x0A | 0x0D | 0x20)
}

/// The header value `fetch` would send, or the TypeError it throws instead.
fn header_value(value: &JsStr) -> Result<Vec<u8>, Thrown> {
    let units = value.units();
    if let Some((index, unit)) = units.iter().enumerate().find(|(_, unit)| **unit > 0xFF) {
        return Err(Thrown(format!(
            "Cannot convert argument to a ByteString because the character at index {index} has a value of {unit} which is greater than 255."
        )));
    }
    let start = units
        .iter()
        .position(|unit| !is_http_whitespace(*unit))
        .unwrap_or(units.len());
    let end = units
        .iter()
        .rposition(|unit| !is_http_whitespace(*unit))
        .map_or(start, |at| at + 1)
        .max(start);
    let normalized = &units[start..end];
    if normalized
        .iter()
        .any(|unit| matches!(unit, 0x00 | 0x0A | 0x0D))
    {
        let shown = JsStr::from_units(normalized);
        return Err(Thrown(format!(
            "Headers.append: \"{}\" is an invalid header value.",
            shown.to_lossy()
        )));
    }
    Ok(normalized
        .iter()
        .filter_map(|unit| u8::try_from(*unit).ok())
        .collect())
}

/// `await (await fetch(url, { method: "POST", headers, body, signal })).json()`, or the message
/// of what `fetch` threw. The body is `JSON.stringify({ tool, args })`.
pub fn post(bridge: &WriteBridge, tool: &str, args: &Json) -> Result<Answer, Thrown> {
    let body = json::stringify(&crate::obj![
        ("tool", Json::str(tool)),
        ("args", args.clone())
    ])?;
    let input = bridge.url.to_lossy();
    let url =
        url::Url::parse(&input).map_err(|_| Thrown(format!("Failed to parse URL from {input}")))?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err(Thrown(format!(
            "Request cannot be constructed from a URL that includes credentials: {input}"
        )));
    }
    let authorization = header_value(&crate::js!["Bearer ", &bridge.token])?;
    // Only plain HTTP is made here: the address EO hands out is always a loopback `http:` one.
    if url.scheme() != "http" {
        return Err(Thrown("fetch failed".to_string()));
    }
    let mut target = url.clone();
    target.set_fragment(None);

    let config = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .max_redirects(0)
        .proxy(None)
        .timeout_global(Some(WRITE_BRIDGE_TIMEOUT))
        .user_agent(ureq::config::AutoHeaderValue::None)
        .accept(ureq::config::AutoHeaderValue::None)
        .build();
    let agent = ureq::Agent::new_with_config(config);
    let request = agent
        .post(target.as_str())
        .header("connection", "keep-alive")
        .header("content-type", "application/json")
        .header("authorization", authorization.as_slice())
        .header("accept", "*/*")
        .header("accept-language", "*")
        .header("sec-fetch-mode", "cors")
        .header("user-agent", "node")
        .header("accept-encoding", "gzip, deflate");
    let mut response = match request.send(json::to_utf8(&body).as_slice()) {
        Ok(response) => response,
        Err(ureq::Error::Timeout(_)) => {
            return Err(Thrown(
                "The operation was aborted due to timeout".to_string(),
            ));
        }
        Err(_) => return Err(Thrown("fetch failed".to_string())),
    };
    let status = response.status().as_u16();
    let body = response
        .body_mut()
        .with_config()
        .limit(u64::MAX)
        .read_to_vec()
        .ok()
        .and_then(|bytes| {
            // `response.json()`: UTF-8 with a leading byte-order mark dropped, then `JSON.parse`.
            let text = bytes
                .strip_prefix(&[0xEF, 0xBB, 0xBF][..])
                .unwrap_or(&bytes);
            json::parse(&JsStr::from(String::from_utf8_lossy(text).as_ref())).ok()
        });
    Ok(Answer { status, body })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_a_header_as_fetch_does() {
        assert_eq!(
            header_value(&JsStr::from("Bearer  a \n")),
            Ok(b"Bearer  a".to_vec())
        );
        assert_eq!(
            header_value(&JsStr::from("Bearer a\nb\n ")).map_err(|error| error.0),
            Err("Headers.append: \"Bearer a\nb\" is an invalid header value.".to_string())
        );
        assert_eq!(
            header_value(&JsStr::from("Bearer a€")).map_err(|error| error.0),
            Err("Cannot convert argument to a ByteString because the character at index 8 has a value of 8364 which is greater than 255.".to_string())
        );
        assert_eq!(
            header_value(&JsStr::from("Bearer é")),
            Ok(vec![66, 101, 97, 114, 101, 114, 32, 0xE9])
        );
    }
}
