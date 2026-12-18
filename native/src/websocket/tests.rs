use super::*;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::time::Duration;

fn sevens(bytes: &mut [u8]) -> io::Result<()> {
    bytes.fill(7);
    Ok(())
}

/// A source that gives the handshake key (16 bytes) and no frame mask.
fn no_masks(bytes: &mut [u8]) -> io::Result<()> {
    if bytes.len() == 4 {
        return Err(io::Error::other("no entropy"));
    }
    sevens(bytes)
}

/// A frame as a server sends it: final, unmasked.
fn server_frame(fin: bool, opcode: u8, payload: &[u8]) -> Vec<u8> {
    let mut frame = vec![if fin { 0x80 } else { 0 } | opcode];
    match payload.len() {
        length @ 0..=125 => frame.push(length as u8),
        length @ 126..=0xffff => {
            frame.push(126);
            frame.extend_from_slice(&(length as u16).to_be_bytes());
        }
        length => {
            frame.push(127);
            frame.extend_from_slice(&(length as u64).to_be_bytes());
        }
    }
    frame.extend_from_slice(payload);
    frame
}

/// A frame as the client sent it, unmasked: (opcode, payload); the client must have masked it.
fn client_frame(stream: &mut impl Read) -> (u8, Vec<u8>) {
    let mut head = [0_u8; 2];
    stream.read_exact(&mut head).unwrap();
    assert_eq!(head[0] & 0x80, 0x80, "the client sends final frames");
    assert_eq!(head[1] & 0x80, 0x80, "the client masks every frame");
    let length = match head[1] & 0x7f {
        126 => {
            let mut bytes = [0_u8; 2];
            stream.read_exact(&mut bytes).unwrap();
            usize::from(u16::from_be_bytes(bytes))
        }
        127 => {
            let mut bytes = [0_u8; 8];
            stream.read_exact(&mut bytes).unwrap();
            u64::from_be_bytes(bytes) as usize
        }
        length => usize::from(length),
    };
    let mut mask = [0_u8; 4];
    stream.read_exact(&mut mask).unwrap();
    let mut payload = vec![0_u8; length];
    stream.read_exact(&mut payload).unwrap();
    for (index, byte) in payload.iter_mut().enumerate() {
        *byte ^= mask[index % 4];
    }
    (head[0] & 0x0f, payload)
}

/// Reads the client's upgrade request: its request line and headers (names lowercased).
fn request(reader: &mut BufReader<TcpStream>) -> (String, Vec<(String, String)>) {
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let mut headers = Vec::new();
    loop {
        let mut header = String::new();
        reader.read_line(&mut header).unwrap();
        let header = header.trim_end();
        if header.is_empty() {
            break;
        }
        let (name, value) = header.split_once(':').unwrap();
        headers.push((name.trim().to_ascii_lowercase(), value.trim().to_string()));
    }
    (line.trim_end().to_string(), headers)
}

fn header<'a>(headers: &'a [(String, String)], name: &str) -> &'a str {
    headers
        .iter()
        .find(|(key, _)| key == name)
        .map_or("", |(_, value)| value)
}

fn upgrade(stream: &mut TcpStream, headers: &[(String, String)], protocol: Option<&str>) {
    let accept = accept_key(header(headers, "sec-websocket-key"));
    let protocol = protocol.map_or(String::new(), |protocol| {
        format!("Sec-WebSocket-Protocol: {protocol}\r\n")
    });
    write!(
        stream,
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n{protocol}\r\n"
    )
    .unwrap();
}

/// A server on a free local port running `serve` on its first connection, and a client
/// connected to it whose events come out of the receiver.
fn exchange(
    path: &str,
    protocols: &[&str],
    serve: impl FnOnce(BufReader<TcpStream>) + Send + 'static,
) -> (Socket, mpsc::Receiver<Event>, std::thread::JoinHandle<()>) {
    exchange_with(path, protocols, sevens, Limits::DEFAULT, serve)
}

