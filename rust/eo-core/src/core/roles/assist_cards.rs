//! Cards for what only a person may do, raised in the assistant's room (`roles/assistCards.ts`,
//! EO-521, EO-522, EO-862): which cards a reply draws, what was filed under one when it was
//! pressed, why one cannot be offered, what one says in prose, and posting a turn's cards.
//!
//! Nothing here applies a card. A card is posted as one comment, the last thing its run said, and
//! what came of pressing it is a comment filed under that reply by the person: both through
//! [`comments::post_comment`], so every write is the store's (invariant 3 untouched, invariant 1
//! untouched: nothing moves). A card that cannot be offered is a rejection carrying the reason, so
//! nothing is dropped silently (invariant 8), and a card names a pipeline, a step or a file that
//! EO checks is there rather than believes (invariant 5).
//!
//! What is not ported is asked through [`Unported`](crate::core::unported::Unported): the trial
//! publish card's reading (`readTrialPublish`), the item-type and job cards' refusals and bodies
//! (`itemTypeCards.ts`, `jobCards.ts`), the attachment a card names (`getAttachment`), and the
//! gallery's and divergence's reads of a pipeline (`openUpdateConflict`, `heldByTheRecord`,
//! `noUpdateConflict`, `isDiverged`, `pipelineHasWebhookEntry`).

use serde_json::{Map, Value, json};

use crate::core::store::{Outcome, comments};
use crate::core::unported::Deps;

use super::assist_output::{ASSIST_OUTPUT, get_pipeline, get_step, list_steps_for_pipeline};
use super::cli_tool_cards::{cli_tool_card_body, cli_tool_card_refusal, is_cli_tool_card};
use super::conversation_thread::{ConversationThread, output_of, run_of, thread_of};
use super::prompts::ASSIST_ACTION;
use super::proposal::PROPOSAL_KIND;
use super::{field, number, same, template, text};

/// `TRIAL_PUBLISH_CARD_KIND`.
// recorded-literal: the constant TRIAL_PUBLISH_CARD_KIND from @eo/core
const TRIAL_PUBLISH_CARD_KIND: &str = "trialPublish";
/// `KEEP_PIPELINE_CARD_KIND`.
// recorded-literal: the constant KEEP_PIPELINE_CARD_KIND from @eo/core
const KEEP_PIPELINE_CARD_KIND: &str = "pipelineKeepMine";
/// `SECRETS_LIST`.
// recorded-literal: the constant SECRETS_LIST from @eo/core
const SECRETS_LIST: &str = "Secrets";
/// `ENVIRONMENT_VARIABLES_LIST`.
// recorded-literal: the constant ENVIRONMENT_VARIABLES_LIST from @eo/core
const ENVIRONMENT_VARIABLES_LIST: &str = "Environment variables";
/// `WEBHOOK_UNATTENDED_LABEL`.
// recorded-literal: the constant WEBHOOK_UNATTENDED_LABEL from @eo/core
const WEBHOOK_UNATTENDED_LABEL: &str = "Send webhook items on without a person reading them";
/// `WEBHOOK_UNATTENDED_RISK`.
// recorded-literal: the constant WEBHOOK_UNATTENDED_RISK from @eo/core
const WEBHOOK_UNATTENDED_RISK: &str = "A webhook delivers text written by someone outside your organisation, and anyone who can reach its address controls what it says. \
     On this pipeline that text becomes part of an agent's instructions, and with this on it can reach a step that sends — a reply, an email, \
     a change in another system — before anyone here has read it. \
     Left off, EO refuses to publish this pipeline until a person approves before any step that sends.";
const TRIAL_PUBLISH_BODY: &str = "**Publish** the draft as it was tested. The card shows what changed since you approved the design, how each step ran, where each test item ended and what the assistant answered in your place; \
     publishing runs every module's tests, approves them and publishes the pipeline in one step, then deletes the trial. Nothing is published until Publish is pressed on the card.";

fn id_of(value: &Value) -> String {
    template(field(value, "id"))
}

