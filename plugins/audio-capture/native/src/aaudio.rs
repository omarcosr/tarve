//! Android: AAudio (API 26+), data callback on AAudio's own high-priority thread. The system
//! input is the one device listed: AAudio has no enumeration and a USB or Bluetooth microphone
//! is routed to it by Android. A route change (such a microphone plugged in or out) disconnects
//! the stream: it fails with `disconnected` and the device list counts as changed. RECORD_AUDIO
//! comes from the app's permission flow (src/index.ts checks it before opening).

use crate::pipeline::{Format, Request, Sample, Shared};
use crate::{Device, DeviceInfo, Error, Opened, Permission};
use std::ffi::c_void;
use std::sync::Arc;

pub const NAME: &str = "aaudio";
const DEFAULT_ID: &str = "default";

type Stream = c_void;
type Builder = c_void;
type DataCallback = unsafe extern "C" fn(*mut Stream, *mut c_void, *mut c_void, i32) -> i32;
type ErrorCallback = unsafe extern "C" fn(*mut Stream, *mut c_void, i32);

const AAUDIO_OK: i32 = 0;
const AAUDIO_DIRECTION_INPUT: i32 = 1;
const AAUDIO_FORMAT_PCM_I16: i32 = 1;
const AAUDIO_FORMAT_PCM_FLOAT: i32 = 2;
const AAUDIO_SHARING_MODE_SHARED: i32 = 1;
const AAUDIO_PERFORMANCE_MODE_LOW_LATENCY: i32 = 12;
const AAUDIO_CALLBACK_RESULT_CONTINUE: i32 = 0;
const AAUDIO_ERROR_DISCONNECTED: i32 = -899;
const AAUDIO_ERROR_ILLEGAL_ARGUMENT: i32 = -898;
const AAUDIO_ERROR_UNAVAILABLE: i32 = -889;
const AAUDIO_ERROR_INVALID_FORMAT: i32 = -883;
const AAUDIO_ERROR_NO_SERVICE: i32 = -881;
const AAUDIO_ERROR_INVALID_RATE: i32 = -880;
const AAUDIO_STREAM_STATE_STARTED: i32 = 4;
const AAUDIO_STREAM_STATE_PAUSED: i32 = 6;
const AAUDIO_STREAM_STATE_STOPPED: i32 = 10;

#[link(name = "aaudio")]
unsafe extern "C" {
    fn AAudio_createStreamBuilder(builder: *mut *mut Builder) -> i32;
    fn AAudioStreamBuilder_setDirection(builder: *mut Builder, direction: i32);
    fn AAudioStreamBuilder_setSampleRate(builder: *mut Builder, rate: i32);
    fn AAudioStreamBuilder_setChannelCount(builder: *mut Builder, channels: i32);
    fn AAudioStreamBuilder_setFormat(builder: *mut Builder, format: i32);
    fn AAudioStreamBuilder_setSharingMode(builder: *mut Builder, mode: i32);
    fn AAudioStreamBuilder_setPerformanceMode(builder: *mut Builder, mode: i32);
    fn AAudioStreamBuilder_setFramesPerDataCallback(builder: *mut Builder, frames: i32);
    fn AAudioStreamBuilder_setDataCallback(
        builder: *mut Builder,
        callback: DataCallback,
        user: *mut c_void,
    );
    fn AAudioStreamBuilder_setErrorCallback(
        builder: *mut Builder,
        callback: ErrorCallback,
        user: *mut c_void,
    );
    fn AAudioStreamBuilder_openStream(builder: *mut Builder, stream: *mut *mut Stream) -> i32;
    fn AAudioStreamBuilder_delete(builder: *mut Builder) -> i32;
    fn AAudioStream_requestStart(stream: *mut Stream) -> i32;
    fn AAudioStream_requestStop(stream: *mut Stream) -> i32;
    fn AAudioStream_waitForStateChange(
        stream: *mut Stream,
        from: i32,
        next: *mut i32,
        timeout_ns: i64,
    ) -> i32;
    fn AAudioStream_getState(stream: *mut Stream) -> i32;
    fn AAudioStream_close(stream: *mut Stream) -> i32;
    fn AAudioStream_getSampleRate(stream: *mut Stream) -> i32;
    fn AAudioStream_getChannelCount(stream: *mut Stream) -> i32;
    fn AAudioStream_getFormat(stream: *mut Stream) -> i32;
    fn AAudioStream_getBufferSizeInFrames(stream: *mut Stream) -> i32;
    fn AAudioStream_getXRunCount(stream: *mut Stream) -> i32;
    fn AAudio_convertResultToText(result: i32) -> *const std::ffi::c_char;
}

