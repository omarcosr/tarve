//! The connections of the HTTP client (remote images and media): through the proxy the system
//! names for each host, and trusted by the bundled roots or, for a certificate they do not know,
//! by the system's certificate store (`tls`).
//!
//! A proxy from the environment (`ALL_PROXY`, `HTTPS_PROXY`, `HTTP_PROXY`, with `NO_PROXY`) wins,
//! as ureq reads it. Else the system's settings are asked about each origin on another thread
//! and the answer kept for `ROUTE_LIFETIME`: on Windows WinHTTP's for the user (automatic
//! detection (WPAD), a configuration script (PAC), the manual proxy and its exceptions), on Linux
//! the XDG desktop portal's proxy resolver (GNOME's and KDE's settings, PAC included). macOS and
//! Android read only the environment. The system is first asked when an update gives an image a
//! remote source (`prefetch`) or a request goes out (the first document's images: once painted),
//! never at startup, one origin after another on one thread, and a connection waits for its
//! origin's answer: nothing reaches a host before its route is known. This computer
//! (`localhost`, loopback addresses) is reached straight, whatever a proxy setting says.
use base64::Engine;
use std::collections::HashMap;
use std::fmt;
use std::io;
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use ureq::config::{Config, ConfigBuilder};
use ureq::http::Uri;
use ureq::typestate::AgentScope;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{
    Buffers, ConnectProxyConnector, ConnectionDetails, Connector, Either, NextTimeout,
    SocksConnector, TcpConnector, Transport,
};
use ureq::{Error, Proxy, ProxyProtocol};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(test)]
mod tests;
mod tls;
#[cfg(target_os = "windows")]
mod windows;

/// How long an origin's route is kept: the system's settings change while an app runs (a VPN
/// connects, the computer joins another network), and asking again costs about 0.1 ms (WinHTTP,
/// whose settings are kept as long) to 1 ms (the portal) once a minute per origin.
const ROUTE_LIFETIME: Duration = Duration::from_secs(60);

/// One way to a host. A route lists them in the system's order of preference: the next is
/// tried when one cannot be reached, as a PAC script's list is.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Hop {
    Direct,
    Proxy(Proxy),
}

/// The system's answer about an origin: its hops in order (none: the settings name only proxies
/// this client cannot use, and its requests fail), or why the settings could not be read.
type Answer = Result<Vec<Hop>, String>;

/// The scheme, host and port a connection goes to, and the URL a proxy script is asked about:
/// the origin alone, as browsers ask about `https://` URLs and written as they write it (no
/// default port), so one answer serves the origin.
#[derive(Clone)]
pub(crate) struct Origin {
    // Windows' manual settings pick a proxy and an exception by scheme, host and port.
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub(crate) scheme: &'static str,
    pub(crate) host: String,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub(crate) port: u16,
    pub(crate) url: String,
}

impl Origin {
    fn of(uri: &Uri) -> Option<Self> {
        let (scheme, default_port) = match uri.scheme_str()? {
            scheme if scheme.eq_ignore_ascii_case("https") => ("https", 443),
            scheme if scheme.eq_ignore_ascii_case("http") => ("http", 80),
            _ => return None,
        };
        let host = uri.host()?.to_ascii_lowercase();
        let port = uri.port_u16().unwrap_or(default_port);
        let url = if port == default_port {
            format!("{scheme}://{host}/")
        } else {
            format!("{scheme}://{host}:{port}/")
        };
        Some(Self {
            scheme,
            host,
            port,
            url,
        })
    }

    /// This computer: a proxy elsewhere cannot reach it, so browsers never send it one.
    fn is_loopback(&self) -> bool {
        let host = self.host.trim_start_matches('[').trim_end_matches(']');
        // `localhost.`: the same name, fully qualified.
        let name = host.strip_suffix('.').unwrap_or(host);
        name == "localhost"
            || name.ends_with(".localhost")
            || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
    }
}

type Lookup = dyn Fn(&Origin) -> Answer + Send + Sync;

/// An origin's route.
enum Route {
    /// The system is being asked: requests wait for its answer.
    Asking(Arc<Question>),
    /// The system's answer, and when it came.
    Known(Instant, Arc<[Hop]>),
}

