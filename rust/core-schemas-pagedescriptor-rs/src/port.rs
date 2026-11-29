//! The Rust port of `packages/core/src/schemas/pageDescriptor.ts`: where an assist turn was
//! asked from, and the closed table of routes it can resolve.
//!
//! The schema stays in TypeScript; these are the functions the file exports, bar
//! `changesComparedOf`, which takes a function and stays in JS. The values are read with JS
//! semantics (`eo_js`), so an input the types never promised answers as the original does.

#![forbid(unsafe_code)]

use eo_js::{Js, is_js_whitespace, number_to_string};
use serde_json::{Map, Value, json};

/// The address of one proposed item (EO-408).
const PROPOSED_ITEM_ROUTE: &str = "/proposals/:messageId/:index";
/// The address of a pipeline's Changes view (EO-524).
const PIPELINE_CHANGES_ROUTE: &str = "/pipelines/:pipelineId/changes";
/// The query parameter naming a Changes view on this machine's edits.
const CHANGES_LOCAL_PARAM: &str = "local";
/// The chat layout's home.
const CHAT_HOME_ROUTE: &str = "/chat";
/// What marks the canvas's own window (EO-383), in the URL's query.
const CANVAS_WINDOW_SEARCH: &str = "window=canvas";

/// One row of `ASSIST_PAGE_ROUTES`: route, param, key, implied.
type Route = (&'static str, Option<&'static str>, &'static str, bool);

/// `ASSIST_PAGE_ROUTES`, in its order: the more specific path of each pair first.
const ASSIST_PAGE_ROUTES: [Route; 16] = [
    ("/items/:itemId/runs", Some("itemId"), "item", false),
    ("/items/:itemId", Some("itemId"), "item", false),
    (PROPOSED_ITEM_ROUTE, Some("messageId"), "proposal", false),
    (
        PIPELINE_CHANGES_ROUTE,
        Some("pipelineId"),
        "pipelineChanges",
        false,
    ),
    (
        "/pipelines/:pipelineId",
        Some("pipelineId"),
        "pipeline",
        false,
    ),
    ("/project", Some("pipelineId"), "pipeline", true),
    ("/jobs/:jobId", None, "jobs", false),
    ("/jobs", None, "jobs", false),
    ("/items", None, "items", false),
    ("/inbox", None, "inbox", false),
    ("/archive", None, "archive", false),
    ("/mentions", None, "mentions", false),
    ("/agents", None, "agents", false),
    ("/agent-tools", None, "agent-tools", false),
    ("/gallery", None, "gallery", false),
    ("/settings", None, "settings", false),
];

/// A route row as the object the original's table holds.
fn route_value(&(route, param, key, implied): &Route) -> Value {
    let mut out = json!({ "route": route, "param": param, "key": key });
    if implied {
        out["implied"] = Value::Bool(true);
    }
    out
}

/// JS `encodeURIComponent` for a well-formed string. (Copied from `rust/core-identity-rs`.)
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

/// One `%XX` at `i`, as `Decode` reads it. (Copied from `rust/core-identity-rs`.)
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

/// JS `decodeURIComponent`: `Err` where it throws a `URIError`. (Copied from
/// `rust/core-identity-rs`.)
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
        std::str::from_utf8(&octets).map_err(|_| MALFORMED)?;
        out.extend_from_slice(&octets);
    }
    String::from_utf8(out).map_err(|_| MALFORMED.into())
}

/// Port of `proposedItemPath` (`packages/core/src/schemas/pageDescriptor.ts:83`).
pub fn proposed_item_path(message_id: String, index: f64) -> Result<String, String> {
    Ok(format!(
        "/proposals/{}/{}",
        encode_uri_component(&message_id),
        number_to_string(index)
    ))
}

/// Port of `pipelineChangesPath` (`packages/core/src/schemas/pageDescriptor.ts:116`).
pub fn pipeline_changes_path(pipeline_id: String, compared: Value) -> Result<String, String> {
    let fallback = json!({ "kind": "versions", "from": null, "to": null });
    let compared = Js::of(&compared);
    let compared = if compared.is_undefined() {
        Js::of(&fallback)
    } else {
        compared
    };
    let path = format!("/pipelines/{}/changes", encode_uri_component(&pipeline_id));
    if compared.get("kind")?.is_str("local") {
        return Ok(format!("{path}?{CHANGES_LOCAL_PARAM}"));
    }
    let mut query = Vec::new();
    for name in ["from", "to"] {
        let value = compared.get(name)?;
        if !value.is_null() {
            query.push(format!("{name}={}", value.to_js_string()));
        }
    }
    let query = query.join("&");
    Ok(if query.is_empty() {
        path
    } else {
        format!("{path}?{query}")
    })
}

/// Port of `changesShown` (`packages/core/src/schemas/pageDescriptor.ts:150`).
pub fn changes_shown(compared: Value) -> Result<Value, String> {
    let compared = Js::of(&compared);
    if compared.get("kind")?.is_str("local") {
        return Ok(json!({ "local": true, "versions": false }));
    }
    let local = compared.get("from")?.is_null() && compared.get("to")?.is_null();
    Ok(json!({ "local": local, "versions": true }))
}

