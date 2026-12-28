//! Ctrl+C/X/V (and Ctrl+Insert, Shift+Insert) in text fields and text clients, the edit menu's
//! Copy, Cut and Paste, the app's `clipboard` requests (text, HTML, images and file lists) and
//! its `clipboardWatch` (`watch`): the system clipboard (arboard; the activity's on Android, text
//! only).
use super::*;
use crate::protocol::requests;
use crate::tree::{EditAction, TextClipboard};

mod watch;
pub(super) use watch::Watch;

/// The clipboard action a key with `modifiers` is: Ctrl+C, X and V, and Windows' and Linux's
/// Ctrl+Insert (copy) and Shift+Insert (paste).
pub(crate) fn clipboard_shortcut_action(
    key: &Key,
    modifiers: ModifiersState,
) -> Option<EditAction> {
    let (control, shift) = (modifiers.control_key(), modifiers.shift_key());
    match key {
        Key::Character(key) if control => match key.to_ascii_lowercase().as_str() {
            "c" => Some(EditAction::Copy),
            "x" => Some(EditAction::Cut),
            "v" => Some(EditAction::Paste),
            _ => None,
        },
        Key::Named(NamedKey::Insert) if control && !shift => Some(EditAction::Copy),
        Key::Named(NamedKey::Insert) if shift && !control => Some(EditAction::Paste),
        _ => None,
    }
}

/// Whether the system clipboard holds text: the edit menu's Paste is enabled then.
pub(super) fn has_text() -> bool {
    read_text().is_ok_and(|text| text.is_some_and(|text| !text.is_empty()))
}

#[cfg(not(target_os = "android"))]
impl TextClipboard for arboard::Clipboard {
    fn text(&mut self) -> Option<String> {
        self.get_text().ok()
    }
    fn set_text(&mut self, text: String) -> bool {
        arboard::Clipboard::set_text(self, text).is_ok()
    }
}

#[cfg(target_os = "android")]
struct ActivityClipboard;

#[cfg(target_os = "android")]
impl TextClipboard for ActivityClipboard {
    fn text(&mut self) -> Option<String> {
        crate::android::clipboard_text()
    }
    fn set_text(&mut self, text: String) -> bool {
        crate::android::set_clipboard_text(&text)
    }
}

#[cfg(target_os = "android")]
fn read_text() -> Result<Option<String>, String> {
    Ok(crate::android::clipboard_text())
}
#[cfg(not(target_os = "android"))]
fn read_text() -> Result<Option<String>, String> {
    let mut clipboard = arboard::Clipboard::new().map_err(|error| error.to_string())?;
    found(clipboard.get_text())
}

/// What an arboard read found: none when the clipboard holds no such content.
#[cfg(not(target_os = "android"))]
fn found<T>(read: Result<T, arboard::Error>) -> Result<Option<T>, String> {
    match read {
        Ok(value) => Ok(Some(value)),
        Err(arboard::Error::ContentNotAvailable) => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}

/// A kind of content a `clipboard` request reads or writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Format {
    Text,
    Html,
    Image,
    Files,
}

impl Format {
    fn named(name: Option<&str>) -> Result<Self, String> {
        match name.unwrap_or("text") {
            "text" => Ok(Self::Text),
            "html" => Ok(Self::Html),
            "image" => Ok(Self::Image),
            "files" => Ok(Self::Files),
            other => Err(format!("unknown clipboard format {other}")),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Html => "html",
            Self::Image => "image",
            Self::Files => "files",
        }
    }
}

