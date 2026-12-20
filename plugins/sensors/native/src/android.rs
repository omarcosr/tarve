//! Android: the NDK's sensor manager (libandroid's ASensorManager, the native side of
//! android.hardware.SensorManager), which needs no JNI or activity. Each started kind gets a
//! thread with its own looper and an event queue registered for the kind's default sensor; the
//! thread ends when the kind stops. The sensor may hold readings back for the shortest batch time
//! subscribed (hardware batching). Readings keep the sensor's own clock (time since boot), placed
//! on the wall clock once per process (crate::boot_clock). The step counter needs
//! ACTIVITY_RECOGNITION from Android 10 (API 29): availability names it, and the TypeScript side
//! asks for it through the app's permission flow before subscribing.

use crate::boot_clock::Anchor;
use crate::hub::{Backend, Rate, Reading, Sink, Stream};
use crate::kind::{ALL, Info, Kind};
use ndk_sys as ndk;
use std::ffi::{CStr, CString, c_char, c_int};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock, mpsc};
use std::thread::JoinHandle;

pub struct Android;

/// The fastest period Android 12+ gives apps without HIGH_SAMPLING_RATE_SENSORS (200 Hz).
const FASTEST_US: i32 = 5_000;
const QUEUE_IDENT: c_int = 1;
/// Android 10, from which the step counter needs ACTIVITY_RECOGNITION.
const ACTIVITY_RECOGNITION_API: i32 = 29;

fn sensor_type(kind: Kind) -> Result<c_int, String> {
    Ok(match kind {
        Kind::Accelerometer => ndk::ASENSOR_TYPE_ACCELEROMETER,
        Kind::Gyroscope => ndk::ASENSOR_TYPE_GYROSCOPE,
        Kind::Magnetometer => ndk::ASENSOR_TYPE_MAGNETIC_FIELD,
        Kind::Light => ndk::ASENSOR_TYPE_LIGHT,
        Kind::Orientation => ndk::ASENSOR_TYPE_ROTATION_VECTOR,
        Kind::Proximity => ndk::ASENSOR_TYPE_PROXIMITY,
        Kind::StepCounter => ndk::ASENSOR_TYPE_STEP_COUNTER,
        Kind::Compass => {
            return Err(
                "Android has no compass sensor: orientation gives the heading (360 - alpha)".into(),
            );
        }
        Kind::ScreenOrientation => {
            return Err(
                "Android reports the screen's rotation through the display, not a sensor".into(),
            );
        }
    })
}

fn sensor_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Orientation => "rotation vector",
        Kind::StepCounter => "step counter",
        Kind::Light => "light",
        _ => kind.name(),
    }
}

#[derive(Clone, Copy)]
struct Manager(usize);

impl Manager {
    fn get(self) -> *mut ndk::ASensorManager {
        self.0 as *mut ndk::ASensorManager
    }
}

fn manager() -> Result<Manager, String> {
    static MANAGER: OnceLock<usize> = OnceLock::new();
    let manager = *MANAGER.get_or_init(|| {
        // The app's main process is named after its package.
        let cmdline = std::fs::read("/proc/self/cmdline").unwrap_or_default();
        let name = cmdline.split(|byte| *byte == 0).next().unwrap_or_default();
        let package = CString::new(name).unwrap_or_default();
        // SAFETY: a NUL-terminated package name; the manager lives as long as the process.
        unsafe { ndk::ASensorManager_getInstanceForPackage(package.as_ptr()) as usize }
    });
    if manager == 0 {
        return Err("Android's sensor manager is not available".into());
    }
    Ok(Manager(manager))
}

fn api_level() -> i32 {
    // PROP_VALUE_MAX.
    let mut value: [c_char; 92] = [0; 92];
    // SAFETY: a NUL-terminated name and PROP_VALUE_MAX bytes for the value.
    let length = unsafe {
        libc::__system_property_get(c"ro.build.version.sdk".as_ptr(), value.as_mut_ptr())
    };
    if length <= 0 {
        return 0;
    }
    // SAFETY: __system_property_get NUL-terminates the value.
    let value = unsafe { CStr::from_ptr(value.as_ptr()) };
    value
        .to_str()
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(0)
}

fn default_sensor(manager: Manager, kind: Kind) -> Result<*const ndk::ASensor, String> {
    let sensor_type = sensor_type(kind)?;
    // SAFETY: a live manager; the sensor lives as long as it.
    let sensor = unsafe { ndk::ASensorManager_getDefaultSensor(manager.get(), sensor_type) };
    if sensor.is_null() {
        return Err(format!("this device has no {} sensor", sensor_name(kind)));
    }
    Ok(sensor)
}

