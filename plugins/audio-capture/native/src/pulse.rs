//! Linux: libpulse, loaded at run time so the library loads anywhere. Each stream records on a
//! threaded mainloop of its own, whose read callback pushes what the server sends through the
//! pipeline; pause and stop cork the stream. A stream is pinned to its source (DONT_MOVE), so an
//! unplugged device ends it with `disconnected` instead of moving it to another one. Listing and
//! watching sources use a plain mainloop. PipeWire desktops serve all of it through
//! pipewire-pulse; WSLg through its own PulseAudio server. Without a server every call fails
//! with `unavailable`.

use crate::pipeline::{Format, Request, Sample, Shared};
use crate::{Device, DeviceInfo, Error, Opened, Permission, devices_changed, lock};
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;

pub const NAME: &str = "pulse";

#[repr(C)]
struct SampleSpec {
    format: c_int,
    rate: u32,
    channels: u8,
}

#[repr(C)]
struct BufferAttr {
    maxlength: u32,
    tlength: u32,
    prebuf: u32,
    minreq: u32,
    fragsize: u32,
}

#[repr(C)]
struct ServerInfo {
    user_name: *const c_char,
    host_name: *const c_char,
    server_version: *const c_char,
    server_name: *const c_char,
    sample_spec: SampleSpec,
    default_sink_name: *const c_char,
    default_source_name: *const c_char,
}

/// The leading fields of pa_source_info (the rest is never read).
#[repr(C)]
struct SourceInfo {
    name: *const c_char,
    index: u32,
    description: *const c_char,
    sample_spec: SampleSpec,
    channel_map: [u8; 132],
    owner_module: u32,
    volume: [u8; 132],
    mute: c_int,
    monitor_of_sink: u32,
}

type ServerInfoCallback = unsafe extern "C" fn(*mut c_void, *const ServerInfo, *mut c_void);
type SourceInfoCallback = unsafe extern "C" fn(*mut c_void, *const SourceInfo, c_int, *mut c_void);
type SubscribeCallback = unsafe extern "C" fn(*mut c_void, c_int, u32, *mut c_void);
type NotifyCallback = unsafe extern "C" fn(*mut c_void, *mut c_void);
type RequestCallback = unsafe extern "C" fn(*mut c_void, usize, *mut c_void);
type SuccessCallback = unsafe extern "C" fn(*mut c_void, c_int, *mut c_void);

const PA_SAMPLE_S16LE: c_int = 3;
const PA_SAMPLE_FLOAT32LE: c_int = 5;
const PA_STREAM_INTERPOLATE_TIMING: c_int = 0x0002;
const PA_STREAM_AUTO_TIMING_UPDATE: c_int = 0x0008;
const PA_STREAM_DONT_MOVE: c_int = 0x0200;
const PA_STREAM_ADJUST_LATENCY: c_int = 0x2000;
const PA_STREAM_READY: c_int = 2;
const PA_STREAM_FAILED: c_int = 3;
const PA_STREAM_TERMINATED: c_int = 4;
const PA_CONTEXT_NOAUTOSPAWN: c_int = 1;
const PA_CONTEXT_READY: c_int = 4;
const PA_CONTEXT_FAILED: c_int = 5;
const PA_CONTEXT_TERMINATED: c_int = 6;
const PA_OPERATION_RUNNING: c_int = 0;
const PA_SUBSCRIPTION_MASK_SOURCE: c_int = 0x0002;
const PA_SUBSCRIPTION_MASK_SERVER: c_int = 0x0080;
const PA_SUBSCRIPTION_EVENT_SOURCE: c_int = 0x0001;
const PA_SUBSCRIPTION_EVENT_SERVER: c_int = 0x0007;
const PA_SUBSCRIPTION_EVENT_FACILITY_MASK: c_int = 0x000F;
const PA_SUBSCRIPTION_EVENT_TYPE_MASK: c_int = 0x0030;
const PA_SUBSCRIPTION_EVENT_CHANGE: c_int = 0x0010;
const PA_ERR_ACCESS: c_int = 1;
const PA_ERR_INVALID: c_int = 3;
const PA_ERR_NOENTITY: c_int = 5;
const PA_ERR_CONNECTIONREFUSED: c_int = 6;
const PA_ERR_KILLED: c_int = 12;
const PA_ERR_NOTSUPPORTED: c_int = 19;
const PA_INVALID_INDEX: u32 = u32::MAX;