fn exchange_with(
    path: &str,
    protocols: &[&str],
    random: Random,
    limits: Limits,
    serve: impl FnOnce(BufReader<TcpStream>) + Send + 'static,
) -> (Socket, mpsc::Receiver<Event>, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        serve(BufReader::new(stream));
    });
    let (sender, events) = mpsc::channel();
    let socket = connect(
        &format!("ws://127.0.0.1:{port}{path}"),
        protocols.iter().map(|p| p.to_string()).collect(),
        vec![("X-Token".into(), "abc".into())],
        random,
        limits,
        move |event| {
            let _ = sender.send(event);
        },
    )
    .unwrap();
    (socket, events, server)
}

fn next(events: &mpsc::Receiver<Event>) -> Event {
    events.recv_timeout(Duration::from_secs(10)).unwrap()
}

#[test]
fn urls_split_into_host_port_and_resource() {
    let target = |secure, host: &str, port, resource: &str| Target {
        secure,
        host: host.into(),
        port,
        resource: resource.into(),
    };
    assert_eq!(
        parse_url("ws://example.com"),
        Ok(target(false, "example.com", 80, "/"))
    );
    assert_eq!(
        parse_url("wss://example.com/chat?room=1#top"),
        Ok(target(true, "example.com", 443, "/chat?room=1"))
    );
    assert_eq!(
        parse_url("ws://user:pw@127.0.0.1:9001?x"),
        Ok(target(false, "127.0.0.1", 9001, "/?x"))
    );
    assert_eq!(
        parse_url("wss://[::1]:8443/"),
        Ok(target(true, "::1", 8443, "/"))
    );
    assert!(parse_url("http://example.com").is_err());
    assert!(parse_url("ws:///path").is_err());
    assert!(parse_url("ws://host:port/").is_err());
}

#[test]
fn the_accept_key_is_rfc_6455s() {
    // RFC 6455 section 1.3's example.
    assert_eq!(
        accept_key("dGhlIHNhbXBsZSBub25jZQ=="),
        "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
    );
}

#[test]
fn client_frames_are_masked_with_the_shortest_length() {
    for length in [0, 125, 126, 0xffff, 0x10000] {
        let payload: Vec<u8> = (0..length).map(|index| index as u8).collect();
        let frame = encode_frame(BINARY, &payload, [1, 2, 3, 4]);
        let header = match length {
            0..=125 => 2,
            126..=0xffff => 4,
            _ => 10,
        };
        assert_eq!(frame.len(), header + 4 + length);
        assert_eq!(client_frame(&mut frame.as_slice()), (BINARY, payload));
    }
}

#[test]
fn server_frames_are_read_and_bad_ones_refused() {
    let mut stream = server_frame(true, TEXT, b"hi");
    stream.extend(server_frame(false, BINARY, &[9; 300]));
    let mut reader = stream.as_slice();
    assert_eq!(
        read_frame(&mut reader, MAX_MESSAGE).unwrap(),
        Frame {
            fin: true,
            opcode: TEXT,
            payload: b"hi".to_vec()
        }
    );
    assert_eq!(
        read_frame(&mut reader, MAX_MESSAGE).unwrap().payload,
        vec![9; 300]
    );
    let masked = encode_frame(TEXT, b"x", [1, 1, 1, 1]);
    assert!(read_frame(&mut masked.as_slice(), MAX_MESSAGE).is_err());
    let fragmented_ping = server_frame(false, PING, b"");
    assert!(read_frame(&mut fragmented_ping.as_slice(), MAX_MESSAGE).is_err());
    let reserved = [0xc1_u8, 0];
    assert!(read_frame(&mut reserved.as_slice(), MAX_MESSAGE).is_err());
    let truncated = &server_frame(true, TEXT, b"hello")[..4];
    assert_eq!(
        read_frame(&mut &truncated[..], MAX_MESSAGE)
            .unwrap_err()
            .kind(),
        io::ErrorKind::UnexpectedEof
    );
}

