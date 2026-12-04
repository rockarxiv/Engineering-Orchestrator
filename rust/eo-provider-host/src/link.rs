//! The host's half of PROTOCOL.md: lines out, in the order they were sent, and the requests the
//! host makes of Node (`ask`), each answered once.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use tokio::sync::{mpsc, oneshot};

type Waiter = oneshot::Sender<Result<Value, String>>;

pub struct Link {
    out: mpsc::UnboundedSender<String>,
    next: AtomicU64,
    waiting: Mutex<HashMap<u64, Waiter>>,
}

impl Link {
    /// A link writing to the host's stdout.
    pub fn stdout() -> Arc<Self> {
        let (tx, mut rx) = mpsc::unbounded_channel::<String>();
        tokio::spawn(async move {
            let mut stdout = tokio::io::stdout();
            while let Some(mut line) = rx.recv().await {
                line.push('\n');
                if stdout.write_all(line.as_bytes()).await.is_err() {
                    continue;
                }
                let _ = stdout.flush().await;
            }
        });
        Self::over(tx)
    }

    /// A link writing to `out`, for a test.
    pub fn over(out: mpsc::UnboundedSender<String>) -> Arc<Self> {
        Arc::new(Self {
            out,
            next: AtomicU64::new(1),
            waiting: Mutex::new(HashMap::new()),
        })
    }

    pub fn send(&self, line: Value) {
        crate::quiet::wrote();
        let _ = self.out.send(line.to_string());
    }

    /// A line the harness's own question is answered with, which is not counted as work.
    pub fn send_uncounted(&self, line: Value) {
        let _ = self.out.send(line.to_string());
    }

    fn waiting(&self) -> std::sync::MutexGuard<'_, HashMap<u64, Waiter>> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Asks Node `question` and waits for its answer: `Err` is what Node threw.
    pub async fn ask(&self, question: &str, args: Value) -> Result<Value, String> {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        self.waiting().insert(id, tx);
        self.send(json!({ "t": "ask", "id": id, "q": question, "args": args }));
        rx.await
            .unwrap_or_else(|_| Err("Node stopped answering the provider host".to_string()))
    }

    /// Node's `answer` to an `ask`.
    pub fn answered(&self, id: u64, outcome: Result<Value, String>) {
        if let Some(waiter) = self.waiting().remove(&id) {
            let _ = waiter.send(outcome);
        }
    }

    /// Every question still waiting is let go: Node has gone.
    pub fn abandon(&self) {
        self.waiting().clear();
    }

    /// The answer to one of Node's requests.
    pub fn reply(&self, id: &Value, outcome: Result<Value, String>) {
        self.send(match outcome {
            Ok(value) => json!({ "t": "reply", "id": id, "value": value }),
            Err(error) => json!({ "t": "reply", "id": id, "error": error }),
        });
    }

    /// `console.warn`, as the TypeScript said it: on the host's stderr, which is Node's.
    pub fn warn(&self, message: &str) {
        eprintln!("{message}");
    }
}