fn text(value: *const c_char) -> Option<String> {
    // SAFETY: the NDK returns null or a NUL-terminated string that lives as long as the sensor.
    (!value.is_null()).then(|| {
        unsafe { CStr::from_ptr(value) }
            .to_string_lossy()
            .into_owned()
    })
}

/// The sampling period to ask for: the interval, but not faster than the sensor or than apps get.
fn period(sensor: *const ndk::ASensor, interval_us: u32) -> i32 {
    // SAFETY: a sensor from ASensorManager_getDefaultSensor.
    let fastest = unsafe { ndk::ASensor_getMinDelay(sensor) }.max(FASTEST_US);
    i32::try_from(interval_us).unwrap_or(i32::MAX).max(fastest)
}

/// How long the sensor may hold readings back: none for a sensor without a hardware queue to
/// batch in, whose registration Android refuses with any (its fused sensors, -EINVAL).
fn latency(sensor: *const ndk::ASensor, latency_us: u32) -> i64 {
    // SAFETY: a sensor from ASensorManager_getDefaultSensor.
    let batches = unsafe { ndk::ASensor_getFifoMaxEventCount(sensor) } > 0;
    if batches { i64::from(latency_us) } else { 0 }
}

impl Backend for Android {
    fn availability(&self) -> Vec<(Kind, Info)> {
        let manager = manager();
        ALL.iter()
            .map(|&kind| {
                let sensor = manager
                    .clone()
                    .and_then(|manager| default_sensor(manager, kind));
                let info = match sensor {
                    Err(reason) => Info::unavailable(reason),
                    Ok(sensor) => {
                        // SAFETY: a sensor from ASensorManager_getDefaultSensor.
                        let (name, vendor, min_delay) = unsafe {
                            (
                                text(ndk::ASensor_getName(sensor)),
                                text(ndk::ASensor_getVendor(sensor)),
                                ndk::ASensor_getMinDelay(sensor),
                            )
                        };
                        Info {
                            name,
                            vendor,
                            // On-change sensors have no minimum delay.
                            max_rate_hz: (min_delay > 0)
                                .then(|| 1e6 / f64::from(min_delay.max(FASTEST_US))),
                            permission: self.permission(kind),
                            ..Info::available()
                        }
                    }
                };
                (kind, info)
            })
            .collect()
    }

    fn permission(&self, kind: Kind) -> Option<&'static str> {
        (kind == Kind::StepCounter && api_level() >= ACTIVITY_RECOGNITION_API)
            .then_some("ACTIVITY_RECOGNITION")
    }

    fn start(&self, kind: Kind, rate: Rate, sink: Sink) -> Result<Box<dyn Stream>, String> {
        let manager = manager()?;
        let sensor = default_sensor(manager, kind)?;
        let sensor_type = sensor_type(kind)?;
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = stop.clone();
        let (ready, started) = mpsc::channel::<Result<(usize, usize), String>>();
        let failing = sink.clone();
        let thread = std::thread::Builder::new()
            .name("tarve-sensors".into())
            .spawn(move || {
                // SAFETY: this thread's own looper, and a queue attached to it.
                unsafe {
                    // The queue has no callback, which the looper must allow: otherwise its fd
                    // is never added, and ASensorManager_createEventQueue does not say so.
                    let looper =
                        ndk::ALooper_prepare(ndk::ALOOPER_PREPARE_ALLOW_NON_CALLBACKS as c_int);
                    ndk::ALooper_acquire(looper);
                    let queue = ndk::ASensorManager_createEventQueue(
                        manager.get(),
                        looper,
                        QUEUE_IDENT,
                        None,
                        std::ptr::null_mut(),
                    );
                    if queue.is_null() {
                        ndk::ALooper_release(looper);
                        let _ = ready.send(Err("Android gave no sensor event queue".into()));
                        return;
                    }
                    let _ = ready.send(Ok((looper as usize, queue as usize)));
                    read_events(kind, sensor_type, queue, &stopping, &sink);
                }
            })
            .map_err(|error| format!("cannot start the sensor thread: {error}"))?;
        let (looper, queue) = match started.recv() {
            Ok(Ok(handles)) => handles,
            Ok(Err(error)) => {
                let _ = thread.join();
                return Err(error);
            }
            Err(_) => {
                let _ = thread.join();
                return Err("the sensor thread ended".into());
            }
        };
        let stream = AndroidStream {
            manager,
            sensor: sensor as usize,
            looper,
            queue,
            stop,
            thread: Some(thread),
            rate,
            kind,
            sink: failing,
        };
        let status = stream.register();
        if status < 0 {
            return Err(format!(
                "Android refused to start the {} sensor ({status})",
                sensor_name(kind)
            ));
        }
        Ok(Box::new(stream))
    }
}