#[test]
fn a_frame_longer_than_the_limit_fails_with_1009_before_its_payload_is_read() {
    // A 64-bit length of 2^62 bytes, and no payload behind it.
    let mut huge = vec![0x82_u8, 127];
    huge.extend_from_slice(&(1_u64 << 62).to_be_bytes());
    let error = read_frame(&mut huge.as_slice(), MAX_MESSAGE).unwrap_err();
    assert_eq!(failure_code(&error), Some(1009));
    let eleven = server_frame(true, BINARY, &[0; 11]);
    assert_eq!(
        failure_code(&read_frame(&mut eleven.as_slice(), 10).unwrap_err()),
        Some(1009)
    );
    assert_eq!(
        read_frame(&mut eleven.as_slice(), 11).unwrap().payload,
        vec![0; 11]
    );
    // A control frame is no part of a message: a ping is read inside one at the limit.
    let ping = server_frame(true, PING, b"beat");
    assert_eq!(
        read_frame(&mut ping.as_slice(), 0).unwrap().payload,
        b"beat".to_vec()
    );
}

#[test]
fn headers_the_request_cannot_carry_are_refused() {
    let headers = |name: &str, value: &str| vec![(name.to_string(), value.to_string())];
    assert_eq!(
        check_headers(&headers("Authorization", "Bearer t\u{e9}")),
        Ok(())
    );
    assert_eq!(check_headers(&headers("Host", "elsewhere")), Ok(()));
    for (name, value) in [
        ("X-A", "1\r\nInjected: yes"),
        ("X-A", "nul\0"),
        ("X-A", "\u{100}"),
        ("X A", "1"),
        ("X-A\r\nInjected", "1"),
        ("", "1"),
        ("sec-websocket-key", "x"),
        ("Sec-WebSocket-Protocol", "chat"),
    ] {
        assert!(
            check_headers(&headers(name, value)).is_err(),
            "{name:?}: {value:?}"
        );
    }
    assert!(
        connect(
            "ws://127.0.0.1:9/",
            vec![],
            headers("X-A", "1\nInjected: yes"),
            sevens,
            Limits::DEFAULT,
            |_| {}
        )
        .is_err()
    );
}

#[test]
fn only_registered_close_codes_are_taken_from_a_server() {
    for code in [1000, 1001, 1003, 1007, 1011, 1014, 3000, 4999] {
        assert!(valid_close_code(code), "{code}");
    }
    for code in [0, 999, 1004, 1005, 1006, 1015, 1016, 2999, 5000] {
        assert!(!valid_close_code(code), "{code}");
    }
}

#[test]
fn only_messages_count_in_buffered_amount() {
    let shared = Shared::new(sevens, Limits::DEFAULT, |_| {});
    let (sender, _frames) = mpsc::channel();
    *shared.outgoing.lock().unwrap() = Some(sender);
    assert!(shared.queue(PONG, b"beat"));
    assert!(shared.queue(TEXT, b"hi"));
    assert!(shared.queue(CLOSE, &close_payload(Some(1000), "bye")));
    assert!(shared.queue(BINARY, &[1, 2, 3]));
    assert_eq!(shared.buffered.load(Ordering::Acquire), 5);
}

#[test]
fn the_servers_answer_is_checked() {
    let key = "dGhlIHNhbXBsZSBub25jZQ==";
    let answer = |extra: &[(&str, &str)]| {
        let mut headers = vec![
            ("upgrade".to_string(), "WebSocket".to_string()),
            ("connection".to_string(), "keep-alive, Upgrade".to_string()),
            ("sec-websocket-accept".to_string(), accept_key(key)),
        ];
        headers.extend(
            extra
                .iter()
                .map(|(name, value)| (name.to_string(), value.to_string())),
        );
        headers
    };
    let offered = vec!["chat".to_string()];
    assert_eq!(
        check_response(&answer(&[]), key, &offered),
        Ok(String::new())
    );
    assert_eq!(
        check_response(
            &answer(&[("sec-websocket-protocol", "chat")]),
            key,
            &offered
        ),
        Ok("chat".into())
    );
    assert!(
        check_response(
            &answer(&[("sec-websocket-protocol", "mqtt")]),
            key,
            &offered
        )
        .is_err()
    );
    assert!(
        check_response(
            &answer(&[("sec-websocket-extensions", "permessage-deflate")]),
            key,
            &offered
        )
        .is_err()
    );
    assert!(check_response(&answer(&[]), "c29tZSBvdGhlciBrZXk=", &offered).is_err());
}

