//! What the store's writes announce (rust/CORE.md §1.9): the buses of `db/commentEvents.ts` and
//! `db/transitionEvents.ts`, each fired after its write commits and dropped while held
//! (`db/heldEvents.ts`).
//!
//! A [`Fired`] is what the TypeScript's listeners are handed, whole: the comment, not its id. The
//! core's listeners will need that (the engine's announcers read the comment's item, the outbound
//! queue its body), and it is what the recording holds the store to. What crosses the link is the
//! narrower `ShellEffectSchema` effect ([`Fired::announcement`]), which the [`Bus`] relays to Node
//! while Node still holds the listeners.

use std::cell::{Cell, RefCell};

use serde_json::{Value, json};

use crate::core::bus::{Announcement, Bus, MentionTarget};

/// One write announcement, as its listeners are handed it.
#[derive(Debug, Clone, PartialEq)]
pub enum Fired {
    /// `notifyCommentPosted(db, comment, context)`.
    CommentPosted {
        comment: Value,
        stays_here: bool,
        ends_run: bool,
    },
    /// `notifyCommentPinned(db, { commentId, itemId, pinned })`.
    CommentPinned {
        comment_id: String,
        item_id: String,
        pinned: bool,
    },
    /// `notifyCommentsRemoved(db, itemId)`.
    CommentsRemoved { item_id: String },
    /// `notifyMentionSettled(db, settled)`.
    MentionSettled {
        comment_id: String,
        item_id: String,
        target_type: String,
        target_id: Option<String>,
        status: String,
        addressed_by: Option<String>,
    },
    /// `notifyTransitionApplied(db, transition)`: the move as written (`AppliedTransition`).
    TransitionApplied { transition: Value },
    /// `notifyItemAttachmentsAdded(db, itemId, attachments)`: files put on the item itself, each
    /// as `getAttachment` reads it back (W8 C2's `items:addAttachments`).
    ItemAttachmentsAdded {
        item_id: String,
        attachments: Vec<Value>,
    },
    /// `notifyItemAttachmentRemoved(db, attachment)`: one of the item's own files, whole, since
    /// its row is gone (W8 C2's `items:removeAttachment`).
    ItemAttachmentRemoved { attachment: Value },
}

/// `attachmentFields(file)` (`ipc/shellEffects.ts`): what a removal's effect carries of the file.
fn attachment_fields(file: &Value) -> Value {
    let field = |key: &str| file.get(key).cloned().unwrap_or(Value::Null);
    json!({
        "id": field("id"),
        "itemId": field("itemId"),
        "commentId": field("commentId"),
        "path": field("path"),
        "name": field("name"),
        "mimeType": field("mimeType"),
        "size": field("size"),
        "managed": field("managed"),
        "jiraAttachmentId": field("jiraAttachmentId"),
        "jiraSyncError": field("jiraSyncError"),
        "createdAt": field("createdAt"),
    })
}

impl Fired {
    /// As the recorder writes it down: the bus, and what its listener was handed.
    pub fn recorded(&self) -> Value {
        match self {
            Fired::CommentPosted {
                comment,
                stays_here,
                ends_run,
            } => json!({
                "bus": "commentPosted",
                "comment": comment,
                "context": { "staysHere": stays_here, "endsRun": ends_run },
            }),
            Fired::CommentPinned {
                comment_id,
                item_id,
                pinned,
            } => json!({
                "bus": "commentPinned",
                "pinned": { "commentId": comment_id, "itemId": item_id, "pinned": pinned },
            }),
            Fired::CommentsRemoved { item_id } => {
                json!({ "bus": "commentsRemoved", "itemId": item_id })
            }
            Fired::MentionSettled {
                comment_id,
                item_id,
                target_type,
                target_id,
                status,
                addressed_by,
            } => json!({
                "bus": "mentionSettled",
                "settled": {
                    "commentId": comment_id,
                    "itemId": item_id,
                    "targetType": target_type,
                    "targetId": target_id,
                    "status": status,
                    "addressedBy": addressed_by,
                },
            }),
            Fired::TransitionApplied { transition } => {
                json!({ "bus": "transitionApplied", "transition": transition })
            }
            Fired::ItemAttachmentsAdded {
                item_id,
                attachments,
            } => json!({
                "bus": "itemAttachmentsAdded",
                "itemId": item_id,
                "attachments": attachments,
            }),
            Fired::ItemAttachmentRemoved { attachment } => {
                json!({ "bus": "itemAttachmentRemoved", "attachment": attachment })
            }
        }
    }

