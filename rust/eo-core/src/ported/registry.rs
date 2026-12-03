//! The registry the backend builds at start from its installed packs (`registry.ts`,
//! `installedGate.ts`, `packs/developer/**`), built in Rust from the same contributions
//! (`src/ported/PORTING.md`): roles, item types, entry rule kinds, builtins, and the dispatch
//! gate and capacity bucket the scheduler asks of each item.
//!
//! The channels that read it are registered by their own groups — `items:list` and
//! `items:listArchived` (`items.rs`), `registry:get` (`knowledge.rs`), `agents:listDetailed`
//! (`agents.rs`); this module is the registry they share. Beside it, the connectors the packs
//! declare (`foldPacks`' `connectors`, installed by `usePackConnectors`), which `connectors.rs`
//! reads as `packConnectors()`: [`CONNECTORS`], held to the TypeScript by
//! `ported-registry-connectors.json`.
//!
//! **What is installed.** `startMain` folds exactly one pack, the developer pack
//! (`createEngine(engineOptions, [developerPack(engineOptions)])`), over the core's own
//! functions (`foldPacks`: `coreBuiltins()` first, then each pack's contributions in order). So
//! the registry in force is the core's `wait_until` and `developerRegistry()`
//! (`packages/core/src/registry/core.ts`, `developer.ts`), and that is what [`installed_view`]
//! answers. It is data, reproduced here exactly, and held to the TypeScript by
//! `apps/desktop/src/main/shell/ported.registry.test.ts`, which records `toRegistryView` of the
//! registry the running backend installed (`apps/shell/tests/fixtures/ported-registry.json`): a pack
//! changed in TypeScript and not here fails that replay.
//!
//! **Code a pack contributes and the scheduler calls per item** is ported faithfully, each
//! reading the database as the TypeScript closure does over its own:
//!
//! - the dispatch gate (`createDispatchGate`, `packs/developer/scheduling.ts`), as
//!   `installedGateRefusal` answers a screen: [`gate_refusal`];
//! - the capacity bucket (`scheduling.capacityKeyOf` in `createRunSupervisor`: the item's
//!   workspace kind's `capacityKeyOf`), as `installedCapacityKeyOf` hands it to a screen:
//!   [`capacity_key_of`]. A screen asks it only for the overlap hold of items declaring
//!   `touches` (`touchesHoldsOf`), which `items.rs` still hands back to the backend, so no
//!   ported channel calls it yet.
//!
//! **Role prompts** are files, not data: `loadRolePrompt` reads `<promptsDir>/<role's file>`,
//! where the backend's `promptsDir` is `resources.prompts` (`usePromptsDir` in `startMain`). The
//! shell starts its backend unpackaged (`resourcesPath: null` in the hello), so the backend
//! resolves the source tree's directory from its own entry script (`shell/index.ts`,
//! `resolveResourcePaths`); [`development_prompts_dir`] is that same resolution from the entry
//! the shell spawns. Nothing here assumes a directory: [`load_role_prompt`] is handed it.

use std::path::{Path, PathBuf};

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};

/// `PER_CONVERSATION` (`packages/core/src/registry/index.ts`).
pub const PER_CONVERSATION: &str = "per-conversation";

/// What decides thread reuse for a role (`ThreadReuse`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThreadReuse {
    Always(bool),
    PerConversation,
}

impl ThreadReuse {
    fn view(self) -> Value {
        match self {
            Self::Always(flag) => Value::Bool(flag),
            Self::PerConversation => Value::String(PER_CONVERSATION.into()),
        }
    }
}

/// One action a pack ships for a role (`ActionFacts`, `DEVELOPER_ACTIONS`).
#[derive(Debug)]
pub struct PackAction {
    pub action: &'static str,
    pub description: &'static str,
    /// `(key, label)`, in the order declared.
    pub results: &'static [(&'static str, &'static str)],
    /// `learningReview`: `None` where the pack says nothing (on).
    pub learning_review: Option<bool>,
}

/// One role a pack ships (`RoleEntry`).
#[derive(Debug)]
pub struct Role {
    pub slug: &'static str,
    /// The prompt file's name in the prompts directory (`RoleFacts.prompt`).
    pub prompt: &'static str,
    pub thread_reuse: ThreadReuse,
    /// The actions whose schemas the role declares (`schemasByAction`'s keys).
    pub schemas: &'static [&'static str],
    /// `actions`, in `DEVELOPER_ACTIONS`' order.
    pub actions: &'static [PackAction],
}

/// A builtin's input default (`BuiltinInput.default`).
#[derive(Debug)]
pub enum InputDefault {
    Text(&'static str),
    Flag(bool),
}

/// One value a builtin step can set (`BuiltinInput`).
#[derive(Debug)]
pub struct BuiltinInput {
    pub name: &'static str,
    pub kind: &'static str,
    pub description: &'static str,
    pub default: Option<InputDefault>,
}

/// One function a `builtin` step can run (`BuiltinEntry`).
#[derive(Debug)]
pub struct Builtin {
    pub action: &'static str,
    pub label: &'static str,
    pub results: &'static [&'static str],
    /// `None` is a function that declares no inputs (the key absent).
    pub inputs: Option<&'static [BuiltinInput]>,
    pub side_effects: bool,
    pub watch: bool,
    pub opens_pull_request: bool,
}

