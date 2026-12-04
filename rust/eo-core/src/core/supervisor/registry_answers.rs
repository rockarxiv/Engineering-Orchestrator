//! The registry the core folds, answered by the core (rust/W8.md R1): what the supervisor asks
//! as `call pack.registry.<method>` (`shell/coreLoop.ts`'s `packAnswers`, `coreModuleSteps.ts`'s
//! `registry.builtin`), answered here from the fold `crate::pack` installed and the rows the
//! TypeScript's `registryForItem` reads — the roles' own definitions (`action_definitions`), the
//! person's settings (`action_settings`), and a trial's proposed actions.
//!
//! What a pack contributes is asked of the pack: of the installed Rust pack where this launch owns
//! `pack-developer` (`crate::pack::ask`, whose defaults ask Node's pack), else of Node's pack as
//! before. Everything else the core asks over the link is still the core's composition in Node
//! (`engine.*`, `context.*`, `modules.*`, …) and goes there unchanged.
//!
//! **Where the core cannot vouch, Node answers.** A role's own definition is held in the
//! TypeScript with its answer document compiled by ajv (`compiledSchemaFor`, which drops one that
//! does not compile), and there is no JSON Schema compiler in Rust: where a definition is outside
//! the grammar the core can tell ajv compiles (`ported::knowledge::defined_actions`), where an
//! item is on a trial whose proposed actions are laid over the installation's (`withProposedActions`
//! in `registryForItem`), where the item or agent asked about is not there (`requireItem` throws
//! its own words), and where an assistant draft proposes actions (`proposedActionsProblem`, zod's
//! `ProposedActionsSchema`), the question is asked of Node's registry, as before R1. Each such
//! hand-off is the same call with the same arguments, so the answer is the TypeScript's.
//!
//! **An action's output schema** (`outputSchemaFor`, `validateActionResult`) is answered by
//! `core::output_schemas` (rust/W8.md R4), from the packs' schemas as data, with the same rule:
//! where it cannot vouch, the call goes to the pack (`crate::pack::ask`) or Node as before.

use std::rc::Rc;

use rusqlite::OptionalExtension;
use rusqlite::types::Value as Sql;
use serde_json::{Value, json};

use super::seams::{LocalFuture, Pack};
use super::side_call_slots::AbortSignal;
use crate::core::store::Store;
use crate::ported::registry;

/// `isThreadPerConversationAction`: the assistant's and the scenario chat's own actions.
const PER_CONVERSATION_ACTIONS: [&str; 2] = ["assist", "scenario"];

/// The core's pack seam: the registry answered here, a pack's contributions asked of the pack.
pub struct CorePack {
    /// Node's pack, with what it wrote while answering heard first (`HeardPack`).
    node: Rc<dyn Pack>,
    store: Rc<Store>,
    /// Whether this launch owns `pack-developer`.
    rust_pack: bool,
    /// Whether the registry is answered here: not while `ported.registryFold.test.ts`'s cases are
    /// gathered from the scenarios (`EO_REGISTRY_CAPTURE`, `shell/coreLoop.ts`), when every
    /// `registry.*` call is the backend's to answer and write down.
    native: bool,
}

impl CorePack {
    pub fn new(node: Rc<dyn Pack>, store: Rc<Store>, rust_pack: bool) -> Self {
        Self {
            node,
            store,
            rust_pack,
            native: std::env::var_os("EO_REGISTRY_CAPTURE").is_none_or(|file| file.is_empty()),
        }
    }

