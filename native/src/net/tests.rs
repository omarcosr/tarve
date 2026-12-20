use super::*;
use rustls::pki_types::PrivatePkcs8KeyDer;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::OnceLock;
use std::sync::atomic::AtomicUsize;
use std::sync::mpsc;
use ureq::config::IpFamily;
use ureq::unversioned::transport::time;

/// A name no resolver knows (RFC 6761): a request for it arrives only through a proxy.
const HOST: &str = "tarve-proxy-test.invalid";
/// An address of no host (TEST-NET-1, RFC 5737), not this computer's: a request for it arrives
/// only through a proxy.
const NOWHERE: &str = "192.0.2.1";
/// The names the test servers' certificates are for.
const NAMES: [&str; 2] = ["localhost", HOST];

/// The test machine's environment names no proxy for these agents, and the test servers listen
/// on 127.0.0.1.
fn no_environment(config: ConfigBuilder<AgentScope>) -> ConfigBuilder<AgentScope> {
    config.proxy(None).ip_family(IpFamily::Ipv4Only)
}

fn router(lookup: impl Fn(&Origin) -> Answer + Send + Sync + 'static) -> Arc<Router> {
    Arc::new(Router::new(Box::new(lookup)))
}

/// A system that names `hops` for every origin.
fn naming(hops: Vec<Hop>) -> Arc<Router> {
    router(move |_| Ok(hops.clone()))
}

fn get(agent: &ureq::Agent, url: &str) -> Result<String, Error> {
    let mut response = agent.get(url).call()?;
    response.body_mut().read_to_string()
}

fn origin(url: &str) -> Origin {
    Origin::of(&url.parse().unwrap()).unwrap()
}

fn proxy_hop(uri: &str) -> Hop {
    Hop::Proxy(Proxy::new(uri).unwrap())
}

/// A connection's budget of 10 s.
fn budget() -> NextTimeout {
    NextTimeout {
        after: time::Duration::Exact(Duration::from_secs(10)),
        reason: ureq::Timeout::Connect,
        ..NextTimeout::default()
    }
}

/// A request's head, line by line.
fn head(reader: &mut impl BufRead) -> Vec<String> {
    let mut lines = Vec::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
            return lines;
        }
        lines.push(line.trim_end().to_string());
    }
}

const OK: &[u8] = b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nok";

/// Answers one request on `stream`: `ok`.
fn answer(stream: impl Read + Write) {
    let mut reader = BufReader::new(stream);
    if !head(&mut reader).is_empty() {
        let _ = reader.get_mut().write_all(OK);
        let _ = reader.get_mut().flush();
    }
}

/// Answers one request through TLS with `server`'s certificate.
fn secure_answer(server: &Arc<rustls::ServerConfig>, stream: impl Read + Write) {
    if let Ok(connection) = rustls::ServerConnection::new(server.clone()) {
        answer(rustls::StreamOwned::new(connection, stream));
    }
}

/// An HTTP server on this computer answering every request with `body`.
fn serve(body: &str) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let response = format!(
        "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let response = response.clone();
            std::thread::spawn(move || {
                head(&mut BufReader::new(&stream));
                let _ = (&stream).write_all(response.as_bytes());
            });
        }
    });
    address
}

/// A certificate authority made for this run, trusted by no real store.
struct TestCa {
    certificate: rcgen::Certificate,
    issuer: rcgen::Issuer<'static, rcgen::KeyPair>,
}

impl TestCa {
    fn new() -> Self {
        use rcgen::{BasicConstraints, CertificateParams, DnType, IsCa, KeyPair, KeyUsagePurpose};
        let key = KeyPair::generate().unwrap();
        let mut ca = CertificateParams::new(Vec::<String>::new()).unwrap();
        ca.distinguished_name
            .push(DnType::CommonName, "Tarve net test CA");
        ca.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        ca.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
        let certificate = ca.self_signed(&key).unwrap();
        Self {
            certificate,
            issuer: rcgen::Issuer::new(ca, key),
        }
    }

    /// TLS server settings with a certificate this authority signed for `names`.
    fn server(&self, names: &[&str]) -> Arc<rustls::ServerConfig> {
        use rcgen::{CertificateParams, ExtendedKeyUsagePurpose, KeyPair};
        let key = KeyPair::generate().unwrap();
        let mut leaf = CertificateParams::new(
            names
                .iter()
                .map(|name| name.to_string())
                .collect::<Vec<_>>(),
        )
        .unwrap();
        leaf.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        let leaf = leaf.signed_by(&key, &self.issuer).unwrap();
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        Arc::new(
            rustls::ServerConfig::builder_with_provider(provider)
                .with_protocol_versions(rustls::ALL_VERSIONS)
                .unwrap()
                .with_no_client_auth()
                .with_single_cert(
                    vec![leaf.der().clone()],
                    PrivatePkcs8KeyDer::from(key.serialize_der()).into(),
                )
                .unwrap(),
        )
    }

