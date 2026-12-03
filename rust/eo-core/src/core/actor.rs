//! The core: one actor, on one thread (rust/CORE.md, rule 3).
//!
//! [`Core`] is the state; it lives on a thread of its own, on a `current_thread` tokio runtime
//! with a `LocalSet`, and everything that touches it runs there: [`serve`] takes one
//! [`Message`] at a time, and a subsystem's async work is `spawn_local`ed beside it. Nothing is
//! `Send` that does not have to be, so nothing can reach the state from another thread.
//!
//! Why one thread: Node's run-to-completion is what the TypeScript's atomic sections lean on
//! ("From the last ask to the event, nothing is awaited", `runSupervisor.ts:3080`). Between two
//! `await`s nothing else runs, so a read and the write that depends on it cannot be split by
//! another caller. The actor gives the same guarantee for the same reason, and the two lints
//! `deny`d on this module (`await_holding_refcell_ref`, `await_holding_lock`) are how it is
//! checked: state is borrowed between awaits, never across one.
//!
//! The rest of the shell reaches it through a [`CoreHandle`], which is `Send` and cheap to
//! clone: a backend `call core.<subsystem>.<method>` ([`CoreHandle::call`]), an effect Node
//! announced ([`CoreHandle::heard`]), or a piece of work to run on the actor ([`CoreHandle::run`]).
//!
//! The scenario harness also asks it whether it is quiet ([`CoreHandle::quiet`]): whether any work
//! a subsystem has said it is doing ([`Core::busy`]) is still going, and how much has happened, so
//! a step is observed only once the core has nothing left to do at the current virtual time
//! (rust/CORE.md §3.1, apps/shell/LINK.md "The core host").

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;

use serde_json::Value;
use tokio::sync::{mpsc, oneshot};

use super::bus::{Announcement, Bus, Relay};
use super::clock::Clock;
use super::ids::Ids;
use super::owns::RustOwns;
use super::timers::{Timers, TokioTimers};

/// What a subsystem's method answers, on the actor: a value for the `reply`, or its `error`.
pub type LocalAnswer = Pin<Box<dyn Future<Output = Result<Value, String>>>>;

/// The same, from anywhere: what [`CoreHandle::call`] resolves with.
pub type Answer = Pin<Box<dyn Future<Output = Result<Value, String>> + Send>>;

/// Whether a backend `call` is for the core rather than for the shell's Platform methods.
pub fn is_core_method(method: &str) -> bool {
    method.starts_with("core.")
}

/// The answer to a `core.*` method nobody registered: the same `error` reply an unknown
/// Platform method gets, in the same words.
pub fn no_such_method(method: &str) -> String {
    format!("the shell has no core method {method}")
}

/// One part of the core that Node can call: `core.<name>.<method>`.
///
/// Made on the actor, so it may hold `Rc`s and `RefCell`s; see [`Install`].
pub trait Subsystem {
    /// The method's answer, or `None` when this subsystem has no method by that name. The
    /// synchronous part runs to completion before the actor takes its next message.
    fn call(&self, core: &Rc<Core>, method: &str, args: Value) -> Option<LocalAnswer>;
}

/// How a subsystem is made: on the actor, once the core exists.
pub type Install = Box<dyn FnOnce(&Rc<Core>) -> Rc<dyn Subsystem> + Send>;

/// What the core is started with.
pub struct Config {
    pub owns: RustOwns,
    pub clock: Arc<dyn Clock>,
    pub ids: Arc<dyn Ids>,
    /// Where announcements go while Node holds their listeners: the link's `effect`.
    pub relay: Arc<dyn Relay>,
    /// The subsystems, by name. The shell installs only those [`RustOwns`] names.
    pub subsystems: Vec<(String, Install)>,
}

/// What the harness reads to know whether the core is still doing something (rust/CORE.md
/// §3.1): kept apart from the state, so a [`Busy`] can outlive a borrow of the core.
#[derive(Default)]
struct Pulse {
    busy: Cell<usize>,
    calls: Cell<usize>,
    activity: Cell<u64>,
}