struct Pulse {
    strerror: unsafe extern "C" fn(c_int) -> *const c_char,
    mainloop_new: unsafe extern "C" fn() -> *mut c_void,
    mainloop_get_api: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    mainloop_iterate: unsafe extern "C" fn(*mut c_void, c_int, *mut c_int) -> c_int,
    mainloop_wakeup: unsafe extern "C" fn(*mut c_void),
    mainloop_free: unsafe extern "C" fn(*mut c_void),
    threaded_new: unsafe extern "C" fn() -> *mut c_void,
    threaded_get_api: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    threaded_start: unsafe extern "C" fn(*mut c_void) -> c_int,
    threaded_stop: unsafe extern "C" fn(*mut c_void),
    threaded_free: unsafe extern "C" fn(*mut c_void),
    threaded_lock: unsafe extern "C" fn(*mut c_void),
    threaded_unlock: unsafe extern "C" fn(*mut c_void),
    threaded_wait: unsafe extern "C" fn(*mut c_void),
    threaded_signal: unsafe extern "C" fn(*mut c_void, c_int),
    context_new: unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void,
    context_connect:
        unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *const c_void) -> c_int,
    context_set_state_callback: unsafe extern "C" fn(*mut c_void, NotifyCallback, *mut c_void),
    context_get_state: unsafe extern "C" fn(*mut c_void) -> c_int,
    context_errno: unsafe extern "C" fn(*mut c_void) -> c_int,
    context_disconnect: unsafe extern "C" fn(*mut c_void),
    context_unref: unsafe extern "C" fn(*mut c_void),
    context_get_server_info:
        unsafe extern "C" fn(*mut c_void, ServerInfoCallback, *mut c_void) -> *mut c_void,
    context_get_source_info_list:
        unsafe extern "C" fn(*mut c_void, SourceInfoCallback, *mut c_void) -> *mut c_void,
    context_set_subscribe_callback:
        unsafe extern "C" fn(*mut c_void, SubscribeCallback, *mut c_void),
    context_subscribe:
        unsafe extern "C" fn(*mut c_void, c_int, *const c_void, *mut c_void) -> *mut c_void,
    stream_new: unsafe extern "C" fn(
        *mut c_void,
        *const c_char,
        *const SampleSpec,
        *const c_void,
    ) -> *mut c_void,
    stream_set_state_callback: unsafe extern "C" fn(*mut c_void, NotifyCallback, *mut c_void),
    stream_set_read_callback: unsafe extern "C" fn(*mut c_void, RequestCallback, *mut c_void),
    stream_connect_record:
        unsafe extern "C" fn(*mut c_void, *const c_char, *const BufferAttr, c_int) -> c_int,
    stream_get_state: unsafe extern "C" fn(*mut c_void) -> c_int,
    stream_peek: unsafe extern "C" fn(*mut c_void, *mut *const c_void, *mut usize) -> c_int,
    stream_drop: unsafe extern "C" fn(*mut c_void) -> c_int,
    stream_cork:
        unsafe extern "C" fn(*mut c_void, c_int, SuccessCallback, *mut c_void) -> *mut c_void,
    stream_flush: unsafe extern "C" fn(*mut c_void, SuccessCallback, *mut c_void) -> *mut c_void,
    stream_update_timing_info:
        unsafe extern "C" fn(*mut c_void, SuccessCallback, *mut c_void) -> *mut c_void,
    stream_get_latency: unsafe extern "C" fn(*mut c_void, *mut u64, *mut c_int) -> c_int,
    stream_get_buffer_attr: unsafe extern "C" fn(*mut c_void) -> *const BufferAttr,
    stream_disconnect: unsafe extern "C" fn(*mut c_void) -> c_int,
    stream_unref: unsafe extern "C" fn(*mut c_void),
    operation_get_state: unsafe extern "C" fn(*mut c_void) -> c_int,
    operation_unref: unsafe extern "C" fn(*mut c_void),
}

fn unavailable(message: impl Into<String>) -> Error {
    Error::new("unavailable", message)
}

