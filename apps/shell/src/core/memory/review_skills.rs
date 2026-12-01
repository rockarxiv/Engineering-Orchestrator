//! The learning review's skill tools (EO-718), as `memory/reviewSkills.ts` answers them for the
//! review the supervisor is running: read a skill, create one, patch its description and body,
//! write or remove one of its files.
//!
//! Invariant 11's account of skills is held here: agents may write them, and each write is
//! answerable — every write goes through `saveSkill` with the run as its author, so each is one
//! `skill_versions` row a person can restore; a person's lock refuses every write (EO-714); a
//! write is refused unless the review read what it changes; a body has a limit (EO-792). A review
//! of a quiet chat holds its writes and saves them only when it ends (EO-788), and never over an
//! edit somebody else made meanwhile.

use serde_json::{Map, Value, json};

use crate::core::store::Outcome;
use crate::core::unported::Deps;

use super::js::{get, items, length, locale_number, strict_eq, stringify, text, thrown, truthy};

// recorded-literal: SKILL_LOCKED_PROBLEM from @eo/core
pub const SKILL_LOCKED_PROBLEM: &str =
    "A person locked this skill, so only a person can change it. Nothing was written.";
// recorded-literal: DEFAULT_SKILL_MAX_BODY_CHARS from @eo/core
pub const DEFAULT_SKILL_MAX_BODY_CHARS: f64 = 8_000.0;
// recorded-literal: SKILL_VIEW_TOOL_NAME from @eo/core
const SKILL_VIEW_TOOL_NAME: &str = "skill_view";
// recorded-literal: SKILL_CREATE_TOOL_NAME from @eo/core
const SKILL_CREATE_TOOL_NAME: &str = "skill_create";
// recorded-literal: SKILL_PATCH_TOOL_NAME from @eo/core
const SKILL_PATCH_TOOL_NAME: &str = "skill_patch";
// recorded-literal: SKILL_FILE_WRITE_TOOL_NAME from @eo/core
const SKILL_FILE_WRITE_TOOL_NAME: &str = "skill_file_write";
// recorded-literal: SKILL_FILE_REMOVE_TOOL_NAME from @eo/core
const SKILL_FILE_REMOVE_TOOL_NAME: &str = "skill_file_remove";

/// A JS `Map` from id to skill, in insertion order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SkillMap(Vec<(String, Value)>);

impl SkillMap {
    fn get(&self, id: &str) -> Option<&Value> {
        self.0
            .iter()
            .find(|(key, _)| key == id)
            .map(|(_, skill)| skill)
    }

    fn has(&self, id: &str) -> bool {
        self.get(id).is_some()
    }

    fn set(&mut self, id: &str, skill: Value) {
        match self.0.iter_mut().find(|(key, _)| key == id) {
            Some((_, held)) => *held = skill,
            None => self.0.push((id.to_owned(), skill)),
        }
    }

    fn values(&self) -> impl Iterator<Item = &Value> {
        self.0.iter().map(|(_, skill)| skill)
    }

    fn to_json(&self) -> Value {
        json!({ "$map": self.0.iter().map(|(id, skill)| json!([id, skill])).collect::<Vec<_>>() })
    }
}

/// `HeldSkillWrites`: what a review of a quiet chat has written and not yet saved (EO-788).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HeldSkillWrites {
    /// The skills it changed, by id, as it changed them.
    pub edited: SkillMap,
    /// Each skill it changed as it stood when the review first changed it.
    pub bases: SkillMap,
    /// The skills it created, in order, each under an id of its own until saved.
    pub created: Vec<Value>,
}

/// `ReviewSkillState`: one review's reach and what it has read, held by the supervisor for the
/// span of the review.
#[derive(Debug, Clone, PartialEq)]
pub struct ReviewSkillState {
    /// What the review was started with, `hold` aside: `runId`, `agentId` and `scope`.
    given: Map<String, Value>,
    /// What it has read: a skill's id for its body, `<id>/<path>` for a file. A JS `Set`.
    pub read: Vec<String>,
    /// The skills it wrote, each once, in the order first written.
    pub written: Vec<String>,
    /// Its writes, where it holds them until it ends; `None` where each is saved as it is made.
    pub held: Option<HeldSkillWrites>,
}

impl ReviewSkillState {
    fn run_id(&self) -> Value {
        self.given.get("runId").cloned().unwrap_or(Value::Null)
    }

    fn agent_id(&self) -> Value {
        self.given.get("agentId").cloned().unwrap_or(Value::Null)
    }

    fn scope(&self) -> Value {
        self.given.get("scope").cloned().unwrap_or(Value::Null)
    }

    fn add_read(&mut self, key: String) {
        if !self.read.contains(&key) {
            self.read.push(key);
        }
    }

    fn has_read(&self, key: &str) -> bool {
        self.read.iter().any(|read| read == key)
    }