/// The thread handed in, or the conversation's read here.
fn held<'t, 's>(
    deps: Deps<'s>,
    conversation: &Value,
    thread: Option<&'t ConversationThread<'s>>,
    owned: &'t mut Option<ConversationThread<'s>>,
) -> Outcome<&'t ConversationThread<'s>> {
    if let Some(thread) = thread {
        return Ok(thread);
    }
    Ok(owned.insert(thread_of(deps.store, &id_of(conversation), None)?))
}

/// `isItemTypeCard(card)`.
fn is_item_type_card(card: &Value) -> bool {
    matches!(
        text(card, "kind"),
        Some("itemTypeCreate" | "itemTypeUpdate" | "itemTypeDelete")
    )
}

/// `isJobCard(card)`.
fn is_job_card(card: &Value) -> bool {
    matches!(
        text(card, "kind"),
        Some("jobCreate" | "jobUpdate" | "jobDelete" | "jobWebhook")
    )
}

// ── Headings ────────────────────────────────────────────────────────

/// `cardHeading(index, count)`: "**Card 2 of 3.** ", counted from 1.
fn card_heading(index: f64, count: usize) -> String {
    format!("**Card {} of {count}.** ", number(index + 1.0))
}

/// Digits, as `\d+` takes them at the start of `text`, and what follows.
fn digits(text: &str) -> Option<(&str, &str)> {
    let end = text
        .char_indices()
        .find(|(_, c)| !c.is_ascii_digit())
        .map_or(text.len(), |(at, _)| at);
    (end > 0).then(|| text.split_at(end))
}

/// ` \d+ of \d+\.\*\*` at the start of `text`: the rest of a heading after `**Card`.
fn heading_tail(text: &str) -> Option<(&str, &str, &str)> {
    let rest = text.strip_prefix(' ')?;
    let (index, rest) = digits(rest)?;
    let rest = rest.strip_prefix(" of ")?;
    let (count, rest) = digits(rest)?;
    let rest = rest.strip_prefix(".**")?;
    Some((index, count, rest))
}

/// `unheaded(text)`: every `**Card` that would read as a heading escaped.
fn unheaded(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("**Card") {
        out.push_str(&rest[..at]);
        let after = &rest[at + "**Card".len()..];
        out.push_str(if heading_tail(after).is_some() {
            "\\*\\*Card"
        } else {
            "**Card"
        });
        rest = after;
    }
    out.push_str(rest);
    out
}

/// `headedIndex(body, count)`: the card a body is headed with and the rest of it, where it is
/// headed as a card of a reply carrying `count`.
fn headed_index(body: &str, count: usize) -> Option<(f64, String)> {
    let after = body.strip_prefix("**Card")?;
    let (index, of, rest) = heading_tail(after)?;
    let rest = rest.strip_prefix(' ')?;
    let parsed = |digits: &str| digits.parse::<f64>().unwrap_or(f64::NAN);
    if parsed(of) != count as f64 {
        return None;
    }
    let index = parsed(index) - 1.0;
    (index >= 0.0 && index < count as f64).then(|| (index, rest.to_owned()))
}

// ── The cards of a reply ────────────────────────────────────────────

/// `cardsReturned(db, comment, thread?)`: the cards an agent's card comment's `assist` run
/// returned, or none.
fn cards_returned(
    deps: Deps<'_>,
    comment: &Value,
    thread: Option<&ConversationThread<'_>>,
) -> Outcome<Vec<Value>> {
    let run_id = match field(comment, "runId") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        run_id => template(run_id),
    };
    if text(comment, "kind") != Some(PROPOSAL_KIND) || text(comment, "authorType") != Some("agent")
    {
        return Ok(Vec::new());
    }
    let run = run_of(deps.store, Some(&run_id), thread)?;
    if run.as_ref().and_then(|run| text(run, "action")) != Some(ASSIST_ACTION) {
        return Ok(Vec::new());
    }
    Ok(output_of(deps.store, Some(&run_id), ASSIST_OUTPUT, thread)?
        .and_then(|output| output.get("cards").and_then(Value::as_array).cloned())
        .unwrap_or_default())
}