    /// A TLS server on this computer answering `ok` with a certificate for `names`: its port.
    fn serve(&self, names: &[&str]) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = self.server(names);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let server = server.clone();
                std::thread::spawn(move || secure_answer(&server, stream));
            }
        });
        port
    }

    /// TLS settings whose system store holds this authority (the bundled roots do not).
    fn client(&self) -> Arc<rustls::ClientConfig> {
        let root = self.certificate.der().clone();
        tls::config(Box::new(move |provider| {
            let mut roots = rustls::RootCertStore::empty();
            roots.add(root.clone()).ok()?;
            let verifier = rustls::client::WebPkiServerVerifier::builder_with_provider(
                Arc::new(roots),
                provider,
            )
            .build()
            .ok()?;
            Some(verifier as Arc<dyn rustls::client::danger::ServerCertVerifier>)
        }))
    }
}

type Heads = Arc<Mutex<Vec<Vec<String>>>>;

/// A proxy that answers `ok` for every host itself, keeping the heads of the requests it got: a
/// request in absolute form at once, on a connection it keeps; a tunnel's (CONNECT) one request
/// through TLS with `tunnel`'s certificate. With `secure`, clients reach it over TLS with that
/// certificate (an HTTPS proxy).
struct TestProxy {
    address: SocketAddr,
    heads: Heads,
    connections: Arc<AtomicUsize>,
    secure: bool,
}

impl TestProxy {
    fn new(tunnel: Option<Arc<rustls::ServerConfig>>, secure: bool) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let (heads, connections) = (Heads::default(), Arc::new(AtomicUsize::new(0)));
        let (seen, accepted) = (heads.clone(), connections.clone());
        std::thread::spawn(move || {
            for client in listener.incoming().flatten() {
                accepted.fetch_add(1, Ordering::SeqCst);
                let (seen, tunnel) = (seen.clone(), tunnel.clone());
                std::thread::spawn(move || match &tunnel {
                    Some(server) if secure => {
                        if let Ok(connection) = rustls::ServerConnection::new(server.clone()) {
                            let client = rustls::StreamOwned::new(connection, client);
                            proxy(client, tunnel.as_ref(), &seen);
                        }
                    }
                    _ => proxy(client, tunnel.as_ref(), &seen),
                });
            }
        });
        Self {
            address,
            heads,
            connections,
            secure,
        }
    }

    fn plain() -> Self {
        Self::new(None, false)
    }

    /// The proxy as a route's hop.
    fn hop(&self) -> Hop {
        if self.secure {
            proxy_hop(&format!("https://localhost:{}", self.address.port()))
        } else {
            proxy_hop(&format!("http://{}", self.address))
        }
    }

    fn heads(&self) -> Vec<Vec<String>> {
        self.heads.lock().unwrap().clone()
    }

    /// The request lines it got.
    fn requests(&self) -> Vec<String> {
        self.heads()
            .into_iter()
            .map(|head| head[0].clone())
            .collect()
    }
}

fn proxy(
    stream: impl Read + Write,
    tunnel: Option<&Arc<rustls::ServerConfig>>,
    seen: &Mutex<Vec<Vec<String>>>,
) {
    let mut reader = BufReader::new(stream);
    loop {
        let request = head(&mut reader);
        let Some(line) = request.first().cloned() else {
            return;
        };
        seen.lock().unwrap().push(request);
        if line.starts_with("CONNECT ") {
            let mut stream = reader.into_inner();
            let established = stream
                .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
                .and_then(|()| stream.flush());
            match (established, tunnel) {
                (Ok(()), Some(server)) => secure_answer(server, stream),
                (Ok(()), None) => answer(stream),
                (Err(_), _) => {}
            }
            return;
        }
        let answered = reader.get_mut().write_all(OK);
        if answered.and_then(|()| reader.get_mut().flush()).is_err() {
            return;
        }
    }
}

/// A SOCKS4, 4a and 5 proxy that answers `ok` for every host itself (for port 443 through TLS
/// with `tunnel`'s certificate), keeping what each handshake asked for: `version host:port`, and
/// a SOCKS5 client's ` user:password`.
struct TestSocks {
    address: SocketAddr,
    asked: Arc<Mutex<Vec<String>>>,
}