#[test]
fn a_conversation_reassembles_fragments_answers_pings_and_closes_cleanly() {
    let (pong, pongs) = mpsc::channel();
    let (socket, events, server) =
        exchange("/chat?room=1", &["chat", "other"], move |mut reader| {
            let (line, headers) = request(&mut reader);
            assert_eq!(line, "GET /chat?room=1 HTTP/1.1");
            assert_eq!(header(&headers, "sec-websocket-protocol"), "chat, other");
            assert_eq!(header(&headers, "x-token"), "abc");
            assert_eq!(header(&headers, "sec-websocket-version"), "13");
            let mut stream = reader.get_ref().try_clone().unwrap();
            upgrade(&mut stream, &headers, Some("chat"));
            stream
                .write_all(&server_frame(false, TEXT, "hel".as_bytes()))
                .unwrap();
            stream
                .write_all(&server_frame(true, PING, b"beat"))
                .unwrap();
            stream
                .write_all(&server_frame(true, CONTINUATION, "lo é".as_bytes()))
                .unwrap();
            pong.send(client_frame(&mut reader)).unwrap();
            // The client's binary message comes back.
            let (opcode, payload) = client_frame(&mut reader);
            assert_eq!(opcode, BINARY);
            stream
                .write_all(&server_frame(true, BINARY, &payload))
                .unwrap();
            let (opcode, payload) = client_frame(&mut reader);
            assert_eq!(
                (opcode, payload),
                (CLOSE, close_payload(Some(1000), "done"))
            );
            stream
                .write_all(&server_frame(
                    true,
                    CLOSE,
                    &close_payload(Some(1000), "bye"),
                ))
                .unwrap();
        });
    assert_eq!(
        next(&events),
        Event::Open {
            protocol: "chat".into()
        }
    );
    assert_eq!(next(&events), Event::Text("hello é".into()));
    assert_eq!(
        pongs.recv_timeout(Duration::from_secs(10)).unwrap(),
        (PONG, b"beat".to_vec())
    );
    assert!(socket.send(false, &[1, 2, 3]));
    assert_eq!(next(&events), Event::Binary(vec![1, 2, 3]));
    socket.close(Some(1000), "done");
    assert!(!socket.send(true, b"late"), "nothing is sent once closing");
    assert_eq!(
        next(&events),
        Event::Closed {
            code: 1000,
            reason: "bye".into(),
            clean: true
        }
    );
    server.join().unwrap();
    assert_eq!(socket.buffered(), 0);
}

#[test]
fn a_close_from_the_server_is_answered_with_its_code() {
    let (socket, events, server) = exchange("/", &[], |mut reader| {
        let (_, headers) = request(&mut reader);
        let mut stream = reader.get_ref().try_clone().unwrap();
        upgrade(&mut stream, &headers, None);
        stream
            .write_all(&server_frame(
                true,
                CLOSE,
                &close_payload(Some(4000), "going"),
            ))
            .unwrap();
        assert_eq!(
            client_frame(&mut reader),
            (CLOSE, close_payload(Some(4000), ""))
        );
    });
    assert_eq!(
        next(&events),
        Event::Open {
            protocol: String::new()
        }
    );
    assert_eq!(
        next(&events),
        Event::Closed {
            code: 4000,
            reason: "going".into(),
            clean: true
        }
    );
    server.join().unwrap();
    drop(socket);
}

