//! EO's developer pack in Rust (rust/W8.md, "What shapes it"): its own crate beside `eo-core`,
//! which does not depend on it (invariant 13, `rust/eo-core/tests/pack_boundary.rs`).
//!
//! What the pack contributes as data is here ([`registry`]), folded by the core through the
//! [`Pack`] trait. What it contributes as code — its kinds' methods, its runners, its posters,
//! its scheduling hooks, its `resolveNextState`, its schemas — is still
//! `apps/desktop/src/main/packs/developer`'s TypeScript, reached over the pack link (`NodePack`)
//! by the trait's defaults; each P slice ports one part here, one subdirectory each, and replaces
//! one default.

use eo_core::pack::{Contribution, Pack, PackConnector, WorkspaceKindVerifiers};

pub mod registry;

/// The developer pack, as the composition root installs it.
#[derive(Debug, Default, Clone, Copy)]
pub struct DeveloperPack;

impl Pack for DeveloperPack {
    fn id(&self) -> &str {
        "developer"
    }

    fn registry(&self) -> Contribution {
        Contribution {
            roles: &registry::ROLES,
            builtins: &registry::BUILTINS,
            item_types: registry::item_types(),
            packs: &registry::PACKS,
            entry_rule_kinds: &registry::ENTRY_RULE_KINDS,
        }
    }

    fn kinds(&self) -> &'static [WorkspaceKindVerifiers] {
        &registry::WORKSPACE_KINDS
    }

    fn connectors(&self) -> &'static [PackConnector] {
        &registry::CONNECTORS
    }

    fn builtin_runners(&self) -> &'static [&'static str] {
        &registry::BUILTIN_RUNNERS
    }

    fn posters(&self) -> &'static [&'static str] {
        &registry::POSTERS
    }

    fn brief_renderers(&self) -> &'static [&'static str] {
        &registry::BRIEF_RENDERERS
    }

    fn dispatch_gate(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use eo_core::pack::{Pack, fold, install_once};
    use eo_core::ported::registry::{development_prompts_dir, load_role_prompt};

    use super::*;

    #[test]
    fn the_pack_folds_over_the_core() {
        let folded = fold(&[&DeveloperPack]).expect("the developer pack folds");
        assert_eq!(folded.packs_installed, ["developer"]);
        assert_eq!(
            folded
                .builtins
                .iter()
                .map(|builtin| builtin.action)
                .collect::<Vec<_>>(),
            [
                "wait_until",
                "create_worktree",
                "index_repository",
                "open_pull_request",
                "watch_pull_request",
                "reply_on_pull_request"
            ]
        );
        assert!(folded.dispatch_gate);
        for role in &folded.roles {
            for action in role.actions {
                assert!(!action.results.is_empty());
                assert!(role.schemas.contains(&action.action));
            }
        }
        assert_eq!(
            fold(&[&DeveloperPack, &DeveloperPack]).err().as_deref(),
            Some(
                "The \"developer\" and \"developer\" packs both supply the hook \"dispatchGate\"; only one may, so EO cannot compose an engine from both."
            )
        );
    }

    #[test]
    fn the_development_prompts_are_where_the_backend_reads_them() {
        install_once(|| vec![Box::new(DeveloperPack) as Box<dyn Pack>]);
        let entry =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/desktop/out/shell/index.js");
        let dir = development_prompts_dir(&entry);
        for role in &registry::ROLES {
            let prompt = load_role_prompt(&dir, role.slug).expect("the prompt is readable");
            assert!(prompt.is_some_and(|text| !text.is_empty()), "{}", role.slug);
        }
        assert_eq!(load_role_prompt(&dir, "qa"), Ok(None));
    }
}