impl Pulse {
    fn stir(&self) {
        self.activity.set(self.activity.get().wrapping_add(1));
    }
}

/// Work a subsystem is doing, from [`Core::busy`] until it is dropped. The core is not quiet
/// while one is held, so a step is not observed halfway through it.
pub struct Busy(Rc<Pulse>);

impl Drop for Busy {
    fn drop(&mut self) {
        self.0.busy.set(self.0.busy.get().saturating_sub(1));
        self.0.stir();
    }
}

/// The core's answer to [`CoreHandle::quiet`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Quiet {
    /// [`Busy`]s held: work that will end without anything else happening.
    pub busy: usize,
    /// Backend calls not answered yet. Not work: a call may be waiting on a timer, and the
    /// harness moves time only once the core is quiet.
    pub calls: usize,
    /// Everything the actor has done so far (messages taken, work begun and ended), so the
    /// harness can tell a core that did something between two looks from one that did not.
    pub activity: u64,
}

/// The core's state. Only ever on the actor's thread.
pub struct Core {
    pub owns: RustOwns,
    pub clock: Arc<dyn Clock>,
    pub ids: Arc<dyn Ids>,
    /// What a subsystem waits on between looks: tokio's timers in the shell, the harness's
    /// virtual time in `eo-core-host` (`timers.rs`). Never `tokio::time` directly.
    pub timers: Arc<dyn Timers>,
    pub bus: Bus,
    subsystems: RefCell<BTreeMap<String, Rc<dyn Subsystem>>>,
    pulse: Rc<Pulse>,
    probes: RefCell<Vec<QuietProbe>>,
}

/// A child the core drives whose own work the harness cannot see (the provider host, S5): asked
/// with every quiescence query for `(busy, lines)`, `None` while it is not running. Its busy
/// counts as the core's; its lines move the activity, so a line in flight is not quiet.
pub type QuietProbe = Rc<dyn Fn() -> Pin<Box<dyn Future<Output = Option<(usize, u64)>>>>>;

impl Core {
    /// The core, with its subsystems installed in the order given, on tokio's timers.
    pub fn new(config: Config) -> Rc<Self> {
        Self::hosted(config, Arc::new(TokioTimers))
    }

    /// [`Core::new`] on the timers given: the harness's virtual time, in `eo-core-host`.
    pub fn hosted(config: Config, timers: Arc<dyn Timers>) -> Rc<Self> {
        let core = Rc::new(Self {
            bus: Bus::new(config.owns.clone(), config.relay),
            owns: config.owns,
            clock: config.clock,
            ids: config.ids,
            timers,
            subsystems: RefCell::new(BTreeMap::new()),
            pulse: Rc::default(),
            probes: RefCell::new(Vec::new()),
        });
        for (name, install) in config.subsystems {
            let subsystem = install(&core);
            core.subsystems.borrow_mut().insert(name, subsystem);
        }
        core
    }

    /// Says the core is doing something until the guard is dropped: a module host starting, an
    /// intake reading. Held across awaits, which a borrow of the state never is. A loop waiting
    /// on a timer or a channel between passes holds none while it waits: the harness sees its
    /// timer instead, and moves time to it.
    pub fn busy(&self) -> Busy {
        self.pulse.busy.set(self.pulse.busy.get().saturating_add(1));
        self.pulse.stir();
        Busy(Rc::clone(&self.pulse))
    }

    /// Asks `probe` with every quiescence query from now on.
    pub fn add_quiet_probe(&self, probe: QuietProbe) {
        self.probes.borrow_mut().push(probe);
    }

    /// [`Core::quiet`], with what every probe says folded in.
    async fn quiet_probed(&self) -> Quiet {
        let probes: Vec<QuietProbe> = self.probes.borrow().clone();
        let mut busy = 0;
        let mut lines: u64 = 0;
        for probe in probes {
            if let Some((probe_busy, probe_lines)) = probe().await {
                busy += probe_busy;
                lines = lines.wrapping_add(probe_lines);
            }
        }
        let quiet = self.quiet();
        Quiet {
            busy: quiet.busy + busy,
            calls: quiet.calls,
            activity: quiet.activity.wrapping_add(lines),
        }
    }

