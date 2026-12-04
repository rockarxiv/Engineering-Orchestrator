//! The registry the shell builds (rust/eo-core/src/ported/registry.rs) against the one the TypeScript backend
//! installed at start, recorded by `apps/desktop/src/main/shell/ported.registry.test.ts`.

use super::common;

use eo_shell::ported::registry;

#[test]
fn the_registry_is_the_one_the_typescript_backend_installed() {
    let recorded = common::fixture("ported-registry.json");
    assert_eq!(registry::installed_view(), recorded["view"]);
    let schemas = recorded["schemas"].as_object().expect("schemas");
    assert_eq!(schemas.len(), registry::roles().len());
    for role in registry::roles() {
        let mut ours: Vec<&str> = role.schemas.to_vec();
        let mut theirs: Vec<&str> = schemas[role.slug]
            .as_array()
            .expect("a role's schemas")
            .iter()
            .map(|action| action.as_str().expect("an action"))
            .collect();
        ours.sort_unstable();
        theirs.sort_unstable();
        assert_eq!(ours, theirs, "{}", role.slug);
    }
}

/// The workspace kinds the shell folds (rust/eo-core/src/ported/registry.rs, `verification_of_kind`) against
/// the ones the TypeScript backend installed beside its registry, recorded by
/// `apps/desktop/src/main/shell/ported.registry.test.ts`.
#[test]
fn the_workspace_kinds_are_the_ones_the_typescript_backend_installed() {
    let recorded = common::fixture("ported-registry-kinds.json");
    let asked = recorded["asked"].as_array().expect("asked");
    assert!(!asked.is_empty());
    for case in asked {
        let slug = case["slug"].as_str().expect("a slug");
        let action = case["entryAction"].as_str();
        let ours = registry::verification_of_kind(slug, action).expect("a verification");
        assert_eq!(
            registry::kind_verification_view(&ours),
            case["verification"],
            "{slug} {action:?}"
        );
    }
    assert!(registry::verification_of_kind("git-worktree", Some("toString")).is_err());
}

/// The connectors the shell folds (rust/eo-core/src/ported/registry.rs, `connectors()`, from the developer pack's `CONNECTORS`) against the ones the
/// TypeScript backend's packs installed (`packConnectors()`), recorded by
/// `apps/desktop/src/main/shell/ported.registry.test.ts`.
#[test]
fn the_pack_connectors_are_the_ones_the_typescript_backend_installed() {
    let recorded = common::fixture("ported-registry-connectors.json");
    assert_eq!(
        serde_json::Value::Array(registry::pack_connectors_view()),
        recorded["connectors"]
    );
    for connector in registry::connectors() {
        assert!(registry::pack_connector(connector.server_name).is_some());
    }
    assert!(registry::pack_connector("github").is_none());
}
