//! Linux: iio-sensor-proxy (net.hadess.SensorProxy on the system bus), which gives the screen
//! orientation the accelerometer reads, ambient light and proximity; raw motion readings are
//! not on its bus, and its compass is for geoclue only (its D-Bus policy). A started kind gets a
//! thread with a D-Bus connection of its own: it claims the sensor (iio-sensor-proxy only polls
//! claimed sensors and releases a claim when its connection closes), sends the current value,
//! then each PropertiesChanged. A restarted iio-sensor-proxy (a new owner of its name) is
//! claimed again; a restart releases the name before the new process takes it, so once none
//! owns it the kind waits `owner_wait` for one before it fails. iio-sensor-proxy stamps no time
//! on its values: a reading carries the time it arrived, as time since boot the process places
//! on the wall clock once (crate::boot_clock).

use crate::boot_clock::{Anchor, boot_ns};
use crate::hub::{Backend, Rate, Reading, Sink, Stream};
use crate::kind::{ALL, Info, Kind, screen};
use futures_lite::{StreamExt, future};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use zbus::zvariant::OwnedValue;

pub struct Linux {
    /// How long a sensor waits for iio-sensor-proxy's name to be owned again before it fails.
    owner_wait: Duration,
    /// What places arrival times on the wall clock: the process's, for every kind and start.
    anchor: Anchor,
}

impl Default for Linux {
    fn default() -> Linux {
        Linux {
            owner_wait: Duration::from_secs(10),
            anchor: Anchor::process(),
        }
    }
}

const SERVICE: &str = "net.hadess.SensorProxy";
const PATH: &str = "/net/hadess/SensorProxy";
const INTERFACE: &str = "net.hadess.SensorProxy";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const COMPASS: &str = "iio-sensor-proxy gives its compass to geoclue only";
const GONE: &str = "iio-sensor-proxy went away";

/// How iio-sensor-proxy names a kind's sensor.
struct Spec {
    has: &'static str,
    claim: &'static str,
    release: &'static str,
    /// The properties a reading is made of.
    properties: &'static [&'static str],
}

fn spec(kind: Kind) -> Result<Spec, String> {
    let main = |has, claim, release, properties| Spec {
        has,
        claim,
        release,
        properties,
    };
    Ok(match kind {
        Kind::ScreenOrientation => main(
            "HasAccelerometer",
            "ClaimAccelerometer",
            "ReleaseAccelerometer",
            &["AccelerometerOrientation"],
        ),
        Kind::Light => main(
            "HasAmbientLight",
            "ClaimLight",
            "ReleaseLight",
            &["LightLevel", "LightLevelUnit"],
        ),
        Kind::Proximity => main(
            "HasProximity",
            "ClaimProximity",
            "ReleaseProximity",
            &["ProximityNear"],
        ),
        Kind::Compass => return Err(COMPASS.into()),
        _ => {
            return Err(format!(
                "iio-sensor-proxy gives no {} readings (on Linux: screenOrientation, light and proximity)",
                kind.name()
            ));
        }
    })
}

/// A screen orientation as iio-sensor-proxy names it.
pub fn screen_orientation(name: &str) -> f64 {
    match name {
        "normal" => screen::NORMAL,
        "bottom-up" => screen::UPSIDE_DOWN,
        "left-up" => screen::LEFT_UP,
        "right-up" => screen::RIGHT_UP,
        _ => screen::UNKNOWN,
    }
}

/// The reading the current property values make.
fn values(kind: Kind, properties: &HashMap<String, OwnedValue>) -> [f64; 4] {
    let number = |name: &str| {
        properties
            .get(name)
            .and_then(|value| f64::try_from(value).ok())
            .unwrap_or(f64::NAN)
    };
    match kind {
        Kind::ScreenOrientation => {
            let name = properties
                .get("AccelerometerOrientation")
                .and_then(|value| <&str>::try_from(value).ok())
                .unwrap_or("undefined");
            [screen_orientation(name), 0.0, 0.0, 0.0]
        }
        Kind::Proximity => {
            let near = properties
                .get("ProximityNear")
                .and_then(|value| bool::try_from(value).ok());
            [f64::NAN, near.map_or(f64::NAN, f64::from), 0.0, 0.0]
        }
        _ => [number("LightLevel"), 0.0, 0.0, 0.0],
    }
}

fn bus_error(error: zbus::Error) -> String {
    match error {
        zbus::Error::MethodError(name, message, _) => match message {
            Some(message) => format!("{name}: {message}"),
            None => name.to_string(),
        },
        error => error.to_string(),
    }
}

