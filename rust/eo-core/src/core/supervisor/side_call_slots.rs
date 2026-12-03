//! `sideCalls/slots.ts`: the global concurrency slots a side call made on its own waits for
//! (EO-477, invariant 10). A waiting call is counted as well as a holding one, a slot is granted
//! by comparing two counts and incrementing one in the same turn, and waiters are served in the
//! order they asked; a poll looks again every 500 ms for a slot a run gave back.
//!
//! Also here: [`AbortController`] and [`AbortSignal`], the DOM's, as the core's side calls and
//! suggested replies need them — listeners run synchronously when the signal aborts, in the order
//! added, each once.
//!
//! The poll is a timer of the core's ([`Timers`]) `spawn_local`ed beside the caller, so the slots
//! are made and asked inside the core's `LocalSet`.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::future::Future;
use std::rc::Rc;
use std::sync::Arc;

use tokio::sync::oneshot;

use crate::core::timers::Timers;

type AbortListener = Box<dyn FnOnce()>;

#[derive(Default)]
struct AbortState {
    aborted: Cell<bool>,
    next: Cell<u64>,
    listeners: RefCell<Vec<(u64, AbortListener)>>,
}

/// `AbortSignal`: whether something asked for the work to stop, and who to tell when it does.
#[derive(Clone, Default)]
pub struct AbortSignal(Rc<AbortState>);

impl AbortSignal {
    pub fn aborted(&self) -> bool {
        self.0.aborted.get()
    }

    /// `addEventListener("abort", listener, { once: true })`: an id to remove it by.
    pub fn on_abort(&self, listener: impl FnOnce() + 'static) -> u64 {
        let id = self.0.next.get() + 1;
        self.0.next.set(id);
        self.0.listeners.borrow_mut().push((id, Box::new(listener)));
        id
    }

    /// `removeEventListener`.
    pub fn remove(&self, id: u64) {
        self.0
            .listeners
            .borrow_mut()
            .retain(|(each, _)| *each != id);
    }

    fn abort(&self) {
        if self.0.aborted.replace(true) {
            return;
        }
        // One at a time, so a listener may add or remove another, as the DOM allows.
        loop {
            let next = {
                let mut listeners = self.0.listeners.borrow_mut();
                if listeners.is_empty() {
                    None
                } else {
                    Some(listeners.remove(0).1)
                }
            };
            match next {
                Some(listener) => listener(),
                None => break,
            }
        }
    }

    /// `AbortSignal.any(signals)`: aborts when any of them does, at once if one already has.
    pub fn any(signals: &[AbortSignal]) -> AbortSignal {
        let combined = AbortSignal::default();
        if signals.iter().any(AbortSignal::aborted) {
            combined.abort();
            return combined;
        }
        for signal in signals {
            let combined = combined.clone();
            signal.on_abort(move || combined.abort());
        }
        combined
    }

    /// Ends when the signal aborts (at once if it has).
    pub fn aborted_future(&self) -> impl Future<Output = ()> + 'static {
        let (tell, told) = oneshot::channel::<()>();
        if self.aborted() {
            let _ = tell.send(());
        } else {
            self.on_abort(move || {
                let _ = tell.send(());
            });
        }
        async move {
            let _ = told.await;
        }
    }
}

/// `AbortController`.
#[derive(Clone, Default)]
pub struct AbortController {
    signal: AbortSignal,
}

impl AbortController {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn signal(&self) -> AbortSignal {
        self.signal.clone()
    }

    pub fn abort(&self) {
        self.signal.abort();
    }
}

/// How often a waiting call looks again for a slot a run gave back (`DEFAULT_POLL_MS`).
pub const DEFAULT_POLL_MS: u64 = 500;

/// `SideCallSlotsOptions`.
pub struct SideCallSlotsOptions {
    /// The global concurrency limit, read on every decision.
    pub limit: Box<dyn Fn() -> f64>,
    /// Slots runs are using.
    pub busy: Box<dyn Fn() -> f64>,
    pub poll_ms: Option<u64>,
    /// A side call gave its slot back (or a waiter left): what waited for it may go now.
    pub on_release: Option<Box<dyn Fn()>>,
}

struct Waiter {
    grant: RefCell<Option<oneshot::Sender<Option<Release>>>>,
    signal: AbortSignal,
    listener: Cell<u64>,
}

struct Inner {
    options: SideCallSlotsOptions,
    timers: Arc<dyn Timers>,
    held: Cell<i64>,
    queue: RefCell<VecDeque<Rc<Waiter>>>,
    timer: RefCell<Option<tokio::task::AbortHandle>>,
}