fn load() -> Result<Pulse, Error> {
    let open = |name: &CStr| {
        // SAFETY: dlopen with a NUL-terminated name; the handle is never closed.
        let handle = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        if handle.is_null() {
            Err(unavailable(format!(
                "{} is not installed: audio capture needs PulseAudio or PipeWire (pipewire-pulse)",
                name.to_string_lossy()
            )))
        } else {
            Ok(handle)
        }
    };
    let pulse = open(c"libpulse.so.0")?;
    /// `T` is the C function pointer type of the field the symbol is stored in.
    fn function<T: Copy>(handle: *mut c_void, name: &CStr) -> Result<T, Error> {
        // SAFETY: a library handle and a NUL-terminated name.
        let address = unsafe { libc::dlsym(handle, name.as_ptr()) };
        if address.is_null() {
            return Err(unavailable(format!(
                "The PulseAudio library lacks {}",
                name.to_string_lossy()
            )));
        }
        // SAFETY: T is a function pointer, the size of an address, with the symbol's signature.
        Ok(unsafe { std::mem::transmute_copy::<*mut c_void, T>(&address) })
    }
    macro_rules! symbol {
        ($handle:expr, $name:literal) => {
            function(
                $handle,
                &CString::new($name).expect("symbol names hold no NUL"),
            )?
        };
    }
    Ok(Pulse {
        strerror: symbol!(pulse, "pa_strerror"),
        mainloop_new: symbol!(pulse, "pa_mainloop_new"),
        mainloop_get_api: symbol!(pulse, "pa_mainloop_get_api"),
        mainloop_iterate: symbol!(pulse, "pa_mainloop_iterate"),
        mainloop_wakeup: symbol!(pulse, "pa_mainloop_wakeup"),
        mainloop_free: symbol!(pulse, "pa_mainloop_free"),
        threaded_new: symbol!(pulse, "pa_threaded_mainloop_new"),
        threaded_get_api: symbol!(pulse, "pa_threaded_mainloop_get_api"),
        threaded_start: symbol!(pulse, "pa_threaded_mainloop_start"),
        threaded_stop: symbol!(pulse, "pa_threaded_mainloop_stop"),
        threaded_free: symbol!(pulse, "pa_threaded_mainloop_free"),
        threaded_lock: symbol!(pulse, "pa_threaded_mainloop_lock"),
        threaded_unlock: symbol!(pulse, "pa_threaded_mainloop_unlock"),
        threaded_wait: symbol!(pulse, "pa_threaded_mainloop_wait"),
        threaded_signal: symbol!(pulse, "pa_threaded_mainloop_signal"),
        context_new: symbol!(pulse, "pa_context_new"),
        context_connect: symbol!(pulse, "pa_context_connect"),
        context_set_state_callback: symbol!(pulse, "pa_context_set_state_callback"),
        context_get_state: symbol!(pulse, "pa_context_get_state"),
        context_errno: symbol!(pulse, "pa_context_errno"),
        context_disconnect: symbol!(pulse, "pa_context_disconnect"),
        context_unref: symbol!(pulse, "pa_context_unref"),
        context_get_server_info: symbol!(pulse, "pa_context_get_server_info"),
        context_get_source_info_list: symbol!(pulse, "pa_context_get_source_info_list"),
        context_set_subscribe_callback: symbol!(pulse, "pa_context_set_subscribe_callback"),
        context_subscribe: symbol!(pulse, "pa_context_subscribe"),
        stream_new: symbol!(pulse, "pa_stream_new"),
        stream_set_state_callback: symbol!(pulse, "pa_stream_set_state_callback"),
        stream_set_read_callback: symbol!(pulse, "pa_stream_set_read_callback"),
        stream_connect_record: symbol!(pulse, "pa_stream_connect_record"),
        stream_get_state: symbol!(pulse, "pa_stream_get_state"),
        stream_peek: symbol!(pulse, "pa_stream_peek"),
        stream_drop: symbol!(pulse, "pa_stream_drop"),
        stream_cork: symbol!(pulse, "pa_stream_cork"),
        stream_flush: symbol!(pulse, "pa_stream_flush"),
        stream_update_timing_info: symbol!(pulse, "pa_stream_update_timing_info"),
        stream_get_latency: symbol!(pulse, "pa_stream_get_latency"),
        stream_get_buffer_attr: symbol!(pulse, "pa_stream_get_buffer_attr"),
        stream_disconnect: symbol!(pulse, "pa_stream_disconnect"),
        stream_unref: symbol!(pulse, "pa_stream_unref"),
        operation_get_state: symbol!(pulse, "pa_operation_get_state"),
        operation_unref: symbol!(pulse, "pa_operation_unref"),
    })
}

