//! `items:brief` (`ipc/itemBrief.ts`' `getItemBrief`, EO-827, rust/W8.md LD-1): what a person's
//! decision on an item is about, the brief behind "Show details" on the item page's decision bar.
//!
//! The step the item stands on decides what is shown, read by the item's own version of the
//! step. One that declares a brief shows exactly its parts, in order. One that declares none
//! shows what an installed pack computes for it, where one recognises the step (EO-828,
//! [`crate::pack::Pack::render_brief`], each pack's renderers in pack order, the first to answer
//! shown); and otherwise the default: its instructions summary, the item's current output, and the
//! newest verdict the step before it gave. A renderer that fails is said on the brief, ahead of
//! the default (invariant 8).
//!
//! Answered on the actor wherever the core owns `core`. The renderers are asked of the pack the
//! supervisor asks (`call pack.briefs.render`): the installed Rust packs' where the core owns the
//! developer pack's switch (`pack-developer`), Node's packs' (`packRenderedBrief`) where it does
//! not (rust/W8.md LE-2); the thread and the default are read here either way. Parity: `ported.itemBrief.test.ts` records
//! `ported-item-brief.json` through the TypeScript's handler with the developer pack's renderers,
//! and `apps/shell/tests/ported/item_brief.rs` replays it.

use std::collections::HashMap;
use std::rc::Rc;

use rusqlite::Connection;
use serde_json::{Map, Value, json};

use crate::core::repo;
use crate::core::store::{Outcome, Store, Thrown};
use crate::core::supervisor::seams::LocalFuture;
use crate::ported::{ok, refused};

/// The channel answered here.
pub const CHANNELS: [&str; 1] = ["items:brief"];

/// `VERDICT_COMMENT_KINDS`.
const VERDICT_COMMENT_KINDS: [&str; 3] = ["approval", "rejection", "decision"];

/// `LOCAL_PERSON_ID` (`packages/core`): the person a solo desktop is, whom `authorName` calls
/// "you".
const LOCAL_PERSON_ID: &str = "01a0a0af-6d78-73d8-9954-953391d30f68";

/// `handleIpcRequest`'s answer to a handler that threw.
fn internal_error(error: &str) -> Value {
    eprintln!("[eo-core] items:brief could not be answered: {error}");
    json!({ "ok": false, "error": { "message": "Internal error" } })
}

/// The channel's answer to `payload` (`{ itemId: z.string() }`), in the envelope, with the
/// installed Rust packs' renderers.
pub fn answer(store: Rc<Store>, payload: Option<&Value>) -> LocalFuture<Value> {
    answer_with(store, payload, None)
}

/// The channel's answer to `payload`, its renderers the installed Rust packs' (`node` none) or
/// what `node` answers `call pack.briefs.render` with: Node's packs', where the core answers the
/// channel without owning the developer pack (rust/W8.md LE-2).
pub fn answer_with(
    store: Rc<Store>,
    payload: Option<&Value>,
    node: Option<Rc<dyn crate::core::supervisor::seams::Pack>>,
) -> LocalFuture<Value> {
    match super::records::files::one_string(payload, "itemId") {
        Err(issues) => Box::pin(std::future::ready(refused(CHANNELS[0], issues))),
        Ok(item_id) => Box::pin(async move {
            let renderers = match &node {
                None => Renderers::Installed,
                Some(node) => Renderers::Asked(node.as_ref()),
            };
            match item_brief_with(&store, &item_id, renderers).await {
                Ok(brief) => ok(brief),
                Err(Thrown(error)) => internal_error(&error),
            }
        }),
    }
}

/// Whose renderers compute a brief for a step that declares none.
pub enum Renderers<'a> {
    /// The installed Rust packs', in pack order.
    Installed,
    /// Node's packs', asked as `call pack.briefs.render` (`packRenderedBrief`).
    Asked(&'a dyn crate::core::supervisor::seams::Pack),
}

/// `packRenderedBrief(db, itemId)` over the installed Rust packs' renderers: what the core's
/// composition answers `call pack.briefs.render` with where it owns the developer pack
/// (`CorePack`), the item's thread read again for its context. Nothing where the item or its step
/// is not there.
pub async fn rendered_for(store: &Rc<Store>, item_id: &str) -> Outcome<Value> {
    let nothing = json!({ "parts": null, "problems": [] });
    let Some(item) =
        store.read(|connection| crate::core::store::items::get_item(connection, item_id))?
    else {
        return Ok(nothing);
    };
    let Some(step) = store.read(|connection| repo::versions::step_for_item(connection, &item))?
    else {
        return Ok(nothing);
    };
    if crate::pack::installed()
        .iter()
        .all(|pack| pack.brief_renderers().is_empty())
    {
        return Ok(nothing);
    }
    let context = Thread::read(store, item)?.brief_context(store, &step)?;
    Ok(rendered_installed(store, &context).await)
}

