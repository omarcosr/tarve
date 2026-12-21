//! Linux: GStreamer 1.x, opened at run time so the library loads (and says why it cannot encode)
//! on a system without it. Encoding is `appsrc ! encoder ! parser ! muxer ! filesink` fed I420
//! frames; decoding is `filesrc ! decodebin ! videoconvert ! appsink` read as I420. A thread per
//! pipeline waits on its bus: an error stops the pipeline, which wakes a push or pull blocked on it.

use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread::JoinHandle;

use libloading::Library;

use crate::convert::{rgba_to_i420, yuv_to_rgba, Planes};
use crate::{lock, probe_json, Backend, Codec, Container, FrameReader, Settings};

type Ptr = *mut c_void;

/// Software H.264 encoders, preferred first: their bitrate properties are known.
const H264_ENCODERS: [&str; 2] = ["x264enc", "openh264enc"];
const NANOSECONDS: u64 = 1_000_000_000;
const CLOCK_TIME_NONE: u64 = u64::MAX;

const STATE_NULL: c_int = 1;
const STATE_PAUSED: c_int = 3;
const STATE_PLAYING: c_int = 4;
const STATE_CHANGE_FAILURE: c_int = 0;
const MESSAGE_EOS: c_uint = 1;
const MESSAGE_ERROR: c_uint = 1 << 1;
const MESSAGE_APPLICATION: c_uint = 1 << 14;
/// The application message `Watch::stop` posts to end the bus thread.
const STOP: &CStr = c"tarve-stop";
const MAP_READ: c_int = 1;

// GStreamer 1.x's public structures (their layout is part of its stable ABI).
#[repr(C)]
struct GError {
    domain: u32,
    code: c_int,
    message: *mut c_char,
}

#[repr(C)]
struct MiniObject {
    kind: usize,
    refcount: c_int,
    lockstate: c_int,
    flags: c_uint,
    copy: Ptr,
    dispose: Ptr,
    free: Ptr,
    priv_uint: c_uint,
    priv_pointer: Ptr,
}

#[repr(C)]
struct Message {
    mini_object: MiniObject,
    kind: c_uint,
}

#[repr(C)]
struct Buffer {
    mini_object: MiniObject,
    pool: Ptr,
    pts: u64,
    dts: u64,
    duration: u64,
    offset: u64,
    offset_end: u64,
}

#[repr(C)]
struct MapInfo {
    memory: Ptr,
    flags: c_int,
    data: *mut u8,
    size: usize,
    maxsize: usize,
    user_data: [Ptr; 4],
    reserved: [Ptr; 4],
}

type DestroyNotify = unsafe extern "C" fn(Ptr);

