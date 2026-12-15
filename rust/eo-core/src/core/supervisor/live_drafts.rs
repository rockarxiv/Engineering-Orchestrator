//! `liveDrafts.ts`: what an agent is writing right now, block by block, before it is stored — the
//! pieces pushed to a watching window about once a frame (`runs:delta`, coalesced over 16 ms),
//! and a snapshot for a window that opens mid-sentence. In memory only, per process.
//!
//! Offsets are what the renderer counts in, UTF-16 code units, as `text.length` and
//! `text.slice(offset)` count them. The coalescing timer is the core's ([`Timers`]),
//! `spawn_local`ed, so the drafts are written inside the core's `LocalSet`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use serde_json::{Value, json};

use crate::core::timers::Timers;

/// About one frame (`COALESCE_MS`).
pub const COALESCE_MS: u64 = 16;
/// Drafts a run keeps (`KEPT_DRAFTS`).
pub const KEPT_DRAFTS: usize = 8;

/// Where coalesced pieces go: one `runs:delta` payload.
pub type DeltaListener = Rc<dyn Fn(Value)>;

struct Draft {
    id: u64,
    stream: String,
    text: String,
    /// `text.length`: UTF-16 code units.
    units: usize,
    /// The `seq` of the event that finished this block, once one has.
    settled_at: Option<f64>,
}

type Shared = Rc<RefCell<Draft>>;

struct Pending {
    item_id: String,
    draft: Shared,
    /// Where in the draft's text the unsent piece starts, in code units and in bytes.
    offset_units: usize,
    offset_bytes: usize,
    timer: tokio::task::AbortHandle,
}

#[derive(Default)]
struct State {
    drafts: HashMap<String, Vec<Shared>>,
    pending: HashMap<String, Pending>,
    counters: HashMap<String, u64>,
}

struct Inner {
    coalesce_ms: u64,
    timers: Arc<dyn Timers>,
    state: RefCell<State>,
    listener: RefCell<Option<DeltaListener>>,
}

/// `createLiveDrafts({ coalesceMs })`.
#[derive(Clone)]
pub struct LiveDrafts {
    inner: Rc<Inner>,
}

fn flush(inner: &Rc<Inner>, run_id: &str) {
    let Some(unsent) = inner.state.borrow_mut().pending.remove(run_id) else {
        return;
    };
    unsent.timer.abort();
    let (id, stream, text) = {
        let draft = unsent.draft.borrow();
        (
            draft.id,
            draft.stream.clone(),
            draft.text[unsent.offset_bytes..].to_owned(),
        )
    };
    if text.is_empty() {
        return;
    }
    let listener = inner.listener.borrow().clone();
    if let Some(listener) = listener {
        listener(json!({
            "runId": run_id,
            "itemId": unsent.item_id,
            "draft": { "id": id, "stream": stream },
            "offset": unsent.offset_units,
            "text": text,
        }));
    }
}

impl LiveDrafts {
    pub fn new(coalesce_ms: Option<u64>, timers: Arc<dyn Timers>) -> Self {
        Self {
            inner: Rc::new(Inner {
                coalesce_ms: coalesce_ms.unwrap_or(COALESCE_MS),
                timers,
                state: RefCell::new(State::default()),
                listener: RefCell::new(None),
            }),
        }
    }

