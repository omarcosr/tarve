//! A WebSocket client (RFC 6455) for the Android JS app's `WebSocket`
//! (packages/core/android/websocket.ts, src/android/qjs/websocket.rs). A reader thread opens the
//! connection, takes the server's frames and reports every event in order; a writer thread sends
//! what the app queued, so neither blocks the JS loop. `wss:` runs over rustls with the webpki
//! roots, as `fetch` does. No extension is offered (permessage-deflate): frames are sent and read
//! as they are. A message longer than `MAX_MESSAGE` fails the connection (close code 1009), and
//! while the messages the app has not taken hold more than that, the reader stops reading, as
//! Node and Bun pause the socket.

use base64::Engine;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::Duration;

const GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
const CONTINUATION: u8 = 0;
const TEXT: u8 = 1;
const BINARY: u8 = 2;
const CLOSE: u8 = 8;
const PING: u8 = 9;
const PONG: u8 = 10;
/// How long a close the app started waits for the server's answer, as the `ws` package Node
/// apps use waits (its `closeTimeout`), before the socket is dropped (code 1006).
const CLOSE_TIMEOUT: Duration = Duration::from_secs(30);
/// The longest message taken, the `ws` package's default `maxPayload` (100 MiB).
pub(crate) const MAX_MESSAGE: usize = 100 * 1024 * 1024;
/// The most the server's handshake answer (status line and headers) may take: Node's default
/// `maxHeaderSize`.
const MAX_HANDSHAKE: usize = 16 * 1024;

/// How long a connection may grow and wait.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Limits {
    pub max_message: usize,
    pub close_timeout: Duration,
}

impl Limits {
    pub(crate) const DEFAULT: Limits = Limits {
        max_message: MAX_MESSAGE,
        close_timeout: CLOSE_TIMEOUT,
    };
}

/// Fills a buffer with cryptographically random bytes (the handshake key, the frame masks).
pub(crate) type Random = fn(&mut [u8]) -> io::Result<()>;

/// What the app's `WebSocket` hears, in order: `Open`, messages, then one `Closed` (after an
/// `Error` when the connection failed).
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Event {
    Open {
        protocol: String,
    },
    Text(String),
    Binary(Vec<u8>),
    Error(String),
    Closed {
        code: u16,
        reason: String,
        clean: bool,
    },
}

/// A `ws:`/`wss:` URL split for the handshake.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Target {
    secure: bool,
    host: String,
    port: u16,
    /// The path and query the request asks for.
    resource: String,
}

/// Parses `ws://host[:port]/path?query` (or `wss:`); the app already resolved it as a URL.
pub(crate) fn parse_url(url: &str) -> Result<Target, String> {
    let (secure, rest) = if let Some(rest) = url.strip_prefix("wss://") {
        (true, rest)
    } else if let Some(rest) = url.strip_prefix("ws://") {
        (false, rest)
    } else {
        return Err(format!("{url} is not a ws: or wss: URL"));
    };
    let rest = rest.split('#').next().unwrap_or_default();
    let split = rest.find(['/', '?']).unwrap_or(rest.len());
    let (authority, resource) = rest.split_at(split);
    let authority = authority.rsplit('@').next().unwrap_or_default();
    let (host, port) = if let Some(bracketed) = authority.strip_prefix('[') {
        let (host, after) = bracketed
            .split_once(']')
            .ok_or_else(|| format!("{url}: unterminated IPv6 address"))?;
        (host, after.strip_prefix(':'))
    } else {
        match authority.rsplit_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority, None),
        }
    };
    if host.is_empty() {
        return Err(format!("{url} has no host"));
    }
    let port = match port.filter(|port| !port.is_empty()) {
        Some(port) => port
            .parse()
            .map_err(|_| format!("{url}: invalid port {port}"))?,
        None if secure => 443,
        None => 80,
    };
    let resource = match resource {
        "" => "/".to_string(),
        query if query.starts_with('?') => format!("/{query}"),
        path => path.to_string(),
    };
    Ok(Target {
        secure,
        host: host.to_string(),
        port,
        resource,
    })
}