    /// The link's effect for it (`observeShellEffects`), where the vocabulary has one.
    pub fn announcement(&self) -> Option<Announcement> {
        match self {
            Fired::CommentPosted {
                comment,
                stays_here,
                ends_run,
            } => Some(Announcement::CommentPosted {
                comment_id: comment.get("id")?.as_str()?.to_owned(),
                stays_here: *stays_here,
                ends_run: *ends_run,
            }),
            Fired::CommentPinned {
                comment_id,
                item_id,
                pinned,
            } => Some(Announcement::CommentPinned {
                comment_id: comment_id.clone(),
                item_id: item_id.clone(),
                pinned: *pinned,
            }),
            Fired::CommentsRemoved { item_id } => Some(Announcement::CommentsRemoved {
                item_id: item_id.clone(),
            }),
            Fired::MentionSettled {
                comment_id,
                item_id,
                target_type,
                target_id,
                status,
                addressed_by,
            } => Some(Announcement::MentionSettled {
                comment_id: comment_id.clone(),
                item_id: item_id.clone(),
                target_type: match target_type.as_str() {
                    "human" => MentionTarget::Human,
                    "agent" => MentionTarget::Agent,
                    _ => return None,
                },
                target_id: target_id.clone(),
                status: status.clone(),
                addressed_by: addressed_by.clone(),
            }),
            Fired::TransitionApplied { transition } => Some(Announcement::TransitionApplied {
                transition: transition.clone(),
            }),
            Fired::ItemAttachmentsAdded {
                item_id,
                attachments,
            } => Some(Announcement::ItemAttachmentsChanged {
                item_id: item_id.clone(),
                added: attachments
                    .iter()
                    .filter_map(|file| file.get("id")?.as_str().map(str::to_owned))
                    .collect(),
                removed: Vec::new(),
            }),
            Fired::ItemAttachmentRemoved { attachment } => {
                Some(Announcement::ItemAttachmentsChanged {
                    item_id: attachment.get("itemId")?.as_str()?.to_owned(),
                    added: Vec::new(),
                    removed: vec![attachment_fields(attachment)],
                })
            }
        }
    }
}

/// Where the store's announcements go: in production the core's [`Bus`].
pub trait Announce {
    /// `eventsHeld(db)`.
    fn held(&self) -> bool;
    /// `withEventsHeld(db, work)`: `work` runs once, with every announcement dropped.
    fn hold(&self, work: &mut dyn FnMut());
    /// One announcement of a write that has committed, while nothing holds them.
    fn fired(&self, fired: &Fired);
}

impl Announce for Bus {
    fn held(&self) -> bool {
        Bus::held(self)
    }

    fn hold(&self, work: &mut dyn FnMut()) {
        Bus::hold(self, work);
    }

    /// Announced in the link's vocabulary: relayed to Node while Node holds the listeners, then
    /// told to the core's subscribers.
    fn fired(&self, fired: &Fired) {
        if let Some(announcement) = fired.announcement() {
            self.announce(&announcement);
        }
    }
}

/// An [`Announce`] that keeps what it is told, for a test: each announcement whole, and as the
/// link's effect.
#[derive(Default)]
pub struct Recorder {
    held: Cell<u32>,
    fired: RefCell<Vec<Fired>>,
}

impl Recorder {
    /// What was announced since the last time, oldest first; and forgets it.
    pub fn take(&self) -> Vec<Fired> {
        std::mem::take(&mut self.fired.borrow_mut())
    }
}

impl Announce for Recorder {
    fn held(&self) -> bool {
        self.held.get() > 0
    }

    fn hold(&self, work: &mut dyn FnMut()) {
        struct Release<'a>(&'a Cell<u32>);
        impl Drop for Release<'_> {
            fn drop(&mut self) {
                self.0.set(self.0.get().saturating_sub(1));
            }
        }
        self.held.set(self.held.get().saturating_add(1));
        let _release = Release(&self.held);
        work();
    }

    fn fired(&self, fired: &Fired) {
        self.fired.borrow_mut().push(fired.clone());
    }
}