impl Inner {
    #[expect(clippy::cast_precision_loss, reason = "a count of slots")]
    fn free(&self) -> bool {
        (self.options.busy)() + (self.held.get() as f64) < (self.options.limit)()
    }

    fn on_release(&self) {
        if let Some(on_release) = &self.options.on_release {
            on_release();
        }
    }
}

/// What gives a slot back: idempotent, as the TypeScript's releaser.
#[derive(Clone)]
pub struct Release {
    inner: Rc<Inner>,
    released: Rc<Cell<bool>>,
}

impl Release {
    fn new(inner: &Rc<Inner>) -> Self {
        Self {
            inner: Rc::clone(inner),
            released: Rc::new(Cell::new(false)),
        }
    }

    pub fn release(&self) {
        if self.released.replace(true) {
            return;
        }
        self.inner.held.set(self.inner.held.get() - 1);
        grant_waiting(&self.inner);
        self.inner.on_release();
    }
}

fn grant_waiting(inner: &Rc<Inner>) {
    loop {
        if inner.queue.borrow().is_empty() || !inner.free() {
            break;
        }
        let Some(next) = inner.queue.borrow_mut().pop_front() else {
            break;
        };
        inner.held.set(inner.held.get() + 1);
        next.signal.remove(next.listener.get());
        if let Some(grant) = next.grant.borrow_mut().take() {
            let _ = grant.send(Some(Release::new(inner)));
        }
    }
    if inner.queue.borrow().is_empty()
        && let Some(timer) = inner.timer.borrow_mut().take()
    {
        timer.abort();
    }
}

/// `createSideCallSlots(options)`.
#[derive(Clone)]
pub struct SideCallSlots {
    inner: Rc<Inner>,
}

impl SideCallSlots {
    pub fn new(options: SideCallSlotsOptions, timers: Arc<dyn Timers>) -> Self {
        Self {
            inner: Rc::new(Inner {
                options,
                timers,
                held: Cell::new(0),
                queue: RefCell::new(VecDeque::new()),
                timer: RefCell::new(None),
            }),
        }
    }

    /// Waits for a free slot and takes it: what gives it back, or `None` when `signal` ended the
    /// wait first. The decision is made now, as the call is made; only the wait is the future's.
    pub fn acquire(&self, signal: &AbortSignal) -> impl Future<Output = Option<Release>> + 'static {
        let (tell, told) = oneshot::channel::<Option<Release>>();
        let inner = &self.inner;
        if signal.aborted() {
            let _ = tell.send(None);
        } else if inner.queue.borrow().is_empty() && inner.free() {
            // Behind anybody already waiting.
            inner.held.set(inner.held.get() + 1);
            let _ = tell.send(Some(Release::new(inner)));
        } else {
            let waiter = Rc::new(Waiter {
                grant: RefCell::new(Some(tell)),
                signal: signal.clone(),
                listener: Cell::new(0),
            });
            let left = Rc::downgrade(&waiter);
            let gone = Rc::downgrade(inner);
            let listener = signal.on_abort(move || {
                let (Some(waiter), Some(inner)) = (left.upgrade(), gone.upgrade()) else {
                    return;
                };
                inner
                    .queue
                    .borrow_mut()
                    .retain(|queued| !Rc::ptr_eq(queued, &waiter));
                if let Some(grant) = waiter.grant.borrow_mut().take() {
                    let _ = grant.send(None);
                }
                // A waiter leaving is a slot the tick may have again.
                inner.on_release();
            });
            waiter.listener.set(listener);
            inner.queue.borrow_mut().push_back(waiter);
            if inner.timer.borrow().is_none() {
                let poll = inner.options.poll_ms.unwrap_or(DEFAULT_POLL_MS);
                let polled = Rc::downgrade(inner);
                let timers = Arc::clone(&inner.timers);
                let timer = tokio::task::spawn_local(async move {
                    loop {
                        timers.sleep(poll).await;
                        let Some(inner) = polled.upgrade() else {
                            break;
                        };
                        grant_waiting(&inner);
                    }
                });
                *inner.timer.borrow_mut() = Some(timer.abort_handle());
            }
        }
        async move { told.await.unwrap_or(None) }
    }

    /// Slots side calls hold, or are queued for.
    #[expect(clippy::cast_possible_wrap, reason = "a count of waiters")]
    pub fn reserved(&self) -> i64 {
        self.inner.held.get() + self.inner.queue.borrow().len() as i64
    }

    pub fn held(&self) -> i64 {
        self.inner.held.get()
    }

    pub fn waiting(&self) -> usize {
        self.inner.queue.borrow().len()
    }

    /// Something may have freed a slot: look now rather than at the next poll.
    pub fn poke(&self) {
        grant_waiting(&self.inner);
    }
}
