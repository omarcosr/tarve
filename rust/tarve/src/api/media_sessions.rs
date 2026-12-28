//! Other apps' media sessions (@tarve/core media-sessions.ts): what each one plays, its play,
//! pause and skip controls, and the changes of the list. Windows' media transport controls and
//! the MPRIS players of Linux's session bus (native's `media_sessions`); none elsewhere.
//!
//! Nothing runs until the app asks: a read or a control runs on a thread of its own (another app
//! may hold it, an MPRIS player a D-Bus call for 25 s), and the watch is native's one thread while
//! anyone listens, the list it keeps shared rather than copied.
use super::listeners::{Shared, Subscription};
use super::request::Request;
use super::{Error, State, functions, invalid, report, with_state};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use tarve_native::host;

pub use host::MediaAction as SystemMediaSessionAction;
pub use host::{ExternalMediaSession, MediaArtwork};

/// The platforms with other apps' media sessions.
const HAS_SESSIONS: bool = cfg!(any(target_os = "windows", target_os = "linux"));

type Listener = dyn FnMut(&[ExternalMediaSession]);

/// The watch while anyone listens: the listeners in the order they came, and the version of the
/// list they last got (0 until the watch published one).
#[derive(Default)]
pub(crate) struct Watch {
    next: u64,
    listeners: Vec<(u64, Shared<Listener>)>,
    watching: bool,
    version: u64,
}

impl Watch {
    /// Adds `listener`, starting the watch for the first: its id, and whether the watch published
    /// a list already.
    fn add(&mut self, listener: Shared<Listener>) -> Result<(u64, bool), Error> {
        self.next += 1;
        let id = self.next;
        self.listeners.push((id, listener));
        if !self.watching {
            let proxy = crate::app::proxy();
            if let Err(error) =
                host::media_sessions_watch(move |version| proxy.post(move || changed(version)))
            {
                self.listeners.retain(|(entry, _)| *entry != id);
                return Err(Error::Native(format!(
                    "on_system_media_sessions_change: {error}"
                )));
            }
            self.watching = true;
            self.version = 0;
        }
        Ok((id, self.version > 0))
    }

    /// Removes listener `id`; the watch stops with the last one.
    fn remove(&mut self, id: u64) {
        self.listeners.retain(|(entry, _)| *entry != id);
        if self.listeners.is_empty() && self.watching {
            self.watching = false;
            self.version = 0;
            host::media_sessions_unwatch();
        }
    }

    fn contains(&self, id: u64) -> bool {
        self.listeners.iter().any(|(entry, _)| *entry == id)
    }

    /// The watch published a list, which native keeps: reads take it without asking the system.
    fn published(&self) -> bool {
        self.watching && self.version > 0
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        if self.watching {
            host::media_sessions_unwatch();
        }
    }
}

/// The app's watch, made by its first listener.
fn watch(state: &mut State) -> &mut Watch {
    let watch = state
        .media_sessions
        .get_or_insert_with(|| Box::new(Watch::default()));
    watch
        .downcast_mut()
        .expect("the app's media sessions watch is a Watch")
}

/// The app's watch, once a listener made it.
fn made(state: &State) -> Option<&Watch> {
    state.media_sessions.as_ref()?.downcast_ref()
}

/// The watch's list changed to `version` (on the app thread).
fn changed(version: u64) {
    let listeners = with_state(|state| {
        let watch = state.media_sessions.as_mut()?.downcast_mut::<Watch>()?;
        // Several changes queued while the app was busy: the list read now already has the last.
        if !watch.watching || version <= watch.version {
            return None;
        }
        watch.version = version;
        Some(watch.listeners.clone())
    })
    .flatten();
    if let Some(listeners) = listeners {
        deliver(listeners);
    }
}

/// Gives the list the watch keeps to `to`, each still listening.
fn deliver(to: Vec<(u64, Shared<Listener>)>) {
    deliver_with(to, host::media_sessions);
}

/// `deliver` with the list `read` gives. With nobody of `to` left listening to a published list (they
/// went while it waited, or the watch started over) it reads nothing: without a published list a
/// read asks the system on the app thread, which an MPRIS player may hold for 25 s.
fn deliver_with(
    to: Vec<(u64, Shared<Listener>)>,
    read: impl FnOnce() -> Result<Arc<[ExternalMediaSession]>, String>,
) {
    let listening = |id: u64| {
        with_state(|state| made(state).is_some_and(|watch| watch.published() && watch.contains(id)))
            == Some(true)
    };
    if !to.iter().any(|(id, _)| listening(*id)) {
        return;
    }
    let sessions = match read() {
        Ok(sessions) => sessions,
        Err(error) => return report(format!("on_system_media_sessions_change: {error}")),
    };
    for (id, listener) in to {
        if listening(id) {
            (listener.borrow_mut())(&sessions);
        }
    }
}

/// Runs `work` on a thread of its own, its result completing the request.
fn off_thread<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, Error> + Send + 'static,
) -> Request<T> {
    let (request, resolver) = Request::new();
    std::thread::spawn(move || resolver.resolve(work()));
    request
}