fn pulse() -> Result<&'static Pulse, Error> {
    static PULSE: OnceLock<Result<Pulse, Error>> = OnceLock::new();
    PULSE.get_or_init(load).as_ref().map_err(Clone::clone)
}

impl Pulse {
    fn error(&self, code: c_int, context: &str) -> Error {
        // SAFETY: pa_strerror returns a static string (or null for an unknown code).
        let text = unsafe { (self.strerror)(code) };
        let text = if text.is_null() {
            format!("error {code}")
        } else {
            unsafe { CStr::from_ptr(text) }
                .to_string_lossy()
                .into_owned()
        };
        let kind = match code {
            PA_ERR_ACCESS => "denied",
            PA_ERR_NOENTITY => "not-found",
            PA_ERR_CONNECTIONREFUSED => "unavailable",
            PA_ERR_INVALID | PA_ERR_NOTSUPPORTED => "format",
            _ => "failed",
        };
        Error::new(kind, format!("{context}: {text}"))
    }

    /// The context's last error; one that names no cause means no server.
    fn failure(&self, context: *mut c_void, what: &str) -> Error {
        // SAFETY: a live context.
        let code = unsafe { (self.context_errno)(context) };
        let error = self.error(code, what);
        if code == PA_ERR_CONNECTIONREFUSED || error.code == "failed" {
            unavailable(error.message)
        } else {
            error
        }
    }
}

/// A context on a mainloop of its own, iterated by the calling thread.
struct Connection {
    pa: &'static Pulse,
    mainloop: *mut c_void,
    context: *mut c_void,
}

impl Connection {
    fn open() -> Result<Connection, Error> {
        let pa = pulse()?;
        // SAFETY: libpulse calls on objects this connection owns.
        unsafe {
            let mainloop = (pa.mainloop_new)();
            if mainloop.is_null() {
                return Err(Error::new("failed", "pa_mainloop_new failed"));
            }
            let context = (pa.context_new)((pa.mainloop_get_api)(mainloop), c"Tarve".as_ptr());
            if context.is_null() {
                (pa.mainloop_free)(mainloop);
                return Err(Error::new("failed", "pa_context_new failed"));
            }
            let connection = Connection {
                pa,
                mainloop,
                context,
            };
            if (pa.context_connect)(
                context,
                std::ptr::null(),
                PA_CONTEXT_NOAUTOSPAWN,
                std::ptr::null(),
            ) < 0
            {
                return Err(connection.failure("No PulseAudio or PipeWire server"));
            }
            loop {
                if (pa.mainloop_iterate)(mainloop, 1, std::ptr::null_mut()) < 0 {
                    return Err(connection.failure("No PulseAudio or PipeWire server"));
                }
                match (pa.context_get_state)(context) {
                    PA_CONTEXT_READY => return Ok(connection),
                    PA_CONTEXT_FAILED | PA_CONTEXT_TERMINATED => {
                        return Err(connection.failure("No PulseAudio or PipeWire server"));
                    }
                    _ => {}
                }
            }
        }
    }

    fn failure(&self, what: &str) -> Error {
        self.pa.failure(self.context, what)
    }

    /// Iterates until `operation` completes.
    fn wait(&self, operation: *mut c_void, what: &str) -> Result<(), Error> {
        if operation.is_null() {
            return Err(self.failure(what));
        }
        // SAFETY: a live operation of this context, unreferenced once done.
        unsafe {
            while (self.pa.operation_get_state)(operation) == PA_OPERATION_RUNNING {
                if (self.pa.mainloop_iterate)(self.mainloop, 1, std::ptr::null_mut()) < 0 {
                    (self.pa.operation_unref)(operation);
                    return Err(self.failure(what));
                }
            }
            (self.pa.operation_unref)(operation);
        }
        Ok(())
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        // SAFETY: objects this connection owns.
        unsafe {
            (self.pa.context_disconnect)(self.context);
            (self.pa.context_unref)(self.context);
            (self.pa.mainloop_free)(self.mainloop);
        }
    }
}

unsafe fn string(value: *const c_char) -> Option<String> {
    (!value.is_null()).then(|| {
        unsafe { CStr::from_ptr(value) }
            .to_string_lossy()
            .into_owned()
    })
}

#[derive(Default)]
struct Listing {
    default: Option<String>,
    list: Vec<DeviceInfo>,
}

