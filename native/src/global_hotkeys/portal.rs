//! Wayland: the XDG desktop portal's GlobalShortcuts. Each hotkey is a session of its own holding
//! one shortcut, whose id is the accelerator and whose preferred trigger is its keys: binding it
//! shows the desktop's dialog, where the user confirms it, picks other keys or turns it down, and
//! closing the session unregisters it. The desktop remembers what the user chose for the app's
//! shortcut ids; it may bind other keys later (`ShortcutsChanged`) or close a session itself
//! (`Closed`), which lets that hotkey go. A portal that ends or restarts takes the sessions it made
//! with it: their hotkeys let go, free to be registered again, and a register whose dialog it was
//! to show is answered. Two hotkeys the desktop bound to the same keys are one.
//! A portal without GlobalShortcuts, or none at all, answers every request `supported: false`.
//!
//! The thread that runs the requests never waits for the portal: connecting, binding and closing
//! run on threads of their own and report back to it, as do the portal's signals, so an
//! unregister never waits behind a dialog the user has not answered. Every wait for the portal is
//! bounded but that dialog's. A failed connection is tried again by the next register.
use super::{Code, Failure, Job, Key, Registry, Sink, answer, press, released, x11::named_keysym};
use std::{
    collections::HashMap,
    os::unix::net::UnixStream,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::Duration,
};
use xkeysym::Keysym;
use zbus::proxy::CacheProperties;
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};

const DESTINATION: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const INTERFACE: &str = "org.freedesktop.portal.GlobalShortcuts";
const SESSION: &str = "org.freedesktop.portal.Session";
/// The bus itself, which tells who owns a name.
const BUS: &str = "org.freedesktop.DBus";

/// libdbus's default reply timeout: how long a portal that does not answer holds a request.
pub(super) const REPLY_TIMEOUT: Duration = Duration::from_secs(25);

pub(super) struct Service {
    events: Option<mpsc::Sender<Event>>,
    sink: Sink,
}

impl Service {
    /// Each wait for the portal lasts `timeout` at most.
    pub(super) fn start(sink: Sink, app_id: Option<String>, timeout: Duration) -> Self {
        let (events, received) = mpsc::channel();
        let state = State {
            sink: sink.clone(),
            app_id,
            timeout,
            events: events.clone(),
            link: Link::Down,
            generation: 0,
            registry: Registry::new(),
            next_token: 1,
        };
        let spawned = std::thread::Builder::new()
            .name("tarve-hotkeys".into())
            .spawn(move || state.run(&received));
        Self {
            events: spawned.is_ok().then_some(events),
            sink,
        }
    }

    pub(super) fn send(&self, job: Job) {
        let request_id = job.request_id().to_string();
        if !self
            .events
            .as_ref()
            .is_some_and(|events| events.send(Event::Job(job)).is_ok())
        {
            (self.sink)(answer(
                &request_id,
                Err(Failure::new(
                    Code::Failed,
                    "the portal hotkey thread has ended",
                )),
            ));
        }
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        // The thread closes the connection, which closes every session, and ends; nothing here
        // waits for it or for the portal.
        if let Some(events) = &self.events {
            let _ = events.send(Event::Quit);
        }
    }
}

/// What the requests' thread hears: the app's jobs, and what the threads it started report.
enum Event {
    Job(Job),
    Connected {
        generation: u64,
        result: Result<Portal, Failure>,
    },
    /// The portal `portal` (its unique name) made the session of the bind under `token`.
    Made {
        token: u64,
        portal: String,
    },
    Bound {
        token: u64,
        result: Result<(String, String), Failure>,
    },
    Activated {
        session: String,
        id: String,
    },
    /// The keys the desktop bound each shortcut of a session to now.
    Changed {
        session: String,
        shortcuts: Vec<(String, String)>,
    },
    Closed {
        session: String,
    },
    /// The portal `portal` (its unique name) let go of the portal's name, heard on the connection
    /// `generation`: it ended or restarted.
    Left {
        generation: u64,
        portal: String,
    },
    /// The connection `generation` to the session bus closed.
    Lost {
        generation: u64,
    },
    Quit,
}

/// The session bus connection and the portal's GlobalShortcuts on it.
#[derive(Clone)]
struct Portal {
    connection: zbus::Connection,
    proxy: zbus::Proxy<'static>,
}