/// The `Sec-WebSocket-Accept` a server answers to `key`.
pub(crate) fn accept_key(key: &str) -> String {
    use sha1::Digest;
    let digest = sha1::Sha1::digest(format!("{key}{GUID}").as_bytes());
    base64::engine::general_purpose::STANDARD.encode(digest)
}

/// One frame as a client sends it: final, masked with `mask`.
pub(crate) fn encode_frame(opcode: u8, payload: &[u8], mask: [u8; 4]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(payload.len() + 14);
    frame.push(0x80 | opcode);
    match payload.len() {
        length @ 0..=125 => frame.push(0x80 | length as u8),
        length @ 126..=0xffff => {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&(length as u16).to_be_bytes());
        }
        length => {
            frame.push(0x80 | 127);
            frame.extend_from_slice(&(length as u64).to_be_bytes());
        }
    }
    frame.extend_from_slice(&mask);
    frame.extend(
        payload
            .iter()
            .enumerate()
            .map(|(index, byte)| byte ^ mask[index % 4]),
    );
    frame
}

/// A close frame's payload: the code, then the reason (none for "no status").
pub(crate) fn close_payload(code: Option<u16>, reason: &str) -> Vec<u8> {
    let Some(code) = code else {
        return Vec::new();
    };
    let mut payload = code.to_be_bytes().to_vec();
    payload.extend_from_slice(reason.as_bytes());
    payload
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Frame {
    fin: bool,
    opcode: u8,
    payload: Vec<u8>,
}

/// What fails an open connection, with the close code its close frame carries (RFC 6455 7.4.1).
#[derive(Debug)]
struct Failure {
    code: u16,
    message: String,
}

impl std::fmt::Display for Failure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for Failure {}

fn failure(code: u16, message: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        Failure {
            code,
            message: message.to_string(),
        },
    )
}

fn protocol_error(message: &str) -> io::Error {
    failure(1002, message)
}

/// The close code an error fails the connection with; None for one the network caused.
pub(crate) fn failure_code(error: &io::Error) -> Option<u16> {
    error
        .get_ref()?
        .downcast_ref::<Failure>()
        .map(|failure| failure.code)
}

/// The close codes a server may send (`ws`'s `isValidStatusCode`): never 1004-1006 or 1015.
pub(crate) fn valid_close_code(code: u16) -> bool {
    matches!(code, 1000..=1003 | 1007..=1014 | 3000..=4999)
}

/// Refuses headers the request cannot carry as Node's `http` does (a name that is not a token, a
/// value with a control character or beyond Latin-1) and the `Sec-WebSocket-*` ones the
/// handshake sets.
pub(crate) fn check_headers(headers: &[(String, String)]) -> Result<(), String> {
    for (name, value) in headers {
        let token = !name.is_empty()
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte));
        if !token {
            return Err(format!(
                "Header name must be a valid HTTP token [\"{name}\"]"
            ));
        }
        if value
            .chars()
            .any(|c| !(c == '\t' || (' '..='~').contains(&c) || ('\u{80}'..='\u{ff}').contains(&c)))
        {
            return Err(format!("Invalid character in header content [\"{name}\"]"));
        }
        if name.to_ascii_lowercase().starts_with("sec-websocket-") {
            return Err(format!(
                "The {name} header is set by the WebSocket handshake"
            ));
        }
    }
    Ok(())
}

