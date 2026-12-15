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
//! the grammar the core can tell ajv compiles (`ported::knowledge::defined_actions`), the
//! installation's or one a trial item's draft proposes (laid over them here as
//! `registryForItem`'s `withProposedActions` lays them, rust/W8.md LE-2), where the item or agent
//! asked about is not there (`requireItem` throws its own words), and where an assistant draft
//! proposes actions (`proposedActionsProblem`, zod's `ProposedActionsSchema`), the question is asked of Node's registry, as before R1. Each such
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
use crate::core::output_schemas::ajv;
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
                let item = required_item(connection, args)?;
                Ok(
                    defined_action_for(connection, &item, args["role"].as_str(), args)?
                        .map(Value::Bool),
                )
            }),
            "packMeaningInForce" => read(&|connection| {
                let item = required_item(connection, args)?;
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
                let item = required_item(connection, args)?;
                action_learning_reviewed(connection, &item, args)
            }),
            // What an action's run is asked to produce, and whether it did (rust/W8.md R4).
            "outputSchemaFor" | "validateActionResult" => read(&|connection| {
                required_item(connection, args)?;
                crate::core::output_schemas::answer(connection, method, args)
            }),
            "proposedActionsProblem" => read(&|connection| {
                required_item(connection, args)?;
                proposed_actions_problem(&args["value"])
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
        // What the installed Rust packs compute for a decision's brief (`items:brief`, W8 LE-2).
        if self.rust_pack && kind == "briefs" && method == "render" {
            let store = Rc::clone(&self.store);
            let item_id = js_string(&args["itemId"]);
            return Box::pin(async move {
                crate::core::channels::item_brief::rendered_for(&store, &item_id)
                    .await
                    .map_err(|thrown| thrown.0)
            });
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
/// `Ok(None)` where the core cannot vouch (the item is not there, a role's definition, the
/// installation's or a trial's proposal, is outside what the core can read), and the pack hands
/// the question to Node's pack as before.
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
    /// The pipeline of a trial whose proposed actions are laid over the installation's.
    proposals: Option<String>,
}

/// `String(value)` of an argument, `undefined` where it was not sent.
fn js_string_of(args: &Value, key: &str) -> String {
    args.get(key)
        .map_or_else(|| "undefined".to_owned(), js_string)
}

/// `requireItem(db, itemId)`: the item, or the TypeScript's throw (`shell/coreLoop.ts`), which
/// the core says itself now that nothing else is there to (rust/W8.md LD-1).
fn required_item(connection: &rusqlite::Connection, args: &Value) -> Result<Subject, String> {
    item(connection, &args["itemId"])?
        .ok_or_else(|| format!("item {} not found", js_string_of(args, "itemId")))
}

/// `proposedActionsProblem(registryForItem(db, item), reply)`: what this installation's save
/// would refuse of the action definitions an assistant draft proposes, or `null` where it would
/// write every one, or where nothing parses as `ProposedActionsSchema` (rust/W8.md LD-1).
///
/// What the schema leaves to the registry (`withProposedActions`) is whether a role's action is
/// one its pack ships (`readActionDefinitionDraft`'s `shipsAction`), and whether the answer
/// document the definition makes compiles (`compiledSchemaFor`), which the core's one JSON
/// Schema judge says (`output_schemas::ajv`). `None` where the judge cannot (a field named after
/// one of `Object.prototype`'s, say): the call is Node's.
fn proposed_actions_problem(reply: &Value) -> Result<Option<Value>, String> {
    if !reply.is_object() {
        return Ok(Some(Value::Null));
    }
    let actions = match reply.get("actions") {
        None | Some(Value::Null) => return Ok(Some(Value::Null)),
        Some(actions) => actions,
    };
    let Some(parsed) = proposed_actions(actions) else {
        return Ok(Some(Value::Null));
    };
    let mut problems = Vec::new();
    for proposed in parsed {
        let draft = core_schemas_actiondefinition_rs::port::proposed_action_draft(proposed)?;
        let draft_role = js_string(&draft["role"]);
        let action = js_string(&draft["action"]);
        let role = crate::ported::js_trim(&draft_role);
        if !role.is_empty() && registry::role_ships_action(role, &action) {
            problems.push(format!(
                "- {draft_role}'s \"{action}\": The {role} role's \"{action}\" action cannot be redefined: it ships with the role, and the pack that ships it decides its shape."
            ));
            continue;
        }
        match crate::ported::knowledge::answer_compiles(&draft)? {
            ajv::Compiled::Compiles => {}
            ajv::Compiled::Throws(_) => problems.push(format!(
                "- {role}'s \"{action}\": The fields are not a JSON Schema EO can read."
            )),
            ajv::Compiled::Unknown(_) => return Ok(None),
        }
    }
    if problems.is_empty() {
        return Ok(Some(Value::Null));
    }
    let mut lines = vec![
        "An action definition in `actions` cannot be saved on this installation, so the draft was not offered:".to_owned(),
    ];
    lines.extend(problems);
    lines.push("Nothing was written. Fix or remove that entry — a step can simply name an action that already exists — and return the draft again.".to_owned());
    Ok(Some(Value::String(lines.join("\n"))))
}

/// `ACTION_KEY_PATTERN`: `/^[a-z0-9_]+$/`.
fn action_key(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

/// `RESERVED_ANSWER_FIELDS`.
// recorded-literal: the constant RESERVED_ANSWER_FIELDS from @eo/core
const RESERVED_ANSWER_FIELDS: [&str; 2] = ["result", "summary"];

/// `z.string()` with a default where absent.
fn text_or(fields: &serde_json::Map<String, Value>, key: &str, default: &str) -> Option<Value> {
    match fields.get(key) {
        None => Some(json!(default)),
        Some(Value::String(text)) => Some(json!(text)),
        Some(_) => None,
    }
}

/// `ProposedActionsSchema.safeParse(actions)`, as far as whether it succeeds and what it parses
/// to: each entry's shape with its defaults (`ProposedActionShape`, unknown keys dropped), its
/// refinement (each field named, once, and nothing `readActionDefinitionDraft` refuses short of
/// the registry), and each role's action proposed once. `None` where zod would refuse it.
fn proposed_actions(actions: &Value) -> Option<Vec<Value>> {
    let mut parsed = Vec::new();
    let mut pairs = std::collections::HashSet::new();
    for entry in actions.as_array()? {
        let fields_of = entry.as_object()?;
        let role = fields_of.get("role")?.as_str()?;
        let action = fields_of.get("action")?.as_str()?;
        let description = text_or(fields_of, "description", "")?;
        let mut results = Vec::new();
        for result in fields_of.get("results")?.as_array()? {
            let result = result.as_object()?;
            results.push(json!({
                "key": result.get("key")?.as_str()?,
                "label": text_or(result, "label", "")?,
                "meaning": text_or(result, "meaning", "")?,
            }));
        }
        let mut fields = Vec::new();
        let listed = match fields_of.get("fields") {
            None => Vec::new(),
            Some(Value::Array(listed)) => listed.clone(),
            Some(_) => return None,
        };
        for field in &listed {
            let field = field.as_object()?;
            let kind = field.get("type")?.as_str()?;
            if !["string", "number", "integer", "boolean", "string_list"].contains(&kind) {
                return None;
            }
            let required = match field.get("required") {
                None => false,
                Some(Value::Bool(flag)) => *flag,
                Some(_) => return None,
            };
            fields.push(json!({
                "name": field.get("name")?.as_str()?,
                "type": kind,
                "required": required,
                "description": text_or(field, "description", "")?,
            }));
        }
        // The refinement: each field named, once; then the draft's own rules.
        let mut names = std::collections::HashSet::new();
        for field in &fields {
            let name = field["name"].as_str().unwrap_or_default();
            if crate::ported::js_trim(name).is_empty() || !names.insert(name.to_owned()) {
                return None;
            }
            if RESERVED_ANSWER_FIELDS.contains(&name) {
                return None;
            }
        }
        let trimmed = crate::ported::js_trim(role);
        if trimmed.is_empty() || !action_key(action) {
            return None;
        }
        if core_schemas_actiondefinition_rs::port::is_undispatched_action(action.to_owned())
            .unwrap_or(false)
        {
            return None;
        }
        if results.is_empty() {
            return None;
        }
        let mut keys = std::collections::HashSet::new();
        for result in &results {
            let key = result["key"].as_str().unwrap_or_default();
            if !action_key(key) || !keys.insert(key.to_owned()) {
                return None;
            }
        }
        // `ProposedActionsSchema`'s own: each role's action once.
        if !pairs.insert(format!("{trimmed} {action}")) {
            return None;
        }
        parsed.push(json!({
            "role": role,
            "action": action,
            "description": description,
            "results": results,
            "fields": fields,
        }));
    }
    Some(parsed)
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
        Some(pipeline) if !matches!(trial_at, Sql::Null) => {
            trial_proposes(connection, &pipeline)?.then_some(pipeline)
        }
        _ => None,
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

/// A role's definitions as the registry holds them: the role, then its actions' views.
pub(crate) type RoleDefinitions = (String, Vec<Value>);

/// `registryForItem(db, item).actionDefinitions` short of the schemas, as
/// `ported::knowledge::defined_actions` reads the installation's: on a trial whose draft proposes
/// actions (`trial`, its pipeline), the proposals laid over them as `withProposedActions` lays
/// them — every one where the whole draft may be written, else each that may on its own, in the
/// order proposed (rust/W8.md LE-2). `None` where the core cannot vouch for a definition, the
/// installation's or a proposal's ([`crate::ported::agents_writes::with_proposed_actions`]).
pub(crate) fn item_definitions(
    connection: &rusqlite::Connection,
    trial: Option<&str>,
) -> Result<Option<Vec<RoleDefinitions>>, String> {
    let Some(installed) = crate::ported::knowledge::defined_actions(connection)? else {
        return Ok(None);
    };
    let Some(pipeline) = trial else {
        return Ok(Some(installed));
    };
    let proposed = crate::core::repo::trials::read_trial_actions(connection, pipeline)
        .map_err(|error| error.to_string())?;
    if proposed.is_empty() {
        return Ok(Some(installed));
    }
    let Some(whole) = crate::ported::agents_writes::with_proposed_actions(connection, &proposed)?
    else {
        return Ok(None);
    };
    let mut laid = installed;
    let mut lay = |definitions: &Value| {
        for definition in definitions.as_array().into_iter().flatten() {
            let role = js_string(&definition["role"]);
            let action = js_string(&definition["action"]);
            let view = json!({
                "action": action,
                "description": definition["description"],
                "results": definition["results"],
                "packShipped": false,
                "fields": definition["fields"],
            });
            match laid.iter_mut().find(|(held, _)| *held == role) {
                Some((_, actions)) => match actions
                    .iter_mut()
                    .find(|held| held["action"].as_str() == Some(action.as_str()))
                {
                    Some(held) => *held = view,
                    None => actions.push(view),
                },
                None => laid.push((role, vec![view])),
            }
        }
    };
    if whole["ok"] == Value::Bool(true) {
        lay(&whole["definitions"]);
        return Ok(Some(laid));
    }
    for definition in proposed {
        let Some(one) = crate::ported::agents_writes::with_proposed_actions(
            connection,
            std::slice::from_ref(&definition),
        )?
        else {
            return Ok(None);
        };
        if one["ok"] == Value::Bool(true) {
            lay(&one["definitions"]);
        }
    }
    Ok(Some(laid))
}

/// `definedActionFor(registryForItem(db, item), role, action) !== undefined`, or `None` where the
/// answer is Node's (a definition the core cannot vouch for).
fn defined_action_for(
    connection: &rusqlite::Connection,
    item: &Subject,
    role: Option<&str>,
    args: &Value,
) -> Result<Option<bool>, String> {
    let Some(role) = role else {
        return Ok(Some(false));
    };
    let action = js_string(&args["action"]);
    let Some(defined) = item_definitions(connection, item.proposals.as_deref())? else {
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
    // `requireAgent(db, agentId)`: `getAgent(db, String(agentId))`, or its throw.
    let missing = || format!("agent {} not found", js_string_of(args, "agentId"));
    let Some(id) = args["agentId"].as_str() else {
        return Err(missing());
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
        return Err(missing());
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

#[cfg(test)]
mod tests {
    use super::*;

    fn proposing(field: &str) -> Value {
        json!({ "actions": [{
            "role": "implementer",
            "action": "audit",
            "results": [{ "key": "done" }],
            "fields": [{ "name": field, "type": "string" }],
        }] })
    }

    /// A definition the judge reads, and nothing shipped redefined: nothing to say.
    #[test]
    fn a_definition_the_judge_reads_is_no_problem() {
        assert_eq!(
            proposed_actions_problem(&proposing("notes")),
            Ok(Some(Value::Null))
        );
    }

    /// A field named after one of `Object.prototype`'s, which the judge reads since W8 LF-1
    /// (`ajv::compiles`): no problem, and no longer Node's to answer.
    #[test]
    fn a_field_named_after_an_object_prototype_key_is_read() {
        assert_eq!(
            proposed_actions_problem(&proposing("constructor")),
            Ok(Some(Value::Null))
        );
    }
}
