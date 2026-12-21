//! Native half of `@tarve/plugin-video-render`: the OS video encoders and decoders behind a C ABI
//! the plugin opens with `ctx.loadLibrary` (bun:ffi, node:ffi or txiki.js' tjs:ffi). Windows uses
//! Media Foundation (a sink writer for H.264 in MP4, a source reader to decode); Linux uses
//! GStreamer, opened at run time (appsrc ! encoder ! muxer, decodebin ! appsink). No Tarve crate
//! is linked: the library only depends on the C ABI it exports.
//!
//! An encoder takes RGBA frames on the caller's thread and encodes them on a thread of its own,
//! so the next frame is drawn while this one is encoded.

use std::ffi::{c_char, CStr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, sync_channel, Receiver, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

#[cfg(any(test, windows, target_os = "linux"))]
mod convert;
#[cfg(target_os = "linux")]
mod gstreamer;
#[cfg(windows)]
mod media_foundation;

/// Version of this library's C ABI, checked by the TypeScript wrapper (src/native.ts).
pub const ABI_VERSION: u32 = 1;

/// Frames waiting for the encoder thread: the caller blocks in `vr_encoder_write` beyond them.
const QUEUE: usize = 2;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Container {
    Mp4,
    Webm,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Codec {
    H264,
    Vp9,
    Vp8,
}

/// What a video file is written as.
#[derive(Clone, Debug)]
pub struct Settings {
    pub path: String,
    pub container: Container,
    pub codec: Codec,
    pub width: u32,
    pub height: u32,
    pub fps_num: u32,
    pub fps_den: u32,
    /// Bits per second.
    pub bitrate: u32,
}

impl Settings {
    /// When frame `index` starts, in units of `1 / scale` s, rounded down: frames land on their exact times.
    pub fn frame_time(&self, index: u64, scale: u64) -> u64 {
        (u128::from(index) * u128::from(scale) * u128::from(self.fps_den)
            / u128::from(self.fps_num)) as u64
    }

    fn validate(&self) -> Result<(), String> {
        if self.width < 2 || self.height < 2 || self.width % 2 == 1 || self.height % 2 == 1 {
            return Err(format!(
                "the frame must be at least 2x2 and even ({}x{})",
                self.width, self.height
            ));
        }
        if self.width > 4096 || self.height > 4096 {
            return Err(format!(
                "the frame is at most 4096x4096 ({}x{})",
                self.width, self.height
            ));
        }
        if self.fps_num == 0 || self.fps_den == 0 {
            return Err("the frame rate is zero".into());
        }
        if self.bitrate == 0 {
            return Err("the bitrate is zero".into());
        }
        if (self.container == Container::Mp4) != (self.codec == Codec::H264) {
            return Err("H.264 goes in MP4, VP9 and VP8 in WebM".into());
        }
        Ok(())
    }

    pub fn frame_bytes(&self) -> usize {
        self.width as usize * self.height as usize * 4
    }
}

/// A platform encoder, made and driven on the encoder's thread.
pub trait Backend {
    /// What encodes: a GStreamer element, a Media Foundation transform's name.
    fn element(&self) -> String;
    /// Encodes frame `index` (top-down RGBA).
    fn write(&mut self, rgba: &[u8], index: u64) -> Result<(), String>;
    /// Ends the stream and completes the file.
    fn finish(self: Box<Self>) -> Result<(), String>;
}

/// A platform decoder: frames of a file in order, as RGBA.
pub trait FrameReader {
    fn size(&self) -> (u32, u32);
    /// Fills `rgba` (width × height × 4) with the next frame and returns its time in seconds;
    /// `None` at the end of the stream.
    fn read(&mut self, rgba: &mut [u8]) -> Result<Option<f64>, String>;
}

#[cfg(windows)]
fn open_backend(settings: &Settings) -> Result<Box<dyn Backend>, String> {
    media_foundation::Encoder::open(settings).map(|encoder| Box::new(encoder) as Box<dyn Backend>)
}

#[cfg(target_os = "linux")]
fn open_backend(settings: &Settings) -> Result<Box<dyn Backend>, String> {
    gstreamer::Encoder::open(settings).map(|encoder| Box::new(encoder) as Box<dyn Backend>)
}

#[cfg(not(any(windows, target_os = "linux")))]
fn open_backend(_settings: &Settings) -> Result<Box<dyn Backend>, String> {
    Err(UNSUPPORTED.into())
}

#[cfg(windows)]
fn open_reader(path: &str) -> Result<Box<dyn FrameReader>, String> {
    media_foundation::Decoder::open(path).map(|decoder| Box::new(decoder) as Box<dyn FrameReader>)
}

#[cfg(target_os = "linux")]
fn open_reader(path: &str) -> Result<Box<dyn FrameReader>, String> {
    gstreamer::Decoder::open(path).map(|decoder| Box::new(decoder) as Box<dyn FrameReader>)
}

#[cfg(not(any(windows, target_os = "linux")))]
fn open_reader(_path: &str) -> Result<Box<dyn FrameReader>, String> {
    Err(UNSUPPORTED.into())
}

#[cfg(windows)]
fn probe() -> String {
    media_foundation::probe()
}

#[cfg(target_os = "linux")]
fn probe() -> String {
    gstreamer::probe()
}

#[cfg(not(any(windows, target_os = "linux")))]
const UNSUPPORTED: &str = "this platform has no video encoder here: Windows and Linux do";

#[cfg(not(any(windows, target_os = "linux")))]
fn probe() -> String {
    format!(
        r#"{{"backend":"none","error":{}}}"#,
        json_string(UNSUPPORTED)
    )
}

/// `text` as a JSON string literal.
pub fn json_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A probe's JSON: the backend, its version, its error or the formats it writes.
pub fn probe_json(
    backend: &str,
    version: Option<&str>,
    result: Result<Vec<(Container, Codec, String)>, String>,
) -> String {
    let mut out = format!(r#"{{"backend":{}"#, json_string(backend));
    if let Some(version) = version {
        out.push_str(&format!(r#","version":{}"#, json_string(version)));
    }
    match result {
        Err(error) => out.push_str(&format!(r#","error":{}"#, json_string(&error))),
        Ok(formats) => {
            let formats: Vec<String> = formats
                .iter()
                .map(|(container, codec, element)| {
                    format!(
                        r#"{{"container":"{}","codec":"{}","element":{}}}"#,
                        match container {
                            Container::Mp4 => "mp4",
                            Container::Webm => "webm",
                        },
                        match codec {
                            Codec::H264 => "h264",
                            Codec::Vp9 => "vp9",
                            Codec::Vp8 => "vp8",
                        },
                        json_string(element)
                    )
                })
                .collect();
            out.push_str(&format!(r#","formats":[{}]"#, formats.join(",")));
        }
    }
    out.push('}');
    out
}

/// An encoder: frames go through a bounded queue to the thread that owns the backend. That
/// thread also opens it (Media Foundation's hardware encoders take a second or more), while the
/// caller draws its first frames; a backend that fails to open fails the next write.
pub struct Encoder {
    frames: Option<SyncSender<Vec<u8>>>,
    /// Frame buffers the thread is done with, reused by the next writes.
    spare: Arc<Mutex<Vec<Vec<u8>>>>,
    failure: Arc<Mutex<Option<String>>>,
    aborted: Arc<AtomicBool>,
    worker: Option<JoinHandle<Result<(), String>>>,
    /// The backend's element once it opened (`None` when it failed); `opened` until then.
    element: Option<Option<String>>,
    opened: Receiver<String>,
    frame_bytes: usize,
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn panic_message(panic: Box<dyn std::any::Any + Send>) -> String {
    let message = panic
        .downcast_ref::<&str>()
        .map(|text| (*text).to_string())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown panic".into());
    format!("the encoder thread panicked: {message}")
}

impl Encoder {
    pub fn open(settings: Settings) -> Result<Self, String> {
        settings.validate()?;
        let frame_bytes = settings.frame_bytes();
        let (frames, queue) = sync_channel::<Vec<u8>>(QUEUE);
        let (opened, open_result) = channel::<String>();
        let spare = Arc::new(Mutex::new(Vec::new()));
        let failure = Arc::new(Mutex::new(None));
        let aborted = Arc::new(AtomicBool::new(false));
        let worker = {
            let (spare, failure, aborted) = (spare.clone(), failure.clone(), aborted.clone());
            std::thread::Builder::new()
                .name("tarve-video-encoder".into())
                .spawn(move || {
                    let mut backend = match open_backend(&settings) {
                        Ok(backend) => backend,
                        Err(error) => {
                            *lock(&failure) = Some(error.clone());
                            return Err(error);
                        }
                    };
                    let _ = opened.send(backend.element());
                    for (index, frame) in queue.iter().enumerate() {
                        if aborted.load(Ordering::Relaxed) {
                            return Ok(());
                        }
                        if let Err(error) = backend.write(&frame, index as u64) {
                            *lock(&failure) = Some(error.clone());
                            return Err(error);
                        }
                        lock(&spare).push(frame);
                    }
                    if aborted.load(Ordering::Relaxed) {
                        return Ok(());
                    }
                    backend.finish()
                })
                .map_err(|error| format!("cannot start the encoder thread: {error}"))?
        };
        Ok(Self {
            frames: Some(frames),
            spare,
            failure,
            aborted,
            worker: Some(worker),
            element: None,
            opened: open_result,
            frame_bytes,
        })
    }

    /// What encodes, once the backend opened (waits for it); `None` when it failed to.
    pub fn element(&mut self) -> Option<&str> {
        if self.element.is_none() {
            self.element = Some(self.opened.recv().ok());
        }
        self.element.as_ref().and_then(|element| element.as_deref())
    }

    /// The thread's failure, once it failed.
    pub fn failure(&self) -> Option<String> {
        lock(&self.failure).clone()
    }

    /// Queues a frame; blocks while the queue is full.
    pub fn write(&mut self, rgba: &[u8]) -> Result<(), String> {
        if rgba.len() != self.frame_bytes {
            return Err(format!(
                "a frame is {} bytes of RGBA, got {}",
                self.frame_bytes,
                rgba.len()
            ));
        }
        if let Some(error) = self.failure() {
            return Err(error);
        }
        let frames = self.frames.as_ref().ok_or("the encoder is finished")?;
        let mut frame = lock(&self.spare).pop().unwrap_or_default();
        frame.clear();
        frame.extend_from_slice(rgba);
        frames.send(frame).map_err(|_| {
            self.failure()
                .unwrap_or_else(|| "the encoder thread stopped".into())
        })
    }

    fn join(&mut self) -> Result<(), String> {
        self.frames = None;
        match self.worker.take() {
            Some(worker) => worker.join().map_err(panic_message)?,
            None => Ok(()),
        }
    }

    /// Ends the stream and waits until the file is complete.
    pub fn finish(mut self) -> Result<(), String> {
        self.join()
    }

    /// Stops without completing the file.
    pub fn abort(mut self) {
        self.aborted.store(true, Ordering::Relaxed);
        let _ = self.join();
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        if self.worker.is_some() {
            self.aborted.store(true, Ordering::Relaxed);
            let _ = self.join();
        }
    }
}

/// A decoder and its last failure.
pub struct Decoder {
    reader: Box<dyn FrameReader>,
    failure: String,
}

// ---- C ABI ------------------------------------------------------------------------------------

/// Copies `text` into `out` with a NUL after it, cut short (on a character boundary) to fit `capacity`.
unsafe fn write_c_string(text: &str, out: *mut u8, capacity: u32) {
    if out.is_null() || capacity == 0 {
        return;
    }
    let mut length = text.len().min(capacity as usize - 1);
    while !text.is_char_boundary(length) {
        length -= 1;
    }
    std::ptr::copy_nonoverlapping(text.as_ptr(), out, length);
    *out.add(length) = 0;
}

/// Copies `text` into `out` when it fits and returns its length: the caller asks again with room for it.
unsafe fn write_sized(text: &str, out: *mut u8, capacity: u32) -> i32 {
    if !out.is_null() && text.len() <= capacity as usize {
        std::ptr::copy_nonoverlapping(text.as_ptr(), out, text.len());
    }
    i32::try_from(text.len()).unwrap_or(i32::MAX)
}

unsafe fn path_arg(path: *const c_char) -> Result<String, String> {
    if path.is_null() {
        return Err("no path".into());
    }
    CStr::from_ptr(path)
        .to_str()
        .map(str::to_string)
        .map_err(|_| "the path is not UTF-8".into())
}

#[no_mangle]
pub extern "C" fn vr_abi_version() -> u32 {
    ABI_VERSION
}

/// The OS encoder's JSON report (backend, version, error or formats), in `out` when it fits; returns its length.
///
/// # Safety
/// `out` points to `capacity` writable bytes, or is null.
#[no_mangle]
pub unsafe extern "C" fn vr_probe(out: *mut u8, capacity: u32) -> i32 {
    write_sized(&probe(), out, capacity)
}

/// Opens an encoder writing `path`. `container`: 0 MP4, 1 WebM; `codec`: 0 H.264, 1 VP9, 2 VP8.
/// Returns its handle, or null with the reason in `error` (invalid settings). The platform
/// encoder opens on the encoder's thread: when it cannot, the next write or the finish fails.
///
/// # Safety
/// `path` is a NUL-terminated string; `error` points to `error_capacity` writable bytes, or is null.
#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn vr_encoder_open(
    path: *const c_char,
    container: u32,
    codec: u32,
    width: u32,
    height: u32,
    fps_num: u32,
    fps_den: u32,
    bitrate: u32,
    error: *mut u8,
    error_capacity: u32,
) -> *mut Encoder {
    let settings = (|| {
        Ok::<_, String>(Settings {
            path: path_arg(path)?,
            container: match container {
                0 => Container::Mp4,
                1 => Container::Webm,
                other => return Err(format!("unknown container {other}")),
            },
            codec: match codec {
                0 => Codec::H264,
                1 => Codec::Vp9,
                2 => Codec::Vp8,
                other => return Err(format!("unknown codec {other}")),
            },
            width,
            height,
            fps_num,
            fps_den,
            bitrate,
        })
    })();
    match settings.and_then(Encoder::open) {
        Ok(encoder) => Box::into_raw(Box::new(encoder)),
        Err(message) => {
            write_c_string(&message, error, error_capacity);
            std::ptr::null_mut()
        }
    }
}

/// What encodes, once the encoder opened (waits for it), in `out` when it fits; returns its
/// length, or -1 when it failed to open (`vr_encoder_error` says why).
///
/// # Safety
/// `encoder` came from `vr_encoder_open` and is still open; `out` points to `capacity` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn vr_encoder_element(
    encoder: *mut Encoder,
    out: *mut u8,
    capacity: u32,
) -> i32 {
    match encoder.as_mut().and_then(Encoder::element) {
        Some(element) => write_sized(element, out, capacity),
        None => -1,
    }
}

/// Queues one frame (`length` = width × height × 4 bytes of top-down RGBA). 0, or -1 when the
/// encoder failed (`vr_encoder_error` says why).
///
/// # Safety
/// `encoder` came from `vr_encoder_open` and is still open; `rgba` points to `length` bytes.
#[no_mangle]
pub unsafe extern "C" fn vr_encoder_write(
    encoder: *mut Encoder,
    rgba: *const u8,
    length: u32,
) -> i32 {
    let Some(encoder) = encoder.as_mut() else {
        return -1;
    };
    if rgba.is_null() {
        *lock(&encoder.failure) = Some("no frame".into());
        return -1;
    }
    match encoder.write(std::slice::from_raw_parts(rgba, length as usize)) {
        Ok(()) => 0,
        Err(error) => {
            lock(&encoder.failure).get_or_insert(error);
            -1
        }
    }
}

/// Why the encoder failed (in `out` when it fits); returns its length.
///
/// # Safety
/// `encoder` came from `vr_encoder_open` and is still open; `out` points to `capacity` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn vr_encoder_error(
    encoder: *const Encoder,
    out: *mut u8,
    capacity: u32,
) -> i32 {
    match encoder.as_ref() {
        Some(encoder) => write_sized(
            &encoder.failure().unwrap_or_else(|| "no error".into()),
            out,
            capacity,
        ),
        None => -1,
    }
}

/// Ends the stream, waits until the file is complete and frees the encoder. 0, or -1 with the reason in `error`.
///
/// # Safety
/// `encoder` came from `vr_encoder_open` and is not used again; `error` points to `error_capacity` bytes.
#[no_mangle]
pub unsafe extern "C" fn vr_encoder_finish(
    encoder: *mut Encoder,
    error: *mut u8,
    error_capacity: u32,
) -> i32 {
    if encoder.is_null() {
        write_c_string("no encoder", error, error_capacity);
        return -1;
    }
    match Box::from_raw(encoder).finish() {
        Ok(()) => 0,
        Err(message) => {
            write_c_string(&message, error, error_capacity);
            -1
        }
    }
}

/// Stops without completing the file and frees the encoder.
///
/// # Safety
/// `encoder` came from `vr_encoder_open` and is not used again.
#[no_mangle]
pub unsafe extern "C" fn vr_encoder_abort(encoder: *mut Encoder) {
    if !encoder.is_null() {
        Box::from_raw(encoder).abort();
    }
}

/// Opens `path` to read its video frames; writes their width and height to `size` (2 × u32).
/// Returns the decoder, or null with the reason in `error`.
///
/// # Safety
/// `path` is a NUL-terminated string; `size` points to 2 u32; `error` to `error_capacity` bytes.
#[no_mangle]
pub unsafe extern "C" fn vr_decoder_open(
    path: *const c_char,
    size: *mut u32,
    error: *mut u8,
    error_capacity: u32,
) -> *mut Decoder {
    match path_arg(path).and_then(|path| open_reader(&path)) {
        Ok(reader) => {
            let (width, height) = reader.size();
            if !size.is_null() {
                *size = width;
                *size.add(1) = height;
            }
            Box::into_raw(Box::new(Decoder {
                reader,
                failure: String::new(),
            }))
        }
        Err(message) => {
            write_c_string(&message, error, error_capacity);
            std::ptr::null_mut()
        }
    }
}

/// Reads the next frame into `rgba` (`capacity` ≥ width × height × 4) and its time (s) into `time`.
/// 1: a frame; 0: the end; -1: a failure (`vr_decoder_error`).
///
/// # Safety
/// `decoder` came from `vr_decoder_open` and is open; `rgba` points to `capacity` bytes; `time` to an f64.
#[no_mangle]
pub unsafe extern "C" fn vr_decoder_read(
    decoder: *mut Decoder,
    rgba: *mut u8,
    capacity: u32,
    time: *mut f64,
) -> i32 {
    let Some(decoder) = decoder.as_mut() else {
        return -1;
    };
    let (width, height) = decoder.reader.size();
    let needed = width as usize * height as usize * 4;
    if rgba.is_null() || (capacity as usize) < needed {
        decoder.failure = format!("a frame needs {needed} bytes");
        return -1;
    }
    match decoder
        .reader
        .read(std::slice::from_raw_parts_mut(rgba, needed))
    {
        Ok(Some(seconds)) => {
            if !time.is_null() {
                *time = seconds;
            }
            1
        }
        Ok(None) => 0,
        Err(error) => {
            decoder.failure = error;
            -1
        }
    }
}

/// Why reading failed (in `out` when it fits); returns its length.
///
/// # Safety
/// `decoder` came from `vr_decoder_open` and is open; `out` points to `capacity` bytes.
#[no_mangle]
pub unsafe extern "C" fn vr_decoder_error(
    decoder: *const Decoder,
    out: *mut u8,
    capacity: u32,
) -> i32 {
    match decoder.as_ref() {
        Some(decoder) => write_sized(&decoder.failure, out, capacity),
        None => -1,
    }
}

/// Closes the decoder.
///
/// # Safety
/// `decoder` came from `vr_decoder_open` and is not used again.
#[no_mangle]
pub unsafe extern "C" fn vr_decoder_close(decoder: *mut Decoder) {
    if !decoder.is_null() {
        drop(Box::from_raw(decoder));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(fps_num: u32, fps_den: u32) -> Settings {
        Settings {
            path: String::new(),
            container: Container::Mp4,
            codec: Codec::H264,
            width: 64,
            height: 48,
            fps_num,
            fps_den,
            bitrate: 1_000_000,
        }
    }

    #[test]
    fn frames_land_on_exact_times() {
        let thirty = settings(30, 1);
        assert_eq!(thirty.frame_time(0, 10_000_000), 0);
        assert_eq!(thirty.frame_time(1, 10_000_000), 333_333);
        assert_eq!(thirty.frame_time(3, 10_000_000), 1_000_000);
        assert_eq!(thirty.frame_time(30, 1_000_000_000), 1_000_000_000);
        let ntsc = settings(30_000, 1001);
        assert_eq!(ntsc.frame_time(30_000, 10_000_000), 10_010_000_000);
    }

    #[test]
    fn settings_refuse_odd_sizes_and_mismatched_codecs() {
        let mut odd = settings(30, 1);
        odd.width = 63;
        assert!(odd.validate().unwrap_err().contains("even"));
        let mut webm_h264 = settings(30, 1);
        webm_h264.container = Container::Webm;
        assert!(webm_h264.validate().unwrap_err().contains("MP4"));
        assert!(settings(30, 1).validate().is_ok());
    }

    #[test]
    fn probe_json_is_escaped() {
        assert_eq!(
            probe_json("gstreamer", Some("1.2"), Err("no \"lib\"\n".into())),
            r#"{"backend":"gstreamer","version":"1.2","error":"no \"lib\"\n"}"#
        );
        assert_eq!(
            probe_json(
                "media-foundation",
                None,
                Ok(vec![(
                    Container::Mp4,
                    Codec::H264,
                    "H264 Encoder MFT".into()
                )])
            ),
            r#"{"backend":"media-foundation","formats":[{"container":"mp4","codec":"h264","element":"H264 Encoder MFT"}]}"#
        );
    }

    #[test]
    fn c_strings_are_cut_on_character_boundaries() {
        let mut out = [0xffu8; 4];
        unsafe { write_c_string("aé€", out.as_mut_ptr(), 4) };
        // "a" (1) + "é" (2) fit with the NUL; "€" (3) does not.
        assert_eq!(&out, b"a\xc3\xa9\0");
        let mut small = [0u8; 2];
        assert_eq!(unsafe { write_sized("hello", small.as_mut_ptr(), 2) }, 5);
        assert_eq!(small, [0, 0]);
    }
}