/// `assistCardsOf(db, conversation, comment, thread?)`: the cards a comment draws, `(index,
/// card)`, in order.
pub fn assist_cards_of(
    deps: Deps<'_>,
    conversation: &Value,
    comment: &Value,
    thread: Option<&ConversationThread<'_>>,
) -> Outcome<Vec<(f64, Value)>> {
    let cards = cards_returned(deps, comment, thread)?;
    if cards.is_empty() {
        return Ok(Vec::new());
    }
    let mut owned = None;
    let here = held(deps, conversation, thread, &mut owned)?;
    let run_id = template(field(comment, "runId"));
    let last = here.agent_comments_of(Some(&run_id)).last().copied();
    if !same(
        last.and_then(|last| field(last, "id")),
        field(comment, "id"),
    ) {
        return Ok(Vec::new());
    }
    if cards.len() == 1 {
        return Ok(vec![(0.0, cards[0].clone())]);
    }
    let mut drawn: Vec<(f64, Value)> = Vec::new();
    for part in text(comment, "body").unwrap_or_default().split("\n\n") {
        let Some((index, _)) = headed_index(part, cards.len()) else {
            continue;
        };
        let Some(card) = cards.get(index as usize) else {
            continue;
        };
        if !drawn.iter().any(|(entry, _)| *entry == index) {
            drawn.push((index, card.clone()));
        }
    }
    Ok(drawn)
}

/// `assistCardsOf` as the TypeScript answers it: `[{ index, card }]`.
pub fn reply_cards(drawn: &[(f64, Value)]) -> Value {
    Value::Array(
        drawn
            .iter()
            .map(|(index, card)| json!({ "index": eo_js::number_value(*index), "card": card }))
            .collect(),
    )
}

/// `assistCardOf(db, conversation, comment, index, thread?)`: one card a comment draws.
pub fn assist_card_of(
    deps: Deps<'_>,
    conversation: &Value,
    comment: &Value,
    index: f64,
    thread: Option<&ConversationThread<'_>>,
) -> Outcome<Option<Value>> {
    Ok(assist_cards_of(deps, conversation, comment, thread)?
        .into_iter()
        .find(|(entry, _)| *entry == index)
        .map(|(_, card)| card))
}

/// `assistCardView(db, conversation, comment, thread?)`: each card a comment draws, as the
/// conversation drawing it reads it, or `None` for a comment that draws none.
pub fn assist_card_view(
    deps: Deps<'_>,
    conversation: &Value,
    comment: &Value,
    thread: Option<&ConversationThread<'_>>,
) -> Outcome<Option<Value>> {
    let cards = assist_cards_of(deps, conversation, comment, thread)?;
    if cards.is_empty() {
        return Ok(None);
    }
    let comment_id = id_of(comment);
    let mut views = Vec::new();
    for (index, card) in cards {
        let outcome = card_outcome(deps, conversation, &comment_id, index, thread)?;
        views.push(json!({
            "index": eo_js::number_value(index),
            "kind": field(&card, "kind").cloned().unwrap_or(Value::Null),
            "outcome": outcome,
        }));
    }
    Ok(Some(Value::Array(views)))
}

/// `cardOutcome(db, conversation, commentId, index, thread?)`: what was filed under one card of a
/// reply, `{ done, said }`, or `null` while nothing has been.
pub fn card_outcome(
    deps: Deps<'_>,
    conversation: &Value,
    comment_id: &str,
    index: f64,
    thread: Option<&ConversationThread<'_>>,
) -> Outcome<Value> {
    let mut owned = None;
    let read = held(deps, conversation, thread, &mut owned)?;
    let count = match read.find(comment_id) {
        None => 0,
        Some(reply) => cards_returned(deps, reply, Some(read))?.len(),
    };
    for entry in read.under(comment_id) {
        let kind = text(entry, "kind");
        if kind != Some("approval") && kind != Some("rejection") {
            continue;
        }
        let body = template(field(entry, "body"));
        let filed = if count > 1 {
            headed_index(&body, count)
        } else {
            Some((0.0, body))
        };
        if let Some((filed, said)) = filed
            && filed == index
        {
            return Ok(json!({ "done": kind == Some("approval"), "said": said }));
        }
    }
    Ok(Value::Null)
}