enum Link {
    Down,
    Connecting,
    Up(Portal),
}

/// A hotkey of the app: being bound, or bound.
enum Session {
    /// Waiting for the connection, then for the desktop's answer.
    Binding {
        token: u64,
        request_id: String,
        description: String,
        preferred: String,
        /// Dropped to cancel the bind, once it runs.
        cancel: Option<UnixStream>,
        /// The portal that made its session (its unique name), once one has.
        portal: Option<String>,
    },
    Bound {
        path: String,
        /// The keys the desktop bound it to, as it names them.
        trigger: String,
        /// The portal that made it: the session lasts as long as that portal.
        portal: String,
    },
}

struct State {
    sink: Sink,
    app_id: Option<String>,
    timeout: Duration,
    /// For the threads it starts to report.
    events: mpsc::Sender<Event>,
    link: Link,
    /// Of the connection last asked for.
    generation: u64,
    registry: Registry<Session>,
    next_token: u64,
}

impl State {
    fn run(mut self, events: &mpsc::Receiver<Event>) {
        for event in events {
            match event {
                Event::Job(job) => self.job(job),
                Event::Connected { generation, result } if generation == self.generation => {
                    self.connected(result);
                }
                Event::Made { token, portal } => {
                    for held in self.registry.held_mut() {
                        if let Session::Binding {
                            token: waiting,
                            portal: maker,
                            ..
                        } = &mut held.grab
                            && *waiting == token
                        {
                            *maker = Some(portal.clone());
                        }
                    }
                }
                Event::Bound { token, result } => self.bound(token, result),
                Event::Activated { session, id } => {
                    let held = |held: &super::Held<Session>| {
                        held.name == id
                            && matches!(&held.grab, Session::Bound { path, .. } if *path == session)
                    };
                    if self.registry.find(held).is_some() {
                        (self.sink)(press(&id));
                    }
                }
                Event::Changed { session, shortcuts } => {
                    for (id, now) in shortcuts {
                        for held in self.registry.held_mut() {
                            if let Session::Bound { path, trigger, .. } = &mut held.grab
                                && *path == session
                                && held.name == id
                            {
                                *trigger = now.clone();
                            }
                        }
                    }
                }
                Event::Closed { session } => {
                    self.registry.take(|held| {
                        matches!(&held.grab, Session::Bound { path, .. } if *path == session)
                    });
                }
                Event::Left { generation, portal } if generation == self.generation => {
                    self.left(&portal);
                }
                Event::Lost { generation } if generation == self.generation => self.lost(),
                Event::Quit => break,
                Event::Connected { .. } | Event::Left { .. } | Event::Lost { .. } => {}
            }
        }
        // Every bind ends with its cancel, every session with the connection.
        drop(self.registry.take_all());
        if let Link::Up(portal) = self.link {
            let _ = async_io::block_on(portal.connection.close());
        }
    }

    fn job(&mut self, job: Job) {
        match job {
            Job::Register {
                request_id,
                accelerator,
                description,
            } => {
                let name = accelerator.name.clone();
                if let Err(failure) = self.registry.free(&name, |_| false) {
                    return (self.sink)(answer(&request_id, Err(failure)));
                }
                let token = self.next_token;
                self.next_token += 1;
                self.registry.hold(
                    name,
                    0,
                    Session::Binding {
                        token,
                        request_id,
                        description,
                        preferred: trigger(&accelerator),
                        cancel: None,
                        portal: None,
                    },
                );
                match self.link {
                    Link::Up(_) => self.bind(token),
                    Link::Down => self.connect(),
                    Link::Connecting => {}
                }
            }
            Job::Unregister { request_id, name } => {
                if let Some(held) = self.registry.take(|held| held.name == name) {
                    self.let_go(held);
                }
                (self.sink)(released(&request_id));
            }
            Job::UnregisterAll { request_id } => {
                for held in self.registry.take_all() {
                    self.let_go(held);
                }
                (self.sink)(released(&request_id));
            }
        }
    }

    /// Lets an unregistered hotkey go: a bind is cancelled and its register answered, a session
    /// closed.
    fn let_go(&self, held: super::Held<Session>) {
        match held.grab {
            Session::Binding { request_id, .. } => (self.sink)(answer(
                &request_id,
                Err(Failure::new(
                    Code::Failed,
                    format!("{} was unregistered before the desktop answered", held.name),
                )),
            )),
            Session::Bound { path, .. } => self.close(path),
        }
    }