/// One entry rule kind a pack contributes (`EntryRuleKind`).
#[derive(Debug)]
pub struct EntryRuleKind {
    pub kind: &'static str,
    pub noun: &'static str,
    pub extension: &'static str,
    pub property: &'static str,
}

/// What a pack calls its own work (`PackVocabulary`).
#[derive(Debug)]
pub struct Vocabulary {
    pub slug: &'static str,
    pub item: &'static str,
    pub items: &'static str,
    pub results: &'static [(&'static str, &'static str)],
}

/// `FAILED_RESULT`.
const FAILED: &str = "failed";
/// `NEEDS_USER_INPUT_RESULT`.
const NEEDS_USER_INPUT: &str = "needs_user_input";

/// `REVIEW_ACTION` (`packages/core/src/schemas/review.ts`), what the gate's first rule is keyed on.
const REVIEW_ACTION: &str = "review";
/// `OPEN_PULL_REQUEST_ACTION` (`packs/developer/scheduling.ts`), the gate's second rule.
const OPEN_PULL_REQUEST_ACTION: &str = "open_pull_request";

/// The roles the developer pack ships (`developerRegistry`: `BUILTIN_ROLES`, in that order).
///
/// Schemas and actions go to their owner (`SCHEMA_OWNER`, else `system`): the implementer answers
/// `implement` and `plan_comment_response`, the reviewer `review` and `review_plan`, the system
/// agent everything else in `SCHEMAS_BY_ACTION` and the composed `intake`.
pub const ROLES: [Role; 3] = [
    Role {
        slug: "system",
        prompt: "system-agent.md",
        thread_reuse: ThreadReuse::PerConversation,
        schemas: &[
            "refine",
            "clarify",
            "assist",
            "scenario",
            "respond",
            "interpret",
            "intake",
        ],
        actions: &[
            PackAction {
                action: "refine",
                description: "Breaks a container into the work under it, or checks that work which arrived already written is clear.",
                results: &[("decomposed", "Decomposed"), ("clarified", "Clarified")],
                learning_review: None,
            },
            PackAction {
                action: "intake",
                description: "Classifies what arrived into one of the project's item types and fills in its fields.",
                results: &[
                    ("done", "Done"),
                    ("classified_non_feature", "Classified non-feature"),
                ],
                learning_review: None,
            },
        ],
    },
    Role {
        slug: "implementer",
        prompt: "implementer.md",
        thread_reuse: ThreadReuse::Always(true),
        schemas: &["implement", "plan_comment_response"],
        actions: &[
            PackAction {
                action: "implement",
                description: "Does the work the item describes and reports what was done.",
                results: &[("done", "Done")],
                learning_review: None,
            },
            PackAction {
                action: "plan_comment_response",
                description: "Proposes, for each pull request comment by another account awaiting a plan, what to change or that nothing should, and the reply to post. Changes nothing.",
                results: &[("planned", "Planned")],
                learning_review: None,
            },
        ],
    },
    Role {
        slug: "reviewer",
        prompt: "reviewer.md",
        thread_reuse: ThreadReuse::Always(false),
        schemas: &["review", "review_plan"],
        actions: &[
            PackAction {
                action: "review",
                description: "Reviews the work against the item and gives a verdict.",
                results: &[
                    ("approved", "Approved"),
                    ("changes_requested", "Changes requested"),
                    (NEEDS_USER_INPUT, "Needs user input"),
                ],
                learning_review: Some(false),
            },
            PackAction {
                action: "review_plan",
                description: "Reviews a plan for answering pull request comments before a person sees it.",
                results: &[
                    ("approved", "Approved"),
                    ("changes_requested", "Changes requested"),
                    (NEEDS_USER_INPUT, "Needs user input"),
                ],
                learning_review: None,
            },
        ],
    },
];

/// The core's `wait_until` (`CORE_BUILTIN_ENTRIES`), then the developer pack's five
/// (`BUILTIN_ACTIONS`), in the fold's order.
pub const BUILTINS: [Builtin; 6] = [
    Builtin {
        action: "wait_until",
        label: "Wait until a date and time",
        results: &["reached", FAILED],
        inputs: Some(&[
            BuiltinInput {
                name: "at",
                kind: "string",
                description: "The moment to wait for: a date and time with a time zone, such as \"2026-11-01T09:00+01:00\" or \"2026-11-01T09:00[Europe/Paris]\". Set this or \"field\", not both.",
                default: None,
            },
            BuiltinInput {
                name: "field",
                kind: "string",
                description: "The name of a field on the item that holds the moment instead, in the same form. Set this or \"at\", not both.",
                default: None,
            },
        ]),
        side_effects: false,
        watch: true,
        opens_pull_request: false,
    },
    Builtin {
        action: "create_worktree",
        label: "Create the worktree and branch",
        results: &["ready", FAILED],
        inputs: None,
        side_effects: false,
        watch: false,
        opens_pull_request: false,
    },
    Builtin {
        action: "index_repository",
        label: "Index the code for the agents",
        results: &["indexed", "skipped", FAILED],
        inputs: None,
        side_effects: false,
        watch: false,
        opens_pull_request: false,
    },
    Builtin {
        action: OPEN_PULL_REQUEST_ACTION,
        label: "Open the pull request",
        results: &[
            "opened",
            "skipped",
            "uncommitted_changes",
            "remote_diverged",
            FAILED,
        ],
        inputs: None,
        side_effects: true,
        watch: false,
        opens_pull_request: true,
    },
    Builtin {
        action: "watch_pull_request",
        label: "Watch the pull request",
        results: &[
            "merged",
            "closed",
            "conflict",
            "checks_failed",
            "author_commented",
            "changes_requested",
            "others_commented",
            "ready",
            FAILED,
        ],
        inputs: Some(&[
            BuiltinInput {
                name: "reportReady",
                kind: "boolean",
                description: "Also report ready once the pull request is approved and every check is green, rather than go on waiting for somebody to merge it.",
                default: Some(InputDefault::Flag(false)),
            },
            BuiltinInput {
                name: "readyWhen",
                kind: "string",
                description: "What counts as ready, when ready is reported: \"approved\" (the default) waits for an approval on the forge; \"mergeable\" takes the forge's own word that the pull request can be merged — every rule the repository sets still applies — and counts a branch that is only behind its base as ready.",
                default: Some(InputDefault::Text("approved")),
            },
        ]),
        side_effects: false,
        watch: true,
        opens_pull_request: false,
    },
    Builtin {
        action: "reply_on_pull_request",
        label: "Reply on the pull request",
        results: &["replied", "nothing_to_reply", FAILED],
        inputs: None,
        side_effects: true,
        watch: false,
        opens_pull_request: false,
    },
];