    /// Whether the core is quiet, as [`CoreHandle::quiet`] answers.
    pub fn quiet(&self) -> Quiet {
        Quiet {
            busy: self.pulse.busy.get(),
            calls: self.pulse.calls.get(),
            activity: self.pulse.activity.get(),
        }
    }

    /// `core.<subsystem>.<method>`, answered. Everything after the subsystem's name is the
    /// method's (`core.pack.git.prepare` is `pack`'s `git.prepare`).
    pub fn call(self: &Rc<Self>, method: &str, args: Value) -> LocalAnswer {
        let found = method
            .strip_prefix("core.")
            .and_then(|rest| rest.split_once('.'))
            .filter(|(subsystem, name)| !subsystem.is_empty() && !name.is_empty())
            .and_then(|(subsystem, name)| {
                let subsystem = self.subsystems.borrow().get(subsystem).cloned()?;
                subsystem.call(self, name, args)
            });
        match found {
            Some(answer) => answer,
            None => {
                let error = no_such_method(method);
                Box::pin(std::future::ready(Err(error)))
            }
        }
    }

    /// An effect the backend announced about its own write (apps/shell/LINK.md, backend → shell
    /// `effect`), told to the Rust subscribers.
    pub fn heard(&self, effect: Value) {
        match Announcement::from_effect(effect) {
            Ok(announcement) => self.bus.heard(&announcement),
            Err(error) => {
                eprintln!("[eo-core] the backend's effect was not one the core knows: {error}")
            }
        }
    }
}

/// Work to run on the actor, sent from any thread.
pub type Work = Box<dyn FnOnce(&Rc<Core>) + Send>;

/// What the actor is sent.
enum Message {
    Call {
        method: String,
        args: Value,
        reply: oneshot::Sender<Result<Value, String>>,
    },
    Heard(Value),
    Run(Work),
    Quiet(oneshot::Sender<Quiet>),
}

/// The way into the core from any thread.
#[derive(Clone)]
pub struct CoreHandle {
    messages: mpsc::UnboundedSender<Message>,
}

/// What [`serve`] reads.
pub struct Inbox(mpsc::UnboundedReceiver<Message>);

/// A handle and the inbox it writes to, for a core served somewhere other than [`start`]'s
/// thread: a test's own `LocalSet`, or the harness's paused runtime.
pub fn channel() -> (CoreHandle, Inbox) {
    let (messages, inbox) = mpsc::unbounded_channel();
    (CoreHandle { messages }, Inbox(inbox))
}

impl CoreHandle {
    /// A backend `call` of `core.<subsystem>.<method>`. Resolves with the `reply`'s value or
    /// error, and with an error when the core is not running or stopped before it answered.
    pub fn call(&self, method: &str, args: Value) -> Answer {
        let (reply, replied) = oneshot::channel();
        let sent = self.messages.send(Message::Call {
            method: method.to_owned(),
            args,
            reply,
        });
        if sent.is_err() {
            return Box::pin(std::future::ready(Err(
                "EO's core is not running".to_owned()
            )));
        }
        Box::pin(async move {
            replied
                .await
                .unwrap_or_else(|_| Err("EO's core stopped before it answered".to_owned()))
        })
    }

    /// An effect the backend sent about its own write.
    pub fn heard(&self, effect: Value) {
        let _ = self.messages.send(Message::Heard(effect));
    }

    /// Runs `work` on the actor, after every message sent before it. False when the core is
    /// not running.
    pub fn run(&self, work: impl FnOnce(&Rc<Core>) + Send + 'static) -> bool {
        self.messages.send(Message::Run(Box::new(work))).is_ok()
    }

    /// Whether the core is quiet, once every message sent before this one has been taken and
    /// whatever they woke has run as far as it can without waiting: the harness's quiescence
    /// query (apps/shell/LINK.md, "The core host"). `None` when the core is not running. Asking changes
    /// nothing, the activity count included.
    pub fn quiet(&self) -> Pin<Box<dyn Future<Output = Option<Quiet>> + Send>> {
        let (reply, replied) = oneshot::channel();
        if self.messages.send(Message::Quiet(reply)).is_err() {
            return Box::pin(std::future::ready(None));
        }
        Box::pin(async move { replied.await.ok() })
    }
}