    fn connect(&mut self) {
        self.link = Link::Connecting;
        self.generation += 1;
        let (generation, events) = (self.generation, self.events.clone());
        let (app_id, timeout) = (self.app_id.clone(), self.timeout);
        let spawned = std::thread::Builder::new()
            .name("tarve-hotkey-connect".into())
            .spawn(move || {
                let connected = within(timeout, "connecting", connect(app_id.as_deref()));
                let result = async_io::block_on(connected).and_then(|(portal, signals)| {
                    let events = events.clone();
                    std::thread::Builder::new()
                        .name("tarve-hotkey-signals".into())
                        .spawn(move || {
                            async_io::block_on(follow(signals, generation, &events));
                            let _ = events.send(Event::Lost { generation });
                        })
                        .map_err(|error| {
                            Failure::new(Code::Failed, format!("no portal thread: {error}"))
                        })?;
                    Ok(portal)
                });
                let _ = events.send(Event::Connected { generation, result });
            });
        if let Err(error) = spawned {
            let failure = Failure::new(Code::Failed, format!("no portal thread: {error}"));
            self.connected(Err(failure));
        }
    }

    fn connected(&mut self, result: Result<Portal, Failure>) {
        match result {
            Ok(portal) => {
                self.link = Link::Up(portal);
                let waiting: Vec<u64> = self
                    .registry
                    .held_mut()
                    .iter()
                    .filter_map(|held| match held.grab {
                        Session::Binding { token, .. } => Some(token),
                        Session::Bound { .. } => None,
                    })
                    .collect();
                for token in waiting {
                    self.bind(token);
                }
            }
            Err(failure) => {
                self.link = Link::Down;
                for held in self.registry.take_all() {
                    if let Session::Binding { request_id, .. } = held.grab {
                        (self.sink)(answer(&request_id, Err(failure.clone())));
                    }
                }
            }
        }
    }

    /// Starts binding the hotkey that waits under `token`.
    fn bind(&mut self, token: u64) {
        let Link::Up(portal) = &self.link else { return };
        let portal = portal.clone();
        let (events, timeout) = (self.events.clone(), self.timeout);
        let Some(held) = self.registry.held_mut().iter_mut().find(
            |held| matches!(held.grab, Session::Binding { token: waiting, .. } if waiting == token),
        ) else {
            return;
        };
        let Session::Binding {
            description,
            preferred,
            cancel,
            ..
        } = &mut held.grab
        else {
            return;
        };
        let (id, description, preferred) =
            (held.name.clone(), description.clone(), preferred.clone());
        let started = UnixStream::pair().and_then(|(own, cancelled)| {
            let cancelled = async_io::Async::new(cancelled)?;
            std::thread::Builder::new()
                .name("tarve-hotkey-bind".into())
                .spawn(move || {
                    let made = |maker: &str| {
                        let portal = maker.to_string();
                        let _ = events.send(Event::Made { token, portal });
                    };
                    let bound = bind(
                        &portal,
                        &id,
                        &description,
                        preferred,
                        timeout,
                        &cancelled,
                        made,
                    );
                    if let Some(result) = async_io::block_on(bound) {
                        let _ = events.send(Event::Bound { token, result });
                    }
                })?;
            Ok(own)
        });
        match started {
            Ok(own) => *cancel = Some(own),
            Err(error) => {
                let failure = Failure::new(Code::Failed, format!("no portal thread: {error}"));
                self.bound(token, Err(failure));
            }
        }
    }

    fn bound(&mut self, token: u64, result: Result<(String, String), Failure>) {
        let waiting = |held: &super::Held<Session>| matches!(held.grab, Session::Binding { token: waiting, .. } if waiting == token);
        let Some(held) = self.registry.take(waiting) else {
            // Unregistered while the desktop bound it.
            if let Ok((path, _)) = result {
                self.close(path);
            }
            return;
        };
        let Session::Binding {
            request_id, portal, ..
        } = held.grab
        else {
            return;
        };
        let result = result.and_then(|(path, trigger)| {
            let same = |other: &Session| {
                matches!(other, Session::Bound { trigger: keys, .. } if !keys.is_empty() && *keys == trigger)
            };
            match self.registry.free(&held.name, same) {
                Ok(()) => Ok((path, trigger)),
                Err(failure) => {
                    self.close(path);
                    Err(failure)
                }
            }
        });
        let answered = answer(
            &request_id,
            result.map(|(path, trigger)| {
                let session = Session::Bound {
                    path,
                    trigger: trigger.clone(),
                    // `Made` came before, from the same thread.
                    portal: portal.unwrap_or_default(),
                };
                self.registry.hold(held.name, 0, session);
                Some(trigger)
            }),
        );
        (self.sink)(answered);
    }

