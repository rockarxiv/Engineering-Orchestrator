//! `suggestedReplies.ts`: the suggested next message of an assistant chat (EO-809), read off the
//! turn that asked for one, after its `result`, beside the run's ending rather than inside it.
//!
//! The provider stays outside: the TypeScript wrapped an `AgentProvider` so that every turn it
//! opened went through here, and the Rust supervisor (S5) does the same with what [`open`]
//! answers — the signal to open the turn with, and the [`Asked`] that tags its stream. A turn's
//! stream is anything that is a [`TurnStream`]; the run reads it through [`Reading`] until its
//! `result`, then hands the rest of it here ([`Reading::after_result`]).
//!
//! One departure, by construction: once handed on, the stream is this module's alone, and the
//! run's [`Reading::next`] answers that it is over. The TypeScript's run could still have pulled
//! from the shared iterator; its only caller never did.
//!
//! [`open`]: SuggestedReplies::open

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;

use serde_json::{Value, json};

use super::side_call_slots::{AbortController, AbortSignal};
use crate::core::timers::Timers;

/// How long a turn's stream is read past its `result` for a suggested reply.
pub const SUGGESTION_WAIT_MS: u64 = 60_000;
/// How many of the latest suggestions `made` remembers.
pub const MADE_REMEMBERED: usize = 1_000;

/// A future of the core's, on its `LocalSet`.
pub type LocalFuture<T> = Pin<Box<dyn Future<Output = T>>>;

/// A turn's stream of `AgentEvent`s, as JSON.
pub trait TurnStream {
    /// The next event; `None` when the stream is done; `Err` when the backend failed.
    fn next(&mut self) -> LocalFuture<Option<Result<Value, String>>>;
    /// `iterator.return()`: lets go of the stream, which ends the turn's process.
    fn finish(&mut self) -> LocalFuture<()>;
}

struct AskedInner {
    conversation_id: String,
    run_id: String,
    controller: AbortController,
}

/// A turn that asked for a suggestion.
#[derive(Clone)]
pub struct Asked(Rc<AskedInner>);

impl Asked {
    fn same(&self, other: &Asked) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

/// What [`SuggestedReplies::open`] answers: the signal to open the turn with (`None`: the
/// caller's own, unchanged), and the tag of a turn that asked for a suggestion.
pub struct Opened {
    pub signal: Option<AbortSignal>,
    pub asked: Option<Asked>,
}

struct Inner {
    on_suggestion: Box<dyn Fn(Value)>,
    wait_ms: u64,
    timers: Arc<dyn Timers>,
    /// What is being read for each chat, once its turn's `result` is in.
    readers: RefCell<HashMap<String, Asked>>,
    /// The suggestions passed on, oldest first: (run, chat).
    made: RefCell<VecDeque<(String, String)>>,
}

impl Inner {
    fn drop_chat(&self, conversation_id: &str) {
        let reader = self.readers.borrow_mut().remove(conversation_id);
        if let Some(reader) = reader {
            reader.0.controller.abort();
        }
    }

    fn is_reader(&self, reader: &Asked) -> bool {
        self.readers
            .borrow()
            .get(&reader.0.conversation_id)
            .is_some_and(|current| current.same(reader))
    }
}

/// `createSuggestedReplies({ onSuggestion, waitMs })`.
#[derive(Clone)]
pub struct SuggestedReplies {
    inner: Rc<Inner>,
}

/// The stream as the run reads it.
pub struct Reading {
    stream: Option<Box<dyn TurnStream>>,
    turn: Option<Asked>,
    replies: Rc<Inner>,
    handed: bool,
}

impl Reading {
    /// The next event, as the run reads it.
    pub async fn next(&mut self) -> Option<Result<Value, String>> {
        match &mut self.stream {
            Some(stream) => stream.next().await,
            None => None,
        }
    }

    /// The run lets go of its end: ends the stream, unless it was handed on.
    pub async fn let_go(&mut self) {
        if self.handed {
            return;
        }
        if let Some(stream) = &mut self.stream {
            stream.finish().await;
        }
    }