/// Reads one server frame, refusing a data frame longer than `max` before reading it (control
/// frames hold at most 125 bytes). Servers never mask, and no extension gave the reserved bits
/// a meaning.
pub(crate) fn read_frame(reader: &mut impl Read, max: usize) -> io::Result<Frame> {
    let mut head = [0_u8; 2];
    reader.read_exact(&mut head)?;
    if head[0] & 0x70 != 0 {
        return Err(protocol_error("a frame set reserved bits"));
    }
    if head[1] & 0x80 != 0 {
        return Err(protocol_error("the server masked a frame"));
    }
    let fin = head[0] & 0x80 != 0;
    let opcode = head[0] & 0x0f;
    let length = match head[1] & 0x7f {
        126 => {
            let mut bytes = [0_u8; 2];
            reader.read_exact(&mut bytes)?;
            u64::from(u16::from_be_bytes(bytes))
        }
        127 => {
            let mut bytes = [0_u8; 8];
            reader.read_exact(&mut bytes)?;
            u64::from_be_bytes(bytes)
        }
        length => u64::from(length),
    };
    if opcode >= CLOSE && (!fin || length > 125) {
        return Err(protocol_error("a control frame was fragmented or too long"));
    }
    if opcode < CLOSE && length > max as u64 {
        return Err(failure(1009, "Max payload size exceeded"));
    }
    let length = length as usize;
    let mut payload = Vec::new();
    reader.take(length as u64).read_to_end(&mut payload)?;
    if payload.len() != length {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(Frame {
        fin,
        opcode,
        payload,
    })
}

/// The open connection's handle: what the app sends and closes through.
pub(crate) struct Socket {
    shared: Arc<Shared>,
}

/// An encoded frame and the payload bytes it counts in `buffered`.
type Outgoing = (Vec<u8>, u64);

/// The close deadline of a connection.
enum Deadline {
    Unset,
    /// Dropping the sender ends the deadline's wait.
    Armed {
        _cancel: mpsc::Sender<()>,
    },
    /// The connection ended: no deadline starts.
    Over,
}

struct Shared {
    /// Frames for the writer thread; None until the connection opened and after it ended.
    outgoing: Mutex<Option<mpsc::Sender<Outgoing>>>,
    /// Message bytes queued and not yet written (`bufferedAmount`).
    buffered: AtomicU64,
    /// A close frame went out (the app's or the answer to the server's).
    closing: AtomicBool,
    /// The app closed before the connection opened.
    aborted: AtomicBool,
    /// The TCP connection, to shut down from any thread.
    tcp: Mutex<Option<TcpStream>>,
    deadline: Mutex<Deadline>,
    reported: Mutex<Reported>,
    /// Wakes the reader waiting for the app to take messages.
    room: Condvar,
    /// Why the connection failed: reported with its `Closed`, whichever thread ends it.
    failure: Mutex<Option<String>>,
    random: Random,
    limits: Limits,
    on_event: Box<dyn Fn(Event) + Send + Sync>,
}

#[derive(Default)]
struct Reported {
    /// `Closed` was reported: nothing is reported after it.
    closed: bool,
    /// What the messages reported and not yet delivered (`Socket::delivered`) hold.
    backlog: usize,
}

/// The memory a reported message of `length` bytes holds until the app takes it.
fn held(length: usize) -> usize {
    length + std::mem::size_of::<Event>()
}

impl Shared {
    fn new(
        random: Random,
        limits: Limits,
        on_event: impl Fn(Event) + Send + Sync + 'static,
    ) -> Arc<Shared> {
        Arc::new(Shared {
            outgoing: Mutex::new(None),
            buffered: AtomicU64::new(0),
            closing: AtomicBool::new(false),
            aborted: AtomicBool::new(false),
            tcp: Mutex::new(None),
            deadline: Mutex::new(Deadline::Unset),
            reported: Mutex::new(Reported::default()),
            room: Condvar::new(),
            failure: Mutex::new(None),
            random,
            limits,
            on_event: Box::new(on_event),
        })
    }

    /// Reports `Open` or a message, unless the connection already reported `Closed`.
    #[expect(
        clippy::significant_drop_tightening,
        reason = "held through the report: events from two threads reach the app in order, none after Closed"
    )]
    fn emit(&self, event: Event) {
        let mut reported = self.reported.lock().unwrap_or_else(|p| p.into_inner());
        if reported.closed {
            return;
        }
        reported.backlog += match &event {
            Event::Text(text) => held(text.len()),
            Event::Binary(bytes) => held(bytes.len()),
            _ => 0,
        };
        (self.on_event)(event);
    }

    /// Reports the end of the connection, once: `Error` first when it failed, then `closed`.
    #[expect(
        clippy::significant_drop_tightening,
        reason = "held through the report: events from two threads reach the app in order, none after Closed"
    )]
    fn finish(&self, failure: Option<String>, closed: Event) {
        let mut reported = self.reported.lock().unwrap_or_else(|p| p.into_inner());
        if reported.closed {
            return;
        }
        reported.closed = true;
        self.room.notify_one();
        if let Some(message) = failure {
            (self.on_event)(Event::Error(message));
        }
        (self.on_event)(closed);
    }

    /// Reports a failed connection: `Error`, then `Closed` with 1006.
    fn fail(&self, message: String) {
        self.finish(
            Some(message),
            Event::Closed {
                code: 1006,
                reason: String::new(),
                clean: false,
            },
        );
    }

    /// Waits while the messages the app has not taken hold more than the longest message may.
    fn wait_for_room(&self) {
        let reported = self.reported.lock().unwrap_or_else(|p| p.into_inner());
        let max = self.limits.max_message;
        drop(
            self.room
                .wait_while(reported, |reported| {
                    reported.backlog > max && !reported.closed
                })
                .unwrap_or_else(|p| p.into_inner()),
        );
    }

    /// Queues a frame; only text and binary payloads count in `bufferedAmount`, as WHATWG says.
    /// A mask the random source cannot draw fails the connection.
    fn queue(&self, opcode: u8, payload: &[u8]) -> bool {
        let mut mask = [0_u8; 4];
        if let Err(error) = (self.random)(&mut mask) {
            self.closing.store(true, Ordering::Release);
            // Reported before the shutdown, whose end of stream the reader would report first.
            self.fail(format!("WebSocket could not draw a frame mask: {error}"));
            self.shutdown();
            return false;
        }
        let frame = encode_frame(opcode, payload, mask);
        let length = if matches!(opcode, TEXT | BINARY) {
            payload.len() as u64
        } else {
            0
        };
        let sender = self
            .outgoing
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        let Some(sender) = sender else {
            return false;
        };
        self.buffered.fetch_add(length, Ordering::AcqRel);
        if sender.send((frame, length)).is_err() {
            self.buffered.fetch_sub(length, Ordering::AcqRel);
            return false;
        }
        true
    }

    fn shutdown(&self) {
        let tcp = self.tcp.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(tcp) = tcp.as_ref() {
            let _ = tcp.shutdown(Shutdown::Both);
        }
    }

    /// Queues a close frame and starts the close deadline: a peer that has not ended the
    /// connection by then is cut off (`Closed` with 1006). A read blocked on the socket does not
    /// see a timeout set after it began, so the deadline runs on its own thread.
    fn start_closing(self: &Arc<Self>, code: Option<u16>, reason: &str) {
        if !self.queue(CLOSE, &close_payload(code, reason)) {
            return;
        }
        let mut deadline = self.deadline.lock().unwrap_or_else(|p| p.into_inner());
        if !matches!(*deadline, Deadline::Unset) {
            return;
        }
        let (cancel, cancelled) = mpsc::channel::<()>();
        let shared = self.clone();
        let waiting = std::thread::Builder::new()
            .name("tarve-websocket-close".into())
            .spawn(move || {
                if cancelled.recv_timeout(shared.limits.close_timeout)
                    == Err(mpsc::RecvTimeoutError::Timeout)
                {
                    shared.shutdown();
                    let failure = shared
                        .failure
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .take();
                    shared.finish(
                        failure,
                        Event::Closed {
                            code: 1006,
                            reason: String::new(),
                            clean: false,
                        },
                    );
                }
            });
        match waiting {
            Ok(_) => *deadline = Deadline::Armed { _cancel: cancel },
            Err(_) => {
                drop(deadline);
                self.shutdown();
            }
        }
    }

    /// The connection ended: a running close deadline stops waiting.
    fn end_deadline(&self) {
        *self.deadline.lock().unwrap_or_else(|p| p.into_inner()) = Deadline::Over;
    }
}

