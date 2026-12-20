//! The Linux backend against a fake iio-sensor-proxy on a private bus (dbus-daemon must be
//! installed): the same D-Bus calls and signals the real service answers with.
use super::*;
use crate::hub::{Hub, READING_BYTES};
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

struct FakeProxy {
    light: f64,
    orientation: String,
    calls: Arc<Mutex<Vec<&'static str>>>,
}

#[zbus::interface(name = "net.hadess.SensorProxy")]
impl FakeProxy {
    #[zbus(property)]
    fn has_accelerometer(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn accelerometer_orientation(&self) -> String {
        self.orientation.clone()
    }
    #[zbus(property)]
    fn has_ambient_light(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn light_level(&self) -> f64 {
        self.light
    }
    #[zbus(property)]
    fn light_level_unit(&self) -> String {
        "vendor".into()
    }
    #[zbus(property)]
    fn has_proximity(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn proximity_near(&self) -> bool {
        false
    }
    fn claim_light(&self) {
        self.calls.lock().unwrap().push("ClaimLight");
    }
    fn release_light(&self) {
        self.calls.lock().unwrap().push("ReleaseLight");
    }
    fn claim_accelerometer(&self) {
        self.calls.lock().unwrap().push("ClaimAccelerometer");
    }
    fn release_accelerometer(&self) {
        self.calls.lock().unwrap().push("ReleaseAccelerometer");
    }
}

struct Daemon(Child);

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A private bus, standing in for the system bus of this process.
fn private_bus() -> (Daemon, String) {
    let mut child = Command::new("dbus-daemon")
        .args(["--session", "--nofork", "--print-address=1"])
        .stdout(Stdio::piped())
        .spawn()
        .expect("dbus-daemon (the dbus package) runs these tests");
    let mut address = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut address)
        .unwrap();
    (Daemon(child), address.trim().to_string())
}

fn readings(events: &Receiver<(String, Vec<u8>)>) -> Vec<[f64; 4]> {
    timed_readings(events)
        .into_iter()
        .map(|(_, values)| values)
        .collect()
}

/// The next event's readings: their time and values.
fn timed_readings(events: &Receiver<(String, Vec<u8>)>) -> Vec<(f64, [f64; 4])> {
    let (channel, bytes) = events
        .recv_timeout(Duration::from_secs(10))
        .expect("readings within 10 s");
    assert_eq!(channel, "sensors.readings");
    let count = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
    let number = |at: usize| f64::from_le_bytes(bytes[at..at + 8].try_into().unwrap());
    (0..count)
        .map(|index| {
            let at = 8 + index * READING_BYTES;
            (
                number(at),
                std::array::from_fn(|value| number(at + 8 + value * 8)),
            )
        })
        .collect()
}

#[test]
fn iio_sensor_proxys_sensors_are_claimed_followed_and_released() {
    let (_daemon, address) = private_bus();
    // SAFETY: the only test in this binary that reads or writes the environment.
    unsafe { std::env::set_var("DBUS_SYSTEM_BUS_ADDRESS", &address) };
    let linux = Linux::default();
    let infos: HashMap<Kind, Info> = linux.availability().into_iter().collect();
    assert_eq!(
        infos[&Kind::Light].reason.as_deref(),
        Some("iio-sensor-proxy is not running")
    );
    assert_eq!(
        infos[&Kind::Accelerometer].reason.as_deref(),
        Some(
            "iio-sensor-proxy gives no accelerometer readings (on Linux: screenOrientation, light and proximity)"
        )
    );

    let calls = Arc::new(Mutex::new(Vec::new()));
    let server = serve(
        &address,
        FakeProxy {
            light: 12.5,
            orientation: "left-up".into(),
            calls: calls.clone(),
        },
    );

    let infos: HashMap<Kind, Info> = linux.availability().into_iter().collect();
    assert_eq!(
        infos[&Kind::Light],
        Info {
            unit: Some("vendor".into()),
            ..Info::available()
        }
    );
    assert_eq!(infos[&Kind::ScreenOrientation], Info::available());
    assert_eq!(
        infos[&Kind::Proximity].reason.as_deref(),
        Some("iio-sensor-proxy found no proximity sensor")
    );
    assert_eq!(
        infos[&Kind::Compass].reason.as_deref(),
        Some("iio-sensor-proxy gives its compass to geoclue only")
    );

    let (send, events) = mpsc::channel();
    let send = Mutex::new(send);
    let hub = Hub::new(Box::new(move |channel, bytes| {
        let _ = send
            .lock()
            .unwrap()
            .send((channel.to_str().unwrap().to_string(), bytes.to_vec()));
    }));
    let light = hub.subscribe(&linux, Kind::Light, 1000, 0).unwrap();
    assert_eq!(readings(&events)[0][0], 12.5, "the current level first");
    assert_eq!(*calls.lock().unwrap(), ["ClaimLight"]);
    async_io::block_on(async {
        let iface = server
            .object_server()
            .interface::<_, FakeProxy>(PATH)
            .await
            .unwrap();
        iface.get_mut().await.light = 300.0;
        iface
            .get()
            .await
            .light_level_changed(iface.signal_emitter())
            .await
            .unwrap();
    });
    assert_eq!(readings(&events)[0][0], 300.0, "each change");

    let orientation = hub
        .subscribe(&linux, Kind::ScreenOrientation, 1000, 0)
        .unwrap();
    assert_eq!(readings(&events)[0][0], screen::LEFT_UP);
    assert!(hub.unsubscribe(light));
    assert!(hub.unsubscribe(orientation));
    assert_eq!(
        *calls.lock().unwrap(),
        [
            "ClaimLight",
            "ClaimAccelerometer",
            "ReleaseLight",
            "ReleaseAccelerometer"
        ]
    );
    assert!(hub.idle());
    assert_eq!(
        hub.subscribe(&linux, Kind::Gyroscope, 1000, 0),
        Err("iio-sensor-proxy gives no gyroscope readings (on Linux: screenOrientation, light and proximity)".into())
    );

    // A new process takes iio-sensor-proxy's name, and with it no claim: the light is claimed
    // again from it and keeps reporting.
    let light = hub.subscribe(&linux, Kind::Light, 1000, 0).unwrap();
    assert_eq!(readings(&events)[0][0], 300.0);
    let (replaced, replaced_calls) = serve_light(&address, 42.0);
    assert_eq!(readings(&events)[0][0], 42.0, "the new process's level");
    assert_eq!(*replaced_calls.lock().unwrap(), ["ClaimLight"]);
    // A restart: the old process releases the name, then the new one takes it.
    drop(server);
    assert!(async_io::block_on(replaced.release_name(SERVICE)).unwrap());
    let (restarted, restarted_calls) = serve_light(&address, 7.0);
    assert_eq!(
        readings(&events)[0][0],
        7.0,
        "the restarted process's level, no error"
    );
    assert_eq!(*restarted_calls.lock().unwrap(), ["ClaimLight"]);
    assert!(hub.unsubscribe(light));
    assert!(hub.idle());

    // Every start places arrival times, as time since boot, with the backend's anchor (the
    // process's one, from `Linux::default`): a sensor that starts again, as on resume, stays on it.
    let start = boot_ns();
    let owner_wait = Duration::from_millis(500);
    let anchored = Linux {
        owner_wait,
        anchor: Anchor {
            boot_ns: start,
            epoch_ms: 0.0,
        },
    };
    let mut light = None;
    for _ in 0..2 {
        if let Some(id) = light {
            assert!(hub.unsubscribe(id));
        }
        light = Some(hub.subscribe(&anchored, Kind::Light, 1000, 0).unwrap());
        let (time, values) = timed_readings(&events)[0];
        let elapsed = (boot_ns() - start) as f64 / 1e6;
        assert_eq!(values[0], 7.0);
        assert!(
            (0.0..=elapsed).contains(&time),
            "a reading at {time} ms on an anchor read {elapsed} ms ago"
        );
    }
    let light = light.unwrap();

    // Nothing takes the name within the wait: the subscription ends with the reason, then.
    let released = Instant::now();
    assert!(async_io::block_on(restarted.release_name(SERVICE)).unwrap());
    let (channel, bytes) = events
        .recv_timeout(Duration::from_secs(10))
        .expect("the error within 10 s");
    assert!(
        released.elapsed() >= owner_wait,
        "the error came {:?} after the name was released",
        released.elapsed()
    );
    assert_eq!(channel, "sensors.error");
    assert_eq!(u32::from_le_bytes(bytes[..4].try_into().unwrap()), light);
    assert_eq!(&bytes[4..], b"iio-sensor-proxy went away");
}

/// A fake iio-sensor-proxy with a light at `level`, served as `serve` does, and its calls.
fn serve_light(address: &str, level: f64) -> (zbus::Connection, Arc<Mutex<Vec<&'static str>>>) {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let server = serve(
        address,
        FakeProxy {
            light: level,
            orientation: "normal".into(),
            calls: calls.clone(),
        },
    );
    (server, calls)
}

/// Serves `fake` on the bus at `address` under iio-sensor-proxy's name, taking it from its
/// owner (zbus asks with ReplaceExisting, AllowReplacement and DoNotQueue).
fn serve(address: &str, fake: FakeProxy) -> zbus::Connection {
    async_io::block_on(async {
        zbus::connection::Builder::address(address)?
            .name(SERVICE)?
            .serve_at(PATH, fake)?
            .build()
            .await
    })
    .unwrap()
}

#[test]
fn orientation_names_map_to_screen_codes() {
    assert_eq!(screen_orientation("normal"), screen::NORMAL);
    assert_eq!(screen_orientation("bottom-up"), screen::UPSIDE_DOWN);
    assert_eq!(screen_orientation("left-up"), screen::LEFT_UP);
    assert_eq!(screen_orientation("right-up"), screen::RIGHT_UP);
    assert_eq!(screen_orientation("undefined"), screen::UNKNOWN);
}