async fn connect() -> Result<zbus::Connection, String> {
    // No executor thread of zbus's own: the caller ticks it, so nothing outlives the caller.
    zbus::connection::Builder::system()
        .map(|builder| builder.internal_executor(false))
        .map_err(|error| format!("no system D-Bus: {}", bus_error(error)))?
        .build()
        .await
        .map_err(|error| format!("no system D-Bus: {}", bus_error(error)))
}

/// Runs `work` with the connection's executor ticking beside it.
async fn with_executor<T>(connection: &zbus::Connection, work: impl Future<Output = T>) -> T {
    future::or(work, async {
        loop {
            connection.executor().tick().await;
        }
    })
    .await
}

async fn property(properties: &zbus::Proxy<'_>, name: &str) -> Result<OwnedValue, String> {
    properties
        .call("Get", &(INTERFACE, name))
        .await
        .map_err(|error| match bus_error(error) {
            error if error.starts_with("org.freedesktop.DBus.Error.ServiceUnknown") => {
                "iio-sensor-proxy is not running".to_string()
            }
            error => format!("iio-sensor-proxy: {error}"),
        })
}

async fn properties_proxy(connection: &zbus::Connection) -> Result<zbus::Proxy<'static>, String> {
    zbus::Proxy::new(connection, SERVICE, PATH, PROPERTIES)
        .await
        .map_err(bus_error)
}

/// Fails unless iio-sensor-proxy found the sensor `spec` names.
async fn has(properties: &zbus::Proxy<'_>, kind: Kind, spec: &Spec) -> Result<(), String> {
    let has =
        bool::try_from(property(properties, spec.has).await?).map_err(|error| error.to_string())?;
    if !has {
        return Err(format!("iio-sensor-proxy found no {} sensor", kind.name()));
    }
    Ok(())
}

/// Whether iio-sensor-proxy has `kind`, and the unit of its light readings.
async fn probe(connection: &zbus::Connection, kind: Kind) -> Info {
    let spec = match spec(kind) {
        Ok(spec) => spec,
        Err(reason) => return Info::unavailable(reason),
    };
    let found = async {
        let properties = properties_proxy(connection).await?;
        has(&properties, kind, &spec).await?;
        let mut info = Info::available();
        if kind == Kind::Light {
            let unit = property(&properties, "LightLevelUnit").await?;
            info.unit = <&str>::try_from(&unit)
                .ok()
                .filter(|unit| *unit != "lux")
                .map(str::to_string);
        }
        Ok::<_, String>(info)
    };
    found.await.unwrap_or_else(Info::unavailable)
}

impl Backend for Linux {
    fn availability(&self) -> Vec<(Kind, Info)> {
        async_io::block_on(async {
            let connection = match connect().await {
                Ok(connection) => connection,
                Err(reason) => {
                    return ALL
                        .iter()
                        .map(|&kind| (kind, Info::unavailable(reason.clone())))
                        .collect();
                }
            };
            with_executor(&connection, async {
                let mut infos = Vec::new();
                for kind in ALL {
                    infos.push((kind, probe(&connection, kind).await));
                }
                infos
            })
            .await
        })
    }

    fn start(&self, kind: Kind, _rate: Rate, sink: Sink) -> Result<Box<dyn Stream>, String> {
        let spec = spec(kind)?;
        crate::pin_module();
        let stop = Arc::new(Stop::default());
        let stopping = stop.clone();
        let (ready, started) = mpsc::channel();
        let (owner_wait, anchor) = (self.owner_wait, self.anchor);
        let thread = std::thread::Builder::new()
            .name("tarve-sensors-dbus".into())
            .spawn(move || {
                async_io::block_on(follow(
                    kind, spec, sink, ready, owner_wait, anchor, &stopping,
                ))
            })
            .map_err(|error| format!("cannot start the sensor thread: {error}"))?;
        let result = started
            .recv()
            .unwrap_or_else(|_| Err("the sensor thread ended".into()));
        let stream = LinuxStream {
            stop,
            thread: Some(thread),
        };
        result.map(|()| Box::new(stream) as Box<dyn Stream>)
    }
}

#[derive(Default)]
struct Stop {
    flag: AtomicBool,
    event: event_listener::Event,
}

/// Claims the sensor `spec` names and reads the properties a reading is made of.
async fn claim(
    kind: Kind,
    spec: &Spec,
    sensor: &zbus::Proxy<'_>,
    properties: &zbus::Proxy<'_>,
) -> Result<HashMap<String, OwnedValue>, String> {
    has(properties, kind, spec).await?;
    sensor
        .call::<_, _, ()>(spec.claim, &())
        .await
        .map_err(|error| {
            format!(
                "iio-sensor-proxy refused {}: {}",
                spec.claim,
                bus_error(error)
            )
        })?;
    let mut current = HashMap::new();
    for name in spec.properties {
        current.insert(name.to_string(), property(properties, name).await?);
    }
    Ok(current)
}

