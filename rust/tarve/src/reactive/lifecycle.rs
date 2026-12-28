//! `on_mount`: callbacks that run once what a component built is on screen, children before
//! their parents and siblings in order (packages/core/src/lifecycle.ts `commitOwners`).
use super::runtime::{self, Id, Kind};
use crate::rerun::Mount;
use std::cell::RefCell;

/// A mount, and the cell its owner goes in when a region's run keeps it (`rerun::mount`).
type Pending = (Box<dyn FnOnce()>, Option<Mount>);

struct Frame {
    start: u64,
    owner: Option<Id>,
    mounts: Vec<Pending>,
}

struct Ready {
    start: u64,
    end: u64,
    owner: Option<Id>,
    mounts: Vec<Pending>,
}

#[derive(Default)]
struct Lifecycle {
    counter: u64,
    stack: Vec<Frame>,
    ready: Vec<Ready>,
}

thread_local! {
    static LIFECYCLE: RefCell<Lifecycle> = RefCell::new(Lifecycle::default());
}

/// A component starts building.
pub(crate) fn enter_component() {
    let owner = runtime::with(|rt| rt.current_owner());
    LIFECYCLE.with(|lifecycle| {
        let mut lifecycle = lifecycle.borrow_mut();
        lifecycle.counter += 1;
        let start = lifecycle.counter;
        lifecycle.stack.push(Frame {
            start,
            owner,
            mounts: Vec::new(),
        });
    });
}

/// The component started last finished building (or panicked).
pub(crate) fn exit_component() {
    LIFECYCLE.with(|lifecycle| {
        let mut lifecycle = lifecycle.borrow_mut();
        let end = lifecycle.counter;
        if let Some(frame) = lifecycle.stack.pop()
            && !frame.mounts.is_empty()
        {
            lifecycle.ready.push(Ready {
                start: frame.start,
                end,
                owner: frame.owner,
                mounts: frame.mounts,
            });
        }
    });
}

/// Registers `callback` to run once the component building now is on screen: after the flush
/// that first sends it, once its children mounted. It runs under the component's owner (its
/// `on_cleanup` runs when that is disposed); nothing runs when the owner is gone by then.
///
/// A component a region's run builds again at the same place keeps the mounts its body
/// registered: one its last run mounted does not run again, and what it made (effects, cleanups)
/// stays; its cleanups run once a run no longer builds the component. As with React's
/// `useEffect(…, [])`, a kept mount keeps the values its first run captured (read a later run's
/// props through a signal); the effects the component's body makes run again with each run, as
/// they capture that run's values.
#[track_caller]
pub fn on_mount(callback: impl FnOnce() + 'static) {
    let location = std::panic::Location::caller();
    let depth = LIFECYCLE.with(|lifecycle| lifecycle.borrow().stack.len());
    if depth == 0 {
        panic!("tarve: on_mount must be called while a component builds");
    }
    let adopt = |owner, from, to| {
        runtime::with(|rt| rt.adopt(owner, from, to, |kind, _| kind == Kind::Owner))
    };
    let cell = match crate::rerun::mount(location, depth, adopt) {
        Ok(()) => return,
        Err(cell) => cell,
    };
    push((Box::new(callback), cell));
}

/// `on_mount` that runs at each build, never kept by a region's run (a ref, an exposed handle:
/// what it hands out is the build's).
pub(crate) fn on_mount_each(callback: impl FnOnce() + 'static) {
    push((Box::new(callback), None));
}

fn push(mount: Pending) {
    LIFECYCLE.with(|lifecycle| {
        let mut lifecycle = lifecycle.borrow_mut();
        let Some(frame) = lifecycle.stack.last_mut() else {
            panic!("tarve: on_mount must be called while a component builds");
        };
        frame.mounts.push(mount);
    });
}

/// How many components are building, the one building now the last.
pub(crate) fn depth() -> usize {
    LIFECYCLE.with(|lifecycle| lifecycle.borrow().stack.len())
}

/// Whether a component is building (`on_mount` may be called).
pub(crate) fn building() -> bool {
    LIFECYCLE.with(|lifecycle| !lifecycle.borrow().stack.is_empty())
}

/// Runs the mounts of the components built since the last call: children before parents,
/// siblings in order. Returns whether there were any.
pub(crate) fn run_mounts() -> bool {
    let mut ready = LIFECYCLE.with(|lifecycle| std::mem::take(&mut lifecycle.borrow_mut().ready));
    if ready.is_empty() {
        return false;
    }
    ready.sort_by(|a, b| a.end.cmp(&b.end).then(b.start.cmp(&a.start)));
    let mut unhandled = None;
    for entry in ready {
        let owner = entry.owner;
        for (mount, kept) in entry.mounts {
            if owner.is_some_and(|id| !runtime::with(|rt| rt.alive(id))) {
                break;
            }
            let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                runtime::with(|rt| match kept {
                    // An owner of its own, which a later run of the region takes over (`retire` keeps it).
                    Some(kept) => {
                        let held = rt.run_with_owner(owner, || rt.create(Kind::Owner, None, None));
                        rt.hold(held);
                        kept.set(Some(held));
                        rt.run_with_owner(Some(held), mount);
                    }
                    None => rt.run_with_owner(owner, mount),
                });
            }));
            if let Err(error) = ran
                && let Err(error) = runtime::with(|rt| rt.handle_error(owner, error))
            {
                unhandled.get_or_insert(error);
            }
        }
    }
    if let Some(error) = unhandled {
        std::panic::resume_unwind(error);
    }
    true
}