fn failure(result: i32, context: &str) -> Error {
    // SAFETY: a static string for any result code.
    let text =
        unsafe { std::ffi::CStr::from_ptr(AAudio_convertResultToText(result)) }.to_string_lossy();
    let code = match result {
        AAUDIO_ERROR_DISCONNECTED => "disconnected",
        AAUDIO_ERROR_INVALID_FORMAT | AAUDIO_ERROR_INVALID_RATE | AAUDIO_ERROR_ILLEGAL_ARGUMENT => {
            "format"
        }
        AAUDIO_ERROR_UNAVAILABLE | AAUDIO_ERROR_NO_SERVICE => "unavailable",
        _ => "failed",
    };
    Error::new(code, format!("{context}: {text}"))
}

pub fn devices() -> Result<Vec<DeviceInfo>, Error> {
    Ok(vec![DeviceInfo {
        id: DEFAULT_ID.into(),
        name: "Microphone".into(),
        is_default: true,
        channels: 0,
        rate: 0,
        monitor: false,
    }])
}

/// Android routes inputs itself: the one listed device stays; a stream the routing disconnects
/// reports the change (pipeline.rs `report`).
pub fn watch(_on: bool) -> Result<(), Error> {
    Ok(())
}

pub fn permission() -> Permission {
    Permission::Unknown
}

/// What the callbacks reach; boxed so its address stays put for AAudio.
struct Context {
    shared: Arc<Shared>,
    frame_bytes: usize,
    stream: *mut Stream,
    xruns: std::sync::atomic::AtomicI32,
}

struct AAudio {
    context: Box<Context>,
}

// SAFETY: an AAudioStream may be controlled from any thread.
unsafe impl Send for AAudio {}

unsafe extern "C" fn on_data(
    _stream: *mut Stream,
    user: *mut c_void,
    data: *mut c_void,
    frames: i32,
) -> i32 {
    // SAFETY: `user` is the Context, alive until the stream is closed; `data` holds `frames` frames.
    unsafe {
        let context = &*user.cast::<Context>();
        let xruns = AAudioStream_getXRunCount(context.stream);
        if xruns
            > context
                .xruns
                .swap(xruns, std::sync::atomic::Ordering::Relaxed)
        {
            context.shared.glitch();
        }
        let bytes = frames.max(0) as usize * context.frame_bytes;
        context
            .shared
            .push(std::slice::from_raw_parts(data.cast::<u8>(), bytes));
    }
    AAUDIO_CALLBACK_RESULT_CONTINUE
}

/// May run on the data callback's thread: only hands the code over.
unsafe extern "C" fn on_error(_stream: *mut Stream, user: *mut c_void, error: i32) {
    // SAFETY: as on_data. The stream is closed by `ac_close`, never from this callback.
    let context = unsafe { &*user.cast::<Context>() };
    context.shared.fault(error);
}

fn ended(code: i32) -> Error {
    failure(code, "The input stream ended")
}

impl AAudio {
    fn settle(&self, request: i32, from: i32, context: &str) -> Result<(), Error> {
        if request != AAUDIO_OK {
            return Err(failure(request, context));
        }
        let mut next = 0;
        // SAFETY: a live stream; waits at most 2 s for the transition.
        let result = unsafe {
            AAudioStream_waitForStateChange(self.context.stream, from, &mut next, 2_000_000_000)
        };
        if result != AAUDIO_OK {
            return Err(failure(result, context));
        }
        Ok(())
    }
}

impl Device for AAudio {
    fn start(&mut self) -> Result<(), Error> {
        let stream = self.context.stream;
        // SAFETY: a live stream.
        let (request, from) = unsafe {
            (
                AAudioStream_requestStart(stream),
                AAudioStream_getState(stream),
            )
        };
        if from == AAUDIO_STREAM_STATE_STARTED {
            Ok(())
        } else {
            self.settle(request, from, "Starting the input stream")
        }
    }

