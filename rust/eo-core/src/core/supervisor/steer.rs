//! Steering (rust/W7D.md, S7): a person's message said to the agent working right now
//! (`steerRun`, `deliver`, `recordMessageOnRun`, `attachmentsPostedWith`,
//! `runSupervisor.ts:12117-12260`), and where a queued message went once its run handed the item on
//! (`reportQueuedMessagesHandedOn`, EO-176).
//!
//! Steering writes no run row and moves nothing: the comment is the record (invariant 4), and
//! what is written here is one appended `run_events` row of the delivery (invariant 3), through
//! the run's own buffer where it has one, so `seq` has one allocator per run.

use serde_json::{Value, json};

use super::run_supervisor::{Supervisor, opt_text, text};
use crate::core::store::{Outcome, comments, run_events, runs};

/// `HUMAN_MESSAGE_EVENT`.
pub const HUMAN_MESSAGE_EVENT: &str = "human_message";

impl Supervisor {
    /// `steerRun(runId, message)`: `steered`, `queued`, `unsupported`, `turn-over` or
    /// `no-live-run`. `message` is `{ commentId, body, delivery, attachments? }`.
    pub(crate) async fn steer_run_now(&self, run_id: &str, message: &Value) -> Outcome<Value> {
        let stream = self
            .state
            .borrow()
            .active
            .iter()
            .find(|(id, _)| id == run_id)
            .and_then(|(_, active)| active.stream.clone());
        let Some(stream) = stream else {
            // No turn to push into, but a live row: the message is recorded against it so the
            // next turn reads it (`followUpComments` reads the undelivered row).
            if let Some(run) = runs::get_run(&self.store, run_id)?
                && matches!(text(&run, "status"), "queued" | "running")
            {
                self.record_message_on_run(run_id, message, false)?;
            }
            return Ok(json!("no-live-run"));
        };
        let attachments = match message.get("attachments").filter(|given| !given.is_null()) {
            Some(given) => given.clone(),
            None => {
                self.attachments_posted_with(text(message, "commentId"))
                    .await?
            }
        };
        // `deliver(stream, message)`: a queued message is not pushed; a backend that throws on the
        // way in has not taken it.
        let outcome = if text(message, "delivery") == "next" {
            "queued"
        } else if stream.steer(text(message, "body"), Some(attachments)).await {
            "steered"
        } else {
            "turn-over"
        };
        self.record_message_on_run(run_id, message, outcome == "steered")?;
        Ok(json!(outcome))
    }

    /// `attachmentsPostedWith(commentId)`: the files on the comment the message was posted as,
    /// as a turn may be handed them (EO-395).
    async fn attachments_posted_with(&self, comment_id: &str) -> Outcome<Value> {
        let attachments = comments::get_comment(&self.store, comment_id)?
            .and_then(|comment| comment.get("attachments").cloned())
            .filter(|attachments| attachments.as_array().is_some_and(|all| !all.is_empty()));
        match attachments {
            None => Ok(json!([])),
            Some(attachments) => {
                self.pack(
                    "engine",
                    "safeTurnAttachments",
                    json!({ "attachments": attachments }),
                )
                .await
            }
        }
    }

    /// `recordMessageOnRun(runId, message, delivered)`: the delivery in the run's own log, through
    /// its buffer where it has one and flushed at once, then pushed.
    fn record_message_on_run(&self, run_id: &str, message: &Value, delivered: bool) -> Outcome<()> {
        let payload = json!({
            "commentId": message["commentId"],
            "body": message["body"],
            "delivery": message["delivery"],
            "delivered": delivered,
        });
        let buffer = self
            .state
            .borrow()
            .active
            .iter()
            .find(|(id, _)| id == run_id)
            .and_then(|(_, active)| active.buffer.clone());
        match buffer {
            Some(buffer) => {
                let mut buffer = buffer.borrow_mut();
                buffer.append(&self.store, run_id, &json!(HUMAN_MESSAGE_EVENT), &payload)?;
                buffer.flush(&self.store)?;
            }
            None => {
                self.record
                    .append_run_event(&self.store, run_id, HUMAN_MESSAGE_EVENT, &payload)?
            }
        }
        self.store.push("runs:progress", json!({ "runId": run_id }));
        Ok(())
    }

