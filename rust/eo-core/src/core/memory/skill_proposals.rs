//! Consolidation's skill proposals, applied (`memory/skillProposals.ts`): a proposal is saved as a
//! skill through `saveSkill` with the consolidation as its author — one version a person can
//! restore — and the entries it covers leave memory for it; one a person turned down (discarded,
//! or archived the skill a consolidation made, EO-512/EO-719) is held back, and one that can no
//! longer be applied as it stands is refused and said.

use serde_json::{Map, Value, json};

use crate::core::store::Outcome;
use crate::core::store::runs::get_run;
use crate::core::unported::Deps;

use super::js::{get, items, length, locale_number, map_get, strict_eq, text, thrown, truthy};
use super::review_skills::DEFAULT_SKILL_MAX_BODY_CHARS;

/// `skillScopeOf(scope)`: the skill scope a memory scope is.
pub fn skill_scope_of(scope: &Value) -> Value {
    let id = get(scope, "id").cloned().unwrap_or(Value::Null);
    if text(scope, "kind") == Some("project") {
        json!({ "kind": "project", "projectId": id })
    } else {
        json!({ "kind": "workspace", "workspaceId": id })
    }
}

fn same_scope(skill: &Value, scope: &Value) -> bool {
    match text(skill, "kind") {
        Some("project") => {
            text(scope, "kind") == Some("project")
                && strict_eq(get(skill, "projectId"), get(scope, "id"))
        }
        Some("workspace") => {
            text(scope, "kind") == Some("workspace")
                && strict_eq(get(skill, "workspaceId"), get(scope, "id"))
        }
        _ => false,
    }
}

fn author_kind(version: &Value) -> Option<&str> {
    get(version, "author").and_then(|author| text(author, "kind"))
}

/// A skill a consolidation created in this scope that a person (or an agent acting for one)
/// archived: a discard.
fn discarded_by_archive(deps: Deps<'_>, skill: &Value, scope: &Value) -> Outcome<bool> {
    if matches!(get(skill, "archivedAt"), None | Some(Value::Null))
        || text(skill, "createdBy") != Some("agent")
        || !same_scope(get(skill, "scope").unwrap_or(&Value::Null), scope)
    {
        return Ok(false);
    }
    let versions = deps.ask(
        "listSkillVersions",
        vec![get(skill, "id").cloned().unwrap_or(Value::Null)],
    )?;
    let versions = items(Some(&versions));
    let created = versions
        .iter()
        .rev()
        .find(|version| text(version, "action") == Some("create"));
    if created.and_then(author_kind) != Some("consolidation") {
        return Ok(false);
    }
    let archived = versions
        .iter()
        .find(|version| text(version, "action") == Some("archive"));
    Ok(matches!(
        archived.and_then(author_kind),
        Some("person" | "agent")
    ))
}