struct Api {
    version: unsafe extern "C" fn(*mut c_uint, *mut c_uint, *mut c_uint, *mut c_uint),
    factory_find: unsafe extern "C" fn(*const c_char) -> Ptr,
    object_unref: unsafe extern "C" fn(Ptr),
    parse_launch: unsafe extern "C" fn(*const c_char, *mut *mut GError) -> Ptr,
    bin_get_by_name: unsafe extern "C" fn(Ptr, *const c_char) -> Ptr,
    set_state: unsafe extern "C" fn(Ptr, c_int) -> c_int,
    get_state: unsafe extern "C" fn(Ptr, *mut c_int, *mut c_int, u64) -> c_int,
    get_bus: unsafe extern "C" fn(Ptr) -> Ptr,
    bus_pop: unsafe extern "C" fn(Ptr, u64, c_uint) -> *mut Message,
    bus_post: unsafe extern "C" fn(Ptr, *mut Message) -> c_int,
    message_new_application: unsafe extern "C" fn(Ptr, Ptr) -> *mut Message,
    message_has_name: unsafe extern "C" fn(*mut Message, *const c_char) -> c_int,
    structure_new_empty: unsafe extern "C" fn(*const c_char) -> Ptr,
    parse_error: unsafe extern "C" fn(*mut Message, *mut *mut GError, *mut *mut c_char),
    mini_object_unref: unsafe extern "C" fn(Ptr),
    buffer_new_wrapped_full: unsafe extern "C" fn(
        c_int,
        Ptr,
        usize,
        usize,
        usize,
        Ptr,
        Option<DestroyNotify>,
    ) -> *mut Buffer,
    buffer_map: unsafe extern "C" fn(*mut Buffer, *mut MapInfo, c_int) -> c_int,
    buffer_unmap: unsafe extern "C" fn(*mut Buffer, *mut MapInfo),
    sample_get_buffer: unsafe extern "C" fn(Ptr) -> *mut Buffer,
    sample_get_caps: unsafe extern "C" fn(Ptr) -> Ptr,
    caps_get_structure: unsafe extern "C" fn(Ptr, c_uint) -> Ptr,
    structure_get_int: unsafe extern "C" fn(Ptr, *const c_char, *mut c_int) -> c_int,
    push_buffer: unsafe extern "C" fn(Ptr, *mut Buffer) -> c_int,
    end_of_stream: unsafe extern "C" fn(Ptr) -> c_int,
    pull_preroll: unsafe extern "C" fn(Ptr) -> Ptr,
    pull_sample: unsafe extern "C" fn(Ptr) -> Ptr,
    error_free: unsafe extern "C" fn(*mut GError),
    free: unsafe extern "C" fn(Ptr),
    // Kept loaded for the life of the process.
    _libraries: [Library; 3],
}

const INSTALL: &str = "install GStreamer (gstreamer1.0-plugins-base, -good, and -bad for openh264 or -ugly for x264), or pass encoder: \"ffmpeg\"";

fn load() -> Result<Api, String> {
    unsafe {
        let open = |name: &str| {
            Library::new(name)
                .map_err(|error| format!("GStreamer is not installed ({name}: {error}): {INSTALL}"))
        };
        let core = open("libgstreamer-1.0.so.0")?;
        let app = open("libgstapp-1.0.so.0")?;
        let glib = open("libglib-2.0.so.0")?;
        macro_rules! symbol {
            ($library:expr, $name:literal) => {
                *$library
                    .get(concat!($name, "\0").as_bytes())
                    .map_err(|error| format!("GStreamer lacks {}: {error}", $name))?
            };
        }
        let init_check: unsafe extern "C" fn(
            *mut c_int,
            *mut *mut *mut c_char,
            *mut *mut GError,
        ) -> c_int = symbol!(core, "gst_init_check");
        let api = Api {
            version: symbol!(core, "gst_version"),
            factory_find: symbol!(core, "gst_element_factory_find"),
            object_unref: symbol!(core, "gst_object_unref"),
            parse_launch: symbol!(core, "gst_parse_launch"),
            bin_get_by_name: symbol!(core, "gst_bin_get_by_name"),
            set_state: symbol!(core, "gst_element_set_state"),
            get_state: symbol!(core, "gst_element_get_state"),
            get_bus: symbol!(core, "gst_element_get_bus"),
            bus_pop: symbol!(core, "gst_bus_timed_pop_filtered"),
            bus_post: symbol!(core, "gst_bus_post"),
            message_new_application: symbol!(core, "gst_message_new_application"),
            message_has_name: symbol!(core, "gst_message_has_name"),
            structure_new_empty: symbol!(core, "gst_structure_new_empty"),
            parse_error: symbol!(core, "gst_message_parse_error"),
            mini_object_unref: symbol!(core, "gst_mini_object_unref"),
            buffer_new_wrapped_full: symbol!(core, "gst_buffer_new_wrapped_full"),
            buffer_map: symbol!(core, "gst_buffer_map"),
            buffer_unmap: symbol!(core, "gst_buffer_unmap"),
            sample_get_buffer: symbol!(core, "gst_sample_get_buffer"),
            sample_get_caps: symbol!(core, "gst_sample_get_caps"),
            caps_get_structure: symbol!(core, "gst_caps_get_structure"),
            structure_get_int: symbol!(core, "gst_structure_get_int"),
            push_buffer: symbol!(app, "gst_app_src_push_buffer"),
            end_of_stream: symbol!(app, "gst_app_src_end_of_stream"),
            pull_preroll: symbol!(app, "gst_app_sink_pull_preroll"),
            pull_sample: symbol!(app, "gst_app_sink_pull_sample"),
            error_free: symbol!(glib, "g_error_free"),
            free: symbol!(glib, "g_free"),
            _libraries: [core, app, glib],
        };
        let mut error = std::ptr::null_mut();
        if init_check(std::ptr::null_mut(), std::ptr::null_mut(), &mut error) == 0 {
            return Err(format!(
                "GStreamer did not start: {}",
                api.take_error(error)
            ));
        }
        Ok(api)
    }
}