#[test]
fn a_refused_upgrade_fails_with_an_error_then_1006() {
    let (_socket, events, server) = exchange("/", &[], |mut reader| {
        request(&mut reader);
        reader
            .get_mut()
            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")
            .unwrap();
    });
    assert_eq!(
        next(&events),
        Event::Error("Expected 101 status code, got 404".into())
    );
    assert_eq!(
        next(&events),
        Event::Closed {
            code: 1006,
            reason: String::new(),
            clean: false
        }
    );
    server.join().unwrap();
}

#[test]
fn a_dropped_connection_closes_with_1006_and_no_error() {
    let (_socket, events, server) = exchange("/", &[], |mut reader| {
        let (_, headers) = request(&mut reader);
        let mut stream = reader.get_ref().try_clone().unwrap();
        upgrade(&mut stream, &headers, None);
        stream.shutdown(std::net::Shutdown::Both).unwrap();
    });
    assert!(matches!(next(&events), Event::Open { .. }));
    assert_eq!(
        next(&events),
        Event::Closed {
            code: 1006,
            reason: String::new(),
            clean: false
        }
    );
    server.join().unwrap();
}

fn failed() -> Event {
    Event::Closed {
        code: 1006,
        reason: String::new(),
        clean: false,
    }
}

#[test]
fn closing_while_connecting_fails_the_connection_at_once() {
    let (requested, request_read) = mpsc::channel::<()>();
    let (release, released) = mpsc::channel::<()>();
    let (socket, events, server) = exchange("/", &[], move |mut reader| {
        request(&mut reader);
        requested.send(()).unwrap();
        // Never answers, and holds the connection until the client reported its close.
        released.recv_timeout(Duration::from_secs(10)).unwrap();
        drop(reader);
    });
    request_read.recv_timeout(Duration::from_secs(10)).unwrap();
    socket.abort();
    assert_eq!(
        next(&events),
        Event::Error("WebSocket was closed before the connection was established".into())
    );
    assert_eq!(next(&events), failed());
    release.send(()).unwrap();
    server.join().unwrap();
    drop(socket);
    // The connection's thread ends without reporting anything more: the last sender goes.
    assert_eq!(
        events.recv_timeout(Duration::from_secs(10)),
        Err(mpsc::RecvTimeoutError::Disconnected)
    );
}

#[test]
fn a_peer_that_ignores_the_close_is_cut_off_at_the_close_deadline() {
    let (release, released) = mpsc::channel::<()>();
    let limits = Limits {
        close_timeout: Duration::from_millis(200),
        ..Limits::DEFAULT
    };
    let (socket, events, server) = exchange_with("/", &[], sevens, limits, move |mut reader| {
        let (_, headers) = request(&mut reader);
        let mut stream = reader.get_ref().try_clone().unwrap();
        upgrade(&mut stream, &headers, None);
        assert_eq!(
            client_frame(&mut reader),
            (CLOSE, close_payload(Some(1000), ""))
        );
        // Neither answers nor closes until the client gave up.
        released.recv_timeout(Duration::from_secs(10)).unwrap();
    });
    assert!(matches!(next(&events), Event::Open { .. }));
    socket.close(Some(1000), "");
    assert_eq!(next(&events), failed());
    release.send(()).unwrap();
    server.join().unwrap();
}

#[test]
fn a_message_over_the_limit_fails_the_connection_with_1009() {
    let limits = Limits {
        max_message: 8,
        ..Limits::DEFAULT
    };
    let (_socket, events, server) = exchange_with("/", &[], sevens, limits, |mut reader| {
        let (_, headers) = request(&mut reader);
        let mut stream = reader.get_ref().try_clone().unwrap();
        upgrade(&mut stream, &headers, None);
        stream
            .write_all(&server_frame(false, TEXT, b"12345"))
            .unwrap();
        // Only the last fragment's header: the client refuses it before waiting for its bytes.
        stream
            .write_all(&server_frame(true, CONTINUATION, b"6789")[..2])
            .unwrap();
        assert_eq!(
            client_frame(&mut reader),
            (CLOSE, close_payload(Some(1009), ""))
        );
    });
    assert!(matches!(next(&events), Event::Open { .. }));
    assert_eq!(
        next(&events),
        Event::Error("Max payload size exceeded".into())
    );
    assert_eq!(next(&events), failed());
    server.join().unwrap();
}