/// `fileCardOutcome(db, conversation, comment, index, outcome)`: what came of pressing one card,
/// filed under the reply as the person.
pub fn file_card_outcome(
    deps: Deps<'_>,
    conversation: &Value,
    comment: &Value,
    index: f64,
    outcome: &Value,
) -> Outcome<()> {
    let count = cards_returned(deps, comment, None)?.len();
    let said = template(field(outcome, "said"));
    let done = field(outcome, "done").is_some_and(crate::ported::js::truthy);
    let mut input = Map::new();
    input.insert(
        "itemId".into(),
        field(conversation, "id").cloned().unwrap_or(Value::Null),
    );
    input.insert("author".into(), json!({ "type": "human" }));
    input.insert(
        "kind".into(),
        json!(if done { "approval" } else { "rejection" }),
    );
    input.insert(
        "parentId".into(),
        field(comment, "id").cloned().unwrap_or(Value::Null),
    );
    input.insert(
        "body".into(),
        Value::String(if count > 1 {
            format!("{}{}", card_heading(index, count), unheaded(&said))
        } else {
            said
        }),
    );
    input.insert("parseBodyMentions".into(), Value::Bool(false));
    comments::post_comment(deps.store, &Value::Object(input))?;
    Ok(())
}

// ── Whether a card can be offered ───────────────────────────────────

/// `liveStep(db, stepId)`: a step on a pipeline that has not been deleted and part of its current
/// version, `(step name, pipeline)`.
pub fn live_step(deps: Deps<'_>, step_id: &str) -> Outcome<Option<(Value, Value)>> {
    let Some((name, pipeline_id)) = get_step(deps.store, step_id)? else {
        return Ok(None);
    };
    let Some(pipeline) = get_pipeline(deps.store, &pipeline_id)? else {
        return Ok(None);
    };
    if field(&pipeline, "archivedAt") != Some(&Value::Null) {
        return Ok(None);
    }
    let current = list_steps_for_pipeline(deps.store, &pipeline_id)?;
    Ok(current
        .iter()
        .any(|step| text(step, "id") == Some(step_id))
        .then_some((name, pipeline)))
}

/// `MODULE_ENV_NAME_PATTERN`: `/^[A-Za-z_][A-Za-z0-9_]*$/`.
fn is_env_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// `stepCardRefusal(db, card)`: why a step's secret or variable card cannot be offered.
fn step_card_refusal(deps: Deps<'_>, card: &Value) -> Outcome<Option<String>> {
    let step_id = template(field(card, "stepId"));
    if live_step(deps, &step_id)?.is_none() {
        return Ok(Some(format!(
            "No card was offered: there is no step with the ID \"{step_id}\" on a pipeline that has not been deleted. \
             Read the pipeline with `pipeline_get` and name the step by the ID it gives."
        )));
    }
    let name = template(field(card, "name"));
    if !is_env_name(&name) {
        return Ok(Some(format!(
            "No card was offered: \"{name}\" is not an environment-variable name. Use the name a module's `needs.env` declares — letters, digits and underscores, not starting with a digit."
        )));
    }
    if text(card, "kind") == Some("stepVariable") && text(card, "action") == Some("set") {
        let reserved =
            core_schemas_environmentvariables_rs::port::reserved_environment_variable_problem(name)
                .map_err(super::thrown)?;
        if let Value::String(reserved) = reserved {
            return Ok(Some(format!("No card was offered: {reserved}")));
        }
    }
    Ok(None)
}

/// A string answer, or `None` for `null` and `undefined`.
fn sentence(answer: Option<Value>) -> Option<String> {
    answer.map(|answer| template(Some(&answer)))
}

