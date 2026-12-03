//! `createDemoProvider` (`providers/demo.ts`, KAN-34) under the core (F2): what an agent on the
//! `fake` provider runs on, and what every agent runs on for a preview (EO-313, `runsOn`).
//!
//! The TypeScript is a scripted provider (`createScriptedProvider`) over one fake provider per
//! route (`createFakeProvider`): the route is chosen from the assembled context, and the route's
//! script is a pause of `demoProviderDelayMs` (when it is set), then the route's result or its
//! refusal. Which route a context takes, and what each answers, are the backend's
//! (`demoScriptFor`, asked over the link's `call pack.demo.script`): the answers name the
//! developer pack's item types, which the core does not. What runs here is the provider around
//! them, as the TypeScript runs it: the thread ids (`r<route>:fake-thread-<n>`, one counter per
//! route), where each thread has got to (`nextIndexByThread`), and resume and fork from there.
//! The turn is run in this process ([`HostTurn::local`]): no line reaches the provider host.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use serde_json::{Value, json};

use super::client::{
    ForkResult, HostTurn, LocalRun, LocalSink, ProviderHostClient, TurnOptions, opened_fork,
};
use super::seams::LocalFuture;
use crate::core::supervisor::side_call_slots::AbortSignal;

/// What the demo is asked of the backend, and how it waits.
pub trait DemoScripts {
    /// `demoScriptFor(context)`: `{ index, result, throwMessage }`, the route a context takes
    /// (`-1` for the refusal every other context gets) and what it answers.
    fn script(&self, context: &str) -> LocalFuture<Result<Value, String>>;
    /// A pause on the core's timers.
    fn sleep(&self, ms: u64) -> LocalFuture<()>;
}

/// One route's fake provider: its script, its thread counter and where each thread has got to.
struct Route {
    script: Value,
    threads: u64,
    next: HashMap<String, usize>,
}

#[derive(Default)]
struct State {
    routes: HashMap<i64, Route>,
    /// `routeByThreadId`.
    route_of: HashMap<String, i64>,
}

/// `createDemoProvider({ delayMs })`.
pub struct DemoProvider {
    client: ProviderHostClient,
    runner: Runner,
}

/// What a demo turn runs with: the scripts, the pause and the routes' state.
#[derive(Clone)]
struct Runner {
    scripts: Rc<dyn DemoScripts>,
    /// The script's one step: `{ sleepMs: delayMs }`, where `delayMs` is set and not zero.
    pause_ms: Option<u64>,
    state: Rc<RefCell<State>>,
}

/// `new DOMException("Aborted", "AbortError")`, in the host's `end` shape.
fn aborted() -> Value {
    json!({ "name": "AbortError", "message": "Aborted" })
}

impl Runner {
    /// A new thread on route `index`: its own id and the one the supervisor is told.
    fn open_thread(&self, index: i64, script: Option<Value>, from: usize) -> (String, String) {
        let mut state = self.state.borrow_mut();
        let route = state.routes.entry(index).or_insert_with(|| Route {
            script: script.unwrap_or(Value::Null),
            threads: 0,
            next: HashMap::new(),
        });
        route.threads += 1;
        let inner = format!("fake-thread-{}", route.threads);
        route.next.insert(inner.clone(), from);
        let outer = format!("r{index}:{inner}");
        state.route_of.insert(outer.clone(), index);
        (inner, outer)
    }

    fn next_of(&self, index: i64, inner: &str) -> Option<usize> {
        self.state
            .borrow()
            .routes
            .get(&index)
            .and_then(|route| route.next.get(inner).copied())
    }

    /// `runFrom(threadId, startIndex, signal)`: the steps left, then the refusal or the result.
    async fn run_from(
        self,
        index: i64,
        thread: String,
        from: usize,
        signal: Option<AbortSignal>,
        sink: LocalSink,
    ) {
        let steps = usize::from(self.pause_ms.is_some());
        for step in from..steps {
            if signal.as_ref().is_some_and(AbortSignal::aborted) {
                sink.end(Some(aborted()));
                return;
            }
            if let Some(ms) = self.pause_ms {
                let slept = self.scripts.sleep(ms);
                match &signal {
                    Some(signal) => {
                        let stopped = signal.aborted_future();
                        tokio::select! {
                            biased;
                            () = stopped => {
                                sink.end(Some(aborted()));
                                return;
                            }
                            () = slept => {}
                        }
                    }
                    None => slept.await,
                }
            }
            if let Some(route) = self.state.borrow_mut().routes.get_mut(&index) {
                route.next.insert(thread.clone(), step + 1);
            }
            if sink.ended() {
                return;
            }
        }
        let script = self
            .state
            .borrow()
            .routes
            .get(&index)
            .map(|route| route.script.clone())
            .unwrap_or(Value::Null);
        if let Some(refusal) = script["throwMessage"].as_str() {
            sink.end(Some(json!({ "message": refusal })));
            return;
        }
        if !script["result"].is_null() {
            sink.event(json!({ "type": "result", "data": script["result"] }));
        }
        sink.end(None);
    }
}

