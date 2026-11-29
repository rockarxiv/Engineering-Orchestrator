//! The Rust port of `packages/core/src/ipc.ts`: the functions over the IPC contract — which
//! lists a channel is on, the refusals EO answers with, and the identities a door stamps on a
//! payload (EO-319, EO-324, EO-326, EO-585, EO-700, EO-918).
//!
//! A faithful translation: values are read with JS semantics (`eo_js`). The contract table
//! itself is Zod and stays in TypeScript; what these functions read from it is the names of
//! `machineContract`'s channels, which are written here as the list `MACHINE_CHANNELS`.
//! `sectionLockedMessage` is `rust/core-sections-rs`'s port, included.
//!
//! A payload is any value a door was handed. The markers a `Map`, a `Set`, a `Date` or bytes
//! cross as are read as those objects: spread and `JSON.stringify` see what JS would.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind, number_to_string};
use serde_json::{Map, Value, json};

/// `sectionLockedMessage`, as `rust/core-sections-rs` ports it.
#[path = "../../core-sections-rs/src/port.rs"]
pub mod sections;

/// The keys of `machineContract`, in its order.
const MACHINE_CHANNELS: &[&str] = &[
    "session:status",
    "sync:status",
    "guards:runMemory",
    "session:signIn",
    "session:signOut",
    "projects:undecided",
    "projects:keepLocal",
    "projects:moveToRecord",
    "connectors:connectOAuth",
    "updates:status",
    "updates:check",
    "updates:download",
    "updates:install",
    "updates:openReleasePage",
    "dialog:pickDirectory",
    "attachments:pick",
    "attachments:open",
    "attachments:save",
    "items:exportOutput",
    "canvas:window",
    "canvas:open",
    "canvas:close",
    "canvas:ask",
    "canvas:state",
    "debug:getMode",
    "debug:setMode",
    "debug:window",
    "debug:runs",
    "window:state",
    "window:titleBar",
    "view:publish",
    "view:current",
    "mcp:detectClients",
    "mcp:registerWith",
    "worktrees:list",
    "worktrees:release",
    "sideCalls:smallModels",
    "sideCalls:setSmallModel",
    "planUsage:get",
    "runtime:status",
    "runtime:describe",
    "runtime:install",
    "runtime:setAutomaticUpdates",
    "runtime:setEnabled",
    "runtime:remove",
    "runtime:startSignIn",
    "runtime:submitSignInCode",
    "runtime:cancelSignIn",
    "runtime:signInWithApiKey",
    "runtime:removeApiKey",
    "jobs:placement",
    "moduleSecrets:reveal",
    "modules:readiness",
    "mcpServers:revealSecret",
    "cliTools:detect",
    "cliTools:draft",
];

const DEVICE_SCOPED_CHANNELS: &[&str] = &[
    "record:work",
    "record:renew",
    "record:release",
    "record:apply",
    "record:adopt",
    "record:createItem",
    "record:memory",
    "record:restoreMemoryConsolidation",
    "record:restoreSkillVersion",
    "record:resolveUpdateConflict",
    "record:changeDependencies",
    "record:updateItemType",
    "record:sendMessage",
    "record:handleMessage",
    "record:handleMessageFor",
    "record:messages",
];

const DESKTOP_ONLY_CHANNELS: &[&str] = &["record:handleMessageFor"];

const ACTOR_SCOPED_CHANNELS: &[&str] = &[
    "people:me",
    "policy:get",
    "policy:save",
    "policy:setSecret",
    "policy:clearSecret",
    "work:submitItem",
    "projects:list",
    "items:list",
    "items:listArchived",
    "inbox:list",
    "messages:answer",
    "messages:dismiss",
    "mentions:open",
    "items:move",
    "items:moveToVersion",
    "items:decide",
    "items:claim",
    "items:assign",
    "items:takeOver",
    "items:update",
    "items:addAttachments",
    "items:removeAttachment",
    "attachments:delete",
    "items:authority",
    "comments:post",
    "sections:publish",
    "suggestions:create",
];

