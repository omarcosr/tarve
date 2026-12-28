//! Timers and frame callbacks on the app thread (TSX `setTimeout`, `setInterval`,
//! `requestAnimationFrame`). Nothing polls: the app thread waits on its channel until the next
//! timer is due, and a window sends a `frame` event only while a frame callback waits for it. A
//! frame callback is its window's (the component's, `open_window`'s context): each window's frames
//! run its own, as each TSX window is an app of its own. A timer or callback made under an owner
//! (a component) is cancelled when it is disposed. A headless app has a clock of its own, which
//! `testing::Headless::advance` moves.
use crate::reactive::{Owner, on_cleanup};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// A window of the app: `None` the first, else the id `open_window` gave it.
pub(crate) type Window = Option<Arc<str>>;

enum Work {
    Once(Box<dyn FnOnce()>),
    Every(Duration, Rc<RefCell<dyn FnMut()>>),
}

struct Entry {
    owner: Option<Owner>,
    work: Work,
}

type FrameCallback = Box<dyn FnOnce(u64)>;

struct Frame {
    id: u64,
    window: Window,
    owner: Option<Owner>,
    callback: FrameCallback,
}

#[derive(Default)]
struct Timers {
    next: u64,
    /// By when each is due (since `start`) and its id.
    due: BTreeMap<(Duration, u64), Entry>,
    /// Ids of live timers, to find one to cancel.
    when: rustc_hash::FxHashMap<u64, Duration>,
    frames: Vec<Frame>,
    /// Each window frame callbacks wait for, with how many.
    waiting: Vec<(Window, usize)>,
    /// The windows last told that callbacks wait (`frameCallbacks`).
    frames_sent: Vec<Window>,
    start: Option<Instant>,
    /// A headless app's clock.
    clock: Option<Duration>,
}

impl Timers {
    fn now(&mut self) -> Duration {
        match self.clock {
            Some(clock) => clock,
            None => self.start.get_or_insert_with(Instant::now).elapsed(),
        }
    }

