//! `org.freedesktop.portal.Camera`: camera access through the desktop's prompt (sandboxed apps;
//! the portal grants others at once) and a PipeWire connection that shows the cameras.

use crate::types::{Error, ErrorCode, Permission, Result};
use std::collections::HashMap;
use std::os::fd::OwnedFd;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{self, OwnedObjectPath, OwnedValue, Value};

const DESTINATION: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const CAMERA: &str = "org.freedesktop.portal.Camera";

/// What the plugin asks the camera portal.
pub trait Bus: Send + Sync {
    /// The session bus dropped the connection.
    fn closed(&self) -> bool;
    /// Whether it sees a camera.
    fn present(&self) -> bool;
    /// `AccessCamera`: the user's answer.
    fn access(&self) -> Result<Permission>;
    /// A PipeWire connection that sees the cameras.
    fn remote(&self) -> Result<OwnedFd>;
}

/// The camera portal on the session bus.
pub struct Dbus {
    connection: Connection,
}

fn failed(context: &str) -> impl Fn(zbus::Error) -> Error + '_ {
    move |error| Error::failed(format!("camera portal {context}: {error}"))
}

impl Dbus {
    pub fn connect() -> Option<Box<dyn Bus>> {
        Some(Box::new(Dbus {
            connection: Connection::session().ok()?,
        }))
    }

    fn camera(&self) -> Result<Proxy<'_>> {
        Proxy::new(&self.connection, DESTINATION, PATH, CAMERA).map_err(failed("proxy"))
    }
}

impl Bus for Dbus {
    fn closed(&self) -> bool {
        self.connection.is_closed()
    }

    fn present(&self) -> bool {
        self.camera().is_ok_and(|camera| {
            camera
                .get_property::<bool>("IsCameraPresent")
                .unwrap_or(false)
        })
    }

    /// Answered by the request's `Response` signal (subscribed to before the call, at the path
    /// the portal derives from this connection's name and the token).
    fn access(&self) -> Result<Permission> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let token = format!(
            "tarve_camera_{}_{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let sender = self
            .connection
            .unique_name()
            .ok_or_else(|| Error::failed("camera portal: no bus name"))?
            .trim_start_matches(':')
            .replace('.', "_");
        let path = format!("{PATH}/request/{sender}/{token}");
        let request = Proxy::new(
            &self.connection,
            DESTINATION,
            path.as_str(),
            "org.freedesktop.portal.Request",
        )
        .map_err(failed("request"))?;
        let mut responses = request
            .receive_signal("Response")
            .map_err(failed("request"))?;
        let options = HashMap::from([("handle_token", Value::from(token.as_str()))]);
        let _: OwnedObjectPath = self
            .camera()?
            .call("AccessCamera", &(options,))
            .map_err(failed("AccessCamera"))?;
        let message = responses
            .next()
            .ok_or_else(|| Error::failed("camera portal: the request ended without an answer"))?;
        let (response, _): (u32, HashMap<String, OwnedValue>) =
            message.body().deserialize().map_err(failed("response"))?;
        // 0 granted, 1 the user said no, 2 anything else (no camera, the portal failed).
        Ok(if response == 0 {
            Permission::Granted
        } else {
            Permission::Denied
        })
    }

    fn remote(&self) -> Result<OwnedFd> {
        let options: HashMap<&str, Value> = HashMap::new();
        let fd: zvariant::OwnedFd = self
            .camera()?
            .call("OpenPipeWireRemote", &(options,))
            .map_err(failed("OpenPipeWireRemote"))?;
        Ok(fd.into())
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// The process's camera portal: one connection, made again at the next look once the session bus
/// dropped it, and the user's answer, kept for the process across connections and however often
/// the stack is chosen again.
pub struct Portal {
    connect: fn() -> Option<Box<dyn Bus>>,
    bus: Mutex<Option<Arc<dyn Bus>>>,
    /// What this process's last request answered: the portal has no way to ask without a prompt.
    answer: Mutex<Option<Permission>>,
}

impl Portal {
    pub const fn new(connect: fn() -> Option<Box<dyn Bus>>) -> Portal {
        Portal {
            connect,
            bus: Mutex::new(None),
            answer: Mutex::new(None),
        }
    }

    /// The connection, made when there is none yet or the last one was dropped.
    fn bus(&self) -> Result<Arc<dyn Bus>> {
        let mut bus = lock(&self.bus);
        if bus.as_ref().is_none_or(|bus| bus.closed()) {
            *bus = (self.connect)().map(Arc::from);
        }
        bus.clone()
            .ok_or_else(|| Error::failed("camera portal: no session bus"))
    }

    /// Whether the portal sees a camera.
    pub fn present(&self) -> bool {
        self.bus().is_ok_and(|bus| bus.present())
    }

    pub fn permission(&self, request: bool) -> Result<Permission> {
        match *lock(&self.answer) {
            Some(answer) if answer == Permission::Granted || !request => return Ok(answer),
            None if !request => return Ok(Permission::Prompt),
            _ => {}
        }
        let answer = self.bus()?.access()?;
        *lock(&self.answer) = Some(answer);
        Ok(answer)
    }

    /// A PipeWire connection that sees the cameras, asking for access first when this process has
    /// not had it.
    pub fn remote(&self) -> Result<OwnedFd> {
        if self.permission(true)? != Permission::Granted {
            return Err(Error::new(
                ErrorCode::Permission,
                "camera access was denied",
            ));
        }
        self.bus()?.remote()
    }
}
