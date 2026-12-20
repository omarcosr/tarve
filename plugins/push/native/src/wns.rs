//! Windows: the Windows Push Notification Service through `Windows.Networking.PushNotifications`.
//! A channel is the app's per-device address; its URI is the token the app's server posts to
//! (with an access token for the app's Partner Center / Entra identity). Channels need package
//! identity: an unpackaged process gets `{ supported: false }` naming that.
//!
//! While the app runs, every push (raw notifications and toasts) goes to its JavaScript; a toast
//! is cancelled so the plugin decides whether to show it (`app.notify` without an active window).
//! While it does not run, Windows shows toasts itself; raw notifications would need a background
//! task, which a Tarve app does not declare.
//!
//! The channel stays open from `register` to `unregister` (closing it ends its URI); the app's
//! closing (`stop`) only stops listening on it.

use serde_json::{Value, json};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use windows::Foundation::TypedEventHandler;
use windows::Networking::PushNotifications::{
    PushNotificationChannel, PushNotificationChannelManager, PushNotificationReceivedEventArgs,
    PushNotificationType,
};
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
use windows::core::HSTRING;

const APPMODEL_ERROR_NO_PACKAGE: u32 = 15700;
const WORKER_GONE: &str = "the WNS worker thread ended";

static WORKER: OnceLock<mpsc::Sender<Task>> = OnceLock::new();
static RECEIVED: AtomicU64 = AtomicU64::new(0);

/// Hands `task` to the worker, started on first use.
fn run(task: Task) -> Result<(), String> {
    WORKER
        .get_or_init(|| {
            worker(Wns, |event| {
                crate::emit(&event);
            })
        })
        .send(task)
        .map_err(|_| WORKER_GONE.to_string())
}

fn packaged() -> bool {
    use windows_sys::Win32::Storage::Packaging::Appx::GetCurrentPackageFullName;
    let mut length = 0;
    // SAFETY: asks for the length only.
    let status = unsafe { GetCurrentPackageFullName(&mut length, std::ptr::null_mut()) };
    status != APPMODEL_ERROR_NO_PACKAGE
}

pub(crate) fn support() -> Value {
    if packaged() {
        json!({"supported": true, "service": "wns"})
    } else {
        json!({
            "supported": false,
            "reason": "WNS push channels need package identity: install the app as an MSIX (tarve package --format msix) or register a package with external location. The Windows App SDK's PushNotificationManager, which also works unpackaged, needs the Windows App SDK runtime and an Entra app id and is not used by this plugin",
        })
    }
}

pub(crate) fn start() -> Result<(), String> {
    if !packaged() {
        return Err("the process has no package identity".into());
    }
    let (reply, answer) = mpsc::channel();
    run(Task::Start(reply))?;
    answer
        .recv()
        .map_err(|_| WORKER_GONE.to_string())?
        .map_err(|error| format!("could not listen on the WNS channel: {error}"))
}

pub(crate) fn command(command: Value) -> Result<(), String> {
    let seq = command["seq"].as_i64();
    match command["op"].as_str() {
        Some("register") => run(Task::Register(seq)),
        Some("unregister") => run(Task::Unregister(seq)),
        // WNS keeps no message for a tap: Windows starts the app with the toast's arguments.
        Some("opened") => {
            crate::emit(&json!({"type": "opened", "id": command["id"]}));
            Ok(())
        }
        other => Err(format!("unknown command {other:?}")),
    }
}

pub(crate) fn stop() {
    // Not waited for: push_stop already stopped the events, and an open may still be under way.
    if let Some(worker) = WORKER.get() {
        let _ = worker.send(Task::Stop);
    }
}

/// What the worker does, one task after another in the order the app asked: a registration's
/// channel is opened and kept before a later `unregister` closes it. The app's channels share
/// one URI, so an open finishing late must not close a channel a later registration returned.
enum Task {
    Register(Option<i64>),
    Unregister(Option<i64>),
    /// The JavaScript listens; the answer says whether listening on the channel started.
    Start(mpsc::Sender<Result<(), String>>),
    Stop,
}

