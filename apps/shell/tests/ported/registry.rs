//! The registry the shell builds (src/ported/registry.rs) against the one the TypeScript backend
//! installed at start, recorded by `apps/desktop/src/main/shell/ported.registry.test.ts`.

use super::common;

use eo_shell::ported::registry;

#[test]
fn the_registry_is_the_one_the_typescript_backend_installed() {
    let recorded = common::fixture("ported-registry.json");
    assert_eq!(registry::installed_view(), recorded["view"]);
    let schemas = recorded["schemas"].as_object().expect("schemas");
    assert_eq!(schemas.len(), registry::ROLES.len());
    for role in &registry::ROLES {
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
