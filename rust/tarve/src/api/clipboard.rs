//! The system clipboard: each read or write is one `clipboard` request, and `on_change` keeps
//! native's clipboard watch on while it has a listener. `app.clipboard()` and `CLIPBOARD` (the
//! running app's) are the same clipboard.
use super::listeners::{Listeners, Shared, Subscription};
use super::request::Request;
use super::{AppHandle, Error, methods, unexpected, with_state};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use tarve_native::host::{self, ClipboardAnswer, Command, Event, ImageSource};

/// A clipboard image: straight RGBA rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipboardImage {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

/// The clipboard changed, or watching it stopped (`supported: false`, with why).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipboardChange {
    pub supported: bool,
    pub error: Option<String>,
}

/// A write's options: `sensitive` keeps it out of clipboard history and cloud sync.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ClipboardWrite {
    pub sensitive: bool,
}

/// The system clipboard, through the app's first window (or `app`'s window).
#[derive(Clone, Debug)]
pub struct AppClipboard {
    app: Option<AppHandle>,
}

/// The running app's clipboard (`clipboard.ts` `CLIPBOARD`).
pub const CLIPBOARD: AppClipboard = AppClipboard { app: None };

type ChangeListeners = Listeners<dyn FnMut(&ClipboardChange)>;

/// Each window's `on_change` listeners (`None`: the first window's), each window watching while it
/// has one, as each TSX window's app does.
#[derive(Default)]
pub(crate) struct Watch {
    windows: Vec<(Option<Arc<str>>, ChangeListeners)>,
}

impl Watch {
    fn of(&mut self, window: &Option<Arc<str>>) -> Option<&mut ChangeListeners> {
        self.windows
            .iter_mut()
            .find(|(at, _)| at == window)
            .map(|(_, listeners)| listeners)
    }

    /// `window` closed: its listeners go with its watch.
    pub(crate) fn window_closed(&mut self, window: &Arc<str>) -> Option<ChangeListeners> {
        let at = self
            .windows
            .iter()
            .position(|(at, _)| at.as_ref() == Some(window))?;
        Some(self.windows.swap_remove(at).1)
    }
}

/// `clipboardChange` of `window`: its listeners hear it; one that says watching stopped drops them
/// all (the next `on_change` asks again).
pub(crate) fn observe(event: &Event, window: Option<&Arc<str>>) {
    let Event::ClipboardChange(change) = event else {
        return;
    };
    let change = ClipboardChange {
        supported: change.supported,
        error: if change.supported {
            None
        } else {
            Some(
                change
                    .error
                    .clone()
                    .unwrap_or_else(|| "watching the clipboard is not supported".into()),
            )
        },
    };
    let window = window.cloned();
    let listeners = with_state(|state| {
        let watch = &mut state.clipboard;
        let snapshot = watch.of(&window)?.snapshot();
        if !change.supported {
            watch.windows.retain(|(at, _)| *at != window);
        }
        Some(snapshot)
    })
    .flatten()
    .unwrap_or_default();
    for listener in listeners {
        super::guard(|| (listener.borrow_mut())(&change));
    }
}

impl AppClipboard {
    fn app(&self) -> AppHandle {
        self.app
            .clone()
            .unwrap_or_else(|| super::active_app("CLIPBOARD"))
    }