/// Reads the queue until the stream stops.
///
/// # Safety
/// `queue` is attached to this thread's looper.
unsafe fn read_events(
    kind: Kind,
    sensor_type: c_int,
    queue: *mut ndk::ASensorEventQueue,
    stop: &AtomicBool,
    sink: &Sink,
) {
    // SAFETY: ASensorEvent is plain data.
    let mut events: [ndk::ASensorEvent; 16] = unsafe { std::mem::zeroed() };
    let anchor = Anchor::process();
    while !stop.load(Ordering::Acquire) {
        // SAFETY: this thread's looper; a wake (the stream stopping) returns ALOOPER_POLL_WAKE.
        let ident = unsafe {
            ndk::ALooper_pollOnce(
                -1,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if ident == ndk::ALOOPER_POLL_ERROR {
            sink.fail("Android's sensor event loop failed");
            return;
        }
        if ident != QUEUE_IDENT {
            continue;
        }
        loop {
            // SAFETY: room for `events.len()` events.
            let count = unsafe {
                ndk::ASensorEventQueue_getEvents(queue, events.as_mut_ptr(), events.len())
            };
            if count <= 0 {
                break;
            }
            for event in &events[..count as usize] {
                if event.type_ == sensor_type {
                    sink.push(Reading {
                        time: anchor.epoch_ms(event.timestamp),
                        values: values(kind, event),
                    });
                }
            }
        }
    }
}

fn values(kind: Kind, event: &ndk::ASensorEvent) -> [f64; 4] {
    // SAFETY: the event of this kind's sensor type: float data, or the step count.
    let data = unsafe { event.__bindgen_anon_1.__bindgen_anon_1.data };
    let value = |index: usize| f64::from(data[index]);
    match kind {
        // The NDK does not give the proximity sensor's maximum range, which tells near from far.
        Kind::Proximity => [value(0), f64::NAN, 0.0, 0.0],
        Kind::StepCounter => {
            // SAFETY: a step counter event.
            let steps = unsafe { event.__bindgen_anon_1.u64_.step_counter };
            [steps as f64, 0.0, 0.0, 0.0]
        }
        Kind::Light => [value(0), 0.0, 0.0, 0.0],
        // Rotation vector: x, y, z, then w (always present since Android 4.3).
        Kind::Orientation => [value(0), value(1), value(2), value(3)],
        _ => [value(0), value(1), value(2), 0.0],
    }
}

struct AndroidStream {
    manager: Manager,
    sensor: usize,
    looper: usize,
    queue: usize,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    rate: Rate,
    kind: Kind,
    /// Where a sensor Android will not register again ends its subscriptions.
    sink: Sink,
}

impl AndroidStream {
    fn queue(&self) -> *mut ndk::ASensorEventQueue {
        self.queue as *mut ndk::ASensorEventQueue
    }

    fn sensor(&self) -> *const ndk::ASensor {
        self.sensor as *const ndk::ASensor
    }

    /// Registers the sensor at the stream's rate; a negative status when Android refuses.
    fn register(&self) -> c_int {
        // SAFETY: the stream's queue and sensor; registration is thread-safe.
        unsafe {
            ndk::ASensorEventQueue_registerSensor(
                self.queue(),
                self.sensor(),
                period(self.sensor(), self.rate.interval_us),
                latency(self.sensor(), self.rate.latency_us),
            )
        }
    }
}

impl Stream for AndroidStream {
    fn set_rate(&mut self, rate: Rate) {
        let latency_changed =
            latency(self.sensor(), rate.latency_us) != latency(self.sensor(), self.rate.latency_us);
        self.rate = rate;
        if latency_changed {
            // Only a new registration changes how long the sensor may hold readings back.
            // SAFETY: the stream's queue and its registered sensor.
            unsafe { ndk::ASensorEventQueue_disableSensor(self.queue(), self.sensor()) };
            let status = self.register();
            if status < 0 {
                self.sink.fail(&format!(
                    "Android refused to restart the {} sensor at a new rate ({status})",
                    sensor_name(self.kind)
                ));
            }
        } else {
            // SAFETY: the stream's queue and its registered sensor.
            unsafe {
                ndk::ASensorEventQueue_setEventRate(
                    self.queue(),
                    self.sensor(),
                    period(self.sensor(), rate.interval_us),
                )
            };
        }
    }
}

impl Drop for AndroidStream {
    fn drop(&mut self) {
        // SAFETY: the stream's queue, sensor and looper; the queue is destroyed once its
        // thread stopped reading it, then the looper is released.
        unsafe {
            ndk::ASensorEventQueue_disableSensor(self.queue(), self.sensor());
            self.stop.store(true, Ordering::Release);
            ndk::ALooper_wake(self.looper as *mut ndk::ALooper);
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
            ndk::ASensorManager_destroyEventQueue(self.manager.get(), self.queue());
            ndk::ALooper_release(self.looper as *mut ndk::ALooper);
        }
    }
}
