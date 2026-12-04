//! `ipc/assistDeltas.ts` (rust/W7D.md, S11): an assistant chat's changes as numbered deltas
//! (EO-553). Each `items:changed` naming a chat a view has been served for builds the view
//! `assist:open` would answer with now and sends what differs as `assist:delta`: the messages that
//! are new or read differently, numbered one more than the last delta for that chat, with every
//! message id the view now carries and how many lie beyond them; what a delta has no field for
//! (the chat's key, start, close and settings) is sent as `resync`.
//!
//! What a delta is worked out against is held per chat as a digest per message, in order, and the
//! count before them ([`Snapshot`]), for at most [`ASSIST_DELTA_SNAPSHOTS`] chats; the numbers are
//! kept for every chat ever served, for the life of the process. Serving a view that is newer
//! than the last delta publishes the boundary first ([`AssistDeltas::seq_for_view`]), so every
//! number names one state.
//!
//! The view itself is `conversationView`'s, which the backend still renders, for its own handlers
//! and for the core's (S13b, `channels/conversations.rs`, over `call pack.assist.view`): under
//! `core` the backend's own watcher keeps sending the deltas, since a delta is worked out from the
//! view at the moment of the push it follows, and a view is numbered where it is rendered. What
//! the core adds is `heard` on each push it relays (`bus::Relay::comment_heard`), which the
//! watcher works a delta out as of. This is the state and the arithmetic, held to the TypeScript
//! by `ported.assistant.test.ts`, for the core to take over with the view.

use base64::Engine as _;
use serde_json::{Value, json};
use sha1::{Digest, Sha1};

/// `ASSIST_DELTA_SNAPSHOTS`: how many chats' snapshots are held.
pub const ASSIST_DELTA_SNAPSHOTS: usize = 200;

/// What a delta is worked out against: the view the last one was.
#[derive(Clone, PartialEq)]
struct Snapshot {
    /// Everything a delta carries no field for, as one string.
    head: String,
    /// Each message's digest, by id, in the view's order.
    messages: Vec<(String, String)>,
    earlier: Value,
}

/// `Deltas`: the last delta sent per chat, and the view each chat's last delta was worked out
/// from, most recently used last.
#[derive(Default)]
pub struct AssistDeltas {
    seq: Vec<(String, u64)>,
    snapshots: Vec<(String, Snapshot)>,
}

/// `JSON.stringify(value)` of a value read from JSON: keys in the order they were written.
fn stringify(value: &Value) -> String {
    serde_json::to_string(value).unwrap_or_default()
}

/// `digest(message)`: SHA-1 of the message as JSON, in standard base64.
fn digest(message: &Value) -> String {
    let hash = Sha1::digest(stringify(message).as_bytes());
    base64::engine::general_purpose::STANDARD.encode(hash)
}

fn field(view: &Value, key: &str) -> Value {
    view.get(key).cloned().unwrap_or(Value::Null)
}

/// `headOf(view)`.
fn head_of(view: &Value) -> String {
    let settings = view.get("settings");
    let mut parts = vec![
        field(view, "key"),
        field(view, "startedAt"),
        field(view, "closedAt"),
    ];
    // `JSON.stringify` writes `undefined` in an array as `null`.
    parts.push(settings.cloned().unwrap_or(Value::Null));
    stringify(&Value::Array(parts))
}

