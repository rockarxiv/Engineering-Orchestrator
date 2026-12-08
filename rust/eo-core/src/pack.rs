//! What a pack contributes to the core (rust/W8.md, "What shapes it"): the Rust `Pack` trait,
//! which mirrors `CodePack` (`apps/desktop/src/main/packs/pack.ts`), and the fold of every
//! installed pack into one registry (`foldPacks`), installed once for the process
//! (`useRegistry`, `useWorkspaceKinds`, `usePackConnectors`, `useDispatchGate`, `usePackBriefs`).
//!
//! The core never names a pack. The composition root (the shell's `main` and `eo-core-host`)
//! is the one place that does: it hands [`install`] the packs it was built with, and
//! `tests/pack_boundary.rs` holds the core's dependencies on pack crates to a checked-in
//! allowlist (invariant 13). With nothing installed the core folds to its own registry — the
//! core's `wait_until`, no roles, no types — and builds and ticks, as the TypeScript does.
//!
//! **Two kinds of contribution.** What a pack contributes as *data* — its roles and their
//! shipped actions, its builtins' declarations, its item types, its words, its entry rule
//! kinds, the kinds it ships and what each checks, its connectors, and the names of its runners,
//! posters and brief renderers — is declared by the Rust pack and folded here, where collisions
//! are refused as `foldPacks` refuses them. What a pack contributes as *code* is asked of it
//! through the trait's methods, each of which defaults to asking Node's pack over the existing
//! pack link (`call pack.<kind>.<method>`, `shell/coreLoop.ts`'s `packAnswers`): a contribution
//! the Rust pack has not ported is Node's, exactly as before, and each P slice replaces one
//! default. Which pack answers is decided per launch by `pack-developer` (`core::owns`): without
//! it every one of these calls goes to Node as it always has; with it the core asks the
//! installed Rust pack, which answers what it has ported and forwards the rest.
//!
//! **`Send + Sync`.** A pack is made on the composition root's thread and used on the core's
//! (the supervisor's actor) and by the ported channels the router answers on other threads, so
//! the installed list lives in a process-wide static. A method's future is the core's own
//! (`LocalFuture`, on the actor's single thread), and the link to Node it is handed is the
//! actor's; only the pack value itself crosses threads.

use std::sync::{LazyLock, OnceLock};

use serde_json::Value;

use crate::core::supervisor::seams::{LocalFuture, Pack as Link};
use crate::core::supervisor::side_call_slots::AbortSignal;
pub use crate::ported::registry::{
    ActionDefaults, ActionOverride, Builtin, BuiltinInput, ConnectorKind, EntryRuleKind,
    InputDefault, PackAction, PackConnector, PackConnectorOAuth, Role, ThreadReuse, Vocabulary,
    WorkspaceKindVerifiers,
};

/// What one pack call answers: the value, or the message of what it threw.
pub type Answered = LocalFuture<Result<Value, String>>;

/// What a pack writes of a `settings:set` it accepted ([`Pack::settings_write`]), on the core's
/// store.
pub type SettingsWrite =
    Box<dyn FnOnce(&crate::core::store::Store) -> crate::core::store::Outcome<()>>;

/// What a pack's half of an `items:update` did ([`Pack::item_update`]), inside the edit's
/// transaction: refused before writing anything, or written, with what EO says on the item about
/// it, in the order it is said, and the pack loop to tick now (`requestJiraPullDrain`).
pub enum ItemEdited {
    Refused(String),
    Written {
        notes: Vec<String>,
        kick: Option<&'static str>,
    },
}

/// What zod reads one of a pack's `items:update` fields as, so a field of the wrong kind is
/// refused in zod's words by whoever answers the channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateFieldKind {
    /// `z.unknown()`: whatever the pack reads.
    Unknown,
    /// `z.string().nullable().optional()`.
    NullableString,
    /// `z.boolean().optional()`.
    Boolean,
}

/// The write [`Pack::item_update`] hands back, given the edit's transaction, the item's id and
/// `Date.now()`.
pub type ItemEdit =
    Box<dyn FnOnce(&rusqlite::Connection, &str, i64) -> rusqlite::Result<ItemEdited>>;

/// What a pack adds to the registry (`CodePack.registry`, `Partial<Registry>`): its roles (with
/// the actions whose schemas each declares, its shipped actions and their defaults), the
/// functions its `builtin` steps can run, the item types it ships, its own words, and the entry
/// rule kinds it answers. Data, as the TypeScript's are; a role's schemas themselves are code
/// (zod), declared as data in [`Pack::output_schemas`] where the core can read them (R4), and
/// otherwise asked through [`Pack::output_schema`] and [`Pack::validate_result`].
#[derive(Debug, Default)]
pub struct Contribution {
    pub roles: &'static [Role],
    pub builtins: &'static [Builtin],
    /// `ItemTypeEntry`s as `toRegistryView` writes them, each keyed by its `packSlug:slug`.
    pub item_types: Vec<Value>,
    pub packs: &'static [Vocabulary],
    pub entry_rule_kinds: &'static [EntryRuleKind],
}

/// An installed pack (`CodePack`).
///
/// The data methods default to contributing nothing; the code methods default to asking Node's
/// pack over the link, as `call pack.<kind>.<method>` (the `kind` and `method` the core asks are
/// passed through unchanged, so a default is exactly what the core asked before R1).
pub trait Pack: Send + Sync {
    /// `CodePack.id`: how the pack is named in a collision, and nowhere else.
    fn id(&self) -> &str;

    // ── What a pack contributes as data, folded at composition ──────────────────────────────

    /// `CodePack.registry`.
    fn registry(&self) -> Contribution {
        Contribution::default()
    }