/// Opens the app's channel (or opens it again: WNS may hand out a new URI); a trait so the
/// worker's rules are tested without package identity.
trait Service: Send + 'static {
    type Channel: Channel;
    fn open(&mut self) -> windows::core::Result<Self::Channel>;
}

struct Wns;

impl Service for Wns {
    type Channel = PushNotificationChannel;

    fn open(&mut self) -> windows::core::Result<PushNotificationChannel> {
        // SAFETY: the worker thread's own apartment; S_FALSE when it already has one.
        let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
        PushNotificationChannelManager::CreatePushNotificationChannelForApplicationAsync()?.join()
    }
}

/// A thread that runs the tasks sent to it with `service`'s channels; their answers go to `emit`.
fn worker<S: Service>(mut service: S, emit: impl Fn(Value) + Send + 'static) -> mpsc::Sender<Task> {
    let (sender, tasks) = mpsc::channel();
    std::thread::spawn(move || {
        let mut registry = Registry::new();
        for task in tasks {
            match task {
                Task::Register(seq) => emit(
                    match service.open().and_then(|channel| registry.opened(channel)) {
                        Ok(uri) => json!({"type": "registered", "seq": seq, "token": uri}),
                        Err(error) => {
                            crate::failure(seq, &format!("could not open a WNS channel: {error}"))
                        }
                    },
                ),
                Task::Unregister(seq) => {
                    registry.unregister();
                    emit(json!({"type": "unregistered", "seq": seq}));
                }
                Task::Start(reply) => {
                    let _ = reply.send(registry.start().map_err(|error| error.to_string()));
                }
                Task::Stop => registry.stop(),
            }
        }
    });
    sender
}

/// What the registry does with a channel.
trait Channel {
    fn uri(&self) -> windows::core::Result<String>;
    /// Starts taking its pushes; the registration to stop with.
    fn listen(&self) -> windows::core::Result<i64>;
    fn unlisten(&self, registration: i64);
    /// Ends its URI.
    fn close(&self);
}

impl Channel for PushNotificationChannel {
    fn uri(&self) -> windows::core::Result<String> {
        Ok(self.Uri()?.to_string())
    }

    fn listen(&self) -> windows::core::Result<i64> {
        self.PushNotificationReceived(&TypedEventHandler::<
            PushNotificationChannel,
            PushNotificationReceivedEventArgs,
        >::new(|_, args| {
            if let Some(args) = args.as_ref() {
                received(args);
            }
            Ok(())
        }))
    }

    fn unlisten(&self, registration: i64) {
        let _ = self.RemovePushNotificationReceived(registration);
    }

    fn close(&self) {
        let _ = self.Close();
    }
}

/// The app's channel: open from `register` to `unregister`, listened on while the JavaScript
/// runs (`start` to `stop`).
struct Registry<C> {
    channel: Option<C>,
    /// The listening registration on `channel`.
    handler: Option<i64>,
    listening: bool,
}

impl<C: Channel> Registry<C> {
    fn new() -> Self {
        Registry {
            channel: None,
            handler: None,
            listening: false,
        }
    }

    fn start(&mut self) -> windows::core::Result<()> {
        self.listening = true;
        if let (Some(channel), None) = (&self.channel, self.handler) {
            self.handler = Some(channel.listen()?);
        }
        Ok(())
    }

    /// The app closed: its pushes stop coming here; the channel and its URI stay.
    fn stop(&mut self) {
        self.listening = false;
        if let (Some(channel), Some(handler)) = (&self.channel, self.handler.take()) {
            channel.unlisten(handler);
        }
    }

    /// Keeps the channel a registration opened, listened on while the JavaScript runs; its URI.
    fn opened(&mut self, channel: C) -> windows::core::Result<String> {
        let uri = channel.uri()?;
        let handler = if self.listening {
            Some(channel.listen()?)
        } else {
            None
        };
        // Not closed: a channel opened again for the app has the same URI.
        if let (Some(previous), Some(old)) = (self.channel.replace(channel), self.handler.take()) {
            previous.unlisten(old);
        }
        self.handler = handler;
        Ok(uri)
    }