/// An image's straight RGBA rows.
#[derive(Debug, PartialEq)]
#[cfg_attr(test, derive(Clone))]
pub(crate) struct Image {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

/// What a read found on the clipboard, or what a write puts there in place of what it held.
#[derive(Debug, PartialEq)]
#[cfg_attr(test, derive(Clone))]
pub(crate) enum Content {
    Text(String),
    /// HTML, and the plain text apps without HTML paste (none: they find no text).
    Html {
        html: String,
        text: Option<String>,
    },
    Image(Image),
    /// Paths of files and folders.
    Files(Vec<String>),
}

impl Content {
    fn format(&self) -> Format {
        match self {
            Self::Text(_) => Format::Text,
            Self::Html { .. } => Format::Html,
            Self::Image(_) => Format::Image,
            Self::Files(_) => Format::Files,
        }
    }
}

/// The system clipboard as requests use it.
pub(crate) trait Backend {
    /// The clipboard's content of `format`; none when it holds none of it.
    fn read(&mut self, format: Format) -> Result<Option<Content>, String>;
    /// Puts `content` in place of what the clipboard held; `sensitive` keeps it out of clipboard
    /// history, cloud sync and clipboard managers.
    fn write(&mut self, content: Content, sensitive: bool) -> Result<(), String>;
    /// At app exit, where the app serves what it wrote (X11): that goes to the clipboard manager,
    /// sensitive content is given up instead.
    fn hand_over(&mut self) {}
}

/// A checked `clipboard` request.
#[derive(Debug)]
pub(crate) enum Job {
    Read(Format),
    Write { data: Data, sensitive: bool },
}

/// What a write was given. Its image is decoded, and its files are looked up, when it runs.
#[derive(Debug)]
pub(crate) enum Data {
    Content(Content),
    Image(crate::protocol::SystemImage),
}

impl Job {
    fn format(&self) -> Format {
        match self {
            Self::Read(format) => *format,
            Self::Write {
                data: Data::Image(_),
                ..
            } => Format::Image,
            Self::Write {
                data: Data::Content(content),
                ..
            } => content.format(),
        }
    }
}

/// Checks a request: what it reads, or what it writes. An HTML write's empty `text` is none.
pub(crate) fn job(request: requests::Clipboard) -> Result<Job, String> {
    let format = Format::named(request.format.as_deref())?;
    match request.action.as_str() {
        "read" => Ok(Job::Read(format)),
        "write" => {
            let data = match format {
                Format::Text => Data::Content(Content::Text(request.text.unwrap_or_default())),
                Format::Html => Data::Content(Content::Html {
                    html: request.html.ok_or("an html write needs html")?,
                    text: request.text.filter(|text| !text.is_empty()),
                }),
                Format::Image => Data::Image(request.image.ok_or("an image write needs an image")?),
                Format::Files => match request.files {
                    Some(files) if !files.is_empty() => Data::Content(Content::Files(files)),
                    _ => return Err("a files write needs at least one path".into()),
                },
            };
            Ok(Job::Write {
                data,
                sensitive: request.sensitive,
            })
        }
        other => Err(format!("unknown clipboard action {other}")),
    }
}

/// The platform whose clipboard Tarve reads and writes as text only, without exclusions from
/// history: other kinds and sensitive writes are refused there, not done another way.
const TEXT_ONLY: Option<&str> = if cfg!(target_os = "android") {
    Some("Android")
} else if cfg!(target_os = "macos") {
    Some("macOS")
} else {
    None
};

/// Why `text_only` (`TEXT_ONLY`) cannot run `job`; none when it can.
fn unsupported(job: &Job, text_only: Option<&str>) -> Option<String> {
    let platform = text_only?;
    let format = job.format();
    if format != Format::Text {
        return Some(format!(
            "the {} clipboard is not supported on {platform}",
            format.name()
        ));
    }
    matches!(
        job,
        Job::Write {
            sensitive: true,
            ..
        }
    )
    .then(|| format!("sensitive clipboard writes are not supported on {platform}"))
}

/// Why a request failed. `Unsupported`: the platform cannot do it, or reach the clipboard.
#[derive(Debug, PartialEq)]
pub(crate) enum Failure {
    Unsupported(String),
    Error(String),
}

/// Runs `job` on `backend`: what a read found; none after a write.
pub(crate) fn run(backend: &mut impl Backend, job: Job) -> Result<Option<Content>, String> {
    let (data, sensitive) = match job {
        Job::Read(format) => return backend.read(format),
        Job::Write { data, sensitive } => (data, sensitive),
    };
    let content = match data {
        Data::Content(Content::Files(files)) => {
            // arboard leaves out a path it cannot open; the write fails on it instead.
            for path in &files {
                std::fs::metadata(path).map_err(|error| format!("cannot copy {path}: {error}"))?;
            }
            Content::Files(files)
        }
        Data::Content(content) => content,
        Data::Image(source) => {
            let (width, height, rgba) = crate::tree::system_drag::image_source_rgba(&source)
                .map_err(|error| format!("clipboard image: {error}"))?;
            Content::Image(Image {
                width: width as usize,
                height: height as usize,
                rgba,
            })
        }
    };
    backend.write(content, sensitive).map(|()| None)
}

/// The `clipboard` event answering `request_id`: what a read found (no field when nothing).
pub(crate) fn answer(request_id: &str, result: Result<Option<Content>, Failure>) -> Event {
    let mut answer = crate::event::ClipboardAnswer {
        error: None,
        files: None,
        html: None,
        image: None,
        request_id: request_id.to_string(),
        supported: true,
        text: None,
    };
    match result {
        Ok(None) => {}
        Ok(Some(Content::Text(text))) => answer.text = Some(text),
        Ok(Some(Content::Html { html, .. })) => answer.html = Some(html),
        Ok(Some(Content::Image(image))) => {
            answer.image = Some(crate::event::ImagePixels {
                height: image.height,
                rgba: image.rgba.into(),
                width: image.width,
            });
        }
        Ok(Some(Content::Files(files))) => answer.files = Some(files),
        Err(Failure::Unsupported(error)) => {
            answer.supported = false;
            answer.error = Some(error);
        }
        Err(Failure::Error(error)) => answer.error = Some(error),
    }
    Event::Clipboard(answer)
}

/// Answers a request once it ran.
pub(crate) type Reply = Box<dyn FnOnce(Result<Option<Content>, Failure>) + Send>;

#[cfg(target_os = "android")]
impl Backend for ActivityClipboard {
    fn read(&mut self, format: Format) -> Result<Option<Content>, String> {
        match format {
            Format::Text => Ok(crate::android::clipboard_text().map(Content::Text)),
            other => Err(format!(
                "the {} clipboard is not supported on Android",
                other.name()
            )),
        }
    }
    fn write(&mut self, content: Content, sensitive: bool) -> Result<(), String> {
        match content {
            Content::Text(text) if !sensitive => {
                if crate::android::set_clipboard_text(&text) {
                    Ok(())
                } else {
                    Err("the activity could not set the clipboard".into())
                }
            }
            _ => Err("only plain text is written to the clipboard on Android".into()),
        }
    }
}

/// arboard's clipboard: Win32's, X11's (XWayland's on Wayland), AppKit's.
#[cfg(not(target_os = "android"))]
struct Arboard(arboard::Clipboard);

#[cfg(not(target_os = "android"))]
impl Arboard {
    fn open() -> Result<Self, String> {
        arboard::Clipboard::new()
            .map(Self)
            .map_err(|error| error.to_string())
    }
}

/// The files a `paste` event carries: at most `MAX_PASTE_FILES`, without the paths that are not
/// Unicode (a string would name no file).
#[cfg(not(target_os = "android"))]
fn paste_files(paths: Vec<std::path::PathBuf>) -> Vec<String> {
    paths
        .into_iter()
        .filter_map(|path| path.into_os_string().into_string().ok())
        .take(MAX_PASTE_FILES)
        .collect()
}

/// What a file list read finds: none when the list is empty. One of more than `MAX_PASTE_FILES`
/// paths fails, as does one with a path that is not Unicode, which a protocol string cannot carry.
#[cfg(not(target_os = "android"))]
fn file_list(paths: Vec<std::path::PathBuf>) -> Result<Option<Content>, String> {
    if paths.is_empty() {
        return Ok(None);
    }
    if paths.len() > MAX_PASTE_FILES {
        return Err(format!(
            "the clipboard holds {} files; a read takes at most {MAX_PASTE_FILES}",
            paths.len()
        ));
    }
    paths
        .into_iter()
        .map(|path| {
            path.into_os_string().into_string().map_err(|path| {
                format!(
                    "the clipboard holds a path that is not valid Unicode: {}",
                    path.to_string_lossy()
                )
            })
        })
        .collect::<Result<_, _>>()
        .map(|files| Some(Content::Files(files)))
}

#[cfg(not(target_os = "android"))]
impl Backend for Arboard {
    /// Held to Tarve's paste limits (`arboard::MAX_READ_BYTES` and the image ones, past which
    /// arboard fails with `TooLarge`; `file_list`'s).
    fn read(&mut self, format: Format) -> Result<Option<Content>, String> {
        match format {
            Format::Text => found(self.0.get_text()).map(|text| text.map(Content::Text)),
            Format::Html => found(self.0.get().html())
                .map(|html| html.map(|html| Content::Html { html, text: None })),
            Format::Image => {
                found((crate::image_codecs::full("clipboard image read")?
                    .clipboard_image)(&mut self.0))
                .map(|image| {
                    image.map(|image| {
                        Content::Image(Image {
                            width: image.width,
                            height: image.height,
                            rgba: image.bytes.into_owned(),
                        })
                    })
                })
            }
            Format::Files => found(self.0.get().file_list())
                .and_then(|paths| file_list(paths.unwrap_or_default())),
        }
    }