const AGENT_ACTED_CHANNELS: &[&str] = &[
    "items:decide",
    "comments:post",
    "skills:save",
    "skills:setEnabled",
    "skills:archive",
    "skills:restoreVersion",
    "messages:answer",
    "messages:dismiss",
];

const ACTING_AGENT_KEY: &str = "actingAgentId";

const MCP_CLIENT_MARKED_CHANNELS: &[&str] = &["messages:answer", "messages:dismiss"];

const ACTING_MCP_CLIENT_KEY: &str = "actingMcpClient";

const PATHS_FROM_KEY: &str = "pathsFrom";

const PATHS_CHANNELS: &[&str] = &[
    "comments:post",
    "work:submitItem",
    "work:submitPlan",
    "items:update",
];

const UNAUTHENTICATED_CHANNELS: &[&str] = &["auth:signIn", "auth:acceptInvitation"];

const ADMIN_ONLY_CHANNELS: &[&str] = &[
    "people:invite",
    "people:setAdmin",
    "devices:revoke",
    "groups:save",
    "groups:delete",
    "policy:save",
    "policy:setSecret",
    "policy:clearSecret",
    "sections:publish",
    "sections:publishPreflight",
];

const NO_MACHINE_HERE: &str = "It needs the machine somebody is sitting at.";

// ── JS values the markers stand for ─────────────────────────────

/// What a one-key marker object stands for, as the bindings revive it.
enum Marker<'v> {
    /// `Map`, `Set`, `Date`: objects with no own enumerable properties.
    Opaque,
    /// A valid `Date`, which `JSON.stringify` writes as its ISO string (`$date`).
    Date(&'v str),
    /// An invalid `Date`, which `JSON.stringify` writes as `null`.
    InvalidDate,
    /// `Uint8Array` and `Buffer`: their indices are their own properties.
    Bytes(&'v [Value], bool),
    BigInt(&'v str),
    /// `undefined`, a number, a string with a lone surrogate: primitives `eo_js` reads.
    Primitive,
}

fn marker(o: &Map<String, Value>) -> Option<Marker<'_>> {
    let (tag, inner) = o.iter().next().filter(|_| o.len() == 1)?;
    Some(match (tag.as_str(), inner) {
        ("$map" | "$set", _) => Marker::Opaque,
        ("$date", Value::String(s)) if s == "Invalid" => Marker::InvalidDate,
        ("$date", Value::String(s)) => Marker::Date(s),
        ("$bytes", Value::Array(a)) => Marker::Bytes(a, false),
        ("$buffer", Value::Array(a)) => Marker::Bytes(a, true),
        ("$bigint", Value::String(s)) => Marker::BigInt(s),
        ("$undefined" | "$num" | "$utf16", _) => Marker::Primitive,
        _ => return None,
    })
}

/// `payload !== null && typeof payload === "object"`, and `Array.isArray(payload)`.
fn is_object(payload: &Value) -> Option<bool> {
    match payload {
        Value::Array(_) => Some(true),
        Value::Object(o) => match marker(o) {
            Some(Marker::Primitive | Marker::BigInt(_)) => None,
            _ => Some(false),
        },
        _ => None,
    }
}

/// `{ ...payload }`: its own enumerable properties, an array's and bytes' by index.
fn spread(payload: &Value) -> Map<String, Value> {
    let indexed = |a: &[Value]| {
        a.iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v.clone()))
            .collect()
    };
    match payload {
        Value::Array(a) => indexed(a),
        Value::Object(o) => match marker(o) {
            None => o.clone(),
            Some(Marker::Bytes(a, _)) => indexed(a),
            Some(_) => Map::new(),
        },
        _ => Map::new(),
    }
}

/// A template literal's `${value}`.
fn tpl(value: &Value) -> String {
    match value.as_object().and_then(marker) {
        Some(Marker::Opaque) if value.get("$map").is_some() => "[object Map]".into(),
        Some(Marker::Opaque) => "[object Set]".into(),
        Some(Marker::BigInt(s)) => s.to_owned(),
        Some(Marker::Bytes(a, _)) => Js::of(&Value::Array(a.to_vec())).to_js_string(),
        _ => Js::of(value).to_js_string(),
    }
}