impl Socket {
    /// Queues a text or binary message; false once the connection is not open.
    pub(crate) fn send(&self, text: bool, payload: &[u8]) -> bool {
        !self.shared.closing.load(Ordering::Acquire)
            && self.shared.queue(if text { TEXT } else { BINARY }, payload)
    }

    /// Starts the closing handshake of an open connection (`code` None: no status).
    pub(crate) fn close(&self, code: Option<u16>, reason: &str) {
        if !self.shared.closing.swap(true, Ordering::AcqRel) {
            self.shared.start_closing(code, reason);
        }
    }

    /// Fails a connection the app closed while it was still opening, at once (`Error`, then
    /// `Closed` with 1006); its thread ends when the connect or handshake under way returns.
    pub(crate) fn abort(&self) {
        self.shared.closing.store(true, Ordering::Release);
        self.shared.aborted.store(true, Ordering::Release);
        // Reported before the shutdown, whose end of stream the handshake would report first.
        self.shared
            .fail("WebSocket was closed before the connection was established".into());
        self.shared.shutdown();
    }

    /// Message bytes queued and not yet handed to the network.
    pub(crate) fn buffered(&self) -> u64 {
        self.shared.buffered.load(Ordering::Acquire)
    }

    /// The app took a reported message of `length` bytes (a text's in UTF-8): a reader waiting
    /// for room goes on once the rest fits.
    pub(crate) fn delivered(&self, length: usize) {
        let mut reported = self
            .shared
            .reported
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        reported.backlog -= held(length);
        drop(reported);
        self.shared.room.notify_one();
    }
}