    /// The turn's `result` has been read: the rest of a turn that asked for a suggestion is read
    /// here. Nothing for one that asked for none.
    pub fn after_result(&mut self) {
        if self.handed {
            return;
        }
        let Some(turn) = self.turn.clone() else {
            return;
        };
        let Some(stream) = self.stream.take() else {
            return;
        };
        self.handed = true;
        self.replies.drop_chat(&turn.0.conversation_id);
        self.replies
            .readers
            .borrow_mut()
            .insert(turn.0.conversation_id.clone(), turn.clone());
        tokio::task::spawn_local(read(Rc::clone(&self.replies), stream, turn));
    }
}

fn trimmed(text: &str) -> &str {
    text.trim_matches(eo_js::is_js_whitespace)
}

async fn read(replies: Rc<Inner>, mut stream: Box<dyn TurnStream>, reader: Asked) {
    let stopped = reader.0.controller.signal().aborted_future();
    tokio::pin!(stopped);
    let timer = replies.timers.sleep(replies.wait_ms);
    tokio::pin!(timer);
    loop {
        let step = tokio::select! {
            biased;
            () = &mut stopped => break,
            () = &mut timer => {
                reader.0.controller.abort();
                break;
            }
            step = stream.next() => step,
        };
        let event = match step {
            None | Some(Err(_)) => break,
            Some(Ok(event)) => event,
        };
        if event.get("type").and_then(Value::as_str) != Some("prompt_suggestion") {
            continue;
        }
        let text = trimmed(
            event
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or_default(),
        );
        if !text.is_empty() && replies.is_reader(&reader) && !reader.0.controller.signal().aborted()
        {
            {
                let mut made = replies.made.borrow_mut();
                made.retain(|(run, _)| run != &reader.0.run_id);
                made.push_back((reader.0.run_id.clone(), reader.0.conversation_id.clone()));
                if made.len() > MADE_REMEMBERED {
                    made.pop_front();
                }
            }
            (replies.on_suggestion)(json!({
                "conversationId": reader.0.conversation_id,
                "runId": reader.0.run_id,
                "text": text,
            }));
        }
        break;
    }
    if replies.is_reader(&reader) {
        replies
            .readers
            .borrow_mut()
            .remove(&reader.0.conversation_id);
    }
    // Let go of the stream, which ends the turn's process; not waited for by anything.
    let finishing = stream.finish();
    tokio::task::spawn_local(async move {
        finishing.await;
        drop(stream);
    });
}

impl SuggestedReplies {
    pub fn new(
        on_suggestion: impl Fn(Value) + 'static,
        wait_ms: Option<u64>,
        timers: Arc<dyn Timers>,
    ) -> Self {
        Self {
            inner: Rc::new(Inner {
                on_suggestion: Box::new(on_suggestion),
                wait_ms: wait_ms.unwrap_or(SUGGESTION_WAIT_MS),
                timers,
                readers: RefCell::new(HashMap::new()),
                made: RefCell::new(VecDeque::new()),
            }),
        }
    }

    /// A chat's turn is being opened (`wrap`'s `start` and `resume`): whatever the chat's last
    /// turn is still making is stopped, and a turn asking for a suggestion gets a signal of its
    /// own beside the run's (`signal`).
    pub fn open(
        &self,
        conversation_id: &str,
        run_id: &str,
        suggest: bool,
        signal: Option<&AbortSignal>,
    ) -> Opened {
        self.inner.drop_chat(conversation_id);
        if !suggest {
            return Opened {
                signal: None,
                asked: None,
            };
        }
        let controller = AbortController::new();
        let turn_signal = match signal {
            Some(signal) => AbortSignal::any(&[signal.clone(), controller.signal()]),
            None => controller.signal(),
        };
        Opened {
            signal: Some(turn_signal),
            asked: Some(Asked(Rc::new(AskedInner {
                conversation_id: conversation_id.to_owned(),
                run_id: run_id.to_owned(),
                controller,
            }))),
        }
    }

    /// The stream as the run reads it; `asked` is what [`Self::open`] tagged the turn with.
    pub fn reading(&self, stream: Box<dyn TurnStream>, asked: Option<Asked>) -> Reading {
        Reading {
            stream: Some(stream),
            turn: asked,
            replies: Rc::clone(&self.inner),
            handed: false,
        }
    }

    /// Stops reading for a chat's suggestion, and drops one that comes later.
    pub fn drop_chat(&self, conversation_id: &str) {
        self.inner.drop_chat(conversation_id);
    }

    /// Whether a suggestion was passed on for this chat after this run's turn (EO-895).
    pub fn made(&self, conversation_id: &str, run_id: &str) -> bool {
        self.inner
            .made
            .borrow()
            .iter()
            .any(|(run, chat)| run == run_id && chat == conversation_id)
    }
}