/// `JSON.stringify(value)` into `out`; false where it writes nothing (`undefined`).
fn write_json(value: &Value, out: &mut String) -> Result<bool, String> {
    if let Some(m) = value.as_object().and_then(marker) {
        match m {
            Marker::Opaque => out.push_str("{}"),
            Marker::Date(iso) => write_string(&iso.encode_utf16().collect::<Vec<_>>(), out),
            Marker::InvalidDate => out.push_str("null"),
            Marker::BigInt(_) => {
                return Err("TypeError: Do not know how to serialize a BigInt".into());
            }
            Marker::Bytes(a, true) => {
                let data = Value::Array(a.to_vec());
                write_json(&json!({ "type": "Buffer", "data": data }), out)?;
            }
            Marker::Bytes(a, false) => {
                let indexed: Map<String, Value> = spread(&Value::Array(a.to_vec()));
                write_json(&Value::Object(indexed), out)?;
            }
            Marker::Primitive => return write_primitive(&Js::of(value), out),
        }
        return Ok(true);
    }
    match value {
        Value::Array(a) => {
            out.push('[');
            for (i, item) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                if !write_json(item, out)? {
                    out.push_str("null");
                }
            }
            out.push(']');
        }
        Value::Object(o) => {
            out.push('{');
            let mut first = true;
            for (k, inner) in o {
                let mut field = String::new();
                if write_json(inner, &mut field)? {
                    if !first {
                        out.push(',');
                    }
                    first = false;
                    write_string(&k.encode_utf16().collect::<Vec<_>>(), out);
                    out.push(':');
                    out.push_str(&field);
                }
            }
            out.push('}');
        }
        _ => return write_primitive(&Js::of(value), out),
    }
    Ok(true)
}

fn write_primitive(value: &Js<'_>, out: &mut String) -> Result<bool, String> {
    match value.kind() {
        Kind::Undefined => return Ok(false),
        Kind::Null => out.push_str("null"),
        Kind::Bool(b) => out.push_str(if b { "true" } else { "false" }),
        Kind::Number(n) if n.is_finite() => out.push_str(&number_to_string(n)),
        Kind::Number(_) => out.push_str("null"),
        Kind::String(u) => write_string(&u, out),
        Kind::Array(_) | Kind::Object(_) => out.push_str("{}"),
    }
    Ok(true)
}

/// A JSON string as `JSON.stringify` writes it, lone surrogates escaped.
fn write_string(units: &[u16], out: &mut String) {
    out.push('"');
    for c in char::decode_utf16(units.iter().copied()) {
        match c {
            Ok('"') => out.push_str("\\\""),
            Ok('\\') => out.push_str("\\\\"),
            Ok('\u{8}') => out.push_str("\\b"),
            Ok('\u{c}') => out.push_str("\\f"),
            Ok('\n') => out.push_str("\\n"),
            Ok('\r') => out.push_str("\\r"),
            Ok('\t') => out.push_str("\\t"),
            Ok(c) if u32::from(c) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            Ok(c) => out.push(c),
            Err(e) => out.push_str(&format!("\\u{:04x}", e.unpaired_surrogate())),
        }
    }
    out.push('"');
}

/// `utf8Length`: the UTF-8 bytes of a string, counted by its code units. `JSON.stringify`
/// escapes every lone surrogate, so the text it writes is well formed and its UTF-8 is a
/// Rust string's bytes.
#[expect(
    clippy::cast_precision_loss,
    reason = "a string's length is below 2^53"
)]
fn utf8_length(text: &str) -> f64 {
    text.len() as f64
}

fn refusal(message: String) -> Value {
    json!({ "ok": false, "error": { "message": message } })
}

// ── The exports ─────────────────────────────────────────────────

/// Port of `ipcRequestBytes` (`packages/core/src/ipc.ts:508`).
pub fn ipc_request_bytes(payload: Value) -> Result<f64, String> {
    let mut json = String::new();
    // `undefined` for a `z.void()` channel, which sends nothing at all.
    Ok(if write_json(&payload, &mut json)? {
        utf8_length(&json)
    } else {
        0.0
    })
}

