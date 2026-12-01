//! Codex's app-server client (`providers/codexAppServer.ts`, `providers/codexClient.ts`),
//! ported: the TypeScript Codex adapter drives it across the link (`rustCodexClient`), as the
//! Claude adapter drove `eo-claude-bridge` before its own port (rust/CORE.md, W6).

pub mod app_server;
pub mod client;
pub mod translate;

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, PoisonError};

use claude_agent_sdk_rs::CancellationToken;
use serde_json::{Map, Value, json};
use tokio::sync::watch;

use self::client::{Client, Live, TurnSpec};
use crate::link::Link;

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One `runStreamed` turn: built when Node asks for it, run at its first read.
pub struct CodexTurn {
    id: String,
    client: Arc<Client>,
    live: Arc<Live>,
    aborted: watch::Sender<bool>,
    stop: watch::Sender<bool>,
    finish: CancellationToken,
    started: AtomicBool,
    ended: Arc<AtomicBool>,
    spec: Mutex<Option<TurnSpec>>,
    link: Arc<Link>,
}

impl CodexTurn {
    pub fn new(id: &str, client: Arc<Client>, spec: TurnSpec, link: Arc<Link>) -> Arc<Self> {
        Arc::new(Self {
            id: id.into(),
            client,
            live: Arc::new(Live::default()),
            aborted: watch::Sender::new(false),
            stop: watch::Sender::new(false),
            finish: CancellationToken::new(),
            started: AtomicBool::new(false),
            ended: Arc::new(AtomicBool::new(false)),
            spec: Mutex::new(Some(spec)),
            link,
        })
    }

    /// The first read: the generator starts.
    pub fn read(self: &Arc<Self>) {
        let Some(spec) = lock(&self.spec).take() else {
            return;
        };
        self.started
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let turn = Arc::clone(self);
        tokio::spawn(async move {
            let link = Arc::clone(&turn.link);
            let id = turn.id.clone();
            let emit =
                move |event: Value| link.send(json!({ "t": "event", "turn": id, "event": event }));
            let over_link = Arc::clone(&turn.link);
            let over_id = turn.id.clone();
            let finish = turn.finish.clone();
            let finished = async move {
                over_link.send(json!({ "t": "over", "turn": over_id }));
                finish.cancelled().await;
            };
            let end = turn
                .client
                .run_turn(
                    spec,
                    Arc::clone(&turn.live),
                    turn.aborted.subscribe(),
                    turn.stop.subscribe(),
                    &turn.ended,
                    &emit,
                    finished,
                )
                .await;
            let mut line = json!({ "t": "end", "turn": turn.id });
            if let Some((error, pids)) = end.error {
                line["error"] = error.to_json(&pids);
            }
            turn.link.send(line);
        });
    }

    pub fn finish(&self) {
        self.finish.cancel();
    }

    /// `events.return()`: a turn never read is over at once (`unread`); one being read stops.
    pub fn stop(&self) {
        self.stop.send_replace(true);
        self.finish.cancel();
        if !self.started.load(std::sync::atomic::Ordering::SeqCst) {
            lock(&self.spec).take();
            self.client.turn_over(&self.ended);
            self.link.send(json!({ "t": "end", "turn": self.id }));
        }
    }

    /// The turn's signal: a turn never read is over at once (`unread`).
    pub fn abort(&self) {
        self.aborted.send_replace(true);
        if !self.started.load(std::sync::atomic::Ordering::SeqCst) {
            self.client.turn_over(&self.ended);
        }
    }

    pub fn live(&self) -> Arc<Live> {
        Arc::clone(&self.live)
    }

    pub fn aborted(&self) -> watch::Receiver<bool> {
        self.aborted.subscribe()
    }
}

/// A turn's spec, read off Node's line.
pub fn spec_of(line: &Value) -> TurnSpec {
    TurnSpec {
        resume_id: line
            .get("resumeId")
            .and_then(Value::as_str)
            .map(str::to_string),
        thread: line
            .get("thread")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_else(Map::new),
        input: line
            .get("input")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        output_schema: line.get("outputSchema").filter(|s| !s.is_null()).cloned(),
        warm_key: line
            .get("warmKey")
            .and_then(Value::as_str)
            .map(str::to_string),
    }
}