/// `CORE_ENTRY_RULE_KINDS` (`packages/core/src/entryRules.ts`): the kinds every installation
/// answers, beside what packs contribute.
pub const CORE_ENTRY_RULE_KINDS: [&str; 4] = ["field", "description", "workspace", "module"];

/// The entry rule kinds the developer pack contributes: a Jira key, in the `jira` extension.
pub const ENTRY_RULE_KINDS: [EntryRuleKind; 1] = [EntryRuleKind {
    kind: "jira_key",
    noun: "a Jira key",
    extension: "jira",
    property: "key",
}];

/// `DEVELOPER_VOCABULARY`, under the pack's slug.
pub const PACKS: [Vocabulary; 1] = [Vocabulary {
    slug: "developer",
    item: "Ticket",
    items: "Tickets",
    results: &[
        (NEEDS_USER_INPUT, "Needs user input"),
        ("escalation", "Escalation"),
    ],
}];

/// How a person gives a connector what it needs (`ConnectorSetupKind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectorKind {
    Token,
    OAuth,
    None,
}

impl ConnectorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Token => "token",
            Self::OAuth => "oauth",
            Self::None => "none",
        }
    }
}

/// Where an OAuth connector signs in (`ConnectorOAuth`).
#[derive(Debug)]
pub struct PackConnectorOAuth {
    pub authorize_url: &'static str,
    pub token_url: &'static str,
    pub client_id: &'static str,
    pub scopes: &'static [&'static str],
    pub token_secret_name: &'static str,
}

/// One connector a pack declares for a server it names (`PackConnector`).
#[derive(Debug)]
pub struct PackConnector {
    pub server_name: &'static str,
    pub label: &'static str,
    pub kind: ConnectorKind,
    pub secret_names: &'static [&'static str],
    pub oauth: Option<PackConnectorOAuth>,
    /// `sideEffects`: `None` where the pack says nothing (the key absent).
    pub side_effects: Option<bool>,
}

/// The connectors the installed packs declare, by server name in pack order (`foldPacks`'
/// `connectors`, which `createEngine` installs with `usePackConnectors`): the developer pack's one,
/// the repository intelligence server EO injects (`packs/developer/connectors.ts`), named by
/// `REPOSITORY_MCP_SERVER_NAME`. Held to the TypeScript by `ported-registry-connectors.json`.
pub const CONNECTORS: [PackConnector; 1] = [PackConnector {
    server_name: "repo",
    label: "Repository intelligence",
    kind: ConnectorKind::None,
    secret_names: &[],
    oauth: None,
    side_effects: None,
}];

/// `packConnectors().get(name)`.
pub fn pack_connector(server_name: &str) -> Option<&'static PackConnector> {
    CONNECTORS
        .iter()
        .find(|connector| connector.server_name == server_name)
}

/// One pack connector's setup as `ConnectorSetup` holds it.
pub fn pack_connector_setup(connector: &PackConnector) -> Value {
    let mut setup = Map::new();
    setup.insert("label".into(), json!(connector.label));
    setup.insert("kind".into(), json!(connector.kind.as_str()));
    setup.insert("secretNames".into(), json!(connector.secret_names));
    setup.insert(
        "oauth".into(),
        connector.oauth.as_ref().map_or(Value::Null, |oauth| {
            json!({
                "authorizeUrl": oauth.authorize_url,
                "tokenUrl": oauth.token_url,
                "clientId": oauth.client_id,
                "scopes": oauth.scopes,
                "tokenSecretName": oauth.token_secret_name,
            })
        }),
    );
    if let Some(side_effects) = connector.side_effects {
        setup.insert("sideEffects".into(), Value::Bool(side_effects));
    }
    Value::Object(setup)
}

/// `[...packConnectors()]`: each server name and its setup, in the map's order.
pub fn pack_connectors_view() -> Vec<Value> {
    CONNECTORS
        .iter()
        .map(|connector| json!([connector.server_name, pack_connector_setup(connector)]))
        .collect()
}