/// Opens a connection on its own thread; `on_event` hears everything from there, ending with
/// `Closed`. `random` fills the handshake key and the frame masks.
pub(crate) fn connect(
    url: &str,
    protocols: Vec<String>,
    headers: Vec<(String, String)>,
    random: Random,
    limits: Limits,
    on_event: impl Fn(Event) + Send + Sync + 'static,
) -> Result<Socket, String> {
    let target = parse_url(url)?;
    check_headers(&headers)?;
    let shared = Shared::new(random, limits, on_event);
    let reader = shared.clone();
    std::thread::Builder::new()
        .name("tarve-websocket".into())
        .spawn(move || {
            let outcome = run(&target, &protocols, &headers, &reader);
            reader.shutdown();
            reader.end_deadline();
            match outcome {
                Ok(closed) => reader.finish(None, closed),
                Err(error) => reader.fail(error.to_string()),
            }
        })
        .map_err(|error| error.to_string())?;
    Ok(Socket { shared })
}

type Reader = BufReader<Box<dyn Read + Send>>;
type Writer = Box<dyn Write + Send>;

/// Connects, shakes hands and reads until the connection ends: Ok with its `Closed` when it
/// ended without failing, Err when it failed.
fn run(
    target: &Target,
    protocols: &[String],
    headers: &[(String, String)],
    shared: &Arc<Shared>,
) -> io::Result<Event> {
    let tcp = TcpStream::connect((target.host.as_str(), target.port))?;
    *shared.tcp.lock().unwrap_or_else(|p| p.into_inner()) = Some(tcp.try_clone()?);
    if shared.aborted.load(Ordering::Acquire) {
        return Err(io::ErrorKind::ConnectionAborted.into());
    }
    let _ = tcp.set_nodelay(true);
    let (reader, mut writer) = streams(target, tcp)?;
    let mut reader = BufReader::new(reader);
    let protocol = handshake(target, protocols, headers, shared, &mut reader, &mut writer)?;
    if shared.aborted.load(Ordering::Acquire) {
        return Err(io::ErrorKind::ConnectionAborted.into());
    }
    let (sender, frames) = mpsc::channel::<Outgoing>();
    *shared.outgoing.lock().unwrap_or_else(|p| p.into_inner()) = Some(sender);
    let written = shared.clone();
    let writing = std::thread::Builder::new()
        .name("tarve-websocket-writer".into())
        .spawn(move || {
            for (frame, length) in frames {
                let sent = writer.write_all(&frame).and_then(|()| writer.flush());
                written.buffered.fetch_sub(length, Ordering::AcqRel);
                if sent.is_err() {
                    written.shutdown();
                    return;
                }
            }
        })?;
    shared.emit(Event::Open { protocol });
    let outcome = read_messages(&mut reader, shared);
    if let Err(error) = &outcome {
        *shared.failure.lock().unwrap_or_else(|p| p.into_inner()) = Some(error.to_string());
    }
    // An open connection that fails says why in a close frame first (RFC 6455 7.1.7).
    let mut answered = matches!(outcome, Ok(Event::Closed { clean: true, .. }));
    if let Err(error) = &outcome
        && let Some(code) = failure_code(error)
        && !shared.closing.swap(true, Ordering::AcqRel)
    {
        shared.start_closing(Some(code), "");
        answered = true;
    }
    // A close frame queued goes out before the socket is shut down (the close deadline cuts a
    // writer the peer stalls); a writer stuck on a connection that failed ends once it is.
    shared
        .outgoing
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .take();
    if !answered {
        shared.shutdown();
    }
    let _ = writing.join();
    outcome
}