fn api() -> Result<&'static Api, String> {
    static API: OnceLock<Result<Api, String>> = OnceLock::new();
    API.get_or_init(load).as_ref().map_err(Clone::clone)
}

impl Api {
    /// A GError's message; frees it.
    unsafe fn take_error(&self, error: *mut GError) -> String {
        if error.is_null() {
            return "unknown error".into();
        }
        let message = CStr::from_ptr((*error).message)
            .to_string_lossy()
            .into_owned();
        (self.error_free)(error);
        message
    }

    fn has(&self, element: &str) -> bool {
        let name = CString::new(element).expect("element names have no NUL");
        let factory = unsafe { (self.factory_find)(name.as_ptr()) };
        if factory.is_null() {
            return false;
        }
        unsafe { (self.object_unref)(factory) };
        true
    }

    fn version_text(&self) -> String {
        let (mut major, mut minor, mut micro, mut nano) = (0, 0, 0, 0);
        unsafe { (self.version)(&mut major, &mut minor, &mut micro, &mut nano) };
        format!("{major}.{minor}.{micro}")
    }

    /// A pipeline from a description; any element that failed to come up fails it.
    unsafe fn launch(&self, description: &str) -> Result<Ptr, String> {
        let text = CString::new(description).map_err(|_| "a path holds a NUL character")?;
        let mut error = std::ptr::null_mut();
        let pipeline = (self.parse_launch)(text.as_ptr(), &mut error);
        if !error.is_null() {
            if !pipeline.is_null() {
                (self.object_unref)(pipeline);
            }
            return Err(format!(
                "GStreamer cannot build `{description}`: {}",
                self.take_error(error)
            ));
        }
        if pipeline.is_null() {
            return Err(format!("GStreamer cannot build `{description}`"));
        }
        Ok(pipeline)
    }
}

/// The H.264 encoder this GStreamer has, if any.
fn h264_encoder(api: &Api) -> Option<&'static str> {
    H264_ENCODERS.into_iter().find(|name| api.has(name))
}

fn formats(api: &Api) -> Result<Vec<(Container, Codec, String)>, String> {
    if !api.has("appsrc") || !api.has("filesink") {
        return Err(format!("GStreamer lacks appsrc or filesink: {INSTALL}"));
    }
    let mut formats = Vec::new();
    if let Some(element) = h264_encoder(api).filter(|_| api.has("h264parse") && api.has("mp4mux")) {
        formats.push((Container::Mp4, Codec::H264, element.to_string()));
    }
    if api.has("webmmux") {
        for (codec, element) in [(Codec::Vp9, "vp9enc"), (Codec::Vp8, "vp8enc")] {
            if api.has(element) {
                formats.push((Container::Webm, codec, element.to_string()));
            }
        }
    }
    Ok(formats)
}

pub fn probe() -> String {
    match api() {
        Err(error) => probe_json("gstreamer", None, Err(error)),
        Ok(api) => probe_json("gstreamer", Some(&api.version_text()), formats(api)),
    }
}

/// `path` as a quoted pipeline property value.
fn quoted(path: &str) -> String {
    format!("\"{}\"", path.replace('\\', "\\\\").replace('"', "\\\""))
}

struct SendPtr(Ptr);
// SAFETY: GStreamer objects are reference counted and thread-safe; the pipeline outlives the thread.
unsafe impl Send for SendPtr {}