/// `DEVELOPER_ITEM_TYPES`, as the registry holds them: feature, story and bug, in that order.
pub fn item_types() -> Vec<Value> {
    let decomposes =
        json!({ "schema": "refine", "resultKey": "decomposed", "poster": "refine_proposal" });
    let clarifies =
        json!({ "schema": "clarify", "resultKey": "clarified", "poster": "clarification_note" });
    vec![
        json!({
            "packSlug": "developer",
            "slug": "feature",
            "label": "Feature",
            "plural": "Features",
            "container": true,
            "specShape": { "type": "object", "properties": {}, "required": [] },
            "actionOverrides": { "refine": decomposes },
        }),
        json!({
            "packSlug": "developer",
            "slug": "story",
            "label": "Story",
            "plural": "Stories",
            "container": false,
            "specShape": {
                "type": "object",
                "properties": {
                    "acceptance_criteria": {
                        "minItems": 1,
                        "type": "array",
                        "items": { "type": "string", "minLength": 1 },
                        "title": "at least one acceptance criterion",
                        "description": "it is what EO checks the implementer's claim against",
                        "x-eo-criteria": true,
                    },
                },
                "required": ["acceptance_criteria"],
            },
            "actionOverrides": { "refine": clarifies.clone() },
        }),
        json!({
            "packSlug": "developer",
            "slug": "bug",
            "label": "Bug",
            "plural": "Bugs",
            "container": false,
            "specShape": {
                "type": "object",
                "properties": {
                    "steps_to_reproduce": { "type": "string", "minLength": 1 },
                    "expected": { "type": "string", "minLength": 1, "x-eo-criteria-offer": true },
                    "actual": { "type": "string", "minLength": 1 },
                    "environment": { "type": "string", "minLength": 1 },
                    "acceptance_criteria": {
                        "default": [],
                        "type": "array",
                        "items": { "type": "string", "minLength": 1 },
                        "x-eo-criteria": true,
                    },
                },
                "required": ["steps_to_reproduce", "expected", "actual", "environment"],
            },
            "actionOverrides": { "refine": clarifies },
        }),
    ]
}

// ── Lookups ─────────────────────────────────────────────────────────

/// A role a pack ships.
pub fn role(slug: &str) -> Option<&'static Role> {
    ROLES.iter().find(|role| role.slug == slug)
}

/// `isBuiltinRole(registry, role)`.
pub fn is_builtin_role(slug: &str) -> bool {
    role(slug).is_some()
}

/// `installedRoleShips` (`roleShipsAction`): this role is a pack's and declares a schema for
/// this action.
pub fn role_ships_action(slug: &str, action: &str) -> bool {
    role(slug).is_some_and(|role| role.schemas.contains(&action))
}

/// `isBuiltinAction(registry, action)`.
pub fn builtin(action: &str) -> Option<&'static Builtin> {
    BUILTINS.iter().find(|builtin| builtin.action == action)
}

/// `builtinHasSideEffects(registry, action)`.
pub fn builtin_has_side_effects(action: Option<&str>) -> bool {
    action
        .and_then(builtin)
        .is_some_and(|builtin| builtin.side_effects)
}

/// A kind a pack contributed (`registry.entryRuleKinds.get(kind)`).
pub fn entry_rule_kind(kind: &str) -> Option<&'static EntryRuleKind> {
    ENTRY_RULE_KINDS.iter().find(|entry| entry.kind == kind)
}

/// `actionFactsFor(registry, role, action)`'s pack half: the role's own shipped action, else
/// whichever role ships one of that name.
pub fn shipped_action(role_slug: Option<&str>, action: &str) -> Option<&'static PackAction> {
    if let Some(own) = role_slug
        .and_then(role)
        .and_then(|role| role.actions.iter().find(|facts| facts.action == action))
    {
        return Some(own);
    }
    ROLES
        .iter()
        .find_map(|role| role.actions.iter().find(|facts| facts.action == action))
}

// ── The wire form ───────────────────────────────────────────────────

/// `toActionViews` for a pack's actions: `meaning` and `fields` are absent on them.
pub fn pack_action_view(facts: &PackAction) -> Value {
    let mut view = Map::new();
    view.insert("action".into(), json!(facts.action));
    view.insert("description".into(), json!(facts.description));
    view.insert(
        "results".into(),
        Value::Array(
            facts
                .results
                .iter()
                .map(|(key, label)| json!({ "key": key, "label": label }))
                .collect(),
        ),
    );
    view.insert("packShipped".into(), Value::Bool(true));
    if let Some(learning_review) = facts.learning_review {
        view.insert("learningReview".into(), Value::Bool(learning_review));
    }
    Value::Object(view)
}

/// `toRegistryView`'s `roles`.
pub fn roles_view() -> Vec<Value> {
    ROLES
        .iter()
        .map(|role| {
            json!({
                "slug": role.slug,
                "prompt": role.prompt,
                "threadReuse": role.thread_reuse.view(),
                "actions": role.actions.iter().map(pack_action_view).collect::<Vec<_>>(),
            })
        })
        .collect()
}