    /// `CodePack.kinds`, as the fold and a screen see them: each kind's slug and what each of its
    /// verifiers says it checks (`useWorkspaceKinds`, `verificationOfKind`).
    fn kinds(&self) -> &'static [WorkspaceKindVerifiers] {
        &[]
    }

    /// `CodePack.connectors` (`usePackConnectors`).
    fn connectors(&self) -> &'static [PackConnector] {
        &[]
    }

    /// The keys of `CodePack.builtins`: the actions this pack's runners run.
    fn builtin_runners(&self) -> &'static [&'static str] {
        &[]
    }

    /// The keys of `CodePack.posters`: the names an action override may use.
    fn posters(&self) -> &'static [&'static str] {
        &[]
    }

    /// The ids of `CodePack.briefRenderers` (`usePackBriefs`).
    fn brief_renderers(&self) -> &'static [&'static str] {
        &[]
    }

    /// One of [`Pack::brief_renderers`]' `render` (`DecisionBriefRenderer`, EO-828, rust/W8.md
    /// LD-1), asked by `items:brief` (`core::channels::item_brief`) with the renderer's id, the
    /// store and `DecisionBriefContext` (`{ item, step, templateStepId, cameFrom }`): the parts it
    /// computes, `None` for a decision that is not its own, or the message of what it threw,
    /// which the brief says. A pack that names a renderer answers for it; the default says it
    /// does not, naming this method, so the brief says so rather than going quiet.
    fn render_brief(
        &self,
        renderer: &str,
        _store: std::rc::Rc<crate::core::store::Store>,
        _context: Value,
    ) -> LocalFuture<Result<Option<Vec<Value>>, String>> {
        let message = format!(
            "Pack::render_brief: the {} pack names the brief renderer {renderer} and does not render it",
            self.id()
        );
        Box::pin(std::future::ready(Err(message)))
    }

    /// Whether the pack supplies `dispatchGate` (`PACK_HOOKS`), the one hook a pack may supply.
    fn dispatch_gate(&self) -> bool {
        false
    }

    /// The output schemas its roles declare (`RoleEntry.schemasByAction`), as data: the document
    /// each hands a provider, and the schema itself where the core can read it (rust/W8.md R4,
    /// `core::output_schemas`). A schema a role declares that is not here is Node's to answer.
    fn output_schemas(&self) -> &'static [crate::core::output_schemas::PackSchema] {
        &[]
    }

    /// The `dispatchGate` itself (`createDispatchGate`), asked synchronously of the pack whose
    /// [`Pack::dispatch_gate`] says it supplies one: why `step` may not run on `item` yet, or
    /// none. `dependency` reads what the gate asks of the item an item's branch is stacked on, as
    /// the caller reads its rows (rust/W8.md P5: the gate moved into the pack from
    /// `ported::registry`, whose `gate_refusal` asks it here).
    fn dispatch_gate_refusal(
        &self,
        _connection: &rusqlite::Connection,
        _item: &crate::ported::registry::Subject<'_>,
        _step: &crate::ported::registry::SubjectStep<'_>,
        _dependency: &mut dyn FnMut(
            &str,
        ) -> Result<
            Option<crate::ported::registry::GateDependency>,
            String,
        >,
    ) -> Result<Option<crate::ported::registry::GateRefusal>, String> {
        Ok(None)
    }

    /// `CodePack`'s reading of which declared result a finished run produced
    /// (`createRunResultKey`, EO-710), for a module reading an item's runs (`ctx.runs()`) and the
    /// run that moved it (`ctx.run.cameFrom`): `Ok(None)` where the pack has no opinion, and the
    /// key the run reported is read instead. Read on the caller's open connection, as the
    /// registry is. rust/W8.md LE-2.
    fn run_result_key(
        &self,
        _connection: &rusqlite::Connection,
        _run: &Value,
        _item: &Value,
    ) -> Result<Option<Value>, String> {
        Ok(None)
    }

    // ── What a pack does, asked of Node's pack until a P slice ports it ────────────────────

    /// `CodePack.kinds`' methods (`kinds.prepare/attach/verify/artifacts/release/releaseStale/
    /// referenceCheckout/syncIndexAtHandover`). P1a, P1b.
    fn kinds_call(
        &self,
        node: &dyn Link,
        method: &str,
        args: Value,
        cancel: Option<AbortSignal>,
    ) -> Answered {
        node.call("kinds", method, args, cancel)
    }

    /// The scheduling hooks for one tick: each item's kind's `capacityKeyOf` and the
    /// `dispatchGate` (`scheduling.answers`). P1a, P5.
    fn scheduling(&self, node: &dyn Link, method: &str, args: Value) -> Answered {
        node.call("scheduling", method, args, None)
    }

    /// `CodePack.wiring.onRunSucceeded` (`pack.onRunSucceeded`), with the posters it calls. P5.
    fn on_run_succeeded(&self, node: &dyn Link, args: Value) -> Answered {
        node.call("pack", "onRunSucceeded", args, None)
    }

    /// `CodePack.wiring.resolveNextState` (`registry.resolveNextState`). P5.
    fn resolve_next_state(&self, node: &dyn Link, args: Value) -> Answered {
        node.call("registry", "resolveNextState", args, None)
    }

    /// The document a role's schema hands a provider for an action no role defined for itself
    /// (`schemasByAction`, composed for `intake` and `refine` from the project's types):
    /// `registry.outputSchemaFor`.
    fn output_schema(&self, node: &dyn Link, args: Value) -> Answered {
        node.call("registry", "outputSchemaFor", args, None)
    }

    /// A result held to a role's schema (`schemasByAction`'s `parse`, zod's), with the refine
    /// graph's check: `registry.validateActionResult`.
    fn validate_result(&self, node: &dyn Link, args: Value) -> Answered {
        node.call("registry", "validateActionResult", args, None)
    }

    /// `CodePack.builtins`: a pack's own function run (`builtins.run`). P2a, P5.
    fn run_builtin(&self, node: &dyn Link, args: Value, cancel: Option<AbortSignal>) -> Answered {
        node.call("builtins", "run", args, cancel)
    }

    /// The branch an item's pull request is, or will be, opened against (`forge.targetBranch`:
    /// the developer pack's `pullRequestTargetBranch`, EO-709), or null: what a module's item read
    /// says it targets. P2b.
    fn pull_request_target_branch(&self, node: &dyn Link, args: Value) -> Answered {
        node.call("forge", "targetBranch", args, None)
    }

    /// The needs check's forge CLI lines (`forge.needs`: `gallery/forgeNeeds.ts`' `forgeLine` over
    /// `forge:detect`, EO-663): one per git repository of `{ projectId }`, none where the project
    /// has none attached, when the core's gallery reads a design that opens pull requests. P2b.
    fn forge_needs(&self, node: &dyn Link, args: Value) -> Answered {
        node.call("forge", "needs", args, None)
    }

    /// `CodePack.routeLimitNotes` (`routeLimit.notes`): each of the pack's paragraphs as it said
    /// it, a string, `null` or `{ failed }`; which go into the hold's comment is the core's
    /// (`route_limit_note_lines`, R3). P5.
    fn route_limit_notes(&self, node: &dyn Link, args: Value) -> Answered {
        node.call("routeLimit", "notes", args, None)
    }

    /// The broad-search nudge of a turn's repository server (`search.nudge`). P3b.
    fn search_nudge(&self, node: &dyn Link, args: Value) -> Answered {
        node.call("search", "nudge", args, None)
    }

    /// The demo provider's route for an assembled context, whose answers name the pack's item
    /// types (`demo.script`, `demoScriptFor`). C4b.
    fn demo_script(&self, node: &dyn Link, args: Value) -> Answered {
        node.call("demo", "script", args, None)
    }

    /// What deleting items asks of the pack's checkouts and Jira (`items.heldWorktrees/
    /// removeWorktree/releaseReferenceCheckouts/deleteJiraIssue`), and deleting a comment of Jira
    /// (`items.deleteJiraComment`). P1a, P4, W8 C2.
    fn item_work(&self, node: &dyn Link, method: &str, args: Value) -> Answered {
        node.call("items", method, args, None)
    }

    /// The repository index around the claim the core holds (`repositoryIndex.prepare/finish`).
    /// P3a.
    fn repository_index(&self, node: &dyn Link, method: &str, args: Value) -> Answered {
        node.call("repositoryIndex", method, args, None)
    }

    /// The pack's section renderers (`CodePack.sectionRenderers`, KAN-161), each asked for its
    /// text for one turn's render input (`context.sections`: `[{ id, after, volatile, text }]`,
    /// `text` null where a renderer has nothing to say). R2.
    fn section_texts(&self, node: &dyn Link, args: Value) -> Answered {
        node.call("context", "sections", args, None)
    }

    /// The framing the pack adds to the task line of an action it means something by
    /// (`context.taskAppendix`: `reviewAppendix ?? implementAppendix`), or null. R2.
    fn task_appendix(&self, node: &dyn Link, args: Value) -> Answered {
        node.call("context", "taskAppendix", args, None)
    }

    /// Where the dependency an item's work is built on stands, by its key
    /// (`context.dependencyNotes`: `stackedDependencyNotes`, EO-780). R2.
    fn dependency_notes(&self, node: &dyn Link, args: Value) -> Answered {
        node.call("context", "dependencyNotes", args, None)
    }

    /// The switch the provider cache is keyed on (`pack.intelligenceFingerprint`: the repository
    /// index's `repositoryIntelligenceFingerprint`). R2.
    fn intelligence_fingerprint(&self, node: &dyn Link, args: Value) -> Answered {
        node.call("pack", "intelligenceFingerprint", args, None)
    }

    /// The channels this pack answers (`CodePack.registerIpc`, the Rust `registerIpc`): none in
    /// Rust yet. The pack's 21 contract channels are still Node's handlers (rust/W8.md, P).
    fn register_channels(&self, router: crate::router::Router) -> crate::router::Router {
        router
    }

    /// The contract channels this pack answers on the core's actor under `pack-developer`
    /// (rust/W8.md P1a: `worktrees:list`, `worktrees:release`), which `channels::register` puts on
    /// the router beside the core's own: none by default, every one Node's handler.
    fn channels(&self) -> &'static [&'static str] {
        &[]
    }

    /// One of [`Pack::channels`] answered on `store`, in the `IpcResult` envelope, as
    /// `handleIpcRequest` answers it: `None` for a channel this pack does not hold.
    fn answer_channel(
        &self,
        _store: &std::rc::Rc<crate::core::store::Store>,
        _channel: &str,
        _payload: Option<&Value>,
    ) -> Option<LocalFuture<Value>> {
        None
    }

    /// The fields the pack keeps among the settings `settings:get` shows (`readSettings`),
    /// answered on `store` as the TypeScript reads each, or `None` for a pack that keeps none
    /// (rust/W8.md C3: the developer pack's derived branch prefix, saved on its first read, and
    /// its Jira pull's interval). A future, since a derivation may ask another process.
    fn settings(
        &self,
        _store: &std::rc::Rc<crate::core::store::Store>,
    ) -> Option<LocalFuture<crate::core::store::Outcome<serde_json::Map<String, Value>>>> {
        None
    }

    /// The write half of [`Pack::settings`], for `settings:set` (`writeSettings`, rust/W8.md C3):
    /// the pack's own fields of the payload held to the contract, each issue added to `issues` in
    /// zod's words, and what writes the fields sent, run once the whole payload is accepted.
    /// `None` for a pack that keeps none of them.
    fn settings_write(
        &self,
        _fields: &serde_json::Map<String, Value>,
        _issues: &mut Vec<String>,
    ) -> Option<SettingsWrite> {
        None
    }

    /// The fields of `items:update` that are this pack's (the developer pack's `jiraKey` and
    /// `jiraSync`, rust/W8.md C3): none by default.
    fn item_update_fields(&self) -> &'static [&'static str] {
        &[]
    }

    /// This pack's half of an `items:update` naming its fields (`fields`, the whole payload):
    /// what writes it, run after the item's own refusals and before its text is written, as
    /// `updateItemText` runs `applyJiraEdit`. `None` where the backend answers it instead (a
    /// field the contract refuses, in zod's words).
    fn item_update(&self, _fields: &serde_json::Map<String, Value>) -> Option<ItemEdit> {
        None
    }

    /// What zod reads `field`, one of [`Pack::item_update_fields`], as: anything by default.
    fn item_update_field_kind(&self, _field: &str) -> UpdateFieldKind {
        UpdateFieldKind::Unknown
    }

    /// What the pack does once as the core boots itself (`core/boot`, B1), at the point of
    /// `startMain` that `step` names: nothing by default (rust/W8.md P5's boot contributions).
    /// Runs only where the core boots, which is where no backend is spawned; a backend's
    /// `startMain` makes the same passes itself.
    fn boot(&self, _store: &crate::core::store::Store, _step: BootStep) {}

    /// The names of the loops [`Pack::outbound`] runs, each kicked by `core.<name>.kick`, known
    /// before they start (rust/W8.md P4: the developer pack's Jira pull, `jira`). None by default.
    fn outbound_loops(&self) -> &'static [&'static str] {
        &[]
    }

    /// What the pack runs on the core's outbound loops while the core owns `outbound` (rust/W8.md
    /// P4, the loop contribution `CodePack` has no field for): the outbox channels it sends, each
    /// drained by the core's drain, and its own loops, each ticked now and every interval after.
    /// Made once, on the core's actor, when the backend starts the drain
    /// (`core.outbound.start`); an `Err` is logged and the pack runs nothing there. Nothing by
    /// default.
    fn outbound(&self, _context: OutboundContext) -> Result<PackOutbound, String> {
        Ok(PackOutbound::default())
    }

    /// `reachedGateWarning(db, item, dependency, stepId)` (EO-780): what writing a `reached` edge
    /// from `item` to `dependency` at `stepId` is done despite, or `None` (the developer pack's
    /// `stackGateWarning.ts`). None by default. Asked through [`reached_gate_warning`].
    fn reached_gate_warning(
        &self,
        _store: &crate::core::store::Store,
        _item: &Value,
        _dependency: &Value,
        _step_id: &str,
    ) -> crate::core::store::Outcome<Option<String>> {
        Ok(None)
    }

    /// The pack loop to tick now that work was filed (`work:submitItem`, `work:submitPlan`, W8
    /// LA-1), as the developer pack's `requestJiraPullDrain` is asked where an item arrived
    /// attached; `None` by default. An optimisation either way: the loop's own tick finds it.
    fn kick_after_filing(&self, _store: &crate::core::store::Store) -> Option<&'static str> {
        None
    }
}