impl TestSocks {
    fn new(tunnel: Option<Arc<rustls::ServerConfig>>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let asked = Arc::new(Mutex::new(Vec::new()));
        let seen = asked.clone();
        std::thread::spawn(move || {
            for mut client in listener.incoming().flatten() {
                let (seen, tunnel) = (seen.clone(), tunnel.clone());
                std::thread::spawn(move || {
                    let Ok((request, port)) = socks(&mut client) else {
                        return;
                    };
                    seen.lock().unwrap().push(request);
                    match tunnel {
                        Some(server) if port == 443 => secure_answer(&server, client),
                        _ => answer(client),
                    }
                });
            }
        });
        Self { address, asked }
    }

    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

/// A SOCKS handshake: what it asked for, and the port.
fn socks(stream: &mut TcpStream) -> io::Result<(String, u16)> {
    let mut byte = [0; 1];
    stream.read_exact(&mut byte)?;
    match byte[0] {
        4 => {
            // The command, the port, the address, then the user and, for SOCKS4a (0.0.0.x), the
            // host's name, each up to a NUL.
            let mut request = [0; 7];
            stream.read_exact(&mut request)?;
            let port = u16::from_be_bytes([request[1], request[2]]);
            let ip = Ipv4Addr::new(request[3], request[4], request[5], request[6]);
            until_nul(stream)?;
            let host = if ip.octets()[..3] == [0, 0, 0] {
                until_nul(stream)?
            } else {
                ip.to_string()
            };
            stream.write_all(&[0, 90, 0, 0, 0, 0, 0, 0])?;
            Ok((format!("4 {host}:{port}"), port))
        }
        5 => {
            stream.read_exact(&mut byte)?;
            let mut methods = vec![0; usize::from(byte[0])];
            stream.read_exact(&mut methods)?;
            let credentials = if methods.contains(&2) {
                stream.write_all(&[5, 2])?;
                // RFC 1929: a version, then the user and the password, each after its length.
                stream.read_exact(&mut byte)?;
                let user = counted(stream)?;
                let password = counted(stream)?;
                stream.write_all(&[1, 0])?;
                format!(" {user}:{password}")
            } else {
                stream.write_all(&[5, 0])?;
                String::new()
            };
            // The version, the command, a reserved byte and the address's kind; the address and
            // the port follow.
            let mut request = [0; 4];
            stream.read_exact(&mut request)?;
            let host = match request[3] {
                1 => {
                    let mut ip = [0; 4];
                    stream.read_exact(&mut ip)?;
                    Ipv4Addr::from(ip).to_string()
                }
                3 => counted(stream)?,
                _ => {
                    let mut ip = [0; 16];
                    stream.read_exact(&mut ip)?;
                    Ipv6Addr::from(ip).to_string()
                }
            };
            let mut port = [0; 2];
            stream.read_exact(&mut port)?;
            let port = u16::from_be_bytes(port);
            stream.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0])?;
            Ok((format!("5 {host}:{port}{credentials}"), port))
        }
        version => Err(io::Error::other(format!("SOCKS version {version}"))),
    }
}

/// A string after its one-byte length.
fn counted(stream: &mut TcpStream) -> io::Result<String> {
    let mut len = [0; 1];
    stream.read_exact(&mut len)?;
    let mut text = vec![0; usize::from(len[0])];
    stream.read_exact(&mut text)?;
    Ok(String::from_utf8_lossy(&text).into_owned())
}

/// A string up to its NUL.
fn until_nul(stream: &mut TcpStream) -> io::Result<String> {
    let mut text = Vec::new();
    let mut byte = [0; 1];
    loop {
        stream.read_exact(&mut byte)?;
        if byte[0] == 0 {
            return Ok(String::from_utf8_lossy(&text).into_owned());
        }
        text.push(byte[0]);
    }
}

/// A configuration script sending each listed host the way it names, and the rest straight.
#[cfg(any(target_os = "windows", target_os = "linux"))]
fn script(routes: &[(&str, String)]) -> String {
    let branches: String = routes
        .iter()
        .map(|(host, way)| format!("  if (host == \"{host}\") return \"{way}\";\n"))
        .collect();
    format!("function FindProxyForURL(url, host) {{\n{branches}  return \"DIRECT\";\n}}\n")
}

#[test]
fn requests_go_the_way_the_system_names_for_their_origin_asked_once() {
    let proxy = TestProxy::plain();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let (log, hop) = (asked.clone(), proxy.hop());
    let agent = agent_with(
        no_environment,
        router(move |origin| {
            log.lock().unwrap().push(origin.url.clone());
            Ok(vec![hop.clone()])
        }),
        None,
    );
    for path in ["cover.png", "back.png"] {
        assert_eq!(get(&agent, &format!("http://{HOST}/{path}")).unwrap(), "ok");
    }
    assert_eq!(
        *asked.lock().unwrap(),
        [format!("http://{HOST}/")],
        "asked about the origin, once"
    );
    assert_eq!(
        proxy.requests(),
        [
            format!("GET http://{HOST}/cover.png HTTP/1.1"),
            format!("GET http://{HOST}/back.png HTTP/1.1")
        ],
        "forwarded in absolute form, not tunnelled"
    );
    assert_eq!(
        proxy.connections.load(Ordering::SeqCst),
        1,
        "the second on the connection kept"
    );
}

#[test]
fn an_origin_is_written_without_its_default_port() {
    assert_eq!(
        origin("https://Example.com:443/a").url,
        "https://example.com/"
    );
    assert_eq!(origin("http://example.com:80/").url, "http://example.com/");
    assert_eq!(
        origin("http://example.com:8080/a?b").url,
        "http://example.com:8080/"
    );
    assert_eq!(
        origin("https://[2001:db8::1]:8443/").url,
        "https://[2001:db8::1]:8443/"
    );
}

#[test]
fn the_environments_proxy_wins_over_the_systems() {
    static ENVIRONMENT: OnceLock<String> = OnceLock::new();
    let proxy = TestProxy::plain();
    ENVIRONMENT.get_or_init(|| format!("http://{}", proxy.address));
    let asked = Arc::new(AtomicUsize::new(0));
    let count = asked.clone();
    let agent = agent_with(
        |config| config.proxy(Proxy::new(ENVIRONMENT.get().unwrap()).ok()),
        router(move |_| {
            count.fetch_add(1, Ordering::SeqCst);
            Ok(vec![Hop::Direct])
        }),
        None,
    );
    assert_eq!(get(&agent, &format!("http://{HOST}/")).unwrap(), "ok");
    assert_eq!(asked.load(Ordering::SeqCst), 0, "the system was not asked");
    assert_eq!(proxy.requests(), [format!("GET http://{HOST}/ HTTP/1.1")]);
}