/// The pipeline's end: `Ok` at its end of stream, `Err` with its error, `None` while it runs.
type Outcome = Arc<(Mutex<Option<Result<(), String>>>, Condvar)>;

/// A thread waiting on a pipeline's bus for its end of stream or an error.
struct Watch {
    bus: Ptr,
    outcome: Outcome,
    thread: Option<JoinHandle<()>>,
}

impl Watch {
    unsafe fn start(api: &'static Api, pipeline: Ptr) -> Result<Self, String> {
        let bus = (api.get_bus)(pipeline);
        let outcome: Outcome = Arc::new((Mutex::new(None), Condvar::new()));
        let (shared, sent_bus, sent_pipeline) = (outcome.clone(), SendPtr(bus), SendPtr(pipeline));
        let thread = std::thread::Builder::new()
            .name("tarve-video-bus".into())
            .spawn(move || {
                let (bus, pipeline) = (sent_bus, sent_pipeline);
                let result = loop {
                    let message = (api.bus_pop)(
                        bus.0,
                        CLOCK_TIME_NONE,
                        MESSAGE_EOS | MESSAGE_ERROR | MESSAGE_APPLICATION,
                    );
                    if message.is_null() {
                        break Some(Err("the pipeline stopped".to_string()));
                    }
                    // An element's own application message is not `stop`'s: the watch goes on.
                    if (*message).kind == MESSAGE_APPLICATION
                        && (api.message_has_name)(message, STOP.as_ptr()) == 0
                    {
                        (api.mini_object_unref)(message.cast());
                        continue;
                    }
                    let result = match (*message).kind {
                        MESSAGE_ERROR => {
                            let (mut error, mut debug) =
                                (std::ptr::null_mut(), std::ptr::null_mut());
                            (api.parse_error)(message, &mut error, &mut debug);
                            let mut text = api.take_error(error);
                            if !debug.is_null() {
                                text =
                                    format!("{text} ({})", CStr::from_ptr(debug).to_string_lossy());
                                (api.free)(debug.cast());
                            }
                            // Wakes a push or a pull blocked on the stopped pipeline.
                            (api.set_state)(pipeline.0, STATE_NULL);
                            Some(Err(text))
                        }
                        MESSAGE_EOS => Some(Ok(())),
                        // `stop`: nobody waits for an outcome.
                        _ => None,
                    };
                    (api.mini_object_unref)(message.cast());
                    break result;
                };
                let (state, changed) = &*shared;
                *lock(state) = Some(result.unwrap_or(Ok(())));
                changed.notify_all();
            })
            .map_err(|error| format!("cannot start the bus thread: {error}"));
        match thread {
            Ok(thread) => Ok(Self {
                bus,
                outcome,
                thread: Some(thread),
            }),
            Err(error) => {
                (api.object_unref)(bus);
                Err(error)
            }
        }
    }

    /// The error the pipeline stopped with, if it did.
    fn failure(&self) -> Option<String> {
        lock(&self.outcome.0)
            .as_ref()
            .and_then(|result| result.clone().err())
    }