    /// The state as JSON writes it (a `Set` and the `Map`s as rust/RULES.md's markers).
    pub fn to_json(&self) -> Value {
        let mut out = self.given.clone();
        out.insert("read".into(), json!({ "$set": self.read }));
        out.insert("written".into(), json!(self.written));
        out.insert(
            "held".into(),
            self.held.as_ref().map_or(Value::Null, |held| {
                json!({ "edited": held.edited.to_json(), "bases": held.bases.to_json(), "created": held.created })
            }),
        );
        Value::Object(out)
    }
}

/// `reviewSkillState({ runId, agentId, scope, hold? })`.
pub fn review_skill_state(input: &Value) -> ReviewSkillState {
    let mut given = input.as_object().cloned().unwrap_or_default();
    let hold = given.remove("hold");
    ReviewSkillState {
        given,
        read: Vec::new(),
        written: Vec::new(),
        held: (hold == Some(Value::Bool(true))).then(HeldSkillWrites::default),
    }
}

/// `reviewableSkills(db, state)`: the skills this review may read and change — what the run's
/// agent is given where it worked — as it has changed them, where it holds its writes.
pub fn reviewable_skills(deps: Deps<'_>, state: &ReviewSkillState) -> Outcome<Vec<Value>> {
    let resolved = deps.ask(
        "resolveAgentAttachmentsForRun",
        vec![state.agent_id(), state.scope()],
    )?;
    let given = get(&resolved, "skills").cloned().unwrap_or(Value::Null);
    let skills = deps.ask("deliverableSkills", vec![given])?;
    let skills = items(Some(&skills)).to_vec();
    let Some(held) = &state.held else {
        return Ok(skills);
    };
    let mut out: Vec<Value> = skills
        .into_iter()
        .map(|skill| {
            held.edited
                .get(&super::js::string(&skill, "id"))
                .cloned()
                .unwrap_or(skill)
        })
        .collect();
    out.extend(held.created.iter().cloned());
    Ok(out)
}

fn refused(code: &str, problem: impl Into<String>) -> Value {
    json!({ "ok": false, "code": code, "problem": problem.into() })
}

fn view_tool() -> String {
    format!("mcp__eo__{SKILL_VIEW_TOOL_NAME}")
}

fn eo_tool_name(name: &str) -> Outcome<String> {
    core_agent_capabilities_rs::port::eo_tool_name(name.to_owned()).map_err(thrown)
}

fn file_key(skill_id: &str, path: &str) -> String {
    format!("{skill_id}/{path}")
}

fn run_author(state: &ReviewSkillState) -> Value {
    json!({ "kind": "run", "runId": state.run_id() })
}

/// `answerReviewSkillTool(db, state, tool, args, now, maxBodyChars)`: one skill tool call,
/// answered for this review. Never throws for anything the agent sent.
pub fn answer_review_skill_tool(
    deps: Deps<'_>,
    state: &mut ReviewSkillState,
    tool: &str,
    args: &Value,
    now: &Value,
    max_body_chars: f64,
) -> Outcome<Value> {
    match tool {
        SKILL_VIEW_TOOL_NAME => view(deps, state, args),
        SKILL_CREATE_TOOL_NAME => create(deps, state, args, now, max_body_chars),
        SKILL_PATCH_TOOL_NAME => patch(deps, state, args, now, max_body_chars),
        SKILL_FILE_WRITE_TOOL_NAME => write_file(deps, state, args, now),
        SKILL_FILE_REMOVE_TOOL_NAME => remove_file(deps, state, args, now),
        // Outside the union: the switch falls through to `undefined`.
        _ => Ok(eo_js::undefined_value()),
    }
}

// ── The tools' arguments, as their strict zod schemas take them ─────

/// `z.string().trim().min(1)`.
fn trimmed(value: Option<&Value>) -> Option<String> {
    let trimmed = crate::ported::js_trim(value?.as_str()?);
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

/// A strict object holding only `allowed` keys.
fn strict<'v>(args: &'v Value, allowed: &[&str]) -> Option<&'v Map<String, Value>> {
    let fields = args.as_object()?;
    fields
        .keys()
        .all(|key| allowed.contains(&key.as_str()))
        .then_some(fields)
}

fn string_of(fields: &Map<String, Value>, key: &str) -> Option<String> {
    fields.get(key)?.as_str().map(str::to_owned)
}

/// An optional field: absent, or what `parse` makes of it (`None` refuses the whole).
fn optional<T>(
    fields: &Map<String, Value>,
    key: &str,
    parse: impl FnOnce(&Value) -> Option<T>,
) -> Option<Option<T>> {
    match fields.get(key) {
        None => Some(None),
        Some(value) => parse(value).map(Some),
    }
}

struct ViewArgs {
    slug: String,
    file: Option<String>,
}

