//! A JavaScript async generator, as the Codex adapter's turns are built from them: its body runs
//! only while its reader is waiting for its next value, a `yield` hands one value over and waits
//! for the next `next()`, and `return()` makes the waiting `yield` the end — its `finally` runs
//! and `return()` waits for it, throwing what the `finally` threw.
//!
//! The TypeScript adapter (`providers/codex.ts`) is a chain of these, and what each link does
//! between two values — open a hook, start an app-server, shut one down, sample a thread — it
//! does only when the reader asks past the value before. The host keeps that: a link here is a
//! task that runs between a demand and the value that answers it.

use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};

use serde_json::Value;
use tokio::sync::{mpsc, oneshot};

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What a generator threw, in the shape Node turns back into the TypeScript's error
/// (`errorOf` in `rustProvider.ts`): `{ kind: "error", name?, message }`, `{ kind:
/// "thread_not_found", … }` or `{ kind: "turn_not_ended", … }`.
pub type Thrown = Value;

/// One step: a value, the generator's end (`None`), or what it threw.
pub type Step = Option<Result<Value, Thrown>>;

type Demand = oneshot::Sender<Step>;

/// The generator's side: what its body yields through.
pub struct Co {
    demands: mpsc::UnboundedReceiver<Demand>,
    current: Arc<Mutex<Option<Demand>>>,
}

impl Co {
    /// Waits for the reader's first `next()`: false when it let go before asking, and the body
    /// must not run at all, as a generator returned before its first `next()` never runs.
    pub async fn begin(&mut self) -> bool {
        match self.demands.recv().await {
            Some(demand) => {
                *lock(&self.current) = Some(demand);
                true
            }
            None => false,
        }
    }

    /// `yield value`: false when the reader let go (`return()`), and the body must run its
    /// `finally` and end.
    pub async fn give(&mut self, value: Value) -> bool {
        if let Some(demand) = lock(&self.current).take() {
            let _ = demand.send(Some(Ok(value)));
        }
        match self.demands.recv().await {
            Some(demand) => {
                *lock(&self.current) = Some(demand);
                true
            }
            None => false,
        }
    }

    /// `yield* values`: false as soon as one is not wanted.
    pub async fn give_all(&mut self, values: Vec<Value>) -> bool {
        for value in values {
            if !self.give(value).await {
                return false;
            }
        }
        true
    }
}

/// The reader's side.
pub struct Gen {
    demands: Mutex<Option<mpsc::UnboundedSender<Demand>>>,
    task: Mutex<Option<tokio::task::JoinHandle<Result<(), Thrown>>>>,
    finished: std::sync::atomic::AtomicBool,
}

impl Gen {
    /// A generator whose body is `body`: nothing in it runs until the first `next()`, which
    /// it waits for with `Co::begin`.
    pub fn new<F, Fut>(body: F) -> Arc<Self>
    where
        F: FnOnce(Co) -> Fut + Send + 'static,
        Fut: Future<Output = Result<(), Thrown>> + Send + 'static,
    {
        let (tx, rx) = mpsc::unbounded_channel();
        let current: Arc<Mutex<Option<Demand>>> = Arc::default();
        let co = Co {
            demands: rx,
            current: Arc::clone(&current),
        };
        let task = tokio::spawn(async move {
            let outcome = body(co).await;
            // The `next()` waiting when the body ended is told how: done, or what it threw.
            if let Some(demand) = lock(&current).take() {
                let _ = demand.send(match &outcome {
                    Ok(()) => None,
                    Err(thrown) => Some(Err(thrown.clone())),
                });
                return Ok(());
            }
            outcome
        });
        Arc::new(Self {
            demands: Mutex::new(Some(tx)),
            task: Mutex::new(Some(task)),
            finished: std::sync::atomic::AtomicBool::new(false),
        })
    }