/// How many times a quiescence query lets the tasks a message or a timer woke run before it
/// answers. A task woken before the query was sent is ahead of it in the `LocalSet`'s queue, so
/// one turn is enough; the rest are for a task that wakes another.
const QUIET_TURNS: usize = 4;

/// The actor's loop: one message at a time, until every handle is gone. Runs inside a
/// `LocalSet`, which the answers are spawned on.
pub async fn serve(core: Rc<Core>, inbox: Inbox) {
    let Inbox(mut inbox) = inbox;
    while let Some(message) = inbox.recv().await {
        match message {
            Message::Call {
                method,
                args,
                reply,
            } => {
                core.pulse.stir();
                let pulse = Rc::clone(&core.pulse);
                pulse.calls.set(pulse.calls.get().saturating_add(1));
                let answer = core.call(&method, args);
                tokio::task::spawn_local(async move {
                    let _ = reply.send(answer.await);
                    pulse.calls.set(pulse.calls.get().saturating_sub(1));
                    pulse.stir();
                });
            }
            Message::Heard(effect) => {
                core.pulse.stir();
                core.heard(effect);
            }
            Message::Run(work) => {
                core.pulse.stir();
                work(&core);
            }
            Message::Quiet(reply) => {
                let core = Rc::clone(&core);
                tokio::task::spawn_local(async move {
                    for _ in 0..QUIET_TURNS {
                        tokio::task::yield_now().await;
                    }
                    let _ = reply.send(core.quiet_probed().await);
                });
            }
        }
    }
}

/// Starts the core on a thread of its own, named `eo-core`. If that thread cannot be made the
/// handle answers every call with an error, and the shell runs on as it did before the core.
pub fn start(config: Config) -> CoreHandle {
    start_hosted(config, Arc::new(TokioTimers))
}

/// [`start`], on the timers given: `eo-core-host` hands it the harness's virtual time.
pub fn start_hosted(config: Config, timers: Arc<dyn Timers>) -> CoreHandle {
    let (handle, inbox) = channel();
    let spawned = std::thread::Builder::new()
        .name("eo-core".into())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(error) => {
                    eprintln!("[eo-core] the core's runtime could not start: {error}");
                    return;
                }
            };
            let local = tokio::task::LocalSet::new();
            local.block_on(&runtime, serve(Core::hosted(config, timers), inbox));
        });
    if let Err(error) = spawned {
        eprintln!("[eo-core] the core's thread could not start: {error}");
    }
    handle
}

/// `core.test.*`: a subsystem that exists for tests, proving a backend `call` reaches the core
/// and its answer comes back. Never installed by the shell.
///
/// - `echo` answers with its arguments.
/// - `fail` answers with an error that says its arguments.
/// - `now` and `id` answer with the core's [`Clock`] and [`Ids`], read on the actor.
/// - `sleep {ms}` answers once the core's [`Timers`] say `ms` have passed, with the time then
///   and an id minted then: how the harness shows a hosted core keeps its time and ids.
pub struct Echo;

impl Subsystem for Echo {
    fn call(&self, core: &Rc<Core>, method: &str, args: Value) -> Option<LocalAnswer> {
        let answer = match method {
            "echo" => Ok(args),
            "fail" => Err(format!("asked to fail with {args}")),
            "now" => Ok(core.clock.now_ms().into()),
            "id" => Ok(core.ids.new_id().into()),
            "sleep" => {
                let ms = args.get("ms").and_then(Value::as_u64).unwrap_or(0);
                let slept = core.timers.sleep(ms);
                let core = Rc::clone(core);
                return Some(Box::pin(async move {
                    slept.await;
                    Ok(serde_json::json!({ "now": core.clock.now_ms(), "id": core.ids.new_id() }))
                }));
            }
            _ => return None,
        };
        Some(Box::pin(std::future::ready(answer)))
    }
}