#[test]
fn a_reserved_close_code_from_the_server_fails_the_connection() {
    let (_socket, events, server) = exchange("/", &[], |mut reader| {
        let (_, headers) = request(&mut reader);
        let mut stream = reader.get_ref().try_clone().unwrap();
        upgrade(&mut stream, &headers, None);
        stream
            .write_all(&server_frame(true, CLOSE, &close_payload(Some(1006), "")))
            .unwrap();
        assert_eq!(
            client_frame(&mut reader),
            (CLOSE, close_payload(Some(1002), ""))
        );
    });
    assert!(matches!(next(&events), Event::Open { .. }));
    assert_eq!(
        next(&events),
        Event::Error("invalid status code 1006".into())
    );
    assert_eq!(next(&events), failed());
    server.join().unwrap();
}

#[test]
fn a_handshake_answer_over_the_limit_fails() {
    let (_socket, events, server) = exchange("/", &[], |mut reader| {
        request(&mut reader);
        let stream = reader.get_mut();
        stream
            .write_all(b"HTTP/1.1 101 Switching Protocols\r\nX-Long: ")
            .unwrap();
        // Unended: the client stops reading at the limit.
        let _ = stream.write_all(&vec![b'a'; MAX_HANDSHAKE]);
    });
    assert_eq!(
        next(&events),
        Event::Error(format!(
            "the server's handshake answer is longer than {MAX_HANDSHAKE} bytes"
        ))
    );
    assert_eq!(next(&events), failed());
    server.join().unwrap();
}

#[test]
fn a_mask_the_random_source_cannot_draw_fails_the_connection() {
    let (socket, events, server) =
        exchange_with("/", &[], no_masks, Limits::DEFAULT, |mut reader| {
            let (_, headers) = request(&mut reader);
            let mut stream = reader.get_ref().try_clone().unwrap();
            upgrade(&mut stream, &headers, None);
            let _ = reader.read(&mut [0]);
        });
    assert!(matches!(next(&events), Event::Open { .. }));
    assert!(!socket.send(true, b"hi"));
    assert_eq!(
        next(&events),
        Event::Error("WebSocket could not draw a frame mask: no entropy".into())
    );
    assert_eq!(next(&events), failed());
    server.join().unwrap();
}

#[test]
fn a_failure_cut_off_at_the_close_deadline_reports_its_error_before_the_close() {
    let (uploading, upload_started) = mpsc::channel::<()>();
    let (release, released) = mpsc::channel::<()>();
    let limits = Limits {
        max_message: 8,
        close_timeout: Duration::from_millis(200),
    };
    let (socket, events, server) = exchange_with("/", &[], sevens, limits, move |mut reader| {
        let (_, headers) = request(&mut reader);
        let mut stream = reader.get_ref().try_clone().unwrap();
        upgrade(&mut stream, &headers, None);
        upload_started
            .recv_timeout(Duration::from_secs(10))
            .unwrap();
        // Reads none of the upload, so the client's close frame never goes out, and sends a
        // message over the limit.
        stream
            .write_all(&server_frame(true, TEXT, b"far too long"))
            .unwrap();
        released.recv_timeout(Duration::from_secs(10)).unwrap();
    });
    assert!(matches!(next(&events), Event::Open { .. }));
    // More than the loopback's buffers on either side take.
    assert!(socket.send(false, &vec![0; 64 << 20]));
    uploading.send(()).unwrap();
    assert_eq!(
        next(&events),
        Event::Error("Max payload size exceeded".into())
    );
    assert_eq!(next(&events), failed());
    release.send(()).unwrap();
    server.join().unwrap();
}