    fn request<T: Send + 'static>(
        &self,
        action: &'static str,
        format: &'static str,
        fill: impl FnOnce(&mut host::Clipboard) + Send + 'static,
        pick: impl FnOnce(ClipboardAnswer) -> T + Send + 'static,
    ) -> Request<T> {
        host::install_clipboard();
        self.app().request(
            move |request_id| {
                let mut command = host::Clipboard {
                    request_id,
                    action: action.into(),
                    format: Some(format.into()),
                    text: None,
                    html: None,
                    image: None,
                    files: None,
                    sensitive: false,
                };
                fill(&mut command);
                Command::Clipboard(command)
            },
            move |event| match event {
                Event::Clipboard(answer) => match (&answer.error, answer.supported) {
                    (None, true) => Ok(pick(answer)),
                    (error, _) => Err(Error::Native(format!(
                        "clipboard {action} {format}: {}",
                        error.as_deref().unwrap_or("not supported")
                    ))),
                },
                _ => unexpected("clipboard"),
            },
        )
    }

    fn write(
        &self,
        format: &'static str,
        fill: impl FnOnce(&mut host::Clipboard) + Send + 'static,
    ) -> Request<()> {
        self.request("write", format, fill, |_| ())
    }

    fn read<T: Send + 'static>(
        &self,
        format: &'static str,
        pick: impl FnOnce(ClipboardAnswer) -> T + Send + 'static,
    ) -> Request<T> {
        self.request("read", format, |_| {}, pick)
    }

    pub fn read_text(&self) -> Request<Option<String>> {
        self.read("text", |answer| answer.text)
    }

    pub fn write_text(&self, text: &str, options: ClipboardWrite) -> Request<()> {
        let text = text.to_string();
        self.write("text", move |command| {
            command.text = Some(text);
            command.sensitive = options.sensitive;
        })
    }

    pub fn read_html(&self) -> Request<Option<String>> {
        self.read("html", |answer| answer.html)
    }

    /// HTML, with `text` for the apps that take plain text.
    pub fn write_html(
        &self,
        html: &str,
        text: Option<&str>,
        options: ClipboardWrite,
    ) -> Request<()> {
        let html = html.to_string();
        let text = text.filter(|text| !text.is_empty()).map(str::to_string);
        self.write("html", move |command| {
            command.html = Some(html);
            command.text = text;
            command.sensitive = options.sensitive;
        })
    }

    pub fn read_image(&self) -> Request<Option<ClipboardImage>> {
        // The system's image is decoded here.
        host::install_image_codecs();
        self.read("image", |answer| {
            answer.image.map(|image| ClipboardImage {
                width: image.width,
                height: image.height,
                rgba: image.rgba.to_vec(),
            })
        })
    }

    /// Image bytes or pixels.
    pub fn write_image(&self, image: ImageSource, options: ClipboardWrite) -> Request<()> {
        self.write("image", move |command| {
            command.image = Some(host::SystemImage::new(image));
            command.sensitive = options.sensitive;
        })
    }

    pub fn read_files(&self) -> Request<Option<Vec<String>>> {
        self.read("files", |answer| answer.files)
    }

    pub fn write_files(&self, paths: Vec<String>, options: ClipboardWrite) -> Request<()> {
        if paths.is_empty() || paths.iter().any(String::is_empty) {
            return Request::done(super::invalid(
                "clipboard write_files takes a non-empty list of paths",
            ));
        }
        self.write("files", move |command| {
            command.files = Some(paths);
            command.sensitive = options.sensitive;
        })
    }

    /// Hears each change of the system clipboard, through this handle's window (as long as it is
    /// open). App thread only.
    pub fn on_change(&self, listener: impl FnMut(&ClipboardChange) + 'static) -> Subscription {
        host::install_clipboard();
        let app = self.app();
        app.app_thread("clipboard on_change");
        let listener: Shared<dyn FnMut(&ClipboardChange)> = Rc::new(RefCell::new(listener));
        let window = app.window.clone();
        let Some(id) = with_state(|state| {
            if !state.windows.is_open(window.as_ref()) {
                return None;
            }
            let watch = &mut state.clipboard;
            if watch.of(&window).is_none() {
                watch.windows.push((window.clone(), Listeners::default()));
                crate::app::queue(super::wrap(
                    &window,
                    Command::ClipboardWatch { watching: true },
                ));
            }
            Some(watch.of(&window).expect("added").add(listener))
        })
        .flatten() else {
            return Subscription::none();
        };
        Subscription::new(move || {
            with_state(|state| {
                let watch = &mut state.clipboard;
                if let Some(listeners) = watch.of(&window)
                    && listeners.remove(id)
                    && listeners.is_empty()
                {
                    watch.windows.retain(|(at, _)| *at != window);
                    crate::app::queue(super::wrap(
                        &window,
                        Command::ClipboardWatch { watching: false },
                    ));
                }
            });
        })
    }
}

methods! { METHODS;
    /// The system clipboard.
    pub fn clipboard(&self) -> AppClipboard {
        AppClipboard { app: Some(self.clone()) }
    }
}
