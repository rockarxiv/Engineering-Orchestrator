//! `workspace/branchPrefix.ts`: what goes in front of every branch EO cuts (EO-15), read once
//! from the person's git email and kept as a setting from then on.

use eo_core::core::repo::settings::{get_setting, set_setting};
use eo_core::core::store::{Outcome, Store};
use serde_json::{Value, json};

use super::git;

/// `BRANCH_PREFIX_KEY`.
pub const BRANCH_PREFIX_KEY: &str = "workspace.branchPrefix";

/// `DEFAULT_BRANCH_PREFIX`.
pub const DEFAULT_BRANCH_PREFIX: &str = "eo";

/// `sanitizeBranchPrefix(raw)`.
pub fn sanitize_branch_prefix(raw: &str) -> String {
    let without_control: String = raw
        .chars()
        .filter(|ch| {
            let code = u32::from(*ch);
            code > 0x1f && code != 0x7f
        })
        .collect();
    let lowered = without_control
        .trim_matches(eo_js::is_js_whitespace)
        .to_lowercase();
    // `/[\s~^:?*[\\]/g`
    let kept: String = lowered
        .chars()
        .filter(|ch| !eo_js::is_js_whitespace(*ch) && !"~^:?*[\\".contains(*ch))
        .collect();
    let dots = collapse(&kept, '.');
    let slashes = collapse(&dots, '/');
    slashes.trim_matches(['.', '/']).to_owned()
}

/// `.replace(/c{2,}/g, c)`.
fn collapse(text: &str, repeated: char) -> String {
    let mut out = String::with_capacity(text.len());
    let mut previous = None;
    for ch in text.chars() {
        if ch == repeated && previous == Some(repeated) {
            continue;
        }
        out.push(ch);
        previous = Some(ch);
    }
    out
}

/// `defaultBranchPrefixFromEmail(email)`.
pub fn default_branch_prefix_from_email(email: Option<&str>) -> String {
    let Some(email) = email.filter(|email| !email.is_empty()) else {
        return DEFAULT_BRANCH_PREFIX.to_owned();
    };
    let local = email.split('@').next().unwrap_or_default();
    let sanitized = sanitize_branch_prefix(local);
    if sanitized.is_empty() {
        DEFAULT_BRANCH_PREFIX.to_owned()
    } else {
        sanitized
    }
}

/// The prefix as stored, where one is.
fn stored(store: &Store) -> Outcome<Option<String>> {
    let found = store.read(|connection| {
        get_setting(connection, BRANCH_PREFIX_KEY, &json!({ "prefix": null }))
    })?;
    Ok(found
        .get("prefix")
        .and_then(Value::as_str)
        .map(str::to_owned))
}

/// `branchPrefix(db)`: the stored prefix, or one read from `git config --global user.email` and
/// stored from then on.
pub async fn branch_prefix(store: &Store) -> Outcome<String> {
    if let Some(prefix) = stored(store)? {
        return Ok(prefix);
    }
    let email = git::global_user_email().await;
    let prefix = default_branch_prefix_from_email(email.as_deref());
    set_setting(store, BRANCH_PREFIX_KEY, &json!({ "prefix": prefix }))?;
    Ok(prefix)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_prefix_is_sanitised_as_the_typescript_sanitises_it() {
        assert_eq!(sanitize_branch_prefix("  Jane.Doe "), "jane.doe");
        assert_eq!(sanitize_branch_prefix("a..b//c"), "a.b/c");
        assert_eq!(sanitize_branch_prefix("./x y~z/."), "xyz");
        assert_eq!(default_branch_prefix_from_email(Some("...@x")), "eo");
        assert_eq!(default_branch_prefix_from_email(None), "eo");
    }
}