/// [`Pack::kick_after_filing`] of every installed pack, each loop kicked where the core runs the
/// packs' loops (`Writer::kicker`); nothing where the backend runs them, whose tick finds the work.
pub fn kick_after_filing(store: &crate::core::store::Store) {
    let Some(kicker) = store.writer().kicker() else {
        return;
    };
    for pack in installed() {
        if let Some(name) = pack.kick_after_filing(store) {
            kicker(name);
        }
    }
}

/// `reachedGateWarning` as the core's `ReachedGateWarning` takes it (rust/W8.md LA-3): the first
/// warning an installed pack gives, or `None` where none gives one (or none is installed).
pub fn reached_gate_warning(
    store: &crate::core::store::Store,
    item: &Value,
    dependency: &Value,
    step_id: &str,
) -> crate::core::store::Outcome<Option<String>> {
    for pack in installed() {
        if let Some(warning) = pack.reached_gate_warning(store, item, dependency, step_id)? {
            return Ok(Some(warning));
        }
    }
    Ok(None)
}

// ── What a pack runs on the core's outbound loops (rust/W8.md P4) ───────────────────────────

/// What a pack's [`Pack::outbound`] is made with, on the core's actor.
pub struct OutboundContext {
    pub store: std::sync::Arc<crate::ported::store::Store>,
    pub writer: std::sync::Arc<crate::ported::write::Writer>,
    /// The data directory: a pack's files and its credentials under it.
    pub user_data: std::path::PathBuf,
    /// The keychain a pack's credentials are decrypted with (the one `hello` hands the backend).
    pub keychain: crate::link::Keychain,
    /// What a write owes once it has committed: its effects told on the core's bus, and
    /// `items:changed` for the item it names.
    pub owe: std::rc::Rc<dyn Fn(crate::core::outbound::drain::Owed)>,
}