#[test]
fn a_proxy_that_cannot_be_reached_hands_over_to_the_next_one() {
    let closed = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let proxy = TestProxy::plain();
    let agent = agent_with(
        no_environment,
        naming(vec![proxy_hop(&format!("http://{closed}")), proxy.hop()]),
        None,
    );
    assert_eq!(get(&agent, &format!("http://{HOST}/")).unwrap(), "ok");
    assert_eq!(proxy.requests(), [format!("GET http://{HOST}/ HTTP/1.1")]);
}

#[test]
fn a_proxy_that_cuts_its_tunnel_is_not_routed_around() {
    let cutter = TcpListener::bind("127.0.0.1:0").unwrap();
    let cut = cutter.local_addr().unwrap();
    std::thread::spawn(move || {
        for client in cutter.incoming().flatten() {
            head(&mut BufReader::new(&client));
            let _ = (&client).write_all(b"HTTP/1.1 200 Connection established\r\n\r\n");
            // Closed with the TLS hello unread: a reset, as a proxy that blocks the host sends.
            let _ = client.peek(&mut [0; 1]);
        }
    });
    let next = TestProxy::plain();
    let agent = agent_with(
        no_environment,
        naming(vec![proxy_hop(&format!("http://{cut}")), next.hop()]),
        None,
    );
    let failed = get(&agent, &format!("https://{HOST}/")).unwrap_err();
    assert!(
        matches!(&failed, Error::Io(error) if matches!(error.kind(), io::ErrorKind::ConnectionReset | io::ErrorKind::ConnectionAborted)),
        "the tunnel was cut: {failed}"
    );
    assert!(next.requests().is_empty(), "{failed}");
}

#[test]
fn a_lookup_that_does_not_answer_holds_a_request_no_longer_than_its_budget() {
    let (release, held) = mpsc::channel::<()>();
    let held = Mutex::new(held);
    let agent = agent_with(
        |config| no_environment(config).timeout_connect(Some(Duration::from_millis(100))),
        router(move |_| {
            let _ = held.lock().unwrap().recv_timeout(Duration::from_secs(10));
            Ok(vec![Hop::Direct])
        }),
        None,
    );
    let failed = get(&agent, &format!("http://{HOST}/")).unwrap_err();
    drop(release);
    assert!(matches!(failed, Error::Timeout(_)), "{failed}");
}

#[test]
fn an_origin_is_asked_about_once_at_a_time() {
    let (release, held) = mpsc::channel::<()>();
    let asked = Arc::new(AtomicUsize::new(0));
    let (count, held) = (asked.clone(), Mutex::new(held));
    let router = router(move |_| {
        count.fetch_add(1, Ordering::SeqCst);
        let _ = held.lock().unwrap().recv_timeout(Duration::from_secs(10));
        Ok(vec![Hop::Direct])
    });
    let about = origin(&format!("http://{HOST}/"));
    let (Route::Asking(first), Route::Asking(second)) = (router.ask(&about), router.ask(&about))
    else {
        panic!("the system answered at once");
    };
    assert!(
        Arc::ptr_eq(&first, &second),
        "the second waits for the first's answer"
    );
    drop(release);
    assert_eq!(*second.wait(budget()).unwrap(), [Hop::Direct]);
    assert_eq!(asked.load(Ordering::SeqCst), 1);
}

#[test]
fn origins_are_asked_about_on_one_thread() {
    let threads = Arc::new(Mutex::new(Vec::new()));
    let seen = threads.clone();
    let router = router(move |_| {
        seen.lock().unwrap().push(std::thread::current().id());
        Ok(vec![Hop::Direct])
    });
    let questions: Vec<Arc<Question>> = ["http://a.test/", "http://b.test/", "http://c.test/"]
        .into_iter()
        .map(|url| match router.ask(&origin(url)) {
            Route::Asking(question) => question,
            Route::Known(..) => panic!("{url} answered before it was asked"),
        })
        .collect();
    for question in &questions {
        assert_eq!(*question.wait(budget()).unwrap(), [Hop::Direct]);
    }
    let threads = threads.lock().unwrap();
    assert_eq!(threads.len(), 3);
    assert!(
        threads.iter().all(|thread| *thread == threads[0]),
        "{threads:?}"
    );
    assert_ne!(threads[0], std::thread::current().id(), "not the asker's");
}

#[test]
fn a_lookup_that_fails_fails_its_requests_and_is_asked_again() {
    let asked = Arc::new(AtomicUsize::new(0));
    let count = asked.clone();
    let agent = agent_with(
        no_environment,
        router(move |_| {
            count.fetch_add(1, Ordering::SeqCst);
            Err("the portal failed".to_string())
        }),
        None,
    );
    for _ in 0..2 {
        let failed = get(&agent, &format!("http://{HOST}/")).unwrap_err();
        assert!(failed.to_string().contains("the portal failed"), "{failed}");
    }
    assert_eq!(asked.load(Ordering::SeqCst), 2, "a failure is not kept");
}

