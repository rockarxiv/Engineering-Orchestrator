//! `coalesce.ts`: a call run at most once per window per key, on its leading edge, with a
//! trailing sweep that carries the last value to arrive in the window (EO-557).
//!
//! The window is a timer of the core's ([`Timers`]): tokio's in the shell and the harness's
//! virtual time in `eo-core-host`, as `setTimeout` was Node's. A coalescer is made and called
//! inside the `LocalSet` the core runs on, because its sweep is `spawn_local`ed beside the caller.
//! Like the TypeScript's `unref`ed timer, an open window never keeps anything alive: dropping the
//! runtime drops it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use crate::core::timers::Timers;

/// What arrived during an open window, if anything did: `pending` in the TypeScript.
type Window<V> = Rc<RefCell<Option<V>>>;

/// What a coalescer runs: the key and the value that arrived.
type Run<V> = Box<dyn Fn(&str, V)>;

struct Inner<V> {
    window_ms: u64,
    timers: Arc<dyn Timers>,
    run: Run<V>,
    /// Keys with a window currently open, and what arrived during it.
    open: RefCell<HashMap<String, Window<V>>>,
}

/// `coalesceLatestPerKey(windowMs, run)`: the returned function, as a value.
pub struct CoalesceLatestPerKey<V: 'static> {
    inner: Rc<Inner<V>>,
}

impl<V: 'static> Clone for CoalesceLatestPerKey<V> {
    fn clone(&self) -> Self {
        Self {
            inner: Rc::clone(&self.inner),
        }
    }
}

impl<V: 'static> CoalesceLatestPerKey<V> {
    pub fn new(window_ms: u64, timers: Arc<dyn Timers>, run: impl Fn(&str, V) + 'static) -> Self {
        Self {
            inner: Rc::new(Inner {
                window_ms,
                timers,
                run: Box::new(run),
                open: RefCell::new(HashMap::new()),
            }),
        }
    }

    /// The coalesced call: runs now on a leading edge, or is swept up when the window closes.
    pub fn call(&self, key: &str, value: V) {
        let window = self.inner.open.borrow().get(key).map(Rc::clone);
        if let Some(window) = window {
            // Swept up when the window closes.
            *window.borrow_mut() = Some(value);
            return;
        }
        // Run before the window is open, as the TypeScript does: a call `run` makes on the same
        // key runs again rather than being swept.
        (self.inner.run)(key, value);
        let state: Window<V> = Rc::new(RefCell::new(None));
        self.inner
            .open
            .borrow_mut()
            .insert(key.to_owned(), Rc::clone(&state));
        open_window(&self.inner, key.to_owned(), state);
    }

    /// Whether a window is open for the key (for tests).
    pub fn is_open(&self, key: &str) -> bool {
        self.inner.open.borrow().contains_key(key)
    }
}

fn open_window<V: 'static>(inner: &Rc<Inner<V>>, key: String, state: Window<V>) {
    let sleep = inner.timers.sleep(inner.window_ms);
    let inner = Rc::clone(inner);
    tokio::task::spawn_local(async move {
        sleep.await;
        let swept = state.borrow_mut().take();
        let Some(swept) = swept else {
            inner.open.borrow_mut().remove(&key);
            return;
        };
        // Reopened before the sweep runs, so a call it causes — or one that lands in the same
        // instant — waits for the next sweep rather than running beside this one.
        open_window(&inner, key.clone(), Rc::clone(&state));
        (inner.run)(&key, swept);
    });
}

/// `coalescePerKey(windowMs, run)`: [`CoalesceLatestPerKey`] for a call that carries nothing
/// beside its key.
pub struct CoalescePerKey(CoalesceLatestPerKey<()>);

impl Clone for CoalescePerKey {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl CoalescePerKey {
    pub fn new(window_ms: u64, timers: Arc<dyn Timers>, run: impl Fn(&str) + 'static) -> Self {
        Self(CoalesceLatestPerKey::new(
            window_ms,
            timers,
            move |key, ()| {
                run(key);
            },
        ))
    }

    pub fn call(&self, key: &str) {
        self.0.call(key, ());
    }

    pub fn is_open(&self, key: &str) -> bool {
        self.0.is_open(key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::timers::TokioTimers;
    use std::time::Duration;

    fn paused() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .start_paused(true)
            .build()
            .expect("a runtime")
    }

    async fn settle() {
        for _ in 0..20 {
            tokio::task::yield_now().await;
        }
    }

    #[test]
    fn a_burst_runs_on_its_leading_edge_and_sweeps_its_last_value() {
        let runtime = paused();
        let local = tokio::task::LocalSet::new();
        local.block_on(&runtime, async {
            let ran = Rc::new(RefCell::new(Vec::new()));
            let seen = Rc::clone(&ran);
            let coalesced =
                CoalesceLatestPerKey::new(150, Arc::new(TokioTimers), move |key, value: u32| {
                    seen.borrow_mut().push(format!("{key}={value}"));
                });
            coalesced.call("a", 1);
            coalesced.call("a", 2);
            coalesced.call("a", 3);
            coalesced.call("b", 9);
            assert_eq!(*ran.borrow(), vec!["a=1", "b=9"]);
            tokio::time::advance(Duration::from_millis(150)).await;
            settle().await;
            assert_eq!(*ran.borrow(), vec!["a=1", "b=9", "a=3"]);
            assert!(
                coalesced.is_open("a"),
                "the sweep opened a window of its own"
            );
            assert!(!coalesced.is_open("b"));
            tokio::time::advance(Duration::from_millis(150)).await;
            settle().await;
            assert!(!coalesced.is_open("a"));
        });
    }
}