functions! { FUNCTIONS;
    /// The media sessions of every app on the system (what each one plays, whether it is
    /// playing), the one media keys reach marked `current`: Windows' sessions, the MPRIS players
    /// of Linux's session bus (none without a bus). Empty on macOS and Android. Artwork comes as
    /// the image file's bytes.
    pub fn system_media_sessions() -> Request<Arc<[ExternalMediaSession]>> {
        if !HAS_SESSIONS {
            return Request::done(Ok(Arc::from([])));
        }
        // While on_system_media_sessions_change listens, the list it keeps: no call into the system.
        if with_state(|state| made(state).is_some_and(Watch::published)) == Some(true) {
            return Request::done(host::media_sessions().map_err(Error::Native));
        }
        off_thread(|| host::media_sessions().map_err(|error| Error::Native(format!("system_media_sessions: {error}"))))
    }

    /// Asks another app's media session (by `app_id`, as `system_media_sessions` lists it) to
    /// play, pause, toggle, or skip to the next or previous track: whether the app accepted. False
    /// when it refused, says it cannot (an MPRIS player's `CanGoNext`…) or no session has that id,
    /// and always on macOS and Android.
    pub fn control_system_media_session(app_id: &str, action: SystemMediaSessionAction) -> Request<bool> {
        if app_id.is_empty() {
            return Request::done(invalid("control_system_media_session: app_id must be a non-empty string"));
        }
        if !HAS_SESSIONS {
            return Request::done(Ok(false));
        }
        let app_id = app_id.to_string();
        off_thread(move || {
            host::media_session_control(&app_id, action).map_err(|error| Error::Native(format!("control_system_media_session: {error}")))
        })
    }

    /// Calls `listener` with every app's media sessions now and whenever they change: an app
    /// starts or stops playing, the current session, the track, the play state or the timeline.
    /// System events, not polling: one native thread follows them, and a burst of events gives one
    /// call. While anyone listens, `system_media_sessions` answers from the same list without
    /// asking the system. The watch stops with the last listener. On macOS and Android the
    /// listener gets an empty list once. `position` is where the track was when the app last
    /// published its timeline: advance it while `playing`. App thread only.
    pub fn on_system_media_sessions_change(listener: impl FnMut(&[ExternalMediaSession]) + 'static) -> Result<Subscription, Error> {
        if !HAS_SESSIONS {
            let active = Rc::new(Cell::new(true));
            let listener = RefCell::new(listener);
            let live = active.clone();
            crate::post(move || {
                if live.get() {
                    (listener.borrow_mut())(&[]);
                }
            });
            return Ok(Subscription::new(move || active.set(false)));
        }
        let listener: Shared<Listener> = Rc::new(RefCell::new(listener));
        let (id, published) = with_state(|state| watch(state).add(listener.clone())).ok_or(Error::Closed)??;
        // Its first list: the kept one once the watch published one; else the watch's first
        // publish reaches every listener.
        if published {
            crate::post(move || deliver(vec![(id, listener)]));
        }
        Ok(Subscription::new(move || {
            with_state(|state| watch(state).remove(id));
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_read_and_a_control_answer_off_the_app_thread() {
        let sessions = system_media_sessions().wait();
        assert!(sessions.is_ok(), "{sessions:?}");
        assert!(matches!(
            control_system_media_session("", SystemMediaSessionAction::Play).wait(),
            Err(Error::Invalid(_))
        ));
        let missing = control_system_media_session(
            "tarve.test.no-such-app",
            SystemMediaSessionAction::Toggle,
        )
        .wait();
        assert_eq!(missing, Ok(false), "no session has that id");
    }

    #[test]
    fn a_delivery_nobody_listens_to_any_more_reads_nothing() {
        use crate::prelude::*;
        use crate::testing::Headless;
        let _app = Headless::new(|| view! { <div /> }, None);
        with_state(|state| {
            watch(state);
        });
        let heard = Rc::new(Cell::new(false));
        let seen = heard.clone();
        let listener: Shared<Listener> =
            Rc::new(RefCell::new(move |_: &[ExternalMediaSession]| {
                seen.set(true)
            }));
        deliver_with(vec![(1, listener)], || {
            panic!("a delivery nobody listens to read the sessions")
        });
        assert!(!heard.get());
    }

    #[cfg(windows)]
    #[test]
    fn the_watch_publishes_to_its_listeners_and_stops_with_the_last() {
        use crate::prelude::*;
        use crate::testing::Headless;
        use std::time::{Duration, Instant};
        let mut app = Headless::new(|| view! { <div /> }, None);
        let heard: Rc<Cell<usize>> = Rc::default();
        let count = heard.clone();
        let subscription =
            on_system_media_sessions_change(move |_| count.set(count.get() + 1)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        while heard.get() == 0 {
            assert!(Instant::now() < deadline, "the watch published no list");
            std::thread::sleep(Duration::from_millis(10));
            app.advance(Duration::ZERO);
        }
        assert_eq!(
            with_state(|state| made(state).is_some_and(Watch::published)),
            Some(true)
        );
        // A second listener gets the kept list at once.
        let second: Rc<Cell<usize>> = Rc::default();
        let seen = second.clone();
        let other = on_system_media_sessions_change(move |_| seen.set(seen.get() + 1)).unwrap();
        app.advance(Duration::ZERO);
        assert_eq!(second.get(), 1);
        assert!(
            system_media_sessions().is_done(),
            "a read while watching answers from the kept list"
        );
        other.remove();
        subscription.remove();
        assert_eq!(
            with_state(|state| made(state).is_some_and(|watch| watch.watching)),
            Some(false)
        );
    }
}