/// `discardedSkillProposals(db, scope)`: what the proposal call is told not to make again.
pub fn discarded_skill_proposals(deps: Deps<'_>, scope: &Value) -> Outcome<Value> {
    let mut by_slug: Vec<(String, Value)> = Vec::new();
    let mut set = |slug: String, proposal: Value, replace: bool| match by_slug
        .iter_mut()
        .find(|(held, _)| *held == slug)
    {
        Some((_, held)) if replace => *held = proposal,
        Some(_) => {}
        None => by_slug.push((slug, proposal)),
    };
    let listed = deps.ask("listSkills", vec![json!(true)])?;
    let mut archived = Vec::new();
    for skill in items(Some(&listed)) {
        if discarded_by_archive(deps, skill, scope)? {
            archived.push(skill.clone());
        }
    }
    let at = |skill: &Value| {
        get(skill, "archivedAt")
            .filter(|at| !at.is_null())
            .map_or(0.0, |at| eo_js::Js::of(at).to_number())
    };
    archived.sort_by(|a, b| {
        at(b)
            .partial_cmp(&at(a))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    for skill in &archived {
        set(
            super::js::string(skill, "slug"),
            json!({ "slug": skill["slug"], "description": skill["description"] }),
            true,
        );
    }
    let discarded = deps.ask("listDiscardedSkillProposals", vec![scope.clone()])?;
    for proposal in items(Some(&discarded)) {
        set(super::js::string(proposal, "slug"), proposal.clone(), false);
    }
    Ok(Value::Array(
        by_slug.into_iter().map(|(_, proposal)| proposal).collect(),
    ))
}

fn held_back(deps: Deps<'_>, scope: &Value, proposal: &Value) -> Outcome<Option<String>> {
    let slug = super::js::string(proposal, "slug");
    let improvement = text(proposal, "kind") == Some("improvement");
    if text(proposal, "kind") == Some("new")
        && let Some(skill) = deps.find("getSkillBySlug", vec![json!(slug)])?
        && discarded_by_archive(deps, &skill, scope)?
    {
        return Ok(Some(format!(
            "The skill proposal `{slug}` was not applied: a person archived the skill `{slug}` a consolidation created in this scope, and it stays discarded unless a person restores it."
        )));
    }
    let mut slugs = vec![get(proposal, "slug").cloned().unwrap_or(Value::Null)];
    if improvement {
        let target = get(proposal, "target").cloned().unwrap_or(Value::Null);
        if !slugs
            .iter()
            .any(|held| strict_eq(Some(held), Some(&target)))
        {
            slugs.push(target);
        }
    }
    for named in slugs {
        let discarded = deps.ask("skillProposalDiscarded", vec![scope.clone(), named])?;
        if eo_js::Js::of(&discarded).truthy() {
            return Ok(Some(format!(
                "The skill proposal `{slug}` was discarded before, so it was not applied."
            )));
        }
    }
    Ok(None)
}

fn archived_problem(deps: Deps<'_>, skill: &Value, scope: &Value) -> Outcome<String> {
    let slug = super::js::string(skill, "slug");
    Ok(if discarded_by_archive(deps, skill, scope)? {
        format!(
            "A person archived the skill `{slug}`, which a consolidation created, and that discards it: it is not changed again unless a person restores it on the Skills screen."
        )
    } else {
        format!(
            "The skill it improves, `{slug}`, is archived, so it was left as it is; a person can restore it on the Skills screen."
        )
    })
}

fn target_id_of(deps: Deps<'_>, named: &Value, shown: Option<&Value>) -> Outcome<Option<Value>> {
    Ok(match shown {
        Some(shown) => map_get(Some(shown), named).cloned(),
        None => deps
            .find("getSkillBySlug", vec![named.clone()])?
            .and_then(|skill| get(&skill, "id").cloned()),
    })
}

fn is_archived(skill: &Value) -> bool {
    !matches!(get(skill, "archivedAt"), None | Some(Value::Null))
}

fn improvement_target(
    deps: Deps<'_>,
    named: &Value,
    target_id: Option<&Value>,
    scope: &Value,
) -> Outcome<Result<Value, String>> {
    let named_slug = super::js::to_string(named);
    let target = match target_id {
        Some(id) => deps.find("getSkill", vec![id.clone()])?,
        None => None,
    };
    let Some(target) = target else {
        let now = deps.find("getSkillBySlug", vec![named.clone()])?;
        return Ok(Err(match now {
            Some(now) if is_archived(&now) => archived_problem(deps, &now, scope)?,
            Some(_) => format!(
                "The skill `{named_slug}` was made while the proposal was being written, so this draft was not written for it and it was left as it is."
            ),
            None => format!(
                "There is no skill `{named_slug}` for it to improve, so there is nothing to apply it to."
            ),
        }));
    };
    if is_archived(&target) {
        return Ok(Err(archived_problem(deps, &target, scope)?));
    }
    let slug = super::js::string(&target, "slug");
    if !strict_eq(get(&target, "slug"), Some(named)) {
        return Ok(Err(format!(
            "The skill it improves was `{named_slug}` and has since been renamed `{slug}`, so this draft is no longer for it."
        )));
    }
    if truthy(&target, "locked") {
        return Ok(Err(format!(
            "A person locked the skill `{slug}`, so only a person can change it."
        )));
    }
    let target_scope = get(&target, "scope").unwrap_or(&Value::Null);
    if text(target_scope, "kind") != Some("global") && !same_scope(target_scope, scope) {
        return Ok(Err(format!(
            "The skill it improves, `{slug}`, is scoped to another {}, so this scope cannot change it.",
            super::js::string(target_scope, "kind")
        )));
    }
    Ok(Ok(target))
}

/// Unique values, first appearance kept (`[...new Set(values)]`).
fn unique(values: &[Value]) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    for value in values {
        if !out.iter().any(|held| strict_eq(Some(held), Some(value))) {
            out.push(value.clone());
        }
    }
    out
}

/// `coveringEntries(evidence, folded)`: the evidence a proposal covers, and what a merge mixed.
pub fn covering_entries(evidence: &Value, folded: &Value) -> Value {
    let folded = items(Some(folded));
    let unique = unique(items(Some(evidence)));
    let merged = |id: &Value| folded.iter().any(|held| strict_eq(Some(held), Some(id)));
    json!({
        "covering": unique.iter().filter(|id| !merged(id)).cloned().collect::<Vec<_>>(),
        "mixed": unique.iter().filter(|id| merged(id)).cloned().collect::<Vec<_>>(),
    })
}

/// `evidenceAgents(db, entryIds)`: the agents whose runs wrote these entries.
pub fn evidence_agents(deps: Deps<'_>, entry_ids: &Value) -> Outcome<Value> {
    let mut agents: Vec<(String, Value)> = Vec::new();
    for id in items(Some(entry_ids)) {
        let entry = deps.find("getMemory", vec![id.clone()])?;
        let Some(source) = entry.as_ref().and_then(|entry| get(entry, "source")) else {
            continue;
        };
        if text(source, "type") != Some("run") || matches!(get(source, "runId"), Some(Value::Null))
        {
            continue;
        }
        let run_id = super::js::string(source, "runId");
        let Some(run) = get_run(deps.store, &run_id)? else {
            continue;
        };
        let Some(agent) = deps.find(
            "getAgent",
            vec![get(&run, "agentId").cloned().unwrap_or(Value::Null)],
        )?
        else {
            continue;
        };
        let agent_id = super::js::string(&agent, "id");
        let name = get(&agent, "name").cloned().unwrap_or(Value::Null);
        match agents.iter_mut().find(|(held, _)| *held == agent_id) {
            Some((_, held)) => *held = name,
            None => agents.push((agent_id, name)),
        }
    }
    Ok(Value::Array(
        agents
            .into_iter()
            .map(|(id, name)| json!({ "id": id, "name": name }))
            .collect(),
    ))
}

fn render(skill: Value) -> Outcome<String> {
    core_skillfrontmatter_rs::port::render_skill_markdown(skill).map_err(thrown)
}

/// The SKILL.md a proposal makes: for an improvement, the target as it is with the proposed body.
fn draft_file(proposal: &Value, target: Option<&Value>) -> Outcome<(String, Option<String>)> {
    let body = get(proposal, "body").cloned().unwrap_or(Value::Null);
    if let Some(target) = target {
        let front = |body: Value| {
            json!({
                "slug": target["slug"],
                "name": target["name"],
                "description": target["description"],
                "disableModelInvocation": target["disableModelInvocation"],
                "body": body,
            })
        };
        let current = get(target, "body").cloned().unwrap_or(Value::Null);
        return Ok((render(front(body))?, Some(render(front(current))?)));
    }
    Ok((
        render(json!({
            "slug": proposal["slug"],
            "name": proposal["name"],
            "description": proposal["description"],
            "disableModelInvocation": false,
            "body": body,
        }))?,
        None,
    ))
}

fn proposal_report(
    deps: Deps<'_>,
    entry_ids: &[Value],
    item_ids: &[Value],
    diff: Option<String>,
) -> Outcome<Value> {
    let key_of = |id: Option<&Value>| -> Outcome<Value> {
        let Some(Value::String(id)) = id else {
            return Ok(Value::Null);
        };
        Ok(deps
            .get_item(id)?
            .and_then(|item| get(&item, "key").filter(|key| !key.is_null()).cloned())
            .unwrap_or(Value::Null))
    };
    let mut evidence = Vec::new();
    for entry_id in entry_ids {
        let entry = deps.find("getMemory", vec![entry_id.clone()])?;
        let body = entry
            .as_ref()
            .and_then(|entry| get(entry, "body"))
            .filter(|body| !body.is_null())
            .cloned()
            .unwrap_or(Value::Null);
        let source = entry.as_ref().and_then(|entry| get(entry, "source"));
        let item_key = match source {
            Some(source) if text(source, "type") == Some("run") => key_of(get(source, "itemId"))?,
            _ => Value::Null,
        };
        evidence.push(json!({ "entryId": entry_id, "body": body, "itemKey": item_key }));
    }
    let mut keys = Vec::new();
    for id in item_ids {
        let key = key_of(Some(id))?;
        if !key.is_null() {
            keys.push(key);
        }
    }
    Ok(json!({ "kind": "consolidation", "evidence": evidence, "itemKeys": keys, "diff": diff }))
}

/// `applySkillProposals(input)`: each proposal applied, held back or refused, and what became of it.
pub fn apply_skill_proposals(deps: Deps<'_>, input: &Value) -> Outcome<Value> {
    let scope = get(input, "scope").cloned().unwrap_or(Value::Null);
    let mut applied = Vec::new();
    let mut refused = Vec::new();
    let mut notes = Vec::new();
    let mut fresh = Vec::new();
    for proposal in items(get(input, "proposals")) {
        match held_back(deps, &scope, proposal)? {
            Some(held) => notes.push(json!(held)),
            None => fresh.push(proposal),
        }
    }
    for proposal in fresh {
        let slug = super::js::string(proposal, "slug");
        match apply_one(deps, input, proposal) {
            Ok(Ok(record)) => applied.push(record),
            Ok(Err(problem)) => {
                notes.push(json!(format!(
                    "The skill proposal `{slug}` was not applied: {problem}"
                )));
                refused.push(json!({ "slug": proposal["slug"], "problem": problem }));
            }
            Err(thrown) => notes.push(json!(format!(
                "The skill proposal `{slug}` could not be applied: {}",
                thrown.0
            ))),
        }
    }
    if !applied.is_empty() {
        deps.push("config:changed", json!({}));
    }
    Ok(json!({ "applied": applied, "refused": refused, "notes": notes }))
}

/// Why a proposal cannot be applied as it stands, or `None`.
fn why_not_applied(
    deps: Deps<'_>,
    input: &Value,
    proposal: &Value,
    target_id: Option<&Value>,
) -> Outcome<Option<String>> {
    let consolidation = deps.find(
        "getConsolidation",
        vec![
            get(input, "consolidationId")
                .cloned()
                .unwrap_or(Value::Null),
        ],
    )?;
    if consolidation.is_some_and(|consolidation| text(&consolidation, "status") == Some("restored"))
    {
        return Ok(Some("The consolidation that proposed it was restored while it was being proposed, so the memory it was drawn from is back as it was.".into()));
    }
    for channel in ["skills:save", "agentAttachments:set"] {
        let lock = deps.ask("sectionLockFor", vec![json!(channel)])?;
        if eo_js::Js::of(&lock).truthy() {
            let by = if truthy(&lock, "publishedBy") {
                format!(" ({})", super::js::string(&lock, "publishedBy"))
            } else {
                String::new()
            };
            return Ok(Some(format!(
                "Your organisation has published the {} section{by}, so skills are changed there.",
                super::js::string(&lock, "section")
            )));
        }
    }
    let max_body_chars = get(input, "maxBodyChars")
        .filter(|max| !max.is_null())
        .map_or(DEFAULT_SKILL_MAX_BODY_CHARS, |max| {
            eo_js::Js::of(max).to_number()
        });
    let body = super::js::string(proposal, "body");
    if core_schemas_skills_rs::port::skill_body_over_limit(
        body.clone(),
        Value::Null,
        max_body_chars,
    )
    .map_err(thrown)?
    {
        #[expect(clippy::cast_precision_loss, reason = "a count of characters")]
        let chars = length(&body) as f64;
        return Ok(Some(format!(
            "Its body is {} characters, over the limit of {} for a skill an agent writes, so the entries it was drawn from stay in memory.",
            locale_number(chars),
            locale_number(max_body_chars)
        )));
    }
    let scope = get(input, "scope").unwrap_or(&Value::Null);
    let scope_id = get(scope, "id").cloned().unwrap_or(Value::Null);
    let exists = if text(scope, "kind") == Some("project") {
        deps.find("getProject", vec![scope_id])?
    } else {
        deps.find("getWorkspace", vec![scope_id])?
    };
    if exists.is_none() {
        return Ok(Some(format!(
            "The {} it is for no longer exists.",
            super::js::string(scope, "kind")
        )));
    }
    if text(proposal, "kind") == Some("new") {
        let slug = super::js::string(proposal, "slug");
        return Ok(deps
            .find("getSkillBySlug", vec![json!(slug)])?
            .map(|taken| {
                format!(
                    "The slug `{slug}` is already taken by {}.",
                    if is_archived(&taken) {
                        "an archived skill"
                    } else {
                        "another skill"
                    }
                )
            }));
    }
    let named = get(proposal, "target").cloned().unwrap_or(Value::Null);
    Ok(improvement_target(deps, &named, target_id, scope)?.err())
}

/// Applies one proposal, or says why not; a throw from inside rolls its transaction back.
fn apply_one(deps: Deps<'_>, input: &Value, proposal: &Value) -> Outcome<Result<Value, String>> {
    let consolidation_id = get(input, "consolidationId")
        .cloned()
        .unwrap_or(Value::Null);
    let now = get(input, "now").cloned().unwrap_or(Value::Null);
    let scope = get(input, "scope").cloned().unwrap_or(Value::Null);
    let author = json!({ "kind": "consolidation", "consolidationId": consolidation_id });
    let improvement = text(proposal, "kind") == Some("improvement");
    let target_slug = if improvement {
        get(proposal, "target").cloned()
    } else {
        None
    };
    let target_id = match &target_slug {
        Some(named) => target_id_of(deps, named, get(input, "shown"))?,
        None => None,
    };
    let target = match &target_id {
        Some(id) => deps.find("getSkill", vec![id.clone()])?,
        None => None,
    };
    let evidence = get(proposal, "evidence").unwrap_or(&Value::Null);
    let followed = covering_entries(
        get(evidence, "entryIds").unwrap_or(&Value::Null),
        get(input, "folded").unwrap_or(&Value::Null),
    );
    let entry_ids = unique(items(get(evidence, "entryIds")));
    let item_ids = unique(items(get(evidence, "itemIds")));
    let (file, current) = draft_file(proposal, if improvement { target.as_ref() } else { None })?;
    let diff = match current {
        Some(current) => {
            let slug = super::js::string(proposal, "slug");
            Some(
                desktop_skills_rs::port::unified_diff(
                    current,
                    file,
                    json!({ "from": format!("a/{slug}/SKILL.md"), "to": format!("b/{slug}/SKILL.md") }),
                    None,
                )
                .map_err(thrown)?,
            )
        }
        None => None,
    };
    deps.transaction(|| {
        if let Some(problem) = why_not_applied(deps, input, proposal, target_id.as_ref())? {
            return Ok(Err(problem));
        }
        let report = proposal_report(deps, &entry_ids, &item_ids, diff)?;
        let draft = if improvement {
            let target = target.clone().unwrap_or(Value::Null);
            json!({
                "id": target["id"],
                "slug": null,
                "name": target["name"],
                "description": target["description"],
                "body": proposal["body"],
                "files": target["files"],
            })
        } else {
            json!({
                "slug": proposal["slug"],
                "name": proposal["name"],
                "description": proposal["description"],
                "body": proposal["body"],
                "files": [],
                "scope": skill_scope_of(&scope),
            })
        };
        let saved = deps.ask("saveSkill", vec![draft, now.clone(), author.clone(), report])?;
        if !truthy(&saved, "ok") {
            return Ok(Err(items(get(&saved, "problems")).iter().map(super::js::to_string).collect::<Vec<_>>().join(" ")));
        }
        let skill_id = get(&saved, "skill").and_then(|skill| get(skill, "id")).cloned().unwrap_or(Value::Null);
        if !improvement {
            let agents = evidence_agents(deps, &Value::Array(entry_ids.clone()))?;
            for agent in items(Some(&agents)) {
                deps.ask(
                    "setAgentAttachment",
                    vec![json!({ "agentId": agent["id"], "kind": "skill", "id": skill_id, "attached": true }), now.clone()],
                )?;
            }
        }
        let mut moved = Vec::new();
        for id in items(get(&followed, "covering")) {
            let retired = deps.ask(
                "retireMemory",
                vec![id.clone(), json!({ "reason": "moved_to_skill", "consolidationId": consolidation_id, "now": now })],
            )?;
            if truthy(&retired, "ok") {
                moved.push(id.clone());
            }
        }
        let fingerprint = core_memory_rs::port::skill_proposal_fingerprint(proposal.clone()).map_err(thrown)?;
        let mut record = Map::new();
        record.insert("consolidationId".into(), consolidation_id.clone());
        record.insert("scope".into(), scope.clone());
        record.insert("kind".into(), get(proposal, "kind").cloned().unwrap_or(Value::Null));
        record.insert("targetSlug".into(), target_slug.clone().unwrap_or(Value::Null));
        record.insert("targetSkillId".into(), if improvement { skill_id.clone() } else { Value::Null });
        for key in ["slug", "name", "description", "body"] {
            record.insert(key.into(), get(proposal, key).cloned().unwrap_or(Value::Null));
        }
        record.insert("evidenceEntryIds".into(), Value::Array(entry_ids.clone()));
        record.insert("evidenceItemIds".into(), Value::Array(item_ids.clone()));
        record.insert("coveringEntryIds".into(), get(&followed, "covering").cloned().unwrap_or(Value::Null));
        record.insert("fingerprint".into(), json!(fingerprint));
        record.insert("unsaveable".into(), Value::Null);
        record.insert("commentId".into(), Value::Null);
        record.insert("createdAt".into(), now.clone());
        let recorded = deps.ask("recordSkillProposal", vec![Value::Object(record)])?;
        deps.ask(
            "decideSkillProposal",
            vec![
                get(&recorded, "id").cloned().unwrap_or(Value::Null),
                json!({ "status": "saved", "skillId": skill_id, "movedEntryIds": moved, "now": now }),
            ],
        )?;
        let mut done = recorded.as_object().cloned().unwrap_or_default();
        done.insert("status".into(), json!("saved"));
        done.insert("skillId".into(), skill_id);
        done.insert("movedEntryIds".into(), Value::Array(moved));
        done.insert("decidedAt".into(), now.clone());
        Ok(Ok(Value::Object(done)))
    })
}
