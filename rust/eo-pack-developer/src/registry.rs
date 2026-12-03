//! The developer pack's contribution to the registry (`packages/core/src/registry/developer.ts`'s
//! `developerRegistry`, `packs/developer/index.ts`), as data the core folds (`eo_core::pack::fold`):
//! its three roles with their shipped actions and the default `refine` takes, its five builtins'
//! declarations, its item types, its words, its entry rule kind, the one workspace kind it ships and
//! what each of that kind's verifiers says it checks, its connector, and the names of its runners,
//! posters and brief renderers.
//!
//! Held to the TypeScript by `ported-registry.json` (the registry view the running backend
//! installed), `ported-registry-connectors.json` and `ported-registry-fold.json`: a pack changed in
//! TypeScript and not here fails those replays.

use eo_core::pack::{
    ActionDefaults, ActionOverride, Builtin, BuiltinInput, ConnectorKind, EntryRuleKind,
    InputDefault, PackAction, PackConnector, Role, ThreadReuse, Vocabulary, WorkspaceKindVerifiers,
};
use serde_json::{Value, json};

/// `FAILED_RESULT`.
const FAILED: &str = "failed";
/// `NEEDS_USER_INPUT_RESULT`.
const NEEDS_USER_INPUT: &str = "needs_user_input";

/// `REFINE_PROPOSAL_POSTER` and `CLARIFICATION_NOTE_POSTER`: the two comment posters an override
/// may name (KAN-163), registered by `createPosters`.
pub const POSTERS: [&str; 2] = ["refine_proposal", "clarification_note"];

/// `DECOMPOSES` and `CLARIFIES`, by kind of type: what `refine` means on a type that overrides
/// nothing (`REFINE_DEFAULTS`, handed to the role that declares `refine`'s schema).
const REFINE_DEFAULTS: [ActionDefaults; 1] = [ActionDefaults {
    action: "refine",
    container: ActionOverride {
        schema: "refine",
        result_key: "decomposed",
        poster: POSTERS[0],
    },
    leaf: ActionOverride {
        schema: "clarify",
        result_key: "clarified",
        poster: POSTERS[1],
    },
}];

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
        action_defaults: &REFINE_DEFAULTS,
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
        action_defaults: &[],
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
        action_defaults: &[],
    },
];

/// The developer pack's five functions (`BUILTIN_ACTIONS`), in the fold's order after the core's.
pub const BUILTINS: [Builtin; 5] = [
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
        action: "open_pull_request",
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

/// The actions the pack's runners run (`createBuiltinRunners`' keys).
pub const BUILTIN_RUNNERS: [&str; 5] = [
    "create_worktree",
    "index_repository",
    "open_pull_request",
    "watch_pull_request",
    "reply_on_pull_request",
];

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

/// The connectors the pack declares (`developerConnectors`): the repository intelligence server EO
/// injects, named by `REPOSITORY_MCP_SERVER_NAME`.
pub const CONNECTORS: [PackConnector; 1] = [PackConnector {
    server_name: "repo",
    label: "Repository intelligence",
    kind: ConnectorKind::None,
    secret_names: &[],
    oauth: None,
    side_effects: None,
}];

/// The one kind the pack ships (`gitWorkspaceKind`, `packs/developer/workspace/gitKind.ts`), and
/// what each of its verifiers says it checks. Every verifier describes a fixed list
/// (`verifier([...], …)`), so what a step's inputs say is not read.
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

/// The ids of `developerBriefRenderers` (`packs/developer/briefs.ts`).
pub const BRIEF_RENDERERS: [&str; 2] = ["developer:approve-plan", "developer:done-pull-request"];

/// One item type the pack ships (`developerType(slug)` and the rest of its entry).
fn developer_type(slug: &str, rest: Value) -> Value {
    let mut entry = core_registry_developer_rs::port::developer_type(slug.to_owned())
        .unwrap_or_else(|error| panic!("developerType: {error}"));
    if let (Some(entry), Value::Object(rest)) = (entry.as_object_mut(), rest) {
        entry.extend(rest);
    }
    entry
}

/// `DEVELOPER_ITEM_TYPES`, as the registry holds them: feature, story and bug, in that order.
pub fn item_types() -> Vec<Value> {
    let decomposes =
        json!({ "schema": "refine", "resultKey": "decomposed", "poster": "refine_proposal" });
    let clarifies =
        json!({ "schema": "clarify", "resultKey": "clarified", "poster": "clarification_note" });
    vec![
        developer_type(
            "feature",
            json!({
                "label": "Feature",
                "plural": "Features",
                "container": true,
                "specShape": { "type": "object", "properties": {}, "required": [] },
                "actionOverrides": { "refine": decomposes },
            }),
        ),
        developer_type(
            "story",
            json!({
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
        ),
        developer_type(
            "bug",
            json!({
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
        ),
    ]
}