    fn write(&mut self, content: Content, sensitive: bool) -> Result<(), String> {
        let mut set = self.0.set();
        if sensitive {
            set = exclude_from_history(set)?;
        }
        match content {
            Content::Text(text) => set.text(text),
            Content::Html { html, text } => set.html(html, text),
            // A `SystemImage` installed the codecs.
            Content::Image(image) => (crate::image_codecs::full("clipboard image write")?
                .set_clipboard_image)(
                set,
                arboard::ImageData {
                    width: image.width,
                    height: image.height,
                    bytes: image.rgba.into(),
                },
            ),
            Content::Files(files) => set.file_list(&files),
        }
        .map_err(|error| error.to_string())
    }

    #[cfg(target_os = "linux")]
    #[expect(
        clippy::print_stderr,
        reason = "the app is exiting: its console is left to tell"
    )]
    fn hand_over(&mut self) {
        if let Err(error) = self.0.hand_over() {
            eprintln!("tarve: the clipboard was not handed to the clipboard manager: {error}");
        }
    }
}

/// Marks a write as one clipboard history, cloud sync and clipboard managers leave out.
#[cfg(not(target_os = "android"))]
fn exclude_from_history(set: arboard::Set<'_>) -> Result<arboard::Set<'_>, String> {
    #[cfg(windows)]
    {
        use arboard::SetExtWindows;
        // ExcludeClipboardContentFromMonitorProcessing, and CanIncludeInClipboardHistory and
        // CanUploadToCloudClipboard set to 0.
        Ok(set
            .exclude_from_monitoring()
            .exclude_from_history()
            .exclude_from_cloud())
    }
    #[cfg(target_os = "linux")]
    {
        use arboard::SetExtLinux;
        // x-kde-passwordManagerHint: secret.
        Ok(set.exclude_from_history())
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = set;
        Err(format!(
            "sensitive clipboard writes are not supported on {}",
            TEXT_ONLY.unwrap_or(std::env::consts::OS)
        ))
    }
}

/// Clipboard requests are answered on one thread, in order, off the event loop: an X11 owner may
/// take seconds to answer, and images are encoded and decoded there. Where the system keeps what
/// was written, the thread and its clipboard last while requests wait. On X11 (and XWayland) the
/// app serves what it wrote: after a write the thread keeps its clipboard, so the content stays
/// pasteable while the app runs, until the app exits (`release`), which hands it to the
/// clipboard manager (sensitive content is given up instead).
#[cfg(not(target_os = "android"))]
mod worker {
    use super::{Arboard, Backend, Failure, Job, Reply, run};
    use std::sync::{Mutex, PoisonError, mpsc};
    use std::thread::JoinHandle;

    pub(crate) type Queued = (Job, Reply);

    /// A running clipboard thread: its queue, and (when spawned) its handle.
    pub(crate) struct Worker {
        pub jobs: mpsc::Sender<Queued>,
        pub thread: Option<JoinHandle<()>>,
    }

    /// The running thread; none while no thread runs.
    pub(crate) type Queue = Mutex<Option<Worker>>;

    pub(super) static QUEUE: Queue = Mutex::new(None);

    /// Whether the app serves what it wrote from its clipboard, which must then live on.
    const SERVES_WRITES: bool = cfg!(target_os = "linux");

    /// Runs `job` on the thread, starting it first when none runs.
    pub(super) fn queue(job: Job, reply: Reply) {
        let mut queue = QUEUE.lock().unwrap_or_else(PoisonError::into_inner);
        let mut queued = (job, reply);
        if let Some(worker) = queue.as_ref() {
            match worker.jobs.send(queued) {
                Ok(()) => return,
                // Its thread ended (a panic in the platform's clipboard): another takes over.
                Err(mpsc::SendError(back)) => queued = back,
            }
        }
        let (sender, jobs) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("tarve-clipboard".into())
            .spawn(move || serve(Arboard::open, &jobs, &QUEUE, SERVES_WRITES));
        match spawned {
            Ok(thread) => {
                let _ = sender.send(queued);
                *queue = Some(Worker {
                    jobs: sender,
                    thread: Some(thread),
                });
            }
            Err(error) => {
                drop(queue);
                (queued.1)(Err(Failure::Error(format!("clipboard thread: {error}"))));
            }
        }
    }

    /// At app exit: the running thread runs what waits, hands over what it keeps
    /// (`Backend::hand_over`) and ends; returns once it did.
    pub(crate) fn release(running: &Queue) {
        let worker = running
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(Worker { jobs, thread }) = worker {
            drop(jobs);
            if let Some(thread) = thread {
                let _ = thread.join();
            }
        }
    }

    /// Runs `jobs` in order on the clipboard `open` gives: opened for the first job, and again
    /// for the next one while it cannot be (no display server to reach). Once a write ran, a
    /// clipboard that `serves_writes` is kept until `release` closes the queue, then handed
    /// over and dropped. Otherwise a job after which none waits drops it before it is answered;
    /// then, unless a job came meanwhile, `running` empties and serving ends.
    pub(crate) fn serve<B: Backend>(
        open: impl Fn() -> Result<B, String>,
        jobs: &mpsc::Receiver<Queued>,
        running: &Queue,
        serves_writes: bool,
    ) {
        let mut backend = None;
        let mut serving = false;
        let mut waiting = None;
        loop {
            let next = match waiting.take().or_else(|| jobs.try_recv().ok()) {
                Some(queued) => Some(queued),
                None if serving => jobs.recv().ok(),
                None => {
                    // Jobs are sent under this lock (`queue`): none comes once it is checked here.
                    let mut running = running.lock().unwrap_or_else(PoisonError::into_inner);
                    let next = jobs.try_recv().ok();
                    if next.is_none() {
                        *running = None;
                    }
                    next
                }
            };
            let Some((job, reply)) = next else { break };
            let mut opened = match backend.take() {
                Some(opened) => opened,
                None => match open() {
                    Ok(opened) => opened,
                    Err(error) => {
                        reply(Err(Failure::Unsupported(error)));
                        continue;
                    }
                },
            };
            serving |= serves_writes && matches!(job, Job::Write { .. });
            let result = run(&mut opened, job).map_err(Failure::Error);
            waiting = jobs.try_recv().ok();
            if waiting.is_some() || serving {
                backend = Some(opened);
            } else {
                drop(opened);
            }
            reply(result);
        }
        if let Some(mut kept) = backend {
            kept.hand_over();
        }
    }
}

/// At app exit, before the app is told it closed: what the app wrote goes to the clipboard
/// manager (X11) once the clipboard thread ran what was asked of it.
#[cfg(not(target_os = "android"))]
pub(crate) fn release() {
    worker::release(&worker::QUEUE);
}

impl App {
    /// `clipboard`: answered at once when it cannot run, else once it ran (on desktops, on the
    /// clipboard thread).
    pub(super) fn clipboard_request(&mut self, request: requests::Clipboard) {
        let events = self.events.clone();
        let request_id = request.request_id.clone();
        let reply: Reply = Box::new(move |result| {
            events.push(answer(&request_id, result));
        });
        let job = match job(request) {
            Ok(job) => job,
            Err(error) => return reply(Err(Failure::Error(error))),
        };
        if let Some(reason) = unsupported(&job, TEXT_ONLY) {
            return reply(Err(Failure::Unsupported(reason)));
        }
        #[cfg(target_os = "android")]
        reply(run(&mut ActivityClipboard, job).map_err(Failure::Error));
        #[cfg(not(target_os = "android"))]
        worker::queue(job, reply);
    }

    /// `clipboardWatch`: this window's `clipboardChange` events start or stop. One that cannot
    /// start, or whose listener stops listening, is answered with `supported: false` and why;
    /// watching again starts another.
    pub(super) fn watch_clipboard(&mut self, watching: bool) {
        if !watching {
            self.clipboard_watch = None;
            return;
        }
        if self.clipboard_watch.as_ref().is_some_and(Watch::live) {
            return;
        }
        let events = self.events.clone();
        let notify = Box::new(move |change: Result<(), &str>| {
            events.push(Event::ClipboardChange(crate::event::ClipboardChange {
                error: change.err().map(str::to_string),
                supported: change.is_ok(),
            }));
        });
        match watch::watch(notify) {
            Ok(watch) => self.clipboard_watch = Some(watch),
            Err(error) => self
                .events
                .push(Event::ClipboardChange(crate::event::ClipboardChange {
                    error: Some(error),
                    supported: false,
                })),
        }
    }
}

impl App {
    pub(super) fn clipboard_shortcut(&mut self, key: &Key) -> Vec<Event> {
        match clipboard_shortcut_action(key, self.modifiers) {
            Some(action) => self.clipboard_action(action),
            None => vec![],
        }
    }
    /// Copy, Cut or Paste on the system clipboard, from its shortcut or the edit menu.
    pub(super) fn clipboard_action(&mut self, action: EditAction) -> Vec<Event> {
        #[cfg(target_os = "android")]
        {
            self.tree
                .clipboard_edit(action, &mut ActivityClipboard)
                .unwrap_or_default()
        }
        #[cfg(not(target_os = "android"))]
        {
            let Ok(mut clipboard) = arboard::Clipboard::new() else {
                return vec![];
            };
            match self.tree.clipboard_edit(action, &mut clipboard) {
                Some(events) => events,
                None => self.rich_paste(&mut clipboard).into_iter().collect(),
            }
        }
    }
    /// Runs an edit menu item as its shortcut does.
    pub(super) fn run_edit_action(&mut self, action: EditAction) -> Vec<Event> {
        match action {
            EditAction::Cut | EditAction::Copy | EditAction::Paste => self.clipboard_action(action),
            _ => self.tree.edit_action(action),
        }
    }
    /// The item chosen in the tree's drawn menu since the last call, run.
    pub(super) fn run_chosen_edit_action(&mut self) -> Vec<Event> {
        self.tree
            .take_edit_action()
            .map(|action| self.run_edit_action(action))
            .unwrap_or_default()
    }
    /// Clipboard payloads without text (file lists, bitmaps) are forwarded to
    /// the focused node as a `paste` event instead of being dropped.
    #[cfg(not(target_os = "android"))]
    fn rich_paste(&self, clipboard: &mut arboard::Clipboard) -> Option<Event> {
        let id = self.tree.focused.clone()?;
        let paste = |files, image| {
            Some(Event::Paste(crate::event::Paste {
                files,
                id,
                image,
                text: None,
            }))
        };
        if let Ok(files) = clipboard.get().file_list() {
            let files = paste_files(files);
            if !files.is_empty() {
                return paste(Some(files), None);
            }
        }
        // Only an app that hears pastes installed the codecs (`onPaste`): no other sees the image.
        if let Some(codecs) = crate::image_codecs::filled_full()
            && let Ok(image) = (codecs.clipboard_image)(clipboard)
            && image.width > 0
            && image.height > 0
            && image.width <= MAX_PASTE_IMAGE_DIMENSION
            && image.height <= MAX_PASTE_IMAGE_DIMENSION
            && image
                .width
                .checked_mul(image.height)
                .and_then(|pixels| pixels.checked_mul(4))
                .is_some_and(|bytes| bytes == image.bytes.len() && bytes <= MAX_PASTE_IMAGE_BYTES)
        {
            return paste(
                None,
                Some(crate::event::ImagePixels {
                    height: image.height,
                    rgba: image.bytes.into_owned().into(),
                    width: image.width,
                }),
            );
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::Command;

    #[test]
    fn ctrl_insert_copies_and_shift_insert_pastes_as_ctrl_c_and_ctrl_v_do() {
        let insert = Key::Named(NamedKey::Insert);
        let action = |key: &Key, modifiers| clipboard_shortcut_action(key, modifiers);
        assert_eq!(
            action(&insert, ModifiersState::CONTROL),
            Some(EditAction::Copy)
        );
        assert_eq!(
            action(&insert, ModifiersState::SHIFT),
            Some(EditAction::Paste)
        );
        assert_eq!(action(&insert, ModifiersState::empty()), None);
        assert_eq!(
            action(&insert, ModifiersState::CONTROL | ModifiersState::SHIFT),
            None
        );
        assert_eq!(
            action(&Key::Character("V".into()), ModifiersState::CONTROL),
            Some(EditAction::Paste)
        );
        assert_eq!(
            action(&Key::Character("v".into()), ModifiersState::empty()),
            None
        );
    }

    /// A clipboard in memory: `held` is what reads find, `written` each write and its
    /// sensitivity.
    #[derive(Default)]
    struct Fake {
        held: Vec<Content>,
        written: Vec<(Content, bool)>,
    }

    impl Backend for Fake {
        fn read(&mut self, format: Format) -> Result<Option<Content>, String> {
            Ok(self
                .held
                .iter()
                .find(|content| content.format() == format)
                .cloned())
        }
        fn write(&mut self, content: Content, sensitive: bool) -> Result<(), String> {
            self.held = vec![content.clone()];
            self.written.push((content, sensitive));
            Ok(())
        }
    }

    fn request(command: serde_json::Value) -> Result<Job, String> {
        match serde_json::from_value(command).unwrap() {
            Command::Clipboard(request) => job(request),
            other => panic!("not a clipboard request: {other:?}"),
        }
    }

    fn write(content: Content, sensitive: bool) -> Job {
        Job::Write {
            data: Data::Content(content),
            sensitive,
        }
    }

    #[test]
    fn requests_are_checked_before_they_run() {
        let read = request(json!({"type":"clipboard", "requestId":"r", "action":"read"}));
        assert!(matches!(read, Ok(Job::Read(Format::Text))));
        let html = request(
            json!({"type":"clipboard", "requestId":"r", "action":"write",
            "format":"html", "html":"<b>hi</b>", "text":"", "sensitive":true}),
        );
        assert!(matches!(html, Ok(Job::Write {
            data: Data::Content(Content::Html { ref html, text: None }), sensitive: true
        }) if html == "<b>hi</b>"));
        let image = request(
            json!({"type":"clipboard", "requestId":"r", "action":"write",
            "format":"image", "image":{"kind":"encoded", "key":"k", "data":"AA=="}}),
        );
        assert!(matches!(
            image,
            Ok(Job::Write {
                data: Data::Image(_),
                sensitive: false
            })
        ));
        let failures = [
            (
                json!({"format":"rtf", "action":"read"}),
                "unknown clipboard format rtf",
            ),
            (json!({"action":"clear"}), "unknown clipboard action clear"),
            (
                json!({"action":"write", "format":"html"}),
                "an html write needs html",
            ),
            (
                json!({"action":"write", "format":"image"}),
                "an image write needs an image",
            ),
            (
                json!({"action":"write", "format":"files", "files":[]}),
                "a files write needs at least one path",
            ),
        ];
        for (fields, error) in failures {
            let mut command = json!({"type":"clipboard", "requestId":"r"});
            command
                .as_object_mut()
                .unwrap()
                .extend(fields.as_object().unwrap().clone());
            assert_eq!(request(command).err().as_deref(), Some(error));
        }
        let watch: Command =
            serde_json::from_value(json!({"type":"clipboardWatch", "watching":true})).unwrap();
        assert!(matches!(watch, Command::ClipboardWatch { watching: true }));
    }

    #[test]
    fn writes_reach_the_clipboard_with_their_sensitivity_and_reads_find_them() {
        let mut fake = Fake::default();
        let html = Content::Html {
            html: "<i>x</i>".into(),
            text: Some("x".into()),
        };
        assert_eq!(run(&mut fake, write(html.clone(), true)), Ok(None));
        assert_eq!(fake.written, [(html.clone(), true)]);
        assert_eq!(run(&mut fake, Job::Read(Format::Html)), Ok(Some(html)));
        assert_eq!(run(&mut fake, Job::Read(Format::Image)), Ok(None));
        // An image is decoded to straight RGBA when the write runs.
        let source: crate::protocol::ImageSource = serde_json::from_value(json!({
            "kind":"rgba", "key":"k", "width":1, "height":1, "data":"AQIDBA=="
        }))
        .unwrap();
        let image = Job::Write {
            data: Data::Image(crate::protocol::SystemImage::new(source)),
            sensitive: false,
        };
        assert_eq!(run(&mut fake, image), Ok(None));
        let pixels = Content::Image(Image {
            width: 1,
            height: 1,
            rgba: vec![1, 2, 3, 4],
        });
        assert_eq!(fake.written.last(), Some(&(pixels, false)));
    }

    /// An encoded image write as JSON gives it, past `SystemImage::new`: `data` is the file.
    fn encoded_write(file: &[u8]) -> Job {
        use base64::Engine;
        request(
            json!({"type":"clipboard", "requestId":"r", "action":"write", "format":"image",
            "image":{"kind":"encoded", "key":"k",
                "data": base64::engine::general_purpose::STANDARD.encode(file)}}),
        )
        .unwrap()
    }

    fn png_2x1() -> Vec<u8> {
        let mut file = Vec::new();
        let mut encoder = png::Encoder::new(&mut file, 2, 1);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        writer
            .write_image_data(&[1, 2, 3, 255, 4, 5, 6, 128])
            .unwrap();
        writer.finish().unwrap();
        file
    }

    /// `tests/fixtures/exif-orientation-1.jpg`: 32×16, red at the top left.
    const JPEG_32X16: &[u8] = include_bytes!("../../../tests/fixtures/exif-orientation-1.jpg");

    /// What turns an image written to the clipboard into the pixels the system clipboard takes,
    /// on a clipboard in memory: JPEG and PNG files decode through the full slot.
    #[test]
    fn an_image_write_turns_jpeg_and_png_files_into_pixels() {
        let mut fake = Fake::default();
        assert_eq!(run(&mut fake, encoded_write(&png_2x1())), Ok(None));
        let png = Content::Image(Image {
            width: 2,
            height: 1,
            rgba: vec![1, 2, 3, 255, 4, 5, 6, 128],
        });
        assert_eq!(fake.written.last(), Some(&(png, false)));
        assert_eq!(run(&mut fake, encoded_write(JPEG_32X16)), Ok(None));
        let Some((Content::Image(jpeg), false)) = fake.written.last() else {
            panic!("no image written: {:?}", fake.written)
        };
        assert_eq!(
            (jpeg.width, jpeg.height, jpeg.rgba.len()),
            (32, 16, 32 * 16 * 4)
        );
        let red = [220, 38, 38, 255];
        let close = jpeg.rgba[..4]
            .iter()
            .zip(red)
            .all(|(&got, want)| got.abs_diff(want) <= 12);
        assert!(close, "top left {:?}, not red", &jpeg.rgba[..4]);
    }

    /// Runs in the process `with_the_full_slot_empty_an_image_write_fails_and_writes_nothing`
    /// starts with the slots kept empty.
    #[test]
    fn an_image_write_with_the_slots_empty() {
        if std::env::var_os(crate::image_codecs::EMPTY_IN_TESTS).is_none() {
            return;
        }
        assert_eq!(crate::image_codecs::installed(), (false, false));
        for file in [png_2x1(), JPEG_32X16.to_vec()] {
            let mut fake = Fake::default();
            let job = encoded_write(&file);
            let result =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&mut fake, job)));
            // A debug build stops at the value made past its constructor; a release build fails
            // the write with the same words.
            let message = match result {
                Err(panic) => panic
                    .downcast::<String>()
                    .map(|text| *text)
                    .unwrap_or_default(),
                Ok(result) => result.unwrap_err(),
            };
            assert!(
                message.contains("image decoders not registered: image decode"),
                "{message}"
            );
            assert!(fake.written.is_empty(), "{:?}", fake.written);
        }
    }

    #[test]
    fn with_the_full_slot_empty_an_image_write_fails_and_writes_nothing() {
        let name = "runtime::clipboard::tests::an_image_write_with_the_slots_empty";
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--test-threads", "1"])
            .env(crate::image_codecs::EMPTY_IN_TESTS, "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success(),
            "{stdout}{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            stdout.contains("1 passed"),
            "the case did not run: {stdout}"
        );
    }

    #[test]
    fn a_file_list_with_a_missing_path_is_not_written() {
        let mut fake = Fake::default();
        let existing = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml").to_string();
        let missing = concat!(env!("CARGO_MANIFEST_DIR"), "/no-such-file").to_string();
        let files = write(
            Content::Files(vec![existing.clone(), missing.clone()]),
            false,
        );
        let error = run(&mut fake, files).unwrap_err();
        assert!(
            error.starts_with(&format!("cannot copy {missing}: ")),
            "{error}"
        );
        assert!(fake.written.is_empty());
        let files = write(Content::Files(vec![existing.clone()]), false);
        assert_eq!(run(&mut fake, files), Ok(None));
        assert_eq!(
            run(&mut fake, Job::Read(Format::Files)),
            Ok(Some(Content::Files(vec![existing])))
        );
    }

    #[test]
    fn answers_carry_what_a_read_found_or_why_it_failed() {
        let answer = |result| answer("r", result);
        let base = json!({"type":"clipboard", "requestId":"r", "supported":true});
        assert_eq!(answer(Ok(None)), base);
        let with = |field: &str, value: serde_json::Value| {
            let mut event = base.clone();
            event[field] = value;
            event
        };
        assert_eq!(
            answer(Ok(Some(Content::Text("t".into())))),
            with("text", json!("t"))
        );
        let html = Content::Html {
            html: "<b>h</b>".into(),
            text: Some("h".into()),
        };
        assert_eq!(answer(Ok(Some(html))), with("html", json!("<b>h</b>")));
        let image = Content::Image(Image {
            width: 2,
            height: 1,
            rgba: vec![0; 8],
        });
        assert_eq!(
            answer(Ok(Some(image))),
            with(
                "image",
                json!({"width":2, "height":1, "rgba":"AAAAAAAAAAA="})
            )
        );
        assert_eq!(
            answer(Ok(Some(Content::Files(vec!["/a".into()])))),
            with("files", json!(["/a"]))
        );
        assert_eq!(
            answer(Err(Failure::Error("bad".into()))),
            with("error", json!("bad"))
        );
        assert_eq!(
            answer(Err(Failure::Unsupported("no display".into()))),
            json!({"type":"clipboard", "requestId":"r", "supported":false, "error":"no display"})
        );
    }

    #[test]
    fn text_only_platforms_refuse_other_kinds_and_sensitive_writes() {
        let html = Job::Read(Format::Html);
        assert_eq!(
            unsupported(&html, Some("macOS")).as_deref(),
            Some("the html clipboard is not supported on macOS")
        );
        let secret = write(Content::Text("pw".into()), true);
        assert_eq!(
            unsupported(&secret, Some("Android")).as_deref(),
            Some("sensitive clipboard writes are not supported on Android")
        );
        assert_eq!(unsupported(&Job::Read(Format::Text), Some("macOS")), None);
        assert_eq!(
            unsupported(&write(Content::Text("t".into()), false), Some("macOS")),
            None
        );
        assert_eq!(unsupported(&html, None), None);
        assert_eq!(unsupported(&secret, None), None);
    }

    #[test]
    #[cfg(not(target_os = "android"))]
    fn the_clipboard_thread_answers_in_order_and_opens_again_after_a_failure() {
        let (sender, jobs) = std::sync::mpsc::channel();
        let (answers, answered) = std::sync::mpsc::channel();
        for job in [
            Job::Read(Format::Text),
            write(Content::Text("a".into()), false),
            Job::Read(Format::Text),
        ] {
            let answers = answers.clone();
            let reply: Reply = Box::new(move |result| answers.send(result).unwrap());
            sender.send((job, reply)).unwrap();
        }
        let running: worker::Queue = std::sync::Mutex::new(Some(worker::Worker {
            jobs: sender,
            thread: None,
        }));
        let opened = std::cell::Cell::new(0);
        worker::serve(
            || {
                opened.set(opened.get() + 1);
                if opened.get() == 1 {
                    Err("no display".to_string())
                } else {
                    Ok(Fake::default())
                }
            },
            &jobs,
            &running,
            false,
        );
        let results: Vec<_> = answered.try_iter().collect();
        assert_eq!(
            results,
            [
                Err(Failure::Unsupported("no display".into())),
                Ok(None),
                Ok(Some(Content::Text("a".into()))),
            ]
        );
        assert_eq!(opened.get(), 2);
    }

    /// A clipboard that tells `went` when it is handed over ("hand over") and dropped ("drop").
    #[cfg(not(target_os = "android"))]
    struct Dropping<F: FnMut(&'static str)>(Fake, F);

    #[cfg(not(target_os = "android"))]
    impl<F: FnMut(&'static str)> Backend for Dropping<F> {
        fn read(&mut self, format: Format) -> Result<Option<Content>, String> {
            self.0.read(format)
        }
        fn write(&mut self, content: Content, sensitive: bool) -> Result<(), String> {
            self.0.write(content, sensitive)
        }
        fn hand_over(&mut self) {
            (self.1)("hand over");
        }
    }

    #[cfg(not(target_os = "android"))]
    impl<F: FnMut(&'static str)> Drop for Dropping<F> {
        fn drop(&mut self) {
            (self.1)("drop");
        }
    }

    #[cfg(not(target_os = "android"))]
    fn queued(
        answers: &std::sync::mpsc::Sender<Result<Option<Content>, Failure>>,
        job: Job,
    ) -> worker::Queued {
        let answers = answers.clone();
        (job, Box::new(move |result| answers.send(result).unwrap()))
    }

    #[test]
    #[cfg(not(target_os = "android"))]
    fn the_clipboard_thread_drops_its_clipboard_before_answering_the_last_request_and_ends() {
        use std::cell::{Cell, RefCell};
        let (sender, jobs) = std::sync::mpsc::channel();
        let (answers, answered) = std::sync::mpsc::channel();
        // Two writes that wait together share one clipboard.
        sender
            .send(queued(&answers, write(Content::Text("a".into()), false)))
            .unwrap();
        sender
            .send(queued(&answers, write(Content::Text("b".into()), false)))
            .unwrap();
        // A request that comes while the first clipboard is dropped.
        let late = RefCell::new(Some(queued(&answers, Job::Read(Format::Text))));
        let opened = Cell::new(0);
        // How many requests were answered as each clipboard was dropped.
        let answered_at_drop = RefCell::new(Vec::new());
        let running: worker::Queue = std::sync::Mutex::new(Some(worker::Worker {
            jobs: sender.clone(),
            thread: None,
        }));
        worker::serve(
            || {
                opened.set(opened.get() + 1);
                Ok(Dropping(Fake::default(), |went| {
                    assert_eq!(
                        went, "drop",
                        "where the system keeps writes, none is handed over"
                    );
                    answered_at_drop
                        .borrow_mut()
                        .push(answered.try_iter().count());
                    if let Some(late) = late.borrow_mut().take() {
                        sender.send(late).unwrap();
                    }
                }))
            },
            &jobs,
            &running,
            false,
        );
        assert_eq!(opened.get(), 2);
        // The first clipboard went after both writes ran and before the second was answered;
        // the second before the late read was answered.
        assert_eq!(*answered_at_drop.borrow(), [1, 1]);
        assert_eq!(answered.try_iter().count(), 1, "the late read was answered");
        assert!(running.lock().unwrap().is_none(), "the thread ended");
    }

    #[test]
    #[cfg(not(target_os = "android"))]
    fn a_clipboard_serving_what_the_app_wrote_is_kept_until_the_app_exits_then_handed_over() {
        use std::sync::{Arc, Mutex};
        let (sender, jobs) = std::sync::mpsc::channel();
        let (answers, answered) = std::sync::mpsc::channel();
        let running: worker::Queue = Mutex::new(Some(worker::Worker {
            jobs: sender.clone(),
            thread: None,
        }));
        let went = Arc::new(Mutex::new(Vec::new()));
        let opened = Arc::new(Mutex::new(0));
        let running = &running;
        // Queued before the thread serves, which ends when it finds no job.
        sender
            .send(queued(&answers, write(Content::Text("a".into()), true)))
            .unwrap();
        std::thread::scope(|scope| {
            let (thread_went, thread_opened) = (went.clone(), opened.clone());
            scope.spawn(move || {
                let open = || {
                    *thread_opened.lock().unwrap() += 1;
                    let went = thread_went.clone();
                    Ok::<_, String>(Dropping(Fake::default(), move |what| {
                        went.lock().unwrap().push(what)
                    }))
                };
                worker::serve(open, &jobs, running, true);
            });
            assert_eq!(answered.recv().unwrap(), Ok(None));
            sender
                .send(queued(&answers, Job::Read(Format::Text)))
                .unwrap();
            assert_eq!(
                answered.recv().unwrap(),
                Ok(Some(Content::Text("a".into()))),
                "the clipboard that took the write answers the read"
            );
            assert_eq!(
                *went.lock().unwrap(),
                Vec::<&str>::new(),
                "kept while the app runs"
            );
            drop(sender);
            worker::release(running);
        });
        assert_eq!(*opened.lock().unwrap(), 1);
        assert_eq!(*went.lock().unwrap(), ["hand over", "drop"]);
        assert!(running.lock().unwrap().is_none());
    }

    #[test]
    #[cfg(not(target_os = "android"))]
    fn a_paste_carries_the_files_whose_paths_are_unicode() {
        use std::path::PathBuf;
        let files = paste_files(vec![
            PathBuf::from("/a"),
            not_unicode(),
            PathBuf::from("/b c"),
        ]);
        assert_eq!(files, ["/a", "/b c"]);
        assert_eq!(paste_files(vec![not_unicode()]), Vec::<String>::new());
    }

    /// A path a string cannot hold.
    #[cfg(not(target_os = "android"))]
    fn not_unicode() -> std::path::PathBuf {
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            std::path::PathBuf::from(std::ffi::OsStr::from_bytes(b"/tmp/\xFF"))
        }
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStringExt;
            std::path::PathBuf::from(std::ffi::OsString::from_wide(&[0x43, 0x3A, 0x5C, 0xD800]))
        }
    }

    #[test]
    #[cfg(not(target_os = "android"))]
    fn a_file_list_read_is_none_when_empty_and_fails_on_what_it_cannot_carry() {
        use std::path::PathBuf;
        assert_eq!(file_list(vec![]), Ok(None));
        let paths = vec![PathBuf::from("/a"), PathBuf::from("/b c")];
        assert_eq!(
            file_list(paths),
            Ok(Some(Content::Files(vec!["/a".into(), "/b c".into()])))
        );
        let many = vec![PathBuf::from("/a"); MAX_PASTE_FILES + 1];
        assert_eq!(
            file_list(many),
            Err(format!(
                "the clipboard holds {} files; a read takes at most {MAX_PASTE_FILES}",
                MAX_PASTE_FILES + 1
            ))
        );
        let error = file_list(vec![PathBuf::from("/a"), not_unicode()]).unwrap_err();
        assert!(
            error.starts_with("the clipboard holds a path that is not valid Unicode: "),
            "{error}"
        );
    }

    /// The app's clipboard requests on a real X server, with other X clients: one pasting, as
    /// another app does, and a clipboard manager.
    #[cfg(target_os = "linux")]
    mod x11 {
        use super::*;
        use std::sync::mpsc;
        use std::time::Duration;
        use x11rb::connection::Connection;
        use x11rb::protocol::Event;
        use x11rb::protocol::xproto::{
            Atom, AtomEnum, ConnectionExt as _, CreateWindowAux, EventMask, SELECTION_NOTIFY_EVENT,
            SelectionNotifyEvent, Window, WindowClass,
        };
        use x11rb::rust_connection::RustConnection;

        /// Another X client, with a window of its own.
        struct Client {
            conn: RustConnection,
            window: Window,
        }

        impl Client {
            fn new() -> Self {
                let (conn, screen) = RustConnection::connect(None).expect("an X server (DISPLAY)");
                let window = conn.generate_id().unwrap();
                let root = conn.setup().roots[screen].root;
                conn.create_window(
                    x11rb::COPY_DEPTH_FROM_PARENT,
                    window,
                    root,
                    0,
                    0,
                    1,
                    1,
                    0,
                    WindowClass::INPUT_OUTPUT,
                    x11rb::COPY_FROM_PARENT,
                    &CreateWindowAux::new(),
                )
                .unwrap();
                Client { conn, window }
            }

            fn atom(&self, name: &str) -> Atom {
                let cookie = self.conn.intern_atom(false, name.as_bytes()).unwrap();
                cookie.reply().unwrap().atom
            }

            /// What the CLIPBOARD's owner gives for `target`, as a paste asks for it; none when
            /// no client owns it or the owner has none.
            fn paste(&self, target: &str) -> Option<Vec<u8>> {
                let property = self.atom("TARVE_TEST_PASTE");
                let (clipboard, target) = (self.atom("CLIPBOARD"), self.atom(target));
                self.conn
                    .convert_selection(
                        self.window,
                        clipboard,
                        target,
                        property,
                        x11rb::CURRENT_TIME,
                    )
                    .unwrap();
                self.conn.flush().unwrap();
                loop {
                    if let Event::SelectionNotify(event) = self.conn.wait_for_event().unwrap() {
                        if event.property == x11rb::NONE {
                            return None;
                        }
                        let value = self
                            .conn
                            .get_property(
                                true,
                                self.window,
                                property,
                                AtomEnum::ANY,
                                0,
                                u32::MAX / 4,
                            )
                            .unwrap();
                        return Some(value.reply().unwrap().value);
                    }
                }
            }
        }

        /// A clipboard manager (freedesktop's ClipboardManager): for each SAVE_TARGETS it saves
        /// the CLIPBOARD's UTF8_STRING, sends it on what this returns, then answers.
        fn manager() -> mpsc::Receiver<Vec<u8>> {
            let (manager, paster) = (Client::new(), Client::new());
            let (selection, save) = (
                manager.atom("CLIPBOARD_MANAGER"),
                manager.atom("SAVE_TARGETS"),
            );
            manager
                .conn
                .set_selection_owner(manager.window, selection, x11rb::CURRENT_TIME)
                .unwrap();
            let owner = manager.conn.get_selection_owner(selection).unwrap();
            assert_eq!(owner.reply().unwrap().owner, manager.window);
            let (saved, saves) = mpsc::channel();
            std::thread::spawn(move || {
                while let Ok(event) = manager.conn.wait_for_event() {
                    let Event::SelectionRequest(request) = event else {
                        continue;
                    };
                    let property = if request.target == save {
                        if let Some(text) = paster.paste("UTF8_STRING") {
                            let _ = saved.send(text);
                        }
                        request.property
                    } else {
                        x11rb::NONE
                    };
                    let answer = SelectionNotifyEvent {
                        response_type: SELECTION_NOTIFY_EVENT,
                        sequence: 0,
                        time: request.time,
                        requestor: request.requestor,
                        selection: request.selection,
                        target: request.target,
                        property,
                    };
                    let sent = manager.conn.send_event(
                        false,
                        request.requestor,
                        EventMask::NO_EVENT,
                        answer,
                    );
                    if sent.is_err() || manager.conn.flush().is_err() {
                        return;
                    }
                }
            });
            saves
        }

        /// Runs `job` on the clipboard thread, as the app's request does: what it answered.
        fn ask(job: Job) -> Result<Option<Content>, Failure> {
            let (answer, answered) = mpsc::channel();
            worker::queue(job, Box::new(move |result| answer.send(result).unwrap()));
            answered.recv().unwrap()
        }

        #[test]
        #[ignore = "needs an X server without a clipboard manager: xvfb-run -a cargo test --lib runtime::clipboard::tests::x11 -- --ignored"]
        fn writes_stay_pasteable_while_the_app_runs_and_go_to_the_clipboard_manager_at_exit_unless_sensitive()
         {
            let paster = Client::new();
            let text = |text: &str| Some(text.as_bytes().to_vec());
            // Another app pastes each write once it resolved, a sensitive one too.
            assert_eq!(ask(write(Content::Text("plain".into()), false)), Ok(None));
            assert_eq!(paster.paste("UTF8_STRING"), text("plain"));
            assert_eq!(ask(write(Content::Text("secret".into()), true)), Ok(None));
            assert_eq!(paster.paste("UTF8_STRING"), text("secret"));
            assert_eq!(paster.paste("x-kde-passwordManagerHint"), text("secret"));
            // The app exits while a clipboard manager runs and another clipboard of the process
            // lives on (as the PRIMARY selection's thread keeps one).
            let saves = manager();
            let other = arboard::Clipboard::new().unwrap();
            release();
            assert_eq!(
                paster.paste("UTF8_STRING"),
                None,
                "the secret is given up at exit"
            );
            assert_eq!(ask(write(Content::Text("kept".into()), false)), Ok(None));
            release();
            let saved = || saves.recv_timeout(Duration::from_secs(10)).ok();
            assert_eq!(
                saved(),
                text("kept"),
                "the first content handed over; the secret was not"
            );
            // The process's last clipboard goes without handing the same content over again.
            drop(other);
            assert_eq!(ask(write(Content::Text("last".into()), false)), Ok(None));
            release();
            assert_eq!(saved(), text("last"));
        }
    }
}