/// A question to the system, and its answer once it comes.
#[derive(Default)]
struct Question {
    answer: Mutex<Option<Result<Arc<[Hop]>, String>>>,
    answered: Condvar,
}

impl Question {
    /// The answer, waited for within `timeout`: the connection's budget.
    fn wait(&self, timeout: NextTimeout) -> Result<Arc<[Hop]>, Error> {
        let answer = lock(&self.answer);
        let answer = if timeout.after.is_not_happening() {
            self.answered
                .wait_while(answer, |answer| answer.is_none())
                .unwrap_or_else(PoisonError::into_inner)
        } else {
            self.answered
                .wait_timeout_while(answer, *timeout.after, |answer| answer.is_none())
                .unwrap_or_else(PoisonError::into_inner)
                .0
        };
        match &*answer {
            Some(Ok(hops)) => Ok(hops.clone()),
            Some(Err(reason)) => Err(Error::Io(io::Error::other(format!(
                "the system's proxy settings could not be read: {reason}"
            )))),
            None => Err(Error::Timeout(timeout.reason)),
        }
    }
}

/// An origin the lookup thread is to ask about, and the question its answer settles.
type Asked = (Origin, Arc<Question>);

/// Routes connections by the system's settings, kept per origin.
pub(crate) struct Router {
    lookup: Box<Lookup>,
    /// Run by a request about to wait for an answer: work of the lookup's it can do meanwhile.
    prepare: fn(),
    /// Each origin's route, by its URL.
    routes: Mutex<HashMap<String, Route>>,
    /// The lookup thread's queue, started with the first question; the thread ends with it.
    queue: Mutex<Option<Sender<Asked>>>,
}

impl fmt::Debug for Router {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Router").finish_non_exhaustive()
    }
}

static DIRECT: LazyLock<Arc<[Hop]>> = LazyLock::new(|| Arc::new([Hop::Direct]));

impl Router {
    pub(crate) fn new(lookup: Box<Lookup>) -> Self {
        Self {
            lookup,
            prepare: || {},
            routes: Mutex::new(HashMap::new()),
            queue: Mutex::new(None),
        }
    }

    /// The route to `origin`, waiting within `timeout` for the system's answer.
    fn route(self: &Arc<Self>, origin: &Origin, timeout: NextTimeout) -> Result<Arc<[Hop]>, Error> {
        match self.ask(origin) {
            Route::Known(_, hops) => Ok(hops),
            Route::Asking(question) => {
                (self.prepare)();
                question.wait(timeout)
            }
        }
    }

    /// The route to `origin` as it stands, asking the system on the lookup thread unless its
    /// answer is kept or on its way: an origin is asked about once at a time.
    fn ask(self: &Arc<Self>, origin: &Origin) -> Route {
        let now = Instant::now();
        let mut routes = lock(&self.routes);
        match routes.get(&origin.url) {
            Some(Route::Known(answered, hops))
                if now.duration_since(*answered) < ROUTE_LIFETIME =>
            {
                return Route::Known(*answered, hops.clone());
            }
            Some(Route::Asking(question)) => return Route::Asking(question.clone()),
            _ => {}
        }
        routes.retain(|_, route| {
            !matches!(route, Route::Known(answered, _)
                if now.duration_since(*answered) >= ROUTE_LIFETIME)
        });
        let question = Arc::new(Question::default());
        routes.insert(origin.url.clone(), Route::Asking(question.clone()));
        drop(routes);
        if let Err(error) = self.queue((origin.clone(), question.clone())) {
            self.settle(&origin.url, &question, Err(error));
        }
        Route::Asking(question)
    }