/// Port of `isMachineChannel` (`packages/core/src/ipc.ts:8091`).
pub fn is_machine_channel(channel: String) -> Result<bool, String> {
    Ok(MACHINE_CHANNELS.contains(&channel.as_str()))
}

/// Port of `machineOnlyRefusal` (`packages/core/src/ipc.ts:8108`).
pub fn machine_only_refusal(channel: Value) -> Result<Value, String> {
    Ok(json!({
        "ok": false,
        "error": {
            "code": "machine-only",
            "message": format!("\"{}\" is not available on a server. {NO_MACHINE_HERE}", tpl(&channel)),
        },
    }))
}

/// Port of `sectionLockedRefusal` (`packages/core/src/ipc.ts:8127`).
pub fn section_locked_refusal(lock: Value) -> Result<Value, String> {
    let message = sections::section_locked_message(lock.clone())?;
    Ok(
        json!({ "ok": false, "error": { "code": "section-locked", "message": message, "lock": lock } }),
    )
}

/// Port of `isDesktopOnlyChannel` (`packages/core/src/ipc.ts:8200`).
pub fn is_desktop_only_channel(channel: String) -> Result<bool, String> {
    Ok(DESKTOP_ONLY_CHANNELS.contains(&channel.as_str()))
}

/// Port of `notADesktopRefusal` (`packages/core/src/ipc.ts:8205`).
pub fn not_a_desktop_refusal(channel: String) -> Result<Value, String> {
    Ok(refusal(format!(
        "\"{channel}\" is something only a desktop signed in to this organisation asks, and this request did not come from one. \
         Answer the message in EO's Inbox, or sign the desktop in to this organisation again."
    )))
}

/// Port of `isDeviceScopedChannel` (`packages/core/src/ipc.ts:8217`).
pub fn is_device_scoped_channel(channel: String) -> Result<bool, String> {
    Ok(DEVICE_SCOPED_CHANNELS.contains(&channel.as_str()))
}

/// Port of `withDeviceIdentity` (`packages/core/src/ipc.ts:8238`).
pub fn with_device_identity(
    channel: String,
    payload: Value,
    device_id: String,
) -> Result<Value, String> {
    if !is_device_scoped_channel(channel)? || is_object(&payload).is_none() {
        return Ok(payload);
    }
    let mut out = spread(&payload);
    out.insert("deviceId".into(), Value::String(device_id));
    Ok(Value::Object(out))
}

/// Port of `isActorScopedChannel` (`packages/core/src/ipc.ts:8339`).
pub fn is_actor_scoped_channel(channel: String) -> Result<bool, String> {
    Ok(ACTOR_SCOPED_CHANNELS.contains(&channel.as_str()))
}

/// Port of `withActingDevice` (`packages/core/src/ipc.ts:8360`).
pub fn with_acting_device(
    channel: String,
    payload: Value,
    device_id: Option<String>,
) -> Result<Value, String> {
    if !is_actor_scoped_channel(channel)? {
        return Ok(payload);
    }
    let device_id = device_id.map_or(Value::Null, Value::String);
    if is_object(&payload).is_some() {
        let mut out = spread(&payload);
        out.insert("actingDeviceId".into(), device_id);
        return Ok(Value::Object(out));
    }
    // Every one of these channels takes an object, and three of them default an absent
    // payload to `{}` — so a caller that sent nothing still has to be stamped.
    Ok(if Js::of(&payload).is_undefined() {
        json!({ "actingDeviceId": device_id })
    } else {
        payload
    })
}

/// `payload !== null && typeof payload === "object" && !Array.isArray(payload)`.
fn is_record(payload: &Value) -> bool {
    is_object(payload) == Some(false)
}