/// One of a pack's loops.
pub struct PackLoop {
    /// One of [`Pack::outbound_loops`]: what `core.<name>.kick` ticks now.
    pub name: &'static str,
    pub every: std::time::Duration,
    pub tick: crate::core::jobs::interval::Tick,
}

/// What a pack runs on the outbound loops.
#[derive(Default)]
pub struct PackOutbound {
    /// The outbox channels it sends (`startOutboxDrain`'s `senders`), in the order drained.
    pub senders: Vec<(
        &'static str,
        std::rc::Rc<dyn crate::core::outbound::drain::ChannelSender>,
    )>,
    pub loops: Vec<PackLoop>,
}

/// Where a pack's files and credentials are on this machine (rust/W8.md P4): the data directory
/// and the keychain the core's supervisor was installed with on this thread.
#[derive(Clone)]
pub struct Home {
    pub user_data: std::path::PathBuf,
    pub keychain: crate::link::Keychain,
}

thread_local! {
    static HOME: std::cell::RefCell<Option<Home>> = const { std::cell::RefCell::new(None) };
}

/// The [`Home`] the supervisor installed on this thread was made with, for a pack's channel or
/// boot pass that reads its credentials; none where no supervisor is installed.
pub fn home() -> Option<Home> {
    HOME.with(|home| home.borrow().clone())
}