fn messages_of(view: &Value) -> &[Value] {
    view.get("messages")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn id_of(message: &Value) -> String {
    match message.get("id") {
        Some(Value::String(id)) => id.clone(),
        Some(other) => stringify(other),
        None => String::new(),
    }
}

/// `snapshotOf(view)`.
fn snapshot_of(view: &Value) -> Snapshot {
    let mut messages: Vec<(String, String)> = Vec::new();
    for message in messages_of(view) {
        let id = id_of(message);
        let hashed = digest(message);
        // A `Map` keeps one entry per id, where it was first set, with the last value.
        match messages.iter_mut().find(|(held, _)| *held == id) {
            Some(entry) => entry.1 = hashed,
            None => messages.push((id, hashed)),
        }
    }
    let earlier = match view.get("earlier") {
        None | Some(Value::Null) => json!(0),
        Some(earlier) => earlier.clone(),
    };
    Snapshot {
        head: head_of(view),
        messages,
        earlier,
    }
}

impl AssistDeltas {
    pub fn new() -> Self {
        Self::default()
    }

    fn last(&self, conversation_id: &str) -> Option<u64> {
        self.seq
            .iter()
            .find(|(id, _)| id == conversation_id)
            .map(|(_, seq)| *seq)
    }

    fn set_seq(&mut self, conversation_id: &str, seq: u64) {
        match self.seq.iter_mut().find(|(id, _)| id == conversation_id) {
            Some(entry) => entry.1 = seq,
            None => self.seq.push((conversation_id.to_owned(), seq)),
        }
    }

    /// `keep(deltas, conversationId, snapshot)`.
    fn keep(&mut self, conversation_id: &str, snapshot: Snapshot) {
        self.snapshots.retain(|(id, _)| id != conversation_id);
        self.snapshots.push((conversation_id.to_owned(), snapshot));
        while self.snapshots.len() > ASSIST_DELTA_SNAPSHOTS {
            self.snapshots.remove(0);
        }
    }

    fn forget(&mut self, conversation_id: &str) {
        self.snapshots.retain(|(id, _)| id != conversation_id);
    }

    /// `assistDeltaSeq(db, view)`: the number of the last delta a view about to be served already
    /// includes, and the boundary delta to publish first (`emitPush("assist:delta", boundary)`)
    /// where the view is newer than the last delta.
    pub fn seq_for_view(&mut self, view: &Value) -> (u64, Option<Value>) {
        let id = view
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        if self.last(&id).is_none() {
            self.set_seq(&id, 0);
            self.keep(&id, snapshot_of(view));
            return (0, None);
        }
        let boundary = self.next_delta(view);
        (self.last(&id).unwrap_or(0), boundary)
    }

    /// `watchesAssistDeltas(db, conversationId)`: whether a chat has been served a numbered view.
    pub fn watches(&self, conversation_id: &str) -> bool {
        self.last(conversation_id).is_some()
    }

    /// `nextAssistDelta(db, view)`: the next delta for a watched chat, given the view it has now,
    /// or `None` when nothing a delta describes has changed; moves the chat on to that view.
    pub fn next_delta(&mut self, view: &Value) -> Option<Value> {
        let id = view
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let last = self.last(&id)?;
        let before = self
            .snapshots
            .iter()
            .find(|(held, _)| *held == id)
            .map(|(_, snapshot)| snapshot.clone());
        let now = snapshot_of(view);
        self.keep(&id, now.clone());
        let mut delta = |messages: Vec<Value>, resync: bool| -> Value {
            self.set_seq(&id, last + 1);
            json!({
                "conversationId": view["id"],
                "seq": last + 1,
                "messages": messages,
                "messageIds": now.messages.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>(),
                "earlier": now.earlier,
                "resync": resync,
            })
        };
        let Some(before) = before else {
            return Some(delta(Vec::new(), true));
        };
        if now.head != before.head {
            return Some(delta(Vec::new(), true));
        }
        let digest_in = |snapshot: &Snapshot, id: &str| {
            snapshot
                .messages
                .iter()
                .find(|(held, _)| held == id)
                .map(|(_, digest)| digest.clone())
        };
        let changed: Vec<Value> = messages_of(view)
            .iter()
            .filter(|message| {
                let id = id_of(message);
                digest_in(&before, &id) != digest_in(&now, &id)
            })
            .cloned()
            .collect();
        let messages = messages_of(view);
        let same_ids = before.messages.len() == now.messages.len()
            && before.messages.iter().enumerate().all(|(index, (id, _))| {
                messages
                    .get(index)
                    .is_some_and(|message| id_of(message) == *id)
            });
        if changed.is_empty() && same_ids && before.earlier == now.earlier {
            return None;
        }
        Some(delta(changed, false))
    }

    /// `watchAssistDeltas`' answer to an `items:changed` naming a chat: the delta to send, if
    /// any. `view` is the view `assist:open` would answer with now (`None`: not an assistant chat
    /// any more; `Err`: it could not be worked out, which is still a change the window has to
    /// hear about, as a `resync` with the chat's snapshot let go).
    pub fn items_changed(
        &mut self,
        item_id: &str,
        view: Result<Option<Value>, String>,
    ) -> Option<Value> {
        if !self.watches(item_id) {
            return None;
        }
        match view {
            Err(error) => {
                eprintln!("[eo] could not work out an assistant chat's delta: {error}");
                let seq = self.last(item_id).unwrap_or(0) + 1;
                self.set_seq(item_id, seq);
                self.forget(item_id);
                Some(json!({
                    "conversationId": item_id,
                    "seq": seq,
                    "messages": [],
                    "messageIds": [],
                    "earlier": 0,
                    "resync": true,
                }))
            }
            Ok(None) => None,
            Ok(Some(view)) => self.next_delta(&view),
        }
    }
}