    /// More of the block a run is writing; a new draft when the stream changed or the last one
    /// settled.
    pub fn append(&self, run_id: &str, item_id: &str, stream: &str, text: &str) {
        if text.is_empty() {
            return;
        }
        let open = {
            let state = self.inner.state.borrow();
            state
                .drafts
                .get(run_id)
                .and_then(|list| list.last())
                .cloned()
        };
        let open = match open {
            Some(open) if open.borrow().settled_at.is_none() && open.borrow().stream == stream => {
                open
            }
            _ => {
                // A new block: whatever was waiting to be sent belongs to the old one and goes
                // first.
                flush(&self.inner, run_id);
                let mut state = self.inner.state.borrow_mut();
                let id = state.counters.get(run_id).copied().unwrap_or(0) + 1;
                state.counters.insert(run_id.to_owned(), id);
                let draft = Rc::new(RefCell::new(Draft {
                    id,
                    stream: stream.to_owned(),
                    text: String::new(),
                    units: 0,
                    settled_at: None,
                }));
                let list = state.drafts.entry(run_id.to_owned()).or_default();
                list.push(Rc::clone(&draft));
                if list.len() > KEPT_DRAFTS {
                    let over = list.len() - KEPT_DRAFTS;
                    list.drain(..over);
                }
                draft
            }
        };
        let (offset_units, offset_bytes) = {
            let mut draft = open.borrow_mut();
            let at = (draft.units, draft.text.len());
            draft.text.push_str(text);
            draft.units += text.encode_utf16().count();
            at
        };
        if self.inner.state.borrow().pending.contains_key(run_id) {
            return;
        }
        let sleep = self.inner.timers.sleep(self.inner.coalesce_ms);
        let timed = Rc::downgrade(&self.inner);
        let run = run_id.to_owned();
        let timer = tokio::task::spawn_local(async move {
            sleep.await;
            if let Some(inner) = timed.upgrade() {
                flush(&inner, &run);
            }
        });
        self.inner.state.borrow_mut().pending.insert(
            run_id.to_owned(),
            Pending {
                item_id: item_id.to_owned(),
                draft: open,
                offset_units,
                offset_bytes,
                timer: timer.abort_handle(),
            },
        );
    }

    /// A block has finished and its event was stored as `seq`: the oldest open draft on that
    /// stream, or every open one when `stream` is `None`.
    pub fn settle(&self, run_id: &str, seq: f64, stream: Option<&str>) {
        let open: Vec<Shared> = {
            let state = self.inner.state.borrow();
            state
                .drafts
                .get(run_id)
                .map(|list| {
                    list.iter()
                        .filter(|draft| {
                            let draft = draft.borrow();
                            draft.settled_at.is_none()
                                && stream.is_none_or(|stream| draft.stream == stream)
                        })
                        .cloned()
                        .collect()
                })
                .unwrap_or_default()
        };
        if open.is_empty() {
            return;
        }
        flush(&self.inner, run_id);
        let settling = if stream.is_none() {
            &open[..]
        } else {
            &open[..1]
        };
        for draft in settling {
            draft.borrow_mut().settled_at = Some(seq);
        }
    }

    /// The turn has ended: a block it left unfinished is dropped; drafts waiting for their row
    /// stay.
    pub fn end_turn(&self, run_id: &str) {
        if !self.inner.state.borrow().drafts.contains_key(run_id) {
            return;
        }
        flush(&self.inner, run_id);
        let mut state = self.inner.state.borrow_mut();
        if let Some(list) = state.drafts.get_mut(run_id) {
            list.retain(|draft| draft.borrow().settled_at.is_some());
        }
    }

    /// The drafts a view of the run should draw, given the highest `seq` stored for it:
    /// `[{ id, stream, text }]`.
    pub fn snapshot(&self, run_id: &str, stored_through: f64) -> Value {
        let mut state = self.inner.state.borrow_mut();
        let Some(list) = state.drafts.get_mut(run_id) else {
            return json!([]);
        };
        list.retain(|draft| {
            draft
                .borrow()
                .settled_at
                .is_none_or(|settled| settled > stored_through)
        });
        Value::Array(
            list.iter()
                .map(|draft| {
                    let draft = draft.borrow();
                    json!({ "id": draft.id, "stream": draft.stream, "text": draft.text })
                })
                .collect(),
        )
    }

    /// The id of the newest draft the run has opened, 0 for none.
    pub fn last_id(&self, run_id: &str) -> u64 {
        self.inner
            .state
            .borrow()
            .counters
            .get(run_id)
            .copied()
            .unwrap_or(0)
    }

    /// The run has ended.
    pub fn clear(&self, run_id: &str) {
        flush(&self.inner, run_id);
        let mut state = self.inner.state.borrow_mut();
        state.drafts.remove(run_id);
        state.counters.remove(run_id);
    }

    /// Where coalesced pieces go. One listener.
    pub fn on_delta(&self, listener: Option<DeltaListener>) {
        *self.inner.listener.borrow_mut() = listener;
    }
}