/// Says where this thread's [`home`] is: the supervisor's install, and a replay's.
pub fn set_home(home: Home) {
    HOME.with(|held| *held.borrow_mut() = Some(home));
}

/// Where in the core's start a pack's [`Pack::boot`] runs, in `startMain`'s order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BootStep {
    /// First, before the role prompts are synced, where `startMain` asks `checkGitAvailable`
    /// and goes on without waiting.
    BeforePrompts,
    /// Once the passes before the window are done, and before the sweeps' launch pass and the
    /// outbox drain start, where `startMain` runs `retireForgeQueue`.
    BeforeSweeps,
}

/// The store the supervisor installed on this thread writes through (the same rows, the same
/// announcements, the same replica marker), for a pack's code answering what the supervisor
/// asks it (rust/W8.md P5). None where no supervisor is installed on this thread, where a pack
/// asks Node's pack as before.
pub fn supervisor_store() -> Option<std::rc::Rc<crate::core::store::Store>> {
    crate::core::supervisor::install::installed()
        .map(|supervisor| std::rc::Rc::clone(&supervisor.store))
}

/// The pack the supervisor installed on this thread asks (its composition, then the Rust pack's
/// contributions, then Node's), for a pack's answer that must ask Node's pack again once it has
/// awaited something (rust/W8.md P1a: where a new branch is cut from, asked midway through
/// `kinds.prepare`). A `kinds.*` method the Rust pack does not answer reaches Node unchanged.
/// None where no supervisor is installed on this thread.
pub fn supervisor_pack() -> Option<std::rc::Rc<dyn Link>> {
    crate::core::supervisor::install::installed()
        .map(|supervisor| std::rc::Rc::clone(&supervisor.seams.pack))
}

/// PROTOCOL.md's `node` as the core says it for the supervisor installed on this thread
/// (`engine.providerFacts`' `node`, read without asking for the pack's fingerprint beside it): the
/// Node module hosts are launched with and the supervisor binary this launch chose. For a pack's
/// answer that wraps a server it lends a turn (rust/W8.md P3b). None where no supervisor is
/// installed on this thread.
pub fn supervisor_node_context() -> Option<Value> {
    crate::core::supervisor::install::own_node_context()
}

/// The script that keeps a delivered MCP server from outliving the backend that started it
/// (`resources.mcpServerSupervisor`, EO-151): `superviseStdioServer.mjs`, beside the `eo` server's
/// script the supervisor installed on this thread was started with, as the core's own
/// `node.supervisor.script` names it. For a pack that wraps a server it lends a turn (rust/W8.md
/// P3b). None where no supervisor is installed on this thread, or it has not been started.
pub fn mcp_server_supervisor_script() -> Option<String> {
    let supervisor = crate::core::supervisor::install::installed()?;
    let providers = supervisor.providers().ok()?;
    let server = &providers.context.eo_mcp_server_path;
    if server.is_empty() {
        return None;
    }
    Some(
        std::path::Path::new(server)
            .parent()
            .unwrap_or_else(|| std::path::Path::new(""))
            .join("superviseStdioServer.mjs")
            .to_string_lossy()
            .into_owned(),
    )
}