#[test]
fn a_server_faster_than_the_app_is_read_no_further_ahead_than_the_message_limit() {
    const COUNT: usize = 64;
    const SIZE: usize = 10_000;
    let limits = Limits {
        max_message: 4 * SIZE,
        ..Limits::DEFAULT
    };
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let mut reader = BufReader::new(stream);
        let (_, headers) = request(&mut reader);
        let mut stream = reader.get_ref().try_clone().unwrap();
        upgrade(&mut stream, &headers, None);
        let mut burst = Vec::new();
        for index in 0..COUNT {
            burst.extend(server_frame(true, BINARY, &[index as u8; SIZE]));
        }
        burst.extend(server_frame(true, CLOSE, &close_payload(Some(1000), "")));
        stream.write_all(&burst).unwrap();
        assert_eq!(
            client_frame(&mut reader),
            (CLOSE, close_payload(Some(1000), ""))
        );
    });
    // What the app was handed and has not taken, as each message reaches it.
    let untaken = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let peak = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (sender, events) = mpsc::channel();
    let counted = (untaken.clone(), peak.clone());
    let socket = connect(
        &format!("ws://127.0.0.1:{port}/"),
        vec![],
        vec![],
        sevens,
        limits,
        move |event| {
            if let Event::Binary(bytes) = &event {
                let now = counted.0.fetch_add(bytes.len(), Ordering::AcqRel) + bytes.len();
                counted.1.fetch_max(now, Ordering::AcqRel);
            }
            let _ = sender.send(event);
        },
    )
    .unwrap();
    assert!(matches!(next(&events), Event::Open { .. }));
    // The app takes nothing until it holds the limit's worth, then all it holds.
    let mut held = Vec::new();
    let mut order = Vec::new();
    loop {
        match next(&events) {
            Event::Binary(bytes) => {
                order.push(bytes[0]);
                held.push(bytes.len());
            }
            closed => {
                assert_eq!(
                    closed,
                    Event::Closed {
                        code: 1000,
                        reason: String::new(),
                        clean: true
                    }
                );
                break;
            }
        }
        if held.iter().sum::<usize>() >= limits.max_message {
            for length in held.drain(..) {
                untaken.fetch_sub(length, Ordering::AcqRel);
                socket.delivered(length);
            }
        }
    }
    assert_eq!(order, (0..COUNT as u8).collect::<Vec<_>>());
    let peak = peak.load(Ordering::Acquire);
    assert!(
        peak <= limits.max_message + SIZE,
        "the app was handed {peak} bytes it had not taken"
    );
    server.join().unwrap();
}

#[test]
fn the_apps_headers_go_out_as_node_sends_them() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let mut reader = BufReader::new(stream);
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            assert!(reader.read_until(b'\n', &mut head).unwrap() > 0);
        }
        head
    });
    let headers = [
        ("Host", "example.com"),
        ("connection", "keep-alive"),
        ("Upgrade", "h2c"),
        ("X-Name", "Jos\u{e9}"),
    ];
    let _socket = connect(
        &format!("ws://127.0.0.1:{port}/"),
        vec![],
        headers
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect(),
        sevens,
        Limits::DEFAULT,
        |_| {},
    )
    .unwrap();
    let head = server.join().unwrap();
    let lines: Vec<&[u8]> = head
        .split(|&byte| byte == b'\n')
        .map(|line| line.strip_suffix(b"\r").unwrap_or(line))
        .collect();
    let named = |name: &str| -> Vec<&[u8]> {
        lines
            .iter()
            .copied()
            .filter(|line| {
                line.len() > name.len()
                    && line[..name.len()].eq_ignore_ascii_case(name.as_bytes())
                    && line[name.len()] == b':'
            })
            .collect()
    };
    assert_eq!(named("host"), [b"Host: example.com".as_slice()]);
    assert_eq!(named("connection"), [b"Connection: Upgrade".as_slice()]);
    assert_eq!(named("upgrade"), [b"Upgrade: websocket".as_slice()]);
    assert_eq!(named("x-name"), [b"X-Name: Jos\xe9".as_slice()]);
}
