//! Native half of `@tarve/plugin-audio-capture`: microphone capture behind a plain C ABI that the
//! plugin's TypeScript (src/native.ts) opens with `ctx.loadLibrary`. Windows: WASAPI shared mode,
//! event driven. Linux: the PulseAudio client API (PipeWire serves it through pipewire-pulse).
//! Android: AAudio. Every backend's audio thread only copies frames into a lock-free ring; the
//! stream's worker thread feeds them to the same pipeline (pipeline.rs): a native level meter,
//! an optional WAV recorder and a bounded queue that JavaScript drains when the stream's READY
//! notification (`tarve_plugin_emit`) arrives. At most one notification per stream is in flight:
//! the next goes out only after JavaScript read, so a slow consumer drops frames (counted) and
//! nothing grows without bound.
//!
//! Calls return -1 on failure; `ac_error` then gives `{"code","message"}` (and `"path"` when the
//! call left a file to recover).
#![allow(clippy::missing_safety_doc)]

mod fake;
mod pipeline;
mod ring;
mod wav;

#[cfg(target_os = "android")]
mod aaudio;
#[cfg(target_os = "linux")]
mod pulse;
#[cfg(not(any(windows, target_os = "linux", target_os = "android")))]
mod unsupported;
#[cfg(windows)]
mod wasapi;

#[cfg(target_os = "android")]
use aaudio as system;
#[cfg(target_os = "linux")]
use pulse as system;
#[cfg(not(any(windows, target_os = "linux", target_os = "android")))]
use unsupported as system;
#[cfg(windows)]
use wasapi as system;

use pipeline::{Request, Sample, Shared, State, stat};
use std::collections::{HashMap, VecDeque};
use std::ffi::{CStr, c_char};
use std::fmt::Write as _;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};

/// Version of this library's C ABI, checked by src/native.ts.
pub const ABI_VERSION: u32 = 1;

/// Notification kinds: the first byte of every `audioCapture.event` payload, then the stream id (u32 LE).
pub(crate) const READY: u8 = 1;
pub(crate) const DEVICES: u8 = 2;
pub(crate) const ERROR: u8 = 3;
pub(crate) const RECORD_ERROR: u8 = 4;
const CHANNEL: &CStr = c"audioCapture.event";

#[derive(Clone, Debug)]
pub struct Error {
    pub code: &'static str,
    pub message: String,
    /// A file the failed call left for the caller: a finished recording it could not put in place.
    pub path: Option<String>,
}

impl Error {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Error {
            code,
            message: message.into(),
            path: None,
        }
    }

    pub fn kept_at(mut self, path: impl Into<String>) -> Self {
        self.path = Some(path.into());
        self
    }

    pub fn json(&self) -> String {
        let mut out = String::from("{\"code\":");
        json_string(&mut out, self.code);
        out.push_str(",\"message\":");
        json_string(&mut out, &self.message);
        if let Some(path) = &self.path {
            out.push_str(",\"path\":");
            json_string(&mut out, path);
        }
        out.push('}');
        out
    }
}

pub struct DeviceInfo {
    pub id: String,
    pub name: String,
    pub is_default: bool,
    /// 0 when the system does not say (Android).
    pub channels: u16,
    pub rate: u32,
    /// Captures what another device plays (a PulseAudio monitor source).
    pub monitor: bool,
}

/// A backend's open stream; dropping it closes the device.
pub trait Device: Send {
    fn start(&mut self) -> Result<(), Error>;
    /// The device stops delivering; queued frames stay.
    fn pause(&mut self) -> Result<(), Error>;
    fn stop(&mut self) -> Result<(), Error>;
}