    /// What the core answers itself, or `None` for Node.
    fn answer(&self, method: &str, args: &Value) -> Option<Result<Value, String>> {
        let read =
            |read: &dyn Fn(&rusqlite::Connection) -> Result<Option<Value>, String>| match self
                .store
                .read(|connection| Ok(read(connection)))
            {
                Err(thrown) => Some(Err(thrown.0)),
                Ok(Err(message)) => Some(Err(message)),
                Ok(Ok(answer)) => answer.map(Ok),
            };
        match method {
            "builtin" => Some(Ok(builtin(args["action"].as_str()))),
            "dispatchRefusal" => Some(Ok(crate::pack::missing_pack_refusal(
                crate::pack::installed().len(),
                args["role"].as_str(),
                &js_string(&args["action"]),
            )
            .map_or(Value::Null, Value::String))),
            "reusesThreadPerItem" => read(&|connection| reuses_thread_per_item(connection, args)),
            "definedActionFor" => read(&|connection| {
                let Some(item) = item(connection, &args["itemId"])? else {
                    return Ok(None);
                };
                Ok(
                    defined_action_for(connection, &item, args["role"].as_str(), args)?
                        .map(Value::Bool),
                )
            }),
            "packMeaningInForce" => read(&|connection| {
                let Some(item) = item(connection, &args["itemId"])? else {
                    return Ok(None);
                };
                // A preview's agent is not its own role's (EO-313): `previewAt === null ? role : null`.
                let role = if item.preview {
                    None
                } else {
                    args["role"].as_str()
                };
                Ok(defined_action_for(connection, &item, role, args)?
                    .map(|defined| Value::Bool(!defined)))
            }),
            "actionLearningReviewed" => read(&|connection| {
                let Some(item) = item(connection, &args["itemId"])? else {
                    return Ok(None);
                };
                action_learning_reviewed(connection, &item, args)
            }),
            // What an action's run is asked to produce, and whether it did (rust/W8.md R4).
            "outputSchemaFor" | "validateActionResult" => {
                read(&|connection| crate::core::output_schemas::answer(connection, method, args))
            }
            "proposedActionsProblem" => read(&|connection| {
                if item(connection, &args["itemId"])?.is_none() {
                    return Ok(None);
                }
                // `ProposedActionsSchema.safeParse(reply.actions ?? [])`: nothing proposed is no
                // problem, and neither is a reply that is not an object or a list that is not one.
                let value = &args["value"];
                if !value.is_object() {
                    return Ok(Some(Value::Null));
                }
                match value.get("actions") {
                    None | Some(Value::Null) => Ok(Some(Value::Null)),
                    Some(Value::Array(actions)) if actions.is_empty() => Ok(Some(Value::Null)),
                    Some(Value::Array(_)) => Ok(None),
                    Some(_) => Ok(Some(Value::Null)),
                }
            }),
            _ => None,
        }
    }
}

impl Pack for CorePack {
    fn call(
        &self,
        kind: &str,
        method: &str,
        args: Value,
        cancel: Option<AbortSignal>,
    ) -> LocalFuture<Result<Value, String>> {
        if kind == "registry"
            && self.native
            && let Some(answer) = self.answer(method, &args)
        {
            return Box::pin(std::future::ready(answer));
        }
        // What approving a suggestion asks (`suggestionDoors`), answered on the core's own rows
        // so `items:decide` waits on nothing in Node between the comment and the move (W8 C4a).
        if kind == "suggestions"
            && let Some(answer) =
                crate::core::channels::pipelines::suggestions::answer(&self.store, method, &args)
        {
            return Box::pin(std::future::ready(answer));
        }
        if self.rust_pack
            && crate::pack::contribution_of(kind, method)
            && let Some(pack) = crate::pack::installed().first()
        {
            // One pack is installed; which of several answers a contribution is decided when a
            // second Rust pack exists to ask.
            return crate::pack::ask(pack.as_ref(), &*self.node, kind, method, args, cancel);
        }
        self.node.call(kind, method, args, cancel)
    }
}

/// `packMeaningInForce(db, requireItem(db, itemId), role, action)`, as the core answers
/// `registry.packMeaningInForce`, for a pack's own code answering in Rust (rust/W8.md P5):
/// `Ok(None)` where the core cannot vouch (the item is not there, a trial proposes actions, a
/// role's definition is outside what the core can read), and the pack hands the question to
/// Node's pack as before.
pub fn pack_meaning_in_force(
    connection: &rusqlite::Connection,
    item_id: &str,
    role: Option<&str>,
    action: &str,
) -> Result<Option<bool>, String> {
    let Some(item) = item(connection, &json!(item_id))? else {
        return Ok(None);
    };
    let role = if item.preview { None } else { role };
    Ok(
        defined_action_for(connection, &item, role, &json!({ "action": action }))?
            .map(|defined| !defined),
    )
}

/// `String(value)` for what the core sends: a string as itself.
fn js_string(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => "null".into(),
        other => other.to_string(),
    }
}

/// `{ builtin: isBuiltinAction(registry, named), results: builtinResults(registry, named) }`.
fn builtin(action: Option<&str>) -> Value {
    let found = action.and_then(registry::builtin);
    json!({
        "builtin": found.is_some(),
        "results": found.map_or(Value::Null, |builtin| json!(builtin.results)),
    })
}

/// What `registryForItem` reads of an item.
struct Subject {
    preview: bool,
    /// On a trial whose proposed actions are laid over the installation's.
    proposals: bool,
}

/// The item asked about, or `None` where it is not there (Node's `requireItem` says so).
fn item(connection: &rusqlite::Connection, id: &Value) -> Result<Option<Subject>, String> {
    let Some(id) = id.as_str() else {
        return Ok(None);
    };
    let row = connection
        .query_row(
            "SELECT pipeline_id, trial_at, preview_at FROM items WHERE id = ?1",
            [id],
            |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, Sql>(1)?,
                    row.get::<_, Sql>(2)?,
                ))
            },
        )
        .optional()
        .map_err(|error| error.to_string())?;
    let Some((pipeline, trial_at, preview_at)) = row else {
        return Ok(None);
    };
    let proposals = match pipeline {
        Some(pipeline) if !matches!(trial_at, Sql::Null) => trial_proposes(connection, &pipeline)?,
        _ => false,
    };
    Ok(Some(Subject {
        preview: !matches!(preview_at, Sql::Null),
        proposals,
    }))
}