unsafe extern "C" fn on_server(_: *mut c_void, info: *const ServerInfo, user: *mut c_void) {
    // SAFETY: `user` is the Listing devices() passed; `info` lives for this call.
    unsafe {
        if let Some(info) = info.as_ref() {
            (*user.cast::<Listing>()).default = string(info.default_source_name);
        }
    }
}

unsafe extern "C" fn on_source(
    _: *mut c_void,
    info: *const SourceInfo,
    end: c_int,
    user: *mut c_void,
) {
    if end != 0 {
        return;
    }
    // SAFETY: as on_server.
    unsafe {
        let Some(info) = info.as_ref() else { return };
        let Some(id) = string(info.name) else { return };
        (*user.cast::<Listing>()).list.push(DeviceInfo {
            name: string(info.description).unwrap_or_else(|| id.clone()),
            id,
            is_default: false,
            channels: u16::from(info.sample_spec.channels),
            rate: info.sample_spec.rate,
            monitor: info.monitor_of_sink != PA_INVALID_INDEX,
        });
    }
}

pub fn devices() -> Result<Vec<DeviceInfo>, Error> {
    let connection = Connection::open()?;
    let pa = connection.pa;
    let mut listing = Listing::default();
    let user = (&raw mut listing).cast::<c_void>();
    // SAFETY: the callbacks run inside wait(), while `listing` lives.
    unsafe {
        connection.wait(
            (pa.context_get_server_info)(connection.context, on_server, user),
            "Reading the server",
        )?;
        connection.wait(
            (pa.context_get_source_info_list)(connection.context, on_source, user),
            "Listing sources",
        )?;
    }
    for device in &mut listing.list {
        device.is_default = listing.default.as_deref() == Some(device.id.as_str());
    }
    Ok(listing.list)
}

pub fn permission() -> Permission {
    Permission::Granted
}

/// What the stream's callbacks reach, on libpulse's thread.
struct Callbacks {
    pa: &'static Pulse,
    mainloop: *mut c_void,
    context: *mut c_void,
    shared: Arc<Shared>,
}

/// A record stream on a threaded mainloop of its own; dropping it closes the stream.
struct PulseStream {
    pa: &'static Pulse,
    mainloop: *mut c_void,
    context: *mut c_void,
    stream: *mut c_void,
    running: bool,
    callbacks: Box<Callbacks>,
}

// SAFETY: every use from other threads holds the mainloop's lock (`Locked`), as libpulse requires.
unsafe impl Send for PulseStream {}

/// Holds the threaded mainloop's lock while it lives.
struct Locked {
    pa: &'static Pulse,
    mainloop: *mut c_void,
}

impl Locked {
    fn new(pa: &'static Pulse, mainloop: *mut c_void) -> Locked {
        // SAFETY: a live threaded mainloop, locked from a thread other than its own.
        unsafe { (pa.threaded_lock)(mainloop) };
        Locked { pa, mainloop }
    }
}

impl Drop for Locked {
    fn drop(&mut self) {
        // SAFETY: the lock taken in new().
        unsafe { (self.pa.threaded_unlock)(self.mainloop) };
    }
}

impl Callbacks {
    fn wake(&self) {
        // SAFETY: called from libpulse's thread, which holds the lock.
        unsafe { (self.pa.threaded_signal)(self.mainloop, 0) };
    }
}

unsafe extern "C" fn on_context_state(_context: *mut c_void, user: *mut c_void) {
    // SAFETY: `user` is the stream's Callbacks, alive until its mainloop stopped.
    unsafe { &*user.cast::<Callbacks>() }.wake();
}

unsafe extern "C" fn on_stream_state(stream: *mut c_void, user: *mut c_void) {
    // SAFETY: as on_context_state.
    let callbacks = unsafe { &*user.cast::<Callbacks>() };
    // SAFETY: the stream and context live while their callbacks run.
    if unsafe { (callbacks.pa.stream_get_state)(stream) } == PA_STREAM_FAILED {
        callbacks
            .shared
            .fault(unsafe { (callbacks.pa.context_errno)(callbacks.context) });
    }
    callbacks.wake();
}

unsafe extern "C" fn on_done(_stream: *mut c_void, _success: c_int, user: *mut c_void) {
    // SAFETY: as on_context_state.
    unsafe { &*user.cast::<Callbacks>() }.wake();
}