    /// Hands `asked` to the lookup thread, which asks the system about one origin after another
    /// and is started with the first.
    fn queue(self: &Arc<Self>, asked: Asked) -> Result<(), String> {
        let sender = {
            let mut queue = lock(&self.queue);
            if let Some(sender) = &*queue {
                sender.clone()
            } else {
                let (sender, questions) = mpsc::channel::<Asked>();
                let router = Arc::downgrade(self);
                std::thread::Builder::new()
                    .name("tarve-proxy-lookup".into())
                    .spawn(move || {
                        for (origin, question) in questions {
                            let Some(router) = router.upgrade() else {
                                return;
                            };
                            router.settle(&origin.url, &question, (router.lookup)(&origin));
                        }
                    })
                    .map_err(|error| error.to_string())?;
                queue.insert(sender).clone()
            }
        };
        sender
            .send(asked)
            .map_err(|_| "the proxy lookup thread ended".to_string())
    }

    /// Hands `answer` to the requests waiting for it, and keeps it for the next ones unless it
    /// is an error, which the next request asks again past.
    fn settle(&self, url: &str, question: &Arc<Question>, answer: Answer) {
        let answer = answer.map(Arc::<[Hop]>::from);
        {
            let mut routes = lock(&self.routes);
            if matches!(routes.get(url), Some(Route::Asking(current)) if Arc::ptr_eq(current, question))
            {
                match &answer {
                    Ok(hops) => {
                        routes.insert(url.to_string(), Route::Known(Instant::now(), hops.clone()));
                    }
                    Err(_) => {
                        routes.remove(url);
                    }
                }
            }
        }
        *lock(&question.answer) = Some(answer);
        question.answered.notify_all();
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn system_lookup(origin: &Origin) -> Answer {
    #[cfg(target_os = "windows")]
    return windows::lookup(origin);
    #[cfg(target_os = "linux")]
    return linux::lookup(origin);
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        let _ = origin;
        Ok(vec![Hop::Direct])
    }
}

fn system_prepare() {
    #[cfg(target_os = "windows")]
    windows::prepare();
}

/// One router for every agent: an origin is asked about once.
static SYSTEM: LazyLock<Arc<Router>> = LazyLock::new(|| {
    Arc::new(Router {
        prepare: system_prepare,
        ..Router::new(Box::new(system_lookup))
    })
});

/// Starts asking the system about `url`'s origin, off this thread: an image names it, and its
/// request, which follows a layout and a paint, finds the answer there or on its way. Nothing
/// when the environment names a proxy, which wins, or for this computer.
pub(crate) fn prefetch(url: &str) {
    static ENVIRONMENT: LazyLock<bool> = LazyLock::new(|| Proxy::try_from_env().is_some());
    if !*ENVIRONMENT
        && let Ok(uri) = url.parse::<Uri>()
        && let Some(origin) = Origin::of(&uri).filter(|origin| !origin.is_loopback())
    {
        SYSTEM.ask(&origin);
    }
}

type Configure = fn(ConfigBuilder<AgentScope>) -> ConfigBuilder<AgentScope>;

/// How the app names itself (`AppOptions.userAgent`): set from the first document, before a
/// request goes out.
static APP_AGENT: Mutex<Option<String>> = Mutex::new(None);

pub(crate) fn set_user_agent(app: Option<&str>) {
    if let Some(app) = app.map(str::trim).filter(|app| !app.is_empty()) {
        *lock(&APP_AGENT) = Some(app.to_string());
    }
}

/// The User-Agent of the agents' requests (remote images, media): the app's name for itself,
/// then the runtime's.
fn user_agent() -> String {
    let runtime = concat!("tarve/", env!("CARGO_PKG_VERSION"));
    match lock(&APP_AGENT).as_deref() {
        Some(app) => format!("{app} ({runtime})"),
        None => runtime.to_string(),
    }
}

/// An agent with `configure`'s settings whose connections follow the system's proxy settings
/// and trust store. Its requests take no request-level config: a proxied connection is made
/// with the agent's.
pub(crate) fn agent(configure: Configure) -> ureq::Agent {
    agent_with(configure, SYSTEM.clone(), None)
}

/// `tls`: the TLS settings, else `tls::shared()`'s.
fn agent_with(
    configure: Configure,
    router: Arc<Router>,
    tls: Option<Arc<rustls::ClientConfig>>,
) -> ureq::Agent {
    let links = Links {
        chain: Arc::new(
            ().chain(SocksConnector::default())
                .chain(ConnectProxyConnector::default())
                .chain(TcpConnector::default())
                .chain(Boxed),
        ),
        tls: tls::Tls(tls),
    };
    let user_agent = user_agent();
    ureq::Agent::with_parts(
        configure(Config::builder().user_agent(&user_agent)).build(),
        Routed {
            router,
            links,
            configure,
            direct: configure(Config::builder()).proxy(None).build(),
            user_agent,
        },
        Resolve,
    )
}

/// The links of a connection: through the SOCKS or CONNECT proxy its settings name, else over
/// TCP straight to its URI's host; then TLS for `https://`.
#[derive(Clone, Debug)]
struct Links {
    chain: Arc<dyn Connector<Out = Box<dyn Transport>>>,
    tls: tls::Tls,
}

impl Links {
    /// To the host, unencrypted.
    fn open(&self, details: &ConnectionDetails) -> Result<Box<dyn Transport>, Error> {
        self.chain
            .connect(details, None)?
            .ok_or(Error::ConnectionFailed)
    }