/// `trialPublishRefusal(db, conversation)`: EO's reading of the trial, not the assistant's.
fn trial_publish_refusal(deps: Deps<'_>, conversation: &Value) -> Outcome<Option<String>> {
    let read = deps.ask("readTrialPublish", vec![conversation.clone()])?;
    let problem = if field(&read, "ok") == Some(&Value::Bool(true)) {
        field(&read, "view").and_then(|view| field(view, "problem"))
    } else {
        field(&read, "problem")
    };
    Ok(match problem {
        Some(Value::Null) => None,
        problem => Some(format!("No card was offered: {}", template(problem))),
    })
}

/// `assistCardRefusal(db, conversation, card)`: why a card cannot be offered at all, or `None`.
pub fn assist_card_refusal(
    deps: Deps<'_>,
    conversation: &Value,
    card: &Value,
) -> Outcome<Option<String>> {
    let kind = text(card, "kind");
    if kind == Some(TRIAL_PUBLISH_CARD_KIND) {
        return trial_publish_refusal(deps, conversation);
    }
    if matches!(kind, Some("stepSecret" | "stepVariable")) {
        return step_card_refusal(deps, card);
    }
    if is_item_type_card(card) {
        return Ok(sentence(
            deps.find("itemTypeCardRefusal", vec![card.clone()])?,
        ));
    }
    if is_job_card(card) {
        return Ok(sentence(deps.find("jobCardRefusal", vec![card.clone()])?));
    }
    if is_cli_tool_card(card) {
        return cli_tool_card_refusal(deps.store, card);
    }
    if kind == Some("pipelineImport") {
        let attachment_id = field(card, "attachmentId").cloned().unwrap_or(Value::Null);
        let attachment = deps.find("getAttachment", vec![attachment_id.clone()])?;
        let theirs = attachment.as_ref().and_then(|found| field(found, "itemId"));
        if attachment.is_none() || !same(theirs, field(conversation, "id")) {
            return Ok(Some(format!(
                "No card was offered: there is no file with the ID \"{}\" attached to this chat. \
                 Use the ID the conversation lists beside the file the person attached, or ask them to attach the pipeline file here.",
                template(Some(&attachment_id))
            )));
        }
        return Ok(None);
    }

    let pipeline_id = template(field(card, "pipelineId"));
    let pipeline = get_pipeline(deps.store, &pipeline_id)?;
    let pipeline = match pipeline {
        Some(pipeline) if field(&pipeline, "archivedAt") == Some(&Value::Null) => pipeline,
        other => {
            return Ok(Some(format!(
                "No card was offered: there is no pipeline with the ID \"{pipeline_id}\"{}. \
                 Read the pipelines with `pipelines_list` and name one by the ID it gives.",
                if other.is_none() {
                    ""
                } else {
                    " that has not been deleted"
                }
            )));
        }
    };
    let id = id_of(&pipeline);
    let name = template(field(&pipeline, "name"));
    if kind == Some(KEEP_PIPELINE_CARD_KIND)
        && deps.find("openUpdateConflict", vec![json!(id)])?.is_none()
        && !crate::ported::js::truthy(&deps.ask("heldByTheRecord", vec![json!(id)])?)
    {
        let none = template(Some(&deps.ask("noUpdateConflict", vec![json!(id)])?));
        return Ok(Some(format!(
            "No card was offered: {none} Offer this card only for a pipeline `pipeline_update_conflict` describes."
        )));
    }
    if kind == Some("pipelineDiscardEdits")
        && !crate::ported::js::truthy(&deps.ask("isDiverged", vec![json!(id)])?)
    {
        return Ok(Some(format!(
            "No card was offered: {name} has not been edited locally on this machine, so there is nothing to discard. \
             Discarding edits is only for an organisation pipeline whose copy here has been changed."
        )));
    }
    if kind == Some("pipelineWebhookUnattended") {
        let unattended = field(card, "unattended");
        if unattended.is_some_and(crate::ported::js::truthy)
            && !crate::ported::js::truthy(&deps.ask("pipelineHasWebhookEntry", vec![json!(id)])?)
        {
            return Ok(Some(format!(
                "No card was offered: no webhook job files onto {name}, so there is nothing to send on unread. \
                 The setting is only offered for a pipeline a webhook job files onto."
            )));
        }
        if same(unattended, field(&pipeline, "webhookUnattended")) {
            return Ok(Some(format!(
                "No card was offered: {name} {} webhook items on unread, so there is nothing to change.",
                if unattended.is_some_and(crate::ported::js::truthy) {
                    "already sends"
                } else {
                    "already does not send"
                }
            )));
        }
    }
    Ok(None)
}

