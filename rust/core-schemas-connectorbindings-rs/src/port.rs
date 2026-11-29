//! The Rust port of `packages/core/src/schemas/connectorBindings.ts`: what a project is bound
//! to outside EO (KAN-130), and what a connector is in words (EO-314).
//!
//! The schemas stay in TypeScript; these are the functions the file exports. Values are read
//! with JS semantics (`eo_js`).

#![forbid(unsafe_code)]

use eo_js::Js;
use serde_json::{Value, json};

// recorded-literal: the constant JIRA_CONNECTOR from @eo/core
const JIRA_CONNECTOR: &str = "jira";

/// Port of `isJiraBound` (`packages/core/src/schemas/connectorBindings.ts:82`).
pub fn is_jira_bound(config: Option<Value>) -> Result<bool, String> {
    let config = Js::opt(config.as_ref());
    if config.is_nullish() {
        return Ok(false);
    }
    Ok(config.get("connectionId")?.truthy() && config.get("projectKey")?.truthy())
}

/// Port of `connectorDefinition` (`packages/core/src/schemas/connectorBindings.ts:152`):
/// `CONNECTOR_DEFINITIONS[slug] ?? { slug, label: slug, description: "", mcpServer: null }`.
///
/// The lookup is a property read on a plain object, so `__proto__` finds `Object.prototype`
/// (which has no own properties to carry). The prototype's methods (`toString`, …) are
/// functions JSON cannot carry; they fall through to the bare definition.
pub fn connector_definition(slug: String) -> Result<Value, String> {
    // recorded-literal: the constant CONNECTOR_DEFINITIONS from @eo/core
    if slug == JIRA_CONNECTOR {
        return Ok(json!({
            "slug": JIRA_CONNECTOR,
            "label": "Jira",
            "description": "reads and updates your Jira issues",
            "mcpServer": null,
        }));
    }
    if slug == "__proto__" {
        return Ok(json!({}));
    }
    Ok(json!({ "slug": slug, "label": slug, "description": "", "mcpServer": null }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bound_needs_a_site_and_a_project() {
        assert!(!is_jira_bound(None).unwrap());
        assert!(!is_jira_bound(Some(Value::Null)).unwrap());
        assert!(!is_jira_bound(Some(json!({ "connectionId": "c", "projectKey": "" }))).unwrap());
        assert!(is_jira_bound(Some(json!({ "connectionId": "c", "projectKey": "K" }))).unwrap());
    }

    #[test]
    fn definitions_name_unknown_connectors_bare() {
        assert_eq!(
            connector_definition("jira".into()).unwrap()["label"],
            "Jira"
        );
        assert_eq!(
            connector_definition("slack".into()).unwrap(),
            json!({ "slug": "slack", "label": "slack", "description": "", "mcpServer": null })
        );
        assert_eq!(connector_definition("__proto__".into()).unwrap(), json!({}));
    }
}