pub struct Opened {
    pub device: Box<dyn Device>,
    pub format: pipeline::Format,
    pub latency_frames: u32,
    pub id: String,
    pub name: String,
    /// What the codes the backend passes to `Shared::fault` mean.
    pub fault: fn(i32) -> Error,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Permission {
    Granted = 0,
    Denied = 1,
    /// The system has no answer here (Android asks through the app, see src/index.ts).
    Unknown = 2,
}

struct Stream {
    shared: Arc<Shared>,
    device: Mutex<Option<Box<dyn Device>>>,
    fake: bool,
}

static STREAMS: LazyLock<Mutex<HashMap<u32, Arc<Stream>>>> = LazyLock::new(Default::default);
static NEXT_ID: AtomicU32 = AtomicU32::new(1);
static EMIT: AtomicUsize = AtomicUsize::new(0);
static WATCHING: AtomicBool = AtomicBool::new(false);
/// A DEVICES notification may go out (JavaScript listed the devices since the last one).
static DEVICES_ARMED: AtomicBool = AtomicBool::new(true);

/// The last failed call's error. Calls come from the app's JavaScript thread only.
static LAST_ERROR: Mutex<Option<Error>> = Mutex::new(None);

type Emit = unsafe extern "C" fn(channel: *const c_char, data: *const u8, len: usize) -> i32;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Sends a notification to JavaScript through `tarve_plugin_emit` (from any thread).
pub(crate) fn notify(kind: u8, id: u32, extra: &[u8]) {
    let emit = EMIT.load(Ordering::Acquire);
    if emit == 0 {
        return;
    }
    let mut payload = Vec::with_capacity(5 + extra.len());
    payload.push(kind);
    payload.extend_from_slice(&id.to_le_bytes());
    payload.extend_from_slice(extra);
    // SAFETY: `ac_init` stored the address of a function with this signature.
    let emit: Emit = unsafe { std::mem::transmute::<usize, Emit>(emit) };
    // SAFETY: a NUL-terminated channel and `payload.len()` live bytes, copied by the call.
    unsafe { emit(CHANNEL.as_ptr(), payload.as_ptr(), payload.len()) };
}

/// The system's input devices changed: one DEVICES notification until JavaScript lists them again.
pub(crate) fn devices_changed() {
    if WATCHING.load(Ordering::Acquire) && DEVICES_ARMED.swap(false, Ordering::AcqRel) {
        notify(DEVICES, 0, &[]);
    }
}

fn json_string(out: &mut String, value: &str) {
    out.push('"');
    for character in value.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            control if u32::from(control) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", u32::from(control));
            }
            other => out.push(other),
        }
    }
    out.push('"');
}

fn devices_json(list: &[DeviceInfo]) -> String {
    let mut out = String::from("[");
    for (index, device) in list.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str("{\"id\":");
        json_string(&mut out, &device.id);
        out.push_str(",\"name\":");
        json_string(&mut out, &device.name);
        let _ = write!(out, ",\"isDefault\":{}", device.is_default);
        if device.channels > 0 {
            let _ = write!(
                out,
                ",\"channels\":{},\"sampleRate\":{}",
                device.channels, device.rate
            );
        }
        let _ = write!(
            out,
            ",\"kind\":\"{}\"}}",
            if device.monitor { "monitor" } else { "input" }
        );
    }
    out.push(']');
    out
}

fn guard(call: impl FnOnce() -> Result<i32, Error>) -> i32 {
    let error = match catch_unwind(AssertUnwindSafe(call)) {
        Ok(Ok(value)) => return value,
        Ok(Err(error)) => error,
        Err(_) => Error::new("failed", "Internal error in the audio capture library"),
    };
    *lock(&LAST_ERROR) = Some(error);
    -1
}

/// Copies `text` and a NUL into `out` when it fits in `capacity`; returns the text's length.
unsafe fn write_out(text: &str, out: *mut u8, capacity: u32) -> i32 {
    let bytes = text.as_bytes();
    if !out.is_null() && bytes.len() < capacity as usize {
        // SAFETY: the caller's buffer holds `capacity` bytes.
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), out, bytes.len());
            *out.add(bytes.len()) = 0;
        }
    }
    bytes.len() as i32
}

unsafe fn text<'a>(value: *const c_char, what: &str) -> Result<&'a str, Error> {
    if value.is_null() {
        return Err(Error::new("invalid", format!("{what} is missing")));
    }
    // SAFETY: the caller passes a NUL-terminated string.
    unsafe { CStr::from_ptr(value) }
        .to_str()
        .map_err(|_| Error::new("invalid", format!("{what} is not UTF-8")))
}

unsafe fn stats_out<'a>(stats: *mut f64) -> Result<&'a mut [f64], Error> {
    if stats.is_null() {
        return Err(Error::new("invalid", "stats buffer is missing"));
    }
    // SAFETY: the caller passes a Float64Array of stat::LEN values.
    Ok(unsafe { std::slice::from_raw_parts_mut(stats, stat::LEN) })
}

fn stream(id: u32) -> Result<Arc<Stream>, Error> {
    lock(&STREAMS)
        .get(&id)
        .cloned()
        .ok_or_else(|| Error::new("closed", format!("Audio stream {id} is closed")))
}