    /// Waits for the end of stream or an error.
    fn wait(&self) -> Result<(), String> {
        let (state, changed) = &*self.outcome;
        let mut state = lock(state);
        loop {
            if let Some(result) = state.as_ref() {
                return result.clone();
            }
            state = changed
                .wait(state)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
    }

    /// Ends the thread (an application message wakes it when nothing else did) and releases the bus. Once.
    unsafe fn stop(&mut self, api: &Api) {
        if let Some(thread) = self.thread.take() {
            if lock(&self.outcome.0).is_none() {
                let message = (api.message_new_application)(
                    std::ptr::null_mut(),
                    (api.structure_new_empty)(STOP.as_ptr()),
                );
                (api.bus_post)(self.bus, message);
            }
            let _ = thread.join();
        }
        if !self.bus.is_null() {
            (api.object_unref)(self.bus);
            self.bus = std::ptr::null_mut();
        }
    }
}

pub struct Encoder {
    api: &'static Api,
    pipeline: Ptr,
    source: Ptr,
    watch: Watch,
    settings: Settings,
    element: &'static str,
}

unsafe extern "C" fn free_frame(frame: Ptr) {
    drop(Box::from_raw(frame.cast::<Vec<u8>>()));
}

impl Encoder {
    pub fn open(settings: &Settings) -> Result<Self, String> {
        let api = api()?;
        let keyframes = (settings.fps_num * 2).div_ceil(settings.fps_den).max(1);
        let threads = std::thread::available_parallelism().map_or(4, |count| count.get());
        let bitrate = settings.bitrate;
        let (element, encode) = match settings.codec {
            Codec::H264 => {
                let element = h264_encoder(api).ok_or_else(|| {
                    format!("GStreamer has no H.264 encoder (x264enc or openh264enc): {INSTALL}")
                })?;
                // No B-frames (openh264 has none): the medium preset's would start every frame
                // late in readers that skip the MP4 edit list (Media Foundation, this decoder).
                let encoder = if element == "x264enc" {
                    format!("x264enc bitrate={} key-int-max={keyframes} speed-preset=medium bframes=0", bitrate.div_ceil(1000))
                } else {
                    format!("openh264enc bitrate={bitrate} rate-control=bitrate usage-type=screen complexity=medium gop-size={keyframes}")
                };
                (element, format!("{encoder} ! h264parse ! mp4mux faststart=true"))
            }
            Codec::Vp9 => ("vp9enc", format!("vp9enc target-bitrate={bitrate} end-usage=vbr deadline=1 cpu-used=5 row-mt=true threads={threads} keyframe-max-dist={keyframes} ! webmmux")),
            Codec::Vp8 => ("vp8enc", format!("vp8enc target-bitrate={bitrate} end-usage=vbr deadline=1 cpu-used=5 threads={threads} keyframe-max-dist={keyframes} ! webmmux")),
        };
        let frame = settings.width as usize * settings.height as usize * 3 / 2;
        let description = format!(
            "appsrc name=source format=time block=true max-bytes={} caps=\"video/x-raw,format=I420,width={},height={},framerate={}/{},pixel-aspect-ratio=1/1,interlace-mode=progressive,colorimetry=bt709\" ! {encode} ! filesink location={}",
            frame * 2,
            settings.width,
            settings.height,
            settings.fps_num,
            settings.fps_den,
            quoted(&settings.path),
        );
        unsafe {
            let pipeline = api.launch(&description)?;
            let name = CString::new("source").expect("no NUL");
            let source = (api.bin_get_by_name)(pipeline, name.as_ptr());
            let mut watch = match Watch::start(api, pipeline) {
                Ok(watch) => watch,
                Err(error) => {
                    (api.object_unref)(source);
                    (api.object_unref)(pipeline);
                    return Err(error);
                }
            };
            if (api.set_state)(pipeline, STATE_PLAYING) == STATE_CHANGE_FAILURE {
                watch.stop(api);
                let error = watch
                    .failure()
                    .unwrap_or_else(|| "the pipeline did not start".into());
                (api.set_state)(pipeline, STATE_NULL);
                (api.object_unref)(source);
                (api.object_unref)(pipeline);
                return Err(format!("cannot write {}: {error}", settings.path));
            }
            Ok(Self {
                api,
                pipeline,
                source,
                watch,
                settings: settings.clone(),
                element,
            })
        }
    }

    unsafe fn close(&mut self) {
        self.watch.stop(self.api);
        (self.api.set_state)(self.pipeline, STATE_NULL);
        (self.api.object_unref)(self.source);
        (self.api.object_unref)(self.pipeline);
        self.pipeline = std::ptr::null_mut();
    }
}

impl Backend for Encoder {
    fn element(&self) -> String {
        self.element.to_string()
    }