impl DemoProvider {
    pub fn new(
        client: ProviderHostClient,
        scripts: Rc<dyn DemoScripts>,
        delay_ms: Option<f64>,
    ) -> Self {
        let pause_ms = delay_ms
            .filter(|delay| delay.is_finite() && *delay > 0.0)
            .map(|delay| delay.ceil() as u64);
        Self {
            client,
            runner: Runner {
                scripts,
                pause_ms,
                state: Rc::default(),
            },
        }
    }

    /// A turn run here.
    fn turn(&self, signal: Option<AbortSignal>, run: LocalRun) -> HostTurn {
        HostTurn::local(&self.client, signal, run)
    }

    /// `start(opts)`: the route the context takes, a thread on it, then its script.
    pub fn start(&self, opts: &TurnOptions) -> Result<HostTurn, String> {
        let context = opts
            .data
            .get("context")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let asked = self.runner.scripts.script(&context);
        let runner = self.runner.clone();
        let signal = opts.signal.clone();
        Ok(self.turn(
            opts.signal.clone(),
            Box::new(move |sink| {
                Box::pin(async move {
                    let answer = match asked.await {
                        Ok(answer) => answer,
                        Err(error) => {
                            sink.end(Some(json!({ "message": error })));
                            return;
                        }
                    };
                    let index = answer["index"].as_i64().unwrap_or(-1);
                    let (inner, outer) = runner.open_thread(index, Some(answer), 0);
                    sink.event(json!({ "type": "thread_started", "threadId": outer }));
                    runner.run_from(index, inner, 0, signal, sink).await;
                })
            }),
        ))
    }

    /// `resume(threadId, message, opts)`: from where the thread got to; nothing at all for a
    /// thread no route started (one from before a restart).
    pub fn resume(
        &self,
        thread_id: &str,
        _message: &str,
        opts: &TurnOptions,
    ) -> Result<HostTurn, String> {
        let index = self.runner.state.borrow().route_of.get(thread_id).copied();
        let Some(index) = index else {
            return Ok(self.turn(
                None,
                Box::new(|sink| Box::pin(async move { sink.end(None) })),
            ));
        };
        let inner = inner_thread(thread_id).to_owned();
        let from = self.runner.next_of(index, &inner).unwrap_or(0);
        let runner = self.runner.clone();
        let signal = opts.signal.clone();
        Ok(self.turn(
            opts.signal.clone(),
            Box::new(move |sink| Box::pin(runner.run_from(index, inner, from, signal, sink))),
        ))
    }

    /// `fork(threadId, message, opts)`: a new thread on the same route, from where the forked one
    /// got to.
    pub async fn fork(
        &self,
        thread_id: &str,
        _message: &str,
        opts: &TurnOptions,
    ) -> Result<ForkResult, String> {
        let index = self.runner.state.borrow().route_of.get(thread_id).copied();
        let Some(index) = index else {
            return Ok(ForkResult::Failed {
                reason: "thread_not_found",
                thread_id: thread_id.to_owned(),
                message: format!("No scripted route started thread \"{thread_id}\"."),
            });
        };
        let inner = inner_thread(thread_id).to_owned();
        let Some(from) = self.runner.next_of(index, &inner) else {
            return Ok(ForkResult::Failed {
                reason: "thread_not_found",
                thread_id: thread_id.to_owned(),
                message: format!("The fake provider has no thread \"{inner}\" to fork."),
            });
        };
        let (fork_inner, fork_outer) = self.runner.open_thread(index, None, from);
        let runner = self.runner.clone();
        let signal = opts.signal.clone();
        let turn = self.turn(
            opts.signal.clone(),
            Box::new(move |sink| {
                Box::pin(async move {
                    sink.event(json!({ "type": "thread_started", "threadId": fork_outer }));
                    runner.run_from(index, fork_inner, from, signal, sink).await;
                })
            }),
        );
        Ok(opened_fork(thread_id, turn).await)
    }
}

/// `threadId.slice(threadId.indexOf(":") + 1)`.
fn inner_thread(thread_id: &str) -> &str {
    thread_id
        .find(':')
        .map_or(thread_id, |at| &thread_id[at + 1..])
}

#[cfg(test)]
mod tests;