/// `assistPageRouteOf`, as the row it found.
fn route_of(page: &Js<'_>) -> Result<Option<&'static Route>, String> {
    for candidate in &ASSIST_PAGE_ROUTES {
        if page.get("route")?.is_str(candidate.0) {
            return Ok(Some(candidate));
        }
    }
    Ok(None)
}

/// Port of `assistPageRouteOf` (`packages/core/src/schemas/pageDescriptor.ts:239`).
pub fn assist_page_route_of(page: Value) -> Result<Option<Value>, String> {
    Ok(route_of(&Js::of(&page))?.map(route_value))
}

/// Port of `assistPageSubjectOf` (`packages/core/src/schemas/pageDescriptor.ts:259`).
pub fn assist_page_subject_of(page: Value, implied: Option<Value>) -> Result<Value, String> {
    let page = Js::of(&page);
    let Some(&(_, Some(param), _, is_implied)) = route_of(&page)? else {
        return Ok(Value::Null);
    };
    let params = page.get("params")?;
    let implied = Js::opt(implied.as_ref());
    let mut value = params.get(param)?;
    if value.is_nullish() {
        value = Js::UNDEFINED;
        if is_implied && !implied.is_nullish() {
            let found = implied.get(param)?;
            if !found.is_nullish() {
                value = found;
            }
        }
    }
    Ok(if value.is_undefined() || value.is_str("") {
        Value::Null
    } else {
        value.to_value()
    })
}

/// `normalisePath`: trimmed, with any trailing slash removed.
fn normalise_path(pathname: &str) -> String {
    let trimmed = pathname.trim_matches(is_js_whitespace);
    let without_trailing = if trimmed.encode_utf16().count() > 1 {
        trimmed.trim_end_matches('/')
    } else {
        trimmed
    };
    if without_trailing.is_empty() {
        "/".into()
    } else {
        without_trailing.into()
    }
}

/// `matchRoute`: the parameters a pattern pulls out of a path, decoded as they are reached.
fn match_route(route: &str, path: &str) -> Result<Option<Map<String, Value>>, String> {
    let pattern: Vec<&str> = route.split('/').filter(|s| !s.is_empty()).collect();
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    if pattern.len() != segments.len() {
        return Ok(None);
    }
    let mut params = Map::new();
    for (part, actual) in pattern.iter().zip(&segments) {
        if let Some(name) = part.strip_prefix(':') {
            if actual.is_empty() {
                return Ok(None);
            }
            params.insert(name.into(), Value::String(decode_uri_component(actual)?));
            continue;
        }
        if part != actual {
            return Ok(None);
        }
    }
    Ok(Some(params))
}

/// Port of `isChatHomeRoute` (`packages/core/src/schemas/pageDescriptor.ts:319`).
pub fn is_chat_home_route(pathname: String) -> Result<bool, String> {
    Ok(normalise_path(&pathname) == CHAT_HOME_ROUTE)
}

/// Port of `isCanvasWindowSearch` (`packages/core/src/schemas/pageDescriptor.ts:339`).
pub fn is_canvas_window_search(search: String) -> Result<bool, String> {
    let search = search.strip_prefix('?').unwrap_or(&search);
    Ok(search.split('&').any(|part| part == CANVAS_WINDOW_SEARCH))
}

/// Port of `pageDescriptorFor` (`packages/core/src/schemas/pageDescriptor.ts:358`).
pub fn page_descriptor_for(pathname: String) -> Result<Value, String> {
    let path = normalise_path(&pathname);
    for (route, ..) in &ASSIST_PAGE_ROUTES {
        if let Some(params) = match_route(route, &path)? {
            return Ok(json!({ "route": route, "params": params }));
        }
    }
    Ok(json!({ "route": path, "params": {} }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_built_and_escaped() {
        assert_eq!(
            proposed_item_path("a/b".into(), 2.0).unwrap(),
            "/proposals/a%2Fb/2"
        );
        assert_eq!(
            pipeline_changes_path("p".into(), eo_js::undefined_value()).unwrap(),
            "/pipelines/p/changes"
        );
        assert_eq!(
            pipeline_changes_path("p".into(), json!({ "kind": "local" })).unwrap(),
            "/pipelines/p/changes?local"
        );
        assert_eq!(
            pipeline_changes_path(
                "p".into(),
                json!({ "kind": "versions", "from": null, "to": 3 })
            )
            .unwrap(),
            "/pipelines/p/changes?to=3"
        );
        assert!(pipeline_changes_path("p".into(), Value::Null).is_err());
        assert_eq!(
            changes_shown(json!({ "kind": "versions", "from": null, "to": null })).unwrap(),
            json!({ "local": true, "versions": true })
        );
    }

    #[test]
    fn routes_resolve_and_subjects_fall_back() {
        assert_eq!(
            page_descriptor_for(" /items/a%20b/runs/ ".into()).unwrap(),
            json!({ "route": "/items/:itemId/runs", "params": { "itemId": "a b" } })
        );
        assert!(page_descriptor_for("/items/%E0".into()).is_err());
        assert_eq!(
            page_descriptor_for("/nowhere//".into()).unwrap(),
            json!({ "route": "/nowhere", "params": {} })
        );
        let page = json!({ "route": "/project", "params": {} });
        assert_eq!(
            assist_page_subject_of(page.clone(), Some(json!({ "pipelineId": "p1" }))).unwrap(),
            json!("p1")
        );
        assert_eq!(
            assist_page_subject_of(page.clone(), None).unwrap(),
            Value::Null
        );
        assert_eq!(
            assist_page_route_of(page).unwrap(),
            Some(
                json!({ "route": "/project", "param": "pipelineId", "key": "pipeline", "implied": true })
            )
        );
        assert!(assist_page_route_of(Value::Null).is_err());
        assert!(is_chat_home_route("/chat/".into()).unwrap());
        assert!(is_canvas_window_search("?a=1&window=canvas".into()).unwrap());
    }
}