/// `toRegistryView`'s `builtins`.
pub fn builtins_view() -> Vec<Value> {
    BUILTINS
        .iter()
        .map(|builtin| {
            let mut view = Map::new();
            view.insert("action".into(), json!(builtin.action));
            view.insert("label".into(), json!(builtin.label));
            view.insert("results".into(), json!(builtin.results));
            if let Some(inputs) = builtin.inputs {
                let mut named = Map::new();
                for input in inputs {
                    let mut entry = Map::new();
                    entry.insert("type".into(), json!(input.kind));
                    entry.insert("description".into(), json!(input.description));
                    match &input.default {
                        Some(InputDefault::Text(text)) => {
                            entry.insert("default".into(), json!(text));
                        }
                        Some(InputDefault::Flag(flag)) => {
                            entry.insert("default".into(), json!(flag));
                        }
                        None => {}
                    }
                    named.insert(input.name.into(), Value::Object(entry));
                }
                view.insert("inputs".into(), Value::Object(named));
            }
            view.insert("sideEffects".into(), json!(builtin.side_effects));
            if builtin.watch {
                view.insert("watch".into(), Value::Bool(true));
            }
            if builtin.opens_pull_request {
                view.insert("opensPullRequest".into(), Value::Bool(true));
            }
            Value::Object(view)
        })
        .collect()
}

/// `toRegistryView`'s `packs`.
pub fn packs_view() -> Vec<Value> {
    PACKS
        .iter()
        .map(|pack| {
            let results: Map<String, Value> = pack
                .results
                .iter()
                .map(|(key, label)| ((*key).to_owned(), json!(label)))
                .collect();
            json!({ "slug": pack.slug, "item": pack.item, "items": pack.items, "results": results })
        })
        .collect()
}

/// `toRegistryView`'s `entryRuleKinds`.
pub fn entry_rule_kinds_view() -> Vec<Value> {
    ENTRY_RULE_KINDS
        .iter()
        .map(|entry| {
            json!({
                "kind": entry.kind,
                "noun": entry.noun,
                "extension": entry.extension,
                "property": entry.property,
            })
        })
        .collect()
}

/// `toRegistryView(registry)` of the registry in force (`registry.ts`'s `registry`): the packs'
/// contributions alone, with the item types they ship rather than any project's rows, no role's
/// own definitions and no settings.
pub fn installed_view() -> Value {
    json!({
        "roles": roles_view(),
        "roleActions": [],
        "builtins": builtins_view(),
        "itemTypes": item_types(),
        "packs": packs_view(),
        "entryRuleKinds": entry_rule_kinds_view(),
    })
}

// ── Role prompts ────────────────────────────────────────────────────

/// The prompts directory an unpackaged backend resolves from its own entry script: what
/// `shell/index.ts` passes `resolveResourcePaths` (`mainDir: join(entryDir, "..", "main")`), whose
/// `prompts` is `join(mainDir, "..", "..", "src", "main", "packs", "developer", "prompts")`.
pub fn development_prompts_dir(backend_entry: &Path) -> PathBuf {
    let entry_dir = backend_entry.parent().unwrap_or_else(|| Path::new(""));
    entry_dir
        .join("..")
        .join("main")
        .join("..")
        .join("..")
        .join("src")
        .join("main")
        .join("packs")
        .join("developer")
        .join("prompts")
}

/// `loadRolePrompt(role, dir)`: the role's prompt file read whole and trimmed, or `None` for a
/// role no pack ships a prompt for. A file that cannot be read is an error, as `readFileSync`'s
/// throw is there.
pub fn load_role_prompt(dir: &Path, slug: &str) -> Result<Option<String>, String> {
    let Some(role) = role(slug) else {
        return Ok(None);
    };
    let path = dir.join(role.prompt);
    let bytes = std::fs::read(&path).map_err(|error| format!("{}: {error}", path.display()))?;
    // `readFileSync(…, "utf8")` replaces what is not UTF-8, as this does.
    let text = String::from_utf8_lossy(&bytes);
    Ok(Some(super::js_trim(&text).to_owned()))
}

// ── The dispatch gate and the capacity bucket ───────────────────────

/// `GIT_EXTENSION` (`packages/core/src/itemExtensions.ts`).
const GIT_EXTENSION: &str = "git";

/// What of an item the gate and the bucket read: its row, as `getItem` has it.
pub struct Subject<'a> {
    pub id: &'a str,
    pub type_id: &'a str,
    pub spec: Option<&'a Value>,
    pub container: bool,
    pub preview: bool,
    pub workspace_id: Option<&'a str>,
    pub project_id: Option<&'a str>,
}

/// What of the step the item stands on the gate and the bucket read.
pub struct SubjectStep<'a> {
    pub entry_action: Option<&'a str>,
    /// `workspaceId` as stored: a workspace's id, the "no disk" sentinel, or null.
    pub workspace_id: Option<&'a str>,
    pub off_board: bool,
}

/// What the developer pack's gate turns a step away with (`GateRefusal`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GateRefusal {
    NoAcceptanceCriteria,
    DependencyPullRequestPending { dependency_key: String },
}

type Read<T> = Result<T, String>;

fn sql<T>(result: rusqlite::Result<T>) -> Read<T> {
    result.map_err(|error| error.to_string())
}

/// A JSON column as drizzle parses it on `select()`: `null` stays absent.
fn json_column(value: &Sql) -> Read<Option<Value>> {
    match value {
        Sql::Null => Ok(None),
        Sql::Text(text) => serde_json::from_str(text)
            .map(Some)
            .map_err(|error| format!("a JSON column does not parse: {error}")),
        _ => Err("a JSON column is not text".into()),
    }
}