// ── What a card says ────────────────────────────────────────────────

/// `assistCardBody(db, card)`: what a card says in prose, which a later turn reads back. `None`
/// for a kind no card has (the TypeScript's `undefined`).
pub fn assist_card_body(deps: Deps<'_>, card: &Value) -> Outcome<Option<String>> {
    let kind = text(card, "kind");
    if kind == Some(TRIAL_PUBLISH_CARD_KIND) {
        return Ok(Some(TRIAL_PUBLISH_BODY.to_owned()));
    }
    if is_item_type_card(card) {
        return Ok(Some(template(Some(
            &deps.ask("itemTypeCardBody", vec![card.clone()])?,
        ))));
    }
    if is_job_card(card) {
        return Ok(Some(template(Some(
            &deps.ask("jobCardBody", vec![card.clone()])?,
        ))));
    }
    if is_cli_tool_card(card) {
        return cli_tool_card_body(deps.store, card).map(Some);
    }
    let card_name = template(field(card, "name"));
    if matches!(kind, Some("stepSecret" | "stepVariable")) {
        let found = live_step(deps, &template(field(card, "stepId")))?;
        let place = match found {
            None => "the step".to_owned(),
            Some((step, pipeline)) => format!(
                "the {} step of {}",
                template(Some(&step)),
                template(field(&pipeline, "name"))
            ),
        };
        let secret = kind == Some("stepSecret");
        let what = if secret {
            format!("the secret {card_name}")
        } else {
            format!("the environment variable {card_name}")
        };
        let list = if secret {
            SECRETS_LIST
        } else {
            ENVIRONMENT_VARIABLES_LIST
        };
        return Ok(Some(if text(card, "action") == Some("set") {
            format!(
                "**Set** {what} for {place} ({list}). Type the value on the card — it is not sent to the assistant, and nothing is set until Set is pressed."
            )
        } else {
            format!(
                "**Clear** {what} for {place} ({list}). The step falls back to the shared value, if there is one; nothing is cleared until Clear is pressed."
            )
        }));
    }
    if kind == Some("pipelineImport") {
        let attachment = deps.find(
            "getAttachment",
            vec![field(card, "attachmentId").cloned().unwrap_or(Value::Null)],
        )?;
        let name = match attachment.as_ref().and_then(|found| field(found, "name")) {
            None | Some(Value::Null) => "the attached file".to_owned(),
            name => template(name),
        };
        return Ok(Some(format!(
            "**Import** the pipeline in {name}. The card shows what it would need here and asks about any module it shares a name with; nothing is imported until Import is pressed."
        )));
    }
    let pipeline_id = template(field(card, "pipelineId"));
    let name = match get_pipeline(deps.store, &pipeline_id)?
        .as_ref()
        .and_then(|pipeline| field(pipeline, "name"))
    {
        None | Some(Value::Null) => "the pipeline".to_owned(),
        name => template(name),
    };
    Ok(match kind {
        Some("pipelineExport") => Some(format!(
            "**Export** {name} to a file. Export on the card asks where to save it."
        )),
        Some("pipelineDelete") => Some(format!(
            "**Delete** {name}. It goes to the Archive with the items on it, and nothing is archived until Delete is pressed on the card."
        )),
        Some("pipelineDiscardEdits") => Some(format!(
            "**Discard my edits** to {name}. This machine's copy goes back to the version your organisation published, and its updates resume. \
             Only the button on the card discards them."
        )),
        Some("pipelineKeepMine") => {
            let held = if crate::ported::js::truthy(
                &deps.ask("heldByTheRecord", vec![json!(pipeline_id)])?,
            ) {
                None
            } else {
                deps.find("openUpdateConflict", vec![json!(pipeline_id)])?
            };
            let (update, next) = match &held {
                None => (
                    "its template update".to_owned(),
                    "the skipped one".to_owned(),
                ),
                Some(held) => (
                    format!(
                        "the template's update from {} to {}",
                        template(field(held, "fromVersion")),
                        template(field(held, "toVersion"))
                    ),
                    template(field(held, "toVersion")),
                ),
            };
            Some(format!(
                "**Keep my pipeline and skip this update.** {name} stays exactly as it is, {update} is marked resolved, and the next template version is compared with {next}. \
                 Nothing changes until the button on the card is pressed."
            ))
        }
        Some("pipelineWebhookUnattended") => Some(
            if field(card, "unattended").is_some_and(crate::ported::js::truthy) {
                format!(
                    "**{WEBHOOK_UNATTENDED_LABEL}** on {name}. {WEBHOOK_UNATTENDED_RISK} Nothing changes until the button on the card is pressed."
                )
            } else {
                format!(
                    "**Stop** sending webhook items on {name} on without a person reading them. {WEBHOOK_UNATTENDED_RISK} Nothing changes until the button on the card is pressed."
                )
            },
        ),
        _ => None,
    })
}