/// [`Echo`], as [`Config::subsystems`] takes it.
pub fn echo() -> (String, Install) {
    (
        "test".to_owned(),
        Box::new(|_: &Rc<Core>| Rc::new(Echo) as Rc<dyn Subsystem>),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::clock::ManualClock;
    use crate::core::ids::Sequential;
    use serde_json::json;
    use std::cell::Cell;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Recorded(Mutex<Vec<Value>>);

    impl Relay for Recorded {
        fn effect(&self, effect: Value) {
            self.0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(effect);
        }
    }

    fn config(subsystems: Vec<(String, Install)>, relay: Arc<Recorded>) -> Config {
        let clock = Arc::new(ManualClock::new(1_700_000_000_000));
        Config {
            owns: RustOwns::none(),
            ids: Arc::new(Sequential::new(Arc::clone(&clock) as Arc<dyn Clock>)),
            clock,
            relay,
            subsystems,
        }
    }

    #[test]
    fn a_core_method_is_named_core_dot_something() {
        assert!(is_core_method("core.test.echo"));
        assert!(!is_core_method("pickDirectory"));
        assert!(!is_core_method("corex.test"));
    }

    #[tokio::test]
    async fn a_call_reaches_its_subsystem_and_an_unknown_one_is_refused_in_words() {
        let core = Core::new(config(vec![echo()], Arc::default()));
        let local = tokio::task::LocalSet::new();
        local
            .run_until(async {
                assert_eq!(
                    core.call("core.test.echo", json!({ "a": [1, null] })).await,
                    Ok(json!({ "a": [1, null] }))
                );
                assert_eq!(
                    core.call("core.test.fail", json!(1)).await,
                    Err("asked to fail with 1".to_owned())
                );
                assert_eq!(
                    core.call("core.test.now", Value::Null).await,
                    Ok(json!(1_700_000_000_000_i64))
                );
                for unknown in [
                    "core.test.nope",
                    "core.jobs.kickWatch",
                    "core.test",
                    "core.",
                    "core..echo",
                    "core.test.",
                ] {
                    assert_eq!(
                        core.call(unknown, Value::Null).await,
                        Err(format!("the shell has no core method {unknown}"))
                    );
                }
            })
            .await;
    }

    #[tokio::test]
    async fn the_rest_of_a_method_name_is_the_subsystems() {
        struct Named;
        impl Subsystem for Named {
            fn call(&self, _: &Rc<Core>, method: &str, _: Value) -> Option<LocalAnswer> {
                Some(Box::pin(std::future::ready(Ok(method.into()))))
            }
        }
        let install: Install = Box::new(|_: &Rc<Core>| Rc::new(Named) as Rc<dyn Subsystem>);
        let core = Core::new(config(vec![("pack".into(), install)], Arc::default()));
        assert_eq!(
            core.call("core.pack.git.prepare", Value::Null).await,
            Ok(json!("git.prepare"))
        );
    }

    #[tokio::test]
    async fn the_handle_reaches_the_actor_and_messages_are_taken_in_order() {
        let (handle, inbox) = channel();
        let relay = Arc::new(Recorded::default());
        let core = Core::new(config(vec![echo()], Arc::clone(&relay)));
        let local = tokio::task::LocalSet::new();
        let served = local.spawn_local(serve(Rc::clone(&core), inbox));
        local
            .run_until(async {
                let answer = handle.call("core.test.echo", json!("hi"));
                // A send from another thread, as the shell's read loop is.
                let from_elsewhere = handle.clone();
                let elsewhere = std::thread::spawn(move || {
                    from_elsewhere.run(|core| {
                        core.bus
                            .announce(&Announcement::StateChanged { promptly: true });
                    })
                });
                assert!(elsewhere.join().unwrap_or(false));
                assert_eq!(answer.await, Ok(json!("hi")));
                let (done, finished) = oneshot::channel();
                handle.run(move |_| {
                    let _ = done.send(());
                });
                let _ = finished.await;
            })
            .await;
        assert_eq!(
            *relay
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
            [json!({ "kind": "stateChanged", "promptly": true })],
            "Node holds the listeners, so what Rust announced was forwarded"
        );
        drop(handle);
        local.run_until(served).await.ok();
    }

    #[tokio::test]
    async fn an_effect_node_announced_reaches_rust_subscribers_only() {
        let relay = Arc::new(Recorded::default());
        let core = Core::new(config(vec![], Arc::clone(&relay)));
        let heard = Rc::new(Cell::new(0));
        let counted = Rc::clone(&heard);
        let _ = core
            .bus
            .subscribe(crate::core::bus::Kind::CommentsRemoved, move |_| {
                counted.set(counted.get() + 1);
                Ok(())
            });
        core.heard(json!({ "kind": "commentsRemoved", "itemId": "i" }));
        core.heard(json!({ "kind": "not one" }));
        assert_eq!(heard.get(), 1);
        assert!(
            relay
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .is_empty()
        );
    }

    #[tokio::test]
    async fn the_core_is_quiet_unless_work_is_held_and_says_what_it_did() {
        let (handle, inbox) = channel();
        let time = Arc::new(crate::core::timers::VirtualTime::new(1_000));
        let mut config = config(vec![echo()], Arc::default());
        config.clock = Arc::clone(&time) as Arc<dyn Clock>;
        let core = Core::hosted(config, Arc::clone(&time) as Arc<dyn Timers>);
        let local = tokio::task::LocalSet::new();
        let served = local.spawn_local(serve(Rc::clone(&core), inbox));
        local
            .run_until(async {
                let quiet = handle.quiet().await;
                assert_eq!(
                    quiet,
                    Some(Quiet {
                        busy: 0,
                        calls: 0,
                        activity: 0
                    })
                );
                assert_eq!(handle.quiet().await, quiet, "asking is not activity");

                // A call waiting on a timer is not work: the harness has to move time for it.
                let slept = handle.call("core.test.sleep", json!({ "ms": 250 }));
                let waiting = handle.quiet().await.expect("running");
                assert_eq!((waiting.busy, waiting.calls), (0, 1));
                assert!(waiting.activity > 0);
                assert_eq!(time.next_due(), Some(1_250));
                time.advance_to(1_250);
                assert_eq!(time.fire_due(), 1);
                let slept = slept.await.expect("answered");
                assert_eq!(slept["now"], json!(1_250));
                assert!(slept["id"].as_str().is_some_and(|id| id.len() == 36));
                let answered = handle.quiet().await.expect("running");
                assert_eq!(answered.calls, 0);
                assert!(answered.activity > waiting.activity);

                // Work a subsystem holds keeps it busy, across awaits, until dropped.
                let (release, released) = oneshot::channel::<()>();
                handle.run(move |core| {
                    let busy = core.busy();
                    tokio::task::spawn_local(async move {
                        let _ = released.await;
                        drop(busy);
                    });
                });
                assert_eq!(handle.quiet().await.map(|quiet| quiet.busy), Some(1));
                let _ = release.send(());
                assert_eq!(handle.quiet().await.map(|quiet| quiet.busy), Some(0));
                assert_eq!(handle.quiet().await.map(|quiet| quiet.busy), Some(0));
            })
            .await;
        drop(handle);
        local.run_until(served).await.ok();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_started_core_answers_from_its_own_thread_and_says_when_it_is_gone() {
        let handle = start(config(vec![echo()], Arc::default()));
        assert_eq!(
            handle.call("core.test.echo", json!([1, 2])).await,
            Ok(json!([1, 2]))
        );
        let id = handle.call("core.test.id", Value::Null).await;
        assert!(id.is_ok_and(|id| id.as_str().is_some_and(|id| id.len() == 36)));
        assert_eq!(
            handle.call("core.nothing.here", Value::Null).await,
            Err("the shell has no core method core.nothing.here".to_owned())
        );

        let (gone, inbox) = channel();
        drop(inbox);
        assert_eq!(
            gone.call("core.test.echo", Value::Null).await,
            Err("EO's core is not running".to_owned())
        );
        assert!(!gone.run(|_| {}));
    }
}
