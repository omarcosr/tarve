// Copyright 2025 the Vello Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Tarve patch: helper threads join work that the calling thread does itself. The caller never
//! waits for a helper that has not started: with every core busy, that wait lasted until the OS
//! scheduled the helper, a time slice or more per flush.

#![expect(
    unsafe_code,
    reason = "helpers reach work on the caller's stack, only while the caller waits for them"
)]

use alloc::boxed::Box;
use alloc::sync::Arc;
use core::any::Any;
use rayon::{ThreadPool, ThreadPoolBuilder};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

/// What a panic unwound with.
pub(crate) type Panic = Box<dyn Any + Send>;

/// Locks `mutex`. Nothing here leaves the data half changed when a holder panics.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A thread pool whose jobs only help the calling thread.
pub(crate) struct Helpers {
    pool: ThreadPool,
    threads: usize,
    /// Jobs queued that have not started.
    waiting: Arc<AtomicUsize>,
}

impl Helpers {
    pub(crate) fn new(threads: u16) -> Self {
        Self {
            pool: ThreadPoolBuilder::new()
                .num_threads(usize::from(threads))
                .build()
                .unwrap(),
            threads: usize::from(threads),
            waiting: Arc::default(),
        }
    }

    /// Queues `job`, unless a job per thread is already queued and has not started: a pool that
    /// the OS does not run would pile up jobs, one or more per flush.
    pub(crate) fn spawn(&self, job: impl FnOnce() + Send + 'static) {
        if self.waiting.load(Ordering::Relaxed) >= self.threads {
            return;
        }
        self.waiting.fetch_add(1, Ordering::Relaxed);
        let waiting = self.waiting.clone();
        self.pool.spawn(move || {
            waiting.fetch_sub(1, Ordering::Relaxed);
            job();
        });
    }

    /// Calls `func` once on each of `items`, on the calling thread and on up to `helpers` pool
    /// threads. Returns once every item is done, without waiting for a helper that has not
    /// started; one that starts later touches neither `items` nor `func`. A panic in `func`, on
    /// any thread, is resumed here.
    pub(crate) fn for_each<T: Send>(
        &self,
        helpers: usize,
        items: &mut [T],
        func: impl Fn(&mut T) + Sync,
    ) {
        let helpers = helpers.min(items.len().saturating_sub(1));
        let items = Mutex::new(items.iter_mut());
        let work = || {
            loop {
                let next = lock(&items).next();
                let Some(item) = next else { break };
                func(item);
            }
        };
        if helpers == 0 {
            work();
            return;
        }

        let gate = Arc::new(Gate::default());
        let erased = Erased::new(&work);
        for _ in 0..helpers {
            let gate = gate.clone();
            self.spawn(move || gate.help(erased));
        }
        let mine = catch_unwind(AssertUnwindSafe(&work)).err();
        let theirs = gate.close();
        if let Some(panic) = mine.or(theirs) {
            resume_unwind(panic);
        }
    }
}

/// Lets helpers in until the caller closes it.
#[derive(Default)]
struct Gate {
    state: Mutex<GateState>,
    left: Condvar,
}

#[derive(Default)]
struct GateState {
    closed: bool,
    inside: usize,
    panic: Option<Panic>,
}

impl Gate {
    fn help(&self, work: Erased) {
        {
            let mut state = lock(&self.state);
            if state.closed {
                return;
            }
            state.inside += 1;
        }
        // SAFETY: this helper is counted inside an open gate, so `close` has not returned and the
        // work that `Erased::new` took is alive until the count drops.
        let panic = catch_unwind(AssertUnwindSafe(|| unsafe { work.run() })).err();
        let mut state = lock(&self.state);
        state.inside -= 1;
        if state.panic.is_none() {
            state.panic = panic;
        }
        if state.inside == 0 {
            self.left.notify_one();
        }
    }

    /// Lets no more helpers in and waits for those inside; gives the first panic one hit.
    fn close(&self) -> Option<Panic> {
        let mut state = lock(&self.state);
        state.closed = true;
        while state.inside > 0 {
            state = self
                .left
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
        state.panic.take()
    }
}

/// Work on the caller's stack, without its lifetime so that a pool job can hold it.
#[derive(Clone, Copy)]
struct Erased {
    work: *const (),
    call: unsafe fn(*const ()),
}

// SAFETY: `work` points to a `Sync` closure (`Erased::new`): calling it from any thread is sound.
unsafe impl Send for Erased {}

impl Erased {
    fn new<W: Fn() + Sync>(work: &W) -> Self {
        unsafe fn call<W: Fn()>(work: *const ()) {
            // SAFETY: `work` came from a `&W` (`Erased::new`) that `run`'s caller keeps alive.
            unsafe { (*work.cast::<W>())() }
        }
        Self {
            work: core::ptr::from_ref(work).cast(),
            call: call::<W>,
        }
    }