    /// TLS over `transport`, for an `https://` URI.
    fn secure(
        &self,
        details: &ConnectionDetails,
        transport: Box<dyn Transport>,
    ) -> Result<Box<dyn Transport>, Error> {
        match self.tls.connect(details, Some(transport))? {
            Some(Either::A(transport)) => Ok(transport),
            Some(Either::B(transport)) => Ok(Box::new(transport)),
            None => Err(Error::ConnectionFailed),
        }
    }

    /// A connection to a proxy: straight, with TLS for an HTTPS proxy.
    fn reach(&self, details: &ConnectionDetails) -> Result<Box<dyn Transport>, Error> {
        let transport = self.open(details)?;
        self.secure(details, transport)
    }
}

/// The last link: the chain's transport, boxed.
#[derive(Debug)]
struct Boxed;

impl<In: Transport> Connector<In> for Boxed {
    type Out = Box<dyn Transport>;

    fn connect(
        &self,
        _: &ConnectionDetails,
        chained: Option<In>,
    ) -> Result<Option<Self::Out>, Error> {
        Ok(chained.map(|transport| Box::new(transport) as Box<dyn Transport>))
    }
}

/// Opens each connection along its route: to this computer straight, else through the
/// environment's proxy, else along the hops the system names for its origin, the next tried when
/// one cannot be reached.
#[derive(Debug)]
struct Routed {
    router: Arc<Router>,
    links: Links,
    configure: Configure,
    /// The agent's settings without the environment's proxy.
    direct: Config,
    /// `user_agent()` when the agent was made: a CONNECT to a proxy sends it too.
    user_agent: String,
}

impl Connector for Routed {
    type Out = Box<dyn Transport>;