/// `readTrialActions(db, pipelineId).length > 0`, short of the schema: anything but a trial with
/// no list, or an empty one, is laid over the installation's, which Node answers.
pub(crate) fn trial_proposes(
    connection: &rusqlite::Connection,
    pipeline: &str,
) -> Result<bool, String> {
    let row = connection
        .query_row(
            "SELECT trial_at, trial_actions FROM pipelines WHERE id = ?1",
            [pipeline],
            |row| Ok((row.get::<_, Sql>(0)?, row.get::<_, Sql>(1)?)),
        )
        .optional()
        .map_err(|error| error.to_string())?;
    let Some((trial_at, actions)) = row else {
        return Ok(false);
    };
    if matches!(trial_at, Sql::Null) {
        return Ok(false);
    }
    Ok(match actions {
        Sql::Null => false,
        Sql::Text(text) => {
            !matches!(
                serde_json::from_str::<Value>(&text),
                Ok(Value::Array(actions)) if actions.is_empty()
            ) && !matches!(serde_json::from_str::<Value>(&text), Ok(Value::Null))
        }
        _ => true,
    })
}

/// `definedActionFor(registryForItem(db, item), role, action) !== undefined`, or `None` where the
/// answer is Node's (a trial's proposals, a definition the core cannot vouch for).
fn defined_action_for(
    connection: &rusqlite::Connection,
    item: &Subject,
    role: Option<&str>,
    args: &Value,
) -> Result<Option<bool>, String> {
    if item.proposals {
        return Ok(None);
    }
    let Some(role) = role else {
        return Ok(Some(false));
    };
    let action = js_string(&args["action"]);
    let Some(defined) = crate::ported::knowledge::defined_actions(connection)? else {
        return Ok(None);
    };
    Ok(Some(defined.iter().any(|(held, actions)| {
        held == role
            && actions
                .iter()
                .any(|view| view["action"].as_str() == Some(action.as_str()))
    })))
}

/// `actionLearningReviewed(registryForItem(db, item), role, action)`: the person's setting, else
/// whether what the action is (`actionFactsFor`) turns its review off. A role's own definition
/// says nothing of it (`roleActionFactsOf`), so it is on.
fn action_learning_reviewed(
    connection: &rusqlite::Connection,
    item: &Subject,
    args: &Value,
) -> Result<Option<Value>, String> {
    let role = args["role"].as_str();
    let action = js_string(&args["action"]);
    if let Some(role) = role {
        let set = connection
            .query_row(
                "SELECT learning_review FROM action_settings WHERE role = ?1 AND action = ?2",
                [role, action.as_str()],
                |row| row.get::<_, i64>(0),
            )
            .optional()
            .map_err(|error| error.to_string())?;
        if let Some(set) = set {
            return Ok(Some(Value::Bool(set != 0)));
        }
        match defined_action_for(connection, item, Some(role), args)? {
            None => return Ok(None),
            Some(true) => return Ok(Some(Value::Bool(true))),
            Some(false) => {}
        }
    } else if item.proposals {
        return Ok(None);
    }
    let shipped = registry::shipped_action(role, &action);
    Ok(Some(Value::Bool(
        shipped.and_then(|facts| facts.learning_review) != Some(false),
    )))
}

/// `reusesThreadPerItem(registry, requireAgent(db, agentId), action)`: a pack's role says, the
/// person's assistant and scenario chat continuing per conversation; another role, its agent's
/// own `reuseThreadPerItem`.
fn reuses_thread_per_item(
    connection: &rusqlite::Connection,
    args: &Value,
) -> Result<Option<Value>, String> {
    let Some(id) = args["agentId"].as_str() else {
        return Ok(None);
    };
    let row = connection
        .query_row(
            "SELECT role, config FROM agents WHERE id = ?1",
            [id],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, Sql>(1)?)),
        )
        .optional()
        .map_err(|error| error.to_string())?;
    let Some((role, config)) = row else {
        return Ok(None);
    };
    if let Some(role) = registry::role(&role) {
        return Ok(Some(Value::Bool(match role.thread_reuse {
            registry::ThreadReuse::Always(flag) => flag,
            registry::ThreadReuse::PerConversation => args["action"]
                .as_str()
                .is_some_and(|action| PER_CONVERSATION_ACTIONS.contains(&action)),
        })));
    }
    let config = match config {
        Sql::Text(text) => serde_json::from_str::<Value>(&text).unwrap_or(Value::Null),
        _ => return Ok(None),
    };
    Ok(Some(Value::Bool(
        config["reuseThreadPerItem"] == Value::Bool(true),
    )))
}