/// Port of `withMcpClient` (`packages/core/src/ipc.ts:8408`).
pub fn with_mcp_client(channel: String, payload: Value) -> Result<Value, String> {
    if !MCP_CLIENT_MARKED_CHANNELS.contains(&channel.as_str()) || !is_record(&payload) {
        return Ok(payload);
    }
    let mut out = spread(&payload);
    out.insert(ACTING_MCP_CLIENT_KEY.into(), Value::Bool(true));
    Ok(Value::Object(out))
}

/// Port of `isAgentActedChannel` (`packages/core/src/ipc.ts:8414`).
pub fn is_agent_acted_channel(channel: String) -> Result<bool, String> {
    Ok(AGENT_ACTED_CHANNELS.contains(&channel.as_str()))
}

/// Port of `withActingAgent` (`packages/core/src/ipc.ts:8428`).
pub fn with_acting_agent(
    channel: String,
    payload: Value,
    agent_id: Option<String>,
) -> Result<Value, String> {
    if !is_record(&payload) {
        return Ok(payload);
    }
    let mut rest = spread(&payload);
    rest.shift_remove(ACTING_AGENT_KEY);
    // And any claim to a place files may be read from (EO-700), and to be an outside MCP
    // client (EO-918): the door's to say, never the caller's.
    rest.shift_remove(PATHS_FROM_KEY);
    rest.shift_remove(ACTING_MCP_CLIENT_KEY);
    if let Some(agent_id) = agent_id {
        if is_agent_acted_channel(channel)? {
            rest.insert(ACTING_AGENT_KEY.into(), Value::String(agent_id));
        }
    }
    Ok(Value::Object(rest))
}

/// Port of `withPathsFrom` (`packages/core/src/ipc.ts:8449`).
pub fn with_paths_from(channel: String, payload: Value, from: Value) -> Result<Value, String> {
    if !PATHS_CHANNELS.contains(&channel.as_str()) || !is_record(&payload) {
        return Ok(payload);
    }
    let mut out = spread(&payload);
    out.insert(PATHS_FROM_KEY.into(), from);
    Ok(Value::Object(out))
}

/// Port of `withoutWorkClaim` (`packages/core/src/ipc.ts:8480`).
pub fn without_work_claim(channel: String, payload: Value) -> Result<Value, String> {
    if channel != "auth:signIn" || is_object(&payload).is_none() {
        return Ok(payload);
    }
    let mut out = spread(&payload);
    out.insert("runsWork".into(), Value::Bool(false));
    Ok(Value::Object(out))
}

/// Port of `notADeviceRefusal` (`packages/core/src/ipc.ts:8495`).
pub fn not_a_device_refusal(channel: String) -> Result<Value, String> {
    Ok(refusal(format!(
        "\"{channel}\" is something a signed-in device asks on its own behalf, and this request came from a key that is not one. \
         Sign a desktop in to this organisation and let it ask."
    )))
}

/// Port of `isUnauthenticatedChannel` (`packages/core/src/ipc.ts:8529`).
pub fn is_unauthenticated_channel(channel: String) -> Result<bool, String> {
    Ok(UNAUTHENTICATED_CHANNELS.contains(&channel.as_str()))
}

/// Port of `isAdminOnlyChannel` (`packages/core/src/ipc.ts:8594`).
pub fn is_admin_only_channel(channel: String) -> Result<bool, String> {
    Ok(ADMIN_ONLY_CHANNELS.contains(&channel.as_str()))
}

/// Port of `notAnAdminRefusal` (`packages/core/src/ipc.ts:8605`).
pub fn not_an_admin_refusal(channel: String) -> Result<Value, String> {
    Ok(refusal(format!(
        "\"{channel}\" is something only an administrator of this EO server may do."
    )))
}