    fn connect(
        &self,
        details: &ConnectionDetails,
        _: Option<()>,
    ) -> Result<Option<Self::Out>, Error> {
        let origin = Origin::of(details.uri);
        let hops: Arc<[Hop]> = match (&origin, details.config.proxy()) {
            (Some(origin), _) if origin.is_loopback() => DIRECT.clone(),
            (_, Some(proxy)) if proxy.is_no_proxy(details.uri) => DIRECT.clone(),
            (_, Some(proxy)) => Arc::from([Hop::Proxy(proxy.clone())]),
            (Some(origin), None) => self.router.route(origin, details.timeout)?,
            (None, None) => DIRECT.clone(),
        };
        let mut last = None;
        for hop in hops.iter() {
            match self.open(details, hop) {
                Ok(transport) => return Ok(Some(transport)),
                Err(Failure {
                    error,
                    at_hop: true,
                }) if unreachable(&error) => last = Some(error),
                Err(Failure { error, .. }) => return Err(error),
            }
        }
        Err(last.unwrap_or_else(|| {
            Error::Io(io::Error::other(
                "the system's proxy settings name no proxy this client can use",
            ))
        }))
    }
}

/// Why a hop failed. `at_hop`: on the way to it (resolving it, connecting to it, a SOCKS proxy's
/// handshake), where the next hop may fare better. Past it (a CONNECT proxy's answer, TLS through
/// the tunnel) the next would fare no better, and a proxy that cuts a tunnel is not routed around.
struct Failure {
    error: Error,
    at_hop: bool,
}

impl Routed {
    fn open(&self, details: &ConnectionDetails, hop: &Hop) -> Result<Box<dyn Transport>, Failure> {
        let to_hop = |error: Error| Failure {
            error,
            at_hop: true,
        };
        let past_hop = |error: Error| Failure {
            error,
            at_hop: false,
        };
        match hop {
            Hop::Direct => {
                // Left unresolved by `Resolve`, or for a proxy that resolves names itself.
                let addrs = if details.addrs.is_empty() {
                    DefaultResolver::default()
                        .resolve(details.uri, &self.direct, details.timeout)
                        .map_err(to_hop)?
                } else {
                    details.addrs.clone()
                };
                let straight = with(
                    details,
                    details.uri,
                    &self.direct,
                    addrs,
                    details.run_connector.clone(),
                );
                let transport = self.links.open(&straight).map_err(to_hop)?;
                self.links.secure(details, transport).map_err(past_hop)
            }
            Hop::Proxy(proxy)
                if !details.needs_tls()
                    && matches!(proxy.protocol(), ProxyProtocol::Http | ProxyProtocol::Https) =>
            {
                let addrs = DefaultResolver::default()
                    .resolve(proxy.uri(), &self.direct, details.timeout)
                    .map_err(to_hop)?;
                let to_proxy = with(
                    details,
                    proxy.uri(),
                    &self.direct,
                    addrs,
                    details.run_connector.clone(),
                );
                let transport = self.links.reach(&to_proxy).map_err(to_hop)?;
                Ok(Box::new(Forward::new(transport, details.uri, proxy)))
            }
            Hop::Proxy(proxy) => {
                let config = (self.configure)(Config::builder().user_agent(&self.user_agent))
                    .proxy(Some(proxy.clone()))
                    .build();
                // SOCKS4 and `socks5://` send the host's address.
                let addrs = if proxy.resolve_target() && details.addrs.is_empty() {
                    DefaultResolver::default()
                        .resolve(details.uri, &config, details.timeout)
                        .map_err(past_hop)?
                } else {
                    details.addrs.clone()
                };
                // ureq reaches a CONNECT proxy through this; its answer and the tunnel are past it.
                let reached = Arc::new(AtomicBool::new(false));
                let (links, flag) = (self.links.clone(), reached.clone());
                let to_proxy: Arc<RunConnector> = Arc::new(move |details: &ConnectionDetails| {
                    let transport = links.reach(details)?;
                    flag.store(true, Ordering::Relaxed);
                    Ok(transport)
                });
                let tunnel = self
                    .links
                    .open(&with(details, details.uri, &config, addrs, to_proxy))
                    .map_err(|error| Failure {
                        error,
                        at_hop: !reached.load(Ordering::Relaxed),
                    })?;
                self.links.secure(details, tunnel).map_err(past_hop)
            }
        }
    }
}

type RunConnector = dyn Fn(&ConnectionDetails) -> Result<Box<dyn Transport>, Error> + Send + Sync;

/// `details` for another URI, settings and addresses.
fn with<'a>(
    details: &ConnectionDetails<'a>,
    uri: &'a Uri,
    config: &'a Config,
    addrs: ResolvedSocketAddrs,
    run_connector: Arc<RunConnector>,
) -> ConnectionDetails<'a> {
    ConnectionDetails {
        uri,
        addrs,
        config,
        request_level: details.request_level,
        resolver: details.resolver,
        now: details.now,
        timeout: details.timeout,
        current_time: details.current_time.clone(),
        run_connector,
        register_shutdown: details.register_shutdown.clone(),
    }
}

/// Plain HTTP through an HTTP proxy, as proxies expect it: each request names its target in
/// absolute form (RFC 9112 §3.2.2) and carries the proxy's credentials. ureq would tunnel it
/// (CONNECT to port 80), which many proxies refuse (Squid's default allows CONNECT to 443 only).
struct Forward {
    inner: Box<dyn Transport>,
    /// `http://host[:port]`, put before each request's path.
    origin: String,
    /// The `Proxy-Authorization` line, for a proxy with credentials.
    authorization: Option<String>,
    /// The next output starts a request: a connection's first, and the first after ureq asks
    /// whether it is open, as it does each time it pools the connection and takes it again.
    starts: bool,
}