    fn unregister(&mut self) {
        if let Some(channel) = self.channel.take() {
            if let Some(handler) = self.handler.take() {
                channel.unlisten(handler);
            }
            channel.close();
        }
    }
}

/// A push while the app runs: a raw notification's payload, or a toast's texts and launch arguments.
fn received(args: &PushNotificationReceivedEventArgs) {
    let id = format!(
        "wns-{}-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_millis()),
        RECEIVED.fetch_add(1, Ordering::Relaxed)
    );
    let message = match args.NotificationType() {
        Ok(PushNotificationType::Raw) => args
            .RawNotification()
            .and_then(|raw| raw.Content())
            .map(|content| crate::text_message(&id, &content.to_string())),
        Ok(PushNotificationType::Toast) => toast_message(&id, args),
        // Tiles and badges are the Start menu's.
        _ => return,
    };
    match message {
        Ok(mut message) => {
            message["sentAt"] = json!(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |elapsed| elapsed.as_millis() as u64)
            );
            crate::emit(&json!({"type": "message", "message": message}));
        }
        Err(error) => {
            crate::emit(&crate::failure(
                None,
                &format!("could not read a WNS notification: {error}"),
            ));
        }
    }
}

fn toast_message(
    id: &str,
    args: &PushNotificationReceivedEventArgs,
) -> windows::core::Result<Value> {
    // The plugin shows it (or not) itself.
    args.SetCancel(true)?;
    let document = args.ToastNotification()?.Content()?;
    let texts = document.GetElementsByTagName(&HSTRING::from("text"))?;
    let mut lines = Vec::new();
    for index in 0..texts.Length()? {
        lines.push(texts.Item(index)?.InnerText()?.to_string());
    }
    let launch = match document
        .DocumentElement()?
        .GetAttribute(&HSTRING::from("launch"))
    {
        Ok(launch) => launch.to_string(),
        Err(_) => String::new(),
    };
    let mut message = json!({"id": id, "data": {}});
    if !launch.is_empty() {
        message["data"]["launch"] = json!(launch);
    }
    if let Some(title) = lines.first() {
        message["notification"] = json!({"title": title});
        if lines.len() > 1 {
            message["notification"]["body"] = json!(lines[1..].join("\n"));
        }
    }
    Ok(message)
}

#[cfg(test)]
mod tests {
    use super::{Channel, Service, Task, worker};
    use serde_json::{Value, json};
    use std::collections::VecDeque;
    use std::sync::mpsc::{self, RecvTimeoutError};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    type Log = Arc<Mutex<Vec<String>>>;

    /// How long a test waits on the worker before it fails.
    const WAIT: Duration = Duration::from_secs(10);

    /// One of the app's channels, which all have the URI "U"; records what is done with it.
    struct Fake(usize, Log);

    impl Channel for Fake {
        fn uri(&self) -> windows::core::Result<String> {
            Ok("U".into())
        }
        fn listen(&self) -> windows::core::Result<i64> {
            self.1.lock().unwrap().push(format!("listen {}", self.0));
            Ok(7)
        }
        fn unlisten(&self, registration: i64) {
            self.1
                .lock()
                .unwrap()
                .push(format!("unlisten {} {registration}", self.0));
        }
        fn close(&self) {
            self.1.lock().unwrap().push(format!("close {}", self.0));
        }
    }

    /// WNS whose opens finish when the test lets them: the n-th open to begin waits on `gates[n]`.
    struct Slow {
        log: Log,
        gates: VecDeque<mpsc::Receiver<()>>,
        opened: usize,
    }

    impl Service for Slow {
        type Channel = Fake;

        fn open(&mut self) -> windows::core::Result<Fake> {
            let gate = self.gates.pop_front().expect("an open the test planned");
            gate.recv_timeout(WAIT)
                .expect("the test let the open finish");
            self.opened += 1;
            self.log
                .lock()
                .unwrap()
                .push(format!("open {}", self.opened));
            Ok(Fake(self.opened, self.log.clone()))
        }
    }