    /// `reportQueuedMessagesHandedOn(runId, item, fromAgentName)` (EO-176, invariant 8): a
    /// message queued for the next turn, never delivered, whose run has handed the item on, is
    /// said to be going where it now goes.
    pub(crate) fn report_queued_messages_handed_on_now(
        &self,
        run_id: &str,
        item: &Value,
        from: &str,
    ) -> Outcome<()> {
        let events = run_events::list_run_events(&self.store, run_id)?;
        let queued = events
            .as_array()
            .map(|events| {
                events
                    .iter()
                    .filter(|event| {
                        text(event, "type") == HUMAN_MESSAGE_EVENT
                            && event["payload"].get("delivered").and_then(Value::as_bool)
                                == Some(false)
                    })
                    .count()
            })
            .unwrap_or(0);
        if queued == 0 {
            return Ok(());
        }
        let Some(moved) = self.get_item(text(item, "id"))? else {
            return Ok(());
        };
        let (now_at, rerun_with) = self.where_it_stands_now(&moved)?;
        let one = queued == 1;
        let messages = if one {
            "Your message".to_owned()
        } else {
            format!("Your {queued} messages")
        };
        let (was, it, it_was) = if one {
            ("was", "it", "it was")
        } else {
            ("were", "they", "they were")
        };
        let reader = match rerun_with.as_str() {
            Some(name) => name.to_owned(),
            None => format!("whoever picks the item up at \"{now_at}\""),
        };
        let body = format!(
            "{messages} to {from} {was} queued for the next turn, and that run has now finished and handed this ticket on. \
             It is at **{now_at}** now, so {it} will be read by {reader} rather than by {from}.\n\n\
             If {it_was} meant for {from}, @-mention {from} to send the ticket back."
        );
        self.post_comment(json!({
            "itemId": text(item, "id"),
            "runId": run_id,
            "author": { "type": "engine" },
            "kind": "note",
            "body": body,
        }))?;
        Ok(())
    }
}

impl Supervisor {
    /// The brief restated after a compaction (`CompactedEvent`, EO-180): said into the running
    /// turn, once per stretch of work, and recorded with whether it got through. A conversation
    /// is its own brief. Not awaited: the steer's answer comes over the pipe the stream drains.
    pub(crate) fn restate_brief_after_compaction(
        &self,
        stream: &crate::core::providers::client::HostTurn,
        run_id: &str,
        item: &Value,
        action: &str,
        buffer: &std::rc::Rc<std::cell::RefCell<crate::core::store::run_events::RunEventBuffer>>,
    ) -> Outcome<()> {
        if super::resume::is_manual_action(action) {
            return Ok(());
        }
        {
            let mut state = self.state.borrow_mut();
            let activity = state.run_activity.get_mut(run_id);
            let earned = activity.as_ref().is_none_or(|activity| {
                activity
                    .get("callsSinceReminder")
                    .and_then(Value::as_u64)
                    .unwrap_or(1)
                    > 0
            });
            if !earned {
                return Ok(());
            }
            if let Some(activity) = activity {
                activity["callsSinceReminder"] = json!(0);
            }
        }
        let reminder = self.restated_brief(item)?;
        let (stream, me, run_id, buffer) = (
            stream.clone(),
            self.this(),
            run_id.to_owned(),
            std::rc::Rc::clone(buffer),
        );
        tokio::task::spawn_local(async move {
            let delivered = stream.steer(&reminder, None).await;
            let mut buffer = buffer.borrow_mut();
            let recorded = buffer
                .append(
                    &me.store,
                    &run_id,
                    &json!("reminder"),
                    &json!({ "type": "reminder", "text": reminder, "delivered": delivered }),
                )
                .and_then(|_| buffer.flush(&me.store));
            if let Err(error) = recorded {
                me.warn("a restated brief could not be recorded", &error);
            }
        });
        Ok(())
    }

    /// `restatedBrief(item)`: the item, the step and what will be checked.
    fn restated_brief(&self, item: &Value) -> Outcome<String> {
        let current = self
            .get_item(text(item, "id"))?
            .unwrap_or_else(|| item.clone());
        let step = self.step_for_item(&current)?;
        let shape = self.shape_of(&current)?;
        let criteria = core_domain_rs::port::acceptance_criteria_of(current.clone(), shape)
            .map_err(crate::core::store::Thrown)?;
        let at = step.map_or_else(String::new, |step| {
            format!(", at the \"{}\" step", text(&step, "name"))
        });
        let mut lines = vec![format!(
            "(From EO, not from a person: your conversation was just compacted, so here is what you are working on, restated: {} \"{}\"{at}.",
            text(&current, "key"),
            text(&current, "title")
        )];
        let criteria: Vec<String> = criteria
            .as_array()
            .map(|all| {
                all.iter()
                    .map(|criterion| eo_js::Js::of(criterion).to_js_string())
                    .collect()
            })
            .unwrap_or_default();
        if !criteria.is_empty() {
            lines.push("What it will be checked against:".into());
            lines.extend(criteria.iter().map(|criterion| format!("- {criterion}")));
        }
        lines.push("Carry on from where you were.)".into());
        Ok(lines.join("\n"))
    }
}

/// A steered message as the channel hands it on: its comment, its words and when it is to be
/// read (`SteeredMessage`); `None` where it names no comment.
pub fn steered_message(args: &Value) -> Option<Value> {
    let message = args.get("message")?;
    opt_text(message, "commentId")?;
    Some(message.clone())
}