#[test]
fn this_computer_is_reached_without_a_proxy() {
    static ENVIRONMENT: OnceLock<String> = OnceLock::new();
    let target = serve("ok");
    let proxy = TestProxy::plain();
    ENVIRONMENT.get_or_init(|| format!("http://{}", proxy.address));
    let asked = Arc::new(AtomicUsize::new(0));
    let count = asked.clone();
    let system = router(move |_| {
        count.fetch_add(1, Ordering::SeqCst);
        Ok(vec![Hop::Direct])
    });
    let agent = agent_with(no_environment, system.clone(), None);
    assert_eq!(get(&agent, &format!("http://{target}/")).unwrap(), "ok");
    assert_eq!(asked.load(Ordering::SeqCst), 0, "the system was not asked");
    let agent = agent_with(
        |config| config.proxy(Proxy::new(ENVIRONMENT.get().unwrap()).ok()),
        system,
        None,
    );
    assert_eq!(get(&agent, &format!("http://{target}/")).unwrap(), "ok");
    assert!(
        proxy.requests().is_empty(),
        "nor the environment's proxy, without NO_PROXY"
    );
    for url in [
        "http://localhost:8080/",
        "http://covers.localhost/",
        "https://127.0.0.2/",
        "http://[::1]:3000/",
    ] {
        assert!(origin(url).is_loopback(), "{url}");
    }
    assert!(!origin("https://example.com/").is_loopback());
}

#[test]
fn requests_and_proxy_tunnels_name_the_app_then_the_runtime() {
    set_user_agent(Some("TestApp/1.0 (+https://example.com/contact)"));
    let expected = format!(
        "TestApp/1.0 (+https://example.com/contact) (tarve/{})",
        env!("CARGO_PKG_VERSION")
    );
    let ca = TestCa::new();
    let proxy = TestProxy::new(Some(ca.server(&NAMES)), false);
    let agent = agent_with(no_environment, naming(vec![proxy.hop()]), Some(ca.client()));
    assert_eq!(get(&agent, &format!("http://{HOST}/tile.png")).unwrap(), "ok");
    assert_eq!(get(&agent, &format!("https://{HOST}/tile.png")).unwrap(), "ok");
    // Straight to a server that answers for itself, with no proxy on the way.
    let origin = TestProxy::plain();
    let direct = agent_with(no_environment, naming(vec![Hop::Direct]), None);
    assert_eq!(get(&direct, &format!("http://{}/tile.png", origin.address)).unwrap(), "ok");
    // The request in absolute form, the tunnel's CONNECT, then the direct one.
    let heads = [proxy.heads(), origin.heads()].concat();
    assert_eq!(heads.len(), 3);
    for head in heads {
        let sent = head.iter().find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("user-agent").then(|| value.trim().to_string())
        });
        assert_eq!(sent.as_deref(), Some(expected.as_str()), "{head:?}");
    }
}

#[test]
fn https_goes_through_a_proxys_tunnel() {
    let ca = TestCa::new();
    let proxy = TestProxy::new(Some(ca.server(&NAMES)), false);
    let agent = agent_with(no_environment, naming(vec![proxy.hop()]), Some(ca.client()));
    assert_eq!(
        get(&agent, &format!("https://{HOST}/cover.png")).unwrap(),
        "ok"
    );
    assert_eq!(proxy.requests(), [format!("CONNECT {HOST}:443 HTTP/1.1")]);
}

#[test]
fn an_https_proxy_is_reached_over_tls() {
    let ca = TestCa::new();
    let proxy = TestProxy::new(Some(ca.server(&NAMES)), true);
    let agent = agent_with(no_environment, naming(vec![proxy.hop()]), Some(ca.client()));
    assert_eq!(get(&agent, &format!("http://{HOST}/a.png")).unwrap(), "ok");
    assert_eq!(get(&agent, &format!("https://{HOST}/b.png")).unwrap(), "ok");
    assert_eq!(
        proxy.requests(),
        [
            format!("GET http://{HOST}/a.png HTTP/1.1"),
            format!("CONNECT {HOST}:443 HTTP/1.1")
        ]
    );
}

#[test]
fn socks_proxies_carry_requests_by_address_or_by_name() {
    let ca = TestCa::new();
    let socks = TestSocks::new(Some(ca.server(&NAMES)));
    let through = |uri: String| {
        agent_with(
            no_environment,
            naming(vec![proxy_hop(&uri)]),
            Some(ca.client()),
        )
    };
    let socks4 = through(format!("socks4://{}", socks.address));
    assert_eq!(
        get(&socks4, &format!("http://{NOWHERE}/cover.png")).unwrap(),
        "ok"
    );
    let socks5 = through(format!("socks5h://{}", socks.address));
    assert_eq!(
        get(&socks5, &format!("https://{HOST}/cover.png")).unwrap(),
        "ok"
    );
    assert_eq!(
        socks.asked(),
        [format!("4 {NOWHERE}:80"), format!("5 {HOST}:443")]
    );
}