// ── Posting a turn's cards ──────────────────────────────────────────

/// `postAssistCards(db, conversation, agentId, runId, initiationId, cards)`: the cards a turn
/// returned, one comment for those that can be offered and one rejection for those that cannot.
pub fn post_assist_cards(
    deps: Deps<'_>,
    conversation: &Value,
    agent_id: &str,
    run_id: &str,
    initiation_id: Option<&Value>,
    cards: &[Value],
) -> Outcome<()> {
    if cards.is_empty() {
        return Ok(());
    }
    let post = |kind: &str, body: String| -> Outcome<()> {
        let mut input = Map::new();
        input.insert(
            "itemId".into(),
            field(conversation, "id").cloned().unwrap_or(Value::Null),
        );
        input.insert("runId".into(), json!(run_id));
        input.insert(
            "author".into(),
            json!({ "type": "agent", "agentId": agent_id }),
        );
        input.insert("kind".into(), json!(kind));
        input.insert("body".into(), Value::String(body));
        if let Some(initiation_id) = initiation_id {
            input.insert("parentId".into(), initiation_id.clone());
        }
        input.insert("parseBodyMentions".into(), Value::Bool(false));
        comments::post_comment(deps.store, &Value::Object(input))?;
        Ok(())
    };

    let mut judged = Vec::new();
    for card in cards {
        judged.push((card, assist_card_refusal(deps, conversation, card)?));
    }
    if let [(card, refusal)] = judged.as_slice() {
        return match refusal {
            None => {
                let body = assist_card_body(deps, card)?;
                post(
                    PROPOSAL_KIND,
                    body.unwrap_or_else(|| "undefined".to_owned()),
                )
            }
            Some(refusal) => post("rejection", refusal.clone()),
        };
    }

    let count = cards.len();
    let refused: Vec<String> = judged
        .iter()
        .enumerate()
        .filter_map(|(index, (card, refusal))| {
            refusal.as_ref().map(|refusal| {
                format!(
                    "{}The `{}` card was not offered: {}",
                    card_heading(index as f64, count),
                    template(field(card, "kind")),
                    unheaded(
                        refusal
                            .strip_prefix("No card was offered: ")
                            .unwrap_or(refusal)
                    )
                )
            })
        })
        .collect();
    if !refused.is_empty() {
        post("rejection", refused.join("\n\n"))?;
    }
    let mut offered = Vec::new();
    for (index, (card, refusal)) in judged.iter().enumerate() {
        if refusal.is_some() {
            continue;
        }
        let body = assist_card_body(deps, card)?.unwrap_or_else(|| "undefined".to_owned());
        offered.push(format!(
            "{}{}",
            card_heading(index as f64, count),
            unheaded(&body)
        ));
    }
    if !offered.is_empty() {
        post(PROPOSAL_KIND, offered.join("\n\n"))?;
    }
    Ok(())
}