    /// The portal `gone` left, and the sessions it made with it: their hotkeys let go, and the
    /// registers whose dialog it was to show are answered.
    fn left(&mut self, gone: &str) {
        let made = |held: &super::Held<Session>| match &held.grab {
            Session::Binding { portal, .. } => portal.as_deref() == Some(gone),
            Session::Bound { portal, .. } => portal == gone,
        };
        while let Some(held) = self.registry.take(made) {
            if let Session::Binding { request_id, .. } = held.grab {
                let failure = Failure::new(
                    Code::Failed,
                    "the desktop portal went away before it answered",
                );
                (self.sink)(answer(&request_id, Err(failure)));
            }
        }
    }

    /// The connection closed, and every session with it.
    fn lost(&mut self) {
        self.link = Link::Down;
        for held in self.registry.take_all() {
            if let Session::Binding { request_id, .. } = held.grab {
                let failure = Failure::new(Code::Failed, "the session bus connection closed");
                (self.sink)(answer(&request_id, Err(failure)));
            }
        }
    }

    /// Closes session `path`, on a thread of its own.
    fn close(&self, path: String) {
        let Link::Up(portal) = &self.link else {
            return;
        };
        let (connection, timeout) = (portal.connection.clone(), self.timeout);
        // Without a thread the session lasts as long as the connection.
        let _ = std::thread::Builder::new()
            .name("tarve-hotkey-close".into())
            .spawn(move || {
                let closed = async { close(&connection, &path).await.map_err(failed("Close")) };
                let _ = async_io::block_on(within(timeout, "Close", closed));
            });
    }
}

/// A zbus error as a failure of `what`.
fn failed(what: &str) -> impl Fn(zbus::Error) -> Failure + '_ {
    move |error| Failure::new(Code::Failed, format!("{what}: {error}"))
}

/// `future`'s result, or a failure once `timeout` has passed: neither the session bus nor zbus
/// ends a call that no one answers.
async fn within<T>(
    timeout: Duration,
    what: &str,
    future: impl Future<Output = Result<T, Failure>>,
) -> Result<T, Failure> {
    futures_lite::future::or(future, async {
        async_io::Timer::after(timeout).await;
        Err(Failure::new(
            Code::Failed,
            format!(
                "{what}: the desktop portal did not answer within {} s",
                timeout.as_secs_f32()
            ),
        ))
    })
    .await
}

/// What a connection hears of the portal: its signals, and each change of who owns its name.
struct Signals {
    portal: zbus::MessageStream,
    owners: zbus::MessageStream,
}