fn with_device(
    stream: &Stream,
    call: impl FnOnce(&mut dyn Device) -> Result<(), Error>,
) -> Result<(), Error> {
    match lock(&stream.device).as_mut() {
        Some(device) => call(device.as_mut()),
        None => Err(Error::new("closed", "The audio stream is closed")),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn ac_abi_version() -> u32 {
    ABI_VERSION
}

/// Hands over `tarve_plugin_emit` (`ctx.emitAddress()`); 0 silences notifications.
#[unsafe(no_mangle)]
pub extern "C" fn ac_init(emit: usize) -> i32 {
    EMIT.store(emit, Ordering::Release);
    0
}

/// The backend's name ("wasapi", "pulse", "aaudio", "fake", "unsupported").
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ac_backend(out: *mut u8, capacity: u32) -> i32 {
    let name = if fake::enabled() {
        "fake"
    } else {
        system::NAME
    };
    unsafe { write_out(name, out, capacity) }
}

/// The last error as JSON `{"code","message"}`; 0 when there was none.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ac_error(out: *mut u8, capacity: u32) -> i32 {
    let json = lock(&LAST_ERROR)
        .as_ref()
        .map(Error::json)
        .unwrap_or_default();
    unsafe { write_out(&json, out, capacity) }
}

/// Microphone access: 0 granted, 1 denied by the system (Windows privacy settings), 2 unknown.
#[unsafe(no_mangle)]
pub extern "C" fn ac_permission() -> i32 {
    if fake::enabled() {
        Permission::Granted as i32
    } else {
        system::permission() as i32
    }
}

/// The input devices as a JSON array; returns its length (retry with a larger buffer when it
/// does not fit). Re-arms the DEVICES notification.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ac_devices(out: *mut u8, capacity: u32) -> i32 {
    guard(|| {
        DEVICES_ARMED.store(true, Ordering::Release);
        let list = if fake::enabled() {
            fake::devices()
        } else {
            system::devices()?
        };
        Ok(unsafe { write_out(&devices_json(&list), out, capacity) })
    })
}

/// Starts (1) or stops (0) DEVICES notifications on hot-plug and default-device changes.
#[unsafe(no_mangle)]
pub extern "C" fn ac_watch(on: i32) -> i32 {
    guard(|| {
        if !fake::enabled() {
            system::watch(on != 0)?;
        }
        DEVICES_ARMED.store(true, Ordering::Release);
        WATCHING.store(on != 0, Ordering::Release);
        Ok(0)
    })
}

/// Opens an input device. `device`: an id from `ac_devices`, or "" for the default one.
/// `options` points to five u32: rate, channels, format, batch (frames per batch) and queue
/// (frames held for JavaScript); 0 takes the device's or the default value, `format` 0 is f32 and
/// 1 is i16. (One array rather than five arguments: host FFIs pass at most six in registers.)
/// Writes the negotiated stream as JSON into `out` and returns the stream id.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ac_open(
    device: *const c_char,
    options: *const u32,
    out: *mut u8,
    capacity: u32,
) -> i32 {
    guard(|| {
        let device = unsafe { text(device, "device") }?;
        if options.is_null() {
            return Err(Error::new("format", "missing open options"));
        }
        let [rate, channels, format, batch, queue] =
            unsafe { std::ptr::read_unaligned(options.cast::<[u32; 5]>()) };
        let sample = match format {
            0 => Sample::F32,
            1 => Sample::I16,
            _ => return Err(Error::new("format", "format must be f32 or i16")),
        };
        let nonzero = |value: u32| (value != 0).then_some(value);
        let request = Request {
            device: (!device.is_empty()).then(|| device.to_owned()),
            rate: nonzero(rate),
            channels: nonzero(channels).map(|count| count.min(u32::from(u16::MAX)) as u16),
            sample,
            batch: nonzero(batch),
            queue: nonzero(queue),
        };
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let shared = Arc::new(Shared::new(id));
        let fake = fake::enabled();
        let opened = if fake {
            fake::open(&request)?
        } else {
            system::open(&request, shared.clone())?
        };
        let format = opened.format;
        let mut info = format!("{{\"stream\":{id},\"device\":{{\"id\":");
        json_string(&mut info, &opened.id);
        info.push_str(",\"name\":");
        json_string(&mut info, &opened.name);
        let _ = write!(
            info,
            "}},\"sampleRate\":{},\"channels\":{},\"format\":\"{}\",\"bufferFrames\":{},\"queueFrames\":{},\"latencyMs\":{}}}",
            format.rate,
            format.channels,
            format.sample.name(),
            format.batch,
            format.queue,
            f64::from(opened.latency_frames) * 1000.0 / f64::from(format.rate),
        );
        if info.len() >= capacity as usize {
            return Err(Error::new("invalid", "The open result buffer is too small"));
        }
        shared.configure(format, opened.latency_frames, opened.fault)?;
        unsafe { write_out(&info, out, capacity) };
        let stream = Stream {
            shared,
            device: Mutex::new(Some(opened.device)),
            fake,
        };
        lock(&STREAMS).insert(id, Arc::new(stream));
        Ok(id as i32)
    })
}