enum Next {
    /// A PropertiesChanged signal; none once the stream ended.
    Change(Option<zbus::Message>),
    /// Whether a process owns iio-sensor-proxy's name now; none once the stream ended.
    Owner(Option<bool>),
    /// No process took iio-sensor-proxy's name within `owner_wait`.
    Gone,
    Stop,
}

/// The stream's thread: connects, claims, reports until stopped, releases.
async fn follow(
    kind: Kind,
    spec: Spec,
    sink: Sink,
    ready: mpsc::Sender<Result<(), String>>,
    owner_wait: Duration,
    anchor: Anchor,
    stop: &Stop,
) {
    let connection = match connect().await {
        Ok(connection) => connection,
        Err(error) => {
            let _ = ready.send(Err(error));
            return;
        }
    };
    with_executor(&connection, async {
        let claimed = async {
            let properties = properties_proxy(&connection).await?;
            let sensor = zbus::Proxy::new(&connection, SERVICE, PATH, INTERFACE)
                .await
                .map_err(bus_error)?;
            let changes = properties
                .receive_signal("PropertiesChanged")
                .await
                .map_err(bus_error)?;
            let owners = properties
                .receive_owner_changed()
                .await
                .map_err(bus_error)?;
            let current = claim(kind, &spec, &sensor, &properties).await?;
            Ok((properties, sensor, changes, owners, current))
        };
        let (properties, sensor, mut changes, mut owners, mut current) = match claimed.await {
            Ok(claimed) => claimed,
            Err(error) => {
                let _ = ready.send(Err(error));
                return;
            }
        };
        let _ = ready.send(Ok(()));
        let push = |current: &HashMap<String, OwnedValue>| {
            sink.push(Reading {
                time: anchor.epoch_ms(boot_ns()),
                values: values(kind, current),
            });
        };
        push(&current);
        // Since when no process owns iio-sensor-proxy's name, until one takes it.
        let mut ownerless: Option<Instant> = None;
        loop {
            let stopped = stop.event.listen();
            if stop.flag.load(Ordering::Acquire) {
                break;
            }
            let gone = async {
                match ownerless {
                    Some(since) => async_io::Timer::at(since + owner_wait).await,
                    None => future::pending().await,
                };
                Next::Gone
            };
            let next = future::or(
                async { Next::Change(changes.next().await) },
                future::or(
                    async { Next::Owner(owners.next().await.map(|owner| owner.is_some())) },
                    future::or(gone, async {
                        stopped.await;
                        Next::Stop
                    }),
                ),
            )
            .await;
            let message = match next {
                Next::Stop => break,
                Next::Owner(Some(false)) => {
                    ownerless = Some(Instant::now());
                    continue;
                }
                Next::Owner(Some(true)) => {
                    ownerless = None;
                    // A new iio-sensor-proxy holds none of the old one's claims.
                    match claim(kind, &spec, &sensor, &properties).await {
                        Ok(claimed) => {
                            current = claimed;
                            push(&current);
                        }
                        Err(error) => {
                            sink.fail(&error);
                            return;
                        }
                    }
                    continue;
                }
                Next::Gone | Next::Owner(None) | Next::Change(None) => {
                    sink.fail(GONE);
                    return;
                }
                Next::Change(Some(message)) => message,
            };
            let Ok((interface, changed, _)) =
                message
                    .body()
                    .deserialize::<(String, HashMap<String, OwnedValue>, Vec<String>)>()
            else {
                continue;
            };
            if interface != INTERFACE
                || !spec
                    .properties
                    .iter()
                    .any(|name| changed.contains_key(*name))
            {
                continue;
            }
            current.extend(changed);
            push(&current);
        }
        // The claim also ends with the connection; releasing first tells the proxy at once.
        let _ = sensor.call::<_, _, ()>(spec.release, &()).await;
    })
    .await;
}

struct LinuxStream {
    stop: Arc<Stop>,
    thread: Option<JoinHandle<()>>,
}

impl Stream for LinuxStream {
    // iio-sensor-proxy reports each change, at its own pace.
    fn set_rate(&mut self, _rate: Rate) {}
}

impl Drop for LinuxStream {
    fn drop(&mut self) {
        self.stop.flag.store(true, Ordering::Release);
        self.stop.event.notify(usize::MAX);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests;
