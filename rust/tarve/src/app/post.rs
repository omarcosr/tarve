//! Work for the app thread: `post` (later on it), `Proxy::post` (from any thread) and `spawn`
//! (on a background thread, its result handed to a closure on the app thread). All of it
//! arrives through the one channel the app thread blocks on.
use super::Message;
use crate::reactive::{self, Id};
use rustc_hash::FxHashMap;
use std::any::Any;
use std::cell::RefCell;
use std::sync::mpsc::Sender;

/// What a spawned task's result continues with.
type Then = Box<dyn FnOnce(Box<dyn Any + Send>)>;
/// Work `post` queued, with the owner it runs under.
type Posted = (Option<Id>, Box<dyn FnOnce()>);

struct Continuation {
    owner: Option<Id>,
    then: Then,
}

struct Context {
    sender: Sender<Message>,
    next: u64,
    continuations: FxHashMap<u64, Continuation>,
    posted: Vec<Posted>,
}

thread_local! {
    static CONTEXT: RefCell<Option<Context>> = const { RefCell::new(None) };
}

pub(crate) fn install(sender: Sender<Message>) {
    CONTEXT.with(|context| {
        *context.borrow_mut() = Some(Context {
            sender,
            next: 0,
            continuations: FxHashMap::default(),
            posted: Vec::new(),
        });
    });
}

pub(crate) fn uninstall() {
    let context = CONTEXT.with(|context| context.borrow_mut().take());
    drop(context);
}

fn with_context<R>(f: impl FnOnce(&mut Context) -> R) -> R {
    CONTEXT.with(|context| {
        let mut context = context.borrow_mut();
        let Some(context) = context.as_mut() else {
            panic!("tarve: post and spawn work on the thread running the app");
        };
        f(context)
    })
}

/// Runs `f` on the app thread once the work queued before it is done, under the current owner
/// (nothing runs when that is gone by then).
pub fn post(f: impl FnOnce() + 'static) {
    let owner = reactive::current_owner();
    with_context(|context| {
        context.posted.push((owner, Box::new(f)));
        let _ = context.sender.send(Message::Wake);
    });
}

/// Runs `work` on a background thread, then `then` with its result on the app thread, under the
/// owner current now (skipped when that is gone by then).
pub fn spawn<R: Send + 'static>(
    work: impl FnOnce() -> R + Send + 'static,
    then: impl FnOnce(R) + 'static,
) {
    let owner = reactive::current_owner();
    let (id, sender) = with_context(|context| {
        let id = context.next;
        context.next += 1;
        let then: Then = Box::new(move |result| {
            if let Ok(result) = result.downcast::<R>() {
                then(*result);
            }
        });
        context
            .continuations
            .insert(id, Continuation { owner, then });
        (id, context.sender.clone())
    });
    std::thread::spawn(move || {
        let result = work();
        let _ = sender.send(Message::Done(id, Box::new(result)));
    });
}

/// Posts work to the app thread from any thread.
#[derive(Clone)]
pub struct Proxy {
    sender: Sender<Message>,
}

impl Proxy {
    /// Runs `f` on the app thread.
    pub fn post(&self, f: impl FnOnce() + Send + 'static) {
        let _ = self.sender.send(Message::Run(Box::new(f)));
    }
}

/// A handle that posts to the app thread from other threads.
pub fn proxy() -> Proxy {
    with_context(|context| Proxy {
        sender: context.sender.clone(),
    })
}

/// What a `Done` message's id continues, with the owner it runs under.
pub(crate) fn take_continuation(id: u64) -> Option<(Option<Id>, Then)> {
    with_context(|context| context.continuations.remove(&id))
        .map(|continuation| (continuation.owner, continuation.then))
}

/// The closures `post` queued.
pub(crate) fn take_posted() -> Vec<Posted> {
    CONTEXT.with(|context| {
        context
            .borrow_mut()
            .as_mut()
            .map(|context| std::mem::take(&mut context.posted))
            .unwrap_or_default()
    })
}