/// The byte streams of the connection: the TCP socket's, or TLS over it.
fn streams(target: &Target, tcp: TcpStream) -> io::Result<(Box<dyn Read + Send>, Writer)> {
    if !target.secure {
        return Ok((Box::new(tcp.try_clone()?), Box::new(tcp)));
    }
    tls::streams(&target.host, tcp)
}

fn handshake(
    target: &Target,
    protocols: &[String],
    headers: &[(String, String)],
    shared: &Shared,
    reader: &mut Reader,
    writer: &mut Writer,
) -> io::Result<String> {
    let mut nonce = [0_u8; 16];
    (shared.random)(&mut nonce).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("WebSocket could not draw a handshake key: {error}"),
        )
    })?;
    let key = base64::engine::general_purpose::STANDARD.encode(nonce);
    let default_port = if target.secure { 443 } else { 80 };
    let host = if target.host.contains(':') {
        format!("[{}]", target.host)
    } else {
        target.host.clone()
    };
    let host = if target.port == default_port {
        host
    } else {
        format!("{host}:{}", target.port)
    };
    let mut request = format!("GET {} HTTP/1.1\r\n", target.resource);
    // The app's Host replaces the URL's, as Node's `http` takes it.
    if !headers
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("host"))
    {
        request.push_str(&format!("Host: {host}\r\n"));
    }
    request.push_str(&format!(
        "Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n"
    ));
    if !protocols.is_empty() {
        request.push_str(&format!(
            "Sec-WebSocket-Protocol: {}\r\n",
            protocols.join(", ")
        ));
    }
    let mut request = request.into_bytes();
    // The handshake's Connection and Upgrade replace the app's, as `ws` does; values go out in
    // Latin-1, a byte a character, as Node's `http` writes them (`check_headers` let none past).
    for (name, value) in headers {
        if name.eq_ignore_ascii_case("connection") || name.eq_ignore_ascii_case("upgrade") {
            continue;
        }
        request.extend_from_slice(name.as_bytes());
        request.extend_from_slice(b": ");
        request.extend(value.chars().map(|c| c as u8));
        request.extend_from_slice(b"\r\n");
    }
    request.extend_from_slice(b"\r\n");
    writer.write_all(&request)?;
    writer.flush()?;

    let mut budget = MAX_HANDSHAKE;
    let status = read_line(reader, &mut budget)?;
    let code = status.split_whitespace().nth(1).unwrap_or_default();
    if code != "101" {
        return Err(protocol_error(&format!(
            "Expected 101 status code, got {}",
            if code.is_empty() { "no response" } else { code }
        )));
    }
    let mut response = Vec::new();
    loop {
        let line = read_line(reader, &mut budget)?;
        if line.is_empty() {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            response.push((name.trim().to_ascii_lowercase(), value.trim().to_string()));
        }
    }
    check_response(&response, &key, protocols).map_err(|message| protocol_error(&message))
}

/// One line of the server's handshake answer (with its line break; "" at the end of the
/// stream), taken out of what is left of `budget`.
fn read_line(reader: &mut Reader, budget: &mut usize) -> io::Result<String> {
    let mut line = Vec::new();
    let count = reader
        .by_ref()
        .take(*budget as u64 + 1)
        .read_until(b'\n', &mut line)?;
    if count > *budget {
        return Err(protocol_error(&format!(
            "the server's handshake answer is longer than {MAX_HANDSHAKE} bytes"
        )));
    }
    *budget -= count;
    String::from_utf8(line)
        .map_err(|_| protocol_error("the server's handshake answer is not UTF-8"))
}

