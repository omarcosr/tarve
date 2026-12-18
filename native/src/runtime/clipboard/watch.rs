//! `clipboardWatch`: one listener for the process runs while some window watches, on a thread of
//! its own, and each change it sees reaches every watching window as `clipboardChange`. Windows:
//! a message-only window registered with `AddClipboardFormatListener`. Linux: an X11 connection,
//! made on the listener's thread, that selects XFixes selection notifications on CLIPBOARD (on
//! Wayland through XWayland, which the compositor keeps in step with the Wayland clipboard;
//! without XWayland it cannot start). A listener that cannot start, or stops listening (its
//! connection broke), tells every watching window why, and they watch no more: the next watch
//! starts another. Nothing runs while no window watches.
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

#[cfg(target_os = "linux")]
mod x11;
#[cfg(target_os = "linux")]
use x11 as platform;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as platform;

/// What a listener calls on each change, from its thread.
pub(crate) type Changed = Arc<dyn Fn() + Send + Sync>;
/// What a listener calls, from its thread, when it cannot listen (any more), with why.
pub(crate) type Ended = Arc<dyn Fn(String) + Send + Sync>;
/// What a watching window is told: a change, or why its watch ended.
pub(crate) type Notify = Box<dyn Fn(Result<(), &str>) + Send>;

/// Calls `notify` on each clipboard change until the `Watch` is dropped, or with why it ended.
pub(crate) fn watch(notify: Notify) -> Result<Watch, String> {
    #[cfg(any(windows, target_os = "linux"))]
    {
        static WATCHERS: Watchers<platform::Listener> = Watchers::new();
        WATCHERS.watch(notify, platform::start)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = notify;
        Err(format!(
            "watching the clipboard is not supported on {}",
            super::TEXT_ONLY.unwrap_or(std::env::consts::OS)
        ))
    }
}

/// The windows watching, and the listener `L` running for them.
pub(crate) struct Watchers<L> {
    state: Mutex<State<L>>,
}

struct State<L> {
    next: u64,
    watching: Vec<(u64, Notify)>,
    /// Numbered as the watch that started it. Dropping it stops it.
    listener: Option<(u64, L)>,
}

impl<L: Send + 'static> Watchers<L> {
    pub(crate) const fn new() -> Self {
        Self {
            state: Mutex::new(State {
                next: 0,
                watching: Vec::new(),
                listener: None,
            }),
        }
    }

    fn state(&self) -> MutexGuard<'_, State<L>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Adds `notify`, starting the listener (`start`, given what a change and its end call) for
    /// the first. `start` only starts it: it may not wait for the display server.
    pub(crate) fn watch(
        &'static self,
        notify: Notify,
        start: impl FnOnce(Changed, Ended) -> Result<L, String>,
    ) -> Result<Watch, String> {
        let mut state = self.state();
        state.next += 1;
        let id = state.next;
        if state.listener.is_none() {
            let listener = start(
                Arc::new(|| self.changed()),
                Arc::new(move |error: String| self.ended(id, &error)),
            )?;
            state.listener = Some((id, listener));
        }
        state.watching.push((id, notify));
        drop(state);
        Ok(Watch { id, watchers: self })
    }

    fn changed(&self) {
        for (_, notify) in &self.state().watching {
            notify(Ok(()));
        }
    }

    /// The listener `listener` stopped listening: the windows watching are told why and watch no
    /// more. A listener stopped already (and maybe replaced) is no one's.
    fn ended(&self, listener: u64, error: &str) {
        let (stopped, watching) = {
            let mut state = self.state();
            if state
                .listener
                .as_ref()
                .is_none_or(|(current, _)| *current != listener)
            {
                return;
            }
            (state.listener.take(), std::mem::take(&mut state.watching))
        };
        for (_, notify) in &watching {
            notify(Err(error));
        }
        drop(stopped);
    }
}

trait Unwatch: Sync {
    fn unwatch(&self, id: u64);
    fn watching(&self, id: u64) -> bool;
}

impl<L: Send + 'static> Unwatch for Watchers<L> {
    fn unwatch(&self, id: u64) {
        let stopped = {
            let mut state = self.state();
            state.watching.retain(|(watch, _)| *watch != id);
            if state.watching.is_empty() {
                state.listener.take()
            } else {
                None
            }
        };
        // Stopped outside the lock: its thread may be waiting for it in `changed`.
        drop(stopped);
    }

    fn watching(&self, id: u64) -> bool {
        self.state().watching.iter().any(|(watch, _)| *watch == id)
    }
}

/// A window's watch: its notifications end when it is dropped, and the listener with the last.
pub(crate) struct Watch {
    id: u64,
    watchers: &'static dyn Unwatch,
}