    fn write(&mut self, rgba: &[u8], index: u64) -> Result<(), String> {
        if let Some(error) = self.watch.failure() {
            return Err(error);
        }
        let (width, height) = (self.settings.width as usize, self.settings.height as usize);
        let mut frame = Box::new(vec![0_u8; width * height * 3 / 2]);
        rgba_to_i420(rgba, width, height, &mut frame);
        let (data, length) = (frame.as_mut_ptr(), frame.len());
        let start = self.settings.frame_time(index, NANOSECONDS);
        let duration = self.settings.frame_time(index + 1, NANOSECONDS) - start;
        unsafe {
            let owner = Box::into_raw(frame).cast::<c_void>();
            let buffer = (self.api.buffer_new_wrapped_full)(
                0,
                data.cast(),
                length,
                0,
                length,
                owner,
                Some(free_frame),
            );
            if buffer.is_null() {
                free_frame(owner);
                return Err(format!("GStreamer could not wrap frame {index}"));
            }
            (*buffer).pts = start;
            (*buffer).duration = duration;
            // Takes the buffer; blocks while the encoder is two frames behind.
            let flow = (self.api.push_buffer)(self.source, buffer);
            if flow != 0 {
                return Err(self
                    .watch
                    .failure()
                    .unwrap_or_else(|| format!("GStreamer refused frame {index} (flow {flow})")));
            }
        }
        Ok(())
    }

    fn finish(mut self: Box<Self>) -> Result<(), String> {
        unsafe { (self.api.end_of_stream)(self.source) };
        let result = self.watch.wait();
        unsafe { self.close() };
        result.map_err(|error| format!("cannot complete {}: {error}", self.settings.path))
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        if !self.pipeline.is_null() {
            unsafe { self.close() };
        }
    }
}

/// Default I420 layout (GstVideoInfo): rows of 4-byte multiples, planes one after another.
fn i420_layout(width: usize, height: usize) -> (usize, usize, usize, usize) {
    let round4 = |value: usize| (value + 3) & !3;
    let luma_stride = round4(width);
    let chroma_stride = round4(width.div_ceil(2));
    let rows = height.div_ceil(2) * 2;
    let u = luma_stride * rows;
    let v = u + chroma_stride * rows / 2;
    (luma_stride, chroma_stride, u, v + chroma_stride * rows / 2)
}

pub struct Decoder {
    api: &'static Api,
    pipeline: Ptr,
    sink: Ptr,
    watch: Watch,
    size: (u32, u32),
}

impl Decoder {
    pub fn open(path: &str) -> Result<Self, String> {
        let api = api()?;
        let description = format!(
            "filesrc location={} ! decodebin ! videoconvert ! video/x-raw,format=I420 ! appsink name=sink sync=false max-buffers=2",
            quoted(path)
        );
        unsafe {
            let pipeline = api.launch(&description)?;
            let name = CString::new("sink").expect("no NUL");
            let sink = (api.bin_get_by_name)(pipeline, name.as_ptr());
            let watch = match Watch::start(api, pipeline) {
                Ok(watch) => watch,
                Err(error) => {
                    (api.object_unref)(sink);
                    (api.object_unref)(pipeline);
                    return Err(error);
                }
            };
            let mut decoder = Self {
                api,
                pipeline,
                sink,
                watch,
                size: (0, 0),
            };
            (api.set_state)(pipeline, STATE_PAUSED);
            let fail = |decoder: &mut Self, what: &str| {
                decoder.watch.stop(api);
                let error = decoder.watch.failure().unwrap_or_else(|| what.to_string());
                Err(format!("cannot read {path}: {error}"))
            };
            if (api.get_state)(
                pipeline,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                CLOCK_TIME_NONE,
            ) == STATE_CHANGE_FAILURE
            {
                return fail(&mut decoder, "the pipeline did not start");
            }
            let preroll = (api.pull_preroll)(sink);
            if preroll.is_null() {
                return fail(&mut decoder, "it has no video frames");
            }
            let structure = (api.caps_get_structure)((api.sample_get_caps)(preroll), 0);
            let (mut width, mut height) = (0, 0);
            let sized = !structure.is_null()
                && (api.structure_get_int)(structure, c"width".as_ptr(), &mut width) != 0
                && (api.structure_get_int)(structure, c"height".as_ptr(), &mut height) != 0;
            (api.mini_object_unref)(preroll);
            if !sized || width <= 0 || height <= 0 {
                return fail(&mut decoder, "its video has no size");
            }
            decoder.size = (width as u32, height as u32);
            (api.set_state)(pipeline, STATE_PLAYING);
            Ok(decoder)
        }
    }
}

impl FrameReader for Decoder {
    fn size(&self) -> (u32, u32) {
        self.size
    }