/// `renderedBrief(context, renderers)` over the installed Rust packs' renderers: the first that
/// answers with parts (`parts`, else null), and a part for each that failed before it
/// (`problems`).
pub async fn rendered_installed(store: &Rc<Store>, context: &Value) -> Value {
    let mut problems = Vec::new();
    let renderers: Vec<(&dyn crate::pack::Pack, &'static str)> = crate::pack::installed()
        .iter()
        .flat_map(|pack| {
            pack.brief_renderers()
                .iter()
                .map(move |id| (pack.as_ref(), *id))
        })
        .collect();
    for (pack, id) in renderers {
        match pack
            .render_brief(id, Rc::clone(store), context.clone())
            .await
        {
            Ok(Some(parts)) if !parts.is_empty() => {
                return json!({ "parts": parts, "problems": problems });
            }
            Ok(_) => {}
            // Said on the brief rather than swallowed (invariant 8): the person gets the
            // default, and why it is not what this step usually shows.
            Err(message) => problems.push(part(
                "computed",
                "This step's own brief could not be worked out",
                Some(&format!("{id}: {message}")),
                None,
            )),
        }
    }
    json!({ "parts": null, "problems": problems })
}

/// `part(show, heading, body, comment?)`: an `ItemBriefPart`.
pub fn part(
    show: &str,
    heading: &str,
    body: Option<&str>,
    comment: Option<(&str, &Value)>,
) -> Value {
    json!({
        "show": show,
        "heading": heading,
        "body": body,
        "author": comment.map(|(author, _)| author),
        "createdAt": comment.map_or(Value::Null, |(_, at)| at.clone()),
    })
}

/// `getItemBrief(db, { itemId }, packBriefs())`.
pub async fn item_brief(store: &Rc<Store>, item_id: &str) -> Outcome<Value> {
    item_brief_with(store, item_id, Renderers::Installed).await
}

/// [`item_brief`], with the renderers `renderers` names.
pub async fn item_brief_with(
    store: &Rc<Store>,
    item_id: &str,
    renderers: Renderers<'_>,
) -> Outcome<Value> {
    let Some(item) =
        store.read(|connection| crate::core::store::items::get_item(connection, item_id))?
    else {
        return Ok(Value::Null);
    };
    let Some(step) = store.read(|connection| repo::versions::step_for_item(connection, &item))?
    else {
        return Ok(json!({ "declared": false, "parts": [] }));
    };

    let thread = Thread::read(store, item)?;
    if let Some(Value::Array(declared)) = step.get("brief") {
        let parts = declared
            .iter()
            .map(|declared| thread.declared(store, declared))
            .collect::<Outcome<Vec<Value>>>()?;
        return Ok(json!({ "declared": true, "parts": parts }));
    }

    // What a pack computes for a step it recognises (EO-828), in place of the default; the first
    // to answer is shown. Never on a step that declares its own, which returned above.
    let rendered = match renderers {
        Renderers::Installed => {
            let any = crate::pack::installed()
                .iter()
                .any(|pack| !pack.brief_renderers().is_empty());
            if any {
                let context = thread.brief_context(store, &step)?;
                rendered_installed(store, &context).await
            } else {
                json!({ "parts": null, "problems": [] })
            }
        }
        Renderers::Asked(node) => node
            .call("briefs", "render", json!({ "itemId": item_id }), None)
            .await
            .map_err(Thrown)?,
    };
    if let Some(parts) = rendered["parts"]
        .as_array()
        .filter(|parts| !parts.is_empty())
    {
        return Ok(json!({ "declared": false, "parts": parts }));
    }

    let mut parts = rendered["problems"].as_array().cloned().unwrap_or_default();
    if let Some(summary) = step.get("instructionsSummary").and_then(Value::as_str)
        && !crate::ported::js_trim(summary).is_empty()
    {
        parts.push(part("summary", "What this step asks", Some(summary), None));
    }
    parts.push(thread.current_output());
    parts.push(thread.verdict_before(store, &step)?);
    Ok(json!({ "declared": false, "parts": parts }))
}

/// One item's thread, read once, with what says which step wrote each comment.
struct Thread {
    item: Value,
    /// Oldest first, ties by id.
    comments: Vec<Value>,
    runs: HashMap<String, Value>,
    /// Every move, oldest first, ties by id.
    moves: Vec<Value>,
    agents: HashMap<String, Value>,
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

impl Thread {
    fn read(store: &Store, item: Value) -> Outcome<Self> {
        let item_id = text(&item, "id").unwrap_or_default().to_owned();
        let comments = crate::core::store::comments::list_comments_for_item(store, &item_id)?;
        let (runs, moves, agents) = store.read(|connection| {
            Ok((
                repo::runs::list_runs_for_item(connection, &item_id, None)?,
                repo::transitions::list_transitions_for_item(connection, &item_id)?,
                repo::agents::list_agents(connection)?,
            ))
        })?;
        let keyed = |rows: Vec<Value>| {
            rows.into_iter()
                .filter_map(|row| text(&row, "id").map(str::to_owned).map(|id| (id, row)))
                .collect::<HashMap<String, Value>>()
        };
        Ok(Self {
            item,
            comments,
            runs: keyed(runs),
            // `listTransitionsForItem` orders by `ts` then id, as the brief sorts them.
            moves,
            agents: keyed(agents),
        })
    }

    /// The newest move onto `step_id`.
    fn arrival(&self, step_id: Option<&Value>) -> Option<&Value> {
        self.moves
            .iter()
            .rev()
            .find(|each| each.get("toStepId") == step_id)
    }

    /// `briefContext(step)`: what a pack is told about the decision (EO-828).
    fn brief_context(&self, store: &Store, step: &Value) -> Outcome<Value> {
        let from = self
            .arrival(step.get("id"))
            .and_then(|arrival| arrival.get("fromStepId"))
            .and_then(Value::as_str);
        store.read(|connection| {
            let template_step_id = template_step_id_of(
                connection,
                text(step, "pipelineId"),
                text(step, "id").unwrap_or_default(),
            )?;
            let came_from = match from {
                None => Value::Null,
                Some(from) => {
                    let from_step = match graph_step(connection, &self.item, from)? {
                        Some(found) => Some(found),
                        None => repo::pipelines::get_step(connection, from)?,
                    };
                    let template = match &from_step {
                        None => Value::Null,
                        Some(from_step) => {
                            template_step_id_of(connection, text(from_step, "pipelineId"), from)?
                                .map_or(Value::Null, Value::String)
                        }
                    };
                    let of = |key: &str| {
                        from_step
                            .as_ref()
                            .and_then(|from_step| from_step.get(key))
                            .filter(|value| !value.is_null())
                            .cloned()
                            .unwrap_or(Value::Null)
                    };
                    json!({
                        "stepId": from,
                        "templateStepId": template,
                        "type": of("type"),
                        "action": of("entryAction"),
                    })
                }
            };
            Ok(json!({
                "item": self.item,
                "step": step,
                "templateStepId": template_step_id,
                "cameFrom": came_from,
            }))
        })
    }

    /// `currentOutput()`.
    fn current_output(&self) -> Value {
        match self
            .comments
            .iter()
            .rev()
            .find(|comment| comment["kind"] == "output")
        {
            None => part("output", "Current output", None, None),
            Some(output) => self.shown("output", "Current output", output),
        }
    }

    /// `verdictBefore(step)`: the newest verdict from the step the item came to this one from.
    fn verdict_before(&self, store: &Store, step: &Value) -> Outcome<Value> {
        let arrival = self.arrival(step.get("id"));
        let before = arrival
            .and_then(|arrival| arrival.get("fromStepId"))
            .filter(|before| !before.is_null());
        let (Some(arrival), Some(before)) = (arrival, before) else {
            return Ok(part("comment", "Verdict from the step before", None, None));
        };
        let before_id = before.as_str().unwrap_or_default();
        let heading = format!("Verdict from {}", self.step_name(store, before_id)?);
        let arrived = arrival["ts"].as_f64().unwrap_or(f64::NAN);
        let verdict = self.newest(|comment| {
            comment["kind"]
                .as_str()
                .is_some_and(|kind| VERDICT_COMMENT_KINDS.contains(&kind))
                && comment["createdAt"]
                    .as_f64()
                    .is_some_and(|at| at <= arrived)
                && self.step_of(comment).as_ref() == Some(before)
        });
        Ok(match verdict {
            None => part("comment", &heading, None, None),
            Some(verdict) => self.shown("comment", &heading, verdict),
        })
    }

    /// `declared(declared)`: one part a step declares.
    fn declared(&self, store: &Store, declared: &Value) -> Outcome<Value> {
        match text(declared, "show") {
            Some("output") => {
                let step = declared.get("step").cloned().unwrap_or(Value::Null);
                let heading = format!(
                    "Output of {}",
                    self.step_name(store, step.as_str().unwrap_or_default())?
                );
                let output = self.newest(|comment| {
                    comment["kind"] == "output" && self.step_of(comment).as_ref() == Some(&step)
                });
                Ok(match output {
                    None => part("output", &heading, None, None),
                    Some(output) => self.shown("output", &heading, output),
                })
            }
            Some("comment") => {
                let kind = text(declared, "kind");
                let role = text(declared, "role");
                let heading = [
                    kind.map_or_else(
                        || "Newest comment".to_owned(),
                        |kind| format!("Newest {kind}"),
                    ),
                    role.map_or_else(String::new, |role| format!(" by {role}")),
                ]
                .join("");
                let found = self.newest(|comment| {
                    kind.is_none_or(|kind| comment["kind"] == kind)
                        && role.is_none_or(|role| self.role_of(comment) == role)
                });
                Ok(match found {
                    None => part("comment", &heading, None, None),
                    Some(found) => self.shown("comment", &heading, found),
                })
            }
            _ => {
                // `field?.label ?? fieldLabel(declared.field)`: a field's label is its name's
                // either way (`specFields`).
                let field = text(declared, "field").unwrap_or_default();
                let value = self
                    .item
                    .get("spec")
                    .and_then(Value::as_object)
                    .and_then(|spec| spec.get(field));
                Ok(part(
                    "field",
                    &crate::ported::jobs::field_label(field),
                    field_text(value).as_deref(),
                    None,
                ))
            }
        }
    }

    fn shown(&self, show: &str, heading: &str, comment: &Value) -> Value {
        let author = self.author_of(comment);
        part(
            show,
            heading,
            comment["body"].as_str(),
            Some((&author, &comment["createdAt"])),
        )
    }

    fn newest(&self, matches: impl Fn(&Value) -> bool) -> Option<&Value> {
        self.comments.iter().rev().find(|comment| matches(comment))
    }

    /// `stepOf(comment)`: its run's step, where a run wrote it, and otherwise the step the item
    /// stood on when it was posted; a move in the same millisecond is read as coming after it.
    fn step_of(&self, comment: &Value) -> Option<Value> {
        let run = text(comment, "runId").and_then(|run| self.runs.get(run));
        if let Some(step) = run
            .and_then(|run| run.get("stepId"))
            .filter(|step| !step.is_null())
        {
            return Some(step.clone());
        }
        let first = self
            .moves
            .first()
            .and_then(|first| first.get("fromStepId"))
            .filter(|from| !from.is_null());
        let mut standing = first
            .or_else(|| self.item.get("stepId"))
            .filter(|step| !step.is_null())
            .cloned();
        let posted = comment["createdAt"].as_f64().unwrap_or(f64::NAN);
        for each in &self.moves {
            // `move.ts >= comment.createdAt`: a comparison with NaN is false, and the loop goes on.
            if each["ts"].as_f64().is_some_and(|ts| ts >= posted) {
                break;
            }
            standing = each.get("toStepId").filter(|to| !to.is_null()).cloned();
        }
        standing
    }

    /// `roleOf(comment)`: an agent's role, or the kind of author anybody else is.
    fn role_of(&self, comment: &Value) -> String {
        let author_type = text(comment, "authorType").unwrap_or_default();
        if author_type != "agent" {
            return author_type.to_owned();
        }
        text(comment, "authorId")
            .and_then(|id| self.agents.get(id))
            .and_then(|agent| agent.get("role"))
            .filter(|role| !role.is_null())
            .map_or_else(
                || "agent".to_owned(),
                |role| eo_js::Js::of(role).to_js_string(),
            )
    }

    /// `authorName(comment, agents)`, read by the solo desktop's person.
    fn author_of(&self, comment: &Value) -> String {
        let author_id = comment.get("authorId").and_then(Value::as_str);
        match text(comment, "authorType").unwrap_or_default() {
            "human" => match author_id {
                None | Some(LOCAL_PERSON_ID) => "you".to_owned(),
                Some(_) => "somebody else".to_owned(),
            },
            "engine" => "EO".to_owned(),
            "module" => "a module".to_owned(),
            _ => match author_id {
                // `(authorId && …) ?? "unknown agent"`: an empty id is falsy, and not nullish.
                Some("") => String::new(),
                Some(id) => self
                    .agents
                    .get(id)
                    .and_then(|agent| agent.get("name"))
                    .filter(|name| !name.is_null())
                    .map_or_else(
                        || "unknown agent".to_owned(),
                        |name| eo_js::Js::of(name).to_js_string(),
                    ),
                None => "unknown agent".to_owned(),
            },
        }
    }

    /// `stepName(id)`: the item's own version's name for the step, the row's, or the id.
    fn step_name(&self, store: &Store, id: &str) -> Outcome<String> {
        store.read(|connection| {
            let step = match graph_step(connection, &self.item, id)? {
                Some(step) => Some(step),
                None => repo::pipelines::get_step(connection, id)?,
            };
            Ok(step
                .and_then(|step| step.get("name").and_then(Value::as_str).map(str::to_owned))
                .unwrap_or_else(|| id.to_owned()))
        })
    }
}

/// `graphForItem(db, item).steps.find((step) => step.id === id)`.
fn graph_step(connection: &Connection, item: &Value, id: &str) -> rusqlite::Result<Option<Value>> {
    let graph = repo::versions::graph_for_item(connection, item)?;
    Ok(graph["steps"]
        .as_array()
        .and_then(|steps| steps.iter().find(|step| step["id"] == id))
        .cloned())
}

/// `templateStepIdOf(db, pipelineId, stepId)`: the template's id for a step, where its pipeline
/// was made from one.
pub fn template_step_id_of(
    connection: &Connection,
    pipeline_id: Option<&str>,
    step_id: &str,
) -> rusqlite::Result<Option<String>> {
    let Some(pipeline_id) = pipeline_id else {
        return Ok(None);
    };
    let held: Option<Option<String>> = connection
        .query_row(
            "SELECT template_step_ids FROM pipelines WHERE pipelines.id = ?1",
            [pipeline_id],
            |row| row.get(0),
        )
        .map(Some)
        .or_else(|error| match error {
            rusqlite::Error::QueryReturnedNoRows => Ok(None),
            other => Err(other),
        })?;
    let Some(held) = held else {
        return Ok(None);
    };
    let ids = held
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| match value {
            Value::Object(map) => Some(map),
            _ => None,
        })
        .unwrap_or_default();
    Ok(js_entries(&ids)
        .into_iter()
        .find(|(_, own)| own.as_str() == Some(step_id))
        .map(|(key, _)| key.clone()))
}

/// `Object.entries(map)`, in the order JavaScript gives them: integer keys first, ascending, then
/// the rest as written.
fn js_entries(map: &Map<String, Value>) -> Vec<(&String, &Value)> {
    let index = |key: &str| -> Option<u32> {
        if key == "0" {
            return Some(0);
        }
        if key.starts_with('0') || key.is_empty() || !key.bytes().all(|byte| byte.is_ascii_digit())
        {
            return None;
        }
        key.parse::<u32>().ok().filter(|index| *index < u32::MAX)
    };
    let mut indexed: Vec<(u32, (&String, &Value))> = map
        .iter()
        .filter_map(|(key, value)| index(key).map(|at| (at, (key, value))))
        .collect();
    indexed.sort_by_key(|(at, _)| *at);
    let mut entries: Vec<(&String, &Value)> = indexed.into_iter().map(|(_, pair)| pair).collect();
    entries.extend(map.iter().filter(|(key, _)| index(key).is_none()));
    entries
}

/// `fieldText(value)`: text as written, a list as a list, nothing as null.
fn field_text(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::Null => None,
        Value::String(text) if text.is_empty() => None,
        Value::String(text) => Some(text.clone()),
        Value::Array(entries) if entries.is_empty() => None,
        Value::Array(entries) => Some(
            entries
                .iter()
                .map(|entry| format!("- {}", eo_js::Js::of(entry).to_js_string()))
                .collect::<Vec<_>>()
                .join("\n"),
        ),
        Value::Bool(flag) => Some(if *flag { "Yes" } else { "No" }.to_owned()),
        object @ Value::Object(_) => Some(format!(
            "```json\n{}\n```",
            crate::core::memory::js::stringify_pretty(object)
        )),
        Value::Number(number) => Some(eo_js::number_to_string(number.as_f64().unwrap_or(f64::NAN))),
    }
}