/// Port of `pushWireChannel` (`packages/core/src/ipc.ts:8843`).
pub fn push_wire_channel(push_channel: Value) -> Result<String, String> {
    Ok(format!("push:{}", tpl(&push_channel)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_the_bytes_json_takes() {
        assert_eq!(ipc_request_bytes(json!({ "$undefined": true })), Ok(0.0));
        assert_eq!(ipc_request_bytes(json!({ "a": "é" })), Ok(10.0));
        assert_eq!(
            ipc_request_bytes(
                json!({ "a": { "$undefined": true }, "b": [{ "$undefined": true }] })
            ),
            Ok(12.0)
        );
        assert_eq!(
            ipc_request_bytes(json!({ "s": { "$set": [1] }, "n": { "$num": "NaN" } })),
            Ok(17.0)
        );
        assert_eq!(ipc_request_bytes(json!({ "$utf16": [0xd800] })), Ok(8.0));
        assert_eq!(ipc_request_bytes(json!("😀")), Ok(6.0));
        assert!(ipc_request_bytes(json!({ "$bigint": "1" })).is_err());
    }

    #[test]
    fn stamps_objects_and_leaves_the_rest() {
        let ch = || "record:work".to_owned();
        assert_eq!(
            with_device_identity(ch(), json!({ "deviceId": "x", "a": 1 }), "d".into()),
            Ok(json!({ "deviceId": "d", "a": 1 }))
        );
        assert_eq!(
            with_device_identity(ch(), json!([7]), "d".into()),
            Ok(json!({ "0": 7, "deviceId": "d" }))
        );
        assert_eq!(
            with_device_identity(ch(), json!({ "$set": [1] }), "d".into()),
            Ok(json!({ "deviceId": "d" }))
        );
        assert_eq!(
            with_device_identity(ch(), json!("s"), "d".into()),
            Ok(json!("s"))
        );
        assert_eq!(
            with_device_identity("x".into(), json!({}), "d".into()),
            Ok(json!({}))
        );
        assert_eq!(
            with_acting_device("people:me".into(), json!({ "$undefined": true }), None),
            Ok(json!({ "actingDeviceId": null }))
        );
        assert_eq!(
            with_acting_device("people:me".into(), Value::Null, None),
            Ok(Value::Null)
        );
        assert_eq!(
            with_mcp_client("messages:answer".into(), json!([1])),
            Ok(json!([1]))
        );
        assert_eq!(
            with_acting_agent(
                "items:decide".into(),
                json!({ "actingAgentId": "x", "pathsFrom": 1, "b": 2 }),
                Some("a".into())
            ),
            Ok(json!({ "b": 2, "actingAgentId": "a" }))
        );
        assert_eq!(
            with_acting_agent(
                "items:list".into(),
                json!({ "actingMcpClient": true }),
                Some("a".into())
            ),
            Ok(json!({}))
        );
        assert_eq!(
            with_paths_from(
                "items:update".into(),
                json!({ "$map": [] }),
                json!({ "kind": "anywhere" })
            ),
            Ok(json!({ "pathsFrom": { "kind": "anywhere" } }))
        );
        assert_eq!(
            without_work_claim("auth:signIn".into(), json!({ "runsWork": true })),
            Ok(json!({ "runsWork": false }))
        );
    }

    #[test]
    fn lists_and_refusals() {
        assert_eq!(is_machine_channel("canvas:open".into()), Ok(true));
        assert_eq!(is_machine_channel("items:list".into()), Ok(false));
        assert_eq!(is_admin_only_channel("groups:save".into()), Ok(true));
        assert_eq!(is_unauthenticated_channel("auth:signIn".into()), Ok(true));
        assert_eq!(
            is_desktop_only_channel("record:handleMessageFor".into()),
            Ok(true)
        );
        assert_eq!(
            push_wire_channel(json!("navigate")),
            Ok("push:navigate".into())
        );
        assert_eq!(
            push_wire_channel(json!({ "$map": [] })),
            Ok("push:[object Map]".into())
        );
        assert_eq!(
            machine_only_refusal(json!("canvas:open")),
            Ok(
                json!({ "ok": false, "error": { "code": "machine-only", "message": "\"canvas:open\" is not available on a server. It needs the machine somebody is sitting at." } })
            )
        );
        assert!(section_locked_refusal(Value::Null).is_err());
        let refused = section_locked_refusal(
            json!({ "locked": true, "section": "agents", "publishedBy": null }),
        );
        assert_eq!(
            refused.map(|r| r["error"]["code"].clone()),
            Ok(json!("section-locked"))
        );
    }
}