/// Connects to the session bus, finds the portal's GlobalShortcuts and follows its signals.
async fn connect(app_id: Option<&str>) -> Result<(Portal, Signals), Failure> {
    let unsupported = |why: String| Failure::new(Code::Unsupported, why);
    let connection = zbus::Connection::session()
        .await
        .map_err(|error| unsupported(format!("no D-Bus session bus: {error}")))?;
    if let Some(app_id) = app_id {
        // A host app's id, before any other portal call (xdg-desktop-portal 1.19+); an older
        // portal, without this interface, names the app from its process instead.
        let _ = connection
            .call_method(
                Some(DESTINATION),
                PATH,
                Some("org.freedesktop.host.portal.Registry"),
                "Register",
                &(app_id, HashMap::<&str, Value<'_>>::new()),
            )
            .await;
    }
    // Every signal of the portal's objects, in the order it sends them: a shortcut's activations,
    // its new keys and its session's closing. And each change of the portal's owner, followed
    // before any session is made.
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .path_namespace(PATH)
        .map(|rule| rule.build())
        .map_err(failed("signals"))?;
    let portal_signals = zbus::MessageStream::for_match_rule(rule, &connection, None)
        .await
        .map_err(failed("signals"))?;
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(BUS)
        .and_then(|rule| rule.path("/org/freedesktop/DBus"))
        .and_then(|rule| rule.interface(BUS))
        .and_then(|rule| rule.member("NameOwnerChanged"))
        .and_then(|rule| rule.add_arg(DESTINATION))
        .map(|rule| rule.build())
        .map_err(failed("signals"))?;
    let owners = zbus::MessageStream::for_match_rule(rule, &connection, None)
        .await
        .map_err(failed("signals"))?;
    let portal = proxy(&connection, PATH, INTERFACE)
        .await
        .map_err(|error| unsupported(format!("no desktop portal: {error}")))?;
    portal
        .get_property::<u32>("version")
        .await
        .map_err(|error| {
            unsupported(format!(
                "the desktop portal has no GlobalShortcuts: {error}"
            ))
        })?;
    let portal = Portal {
        connection,
        proxy: portal,
    };
    let signals = Signals {
        portal: portal_signals,
        owners,
    };
    Ok((portal, signals))
}

async fn proxy(
    connection: &zbus::Connection,
    path: &str,
    interface: &'static str,
) -> zbus::Result<zbus::Proxy<'static>> {
    zbus::proxy::Builder::<zbus::Proxy<'static>>::new(connection)
        .destination(DESTINATION)?
        .path(path.to_string())?
        .interface(interface)?
        .cache_properties(CacheProperties::No)
        .build()
        .await
}

/// Binds shortcut `id` in a session of its own: the session and the keys the desktop bound it to,
/// or why not, with no session left open; None, with its session closed, once `cancelled` is
/// readable (the other end dropped). `made` hears which portal (its unique name) made the session,
/// before the shortcut is bound.
async fn bind(
    link: &Portal,
    id: &str,
    description: &str,
    preferred: String,
    timeout: Duration,
    cancelled: &async_io::Async<UnixStream>,
    made: impl FnOnce(&str),
) -> Option<Result<(String, String), Failure>> {
    let Portal {
        connection,
        proxy: portal,
    } = link;
    let session_token = token();
    let create = |handle: &str| {
        (HashMap::from([
            ("handle_token", Value::from(handle.to_string())),
            ("session_handle_token", Value::from(session_token)),
        ]),)
    };
    let created = request(connection, portal, "CreateSession", create, timeout, true).await;
    let session = match created.and_then(|(maker, created)| {
        let session = created
            .get("session_handle")
            .and_then(|value| text(value))
            .ok_or_else(|| Failure::new(Code::Failed, "the portal named no session"))?;
        Ok((maker, session))
    }) {
        Ok((maker, session)) => {
            made(&maker);
            session
        }
        Err(failure) => return Some(Err(failure)),
    };
    let bound = futures_lite::future::or(
        async {
            let bound = bind_shortcut(
                connection,
                portal,
                &session,
                id,
                description,
                preferred,
                timeout,
            );
            Some(bound.await)
        },
        async {
            let _ = cancelled.readable().await;
            None
        },
    );
    let result = match bound.await {
        Some(Ok(trigger)) => return Some(Ok((session, trigger))),
        Some(Err(failure)) => Some(Err(failure)),
        None => None,
    };
    let closed = async { close(connection, &session).await.map_err(failed("Close")) };
    let _ = within(timeout, "Close", closed).await;
    result
}

/// Binds shortcut `id` in `session`, once the user confirms it: the keys the desktop bound it to.
async fn bind_shortcut(
    connection: &zbus::Connection,
    portal: &zbus::Proxy<'static>,
    session: &str,
    id: &str,
    description: &str,
    preferred: String,
    timeout: Duration,
) -> Result<String, Failure> {
    let session_path = ObjectPath::try_from(session)
        .map_err(|error| Failure::new(Code::Failed, format!("session {session:?}: {error}")))?;
    let shortcut = HashMap::from([
        ("description", Value::from(description)),
        ("preferred_trigger", Value::from(preferred)),
    ]);
    let body = |handle: &str| {
        (
            session_path,
            vec![(id, shortcut)],
            "",
            HashMap::from([("handle_token", Value::from(handle.to_string()))]),
        )
    };
    // The answer waits for the user's dialog: as long as the user takes.
    request(connection, portal, "BindShortcuts", body, timeout, false)
        .await
        .and_then(|(_, results)| {
            match results
                .get("shortcuts")
                .and_then(|shortcuts| bound_trigger(shortcuts, id))
            {
                None => Err(Failure::new(
                    Code::Denied,
                    format!("the desktop did not bind {id}"),
                )),
                Some(trigger) if trigger.is_empty() => Err(Failure::new(
                    Code::Conflict,
                    format!("the desktop bound no keys to {id}: another shortcut may hold them"),
                )),
                Some(trigger) => Ok(trigger),
            }
        })
}

