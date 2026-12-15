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
pub mod settings;
pub mod wiring;

// rust/W8.md P1a: the git kind's checkouts, its channels, and what deleting items asks of them.
pub mod workspace;

// rust/W8.md R4: its roles' output schemas, as data the core reads results by.
pub mod output_schemas;

// rust/W8.md P3a: the repository index — its switch, rows and cache, the index step, what a turn
// is lent of it, and the indexer's half of a person's press — where no binary has to run.
pub mod repository_intelligence;

// rust/W8.md P4: Jira — the outbox's channel and the pull on the core's outbound loops, the
// `jira:*` channels, and what deleting an item asks of Jira.
pub mod jira;

// rust/W8.md C4b: the demo provider's routes, which name the pack's item types.
pub mod demo;

// rust/W8.md P2a: the forge's pull requests — the `gh`/`glab` runner, opening one for an item and
// replying on one, the two builtins answered here.
pub mod forge;

// rust/W8.md LD-1: the decisions the pack briefs itself (`briefs.ts`), asked by `items:brief`.
pub mod briefs;

/// The developer pack, as the composition root installs it.
#[derive(Debug, Default, Clone, Copy)]
pub struct DeveloperPack;

/// Every contract channel the pack answers under `pack-developer`, one list per part.
static CHANNELS: std::sync::LazyLock<Vec<&'static str>> = std::sync::LazyLock::new(|| {
    [
        &workspace::channels::CHANNELS[..],
        &repository_intelligence::channels::CHANNELS[..],
        &jira::channels::CHANNELS[..],
        &forge::channels::CHANNELS[..],
    ]
    .concat()
});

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

    fn render_brief(
        &self,
        renderer: &str,
        store: std::rc::Rc<eo_core::core::store::Store>,
        context: Value,
    ) -> eo_core::core::supervisor::seams::LocalFuture<briefs::Rendered> {
        match renderer {
            briefs::APPROVE_PLAN => {
                Box::pin(std::future::ready(briefs::approve_plan(&store, &context)))
            }
            briefs::DONE_PULL_REQUEST => Box::pin(briefs::done_pull_request(store, context)),
            other => Box::pin(std::future::ready(Err(format!(
                "Pack::render_brief: the developer pack has no brief renderer {other}"
            )))),
        }
    }

    fn dispatch_gate(&self) -> bool {
        true
    }

    fn output_schemas(&self) -> &'static [eo_core::core::output_schemas::PackSchema] {
        output_schemas::schemas()
    }

    // rust/W8.md LE-2: a run's result key as a module reads it (`createRunResultKey`).
    fn run_result_key(
        &self,
        connection: &rusqlite::Connection,
        run: &Value,
        item: &Value,
    ) -> Result<Option<Value>, String> {
        wiring::run_result_key(connection, run, item)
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

    fn demo_script(&self, _node: &dyn Link, args: Value) -> Answered {
        let context = args["context"].as_str().unwrap_or_default();
        Box::pin(std::future::ready(Ok(demo::script(context))))
    }

    fn route_limit_notes(&self, node: &dyn Link, args: Value) -> Answered {
        answering::native_or_node(node, "routeLimit", "notes", args, |deps, args| {
            Some(Ok(route_limits::notes(deps.store, args)))
        })
    }

    // ── rust/W8.md P3b: the broad-search nudge, asked of the index this pack lent ──

    fn search_nudge(&self, node: &dyn Link, args: Value) -> Answered {
        repository_intelligence::search_nudge(node, args)
    }

    fn section_texts(&self, node: &dyn Link, args: Value) -> Answered {
        answering::native_or_node(node, "context", "sections", args, sections::section_texts)
    }

    fn task_appendix(&self, node: &dyn Link, args: Value) -> Answered {
        // rust/W8.md P2b: a review's framing reads the repository's template through git, so it
        // is decided on the store first and then awaited.
        if args["action"] == "review" {
            match eo_core::pack::with_supervisor_deps(|deps| {
                forge::review_appendix::prepare(deps, &args)
            }) {
                Some(Ok(Some(Ok(asking)))) => {
                    return Box::pin(async move { Ok(Value::String(asking.render().await)) });
                }
                Some(Ok(Some(Err(nothing)))) => return Box::pin(std::future::ready(Ok(nothing))),
                Some(Err(thrown)) => return Box::pin(std::future::ready(Err(thrown))),
                Some(Ok(None)) | None => return node.call("context", "taskAppendix", args, None),
            }
        }
        answering::native_or_node(
            node,
            "context",
            "taskAppendix",
            args,
            sections::task_appendix,
        )
    }

    fn dependency_notes(&self, node: &dyn Link, args: Value) -> Answered {
        // rust/W8.md LE-2: a stacked item's note names the dependency's branch, read here.
        match eo_core::pack::supervisor_store() {
            Some(store) => Box::pin(async move { sections::dependency_notes(&store, &args).await }),
            None => node.call("context", "dependencyNotes", args, None),
        }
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
        if method == "deleteJiraIssue" {
            return jira::delete_jira_issue(node, args);
        }
        if method == "deleteJiraComment" {
            return jira::delete_jira_comment(node, args);
        }
        workspace::item_work(node, method, args)
    }

    fn channels(&self) -> &'static [&'static str] {
        &CHANNELS
    }

    fn answer_channel(
        &self,
        store: &std::rc::Rc<eo_core::core::store::Store>,
        channel: &str,
        payload: Option<&Value>,
    ) -> Option<eo_core::core::supervisor::seams::LocalFuture<Value>> {
        workspace::answer_channel(store, channel, payload)
            .or_else(|| repository_intelligence::answer_channel(store, channel, payload))
            .or_else(|| jira::channels::answer_channel(store, channel, payload))
            .or_else(|| forge::channels::answer_channel(store, channel, payload))
    }

    // ── rust/W8.md P3a: the repository index ──

    fn intelligence_fingerprint(&self, node: &dyn Link, args: Value) -> Answered {
        answering::native_or_node(node, "pack", "intelligenceFingerprint", args, |deps, _| {
            Some(repository_intelligence::fingerprint(deps.store).map_err(answering::thrown))
        })
    }

    fn repository_index(&self, node: &dyn Link, method: &str, args: Value) -> Answered {
        repository_intelligence::repository_index(node, method, args)
    }

    fn run_builtin(
        &self,
        node: &dyn Link,
        args: Value,
        cancel: Option<eo_core::core::supervisor::side_call_slots::AbortSignal>,
    ) -> Answered {
        if args["action"] == repository_intelligence::INDEX_REPOSITORY_ACTION {
            return repository_intelligence::run_index_step(node, args, cancel);
        }
        // rust/W8.md LF-3: the worktree step, the shipped Delivery pipeline's first.
        if args["action"] == workspace::create_worktree_step::CREATE_WORKTREE_ACTION
            && let Some(store) = eo_core::pack::supervisor_store()
        {
            return Box::pin(async move {
                workspace::create_worktree_step::run(&store, None, &args, cancel.as_ref()).await
            });
        }
        if forge::builtins::answers(&args)
            && let Some(store) = eo_core::pack::supervisor_store()
        {
            return Box::pin(async move {
                forge::builtins::run(&store, &args, cancel.as_ref(), None).await
            });
        }
        node.call("builtins", "run", args, cancel)
    }

    // ── rust/W8.md P2b: the forge, watching ──

    fn pull_request_target_branch(&self, node: &dyn Link, args: Value) -> Answered {
        match eo_core::pack::supervisor_store() {
            Some(store) => Box::pin(async move { forge::target_branch(&store, &args).await }),
            None => node.call("forge", "targetBranch", args, None),
        }
    }

    fn forge_needs(&self, node: &dyn Link, args: Value) -> Answered {
        match eo_core::pack::supervisor_store() {
            Some(store) => Box::pin(async move { forge::channels::needs(&store, &args).await }),
            None => node.call("forge", "needs", args, None),
        }
    }

    // ── rust/W8.md P4: Jira ──

    fn outbound_loops(&self) -> &'static [&'static str] {
        &[jira::PULL_LOOP]
    }

    fn outbound(
        &self,
        context: eo_core::pack::OutboundContext,
    ) -> Result<eo_core::pack::PackOutbound, String> {
        jira::outbound(context)
    }

    fn settings(
        &self,
        store: &std::rc::Rc<eo_core::core::store::Store>,
    ) -> Option<
        eo_core::core::supervisor::seams::LocalFuture<
            eo_core::core::store::Outcome<serde_json::Map<String, Value>>,
        >,
    > {
        Some(settings::settings(std::rc::Rc::clone(store)))
    }

    fn settings_write(
        &self,
        fields: &serde_json::Map<String, Value>,
        issues: &mut Vec<String>,
    ) -> Option<eo_core::pack::SettingsWrite> {
        Some(settings::settings_write(fields, issues))
    }

    fn item_update_fields(&self) -> &'static [&'static str] {
        &jira::edit::FIELDS
    }

    fn item_update(
        &self,
        fields: &serde_json::Map<String, Value>,
    ) -> Option<eo_core::pack::ItemEdit> {
        jira::edit::item_update(fields)
    }

    fn item_update_field_kind(&self, field: &str) -> eo_core::pack::UpdateFieldKind {
        jira::edit::field_kind(field)
    }

    fn boot(&self, store: &eo_core::core::store::Store, step: BootStep) {
        match step {
            BootStep::BeforePrompts => boot::check_git_available(),
            BootStep::BeforeSweeps => boot::retire_forge_queue_logged(store),
        }
    }

    fn reached_gate_warning(
        &self,
        store: &eo_core::core::store::Store,
        item: &Value,
        dependency: &Value,
        step_id: &str,
    ) -> eo_core::core::store::Outcome<Option<String>> {
        workspace::stack_gate_warning::reached_gate_warning(store, item, dependency, step_id)
    }

    /// `if (hasJiraPullPending(db)) requestJiraPullDrain()`, after work is filed (W8 LA-1).
    fn kick_after_filing(&self, store: &eo_core::core::store::Store) -> Option<&'static str> {
        store
            .read(jira::pull::has_pull_pending)
            .unwrap_or(false)
            .then_some(jira::PULL_LOOP)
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