/// `work` given what the supervisor installed on this thread answers its own ports with: its
/// store, and the functions it answers beside the database's (`itemEntryRefusal`,
/// `resolveItemWorkspace`, …), as the core's own `routeResult` is asked. None where no supervisor
/// is installed on this thread (rust/W8.md P5).
pub fn with_supervisor_deps<T>(
    work: impl FnOnce(crate::core::unported::Deps<'_>) -> T,
) -> Option<T> {
    let supervisor = crate::core::supervisor::install::installed()?;
    let (answers, store) = supervisor.deps();
    Some(work(crate::core::unported::Deps::new(store, &answers)))
}

/// `options.resultKey?.(run, item) ?? reportedRunResultKey(run)` (`moduleItemReader`, EO-710):
/// the first installed pack's reading of which declared result a finished run produced, else the
/// `result` the run reported (`run.result`'s `parsed`, or the result itself), else null.
pub fn run_result_key(
    connection: &rusqlite::Connection,
    run: &Value,
    item: &Value,
) -> Result<Value, String> {
    for pack in installed() {
        if let Some(key) = pack.run_result_key(connection, run, item)? {
            return Ok(key);
        }
    }
    let result = run.get("result").unwrap_or(&Value::Null);
    let parsed = match result {
        Value::Object(fields) if fields.contains_key("parsed") => &fields["parsed"],
        other => other,
    };
    Ok(match parsed.get("result") {
        Some(Value::String(key)) => Value::String(key.clone()),
        _ => Value::Null,
    })
}

/// Which pack contribution a link call is, where it is one: the call's `kind`, and for the
/// registry the two methods a pack's code answers. Everything else the core asks over the link is
/// the core's own composition, still Node's (`engine.*`, `context.*`, `modules.*`, `assist.*`,
/// …), or the registry the core folds and answers itself.
pub fn contribution_of(kind: &str, method: &str) -> bool {
    match kind {
        "kinds" | "scheduling" | "pack" | "builtins" | "routeLimit" | "search"
        | "repositoryIndex" => true,
        "items" => matches!(
            method,
            "heldWorktrees"
                | "removeWorktree"
                | "releaseReferenceCheckouts"
                | "deleteJiraIssue"
                | "deleteJiraComment"
        ),
        "registry" => matches!(
            method,
            "resolveNextState" | "outputSchemaFor" | "validateActionResult"
        ),
        "context" => matches!(method, "sections" | "taskAppendix" | "dependencyNotes"),
        "demo" => method == "script",
        "forge" => matches!(method, "targetBranch" | "needs"),
        _ => false,
    }
}

/// Asks `pack` the contribution a link call names (see [`contribution_of`]); a call that is not a
/// pack contribution is asked of Node, unchanged.
pub fn ask(
    pack: &dyn Pack,
    node: &dyn Link,
    kind: &str,
    method: &str,
    args: Value,
    cancel: Option<AbortSignal>,
) -> Answered {
    if !contribution_of(kind, method) {
        return node.call(kind, method, args, cancel);
    }
    match (kind, method) {
        ("kinds", _) => pack.kinds_call(node, method, args, cancel),
        ("scheduling", _) => pack.scheduling(node, method, args),
        ("pack", "onRunSucceeded") => pack.on_run_succeeded(node, args),
        ("registry", "resolveNextState") => pack.resolve_next_state(node, args),
        ("registry", "outputSchemaFor") => pack.output_schema(node, args),
        ("registry", "validateActionResult") => pack.validate_result(node, args),
        ("builtins", _) => pack.run_builtin(node, args, cancel),
        ("routeLimit", _) => pack.route_limit_notes(node, args),
        ("search", _) => pack.search_nudge(node, args),
        ("demo", "script") => pack.demo_script(node, args),
        ("items", _) => pack.item_work(node, method, args),
        ("repositoryIndex", _) => pack.repository_index(node, method, args),
        ("context", "sections") => pack.section_texts(node, args),
        ("context", "taskAppendix") => pack.task_appendix(node, args),
        ("context", "dependencyNotes") => pack.dependency_notes(node, args),
        ("pack", "intelligenceFingerprint") => pack.intelligence_fingerprint(node, args),
        ("forge", "targetBranch") => pack.pull_request_target_branch(node, args),
        ("forge", "needs") => pack.forge_needs(node, args),
        // `pack.<other>`: no contribution of that name; Node says so as it always has.
        _ => node.call(kind, method, args, cancel),
    }
}

// ── The fold ────────────────────────────────────────────────────────────────────────────────

/// The registry and the contributions every installed pack makes, folded (`FoldedPacks`, short
/// of the functions): what `createEngine` installs with `useRegistry`, `useWorkspaceKinds`,
/// `usePackConnectors`, `useDispatchGate` and `usePackBriefs`.
#[derive(Debug, Default)]
pub struct Folded {
    /// The packs, in the order folded (`CodePack.id`).
    pub packs_installed: Vec<String>,
    /// `registry.roles`, in pack order.
    pub roles: Vec<&'static Role>,
    /// `registry.builtins`: the core's own first (`coreBuiltins()`), then each pack's.
    pub builtins: Vec<&'static Builtin>,
    /// `registry.itemTypes`, in pack order: what the packs *ship* (`syncItemTypes`' seed).
    pub item_types: Vec<Value>,
    /// `registry.packs`: each pack's words.
    pub packs: Vec<&'static Vocabulary>,
    /// `registry.entryRuleKinds`: what packs contribute (the core's own are not in it).
    pub entry_rule_kinds: Vec<&'static EntryRuleKind>,
    /// `kinds`, by slug in pack order.
    pub kinds: Vec<&'static WorkspaceKindVerifiers>,
    /// `connectors`, by server name in pack order.
    pub connectors: Vec<&'static PackConnector>,
    /// `briefRenderers`' ids, in pack order.
    pub brief_renderers: Vec<&'static str>,
    /// Whether a pack supplied `dispatchGate`.
    pub dispatch_gate: bool,
}

/// What names the core's own functions in a collision (EO-459).
const CORE_CLAIMANT: &str = "core";

/// `PackCollisionError`'s message.
fn collision(what: &str, key: &str, first: &str, second: &str) -> String {
    format!(
        "The \"{first}\" and \"{second}\" packs both supply the {what} \"{key}\"; only one may, so EO cannot compose an engine from both."
    )
}

/// `FAILED_RESULT`.
const FAILED: &str = "failed";
/// `WAITING_RESULT`.
const WAITING: &str = "waiting";

/// `foldPacks(packs)`'s registry and data, with every collision refused (`PackCollisionError`),
/// every check `buildRegistry` makes, and an override naming a poster no pack registers refused.
/// An error is a programmer error in a pack, found at composition, as in the TypeScript.
pub fn fold(packs: &[&dyn Pack]) -> Result<Folded, String> {
    let mut claimed: Vec<(String, String)> = Vec::new();
    let mut claim = |what: &str, key: &str, pack: &str| -> Result<(), String> {
        let at = format!("{what}:{key}");
        if let Some((_, other)) = claimed.iter().find(|(held, _)| *held == at) {
            return Err(collision(what, key, other, pack));
        }
        claimed.push((at, pack.to_owned()));
        Ok(())
    };

    // The core's own functions (EO-459), installed whatever else is.
    let core: &'static [Builtin] = &crate::ported::registry::CORE_BUILTINS;
    for builtin in core {
        claim("builtin", builtin.action, CORE_CLAIMANT)?;
        claim("builtin action", builtin.action, CORE_CLAIMANT)?;
    }

    let mut folded = Folded::default();
    let contributions: Vec<Contribution> = packs.iter().map(|pack| pack.registry()).collect();
    for pack in packs {
        let id = pack.id();
        folded.packs_installed.push(id.to_owned());
        if pack.dispatch_gate() {
            claim("hook", "dispatchGate", id)?;
            folded.dispatch_gate = true;
        }
        for kind in pack.kinds() {
            claim("workspace kind", kind.slug, id)?;
            folded.kinds.push(kind);
        }
        for connector in pack.connectors() {
            // `connectorSetupProblems` is not asked here: what a Rust pack declares is held to
            // what Node's pack declares by `ported-registry-connectors.json`, whose fold asks it.
            claim("connector", connector.server_name, id)?;
            folded.connectors.push(connector);
        }
        for action in pack.builtin_runners() {
            claim("builtin", action, id)?;
        }
        for name in pack.posters() {
            claim("comment poster", name, id)?;
        }
        for renderer in pack.brief_renderers() {
            claim("decision brief", renderer, id)?;
            folded.brief_renderers.push(renderer);
        }
    }

    folded.builtins.extend(core.iter());
    for kind in crate::ported::registry::CORE_ENTRY_RULE_KINDS {
        claim("entry rule kind", kind, CORE_CLAIMANT)?;
    }
    for (pack, contribution) in packs.iter().zip(&contributions) {
        let id = pack.id();
        for role in contribution.roles {
            claim("role", role.slug, id)?;
            folded.roles.push(role);
        }
        for builtin in contribution.builtins {
            claim("builtin action", builtin.action, id)?;
            folded.builtins.push(builtin);
        }
        for vocabulary in contribution.packs {
            claim("vocabulary", vocabulary.slug, id)?;
            folded.packs.push(vocabulary);
        }
        for kind in contribution.entry_rule_kinds {
            claim("entry rule kind", kind.kind, id)?;
            folded.entry_rule_kinds.push(kind);
        }
        for item_type in &contribution.item_types {
            let key = qualified(item_type);
            claim("item type", &key, id)?;
            folded.item_types.push(item_type.clone());
        }
    }

    build_registry(&folded)?;

    // The other half of an override's validation (KAN-163): a poster is a function a pack holds.
    let posters: Vec<&str> = packs
        .iter()
        .flat_map(|pack| pack.posters().iter().copied())
        .collect();
    for (declared_by, action, poster) in declared_overrides(&folded) {
        if !posters.contains(&poster.as_str()) {
            return Err(format!(
                "{declared_by} names \"{poster}\" as what posts the record of \"{action}\", but no installed pack registers a comment poster by that name."
            ));
        }
    }
    Ok(folded)
}

/// `qualifiedItemType`: `packSlug:slug`.
fn qualified(item_type: &Value) -> String {
    format!(
        "{}:{}",
        item_type["packSlug"].as_str().unwrap_or_default(),
        item_type["slug"].as_str().unwrap_or_default()
    )
}

/// `declaredActionOverrides(registry)`: every override and default, with who declared it, as
/// `(declaredBy, action, poster)`; and the schema each names, checked by [`build_registry`].
fn declared(folded: &Folded) -> Vec<(String, String, String, String)> {
    let mut declared = Vec::new();
    for item_type in &folded.item_types {
        if let Some(overrides) = item_type["actionOverrides"].as_object() {
            for (action, entry) in overrides {
                declared.push((
                    format!("The \"{}\" item type", qualified(item_type)),
                    action.clone(),
                    entry["schema"].as_str().unwrap_or_default().to_owned(),
                    entry["poster"].as_str().unwrap_or_default().to_owned(),
                ));
            }
        }
    }
    for role in &folded.roles {
        for defaults in role.action_defaults {
            for (kind, entry) in [("container", &defaults.container), ("leaf", &defaults.leaf)] {
                declared.push((
                    format!("The \"{}\" role's default for a {kind}", role.slug),
                    defaults.action.to_owned(),
                    entry.schema.to_owned(),
                    entry.poster.to_owned(),
                ));
            }
        }
    }
    declared
}

fn declared_overrides(folded: &Folded) -> Vec<(String, String, String)> {
    declared(folded)
        .into_iter()
        .map(|(by, action, _, poster)| (by, action, poster))
        .collect()
}

/// `buildRegistry`'s checks: every builtin named, its inputs described and defaulted to their
/// own type, `failed` among its results and `waiting` not; one role per action's schema; every
/// shipped action with results; every item type under its own key; every override naming a
/// schema some role declares.
fn build_registry(folded: &Folded) -> Result<(), String> {
    for builtin in &folded.builtins {
        let action = builtin.action;
        if crate::ported::js_trim(builtin.label).is_empty() {
            return Err(format!(
                "Builtin \"{action}\" declares no label, so the editor would offer it as a blank."
            ));
        }
        for input in builtin.inputs.unwrap_or_default() {
            let name = input.name;
            if crate::ported::js_trim(name).is_empty() {
                return Err(format!(
                    "Builtin \"{action}\" declares an input with no name."
                ));
            }
            if crate::ported::js_trim(input.description).is_empty() {
                return Err(format!(
                    "Builtin \"{action}\"'s \"{name}\" input has no description, so the editor could not say what goes in it."
                ));
            }
            let fits = match &input.default {
                None => true,
                Some(InputDefault::Text(_)) => input.kind == "string",
                Some(InputDefault::Flag(_)) => input.kind == "boolean",
            };
            if !fits {
                return Err(format!(
                    "Builtin \"{action}\"'s \"{name}\" input is declared a {} with a default that is not one.",
                    input.kind
                ));
            }
        }
        if builtin.results.is_empty() {
            return Err(format!(
                "Builtin \"{action}\" declares no results; it needs at least \"{FAILED}\"."
            ));
        }
        if !builtin.results.contains(&FAILED) {
            return Err(format!(
                "Builtin \"{action}\" does not declare \"{FAILED}\", so a pipeline could not route its failure."
            ));
        }
        if builtin.results.contains(&WAITING) {
            return Err(format!(
                "Builtin \"{action}\" declares \"{WAITING}\" as a result, but that is what a check says while it is still waiting and it never routes."
            ));
        }
    }
    let mut declared_by: Vec<(&str, &str)> = Vec::new();
    for role in &folded.roles {
        for action in role.schemas {
            if let Some((_, other)) = declared_by.iter().find(|(held, _)| held == action) {
                return Err(format!(
                    "Roles \"{other}\" and \"{}\" both declare a schema for \"{action}\"; a result is validated by action, so only one may.",
                    role.slug
                ));
            }
            declared_by.push((action, role.slug));
        }
    }
    for role in &folded.roles {
        for facts in role.actions {
            if facts.results.is_empty() {
                return Err(format!(
                    "The \"{}\" role's \"{}\" action declares no results; a step running it would have nothing to route.",
                    role.slug, facts.action
                ));
            }
        }
    }
    for (by, action, schema, _) in declared(folded) {
        if !declared_by.iter().any(|(held, _)| *held == schema) {
            return Err(format!(
                "{by} says \"{action}\" is answered in the \"{schema}\" shape, but no role in this registry declares a schema by that name."
            ));
        }
    }
    Ok(())
}

/// `missingPackRefusal(packs, subject)`: why a dispatch cannot happen when no pack is installed
/// to run it, or `None`.
pub fn missing_pack_refusal(installed: usize, role: Option<&str>, action: &str) -> Option<String> {
    if installed > 0 {
        return None;
    }
    if role.is_none() && crate::ported::registry::is_core_builtin(action) {
        return None;
    }
    let missing = match role {
        None => format!("nothing provides the \"{action}\" function this step runs"),
        Some(role) => format!("nothing provides the \"{role}\" role and this step cannot run"),
    };
    Some(format!(
        "No pack is installed, so {missing}. EO's core knows how to schedule work, dispatch it and record what happened; what a step *does* — its prompt, the shape of its answer, the function behind it, the workspace it runs in and what is verified afterwards — comes from a pack. Install one and this ticket carries on from here."
    ))
}

// ── Installed once, by the composition root ─────────────────────────────────────────────────

struct Installed {
    packs: Vec<Box<dyn Pack>>,
    folded: Folded,
}

static INSTALLED: OnceLock<Installed> = OnceLock::new();

/// What a process that never composed sees: the core alone (`foldPacks([])`).
static CORE_ALONE: LazyLock<Folded> =
    LazyLock::new(|| fold(&[]).unwrap_or_else(|error| panic!("the core's own registry: {error}")));

/// Installs `packs` for this process, folded (`useRegistry` and its siblings, called once by
/// `createEngine`). The composition root calls it before the router or the core is made. An
/// error is a pack's programmer error (a collision, a malformed declaration), or a second
/// install, which the TypeScript's one-shot setters forbid by convention and this by type.
pub fn install(packs: Vec<Box<dyn Pack>>) -> Result<(), String> {
    let folded = fold(&packs.iter().map(Box::as_ref).collect::<Vec<_>>())?;
    INSTALLED
        .set(Installed { packs, folded })
        .map_err(|_| "the packs were installed once already".to_owned())
}

/// Installs `packs` unless something is installed already: for a test binary, whose every test
/// composes the same installation.
pub fn install_once(packs: impl FnOnce() -> Vec<Box<dyn Pack>>) {
    if INSTALLED.get().is_none() {
        // A race between two tests installing at once leaves the first; both install the same.
        let _ = install(packs());
    }
}

/// The installed packs, in the order the composition root gave them; none where nothing was
/// installed.
pub fn installed() -> &'static [Box<dyn Pack>] {
    INSTALLED.get().map_or(&[], |installed| &installed.packs)
}