async fn close(connection: &zbus::Connection, session: &str) -> zbus::Result<()> {
    proxy(connection, session, SESSION)
        .await?
        .call_method("Close", &())
        .await
        .map(drop)
}

/// A request token: unique in this process, as the portal's request and session paths are.
fn token() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!(
        "tarve{}_{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

/// Where the portal answers a request `token` of the connection `unique` (`:1.42`).
pub(super) fn request_path(unique: &str, token: &str) -> String {
    let sender = unique.trim_start_matches(':').replace('.', "_");
    format!("{PATH}/request/{sender}/{token}")
}

/// Calls `method` with the body `body` makes from a fresh request token, and waits for the
/// request's `Response`: the portal that answered (its unique name) and the results, or why not.
/// The call waits `timeout` at most, and so does the response when `bounded`; one that waits for
/// the user's dialog is not.
async fn request<B>(
    connection: &zbus::Connection,
    portal: &zbus::Proxy<'static>,
    method: &str,
    body: impl FnOnce(&str) -> B,
    timeout: Duration,
    bounded: bool,
) -> Result<(String, HashMap<String, OwnedValue>), Failure>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
{
    use futures_lite::StreamExt;
    let failed = failed(method);
    let call = async {
        let handle = token();
        let unique = connection
            .unique_name()
            .map(|name| name.to_string())
            .unwrap_or_default();
        // Listened to before the call: the answer may come before the call returns.
        let expected = request_path(&unique, &handle);
        let mut responses = proxy(connection, &expected, "org.freedesktop.portal.Request")
            .await
            .map_err(&failed)?
            .receive_signal("Response")
            .await
            .map_err(&failed)?;
        let reply = portal
            .call_method(method, &body(&handle))
            .await
            .map_err(&failed)?;
        let answerer = reply.header().sender().map(|name| name.to_string());
        let path: OwnedObjectPath = reply.body().deserialize().map_err(&failed)?;
        if path.as_str() != expected {
            // A portal older than predictable request paths (0.9).
            responses = proxy(connection, path.as_str(), "org.freedesktop.portal.Request")
                .await
                .map_err(&failed)?
                .receive_signal("Response")
                .await
                .map_err(&failed)?;
        }
        Ok((answerer.unwrap_or_default(), responses))
    };
    let (answerer, mut responses) = within(timeout, method, call).await?;
    let response = async {
        responses
            .next()
            .await
            .ok_or_else(|| Failure::new(Code::Failed, format!("{method}: the portal went away")))
    };
    let response = match bounded {
        true => within(timeout, method, response).await?,
        false => response.await?,
    };
    let (code, results): (u32, HashMap<String, OwnedValue>) =
        response.body().deserialize().map_err(&failed)?;
    match code {
        0 => Ok((answerer, results)),
        1 => Err(Failure::new(
            Code::Denied,
            format!("{method}: the user turned it down"),
        )),
        _ => Err(Failure::new(
            Code::Failed,
            format!("{method}: the portal ended it"),
        )),
    }
}

/// Hands the portal's signals to the requests' thread, and each portal's leaving, in the order
/// the connection `generation` received them, until it closes.
async fn follow(signals: Signals, generation: u64, events: &mpsc::Sender<Event>) {
    use futures_lite::StreamExt;
    use ordered_stream::OrderedStreamExt;
    let Signals { portal, owners } = signals;
    let mut messages = std::pin::pin!(ordered_stream::join(portal, owners).into_stream());
    while let Some(message) = messages.next().await {
        let Ok(message) = message else {
            continue;
        };
        let event = match owner_change(&message) {
            Some(old) => (!old.is_empty()).then_some(Event::Left {
                generation,
                portal: old,
            }),
            None => signal(&message),
        };
        if let Some(event) = event
            && events.send(event).is_err()
        {
            return;
        }
    }
}

/// A `NameOwnerChanged` of the portal's name: the owner it had, `""` for none.
fn owner_change(message: &zbus::Message) -> Option<String> {
    let header = message.header();
    if (header.interface()?.as_str(), header.member()?.as_str()) != (BUS, "NameOwnerChanged") {
        return None;
    }
    let (_, old, _) = message
        .body()
        .deserialize::<(String, String, String)>()
        .ok()?;
    Some(old)
}

/// What a portal signal tells the requests' thread.
fn signal(message: &zbus::Message) -> Option<Event> {
    let header = message.header();
    let body = message.body();
    match (header.interface()?.as_str(), header.member()?.as_str()) {
        (INTERFACE, "Activated") => {
            let (session, id, _, _) = body
                .deserialize::<(OwnedObjectPath, String, u64, HashMap<String, OwnedValue>)>()
                .ok()?;
            Some(Event::Activated {
                session: session.to_string(),
                id,
            })
        }
        (INTERFACE, "ShortcutsChanged") => {
            let (session, shortcuts) = body
                .deserialize::<(OwnedObjectPath, Vec<(String, HashMap<String, OwnedValue>)>)>()
                .ok()?;
            let shortcuts = shortcuts
                .into_iter()
                .map(|(id, details)| {
                    let keys = details
                        .get("trigger_description")
                        .and_then(|value| text(value));
                    (id, keys.unwrap_or_default())
                })
                .collect();
            Some(Event::Changed {
                session: session.to_string(),
                shortcuts,
            })
        }
        (SESSION, "Closed") => Some(Event::Closed {
            session: header.path()?.to_string(),
        }),
        _ => None,
    }
}

fn plain<'v>(mut value: &'v Value<'v>) -> &'v Value<'v> {
    while let Value::Value(inner) = value {
        value = inner;
    }
    value
}