/// An item's stored `git` extension, where it has one.
fn git_extension(connection: &Connection, item_id: &str) -> Read<Option<Value>> {
    let row = sql(connection
        .query_row(
            "SELECT data FROM item_extensions WHERE item_id = ?1 AND extension = ?2",
            [item_id, GIT_EXTENSION],
            |row| row.get::<_, Sql>(0),
        )
        .map(Some)
        .or_else(|error| match error {
            rusqlite::Error::QueryReturnedNoRows => Ok(None),
            other => Err(other),
        }))?;
    match row {
        None => Ok(None),
        Some(data) => json_column(&data),
    }
}

/// `readGitState` narrowed to the two fields the gate reads: `GitItemStateSchema` is checked
/// whole, so one field out of shape answers `NO_GIT_STATE` (no stack, no pull request).
pub struct GitState {
    pub pull_request: Option<String>,
    pub stacked_on: Option<String>,
}

const NO_GIT_STATE: GitState = GitState {
    pull_request: None,
    stacked_on: None,
};

/// `GitItemStateSchema.safeParse(data)`, the fields the gate reads.
pub fn read_git_state(data: Option<&Value>) -> GitState {
    let Some(Value::Object(fields)) = data else {
        return NO_GIT_STATE;
    };
    let nullable_string = |key: &str| match fields.get(key) {
        None | Some(Value::Null) => Some(None),
        Some(Value::String(text)) => Some(Some(text.clone())),
        Some(_) => None,
    };
    let boolean = |key: &str| matches!(fields.get(key), None | Some(Value::Bool(_)));
    let reviewers = match fields.get("reviewers") {
        None | Some(Value::Null) => true,
        Some(Value::Array(names)) => names.iter().all(Value::is_string),
        Some(_) => false,
    };
    let stacked_on = match fields.get("stackedOn") {
        None | Some(Value::Null) => Some(None),
        Some(Value::Object(stack)) => match (stack.get("itemId"), stack.get("commit")) {
            (Some(Value::String(item)), Some(Value::String(_))) => Some(Some(item.clone())),
            _ => None,
        },
        Some(_) => None,
    };
    let pushed_head = match fields.get("pushedHead") {
        None | Some(Value::Null) => true,
        Some(Value::Object(head)) => {
            matches!(head.get("commit"), Some(Value::String(_)))
                && matches!(head.get("pushUrl"), Some(Value::String(_) | Value::Null))
        }
        Some(_) => false,
    };
    let strings = ["branch", "baseBranch", "attachedAt", "reference"]
        .iter()
        .all(|key| nullable_string(key).is_some());
    match (nullable_string("pullRequest"), stacked_on) {
        (Some(pull_request), Some(stacked_on))
            if strings
                && reviewers
                && pushed_head
                && boolean("namedBranch")
                && boolean("restacked") =>
        {
            GitState {
                pull_request,
                stacked_on,
            }
        }
        _ => NO_GIT_STATE,
    }
}

/// `acceptanceCriteriaOf(item, shape)`: the non-blank strings in the field the type's shape
/// marks as its criteria (`x-eo-criteria`), else `acceptance_criteria`.
pub fn acceptance_criteria(spec: Option<&Value>, shape: Option<&Value>) -> Vec<String> {
    let field = match shape {
        None => "acceptance_criteria".to_owned(),
        Some(shape) => criteria_field(shape).unwrap_or_else(|| "acceptance_criteria".to_owned()),
    };
    let Some(Value::Array(raw)) = spec.and_then(|spec| spec.get(&field)) else {
        return Vec::new();
    };
    raw.iter()
        .filter_map(Value::as_str)
        .filter(|entry| !super::js_trim(entry).is_empty())
        .map(str::to_owned)
        .collect()
}

/// `criteriaField(shape)`: the first property (`specFields`' order, the document's) marked
/// `x-eo-criteria`.
fn criteria_field(shape: &Value) -> Option<String> {
    shape
        .get("properties")?
        .as_object()?
        .iter()
        .find(|(_, property)| property.get("x-eo-criteria") == Some(&Value::Bool(true)))
        .map(|(name, _)| name.clone())
}

/// `specShapeOf(row.specShape)` for the gate: the stored shape where `SpecShapeSchema` accepts
/// it, else the empty shape (whose criteria field is the conventional one).
fn stored_shape(connection: &Connection, type_id: &str) -> Read<Option<Value>> {
    let row = sql(connection
        .query_row(
            "SELECT spec_shape FROM item_types WHERE id = ?1",
            [type_id],
            |row| row.get::<_, Sql>(0),
        )
        .map(Some)
        .or_else(|error| match error {
            rusqlite::Error::QueryReturnedNoRows => Ok(None),
            other => Err(other),
        }))?;
    let Some(column) = row else {
        return Ok(None);
    };
    let shape = json_column(&column)?.unwrap_or(Value::Null);
    Ok(Some(super::items::spec_shape_of(&shape)))
}

/// `installedGateRefusal(db, item, step)`: the developer pack's gate (`createDispatchGate`).
///
/// A `review` step needs criteria to judge against; an `open_pull_request` step waits for the
/// pull request of the dependency its branch is stacked on, while that dependency is unfinished
/// (`pullRequestHold`). `finished` is `finishedItemIds(db, [dependency])`, asked of the caller.
pub fn gate_refusal(
    connection: &Connection,
    item: &Subject<'_>,
    step: &SubjectStep<'_>,
    dependency: impl FnOnce(&str) -> Read<Option<GateDependency>>,
) -> Read<Option<GateRefusal>> {
    if step.entry_action == Some(OPEN_PULL_REQUEST_ACTION) {
        let git = read_git_state(git_extension(connection, item.id)?.as_ref());
        let Some(stacked_on) = git.stacked_on else {
            return Ok(None);
        };
        let Some(found) = dependency(&stacked_on)? else {
            return Ok(None);
        };
        if found.pull_request || found.finished {
            return Ok(None);
        }
        return Ok(Some(GateRefusal::DependencyPullRequestPending {
            dependency_key: found.key,
        }));
    }
    if step.entry_action != Some(REVIEW_ACTION) {
        return Ok(None);
    }
    let shape = stored_shape(connection, item.type_id)?;
    Ok(acceptance_criteria(item.spec, shape.as_ref())
        .is_empty()
        .then_some(GateRefusal::NoAcceptanceCriteria))
}