#[test]
fn a_proxys_credentials_reach_it_decoded() {
    let ca = TestCa::new();
    let proxy = TestProxy::new(Some(ca.server(&NAMES)), false);
    let socks = TestSocks::new(Some(ca.server(&NAMES)));
    let through = |uri: String| {
        agent_with(
            no_environment,
            naming(vec![proxy_hop(&uri)]),
            Some(ca.client()),
        )
    };
    // Percent-encoded, as GLib writes them in the portal's answers and environments hold them.
    let credentials = "us%40er:p%2Fss%3Aword";
    let agent = through(format!("http://{credentials}@{}", proxy.address));
    assert_eq!(get(&agent, &format!("http://{HOST}/a.png")).unwrap(), "ok");
    assert_eq!(get(&agent, &format!("https://{HOST}/b.png")).unwrap(), "ok");
    let expected = format!(
        "Proxy-Authorization: Basic {}",
        base64::engine::general_purpose::STANDARD.encode("us@er:p/ss:word")
    );
    let heads = proxy.heads();
    assert_eq!(heads.len(), 2, "{heads:?}");
    for head in heads {
        assert!(head.contains(&expected), "{head:?}");
    }
    let agent = through(format!("socks5h://{credentials}@{}", socks.address));
    assert_eq!(get(&agent, &format!("https://{HOST}/c.png")).unwrap(), "ok");
    assert_eq!(socks.asked(), [format!("5 {HOST}:443 us@er:p/ss:word")]);
}

fn tls_agent(tls: Arc<rustls::ClientConfig>) -> ureq::Agent {
    agent_with(no_environment, naming(vec![Hop::Direct]), Some(tls))
}

fn unknown_issuer(error: &Error) -> bool {
    error.to_string().contains("UnknownIssuer")
}

/// A certificate for another name, as rustls (`NotValidForName`, or its text with the names) and
/// the platform verifier report it.
#[cfg(any(target_os = "windows", target_os = "linux"))]
fn wrong_name(error: &Error) -> bool {
    let text = error.to_string();
    text.contains("NotValidForName") || text.contains("not valid for name")
}

#[test]
fn the_bundled_roots_alone_refuse_a_ca_they_do_not_know() {
    let ca = TestCa::new();
    let url = format!("https://localhost:{}/", ca.serve(&NAMES));
    let refused = get(&tls_agent(tls::config(Box::new(|_| None))), &url).unwrap_err();
    assert!(unknown_issuer(&refused), "{refused}");
}

/// CryptoAPI's chain engine decides: the user's and the machine's stores lack the test CA, and a
/// store of the test's own holding it (rustls-platform-verifier's extra roots: an exclusive root
/// store for a second chain engine, asked when the system's stores do not end the chain) trusts
/// it, for the names its certificate is for. The machine's stores are not changed.
#[cfg(target_os = "windows")]
#[test]
fn the_system_store_trusts_a_ca_the_bundled_roots_lack() {
    let ca = TestCa::new();
    let url = format!("https://localhost:{}/", ca.serve(&NAMES));
    let refused = get(&tls_agent(tls::config(Box::new(tls::system))), &url).unwrap_err();
    assert!(unknown_issuer(&refused), "{refused}");
    let root = ca.certificate.der().clone();
    let agent = tls_agent(tls::config(Box::new(move |provider| {
        rustls_platform_verifier::Verifier::new_with_extra_roots([root.clone()], provider)
            .ok()
            .map(|verifier| {
                Arc::new(verifier) as Arc<dyn rustls::client::danger::ServerCertVerifier>
            })
    })));
    assert_eq!(get(&agent, &url).unwrap(), "ok");
    let elsewhere = format!("https://localhost:{}/", ca.serve(&["elsewhere.invalid"]));
    let mismatch = get(&agent, &elsewhere).unwrap_err();
    assert!(wrong_name(&mismatch), "{mismatch}");
}

/// The system's CA bundle decides: this process reads the real one, which lacks the test CA; a
/// process whose `SSL_CERT_FILE` names a bundle holding it trusts it, through the agents' shared
/// settings, for the names its certificate is for.
#[cfg(target_os = "linux")]
#[test]
fn the_system_bundle_trusts_a_ca_the_bundled_roots_lack() {
    let ca = TestCa::new();
    let url = format!("https://localhost:{}/", ca.serve(&NAMES));
    let elsewhere = format!("https://localhost:{}/", ca.serve(&["elsewhere.invalid"]));
    let refused = get(&tls_agent(tls::config(Box::new(tls::system))), &url).unwrap_err();
    assert!(unknown_issuer(&refused), "{refused}");
    let bundle = std::env::temp_dir().join(format!("tarve-net-ca-{}.pem", std::process::id()));
    std::fs::write(&bundle, ca.certificate.pem()).unwrap();
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "net::tests::system_bundle_child",
            "--ignored",
            "--test-threads=1",
        ])
        .env("SSL_CERT_FILE", &bundle)
        .env_remove("SSL_CERT_DIR")
        .env("TARVE_NET_TEST_URL", &url)
        .env("TARVE_NET_TEST_ELSEWHERE", &elsewhere)
        .output()
        .unwrap();
    let _ = std::fs::remove_file(&bundle);
    let output = String::from_utf8_lossy(&child.stdout);
    assert!(
        child.status.success() && output.contains("1 passed"),
        "{output}{}",
        String::from_utf8_lossy(&child.stderr)
    );
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "run by the_system_bundle_trusts_a_ca_the_bundled_roots_lack, with SSL_CERT_FILE naming the test CA"]
fn system_bundle_child() {
    let child_of = "run by the_system_bundle_trusts_a_ca_the_bundled_roots_lack";
    let url = std::env::var("TARVE_NET_TEST_URL").expect(child_of);
    let elsewhere = std::env::var("TARVE_NET_TEST_ELSEWHERE").expect(child_of);
    let agent = tls_agent(tls::shared());
    assert_eq!(get(&agent, &url).unwrap(), "ok");
    let mismatch = get(&agent, &elsewhere).unwrap_err();
    assert!(wrong_name(&mismatch), "{mismatch}");
}

