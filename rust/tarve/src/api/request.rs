//! What the app asked native and awaits: a `Request` is completed on the app thread when the answer
//! comes (or with `Error::Closed` when the app ends first). It is a `Future` the app thread's
//! executor drives (`AppHandle::spawn_local`), takes a callback run on the app thread (`then`), or
//! blocks a thread other than the app's until it completes (`wait`).
use super::Error;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::task::{Context, Poll, Waker};

enum Slot<T> {
    Waiting(Option<Waker>),
    Ready(Result<T, Error>),
    Taken,
}

struct Shared<T> {
    slot: Mutex<Slot<T>>,
    done: Condvar,
}

/// A value the app thread delivers later: native's answer to a request, or what a handle waits on.
#[must_use = "a request does nothing with its answer unless awaited, `then` or `wait`ed"]
pub struct Request<T> {
    shared: Arc<Shared<T>>,
}

/// What completes a `Request`. Dropped without completing it, the request ends with
/// `Error::Closed`: the app ended (or the window that would answer closed) first.
pub(crate) struct Resolver<T> {
    shared: Option<Arc<Shared<T>>>,
}

impl<T> Request<T> {
    /// A request and what completes it.
    pub(crate) fn new() -> (Self, Resolver<T>) {
        let shared = Arc::new(Shared {
            slot: Mutex::new(Slot::Waiting(None)),
            done: Condvar::new(),
        });
        (
            Self {
                shared: shared.clone(),
            },
            Resolver {
                shared: Some(shared),
            },
        )
    }

    /// A request already completed with `value`.
    pub(crate) fn done(value: Result<T, Error>) -> Self {
        let (request, resolver) = Self::new();
        resolver.resolve(value);
        request
    }

    /// Whether the answer came (or the app ended).
    pub fn is_done(&self) -> bool {
        !matches!(
            *self
                .shared
                .slot
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
            Slot::Waiting(_)
        )
    }

    /// Blocks until the answer comes. On another thread than the app's only: the app thread
    /// delivers it, so waiting there would never end (it panics instead).
    pub fn wait(self) -> Result<T, Error> {
        assert!(
            !super::on_app_thread(),
            "tarve: Request::wait blocks the app thread that answers it: await it or use `then` there"
        );
        let mut slot = self
            .shared
            .slot
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        loop {
            match std::mem::replace(&mut *slot, Slot::Taken) {
                Slot::Ready(value) => return value,
                Slot::Taken => return Err(Error::Closed),
                waiting => {
                    *slot = waiting;
                    slot = self
                        .shared
                        .done
                        .wait(slot)
                        .unwrap_or_else(PoisonError::into_inner);
                }
            }
        }
    }
}

impl<T: 'static> Request<T> {
    /// Calls `then` with the answer on the app thread, once it comes. On the app thread only.
    pub fn then(self, then: impl FnOnce(Result<T, Error>) + 'static) {
        super::executor::spawn_local(async move { then(self.await) });
    }
}

impl<T> Future for Request<T> {
    type Output = Result<T, Error>;

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let mut slot = self
            .shared
            .slot
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        match std::mem::replace(&mut *slot, Slot::Taken) {
            Slot::Ready(value) => Poll::Ready(value),
            Slot::Taken => Poll::Ready(Err(Error::Closed)),
            Slot::Waiting(_) => {
                *slot = Slot::Waiting(Some(context.waker().clone()));
                Poll::Pending
            }
        }
    }
}

impl<T> std::fmt::Debug for Request<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Request")
            .field("done", &self.is_done())
            .finish()
    }
}

impl<T> Resolver<T> {
    pub(crate) fn resolve(mut self, value: Result<T, Error>) {
        if let Some(shared) = self.shared.take() {
            complete(&shared, value);
        }
    }
}

impl<T> Drop for Resolver<T> {
    fn drop(&mut self) {
        if let Some(shared) = self.shared.take() {
            complete(&shared, Err(Error::Closed));
        }
    }
}

fn complete<T>(shared: &Shared<T>, value: Result<T, Error>) {
    let waker = match std::mem::replace(
        &mut *shared.slot.lock().unwrap_or_else(PoisonError::into_inner),
        Slot::Ready(value),
    ) {
        Slot::Waiting(waker) => waker,
        _ => None,
    };
    shared.done.notify_all();
    if let Some(waker) = waker {
        waker.wake();
    }
}