/// Everything the server has sent, through the pipeline. No locks, no allocation.
unsafe extern "C" fn on_read(stream: *mut c_void, _bytes: usize, user: *mut c_void) {
    // SAFETY: as on_context_state.
    let callbacks = unsafe { &*user.cast::<Callbacks>() };
    let pa = callbacks.pa;
    loop {
        let mut data = std::ptr::null();
        let mut bytes = 0usize;
        // SAFETY: the stream this callback belongs to; a peeked fragment is dropped before the next.
        unsafe {
            if (pa.stream_peek)(stream, &mut data, &mut bytes) < 0 || bytes == 0 {
                return;
            }
            if data.is_null() {
                // A hole: the server lost data.
                callbacks.shared.glitch();
            } else {
                callbacks
                    .shared
                    .push(std::slice::from_raw_parts(data.cast::<u8>(), bytes));
            }
            (pa.stream_drop)(stream);
        }
    }
}

/// How a stream that libpulse failed ended.
fn ended(code: i32) -> Error {
    if code == PA_ERR_KILLED {
        return Error::new("disconnected", "The input device was disconnected");
    }
    let message = match pulse() {
        Ok(pa) => pa.error(code, "Recording").message,
        Err(error) => error.message,
    };
    Error::new("disconnected", message)
}

impl PulseStream {
    /// Connects a record stream to `device`, running: a missing device or a refused permission
    /// fails here, at open, and the source wakes up.
    fn connect(
        pa: &'static Pulse,
        device: &CStr,
        spec: &SampleSpec,
        fragment: u32,
        shared: Arc<Shared>,
    ) -> Result<PulseStream, Error> {
        // SAFETY: libpulse calls on objects this stream owns; Drop frees whatever was made.
        unsafe {
            let mainloop = (pa.threaded_new)();
            if mainloop.is_null() {
                return Err(Error::new("failed", "pa_threaded_mainloop_new failed"));
            }
            let context = (pa.context_new)((pa.threaded_get_api)(mainloop), c"Tarve".as_ptr());
            if context.is_null() {
                (pa.threaded_free)(mainloop);
                return Err(Error::new("failed", "pa_context_new failed"));
            }
            let mut stream = PulseStream {
                pa,
                mainloop,
                context,
                stream: std::ptr::null_mut(),
                running: false,
                callbacks: Box::new(Callbacks {
                    pa,
                    mainloop,
                    context,
                    shared,
                }),
            };
            let user = stream.user();
            (pa.context_set_state_callback)(context, on_context_state, user);
            if (pa.context_connect)(
                context,
                std::ptr::null(),
                PA_CONTEXT_NOAUTOSPAWN,
                std::ptr::null(),
            ) < 0
            {
                return Err(pa.failure(context, "No PulseAudio or PipeWire server"));
            }
            if (pa.threaded_start)(mainloop) < 0 {
                return Err(Error::new("failed", "pa_threaded_mainloop_start failed"));
            }
            stream.running = true;
            let locked = Locked::new(pa, mainloop);
            loop {
                match (pa.context_get_state)(context) {
                    PA_CONTEXT_READY => break,
                    PA_CONTEXT_FAILED | PA_CONTEXT_TERMINATED => {
                        return Err(pa.failure(context, "No PulseAudio or PipeWire server"));
                    }
                    _ => (pa.threaded_wait)(mainloop),
                }
            }
            let record =
                (pa.stream_new)(context, c"Audio capture".as_ptr(), spec, std::ptr::null());
            if record.is_null() {
                return Err(pa.failure(context, "Opening the input device"));
            }
            stream.stream = record;
            (pa.stream_set_state_callback)(record, on_stream_state, user);
            (pa.stream_set_read_callback)(record, on_read, user);
            let attr = BufferAttr {
                maxlength: u32::MAX,
                tlength: u32::MAX,
                prebuf: u32::MAX,
                minreq: u32::MAX,
                fragsize: fragment,
            };
            let flags = PA_STREAM_INTERPOLATE_TIMING
                | PA_STREAM_AUTO_TIMING_UPDATE
                | PA_STREAM_ADJUST_LATENCY
                | PA_STREAM_DONT_MOVE;
            if (pa.stream_connect_record)(record, device.as_ptr(), &attr, flags) < 0 {
                return Err(pa.failure(context, "Opening the input device"));
            }
            loop {
                match (pa.stream_get_state)(record) {
                    PA_STREAM_READY => break,
                    PA_STREAM_FAILED | PA_STREAM_TERMINATED => {
                        return Err(pa.failure(context, "Opening the input device"));
                    }
                    _ => (pa.threaded_wait)(mainloop),
                }
            }
            drop(locked);
            Ok(stream)
        }
    }