fn view_args(args: &Value) -> Option<ViewArgs> {
    let fields = strict(args, &["slug", "file"])?;
    Some(ViewArgs {
        slug: trimmed(fields.get("slug"))?,
        file: optional(fields, "file", |file| trimmed(Some(file)))?,
    })
}

struct CreateArgs {
    slug: String,
    description: String,
    body: String,
}

fn create_args(args: &Value) -> Option<CreateArgs> {
    let fields = strict(args, &["slug", "description", "body"])?;
    Some(CreateArgs {
        slug: trimmed(fields.get("slug"))?,
        description: string_of(fields, "description")?,
        body: string_of(fields, "body")?,
    })
}

struct PatchArgs {
    slug: String,
    description: Option<String>,
    old_text: Option<String>,
    new_text: Option<String>,
    edits: Option<Vec<(String, String)>>,
}

fn non_empty(value: &Value) -> Option<String> {
    value
        .as_str()
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

fn patch_args(args: &Value) -> Option<PatchArgs> {
    let fields = strict(
        args,
        &["slug", "description", "old_text", "new_text", "edits"],
    )?;
    let slug = trimmed(fields.get("slug"));
    let description = optional(fields, "description", |value| {
        value.as_str().map(str::to_owned)
    });
    let old_text = optional(fields, "old_text", non_empty);
    let new_text = optional(fields, "new_text", |value| {
        value.as_str().map(str::to_owned)
    });
    let edits = optional(fields, "edits", |value| {
        let edits = value.as_array()?;
        if edits.is_empty() {
            return None;
        }
        edits
            .iter()
            .map(|edit| {
                let edit = strict(edit, &["old_text", "new_text"])?;
                Some((
                    non_empty(edit.get("old_text")?)?,
                    string_of(edit, "new_text")?,
                ))
            })
            .collect()
    });
    let (slug, description, old_text, new_text, edits) =
        (slug?, description?, old_text?, new_text?, edits?);
    // The three refinements.
    if old_text.is_none() != new_text.is_none() {
        return None;
    }
    if edits.is_some() && old_text.is_some() {
        return None;
    }
    if description.is_none() && edits.is_none() && old_text.is_none() {
        return None;
    }
    Some(PatchArgs {
        slug,
        description,
        old_text,
        new_text,
        edits,
    })
}

fn path_args(args: &Value, content: bool) -> Option<(String, String, Option<String>)> {
    let allowed: &[&str] = if content {
        &["slug", "path", "content"]
    } else {
        &["slug", "path"]
    };
    let fields = strict(args, allowed)?;
    let slug = trimmed(fields.get("slug"))?;
    let path = trimmed(fields.get("path"))?;
    let content = if content {
        Some(string_of(fields, "content")?)
    } else {
        None
    };
    Some((slug, path, content))
}

// ── The tools ───────────────────────────────────────────────────────

/// The skill this review may read by that slug, or the refusal naming the ones it may.
fn reviewable(
    deps: Deps<'_>,
    state: &ReviewSkillState,
    slug: &str,
) -> Outcome<Result<Value, Value>> {
    let skills = reviewable_skills(deps, state)?;
    if let Some(skill) = skills
        .iter()
        .find(|candidate| text(candidate, "slug") == Some(slug))
    {
        return Ok(Ok(skill.clone()));
    }
    let which = if skills.is_empty() {
        "This run's agent is given no skills here".to_owned()
    } else {
        format!(
            "The skills this review may read are {}",
            skills
                .iter()
                .map(|candidate| format!("`{}`", super::js::string(candidate, "slug")))
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    Ok(Err(refused(
        "SKILL_NOT_FOUND",
        format!(
            "There is no skill called `{slug}` this review may read, so nothing was done. {which}."
        ),
    )))
}

/// Why no agent may write to this skill now, or `None`: a person's lock, or an organisation's
/// published section.
fn write_refusal(deps: Deps<'_>, skill: Option<&Value>) -> Outcome<Option<Value>> {
    if skill.is_some_and(|skill| get(skill, "locked") == Some(&Value::Bool(true))) {
        return Ok(Some(refused("SKILL_LOCKED", SKILL_LOCKED_PROBLEM)));
    }
    for channel in ["skills:save", "agentAttachments:set"] {
        let lock = deps.ask("sectionLockFor", vec![json!(channel)])?;
        if eo_js::Js::of(&lock).truthy() {
            return Ok(Some(refused(
                "SKILL_PUBLISHED",
                format!(
                    "Your organisation has published the {} section, so skills are changed there. Nothing was written.",
                    super::js::string(&lock, "section")
                ),
            )));
        }
    }
    Ok(None)
}

/// Why this body is too long for an agent to leave a skill with, or `None` (EO-792).
fn too_long(
    slug: &str,
    body: &str,
    before: Option<&str>,
    max_body_chars: f64,
) -> Outcome<Option<Value>> {
    let over = core_schemas_skills_rs::port::skill_body_over_limit(
        body.to_owned(),
        before.map_or(Value::Null, |before| json!(before)),
        max_body_chars,
    )
    .map_err(thrown)?;
    if !over {
        return Ok(None);
    }
    #[expect(clippy::cast_precision_loss, reason = "a count of characters")]
    let chars = |count: usize| locale_number(count as f64);
    #[expect(clippy::cast_precision_loss, reason = "a count of characters")]
    let shorter = match before {
        Some(before) if length(before) as f64 > max_body_chars => format!(
            " It is {} now, so a change that makes it shorter is taken.",
            chars(length(before))
        ),
        _ => String::new(),
    };
    Ok(Some(refused(
        "SKILL_TOO_LONG",
        format!(
            "This would leave the skill `{slug}`'s body at {} characters, over the limit of {}, so nothing was written.{shorter} Move detail only some runs need into a file under `references/` with {}, and name that file in the body with one sentence saying when to read it.",
            chars(length(body)),
            locale_number(max_body_chars),
            eo_tool_name(SKILL_FILE_WRITE_TOOL_NAME)?
        ),
    )))
}

fn not_read(slug: &str, path: Option<&str>) -> Value {
    let view = view_tool();
    refused(
        "SKILL_NOT_READ",
        match path {
            None => format!(
                "This review has not read the skill `{slug}`, so nothing was written. Read it first with {view} (`slug` \"{slug}\"), then make the change."
            ),
            Some(path) => format!(
                "This review has not read `{path}` of the skill `{slug}`, so nothing was written. Read it first with {view} (`slug` \"{slug}\", `file` \"{path}\"), then make the change."
            ),
        },
    )
}

fn files_of(skill: &Value) -> &[Value] {
    items(get(skill, "files"))
}

fn view(deps: Deps<'_>, state: &mut ReviewSkillState, args: &Value) -> Outcome<Value> {
    let Some(parsed) = view_args(args) else {
        return Ok(refused(
            "INVALID_ARGUMENT",
            format!(
                "{SKILL_VIEW_TOOL_NAME} takes `slug`, a skill's name, and optionally `file`, one of its files' paths, and nothing else."
            ),
        ));
    };
    let skill = match reviewable(deps, state, &parsed.slug)? {
        Ok(skill) => skill,
        Err(answer) => return Ok(answer),
    };
    let id = super::js::string(&skill, "id");
    let slug = super::js::string(&skill, "slug");
    if let Some(path) = parsed.file {
        let Some(file) = files_of(&skill)
            .iter()
            .find(|file| text(file, "path") == Some(path.as_str()))
        else {
            let files = if files_of(&skill).is_empty() {
                "It has no files".to_owned()
            } else {
                format!(
                    "Its files are {}",
                    files_of(&skill)
                        .iter()
                        .map(|file| format!("`{}`", super::js::string(file, "path")))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            };
            return Ok(refused(
                "SKILL_FILE_NOT_FOUND",
                format!("The skill `{slug}` has no file `{path}`, so nothing was read. {files}."),
            ));
        };
        state.add_read(file_key(&id, &path));
        return Ok(json!({
            "ok": true,
            "text": get(file, "content").cloned().unwrap_or(Value::Null),
            "data": { "slug": skill["slug"], "file": path },
        }));
    }
    state.add_read(id);
    let files = if files_of(&skill).is_empty() {
        "none".to_owned()
    } else {
        files_of(&skill)
            .iter()
            .map(|file| format!("`{}`", super::js::string(file, "path")))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let head = [
        format!(
            "Skill `{slug}`: {}",
            super::js::string(&skill, "description")
        ),
        format!(
            "Written by {}{}. Files: {files}.",
            if text(&skill, "createdBy") == Some("agent") {
                "an agent"
            } else {
                "a person"
            },
            if truthy(&skill, "locked") {
                "; a person locked it, so it cannot be changed"
            } else {
                ""
            }
        ),
        String::new(),
        "---".into(),
        String::new(),
    ]
    .join("\n");
    Ok(json!({
        "ok": true,
        "text": format!("{head}{}", super::js::string(&skill, "body")),
        "data": {
            "slug": skill["slug"],
            "locked": get(&skill, "locked").cloned().unwrap_or(Value::Null),
            "createdBy": get(&skill, "createdBy").cloned().unwrap_or(Value::Null),
            "files": files_of(&skill).iter().map(|file| get(file, "path").cloned().unwrap_or(Value::Null)).collect::<Vec<_>>(),
        },
    }))
}

fn create(
    deps: Deps<'_>,
    state: &mut ReviewSkillState,
    args: &Value,
    now: &Value,
    max_body_chars: f64,
) -> Outcome<Value> {
    let Some(CreateArgs {
        slug,
        description,
        body,
    }) = create_args(args)
    else {
        return Ok(refused(
            "INVALID_ARGUMENT",
            format!(
                "{SKILL_CREATE_TOOL_NAME} takes `slug`, `description` and `body`, and nothing else."
            ),
        ));
    };
    let taken = match deps.find("getSkillBySlug", vec![json!(slug)])? {
        Some(skill) => Some(skill),
        None => state.held.as_ref().and_then(|held| {
            held.created
                .iter()
                .find(|skill| text(skill, "slug") == Some(slug.as_str()))
                .cloned()
        }),
    };
    if let Some(taken) = taken {
        if truthy(&taken, "locked") {
            return Ok(refused("SKILL_LOCKED", SKILL_LOCKED_PROBLEM));
        }
        let mine = reviewable_skills(deps, state)?
            .iter()
            .any(|skill| strict_eq(get(skill, "id"), get(&taken, "id")));
        return Ok(refused(
            "SKILL_EXISTS",
            if mine {
                format!(
                    "A skill called `{slug}` already exists, so nothing was created. Read it with {} and patch it instead.",
                    view_tool()
                )
            } else {
                format!(
                    "Another skill already uses the slug `{slug}`, so nothing was created. Name this one for the kind of task it is about, in other words."
                )
            },
        ));
    }
    let scope = state.scope();
    let project_id = get(&scope, "projectId");
    if matches!(project_id, Some(Value::Null)) {
        return Ok(refused(
            "NO_PROJECT",
            "The reviewed run's item is on no project, and a skill the review creates belongs to one. Nothing was created.",
        ));
    }
    if let Some(blocked) = write_refusal(deps, None)? {
        return Ok(blocked);
    }
    if let Some(long) = too_long(&slug, &body, None, max_body_chars)? {
        return Ok(long);
    }
    let mut draft_scope = Map::new();
    draft_scope.insert("kind".into(), json!("project"));
    if let Some(project) = project_id {
        draft_scope.insert("projectId".into(), project.clone());
    }
    let draft = json!({ "slug": slug, "name": slug, "description": description, "body": body, "files": [], "scope": draft_scope });
    if state.held.is_some() {
        return hold_created(deps, state, &draft, now);
    }
    let saved = deps.ask("saveSkill", vec![draft, now.clone(), run_author(state)])?;
    if !truthy(&saved, "ok") {
        return Ok(refused(
            "SKILL_REFUSED",
            format!("Nothing was created. {}", problems(&saved)),
        ));
    }
    let skill = get(&saved, "skill").cloned().unwrap_or(Value::Null);
    let attached = deps.ask(
        "setAgentAttachment",
        vec![
            json!({ "agentId": state.agent_id(), "kind": "skill", "id": skill["id"], "attached": true }),
            now.clone(),
        ],
    )?;
    wrote(deps, state, &skill);
    Ok(json!({
        "ok": true,
        "text": format!(
            "EO created the skill `{}` for this project{}. Its later runs on this project are offered it from now on.",
            super::js::string(&skill, "slug"),
            if truthy(&attached, "ok") {
                " and gave it to this run's agent".to_owned()
            } else {
                format!(", and could not give it to this run's agent: {}", super::js::string(&attached, "problem"))
            }
        ),
        "data": { "skillId": skill["id"], "slug": skill["slug"] },
    }))
}

fn problems(saved: &Value) -> String {
    items(get(saved, "problems"))
        .iter()
        .map(super::js::to_string)
        .collect::<Vec<_>>()
        .join(" ")
}

fn patch(
    deps: Deps<'_>,
    state: &mut ReviewSkillState,
    args: &Value,
    now: &Value,
    max_body_chars: f64,
) -> Outcome<Value> {
    let Some(parsed) = patch_args(args) else {
        return Ok(refused(
            "INVALID_ARGUMENT",
            format!(
                "{SKILL_PATCH_TOOL_NAME} takes `slug` and at least one change: `description`, what the skill's description becomes; and, for the body, either `old_text` (text the body holds exactly once) with `new_text`, or `edits`, a list of `{{old_text, new_text}}` applied in order — not both. It takes nothing else, and nothing was written."
            ),
        ));
    };
    let skill = match reviewable(deps, state, &parsed.slug)? {
        Ok(skill) => skill,
        Err(answer) => return Ok(answer),
    };
    if let Some(blocked) = write_refusal(deps, Some(&skill))? {
        return Ok(blocked);
    }
    let id = super::js::string(&skill, "id");
    let slug = super::js::string(&skill, "slug");
    if !state.has_read(&id) {
        return Ok(not_read(&slug, None));
    }
    let single = parsed.old_text.is_some() && parsed.new_text.is_some();
    let by_edits = parsed.edits.is_some();
    let replacements: Vec<(String, String)> = match (parsed.edits, single) {
        (Some(edits), _) => edits,
        (None, true) => vec![(
            parsed.old_text.unwrap_or_default(),
            parsed.new_text.unwrap_or_default(),
        )],
        (None, false) => Vec::new(),
    };
    let before = super::js::string(&skill, "body");
    let mut body = before.clone();
    for (index, (old_text, new_text)) in replacements.iter().enumerate() {
        let count = body.matches(old_text.as_str()).count();
        if count != 1 {
            let which = if by_edits {
                format!("the `old_text` of `edits[{index}]`")
            } else {
                "that `old_text`".to_owned()
            };
            let after = if !by_edits || index == 0 {
                ""
            } else {
                ", as the edits before it left it,"
            };
            return Ok(refused(
                "PATCH_NOT_FOUND",
                if count == 0 {
                    format!(
                        "The skill `{slug}`'s body{after} does not hold {which}, so nothing was written. Copy it from the body exactly."
                    )
                } else {
                    format!(
                        "The skill `{slug}`'s body{after} holds {which} {count} times, so nothing was written. Give enough of it to name one place."
                    )
                },
            ));
        }
        body = body.replacen(old_text.as_str(), new_text, 1);
    }
    if !replacements.is_empty()
        && let Some(long) = too_long(&slug, &body, Some(&before), max_body_chars)?
    {
        return Ok(long);
    }
    let changed = [
        parsed.description.as_ref().map(|_| "description"),
        (!replacements.is_empty()).then_some("body"),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" and ");
    let mut change = Map::new();
    change.insert("body".into(), json!(body));
    if let Some(description) = parsed.description {
        change.insert("description".into(), json!(description));
    }
    save(
        deps,
        state,
        &skill,
        &change,
        now,
        &format!("EO patched the skill `{slug}`'s {changed}."),
    )
}

fn write_file(
    deps: Deps<'_>,
    state: &mut ReviewSkillState,
    args: &Value,
    now: &Value,
) -> Outcome<Value> {
    let Some((slug, path, content)) = path_args(args, true) else {
        return Ok(refused(
            "INVALID_ARGUMENT",
            format!(
                "{SKILL_FILE_WRITE_TOOL_NAME} takes `slug`, `path` (relative to the skill's folder) and `content`, and nothing else."
            ),
        ));
    };
    let skill = match reviewable(deps, state, &slug)? {
        Ok(skill) => skill,
        Err(answer) => return Ok(answer),
    };
    if let Some(blocked) = write_refusal(deps, Some(&skill))? {
        return Ok(blocked);
    }
    let id = super::js::string(&skill, "id");
    let skill_slug = super::js::string(&skill, "slug");
    let exists = files_of(&skill)
        .iter()
        .any(|file| text(file, "path") == Some(path.as_str()));
    if exists && !state.has_read(&file_key(&id, &path)) {
        return Ok(not_read(&skill_slug, Some(&path)));
    }
    let written = json!({ "path": path, "content": content.unwrap_or_default() });
    let files: Vec<Value> = if exists {
        files_of(&skill)
            .iter()
            .map(|file| {
                if text(file, "path") == Some(path.as_str()) {
                    written.clone()
                } else {
                    file.clone()
                }
            })
            .collect()
    } else {
        files_of(&skill).iter().cloned().chain([written]).collect()
    };
    let mut change = Map::new();
    change.insert("files".into(), Value::Array(files));
    let answer = save(
        deps,
        state,
        &skill,
        &change,
        now,
        &format!(
            "EO {} `{path}` in the skill `{skill_slug}`.",
            if exists { "rewrote" } else { "added" }
        ),
    )?;
    if truthy(&answer, "ok") {
        state.add_read(file_key(&id, &path));
    }
    Ok(answer)
}

fn remove_file(
    deps: Deps<'_>,
    state: &mut ReviewSkillState,
    args: &Value,
    now: &Value,
) -> Outcome<Value> {
    let Some((slug, path, _)) = path_args(args, false) else {
        return Ok(refused(
            "INVALID_ARGUMENT",
            format!(
                "{SKILL_FILE_REMOVE_TOOL_NAME} takes `slug` and `path`, one of the skill's files, and nothing else."
            ),
        ));
    };
    let skill = match reviewable(deps, state, &slug)? {
        Ok(skill) => skill,
        Err(answer) => return Ok(answer),
    };
    if let Some(blocked) = write_refusal(deps, Some(&skill))? {
        return Ok(blocked);
    }
    let id = super::js::string(&skill, "id");
    let skill_slug = super::js::string(&skill, "slug");
    if !files_of(&skill)
        .iter()
        .any(|file| text(file, "path") == Some(path.as_str()))
    {
        return Ok(refused(
            "SKILL_FILE_NOT_FOUND",
            format!("The skill `{skill_slug}` has no file `{path}`, so nothing was removed."),
        ));
    }
    if !state.has_read(&file_key(&id, &path)) {
        return Ok(not_read(&skill_slug, Some(&path)));
    }
    let mut change = Map::new();
    change.insert(
        "files".into(),
        Value::Array(
            files_of(&skill)
                .iter()
                .filter(|file| text(file, "path") != Some(path.as_str()))
                .cloned()
                .collect(),
        ),
    );
    save(
        deps,
        state,
        &skill,
        &change,
        now,
        &format!("EO removed `{path}` from the skill `{skill_slug}`."),
    )
}

/// `change.<key> ?? skill.<key>`.
fn changed_or(change: &Map<String, Value>, skill: &Value, key: &str) -> Value {
    change
        .get(key)
        .filter(|value| !value.is_null())
        .or_else(|| get(skill, key))
        .cloned()
        .unwrap_or(Value::Null)
}

/// One edit, through `saveSkill` with the run as author; held instead, where the review holds its
/// writes.
fn save(
    deps: Deps<'_>,
    state: &mut ReviewSkillState,
    skill: &Value,
    change: &Map<String, Value>,
    now: &Value,
    said: &str,
) -> Outcome<Value> {
    if state.held.is_some() {
        return hold_edit(state, skill, change, now, said);
    }
    let saved = deps.ask(
        "saveSkill",
        vec![
            json!({
                "id": skill["id"],
                "slug": null,
                "name": skill["name"],
                "description": changed_or(change, skill, "description"),
                "body": changed_or(change, skill, "body"),
                "files": changed_or(change, skill, "files"),
            }),
            now.clone(),
            run_author(state),
        ],
    )?;
    if !truthy(&saved, "ok") {
        return Ok(refused(
            "SKILL_REFUSED",
            format!("Nothing was written. {}", problems(&saved)),
        ));
    }
    let skill = get(&saved, "skill").cloned().unwrap_or(Value::Null);
    wrote(deps, state, &skill);
    Ok(json!({
        "ok": true,
        "text": format!("{said} A person can see the change in its history and restore what it said before."),
        "data": { "skillId": skill["id"], "slug": skill["slug"] },
    }))
}

fn read_draft(draft: Value) -> Outcome<Value> {
    core_schemas_skills_rs::port::read_skill_draft(draft).map_err(thrown)
}

/// A skill a quiet chat's review created, held as it will be saved, once it is held to the rules
/// a save would hold it to.
fn hold_created(
    deps: Deps<'_>,
    state: &mut ReviewSkillState,
    draft: &Value,
    now: &Value,
) -> Outcome<Value> {
    let read = read_draft(draft.clone())?;
    if !truthy(&read, "ok") {
        return Ok(refused(
            "SKILL_REFUSED",
            format!("Nothing was created. {}", problems(&read)),
        ));
    }
    let slug = get(&read, "slug")
        .filter(|slug| !slug.is_null())
        .or_else(|| get(&read, "name"))
        .cloned()
        .unwrap_or(Value::Null);
    let skill = json!({
        "id": deps.new_id(),
        "slug": slug,
        "name": read["name"],
        "description": read["description"],
        "body": read["body"],
        "files": read["files"],
        "disableModelInvocation": false,
        "enabled": true,
        "scope": get(draft, "scope").filter(|scope| !scope.is_null()).cloned().unwrap_or_else(|| json!({ "kind": "global" })),
        "createdAt": now,
        "updatedAt": now,
        "archivedAt": null,
        "createdBy": "agent",
        "locked": false,
    });
    let id = super::js::string(&skill, "id");
    if let Some(held) = state.held.as_mut() {
        held.created.push(skill.clone());
    }
    state.add_read(id);
    Ok(json!({
        "ok": true,
        "text": format!(
            "EO will create the skill `{}` for this project, and give it to this run's agent, when this review ends. Its later runs on this project are offered it from then on.",
            super::js::string(&skill, "slug")
        ),
        "data": { "skillId": skill["id"], "slug": skill["slug"] },
    }))
}

/// One edit of a quiet chat's review, held over what it held before (EO-788).
fn hold_edit(
    state: &mut ReviewSkillState,
    skill: &Value,
    change: &Map<String, Value>,
    now: &Value,
    said: &str,
) -> Outcome<Value> {
    let mut next = skill.as_object().cloned().unwrap_or_default();
    for key in ["description", "body", "files"] {
        next.insert(key.into(), changed_or(change, skill, key));
    }
    next.insert("updatedAt".into(), now.clone());
    let next = Value::Object(next);
    let read = read_draft(json!({
        "id": next["id"],
        "slug": null,
        "name": next["name"],
        "description": next["description"],
        "body": next["body"],
        "files": next["files"],
    }))?;
    if !truthy(&read, "ok") {
        return Ok(refused(
            "SKILL_REFUSED",
            format!("Nothing was written. {}", problems(&read)),
        ));
    }
    let id = super::js::string(skill, "id");
    if let Some(held) = state.held.as_mut() {
        match held
            .created
            .iter()
            .position(|candidate| strict_eq(get(candidate, "id"), get(skill, "id")))
        {
            Some(at) => held.created[at] = next.clone(),
            None => {
                if !held.bases.has(&id) {
                    held.bases.set(&id, skill.clone());
                }
                held.edited.set(&id, next.clone());
            }
        }
    }
    state.add_read(id);
    Ok(json!({
        "ok": true,
        "text": format!("{said} It is saved when this review ends, and a person can then see the change in its history and restore what it said before."),
        "data": { "skillId": next["id"], "slug": next["slug"] },
    }))
}

/// Whether two versions of a skill say the same: what a save writes, and whether it is archived.
fn same_content(a: &Value, b: &Value) -> bool {
    ["name", "description", "body", "archivedAt"]
        .iter()
        .all(|key| strict_eq(get(a, key), get(b, key)))
        && stringify(get(a, "files").unwrap_or(&Value::Null))
            == stringify(get(b, "files").unwrap_or(&Value::Null))
}

/// What the review has written it has also seen; and the Skills screen is told the catalogue
/// changed.
fn wrote(deps: Deps<'_>, state: &mut ReviewSkillState, skill: &Value) {
    let id = super::js::string(skill, "id");
    state.add_read(id.clone());
    if !state.written.contains(&id) {
        state.written.push(id);
    }
    deps.push("config:changed", json!({}));
}

/// `commitHeldSkillWrites(db, state, now)`: saves what a review held, each skill once as the
/// review left it, with the run as author; says what can no longer be saved, and saves it not.
pub fn commit_held_skill_writes(
    deps: Deps<'_>,
    state: &mut ReviewSkillState,
    now: &Value,
) -> Outcome<Value> {
    let mut problems_said: Vec<String> = Vec::new();
    let Some(held) = state.held.clone() else {
        return Ok(json!({ "written": state.written, "problems": problems_said }));
    };
    for skill in &held.created {
        let slug = super::js::string(skill, "slug");
        if let Some(blocked) = write_refusal(deps, None)?
            && !truthy(&blocked, "ok")
        {
            problems_said.push(format!(
                "`{slug}` was not created: {}",
                super::js::string(&blocked, "problem")
            ));
            continue;
        }
        let draft = json!({
            "slug": skill["slug"],
            "name": skill["name"],
            "description": skill["description"],
            "body": skill["body"],
            "files": skill["files"],
            "scope": skill["scope"],
        });
        let saved = deps.ask("saveSkill", vec![draft, now.clone(), run_author(state)])?;
        if !truthy(&saved, "ok") {
            problems_said.push(format!("`{slug}` was not created: {}", problems(&saved)));
            continue;
        }
        let saved_skill = get(&saved, "skill").cloned().unwrap_or(Value::Null);
        let attached = deps.ask(
            "setAgentAttachment",
            vec![
                json!({ "agentId": state.agent_id(), "kind": "skill", "id": saved_skill["id"], "attached": true }),
                now.clone(),
            ],
        )?;
        if !truthy(&attached, "ok") {
            problems_said.push(format!(
                "`{slug}` was created and not given to the run's agent: {}",
                super::js::string(&attached, "problem")
            ));
        }
        let id = super::js::string(&saved_skill, "id");
        if !state.written.contains(&id) {
            state.written.push(id);
        }
    }
    for skill in held.edited.values() {
        let slug = super::js::string(skill, "slug");
        let id = super::js::string(skill, "id");
        let base = held.bases.get(&id);
        let current = deps.find(
            "getSkill",
            vec![get(skill, "id").cloned().unwrap_or(Value::Null)],
        )?;
        if let (Some(base), Some(current)) = (base, &current)
            && !same_content(base, current)
        {
            problems_said.push(format!("`{slug}` was not changed: it was changed by somebody else after this review read it, and what this review wrote would have undone that."));
            continue;
        }
        let saved = deps.ask(
            "saveSkill",
            vec![
                json!({
                    "id": skill["id"],
                    "slug": null,
                    "name": skill["name"],
                    "description": skill["description"],
                    "body": skill["body"],
                    "files": skill["files"],
                }),
                now.clone(),
                run_author(state),
            ],
        )?;
        if !truthy(&saved, "ok") {
            problems_said.push(format!("`{slug}` was not changed: {}", problems(&saved)));
            continue;
        }
        let saved_id = get(&saved, "skill").map_or_else(
            || "undefined".into(),
            |saved| super::js::string(saved, "id"),
        );
        if !state.written.contains(&saved_id) {
            state.written.push(saved_id);
        }
    }
    state.held = Some(HeldSkillWrites::default());
    if !state.written.is_empty() {
        deps.push("config:changed", json!({}));
    }
    Ok(json!({ "written": state.written, "problems": problems_said }))
}