/// WinHTTP fetches and runs the script: `HOST` goes through the proxy it names, which resolves
/// the name no resolver here knows, and `NOWHERE` through its SOCKS proxy.
#[cfg(target_os = "windows")]
#[test]
fn a_configuration_script_sends_its_hosts_through_its_proxies() {
    use super::windows::{Settings, resolve};
    let proxy = TestProxy::plain();
    let socks = TestSocks::new(None);
    let script_server = serve(&script(&[
        (HOST, format!("PROXY {}", proxy.address)),
        (NOWHERE, format!("SOCKS {}", socks.address)),
    ]));
    let settings = Settings {
        script: Some(format!("http://{script_server}/proxy.pac")),
        ..Default::default()
    };
    assert_eq!(
        resolve(&settings, &origin("https://example.invalid/")).unwrap(),
        [Hop::Direct]
    );
    let agent = agent_with(
        no_environment,
        router(move |origin| resolve(&settings, origin)),
        None,
    );
    assert_eq!(
        get(&agent, &format!("http://{HOST}/cover.png")).unwrap(),
        "ok"
    );
    assert_eq!(
        get(&agent, &format!("http://{NOWHERE}/back.png")).unwrap(),
        "ok"
    );
    assert_eq!(
        proxy.requests(),
        [format!("GET http://{HOST}/cover.png HTTP/1.1")]
    );
    assert_eq!(
        socks.asked(),
        [format!("4 {NOWHERE}:80")],
        "a script's SOCKS is SOCKS4"
    );
}

/// Every entry of a script's answer, in order; one WinHTTP does not keep (`SOCKS5`) is left out,
/// not made `DIRECT`, so an answer of only those fails the request.
#[cfg(target_os = "windows")]
#[test]
fn a_configuration_scripts_answer_is_kept_whole_and_in_order() {
    use super::windows::{Settings, resolve};
    let script_server = serve(&script(&[
        ("socks.test", "SOCKS s:1080".into()),
        ("fallback.test", "PROXY a:1; DIRECT".into()),
        ("mixed.test", "PROXY a:1; SOCKS s:2; PROXY b:3".into()),
        ("secure.test", "HTTPS h:443".into()),
        ("unusable.test", "SOCKS5 s:1080".into()),
    ]));
    let settings = Settings {
        script: Some(format!("http://{script_server}/proxy.pac")),
        ..Default::default()
    };
    for (url, expected) in [
        ("http://socks.test/", vec![proxy_hop("socks4://s:1080")]),
        (
            "http://fallback.test/",
            vec![proxy_hop("http://a:1"), Hop::Direct],
        ),
        (
            "http://mixed.test/",
            vec![
                proxy_hop("http://a:1"),
                proxy_hop("socks4://s:2"),
                proxy_hop("http://b:3"),
            ],
        ),
        ("http://secure.test/", vec![proxy_hop("https://h:443")]),
        ("http://unusable.test/", vec![]),
        ("http://other.test/", vec![Hop::Direct]),
    ] {
        assert_eq!(resolve(&settings, &origin(url)).unwrap(), expected, "{url}");
    }
    let agent = agent_with(
        no_environment,
        router(move |origin| resolve(&settings, origin)),
        None,
    );
    let failed = get(&agent, "http://unusable.test/").unwrap_err();
    assert!(
        failed.to_string().contains("no proxy this client can use"),
        "{failed}"
    );
}

/// A script server that takes the connection and never answers: the lookup fails once its bound
/// passes (a failure is asked again) rather than holding its origin's route until WinHTTP answers.
#[cfg(target_os = "windows")]
#[test]
fn a_configuration_script_that_does_not_answer_fails_its_lookup() {
    use super::windows::script;
    // The system takes its connections; nothing reads them.
    let silent = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let url = format!("http://{}/proxy.pac", silent.local_addr().unwrap());
    let answer = script(
        false,
        Some(&url),
        &origin(&format!("http://{HOST}/")),
        Duration::from_millis(200),
    );
    assert!(answer.is_err(), "{answer:?}");
}