    fn user(&self) -> *mut c_void {
        (&raw const *self.callbacks).cast_mut().cast()
    }

    /// Waits (holding the lock) until `operation` completes or is cancelled with the stream.
    fn finish(&self, operation: *mut c_void, what: &str) -> Result<(), Error> {
        if operation.is_null() {
            return Err(self.pa.failure(self.context, what));
        }
        // SAFETY: a live operation, unreferenced once done; on_done and on_stream_state signal.
        unsafe {
            while (self.pa.operation_get_state)(operation) == PA_OPERATION_RUNNING {
                (self.pa.threaded_wait)(self.mainloop);
            }
            (self.pa.operation_unref)(operation);
        }
        Ok(())
    }

    fn cork(&self, cork: bool, flush: bool) -> Result<(), Error> {
        let _locked = Locked::new(self.pa, self.mainloop);
        // SAFETY: the stream, under the mainloop's lock.
        unsafe {
            self.finish(
                (self.pa.stream_cork)(self.stream, c_int::from(cork), on_done, self.user()),
                "Corking the stream",
            )?;
            if flush {
                self.finish(
                    (self.pa.stream_flush)(self.stream, on_done, self.user()),
                    "Flushing the stream",
                )?;
            }
        }
        Ok(())
    }

    /// The server's fragment plus the source's latency, when the server reports one.
    fn latency_frames(&self, format: &Format) -> u32 {
        let _locked = Locked::new(self.pa, self.mainloop);
        // SAFETY: the stream, under the mainloop's lock; the attributes live until it changes.
        unsafe {
            let attr = (self.pa.stream_get_buffer_attr)(self.stream);
            let fragment = attr.as_ref().map_or(0, |attr| {
                u64::from(attr.fragsize) / format.frame_bytes() as u64
            });
            let timing = (self.pa.stream_update_timing_info)(self.stream, on_done, self.user());
            let mut latency_us = 0u64;
            let mut negative = 0;
            let server = if self.finish(timing, "Reading the latency").is_ok()
                && (self.pa.stream_get_latency)(self.stream, &mut latency_us, &mut negative) == 0
                && negative == 0
            {
                u128::from(latency_us) * u128::from(format.rate) / 1_000_000
            } else {
                0
            };
            u32::try_from(u128::from(fragment) + server).unwrap_or(u32::MAX)
        }
    }
}

impl Device for PulseStream {
    fn start(&mut self) -> Result<(), Error> {
        self.cork(false, false)
    }

    fn pause(&mut self) -> Result<(), Error> {
        self.cork(true, false)
    }

    fn stop(&mut self) -> Result<(), Error> {
        self.cork(true, true)
    }
}

impl Drop for PulseStream {
    fn drop(&mut self) {
        // SAFETY: the mainloop's thread is stopped first (not under its lock), so no callback
        // runs while the objects it uses are freed.
        unsafe {
            if self.running {
                (self.pa.threaded_stop)(self.mainloop);
            }
            if !self.stream.is_null() {
                (self.pa.stream_disconnect)(self.stream);
                (self.pa.stream_unref)(self.stream);
            }
            (self.pa.context_disconnect)(self.context);
            (self.pa.context_unref)(self.context);
            (self.pa.threaded_free)(self.mainloop);
        }
    }
}

pub fn open(request: &Request, shared: Arc<Shared>) -> Result<Opened, Error> {
    let list = devices()?;
    let source = match &request.device {
        Some(id) => list
            .iter()
            .find(|device| device.id == *id)
            .ok_or_else(|| Error::new("not-found", format!("No input device {id}")))?,
        None => list
            .iter()
            .find(|device| device.is_default)
            .or_else(|| list.iter().find(|device| !device.monitor))
            .ok_or_else(|| {
                Error::new(
                    "not-found",
                    "No microphone or other input device is connected",
                )
            })?,
    };
    let format: Format = request.format(source.rate, source.channels)?;
    let device = CString::new(source.id.clone())
        .map_err(|_| Error::new("invalid", "The device id holds a NUL"))?;
    let spec = SampleSpec {
        format: match format.sample {
            Sample::F32 => PA_SAMPLE_FLOAT32LE,
            Sample::I16 => PA_SAMPLE_S16LE,
        },
        rate: format.rate,
        channels: format.channels as u8,
    };
    let fragment = format.batch * format.frame_bytes() as u32;
    let stream = PulseStream::connect(pulse()?, &device, &spec, fragment, shared)?;
    // Measured while the source runs; then the stream waits corked (frames before start() are ignored).
    let latency_frames = stream.latency_frames(&format);
    stream.cork(true, true)?;
    Ok(Opened {
        device: Box::new(stream),
        format,
        latency_frames,
        id: source.id.clone(),
        name: source.name.clone(),
        fault: ended,
    })
}