/// What the gate asks of the dependency an item's branch is stacked on.
pub struct GateDependency {
    pub key: String,
    /// `gitStateOf(dependency).pullRequest !== null`.
    pub pull_request: bool,
    /// `finishedItemIds(db, [dependency]).has(dependency.id)`.
    pub finished: bool,
}

/// Whether a dependency has a pull request recorded, by its git extension.
pub fn has_pull_request(connection: &Connection, item_id: &str) -> Read<bool> {
    Ok(read_git_state(git_extension(connection, item_id)?.as_ref())
        .pull_request
        .is_some())
}

/// `NO_DISK_WORKSPACE` (`packages/core`'s `stepWorkspaceChoice`): a step that says "no disk".
const NO_DISK: &str = "none";

/// The kinds whose bucket is their workspace: the developer pack's git kind and the core's
/// folder kind. `none` and `scratch` are in no bucket.
const WORKSPACE_BUCKET_KINDS: [&str; 2] = ["git-worktree", "folder"];

/// `installedCapacityKeyOf(db)(item)`: `kindFor(item).capacityKeyOf(item)` in
/// `createRunSupervisor`. A preview works nowhere; otherwise the kind of the workspace the item
/// resolves to (`resolveItemWorkspace`), whose bucket is that workspace's id for a git or a
/// folder workspace and none for every other kind.
pub fn capacity_key_of(
    connection: &Connection,
    item: &Subject<'_>,
    step: Option<&SubjectStep<'_>>,
) -> Read<Option<String>> {
    if item.preview {
        return Ok(None);
    }
    let workspace = workspace_for(connection, item, step)?;
    Ok(workspace.and_then(|(id, kind)| {
        WORKSPACE_BUCKET_KINDS
            .contains(&kind.as_str())
            .then_some(id)
    }))
}

/// `workspaceForStep(db, item, step)`: the step's pick where this item's project holds it, else
/// the item's own workspace, else its project's first. `(id, kind)`.
pub fn workspace_for(
    connection: &Connection,
    item: &Subject<'_>,
    step: Option<&SubjectStep<'_>>,
) -> Read<Option<(String, String)>> {
    let picked = step.and_then(|step| step.workspace_id);
    if picked == Some(NO_DISK) {
        return Ok(None);
    }
    if let Some(picked) = picked
        && let Some((id, kind, project)) = workspace_row(connection, picked)?
        && project == answering_project(connection, item)?
    {
        return Ok(Some((id, kind)));
    }
    if let Some(own) = item.workspace_id
        && let Some((id, kind, _)) = workspace_row(connection, own)?
    {
        return Ok(Some((id, kind)));
    }
    match item.project_id {
        None => Ok(None),
        Some(project) => first_project_workspace(connection, project),
    }
}

/// `projectAnsweringFor`: the item's project, else its own workspace's.
fn answering_project(connection: &Connection, item: &Subject<'_>) -> Read<Option<String>> {
    if let Some(project) = item.project_id {
        return Ok(Some(project.to_owned()));
    }
    match item.workspace_id {
        None => Ok(None),
        Some(own) => Ok(workspace_row(connection, own)?.and_then(|(_, _, project)| project)),
    }
}

/// `getWorkspace`: `(id, kind, project_id)`, its JSON parsed as drizzle parses it.
fn workspace_row(
    connection: &Connection,
    id: &str,
) -> Read<Option<(String, String, Option<String>)>> {
    let mut statement = sql(
        connection.prepare("SELECT id, kind, project_id, config FROM workspaces WHERE id = ?1")
    )?;
    let mut rows = sql(statement.query([id]))?;
    let Some(row) = sql(rows.next())? else {
        return Ok(None);
    };
    json_column(&sql(row.get::<_, Sql>(3))?)?;
    Ok(Some((sql(row.get(0))?, sql(row.get(1))?, sql(row.get(2))?)))
}

/// `projectWorkspaceList(db, projectId)[0]`: the project's first workspace, `(id, kind)`.
pub fn first_project_workspace(
    connection: &Connection,
    project: &str,
) -> Read<Option<(String, String)>> {
    let mut statement = sql(connection.prepare(
        "SELECT id, kind, config FROM workspaces WHERE project_id = ?1 ORDER BY position ASC, id ASC",
    ))?;
    let mut rows = sql(statement.query([project]))?;
    let Some(row) = sql(rows.next())? else {
        return Ok(None);
    };
    json_column(&sql(row.get::<_, Sql>(2))?)?;
    Ok(Some((sql(row.get(0))?, sql(row.get(1))?)))
}

// ── The workspace kinds the packs install ───────────────────────────