impl Watch {
    /// False once its listener ended (`Ended`).
    pub(crate) fn live(&self) -> bool {
        self.watchers.watching(self.id)
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.watchers.unwatch(self.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// What `note` heard, in order: its name for a change, and with why its watch ended.
    fn note(heard: &Arc<Mutex<Vec<String>>>, name: &'static str) -> Notify {
        let heard = heard.clone();
        Box::new(move |change| {
            heard.lock().unwrap().push(match change {
                Ok(()) => name.to_string(),
                Err(error) => format!("{name}: {error}"),
            });
        })
    }

    #[test]
    fn one_listener_runs_while_windows_watch_and_each_hears_every_change() {
        static WATCHERS: Watchers<Listener> = Watchers::new();
        static CHANGED: Mutex<Option<Changed>> = Mutex::new(None);
        static STARTS: AtomicUsize = AtomicUsize::new(0);
        static STOPS: AtomicUsize = AtomicUsize::new(0);
        struct Listener;
        impl Drop for Listener {
            fn drop(&mut self) {
                STOPS.fetch_add(1, Ordering::SeqCst);
            }
        }
        let start = |changed: Changed, _: Ended| {
            STARTS.fetch_add(1, Ordering::SeqCst);
            *CHANGED.lock().unwrap() = Some(changed);
            Ok(Listener)
        };
        // The system's change, from the listener's thread.
        let change = || {
            let changed = CHANGED.lock().unwrap().clone().unwrap();
            std::thread::spawn(move || changed()).join().unwrap();
        };
        let heard = Arc::new(Mutex::new(vec![]));
        let first = WATCHERS.watch(note(&heard, "first"), start).unwrap();
        let second = WATCHERS.watch(note(&heard, "second"), start).unwrap();
        assert_eq!(STARTS.load(Ordering::SeqCst), 1);
        change();
        assert_eq!(*heard.lock().unwrap(), ["first", "second"]);
        drop(first);
        assert_eq!(STOPS.load(Ordering::SeqCst), 0);
        change();
        assert_eq!(*heard.lock().unwrap(), ["first", "second", "second"]);
        drop(second);
        assert_eq!(STOPS.load(Ordering::SeqCst), 1);
        // A change the stopped listener still reports reaches no one.
        change();
        assert_eq!(heard.lock().unwrap().len(), 3);
        let again = WATCHERS.watch(note(&heard, "again"), start).unwrap();
        assert_eq!(STARTS.load(Ordering::SeqCst), 2);
        change();
        assert_eq!(
            heard.lock().unwrap().last().map(String::as_str),
            Some("again")
        );
        drop(again);
        assert_eq!(STOPS.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_listener_that_cannot_start_leaves_no_watch() {
        static WATCHERS: Watchers<()> = Watchers::new();
        let heard = Arc::new(Mutex::new(vec![]));
        let failed = WATCHERS.watch(note(&heard, "failed"), |_, _| Err("no display".into()));
        assert_eq!(failed.err(), Some("no display".to_string()));
        let starts = AtomicUsize::new(0);
        let (sender, changes) = std::sync::mpsc::channel();
        let notify: Notify = Box::new(move |change| sender.send(change.is_ok()).unwrap());
        let watch = WATCHERS
            .watch(notify, |changed, _| {
                starts.fetch_add(1, Ordering::SeqCst);
                // A change while the listener starts waits for the watch to be in place.
                std::thread::spawn(move || changed());
                Ok(())
            })
            .unwrap();
        assert_eq!(starts.load(Ordering::SeqCst), 1);
        let timeout = std::time::Duration::from_secs(5);
        assert_eq!(changes.recv_timeout(timeout), Ok(true));
        assert!(heard.lock().unwrap().is_empty());
        drop(watch);
    }

    #[test]
    fn a_listener_that_stops_listening_tells_every_window_and_the_next_watch_starts_another() {
        static WATCHERS: Watchers<Listener> = Watchers::new();
        static ENDED: Mutex<Vec<Ended>> = Mutex::new(Vec::new());
        static STOPS: AtomicUsize = AtomicUsize::new(0);
        struct Listener;
        impl Drop for Listener {
            fn drop(&mut self) {
                STOPS.fetch_add(1, Ordering::SeqCst);
            }
        }
        let start = |_: Changed, ended: Ended| {
            ENDED.lock().unwrap().push(ended);
            Ok(Listener)
        };
        // The listener's end, from its thread.
        let end = |listener: usize, error: &'static str| {
            let ended = ENDED.lock().unwrap()[listener].clone();
            std::thread::spawn(move || ended(error.into()))
                .join()
                .unwrap();
        };
        let heard = Arc::new(Mutex::new(vec![]));
        let first = WATCHERS.watch(note(&heard, "first"), start).unwrap();
        let second = WATCHERS.watch(note(&heard, "second"), start).unwrap();
        assert!(first.live() && second.live());
        end(0, "the X11 connection broke");
        assert_eq!(
            *heard.lock().unwrap(),
            [
                "first: the X11 connection broke",
                "second: the X11 connection broke"
            ]
        );
        assert_eq!(STOPS.load(Ordering::SeqCst), 1);
        assert!(!first.live() && !second.live());
        let again = WATCHERS.watch(note(&heard, "again"), start).unwrap();
        assert_eq!(ENDED.lock().unwrap().len(), 2, "another listener started");
        // The ended listener's late report is no one's.
        end(0, "late");
        assert!(again.live());
        drop((first, second));
        assert_eq!(STOPS.load(Ordering::SeqCst), 1);
        drop(again);
        assert_eq!(STOPS.load(Ordering::SeqCst), 2);
        assert_eq!(heard.lock().unwrap().len(), 2);
    }
}