/// What READY notifications carry: queued frames (with their levels) and/or levels only.
#[unsafe(no_mangle)]
pub extern "C" fn ac_deliver(id: u32, frames: i32, levels: i32) -> i32 {
    guard(|| {
        stream(id)?.shared.deliver(frames != 0, levels != 0);
        Ok(0)
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn ac_start(id: u32) -> i32 {
    guard(|| {
        let stream = stream(id)?;
        let previous = stream.shared.state();
        match previous {
            State::Running => return Ok(0),
            State::Failed => {
                return Err(stream
                    .shared
                    .error()
                    .unwrap_or_else(|| Error::new("failed", "The stream failed")));
            }
            _ => {}
        }
        stream.shared.set_state(State::Running);
        if let Err(error) = with_device(&stream, |device| device.start()) {
            stream.shared.set_state(previous);
            return Err(error);
        }
        Ok(0)
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn ac_pause(id: u32) -> i32 {
    guard(|| {
        let stream = stream(id)?;
        if stream.shared.state() != State::Running {
            return Ok(0);
        }
        stream.shared.set_state(State::Paused);
        with_device(&stream, |device| device.pause())?;
        // What the device delivered up to now goes out, a partial batch included.
        stream.shared.sync(false);
        Ok(0)
    })
}

/// Stops the device and drops the queued frames (a recording keeps every frame captured);
/// `ac_start` starts again.
#[unsafe(no_mangle)]
pub extern "C" fn ac_stop(id: u32) -> i32 {
    guard(|| {
        let stream = stream(id)?;
        match stream.shared.state() {
            State::Running | State::Paused => {
                stream.shared.set_state(State::Stopped);
                with_device(&stream, |device| device.stop())?;
            }
            State::Opened => stream.shared.set_state(State::Stopped),
            State::Stopped | State::Failed => {}
        }
        stream.shared.sync(true);
        Ok(0)
    })
}

/// Closes the device and finishes a recording in progress.
#[unsafe(no_mangle)]
pub extern "C" fn ac_close(id: u32) -> i32 {
    guard(|| {
        let Some(stream) = lock(&STREAMS).remove(&id) else {
            return Ok(0);
        };
        stream.shared.set_state(State::Stopped);
        let device = lock(&stream.device).take();
        drop(device);
        stream.shared.shutdown();
        if let Some(recorder) = stream.shared.take_recorder() {
            recorder.finish()?;
        }
        Ok(0)
    })
}

/// Moves up to `capacity` bytes of queued frames into `out`, fills `stats` (Float64Array of
/// stat::LEN) and re-arms READY. Returns the bytes written.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ac_read(id: u32, out: *mut u8, capacity: u32, stats: *mut f64) -> i32 {
    guard(|| {
        let stream = stream(id)?;
        let stats = unsafe { stats_out(stats) }?;
        let out: &mut [u8] = if out.is_null() || capacity == 0 {
            &mut []
        } else {
            // SAFETY: the caller's buffer holds `capacity` bytes.
            unsafe { std::slice::from_raw_parts_mut(out, capacity as usize) }
        };
        Ok(stream.shared.read(out, stats) as i32)
    })
}

/// Fills `stats` without reading or resetting the level meter.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ac_stats(id: u32, stats: *mut f64) -> i32 {
    guard(|| {
        let stream = stream(id)?;
        stream.shared.stats(unsafe { stats_out(stats) }?);
        Ok(0)
    })
}

/// Records what the stream captures from now on into a WAV file at `path`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ac_record(id: u32, path: *const c_char) -> i32 {
    guard(|| {
        let stream = stream(id)?;
        let path = unsafe { text(path, "path") }?;
        if stream.shared.recording() {
            return Err(Error::new("busy", "The stream is already recording"));
        }
        let recorder = wav::Recorder::create(path, &stream.shared.format(), id)?;
        stream.shared.record(recorder)?;
        Ok(0)
    })
}

/// Ends the recording with what the device delivered up to now; `result` gets [frames written,
/// frames dropped].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ac_record_stop(id: u32, result: *mut f64) -> i32 {
    guard(|| {
        let stream = stream(id)?;
        stream.shared.sync(false);
        let recorder = stream
            .shared
            .take_recorder()
            .ok_or_else(|| Error::new("invalid", "The stream is not recording"))?;
        let (frames, dropped) = recorder.finish()?;
        if !result.is_null() {
            // SAFETY: the caller passes a Float64Array of two values.
            unsafe {
                *result = frames as f64;
                *result.add(1) = dropped as f64;
            }
        }
        Ok(0)
    })
}

/// Replaces the system backend with fake devices (1) or restores it (0).
#[unsafe(no_mangle)]
pub extern "C" fn ac_fake(on: i32) -> i32 {
    fake::set_enabled(on != 0);
    0
}

/// Feeds `bytes` of interleaved frames to a fake device's stream, as its audio thread would, and
/// returns once the stream's worker took them (and sent what they make due). Returns the frames
/// taken (0 unless the stream is running).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ac_fake_push(id: u32, data: *const u8, bytes: u32) -> i32 {
    guard(|| {
        let stream = stream(id)?;
        if !stream.fake {
            return Err(Error::new(
                "invalid",
                "Only a fake device's stream takes pushed frames",
            ));
        }
        let frame_bytes = stream.shared.format().frame_bytes();
        if !(bytes as usize).is_multiple_of(frame_bytes) || (data.is_null() && bytes > 0) {
            return Err(Error::new(
                "invalid",
                format!("Pushed data must be whole frames of {frame_bytes} bytes"),
            ));
        }
        let data: &[u8] = if bytes == 0 {
            &[]
        } else {
            // SAFETY: the caller passes `bytes` readable bytes.
            unsafe { std::slice::from_raw_parts(data, bytes as usize) }
        };
        let frames = stream.shared.push(data);
        stream.shared.sync(false);
        Ok(frames as i32)
    })
}

/// Fails a fake device's stream as an unplugged device would; returns once the error went out.
#[unsafe(no_mangle)]
pub extern "C" fn ac_fake_fail(id: u32) -> i32 {
    guard(|| {
        let stream = stream(id)?;
        if !stream.fake {
            return Err(Error::new(
                "invalid",
                "Only a fake device's stream can be failed",
            ));
        }
        stream.shared.fail(Error::new(
            "disconnected",
            "The input device was disconnected",
        ));
        stream.shared.sync(false);
        Ok(0)
    })
}

/// Plugs the second fake device in (1) or out (0).
#[unsafe(no_mangle)]
pub extern "C" fn ac_fake_plug(present: i32) -> i32 {
    fake::plug(present != 0);
    0
}

static TEST_EVENTS: Mutex<VecDeque<Vec<u8>>> = Mutex::new(VecDeque::new());

unsafe extern "C" fn test_emit(channel: *const c_char, data: *const u8, len: usize) -> i32 {
    // SAFETY: notify() passes a NUL-terminated channel and `len` live bytes.
    let mut event = unsafe { CStr::from_ptr(channel) }.to_bytes().to_vec();
    event.push(0);
    event.extend_from_slice(unsafe { std::slice::from_raw_parts(data, len) });
    lock(&TEST_EVENTS).push_back(event);
    0
}

/// An emit function that keeps notifications for `ac_test_take` instead of sending them to a
/// Tarve app: unit tests drive the plugin without the runtime.
#[unsafe(no_mangle)]
pub extern "C" fn ac_test_emit_address() -> u64 {
    test_emit as *const () as usize as u64
}

/// The streams open in this library (each holds a device and a worker thread).
#[unsafe(no_mangle)]
pub extern "C" fn ac_test_open_streams() -> i32 {
    lock(&STREAMS).len() as i32
}

/// The oldest kept notification as `channel NUL payload` when it fits in `capacity` (it is then
/// removed); returns its length, 0 when none is kept.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ac_test_take(out: *mut u8, capacity: u32) -> i32 {
    let mut events = lock(&TEST_EVENTS);
    let Some(event) = events.front() else {
        return 0;
    };
    let len = event.len();
    if !out.is_null() && len <= capacity as usize {
        // SAFETY: the caller's buffer holds `capacity` bytes.
        unsafe { std::ptr::copy_nonoverlapping(event.as_ptr(), out, len) };
        events.pop_front();
    }
    len as i32
}