#[cfg(target_os = "windows")]
#[test]
fn the_manual_proxy_serves_its_schemes_except_its_exceptions() {
    use super::windows::{Settings, bypassed, proxies, resolve};
    assert_eq!(
        proxies("proxy:8080", "https"),
        [proxy_hop("http://proxy:8080")]
    );
    assert_eq!(
        proxies("http=a:1;https=b:2;socks=c:3", "https"),
        [proxy_hop("http://b:2")]
    );
    assert_eq!(
        proxies("ftp=f:21 socks=c:1080", "http"),
        [proxy_hop("socks4://c:1080")],
        "SOCKS serves a scheme left without a proxy"
    );
    assert!(proxies("ftp=f:21", "http").is_empty());
    assert_eq!(
        proxies("a:1; b:2;DIRECT", "http"),
        [
            proxy_hop("http://a:1"),
            proxy_hop("http://b:2"),
            Hop::Direct
        ]
    );
    assert_eq!(
        proxies("https=https://secure:443", "https"),
        [proxy_hop("https://secure:443")]
    );
    let exceptions = "<local>;*.corp.example;10.*;http://plain.example;*:8443";
    for (url, expected) in [
        ("https://intranet/", true),
        ("https://wiki.corp.example/", true),
        ("https://corp.example/", false),
        ("http://10.1.2.3/", true),
        ("http://plain.example/", true),
        ("https://plain.example/", false),
        ("https://example.com:8443/", true),
        ("https://example.com/", false),
        ("https://WIKI.Corp.Example/", true),
    ] {
        assert_eq!(bypassed(exceptions, &origin(url)), expected, "{url}");
    }
    let settings = Settings {
        proxy: Some("http=proxy:3128".to_string()),
        bypass: Some("<local>".to_string()),
        ..Default::default()
    };
    assert_eq!(
        resolve(&settings, &origin("http://example.com/")).unwrap(),
        [proxy_hop("http://proxy:3128")]
    );
    assert_eq!(
        resolve(&settings, &origin("http://intranet/")).unwrap(),
        [Hop::Direct]
    );
    assert_eq!(
        resolve(&settings, &origin("https://example.com/")).unwrap(),
        [Hop::Direct],
        "no proxy for https: straight to the host"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn the_portals_answers_become_hops() {
    use super::linux::hop;
    assert_eq!(hop("direct://"), Some(Hop::Direct));
    let proxy = |uri: &str| Some(proxy_hop(uri));
    assert_eq!(hop("http://proxy:3128"), proxy("http://proxy:3128"));
    assert_eq!(hop("https://proxy:443"), proxy("https://proxy:443"));
    assert_eq!(
        hop("socks://proxy:1080"),
        proxy("socks5h://proxy:1080"),
        "GLib sends SOCKS5 proxies the host's name"
    );
    assert_eq!(hop("socks5://proxy:1080"), proxy("socks5h://proxy:1080"));
    assert_eq!(hop("socks4://proxy:1080"), proxy("socks4://proxy:1080"));
    assert_eq!(hop("socks4a://proxy:1080"), proxy("socks4a://proxy:1080"));
    assert_eq!(hop("not a uri"), None);
    let Some(Hop::Proxy(with_credentials)) = hop("http://us%40er:p%2Fss@proxy:3128") else {
        panic!("a proxy with credentials");
    };
    assert_eq!(
        (with_credentials.username(), with_credentials.password()),
        (Some("us@er"), Some("p/ss")),
        "GLib's percent-encoding undone"
    );
}

/// A session bus without the portal (scripts/test-linux-proxy.sh, before it starts the stand-in):
/// connections go to the host, as on a desktop with no portal.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "needs a session bus without a proxy resolver portal: scripts/test-linux-proxy.sh"]
fn without_a_portal_requests_go_to_the_host() {
    assert_eq!(
        super::linux::lookup(&origin("https://example.invalid/")),
        Ok(vec![Hop::Direct])
    );
}

/// The desktop's proxy settings point to a configuration script; the portal's resolver runs it
/// (GLib's, as xdg-desktop-portal's ProxyResolver does: scripts/test-linux-proxy.sh). The
/// stand-in fails lookups for hosts under `fail.invalid`, as a portal whose resolver fails.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "needs a proxy resolver portal on a private session bus: scripts/test-linux-proxy.sh"]
fn the_desktop_settings_send_their_scripts_hosts_through_its_proxy() {
    let path =
        std::env::var_os("TARVE_PROXY_TEST_SCRIPT").expect("run by scripts/test-linux-proxy.sh");
    let proxy = TestProxy::plain();
    std::fs::write(path, script(&[(HOST, format!("PROXY {}", proxy.address))])).unwrap();
    assert_eq!(
        super::linux::lookup(&origin("https://example.invalid/")),
        Ok(vec![Hop::Direct])
    );
    let agent = agent_with(no_environment, router(super::linux::lookup), None);
    assert_eq!(
        get(&agent, &format!("http://{HOST}/cover.png")).unwrap(),
        "ok"
    );
    assert_eq!(
        proxy.requests(),
        [format!("GET http://{HOST}/cover.png HTTP/1.1")]
    );
    let failed = get(&agent, "http://lookup.fail.invalid/").unwrap_err();
    assert!(
        failed.to_string().contains("proxy resolver portal failed"),
        "{failed}"
    );
}