/// The registry in force for this process (`registry.ts`'s `registry`), and the kinds,
/// connectors, gate and brief renderers installed beside it.
pub fn registry() -> &'static Folded {
    INSTALLED
        .get()
        .map_or(&*CORE_ALONE, |installed| &installed.folded)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Named(&'static str, &'static [Role]);
    impl Pack for Named {
        fn id(&self) -> &str {
            self.0
        }
        fn registry(&self) -> Contribution {
            Contribution {
                roles: self.1,
                ..Contribution::default()
            }
        }
    }

    const ROLE: [Role; 1] = [Role {
        slug: "qa",
        prompt: "qa.md",
        thread_reuse: ThreadReuse::Always(false),
        schemas: &[],
        actions: &[],
        action_defaults: &[],
    }];

    #[test]
    fn the_core_alone_has_its_own_functions_and_nothing_else() {
        let folded = fold(&[]).expect("the core folds alone");
        assert!(folded.roles.is_empty());
        assert_eq!(
            folded
                .builtins
                .iter()
                .map(|builtin| builtin.action)
                .collect::<Vec<_>>(),
            ["wait_until"]
        );
        assert_eq!(
            missing_pack_refusal(0, Some("qa"), "review")
                .as_deref()
                .map(|text| text
                    .starts_with("No pack is installed, so nothing provides the \"qa\" role")),
            Some(true)
        );
        assert_eq!(missing_pack_refusal(0, None, "wait_until"), None);
        assert_eq!(missing_pack_refusal(1, Some("qa"), "review"), None);
    }

    #[test]
    fn two_packs_claiming_one_role_are_refused() {
        let first = Named("one", &ROLE);
        let second = Named("two", &ROLE);
        assert_eq!(
            fold(&[&first, &second]).err().as_deref(),
            Some(
                "The \"one\" and \"two\" packs both supply the role \"qa\"; only one may, so EO cannot compose an engine from both."
            )
        );
    }

    #[test]
    fn a_pack_claiming_the_cores_function_is_refused() {
        struct Waits;
        impl Pack for Waits {
            fn id(&self) -> &str {
                "waits"
            }
            fn builtin_runners(&self) -> &'static [&'static str] {
                &["wait_until"]
            }
        }
        assert_eq!(
            fold(&[&Waits]).err().as_deref(),
            Some(
                "The \"core\" and \"waits\" packs both supply the builtin \"wait_until\"; only one may, so EO cannot compose an engine from both."
            )
        );
    }

    #[test]
    fn link_calls_are_sorted_into_contributions() {
        assert!(contribution_of("kinds", "prepare"));
        assert!(contribution_of("registry", "resolveNextState"));
        assert!(!contribution_of("registry", "definedActionFor"));
        assert!(!contribution_of("engine", "checkAuth"));
        assert!(!contribution_of("items", "somethingElse"));
        assert!(contribution_of("context", "sections"));
        assert!(contribution_of("forge", "targetBranch"));
        assert!(!contribution_of("context", "buildTurnContext"));
    }
}