/// One workspace kind as the fold installs it for a screen (`useWorkspaceKinds(installed.kinds)`
/// in `createEngine`): its slug, and what each of its verifiers says it checks (`describes`), by
/// the action it is keyed under.
pub struct WorkspaceKindVerifiers {
    pub slug: &'static str,
    pub verifiers: &'static [(&'static str, &'static [&'static str])],
}

/// `ANY_ACTION` (`supervisor/workspaceKind.ts`): the key of a verifier for every action.
pub const ANY_ACTION: &str = "*";

/// The installed kinds, in pack order. `foldPacks` installs the packs' kinds and nothing else, so
/// this is the developer pack's one kind (`gitWorkspaceKind`, `packs/developer/workspace/
/// gitKind.ts`): the core's `folder`, `scratch` and `none` are not in the map a screen asks, and
/// a step on one is answered as a kind that verifies nothing. Every verifier here describes a
/// fixed list (`verifier([...], …)`), so what a step's inputs say is not read.
pub const WORKSPACE_KINDS: [WorkspaceKindVerifiers; 1] = [WorkspaceKindVerifiers {
    slug: "git-worktree",
    verifiers: &[
        (
            "implement",
            &[
                "commits",
                "tests ran",
                "the tree is clean",
                "nothing borrowed from another ticket",
                "commit messages name only the Reference",
            ],
        ),
        ("review", &[]),
        (
            "plan_comment_response",
            &[
                "the tree is untouched",
                "every comment awaiting a plan is planned for",
            ],
        ),
    ],
}];

/// What `verificationOfKind` answers (`KindVerification`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KindVerification {
    pub checks: Vec<String>,
    pub verifies_action: bool,
    pub kind_verifies: bool,
}

/// What `Object.prototype` answers for: `kind.verifiers[action]` finds these on any verifier
/// table, and `describesChecks` then calls a `describes` they do not have, which throws.
const PROTOTYPE_KEYS: [&str; 12] = [
    "constructor",
    "__defineGetter__",
    "__defineSetter__",
    "hasOwnProperty",
    "__lookupGetter__",
    "__lookupSetter__",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "toString",
    "valueOf",
    "__proto__",
    "toLocaleString",
];

/// `verificationOfKind(slug, step)` (`workspaceKinds.ts`): what a column head says the step's
/// workspace kind checks. An error where the TypeScript throws.
pub fn verification_of_kind(
    slug: &str,
    entry_action: Option<&str>,
) -> Result<KindVerification, String> {
    let Some(kind) = WORKSPACE_KINDS.iter().find(|kind| kind.slug == slug) else {
        return Ok(KindVerification {
            checks: Vec::new(),
            verifies_action: false,
            kind_verifies: false,
        });
    };
    let lookup = |action: &str| -> Result<Option<&'static [&'static str]>, String> {
        if PROTOTYPE_KEYS.contains(&action) {
            return Err(format!(
                "the {slug} kind has no verifier {action:?} to describe"
            ));
        }
        Ok(kind
            .verifiers
            .iter()
            .find(|(key, _)| *key == action)
            .map(|(_, describes)| *describes))
    };
    let named = match entry_action {
        None => None,
        Some(action) => lookup(action)?,
    };
    let found = match named {
        Some(found) => Some(found),
        None => lookup(ANY_ACTION)?,
    };
    let checks: Vec<String> = found
        .unwrap_or_default()
        .iter()
        .map(|phrase| (*phrase).to_owned())
        .collect();
    Ok(KindVerification {
        verifies_action: !checks.is_empty(),
        kind_verifies: !kind.verifiers.is_empty(),
        checks,
    })
}

/// [`verification_of_kind`] as `KindVerification` is written: `{ checks, verifiesAction,
/// kindVerifies }`.
pub fn kind_verification_view(verification: &KindVerification) -> Value {
    json!({
        "checks": verification.checks,
        "verifiesAction": verification.verifies_action,
        "kindVerifies": verification.kind_verifies,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_builtin_names_its_failure_and_every_action_its_results() {
        for builtin in &BUILTINS {
            assert!(builtin.results.contains(&FAILED), "{}", builtin.action);
            assert!(!builtin.results.contains(&"waiting"), "{}", builtin.action);
        }
        for role in &ROLES {
            for action in role.actions {
                assert!(!action.results.is_empty());
                assert!(role.schemas.contains(&action.action));
            }
        }
    }

    #[test]
    fn the_development_prompts_are_where_the_backend_reads_them() {
        let entry =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/desktop/out/shell/index.js");
        let dir = development_prompts_dir(&entry);
        for role in &ROLES {
            let prompt = load_role_prompt(&dir, role.slug).expect("the prompt is readable");
            assert!(prompt.is_some_and(|text| !text.is_empty()), "{}", role.slug);
        }
        assert_eq!(load_role_prompt(&dir, "qa"), Ok(None));
    }

    #[test]
    fn git_state_is_trusted_whole_or_not_at_all() {
        let stacked = json!({ "stackedOn": { "itemId": "a", "commit": "c" }, "pullRequest": "u" });
        let read = read_git_state(Some(&stacked));
        assert_eq!(read.stacked_on.as_deref(), Some("a"));
        assert_eq!(read.pull_request.as_deref(), Some("u"));
        let broken = json!({ "stackedOn": { "itemId": "a", "commit": "c" }, "branch": 3 });
        assert!(read_git_state(Some(&broken)).stacked_on.is_none());
        assert!(read_git_state(Some(&json!("x"))).stacked_on.is_none());
    }
}