    /// `next()`.
    pub async fn next(&self) -> Step {
        if self.finished.load(std::sync::atomic::Ordering::SeqCst) {
            return None;
        }
        let (tx, rx) = oneshot::channel();
        let sent = lock(&self.demands)
            .as_ref()
            .is_some_and(|demands| demands.send(tx).is_ok());
        if !sent {
            return None;
        }
        match rx.await {
            Ok(Some(Ok(value))) => Some(Ok(value)),
            Ok(step) => {
                self.finished
                    .store(true, std::sync::atomic::Ordering::SeqCst);
                step
            }
            // The body went without answering: it is over.
            Err(_) => {
                self.finished
                    .store(true, std::sync::atomic::Ordering::SeqCst);
                None
            }
        }
    }

    /// `return()`: the body's waiting `yield` ends it, and this waits for its `finally`; what
    /// that threw is thrown here.
    pub async fn finish(&self) -> Result<(), Thrown> {
        lock(&self.demands).take();
        self.finished
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let task = lock(&self.task).take();
        match task {
            Some(task) => task.await.unwrap_or(Ok(())),
            None => Ok(()),
        }
    }
}

/// `{ kind: "error", message }`, and the class the TypeScript threw where it was not `Error`.
pub fn thrown(message: impl Into<String>) -> Thrown {
    serde_json::json!({ "kind": "error", "message": message.into() })
}

/// The message of what was thrown, as `error.message` reads it.
pub fn message_of(thrown: &Thrown) -> String {
    match thrown.get("kind").and_then(Value::as_str) {
        Some("thread_not_found") => format!(
            "The \"{}\" backend has no conversation with session id \"{}\".",
            thrown.get("provider").and_then(Value::as_str).unwrap_or(""),
            thrown.get("threadId").and_then(Value::as_str).unwrap_or("")
        ),
        Some("turn_not_ended") => {
            let pids: Vec<String> = thrown
                .get("pids")
                .and_then(Value::as_array)
                .map(|p| p.iter().map(ToString::to_string).collect())
                .unwrap_or_default();
            let who = if pids.is_empty() {
                String::new()
            } else {
                format!(" (pid {})", pids.join(", "))
            };
            format!("The \"codex\" turn EO stopped reading did not exit{who}, even after SIGKILL.")
        }
        _ => thrown
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[tokio::test]
    async fn runs_only_between_demands_and_finishes_on_return() {
        let ran = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&ran);
        let cleaned = Arc::new(AtomicUsize::new(0));
        let cleanup = Arc::clone(&cleaned);
        let generator = Gen::new(move |mut co| async move {
            if !co.begin().await {
                return Ok(());
            }
            for n in 0..3 {
                counted.fetch_add(1, Ordering::SeqCst);
                if !co.give(json!(n)).await {
                    cleanup.fetch_add(1, Ordering::SeqCst);
                    return Err(thrown("from finally"));
                }
            }
            Ok(())
        });
        tokio::task::yield_now().await;
        assert_eq!(ran.load(Ordering::SeqCst), 0);
        assert_eq!(generator.next().await, Some(Ok(json!(0))));
        tokio::task::yield_now().await;
        assert_eq!(ran.load(Ordering::SeqCst), 1);
        assert_eq!(
            generator.finish().await,
            Err(json!({ "kind": "error", "message": "from finally" }))
        );
        assert_eq!(cleaned.load(Ordering::SeqCst), 1);
        assert_eq!(generator.next().await, None);
    }

    #[tokio::test]
    async fn a_throw_answers_the_waiting_next() {
        let generator = Gen::new(|mut co| async move {
            if !co.begin().await {
                return Ok(());
            }
            co.give(json!("a")).await;
            Err(thrown("boom"))
        });
        assert_eq!(generator.next().await, Some(Ok(json!("a"))));
        assert_eq!(
            generator.next().await,
            Some(Err(json!({ "kind": "error", "message": "boom" })))
        );
        assert_eq!(generator.next().await, None);
        assert_eq!(generator.finish().await, Ok(()));
    }

    #[tokio::test]
    async fn returned_before_reading_never_runs() {
        let ran = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&ran);
        let generator = Gen::new(move |mut co| async move {
            if !co.begin().await {
                return Ok(());
            }
            counted.fetch_add(1, Ordering::SeqCst);
            Ok(())
        });
        assert_eq!(generator.finish().await, Ok(()));
        assert_eq!(ran.load(Ordering::SeqCst), 0);
    }
}