impl Forward {
    fn new(inner: Box<dyn Transport>, target: &Uri, proxy: &Proxy) -> Self {
        let host = target.host().unwrap_or_default();
        let origin = match target.port_u16() {
            Some(port) if port != 80 => format!("http://{host}:{port}"),
            _ => format!("http://{host}"),
        };
        let authorization = (proxy.username().is_some() || proxy.password().is_some()).then(|| {
            let credentials = format!(
                "{}:{}",
                proxy.username().unwrap_or_default(),
                proxy.password().unwrap_or_default()
            );
            format!(
                "Proxy-Authorization: Basic {}\r\n",
                base64::engine::general_purpose::STANDARD.encode(credentials)
            )
        });
        Self {
            inner,
            origin,
            authorization,
            starts: true,
        }
    }
}

impl fmt::Debug for Forward {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Forward")
            .field("origin", &self.origin)
            .field("inner", &self.inner)
            .finish_non_exhaustive()
    }
}

impl Transport for Forward {
    fn buffers(&mut self) -> &mut dyn Buffers {
        self.inner.buffers()
    }

    fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), Error> {
        if !std::mem::take(&mut self.starts) {
            return self.inner.transmit_output(amount, timeout);
        }
        let output = &self.inner.buffers().output()[..amount];
        // ureq writes a request's first line whole: `METHOD /path HTTP/1.1\r\n`.
        let line = output.windows(2).position(|pair| pair == b"\r\n");
        let path = output
            .iter()
            .position(|byte| *byte == b' ')
            .map(|at| at + 1);
        let (Some(line), Some(path)) = (line, path) else {
            return self.inner.transmit_output(amount, timeout);
        };
        if path >= line || output[path] != b'/' {
            return self.inner.transmit_output(amount, timeout);
        }
        let authorization = self.authorization.as_deref().unwrap_or_default();
        let head = [
            &output[..path],
            self.origin.as_bytes(),
            &output[path..line + 2],
            authorization.as_bytes(),
            &output[line + 2..],
        ]
        .concat();
        let room = self.inner.buffers().output().len();
        for part in head.chunks(room) {
            self.inner.buffers().output()[..part.len()].copy_from_slice(part);
            self.inner.transmit_output(part.len(), timeout)?;
        }
        Ok(())
    }

    fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, Error> {
        self.inner.await_input(timeout)
    }

    fn is_open(&mut self) -> bool {
        self.starts = true;
        self.inner.is_open()
    }
}

/// The hop could not be reached (as Chromium falls over to a PAC list's next entry): not a
/// refused tunnel or a TLS failure, which the next hop would not change.
fn unreachable(error: &Error) -> bool {
    use std::io::ErrorKind;
    match error {
        Error::HostNotFound | Error::ConnectionFailed => true,
        Error::Timeout(timeout) => {
            matches!(timeout, ureq::Timeout::Resolve | ureq::Timeout::Connect)
        }
        Error::Io(error) => matches!(
            error.kind(),
            ErrorKind::ConnectionRefused
                | ErrorKind::ConnectionReset
                | ErrorKind::ConnectionAborted
                | ErrorKind::TimedOut
                | ErrorKind::HostUnreachable
                | ErrorKind::NetworkUnreachable
                | ErrorKind::AddrNotAvailable
        ),
        _ => false,
    }
}

/// Resolves hosts for ureq's own proxy handling (the environment's proxy, as ureq asks). A host
/// the system routes is resolved by `Routed` only when its connection goes to it, or through a
/// proxy that wants its address (SOCKS4, `socks5://`): one that resolves names itself gets the
/// name, and a network that reaches the outside only through it need not resolve outside names.
#[derive(Debug)]
struct Resolve;

impl Resolver for Resolve {
    fn resolve(
        &self,
        uri: &Uri,
        config: &Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, Error> {
        if config.proxy().is_none() {
            return Ok(self.empty());
        }
        DefaultResolver::default().resolve(uri, config, timeout)
    }
}
