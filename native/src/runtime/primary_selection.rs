//! The PRIMARY selection (Linux): selecting text in a field or selectable text offers it, and a
//! middle press in an editable field pastes it at the pointer. A worker thread holds the
//! clipboard connection (arboard's X11 one, which serves the selection while it lives; on
//! Wayland through XWayland): the event loop hands it the latest selection without waiting on
//! the display server. It starts with the first selection or middle press.
use std::sync::mpsc;

/// Where the worker reads and writes the PRIMARY selection.
pub(crate) trait Backend {
    fn set(&mut self, text: &str) -> Result<(), String>;
    fn get(&mut self) -> Result<Option<String>, String>;
}

pub(crate) enum Request {
    /// The selection's text.
    Offer(String),
    /// The selection's text for a middle press on field `id`.
    Paste(String),
}

/// Takes a middle press's field and the PRIMARY text, on the worker's thread.
pub(crate) type Deliver = Box<dyn Fn(String, String) + Send>;

/// The worker's queue; none before the first request, and none for good once it ended (no
/// display server to reach).
#[derive(Default)]
pub(crate) struct PrimarySelection {
    requests: Option<mpsc::Sender<Request>>,
    ended: bool,
}

impl PrimarySelection {
    /// Queues `request`, starting the worker (`start`) on the first one.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub(crate) fn send(&mut self, request: Request, start: impl FnOnce() -> mpsc::Sender<Request>) {
        if self.ended {
            return;
        }
        let requests = self.requests.get_or_insert_with(start);
        if requests.send(request).is_err() {
            self.requests = None;
            self.ended = true;
        }
    }
}

/// Starts the worker on the backend `open` gives (none: it ends, and so does the queue).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn spawn<B: Backend>(
    open: impl FnOnce() -> Option<B> + Send + 'static,
    deliver: Deliver,
) -> mpsc::Sender<Request> {
    let (sender, receiver) = mpsc::channel();
    let _ = std::thread::Builder::new()
        .name("tarve-primary".into())
        .spawn(move || {
            if let Some(mut backend) = open() {
                serve(&mut backend, &receiver, &deliver);
            }
        });
    sender
}

/// Serves requests in order until the queue closes. Offers waiting together (a selection
/// extended by keys faster than the display server answers) are one, the latest, set before
/// the paste after them.
pub(crate) fn serve(
    backend: &mut impl Backend,
    requests: &mpsc::Receiver<Request>,
    deliver: &dyn Fn(String, String),
) {
    while let Ok(first) = requests.recv() {
        let mut offer = None;
        for request in std::iter::once(first).chain(requests.try_iter()) {
            match request {
                Request::Offer(text) => offer = Some(text),
                Request::Paste(id) => {
                    if let Some(text) = offer.take() {
                        let _ = backend.set(&text);
                    }
                    if let Ok(Some(text)) = backend.get() {
                        deliver(id, text);
                    }
                }
            }
        }
        if let Some(text) = offer {
            let _ = backend.set(&text);
        }
    }
}

#[cfg(target_os = "linux")]
impl super::App {
    /// Starts the worker, which reports a middle press's text to this window.
    fn primary_worker(&self) -> impl FnOnce() -> mpsc::Sender<Request> + use<> {
        let proxy = super::CommandProxy {
            proxy: self.event_proxy.clone(),
            window: self.events.window.clone(),
        };
        move || {
            spawn(
                Arboard::open,
                Box::new(move |id, text| {
                    proxy.send(crate::protocol::Command::PrimaryText { id, text });
                }),
            )
        }
    }

    /// Offers a selection made since the last call (`Tree::take_primary_selection`).
    pub(super) fn offer_primary_selection(&mut self) {
        if let Some(text) = self.tree.take_primary_selection() {
            let worker = self.primary_worker();
            self.primary.send(Request::Offer(text), worker);
        }
    }

    /// A middle press: over an editable field, it takes the caret to the pointer and asks for
    /// the PRIMARY selection, which `Command::PrimaryText` types there. The focus events.
    pub(super) fn paste_primary_selection(&mut self) -> Vec<crate::event::Event> {
        let (target, events) = self.tree.primary_paste_target();
        if let Some(id) = target {
            let worker = self.primary_worker();
            self.primary.send(Request::Paste(id), worker);
        }
        events
    }
}

/// arboard's PRIMARY selection: X11, or XWayland on Wayland.
#[cfg(target_os = "linux")]
pub(crate) struct Arboard(arboard::Clipboard);

#[cfg(target_os = "linux")]
impl Arboard {
    pub(crate) fn open() -> Option<Self> {
        arboard::Clipboard::new().ok().map(Self)
    }
}

#[cfg(target_os = "linux")]
impl Backend for Arboard {
    fn set(&mut self, text: &str) -> Result<(), String> {
        use arboard::{LinuxClipboardKind, SetExtLinux};
        self.0
            .set()
            .clipboard(LinuxClipboardKind::Primary)
            .text(text.to_owned())
            .map_err(|error| error.to_string())
    }

    fn get(&mut self) -> Result<Option<String>, String> {
        use arboard::{GetExtLinux, LinuxClipboardKind};
        match self.0.get().clipboard(LinuxClipboardKind::Primary).text() {
            Ok(text) => Ok(Some(text)),
            Err(arboard::Error::ContentNotAvailable) => Ok(None),
            Err(error) => Err(error.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// A PRIMARY selection in memory that records each text set on it.
    struct Fake {
        text: Option<String>,
        sets: Arc<Mutex<Vec<String>>>,
    }

    impl Backend for Fake {
        fn set(&mut self, text: &str) -> Result<(), String> {
            self.sets.lock().unwrap().push(text.to_owned());
            self.text = Some(text.to_owned());
            Ok(())
        }
        fn get(&mut self) -> Result<Option<String>, String> {
            Ok(self.text.clone())
        }
    }

    #[test]
    fn offers_waiting_together_set_the_selection_once_and_a_paste_reads_the_latest() {
        let sets = Arc::new(Mutex::new(vec![]));
        let mut fake = Fake {
            text: Some("from another app".into()),
            sets: sets.clone(),
        };
        let (sender, receiver) = mpsc::channel();
        sender.send(Request::Paste("before".into())).unwrap();
        sender.send(Request::Offer("h".into())).unwrap();
        sender.send(Request::Offer("he".into())).unwrap();
        sender.send(Request::Offer("hel".into())).unwrap();
        sender.send(Request::Paste("field".into())).unwrap();
        sender.send(Request::Offer("hello".into())).unwrap();
        sender.send(Request::Offer("hello!".into())).unwrap();
        drop(sender);
        let pasted = Mutex::new(vec![]);
        serve(&mut fake, &receiver, &|id, text| {
            pasted.lock().unwrap().push((id, text))
        });
        assert_eq!(*sets.lock().unwrap(), ["hel", "hello!"]);
        assert_eq!(
            *pasted.lock().unwrap(),
            [
                ("before".to_string(), "from another app".to_string()),
                ("field".to_string(), "hel".to_string())
            ]
        );
    }

    #[test]
    fn a_worker_that_ended_is_not_started_again() {
        let mut primary = PrimarySelection::default();
        let started = std::cell::Cell::new(0);
        // A worker that found no display server: its queue is closed.
        let start = || {
            started.set(started.get() + 1);
            mpsc::channel().0
        };
        primary.send(Request::Offer("a".into()), start);
        primary.send(Request::Offer("b".into()), start);
        primary.send(Request::Paste("field".into()), start);
        assert_eq!(started.get(), 1);
    }
}