fn text(value: &Value<'_>) -> Option<String> {
    match plain(value) {
        Value::Str(text) => Some(text.to_string()),
        Value::ObjectPath(path) => Some(path.to_string()),
        _ => None,
    }
}

/// The keys the portal says it bound shortcut `id` to (`trigger_description`), in a `shortcuts`
/// result; empty when it bound none, None when the shortcut is not there.
pub(super) fn bound_trigger(shortcuts: &Value<'_>, id: &str) -> Option<String> {
    let Value::Array(shortcuts) = plain(shortcuts) else {
        return None;
    };
    shortcuts.inner().iter().find_map(|shortcut| {
        let Value::Structure(shortcut) = plain(shortcut) else {
            return None;
        };
        let [name, details] = shortcut.fields() else {
            return None;
        };
        if text(name)? != id {
            return None;
        }
        let Value::Dict(details) = plain(details) else {
            return Some(String::new());
        };
        Some(
            details
                .iter()
                .find(|(key, _)| text(key).as_deref() == Some("trigger_description"))
                .and_then(|(_, value)| text(value))
                .unwrap_or_default(),
        )
    })
}

/// An accelerator as the XDG shortcuts specification writes a trigger (`CTRL+ALT+k`): modifiers,
/// then the key's keysym name.
pub(super) fn trigger(accelerator: &super::Accelerator) -> String {
    let modifiers = accelerator.modifiers;
    let mut parts: Vec<String> = [
        (modifiers.ctrl, "CTRL"),
        (modifiers.alt, "ALT"),
        (modifiers.shift, "SHIFT"),
        (modifiers.meta, "LOGO"),
    ]
    .into_iter()
    .filter(|(on, _)| *on)
    .map(|(_, name)| name.to_string())
    .collect();
    let keysym = match accelerator.key {
        Key::Named(named) => Keysym::new(named_keysym(named)),
        Key::Char(ch) => {
            let mut lower = ch.to_lowercase();
            let ch = match (lower.next(), lower.next()) {
                (Some(lower), None) => lower,
                _ => ch,
            };
            Keysym::from_char(ch)
        }
    };
    parts.push(match keysym.name() {
        Some(name) => name.trim_start_matches("XK_").to_string(),
        None => format!("U{:04X}", keysym.raw() & 0x00ff_ffff),
    });
    parts.join("+")
}