    fn id(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    /// One more frame callback waits for `window`.
    fn wait_for(&mut self, window: &Window) {
        match self.waiting.iter_mut().find(|(at, _)| at == window) {
            Some((_, count)) => *count += 1,
            None => self.waiting.push((window.clone(), 1)),
        }
    }

    /// One frame callback of `window` was cancelled.
    fn unwait(&mut self, window: &Window) {
        if let Some(at) = self.waiting.iter().position(|(at, _)| at == window) {
            self.waiting[at].1 -= 1;
            if self.waiting[at].1 == 0 {
                self.waiting.swap_remove(at);
            }
        }
    }
}

thread_local! {
    static TIMERS: RefCell<Timers> = RefCell::new(Timers::default());
}

/// A pending timer or frame callback: `cancel` stops it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timer(u64);

impl Timer {
    pub fn cancel(self) {
        let removed = TIMERS.with(|timers| {
            let mut timers = timers.borrow_mut();
            let entry = timers
                .when
                .remove(&self.0)
                .and_then(|at| timers.due.remove(&(at, self.0)));
            let frame = timers
                .frames
                .iter()
                .position(|frame| frame.id == self.0)
                .map(|at| timers.frames.remove(at));
            if let Some(frame) = &frame {
                timers.unwait(&frame.window);
            }
            (entry, frame)
        });
        drop(removed);
    }
}

fn schedule(delay: Duration, work: Work) -> Timer {
    let owner = Owner::current();
    let id = TIMERS.with(|timers| {
        let mut timers = timers.borrow_mut();
        let id = timers.id();
        let at = timers.now() + delay;
        timers.due.insert((at, id), Entry { owner, work });
        timers.when.insert(id, at);
        id
    });
    let timer = Timer(id);
    if owner.is_some() {
        on_cleanup(move || timer.cancel());
    }
    timer
}

/// Runs `work` once, `delay` from now.
pub fn set_timeout(delay: Duration, work: impl FnOnce() + 'static) -> Timer {
    schedule(delay, Work::Once(Box::new(work)))
}

/// Runs `work` every `period` from now until cancelled.
pub fn set_interval(period: Duration, work: impl FnMut() + 'static) -> Timer {
    schedule(period, Work::Every(period, Rc::new(RefCell::new(work))))
}

/// Runs `callback` with the window's frame count once the next frame it asked for shows: the
/// current component's window (the first one outside `open_window`'s).
pub fn request_frame(callback: impl FnOnce(u64) + 'static) -> Timer {
    request_frame_in(crate::api::current_window(), callback)
}

/// `request_frame` for `window`'s next frame.
pub(crate) fn request_frame_in(window: Window, callback: impl FnOnce(u64) + 'static) -> Timer {
    let owner = Owner::current();
    let id = TIMERS.with(|timers| {
        let mut timers = timers.borrow_mut();
        let id = timers.id();
        timers.wait_for(&window);
        timers.frames.push(Frame {
            id,
            window,
            owner,
            callback: Box::new(callback),
        });
        id
    });
    let timer = Timer(id);
    if owner.is_some() {
        on_cleanup(move || timer.cancel());
    }
    timer
}

/// A new app's timers: none, on the real clock (`headless`: on its own, at 0).
pub(crate) fn reset(headless: bool) {
    let old = TIMERS.with(|timers| {
        std::mem::replace(
            &mut *timers.borrow_mut(),
            Timers {
                clock: headless.then_some(Duration::ZERO),
                ..Timers::default()
            },
        )
    });
    drop(old);
}

/// How long the loop may wait before the next timer is due; `None` without timers.
pub(crate) fn wait() -> Option<Duration> {
    TIMERS.with(|timers| {
        let mut timers = timers.borrow_mut();
        let (at, _) = *timers.due.keys().next()?;
        Some(at.saturating_sub(timers.now()))
    })
}

/// A timer due: the owner it runs under and what it runs.
pub(crate) type Due = (Option<Owner>, Box<dyn FnOnce()>);

/// Takes the timers due now, in order; an interval is due again a period on.
pub(crate) fn take_due() -> Vec<Due> {
    let mut out: Vec<Due> = Vec::new();
    TIMERS.with(|timers| {
        let mut timers = timers.borrow_mut();
        let now = timers.now();
        while let Some(entry) = timers.due.first_entry() {
            if entry.key().0 > now {
                break;
            }
            let ((at, id), Entry { owner, work }) = entry.remove_entry();
            timers.when.remove(&id);
            match work {
                Work::Once(work) => out.push((owner, work)),
                Work::Every(period, work) => {
                    let run = work.clone();
                    out.push((owner, Box::new(move || (run.borrow_mut())())));
                    // Late rounds are not made up: the next is a period after this one, or now.
                    let next = (at + period).max(now + Duration::from_millis(1));
                    timers.due.insert(
                        (next, id),
                        Entry {
                            owner,
                            work: Work::Every(period, work),
                        },
                    );
                    timers.when.insert(id, next);
                }
            }
        }
    });
    out
}

/// The windows to tell whether frame callbacks wait for them (`frameCallbacks`): those whose
/// answer changed since they were told last.
pub(crate) fn frames_change() -> Vec<(Window, bool)> {
    TIMERS.with(|timers| {
        let timers = &mut *timers.borrow_mut();
        let mut changes = Vec::new();
        timers.frames_sent.retain(|window| {
            let waits = timers.waiting.iter().any(|(at, _)| at == window);
            if !waits {
                changes.push((window.clone(), false));
            }
            waits
        });
        for (window, _) in &timers.waiting {
            if !timers.frames_sent.contains(window) {
                timers.frames_sent.push(window.clone());
                changes.push((window.clone(), true));
            }
        }
        changes
    })
}

/// A frame of `window` showed: the callbacks waiting for it, with the frame count.
pub(crate) fn take_frames(window: &Window) -> Vec<(Option<Owner>, FrameCallback)> {
    let frames = TIMERS.with(|timers| {
        let timers = &mut *timers.borrow_mut();
        let at = timers.waiting.iter().position(|(at, _)| at == window)?;
        timers.waiting.swap_remove(at);
        Some(if timers.waiting.is_empty() {
            std::mem::take(&mut timers.frames)
        } else {
            let (mine, others) = std::mem::take(&mut timers.frames)
                .into_iter()
                .partition(|frame| frame.window == *window);
            timers.frames = others;
            mine
        })
    });
    frames
        .unwrap_or_default()
        .into_iter()
        .map(|frame| (frame.owner, frame.callback))
        .collect()
}

/// `window` closed: its frame callbacks go, and it is told nothing more.
pub(crate) fn window_closed(window: &Window) {
    let gone = TIMERS.with(|timers| {
        let timers = &mut *timers.borrow_mut();
        timers.frames_sent.retain(|sent| sent != window);
        let at = timers.waiting.iter().position(|(at, _)| at == window)?;
        timers.waiting.swap_remove(at);
        let (gone, others): (Vec<Frame>, Vec<Frame>) = std::mem::take(&mut timers.frames)
            .into_iter()
            .partition(|frame| frame.window == *window);
        timers.frames = others;
        Some(gone)
    });
    drop(gone);
}

/// The windows other than the first that frame callbacks wait for.
#[cfg(any(test, feature = "testing"))]
pub(crate) fn opened_windows_waiting() -> Vec<Arc<str>> {
    TIMERS.with(|timers| {
        timers
            .borrow()
            .waiting
            .iter()
            .filter_map(|(window, _)| window.clone())
            .collect()
    })
}

/// A headless app's clock moves on by `by`.
#[cfg(any(test, feature = "testing"))]
pub(crate) fn advance(by: Duration) {
    TIMERS.with(|timers| {
        let mut timers = timers.borrow_mut();
        if let Some(clock) = timers.clock.as_mut() {
            *clock += by;
        }
    });
}