    fn pause(&mut self) -> Result<(), Error> {
        let stream = self.context.stream;
        // SAFETY: a live stream. Input streams cannot pause: they stop, keeping the queued frames.
        let (request, from) = unsafe {
            (
                AAudioStream_requestStop(stream),
                AAudioStream_getState(stream),
            )
        };
        if from == AAUDIO_STREAM_STATE_STOPPED || from == AAUDIO_STREAM_STATE_PAUSED {
            Ok(())
        } else {
            self.settle(request, from, "Pausing the input stream")
        }
    }

    fn stop(&mut self) -> Result<(), Error> {
        self.pause()
    }
}

impl Drop for AAudio {
    fn drop(&mut self) {
        // SAFETY: closing waits for the callbacks to end; the context outlives it.
        unsafe {
            AAudioStream_requestStop(self.context.stream);
            AAudioStream_close(self.context.stream);
        }
    }
}

pub fn open(request: &Request, shared: Arc<Shared>) -> Result<Opened, Error> {
    if request.device.as_deref().is_some_and(|id| id != DEFAULT_ID) {
        return Err(Error::new(
            "not-found",
            format!(
                "No input device {}",
                request.device.as_deref().unwrap_or_default()
            ),
        ));
    }
    let mut builder = std::ptr::null_mut();
    // SAFETY: the builder is deleted on every path below.
    let result = unsafe { AAudio_createStreamBuilder(&mut builder) };
    if result != AAUDIO_OK {
        return Err(failure(result, "AAudio_createStreamBuilder"));
    }
    let sample = request.sample;
    let mut context = Box::new(Context {
        shared,
        frame_bytes: 0,
        stream: std::ptr::null_mut(),
        xruns: Default::default(),
    });
    let mut stream = std::ptr::null_mut();
    // SAFETY: a live builder; `context` outlives the stream (AAudio owns it as the callbacks' user data).
    let result = unsafe {
        AAudioStreamBuilder_setDirection(builder, AAUDIO_DIRECTION_INPUT);
        AAudioStreamBuilder_setSharingMode(builder, AAUDIO_SHARING_MODE_SHARED);
        AAudioStreamBuilder_setPerformanceMode(builder, AAUDIO_PERFORMANCE_MODE_LOW_LATENCY);
        AAudioStreamBuilder_setFormat(
            builder,
            if sample == Sample::F32 {
                AAUDIO_FORMAT_PCM_FLOAT
            } else {
                AAUDIO_FORMAT_PCM_I16
            },
        );
        if let Some(rate) = request.rate {
            AAudioStreamBuilder_setSampleRate(builder, rate as i32);
        }
        AAudioStreamBuilder_setChannelCount(builder, i32::from(request.channels.unwrap_or(1)));
        if let Some(batch) = request.batch {
            AAudioStreamBuilder_setFramesPerDataCallback(builder, batch as i32);
        }
        let user = (&raw mut *context).cast::<c_void>();
        AAudioStreamBuilder_setDataCallback(builder, on_data, user);
        AAudioStreamBuilder_setErrorCallback(builder, on_error, user);
        let result = AAudioStreamBuilder_openStream(builder, &mut stream);
        AAudioStreamBuilder_delete(builder);
        result
    };
    if result != AAUDIO_OK {
        return Err(failure(result, "Opening the microphone"));
    }
    context.stream = stream;
    // SAFETY: the open stream.
    let (rate, channels, format, buffer) = unsafe {
        (
            AAudioStream_getSampleRate(stream) as u32,
            AAudioStream_getChannelCount(stream) as u16,
            AAudioStream_getFormat(stream),
            AAudioStream_getBufferSizeInFrames(stream).max(0) as u32,
        )
    };
    let device = AAudio { context };
    let delivered = if format == AAUDIO_FORMAT_PCM_FLOAT {
        Sample::F32
    } else {
        Sample::I16
    };
    if delivered != sample {
        return Err(Error::new(
            "format",
            format!("The microphone delivers {} only", delivered.name()),
        ));
    }
    let format: Format = request.format(rate, channels)?;
    if format.rate != rate || format.channels != channels {
        return Err(Error::new(
            "format",
            format!(
                "The microphone runs at {rate} Hz with {channels} channel(s), not {} Hz with {}",
                format.rate, format.channels
            ),
        ));
    }
    let mut device = device;
    device.context.frame_bytes = format.frame_bytes();
    Ok(Opened {
        device: Box::new(device),
        format,
        latency_frames: buffer,
        id: DEFAULT_ID.into(),
        name: "Microphone".into(),
        fault: ended,
    })
}
