//! `WebSocket` for the JS app (packages/core/android/websocket.ts) over the client in
//! src/websocket.rs: its threads queue each connection's events and wake the app loop, which
//! hands them to `__tarveWebSocketEvent` in order. Each message handed over is `delivered`, so a
//! connection whose untaken messages outgrow the message limit stops reading until the app
//! catches up.

use super::{bytes_of, exception};
use crate::android::{LOG_ERROR, log, notify_host};
use crate::websocket::{Event, Limits, Socket};
use rquickjs::prelude::Opt;
use rquickjs::{Ctx, Function, Object, TypedArray};
use std::collections::HashMap;
use std::sync::Mutex;

static SOCKETS: Mutex<Option<HashMap<u32, Socket>>> = Mutex::new(None);
static EVENTS: Mutex<Vec<(u32, Event)>> = Mutex::new(Vec::new());

fn sockets<T>(f: impl FnOnce(&mut HashMap<u32, Socket>) -> T) -> T {
    f(SOCKETS
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get_or_insert_with(HashMap::new))
}

/// Connections that have not closed (or whose events the app has not had yet): like Node and
/// Bun, they keep the app loop running.
pub(super) fn alive() -> bool {
    sockets(|sockets| !sockets.is_empty())
        || !EVENTS.lock().unwrap_or_else(|p| p.into_inner()).is_empty()
}

/// The handshake key and frame masks, from ring's system random source (crypto.subtle's).
fn random(bytes: &mut [u8]) -> std::io::Result<()> {
    use ring::rand::SecureRandom;
    static SOURCE: std::sync::OnceLock<ring::rand::SystemRandom> = std::sync::OnceLock::new();
    SOURCE
        .get_or_init(ring::rand::SystemRandom::new)
        .fill(bytes)
        .map_err(|_| std::io::Error::other("the system random source failed"))
}

pub(super) fn install<'js>(ctx: &Ctx<'js>, host: &Object<'js>) -> rquickjs::Result<()> {
    host.set(
        "wsOpen",
        Function::new(
            ctx.clone(),
            |id: u32, url: String, protocols: Vec<String>, headers: Vec<String>| {
                let headers = headers
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|[name, value]| (name.clone(), value.clone()))
                    .collect();
                let connected = crate::websocket::connect(
                    &url,
                    protocols,
                    headers,
                    random,
                    Limits::DEFAULT,
                    move |event| {
                        EVENTS
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .push((id, event));
                        notify_host();
                    },
                );
                match connected {
                    Ok(socket) => {
                        sockets(|sockets| sockets.insert(id, socket));
                    }
                    Err(message) => {
                        let mut events = EVENTS.lock().unwrap_or_else(|p| p.into_inner());
                        events.push((id, Event::Error(message)));
                        events.push((
                            id,
                            Event::Closed {
                                code: 1006,
                                reason: String::new(),
                                clean: false,
                            },
                        ));
                        drop(events);
                        notify_host();
                    }
                }
            },
        )?,
    )?;
    host.set(
        "wsSend",
        Function::new(
            ctx.clone(),
            |id: u32, text: bool, data: TypedArray<'js, u8>| {
                sockets(|sockets| {
                    sockets
                        .get(&id)
                        .is_some_and(|socket| socket.send(text, bytes_of(&data)))
                })
            },
        )?,
    )?;
    host.set(
        "wsClose",
        Function::new(
            ctx.clone(),
            |id: u32, opening: bool, code: Opt<u16>, reason: Opt<String>| {
                sockets(|sockets| {
                    if let Some(socket) = sockets.get(&id) {
                        if opening {
                            socket.abort();
                        } else {
                            socket.close(code.0, reason.0.as_deref().unwrap_or_default());
                        }
                    }
                });
            },
        )?,
    )?;
    host.set(
        "wsBuffered",
        Function::new(ctx.clone(), |id: u32| {
            sockets(|sockets| {
                sockets
                    .get(&id)
                    .map_or(0.0, |socket| socket.buffered() as f64)
            })
        })?,
    )?;
    Ok(())
}

fn delivered(id: u32, length: usize) {
    sockets(|sockets| {
        if let Some(socket) = sockets.get(&id) {
            socket.delivered(length);
        }
    });
}

/// Hands the queued events to the app, in the order each connection reported them.
pub(super) fn deliver(context: &rquickjs::Context) {
    let events = std::mem::take(&mut *EVENTS.lock().unwrap_or_else(|p| p.into_inner()));
    if events.is_empty() {
        return;
    }
    context.with(|ctx| {
        let Ok(callback) = ctx.globals().get::<_, Function>("__tarveWebSocketEvent") else {
            return;
        };
        for (id, event) in events {
            let result = match event {
                Event::Open { protocol } => callback.call::<_, ()>((id, "open", protocol)),
                Event::Text(text) => {
                    let length = text.len();
                    let result = callback.call::<_, ()>((id, "text", text));
                    delivered(id, length);
                    result
                }
                Event::Binary(bytes) => {
                    let length = bytes.len();
                    let result = TypedArray::<u8>::new(ctx.clone(), bytes)
                        .and_then(|bytes| callback.call::<_, ()>((id, "binary", bytes)));
                    delivered(id, length);
                    result
                }
                Event::Error(message) => callback.call::<_, ()>((id, "error", message)),
                // The app reads what never went out (`bufferedAmount`) while it handles the
                // close, so the socket goes after it.
                Event::Closed {
                    code,
                    reason,
                    clean,
                } => {
                    let result = callback.call::<_, ()>((id, "close", reason, code, clean));
                    sockets(|sockets| sockets.remove(&id));
                    result
                }
            };
            if let Err(error) = result {
                log(LOG_ERROR, &exception(&ctx, error));
            }
        }
    });
}