    /// # Safety
    ///
    /// The work given to `Erased::new` must still be alive.
    unsafe fn run(self) {
        // SAFETY: guaranteed by the caller.
        unsafe { (self.call)(self.work) }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::Helpers;
    use alloc::sync::Arc;
    use alloc::vec::Vec;
    use core::panic::AssertUnwindSafe;
    use core::time::Duration;
    use std::panic::{catch_unwind, resume_unwind};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;
    use std::thread;

    /// Far longer than any call here takes; only one that waits for a held helper reaches it.
    const LIMIT: Duration = Duration::from_secs(10);

    /// Runs `call` on a thread of its own and returns what it returned. That thread is never
    /// joined, so a call that waits for a held helper fails the test instead of hanging it.
    pub(crate) fn returns<R: Send + 'static>(call: impl FnOnce() -> R + Send + 'static) -> R {
        let (returned, result) = mpsc::channel();
        thread::spawn(move || {
            let _ = returned.send(catch_unwind(AssertUnwindSafe(call)));
        });
        match result
            .recv_timeout(LIMIT)
            .expect("the call returns without waiting for a helper that does not come")
        {
            Ok(value) => value,
            Err(panic) => resume_unwind(panic),
        }
    }

    /// Every pool thread, held until `release`.
    pub(crate) struct Held {
        release: Vec<mpsc::Sender<()>>,
        drained: mpsc::Receiver<()>,
    }

    impl Held {
        /// Returns once every pool thread runs a job of its own, so none can start another.
        pub(crate) fn new(helpers: &Helpers) -> Self {
            let (started, all_started) = mpsc::channel();
            let (drained_one, drained) = mpsc::channel();
            let release = (0..helpers.threads)
                .map(|_| {
                    let (release, released) = mpsc::channel::<()>();
                    let started = started.clone();
                    let drained_one = drained_one.clone();
                    helpers.pool.spawn(move || {
                        // Not unwrapped: a failed test drops `Held` unreleased, and a pool job
                        // that panics aborts the test binary.
                        let _ = started.send(());
                        let _ = released.recv();
                        while matches!(rayon::yield_now(), Some(rayon::Yield::Executed)) {}
                        let _ = drained_one.send(());
                    });
                    release
                })
                .collect::<Vec<_>>();
            for _ in 0..helpers.threads {
                all_started
                    .recv_timeout(LIMIT)
                    .expect("every pool thread starts a job");
            }
            Self { release, drained }
        }

        /// Lets the pool threads go; returns once they ran every job queued meanwhile.
        pub(crate) fn release(self) {
            for release in &self.release {
                release.send(()).unwrap();
            }
            for _ in 0..self.release.len() {
                self.drained
                    .recv_timeout(LIMIT)
                    .expect("the pool threads run the jobs queued while held");
            }
        }
    }

    #[test]
    fn a_helper_that_starts_after_the_call_finds_nothing() {
        let helpers = Arc::new(Helpers::new(2));
        let held = Held::new(&helpers);
        let calls = Arc::new(AtomicUsize::new(0));
        let counted = calls.clone();
        let pool = helpers.clone();
        let items = returns(move || {
            let caller = thread::current().id();
            let mut items = [0_u8; 16];
            pool.for_each(1, &mut items, move |item| {
                assert_eq!(thread::current().id(), caller, "no helper could start");
                counted.fetch_add(1, Ordering::Relaxed);
                *item += 1;
            });
            items
        });
        assert_eq!(items, [1; 16], "each item done once");
        held.release();
        assert_eq!(calls.load(Ordering::Relaxed), 16, "a late helper did work");
    }

    #[test]
    fn a_panic_on_a_helper_reaches_the_caller() {
        let helpers = Helpers::new(2);
        let caller = thread::current().id();
        let (panicking, helper_panicking) = mpsc::channel::<()>();
        let helper_panicking = std::sync::Mutex::new(helper_panicking);
        let mut items = [0_u8; 2];
        let result = catch_unwind(AssertUnwindSafe(|| {
            helpers.for_each(1, &mut items, |_| {
                if thread::current().id() == caller {
                    // The caller holds its item until the helper took the other.
                    super::lock(&helper_panicking)
                        .recv_timeout(LIMIT)
                        .expect("a helper takes the other item");
                } else {
                    panicking.send(()).unwrap();
                    panic!("helper");
                }
            });
        }));
        let panic = result.expect_err("the helper's panic is resumed on the caller");
        assert_eq!(panic.downcast_ref::<&str>(), Some(&"helper"));
        let mut items = [0_u8; 4];
        helpers.for_each(1, &mut items, |item| *item += 1);
        assert_eq!(items, [1; 4], "the pool still helps after a panic");
    }
}