/// Checks the server's 101 headers; Ok with the subprotocol it chose ("" for none).
pub(crate) fn check_response(
    headers: &[(String, String)],
    key: &str,
    protocols: &[String],
) -> Result<String, String> {
    let header = |name: &str| {
        headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    };
    if !header("upgrade").is_some_and(|value| value.eq_ignore_ascii_case("websocket")) {
        return Err("the server did not upgrade to websocket".into());
    }
    if !header("connection").is_some_and(|value| {
        value
            .split(',')
            .any(|token| token.trim().eq_ignore_ascii_case("upgrade"))
    }) {
        return Err("the server's Connection header has no upgrade".into());
    }
    if header("sec-websocket-accept") != Some(accept_key(key).as_str()) {
        return Err("the server's Sec-WebSocket-Accept does not match the key".into());
    }
    if header("sec-websocket-extensions").is_some_and(|value| !value.is_empty()) {
        return Err("the server chose an extension that was not offered".into());
    }
    let protocol = header("sec-websocket-protocol").unwrap_or_default();
    if !protocol.is_empty() && !protocols.iter().any(|offered| offered == protocol) {
        return Err(format!(
            "the server chose the subprotocol {protocol}, which was not offered"
        ));
    }
    Ok(protocol.to_string())
}

/// Reads messages until a close frame (Ok with the clean `Closed`), the end of the stream (Ok
/// with code 1006) or a protocol error (Err).
fn read_messages(reader: &mut Reader, shared: &Arc<Shared>) -> io::Result<Event> {
    let max = shared.limits.max_message;
    let mut message: Option<(u8, Vec<u8>)> = None;
    loop {
        shared.wait_for_room();
        // A fragment that would take the message past the limit is refused before it is read.
        let taken = message.as_ref().map_or(0, |(_, payload)| payload.len());
        let frame = match read_frame(reader, max - taken) {
            Ok(frame) => frame,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::UnexpectedEof
                        | io::ErrorKind::ConnectionReset
                        | io::ErrorKind::ConnectionAborted
                        | io::ErrorKind::WouldBlock
                        | io::ErrorKind::TimedOut
                ) =>
            {
                return Ok(Event::Closed {
                    code: 1006,
                    reason: String::new(),
                    clean: false,
                });
            }
            Err(error) => return Err(error),
        };
        match frame.opcode {
            PING => {
                shared.queue(PONG, &frame.payload);
            }
            PONG => {}
            CLOSE => {
                let (code, reason) = match frame.payload.as_slice() {
                    [] => (1005, String::new()),
                    [_] => return Err(protocol_error("a close frame had a one-byte payload")),
                    [high, low, reason @ ..] => (
                        u16::from_be_bytes([*high, *low]),
                        String::from_utf8(reason.to_vec())
                            .map_err(|_| failure(1007, "a close reason was not UTF-8"))?,
                    ),
                };
                if code != 1005 && !valid_close_code(code) {
                    return Err(protocol_error(&format!("invalid status code {code}")));
                }
                if !shared.closing.swap(true, Ordering::AcqRel) {
                    shared.start_closing((code != 1005).then_some(code), "");
                }
                return Ok(Event::Closed {
                    code,
                    reason,
                    clean: true,
                });
            }
            TEXT | BINARY if message.is_some() => {
                return Err(protocol_error(
                    "a new message began inside a fragmented one",
                ));
            }
            TEXT | BINARY => message = Some((frame.opcode, frame.payload)),
            CONTINUATION => match &mut message {
                Some((_, payload)) => payload.extend_from_slice(&frame.payload),
                None => return Err(protocol_error("a continuation frame began no message")),
            },
            _ => return Err(protocol_error("unknown frame opcode")),
        }
        if frame.fin
            && matches!(frame.opcode, TEXT | BINARY | CONTINUATION)
            && let Some((opcode, payload)) = message.take()
        {
            shared.emit(if opcode == TEXT {
                Event::Text(
                    String::from_utf8(payload)
                        .map_err(|_| failure(1007, "a text message was not UTF-8"))?,
                )
            } else {
                Event::Binary(payload)
            });
        }
    }
}