/// The watcher's mainloop while it runs; the watcher clears it (under the lock) before freeing it.
struct Loop(*mut c_void);
// SAFETY: only pa_mainloop_wakeup, which is thread safe, is called on it from other threads.
unsafe impl Send for Loop {}

struct Watcher {
    stop: Arc<AtomicBool>,
    mainloop: Arc<Mutex<Option<Loop>>>,
    thread: JoinHandle<()>,
}

static WATCHER: Mutex<Option<Watcher>> = Mutex::new(None);

unsafe extern "C" fn on_event(_: *mut c_void, event: c_int, _: u32, _: *mut c_void) {
    let facility = event & PA_SUBSCRIPTION_EVENT_FACILITY_MASK;
    let kind = event & PA_SUBSCRIPTION_EVENT_TYPE_MASK;
    if (facility == PA_SUBSCRIPTION_EVENT_SOURCE && kind != PA_SUBSCRIPTION_EVENT_CHANGE)
        || facility == PA_SUBSCRIPTION_EVENT_SERVER
    {
        devices_changed();
    }
}

pub fn watch(on: bool) -> Result<(), Error> {
    let mut watcher = lock(&WATCHER);
    if !on {
        if let Some(Watcher {
            stop,
            mainloop,
            thread,
        }) = watcher.take()
        {
            stop.store(true, Ordering::Release);
            if let (Some(running), Ok(pa)) = (lock(&mainloop).as_ref(), pulse()) {
                // SAFETY: the mainloop is alive while it is in the slot.
                unsafe { (pa.mainloop_wakeup)(running.0) };
            }
            let _ = thread.join();
        }
        return Ok(());
    }
    if watcher.is_some() {
        return Ok(());
    }
    let stop = Arc::new(AtomicBool::new(false));
    let slot = Arc::new(Mutex::new(None::<Loop>));
    let (ready, subscribed) = std::sync::mpsc::channel::<Result<(), Error>>();
    let thread = {
        let stop = stop.clone();
        let slot = slot.clone();
        std::thread::Builder::new()
            .name("tarve-audio-devices".into())
            .spawn(move || {
                let subscribe = || -> Result<Connection, Error> {
                    let connection = Connection::open()?;
                    let pa = connection.pa;
                    // SAFETY: the callback runs inside this thread's iterations.
                    unsafe {
                        (pa.context_set_subscribe_callback)(
                            connection.context,
                            on_event,
                            std::ptr::null_mut(),
                        );
                        let operation = (pa.context_subscribe)(
                            connection.context,
                            PA_SUBSCRIPTION_MASK_SOURCE | PA_SUBSCRIPTION_MASK_SERVER,
                            std::ptr::null(),
                            std::ptr::null_mut(),
                        );
                        connection.wait(operation, "Watching sources")?;
                    }
                    Ok(connection)
                };
                let connection = match subscribe() {
                    Ok(connection) => connection,
                    Err(error) => {
                        let _ = ready.send(Err(error));
                        return;
                    }
                };
                *lock(&slot) = Some(Loop(connection.mainloop));
                let _ = ready.send(Ok(()));
                while !stop.load(Ordering::Acquire) {
                    // SAFETY: this thread's own mainloop.
                    if unsafe {
                        (connection.pa.mainloop_iterate)(
                            connection.mainloop,
                            1,
                            std::ptr::null_mut(),
                        )
                    } < 0
                    {
                        break;
                    }
                }
                *lock(&slot) = None;
                drop(connection);
            })
            .map_err(|error| {
                Error::new(
                    "failed",
                    format!("Cannot start the device watcher: {error}"),
                )
            })?
    };
    subscribed
        .recv()
        .map_err(|_| Error::new("failed", "The device watcher ended"))??;
    *watcher = Some(Watcher {
        stop,
        mainloop: slot,
        thread,
    });
    Ok(())
}
