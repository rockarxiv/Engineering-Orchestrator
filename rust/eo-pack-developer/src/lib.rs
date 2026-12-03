//! EO's developer pack in Rust (rust/W8.md, "What shapes it"): its own crate beside `eo-core`,
//! which does not depend on it (invariant 13, `rust/eo-core/tests/pack_boundary.rs`).
//!
//! What the pack contributes as data is here ([`registry`]), folded by the core through the
//! [`Pack`] trait. What it contributes as code is
//! `apps/desktop/src/main/packs/developer`'s TypeScript, reached over the pack link (`NodePack`)
//! by the trait's defaults, until a P slice ports one part here, one subdirectory each, and
//! replaces one default. Since P5 its scheduling hooks, `resolveNextState` and `onRunSucceeded`,
//! posters, route-limit paragraphs, section texts and boot contributions are answered here where
//! what they read is ported, and handed to Node's pack where it is not; its runners are still
//! Node's. Since R4 its roles' output schemas are data the core reads ([`output_schemas`]).

use eo_core::core::supervisor::seams::Pack as Link;
use eo_core::pack::{
    Answered, BootStep, Contribution, Pack, PackConnector, WorkspaceKindVerifiers,
};
use serde_json::Value;

pub mod registry;

// rust/W8.md P5: the pack's contributions, each answered here where what it needs is ported and
// asked of Node's pack where it is not (`answering`).
pub mod answering;
pub mod boot;
pub mod posters;
pub mod route_limits;
pub mod scheduling;
pub mod sections;
pub mod wiring;

// rust/W8.md P1a: the git kind's checkouts, its channels, and what deleting items asks of them.
pub mod workspace;

// rust/W8.md R4: its roles' output schemas, as data the core reads results by.
pub mod output_schemas;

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

    fn output_schemas(&self) -> &'static [eo_core::core::output_schemas::PackSchema] {
        output_schemas::schemas()
    }

    // ── rust/W8.md P5: the contributions answered here ──

    fn dispatch_gate_refusal(
        &self,
        connection: &rusqlite::Connection,
        item: &eo_core::ported::registry::Subject<'_>,
        step: &eo_core::ported::registry::SubjectStep<'_>,
        dependency: &mut dyn FnMut(
            &str,
        ) -> Result<
            Option<eo_core::ported::registry::GateDependency>,
            String,
        >,
    ) -> Result<Option<eo_core::ported::registry::GateRefusal>, String> {
        scheduling::refusal(connection, item, step, dependency)
    }

    fn scheduling(&self, node: &dyn Link, method: &str, args: Value) -> Answered {
        let answers = method == "answers";
        answering::native_or_node(node, "scheduling", method, args, |deps, _| {
            answers.then(|| scheduling::answers(deps))
        })
    }

    fn on_run_succeeded(&self, node: &dyn Link, args: Value) -> Answered {
        answering::native_or_node(
            node,
            "pack",
            "onRunSucceeded",
            args,
            wiring::on_run_succeeded,
        )
    }

    fn resolve_next_state(&self, node: &dyn Link, args: Value) -> Answered {
        answering::native_or_node(
            node,
            "registry",
            "resolveNextState",
            args,
            wiring::resolve_next_state,
        )
    }

    fn route_limit_notes(&self, node: &dyn Link, args: Value) -> Answered {
        answering::native_or_node(node, "routeLimit", "notes", args, |deps, args| {
            Some(Ok(route_limits::notes(deps.store, args)))
        })
    }

    fn section_texts(&self, node: &dyn Link, args: Value) -> Answered {
        answering::native_or_node(node, "context", "sections", args, sections::section_texts)
    }

    fn task_appendix(&self, node: &dyn Link, args: Value) -> Answered {
        answering::native_or_node(
            node,
            "context",
            "taskAppendix",
            args,
            sections::task_appendix,
        )
    }

    fn dependency_notes(&self, node: &dyn Link, args: Value) -> Answered {
        answering::native_or_node(
            node,
            "context",
            "dependencyNotes",
            args,
            sections::dependency_notes,
        )
    }

    // ── rust/W8.md P1a: the git kind's checkouts ──

    fn kinds_call(
        &self,
        node: &dyn Link,
        method: &str,
        args: Value,
        cancel: Option<eo_core::core::supervisor::side_call_slots::AbortSignal>,
    ) -> Answered {
        workspace::kinds_call(node, method, args, cancel)
    }

    fn item_work(&self, node: &dyn Link, method: &str, args: Value) -> Answered {
        workspace::item_work(node, method, args)
    }

    fn channels(&self) -> &'static [&'static str] {
        &workspace::channels::CHANNELS
    }

    fn answer_channel(
        &self,
        store: &std::rc::Rc<eo_core::core::store::Store>,
        channel: &str,
        payload: Option<&Value>,
    ) -> Option<eo_core::core::supervisor::seams::LocalFuture<Value>> {
        workspace::answer_channel(store, channel, payload)
    }

    fn boot(&self, store: &eo_core::core::store::Store, step: BootStep) {
        match step {
            BootStep::BeforePrompts => boot::check_git_available(),
            BootStep::BeforeSweeps => boot::retire_forge_queue_logged(store),
        }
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