#[cfg(feature = "net")]
mod tls {
    use super::Writer;
    use std::io::{self, Read, Write};
    use std::net::TcpStream;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex, MutexGuard, OnceLock, TryLockError};

    /// One TLS state between the reader and the writer thread. Its lock is never held while the
    /// socket blocks: a write the peer stalls must not stop the reader.
    struct Tls {
        connection: Mutex<rustls::ClientConnection>,
        /// The socket records go out on, held while writing them so they leave in order.
        out: Mutex<TcpStream>,
        /// The reader left records for the writer, which held `out`.
        pending: AtomicBool,
    }

    impl Tls {
        fn connection(&self) -> MutexGuard<'_, rustls::ClientConnection> {
            self.connection.lock().unwrap_or_else(|p| p.into_inner())
        }

        /// Writes the records the connection has ready (taken under `out`, so in order).
        fn send_records(&self, out: &mut TcpStream) -> io::Result<()> {
            loop {
                let mut records = Vec::new();
                let mut connection = self.connection();
                while connection.wants_write() {
                    connection.write_tls(&mut records)?;
                }
                drop(connection);
                if records.is_empty() {
                    return Ok(());
                }
                out.write_all(&records)?;
            }
        }
    }

    fn config() -> Arc<rustls::ClientConfig> {
        static CONFIG: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();
        CONFIG
            .get_or_init(|| {
                let roots = rustls::RootCertStore::from_iter(
                    webpki_roots::TLS_SERVER_ROOTS.iter().cloned(),
                );
                Arc::new(
                    rustls::ClientConfig::builder_with_provider(Arc::new(
                        rustls::crypto::ring::default_provider(),
                    ))
                    .with_safe_default_protocol_versions()
                    .expect("ring supports the default TLS versions")
                    .with_root_certificates(roots)
                    .with_no_client_auth(),
                )
            })
            .clone()
    }

    /// Shakes hands over `tcp`, then splits the connection: the reader decrypts what it reads
    /// from one clone of the socket, the writer encrypts onto another, one TLS state between them.
    pub(super) fn streams(
        host: &str,
        mut tcp: TcpStream,
    ) -> io::Result<(Box<dyn Read + Send>, Writer)> {
        let name = rustls::pki_types::ServerName::try_from(host.to_string())
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
        let mut connection = rustls::ClientConnection::new(config(), name)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        while connection.is_handshaking() {
            connection.complete_io(&mut tcp)?;
        }
        let tls = Arc::new(Tls {
            connection: Mutex::new(connection),
            out: Mutex::new(tcp.try_clone()?),
            pending: AtomicBool::new(false),
        });
        let reader = TlsReader {
            tls: tls.clone(),
            socket: tcp,
        };
        Ok((Box::new(reader), Box::new(TlsWriter { tls })))
    }

    struct TlsReader {
        tls: Arc<Tls>,
        socket: TcpStream,
    }

    impl Read for TlsReader {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            loop {
                let plain = self.tls.connection().reader().read(buffer);
                match plain {
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                    result => return result,
                }
                // Small reads: what one decrypts stays below rustls's received-plaintext limit.
                let mut raw = [0_u8; 4096];
                let count = self.socket.read(&mut raw)?;
                if count == 0 {
                    return Ok(0);
                }
                let answer = {
                    let mut connection = self.tls.connection();
                    let mut pending = &raw[..count];
                    while !pending.is_empty() {
                        connection.read_tls(&mut pending)?;
                        connection
                            .process_new_packets()
                            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
                    }
                    connection.wants_write()
                };
                if answer {
                    // While the writer holds the socket it sends these too, once its write is out.
                    self.tls.pending.store(true, Ordering::SeqCst);
                    let out = match self.tls.out.try_lock() {
                        Ok(out) => Some(out),
                        Err(TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
                        Err(TryLockError::WouldBlock) => None,
                    };
                    if let Some(mut out) = out {
                        self.tls.pending.store(false, Ordering::SeqCst);
                        self.tls.send_records(&mut out)?;
                    }
                }
            }
        }
    }

    struct TlsWriter {
        tls: Arc<Tls>,
    }

    impl Write for TlsWriter {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            let written = self.tls.connection().writer().write(data)?;
            loop {
                let mut out = self.tls.out.lock().unwrap_or_else(|p| p.into_inner());
                self.tls.pending.store(false, Ordering::SeqCst);
                self.tls.send_records(&mut out)?;
                drop(out);
                if !self.tls.pending.load(Ordering::SeqCst) {
                    return Ok(written);
                }
            }
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
}

#[cfg(not(feature = "net"))]
mod tls {
    use super::Writer;
    use std::io::{self, Read};
    use std::net::TcpStream;

    pub(super) fn streams(_: &str, _: TcpStream) -> io::Result<(Box<dyn Read + Send>, Writer)> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "wss: needs the native `net` feature",
        ))
    }
}

#[cfg(test)]
mod tests;