    fn read(&mut self, rgba: &mut [u8]) -> Result<Option<f64>, String> {
        let api = self.api;
        unsafe {
            let sample = (api.pull_sample)(self.sink);
            if sample.is_null() {
                return match self.watch.failure() {
                    Some(error) => Err(error),
                    None => Ok(None),
                };
            }
            let buffer = (api.sample_get_buffer)(sample);
            let (width, height) = (self.size.0 as usize, self.size.1 as usize);
            let (luma_stride, chroma_stride, u, end) = i420_layout(width, height);
            let mut map: MapInfo = std::mem::zeroed();
            let result = if buffer.is_null() || (api.buffer_map)(buffer, &mut map, MAP_READ) == 0 {
                Err("a decoded frame could not be read".to_string())
            } else {
                let result = if map.size < end {
                    Err(format!("a decoded frame is {} bytes, not {end}", map.size))
                } else {
                    let all = std::slice::from_raw_parts(map.data, map.size);
                    let v = u + chroma_stride * height.div_ceil(2);
                    let planes = Planes {
                        y: all,
                        y_stride: luma_stride,
                        u: &all[u..],
                        v: &all[v..],
                        chroma_stride,
                        chroma_step: 1,
                    };
                    yuv_to_rgba(&planes, width, height, rgba);
                    let pts = (*buffer).pts;
                    Ok(Some(if pts == CLOCK_TIME_NONE {
                        0.0
                    } else {
                        pts as f64 / NANOSECONDS as f64
                    }))
                };
                (api.buffer_unmap)(buffer, &mut map);
                result
            };
            (api.mini_object_unref)(sample);
            result
        }
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        unsafe {
            self.watch.stop(self.api);
            (self.api.set_state)(self.pipeline, STATE_NULL);
            (self.api.object_unref)(self.sink);
            (self.api.object_unref)(self.pipeline);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bus_watch_ends_at_its_own_stop_message_not_at_an_application_message_of_another() {
        let api = api().expect("GStreamer: the Linux test machines have it");
        let [core, _, glib] = &api._libraries;
        unsafe {
            let quark: unsafe extern "C" fn(*const c_char) -> u32 =
                *glib.get(b"g_quark_from_static_string\0").unwrap();
            let new_error: unsafe extern "C" fn(u32, c_int, *const c_char) -> *mut GError =
                *glib.get(b"g_error_new_literal\0").unwrap();
            let error_message: unsafe extern "C" fn(
                Ptr,
                *mut GError,
                *const c_char,
            ) -> *mut Message = *core.get(b"gst_message_new_error\0").unwrap();
            let pipeline = api.launch("fakesrc ! fakesink").unwrap();
            let mut watch = Watch::start(api, pipeline).unwrap();
            // An element's application message, then an error: the watch reports the error.
            let other = (api.message_new_application)(
                std::ptr::null_mut(),
                (api.structure_new_empty)(c"another-element".as_ptr()),
            );
            (api.bus_post)(watch.bus, other);
            let error = new_error(
                quark(c"tarve-test".as_ptr()),
                1,
                c"the test's error".as_ptr(),
            );
            (api.bus_post)(
                watch.bus,
                error_message(std::ptr::null_mut(), error, std::ptr::null()),
            );
            (api.error_free)(error);
            assert_eq!(watch.wait(), Err("the test's error".to_string()));
            watch.stop(api);
            (api.object_unref)(pipeline);
        }
    }
}