    /// Runs `tasks` on a worker with `finish.len()` opens, which finish in the order `finish` lists
    /// them; the answers, and what was done with the channels once every task ran.
    fn run(tasks: Vec<Task>, finish: &[usize]) -> (Vec<Value>, Vec<String>) {
        let log = Log::default();
        let (gates, waits): (Vec<_>, VecDeque<_>) = finish.iter().map(|_| mpsc::channel()).unzip();
        let (events, answers) = mpsc::channel();
        let tasks_sender = worker(
            Slow {
                log: log.clone(),
                gates: waits,
                opened: 0,
            },
            move |event| {
                let _ = events.send(event);
            },
        );
        for task in tasks {
            tasks_sender.send(task).unwrap();
        }
        for &open in finish {
            gates[open].send(()).unwrap();
        }
        // The worker ends once it ran every task, dropping `emit`.
        drop(tasks_sender);
        let mut answered = Vec::new();
        loop {
            match answers.recv_timeout(WAIT) {
                Ok(event) => answered.push(event),
                Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => panic!("the worker did not finish its tasks"),
            }
        }
        let log = log.lock().unwrap().clone();
        (answered, log)
    }

    fn listening() -> (Task, mpsc::Receiver<Result<(), String>>) {
        let (reply, answer) = mpsc::channel();
        (Task::Start(reply), answer)
    }

    #[test]
    fn an_open_finishing_late_never_ends_the_uri_a_later_registration_returned() {
        for finish in [[0, 1], [1, 0]] {
            let (start, started) = listening();
            let tasks = vec![
                start,
                Task::Register(Some(1)),
                Task::Unregister(Some(2)),
                Task::Register(Some(3)),
            ];
            let (answers, log) = run(tasks, &finish);
            assert_eq!(started.recv_timeout(WAIT).unwrap(), Ok(()));
            // Nothing closes a channel after the second registration's open: "U" stays valid.
            assert_eq!(
                log,
                [
                    "open 1",
                    "listen 1",
                    "unlisten 1 7",
                    "close 1",
                    "open 2",
                    "listen 2"
                ],
                "opens finishing in the order {finish:?}"
            );
            assert_eq!(
                answers,
                [
                    json!({"type": "registered", "seq": 1, "token": "U"}),
                    json!({"type": "unregistered", "seq": 2}),
                    json!({"type": "registered", "seq": 3, "token": "U"}),
                ],
                "opens finishing in the order {finish:?}"
            );
        }
    }

    #[test]
    fn unregister_or_stop_while_a_channel_opens_leaves_nothing_registered() {
        let (start, _) = listening();
        let tasks = vec![start, Task::Register(Some(1)), Task::Unregister(Some(2))];
        let (answers, log) = run(tasks, &[0]);
        assert_eq!(
            answers,
            [
                json!({"type": "registered", "seq": 1, "token": "U"}),
                json!({"type": "unregistered", "seq": 2})
            ]
        );
        assert_eq!(log, ["open 1", "listen 1", "unlisten 1 7", "close 1"]);

        let (start, _) = listening();
        let (_, log) = run(vec![start, Task::Register(Some(1)), Task::Stop], &[0]);
        assert_eq!(log, ["open 1", "listen 1", "unlisten 1 7"]);
    }

    #[test]
    fn the_app_closing_stops_listening_and_keeps_the_channel() {
        let (first, _) = listening();
        let (next, _) = listening();
        // The next run listens on it again; unregister ends it.
        let tasks = vec![
            first,
            Task::Register(Some(1)),
            Task::Stop,
            next,
            Task::Unregister(Some(2)),
        ];
        let (_, log) = run(tasks, &[0]);
        assert_eq!(
            log,
            [
                "open 1",
                "listen 1",
                "unlisten 1 7",
                "listen 1",
                "unlisten 1 7",
                "close 1"
            ]
        );
    }

    #[test]
    fn an_unpackaged_process_is_told_why() {
        // cargo test runs unpackaged.
        let support = super::support();
        assert_eq!(support["supported"], false);
        assert!(
            support["reason"]
                .as_str()
                .unwrap()
                .contains("package identity")
        );
        assert!(super::start().is_err());
    }
}
