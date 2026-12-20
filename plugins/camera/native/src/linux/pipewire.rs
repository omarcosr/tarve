//! PipeWire through the camera portal's connection. libpipewire-0.3 is opened at run time (every
//! PipeWire desktop has it; this library links nothing of it): camera nodes are listed from their
//! `EnumFormat` params, and each open camera is a stream whose frames reach the session on
//! PipeWire's own thread.

use super::portal::Portal;
use super::{Mjpeg, planes, pod};
use crate::backend::{Backend, Capture};
use crate::convert::{Image, Planes, Range};
use crate::session::{Presenters, Shared};
use crate::types::{Device, Error, ErrorCode, Facing, Mode, Permission, PixelFormat, Result};
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::os::fd::{IntoRawFd, OwnedFd};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

type Ptr = *mut c_void;
type Unused = Option<unsafe extern "C" fn()>;

const PW_ID_CORE: u32 = 0;
const PW_ID_ANY: u32 = u32::MAX;
const PW_VERSION_REGISTRY: u32 = 3;
const PW_VERSION_NODE: u32 = 3;
const DIRECTION_INPUT: c_int = 0;
const STREAM_FLAG_AUTOCONNECT: c_int = 1 << 0;
const STREAM_FLAG_MAP_BUFFERS: c_int = 1 << 2;
const STREAM_STATE_ERROR: c_int = -1;
const STREAM_STATE_UNCONNECTED: c_int = 0;
/// A stream links once the session manager finds its camera; one that went away between the
/// listing and the open is never linked, and nothing else tells the stream so.
const LINK_WAIT: Duration = Duration::from_secs(10);

#[repr(C)]
struct SpaList {
    next: Ptr,
    prev: Ptr,
}

#[repr(C)]
struct SpaCallbacks {
    funcs: *const c_void,
    data: Ptr,
}

#[repr(C)]
struct SpaHook {
    link: SpaList,
    cb: SpaCallbacks,
    removed: Ptr,
    private: Ptr,
}

fn hook() -> Box<SpaHook> {
    let null = std::ptr::null_mut();
    Box::new(SpaHook {
        link: SpaList {
            next: null,
            prev: null,
        },
        cb: SpaCallbacks {
            funcs: null,
            data: null,
        },
        removed: null,
        private: null,
    })
}

#[repr(C)]
struct SpaInterface {
    kind: *const c_char,
    version: u32,
    cb: SpaCallbacks,
}

#[repr(C)]
struct SpaDictItem {
    key: *const c_char,
    value: *const c_char,
}

#[repr(C)]
struct SpaDict {
    flags: u32,
    n_items: u32,
    items: *const SpaDictItem,
}

#[repr(C)]
struct SpaChunk {
    offset: u32,
    size: u32,
    stride: i32,
    flags: i32,
}

#[repr(C)]
struct SpaData {
    kind: u32,
    flags: u32,
    fd: i64,
    mapoffset: u32,
    maxsize: u32,
    data: Ptr,
    chunk: *mut SpaChunk,
}

#[repr(C)]
struct SpaBuffer {
    n_metas: u32,
    n_datas: u32,
    metas: Ptr,
    datas: *mut SpaData,
}

/// `struct pw_buffer`: only its first field is read.
#[repr(C)]
struct PwBuffer {
    buffer: *mut SpaBuffer,
}

#[repr(C)]
struct StreamEvents {
    version: u32,
    destroy: Unused,
    state_changed: Option<unsafe extern "C" fn(Ptr, c_int, c_int, *const c_char)>,
    control_info: Unused,
    io_changed: Unused,
    param_changed: Option<unsafe extern "C" fn(Ptr, u32, *const u8)>,
    add_buffer: Unused,
    remove_buffer: Unused,
    process: Option<unsafe extern "C" fn(Ptr)>,
    drained: Unused,
}

#[repr(C)]
struct CoreEvents {
    version: u32,
    info: Unused,
    done: Option<unsafe extern "C" fn(Ptr, u32, c_int)>,
    ping: Unused,
    error: Option<unsafe extern "C" fn(Ptr, u32, c_int, c_int, *const c_char)>,
    remove_id: Unused,
    bound_id: Unused,
    add_mem: Unused,
    remove_mem: Unused,
}

#[repr(C)]
struct CoreMethods {
    version: u32,
    add_listener: unsafe extern "C" fn(Ptr, *mut SpaHook, *const CoreEvents, Ptr) -> c_int,
    hello: Unused,
    sync: unsafe extern "C" fn(Ptr, u32, c_int) -> c_int,
    pong: Unused,
    error: Unused,
    get_registry: unsafe extern "C" fn(Ptr, u32, usize) -> Ptr,
}

#[repr(C)]
struct RegistryEvents {
    version: u32,
    global: Option<unsafe extern "C" fn(Ptr, u32, u32, *const c_char, u32, *const SpaDict)>,
    global_remove: Unused,
}

#[repr(C)]
struct RegistryMethods {
    version: u32,
    add_listener: unsafe extern "C" fn(Ptr, *mut SpaHook, *const RegistryEvents, Ptr) -> c_int,
    bind: unsafe extern "C" fn(Ptr, u32, *const c_char, u32, usize) -> Ptr,
}

#[repr(C)]
struct NodeEvents {
    version: u32,
    info: Unused,
    param: Option<unsafe extern "C" fn(Ptr, c_int, u32, u32, u32, *const u8)>,
}

#[repr(C)]
struct NodeMethods {
    version: u32,
    add_listener: unsafe extern "C" fn(Ptr, *mut SpaHook, *const NodeEvents, Ptr) -> c_int,
    subscribe_params: Unused,
    enum_params: unsafe extern "C" fn(Ptr, c_int, u32, u32, u32, *const u8) -> c_int,
}

/// The method table and object of a proxy (a proxy starts with its `spa_interface`).
///
/// # Safety
/// `proxy` is a live proxy whose methods are a `T`.
unsafe fn methods<'a, T>(proxy: Ptr) -> (&'a T, Ptr) {
    // SAFETY: the caller's promise.
    unsafe {
        let interface = &*(proxy as *const SpaInterface);
        (&*(interface.cb.funcs as *const T), interface.cb.data)
    }
}

/// # Safety
/// `props` is null or a live dict.
unsafe fn lookup(props: *const SpaDict, key: &str) -> Option<String> {
    if props.is_null() {
        return None;
    }
    // SAFETY: the dict's items and their NUL-terminated strings.
    unsafe {
        let props = &*props;
        (0..props.n_items as usize)
            .map(|i| &*props.items.add(i))
            .find_map(|item| {
                (!item.key.is_null()
                    && !item.value.is_null()
                    && CStr::from_ptr(item.key).to_bytes() == key.as_bytes())
                .then(|| CStr::from_ptr(item.value).to_string_lossy().into_owned())
            })
    }
}

/// libpipewire-0.3's entry points this library calls.
struct Pw {
    thread_loop_new: unsafe extern "C" fn(*const c_char, *const SpaDict) -> Ptr,
    thread_loop_get_loop: unsafe extern "C" fn(Ptr) -> Ptr,
    thread_loop_start: unsafe extern "C" fn(Ptr) -> c_int,
    thread_loop_stop: unsafe extern "C" fn(Ptr),
    thread_loop_destroy: unsafe extern "C" fn(Ptr),
    thread_loop_lock: unsafe extern "C" fn(Ptr),
    thread_loop_unlock: unsafe extern "C" fn(Ptr),
    thread_loop_wait: unsafe extern "C" fn(Ptr),
    thread_loop_timed_wait: unsafe extern "C" fn(Ptr, c_int) -> c_int,
    thread_loop_signal: unsafe extern "C" fn(Ptr, bool),
    context_new: unsafe extern "C" fn(Ptr, Ptr, usize) -> Ptr,
    context_destroy: unsafe extern "C" fn(Ptr),
    context_connect_fd: unsafe extern "C" fn(Ptr, c_int, Ptr, usize) -> Ptr,
    core_disconnect: unsafe extern "C" fn(Ptr) -> c_int,
    proxy_destroy: unsafe extern "C" fn(Ptr),
    properties_new_string: unsafe extern "C" fn(*const c_char) -> Ptr,
    stream_new: unsafe extern "C" fn(Ptr, *const c_char, Ptr) -> Ptr,
    stream_add_listener: unsafe extern "C" fn(Ptr, *mut SpaHook, *const StreamEvents, Ptr),
    stream_connect: unsafe extern "C" fn(Ptr, c_int, u32, c_int, *mut *const u8, u32) -> c_int,
    stream_update_params: unsafe extern "C" fn(Ptr, *mut *const u8, u32) -> c_int,
    stream_destroy: unsafe extern "C" fn(Ptr),
    stream_dequeue_buffer: unsafe extern "C" fn(Ptr) -> *mut PwBuffer,
    stream_queue_buffer: unsafe extern "C" fn(Ptr, *mut PwBuffer) -> c_int,
}

/// Whether libpipewire is installed (opened for good when it is).
pub fn available() -> bool {
    library().is_ok()
}

/// libpipewire, opened (and `pw_init` called) the first time a camera call needs it.
fn library() -> std::result::Result<&'static Pw, String> {
    static PW: OnceLock<std::result::Result<Pw, String>> = OnceLock::new();
    PW.get_or_init(|| {
        // SAFETY: dlopen of PipeWire's client library; the handle stays open for the process.
        let handle = unsafe {
            libc::dlopen(
                c"libpipewire-0.3.so.0".as_ptr(),
                libc::RTLD_NOW | libc::RTLD_LOCAL,
            )
        };
        if handle.is_null() {
            return Err("libpipewire-0.3.so.0 is not installed".into());
        }
        let symbol = |name: &CStr| -> std::result::Result<usize, String> {
            // SAFETY: a handle dlopen gave and a NUL-terminated name.
            let address = unsafe { libc::dlsym(handle, name.as_ptr()) };
            if address.is_null() {
                Err(format!("libpipewire has no {}", name.to_string_lossy()))
            } else {
                Ok(address as usize)
            }
        };
        macro_rules! load {
            ($name:literal) => {
                // SAFETY: each entry point has the signature PipeWire's headers give it.
                unsafe { crate::runtime::function(symbol($name)?) }
            };
        }
        let init: unsafe extern "C" fn(*mut c_int, *mut *mut *mut c_char) = load!(c"pw_init");
        // SAFETY: no arguments to parse.
        unsafe { init(std::ptr::null_mut(), std::ptr::null_mut()) };
        Ok(Pw {
            thread_loop_new: load!(c"pw_thread_loop_new"),
            thread_loop_get_loop: load!(c"pw_thread_loop_get_loop"),
            thread_loop_start: load!(c"pw_thread_loop_start"),
            thread_loop_stop: load!(c"pw_thread_loop_stop"),
            thread_loop_destroy: load!(c"pw_thread_loop_destroy"),
            thread_loop_lock: load!(c"pw_thread_loop_lock"),
            thread_loop_unlock: load!(c"pw_thread_loop_unlock"),
            thread_loop_wait: load!(c"pw_thread_loop_wait"),
            thread_loop_timed_wait: load!(c"pw_thread_loop_timed_wait"),
            thread_loop_signal: load!(c"pw_thread_loop_signal"),
            context_new: load!(c"pw_context_new"),
            context_destroy: load!(c"pw_context_destroy"),
            context_connect_fd: load!(c"pw_context_connect_fd"),
            core_disconnect: load!(c"pw_core_disconnect"),
            proxy_destroy: load!(c"pw_proxy_destroy"),
            properties_new_string: load!(c"pw_properties_new_string"),
            stream_new: load!(c"pw_stream_new"),
            stream_add_listener: load!(c"pw_stream_add_listener"),
            stream_connect: load!(c"pw_stream_connect"),
            stream_update_params: load!(c"pw_stream_update_params"),
            stream_destroy: load!(c"pw_stream_destroy"),
            stream_dequeue_buffer: load!(c"pw_stream_dequeue_buffer"),
            stream_queue_buffer: load!(c"pw_stream_queue_buffer"),
        })
    })
    .as_ref()
    .map_err(Clone::clone)
}

/// A pod copied into 8-byte aligned memory, as PipeWire reads pods.
fn aligned(bytes: &[u8]) -> Vec<u64> {
    let mut words = vec![0u64; bytes.len().div_ceil(8)];
    // SAFETY: `words` holds at least `bytes.len()` bytes.
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), words.as_mut_ptr().cast::<u8>(), bytes.len())
    };
    words
}

/// What the core's `done` and `error` events tell the thread waiting on a round trip.
struct CoreState {
    pw: &'static Pw,
    thread_loop: Ptr,
    pending: c_int,
    done: bool,
    error: Option<String>,
}

static CORE_EVENTS: CoreEvents = CoreEvents {
    version: 0,
    info: None,
    done: Some(on_core_done),
    ping: None,
    error: Some(on_core_error),
    remove_id: None,
    bound_id: None,
    add_mem: None,
    remove_mem: None,
};

unsafe extern "C" fn on_core_done(data: Ptr, id: u32, seq: c_int) {
    // SAFETY: the CoreState this listener was added with, under the loop's lock.
    let state = unsafe { &mut *(data as *mut CoreState) };
    if id == PW_ID_CORE && seq == state.pending {
        state.done = true;
        // SAFETY: the running loop of this state.
        unsafe { (state.pw.thread_loop_signal)(state.thread_loop, false) };
    }
}

unsafe extern "C" fn on_core_error(
    data: Ptr,
    id: u32,
    _seq: c_int,
    res: c_int,
    message: *const c_char,
) {
    // SAFETY: as in on_core_done; `message` is null or NUL-terminated.
    unsafe {
        let state = &mut *(data as *mut CoreState);
        if id == PW_ID_CORE {
            let text = if message.is_null() {
                format!("error {res}")
            } else {
                CStr::from_ptr(message).to_string_lossy().into_owned()
            };
            state.error = Some(format!("PipeWire: {text}"));
            (state.pw.thread_loop_signal)(state.thread_loop, false);
        }
    }
}

/// A connection to PipeWire with its own thread.
struct Remote {
    pw: &'static Pw,
    thread_loop: Ptr,
    context: Ptr,
    core: Ptr,
    state: Box<CoreState>,
    core_hook: Box<SpaHook>,
}

// SAFETY: PipeWire objects are used under the thread loop's lock.
unsafe impl Send for Remote {}

impl Remote {
    fn connect(pw: &'static Pw, fd: OwnedFd) -> Result<Remote> {
        // SAFETY: PipeWire's documented sequence for a thread loop and a connection over `fd`
        // (which pw_context_connect_fd takes over).
        unsafe {
            let thread_loop = (pw.thread_loop_new)(c"tarve-camera".as_ptr(), std::ptr::null());
            if thread_loop.is_null() {
                return Err(Error::failed("PipeWire: no thread loop"));
            }
            let context = (pw.context_new)(
                (pw.thread_loop_get_loop)(thread_loop),
                std::ptr::null_mut(),
                0,
            );
            if context.is_null() {
                (pw.thread_loop_destroy)(thread_loop);
                return Err(Error::failed("PipeWire: no context"));
            }
            let state = Box::new(CoreState {
                pw,
                thread_loop,
                pending: 0,
                done: false,
                error: None,
            });
            let mut remote = Remote {
                pw,
                thread_loop,
                context,
                core: std::ptr::null_mut(),
                state,
                core_hook: hook(),
            };
            if (pw.thread_loop_start)(thread_loop) < 0 {
                return Err(Error::failed("PipeWire: the thread loop did not start"));
            }
            remote.lock();
            remote.core =
                (pw.context_connect_fd)(context, fd.into_raw_fd(), std::ptr::null_mut(), 0);
            if remote.core.is_null() {
                remote.unlock();
                return Err(Error::failed(format!(
                    "PipeWire: no connection ({})",
                    std::io::Error::last_os_error()
                )));
            }
            let (core, object) = methods::<CoreMethods>(remote.core);
            let data = (&mut *remote.state as *mut CoreState).cast();
            (core.add_listener)(object, &mut *remote.core_hook, &CORE_EVENTS, data);
            remote.unlock();
            Ok(remote)
        }
    }

    fn lock(&self) {
        // SAFETY: a live thread loop.
        unsafe { (self.pw.thread_loop_lock)(self.thread_loop) };
    }

    fn unlock(&self) {
        // SAFETY: a live thread loop this thread locked.
        unsafe { (self.pw.thread_loop_unlock)(self.thread_loop) };
    }

    /// Waits for the loop's next signal (the lock is released meanwhile).
    fn wait(&self) {
        // SAFETY: a live thread loop this thread locked.
        unsafe { (self.pw.thread_loop_wait)(self.thread_loop) };
    }

    /// Waits for the loop's next signal or `deadline` (whole seconds); false once it passed.
    fn wait_until(&self, deadline: Instant) -> bool {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return false;
        }
        // SAFETY: a live thread loop this thread locked.
        unsafe {
            (self.pw.thread_loop_timed_wait)(self.thread_loop, left.as_secs().max(1) as c_int)
        };
        true
    }

    /// Returns once the server answered everything asked before. Called with the lock held.
    fn roundtrip(&mut self) -> Result<()> {
        // SAFETY: the live core of this connection.
        unsafe {
            let (core, object) = methods::<CoreMethods>(self.core);
            self.state.done = false;
            self.state.pending = (core.sync)(object, PW_ID_CORE, 0);
        }
        while !self.state.done && self.state.error.is_none() {
            self.wait();
        }
        self.state
            .error
            .clone()
            .map_or(Ok(()), |error| Err(Error::failed(error)))
    }

    fn list(&mut self) -> Result<Vec<Device>> {
        self.lock();
        let result = self.list_locked();
        self.unlock();
        result
    }

    fn list_locked(&mut self) -> Result<Vec<Device>> {
        let mut listing = Box::new(Listing { nodes: Vec::new() });
        let mut registry_hook = hook();
        // SAFETY: registry and node proxies of this connection, used under its lock and
        // destroyed before their listeners' memory goes.
        unsafe {
            let (core, object) = methods::<CoreMethods>(self.core);
            let registry = (core.get_registry)(object, PW_VERSION_REGISTRY, 0);
            if registry.is_null() {
                return Err(Error::failed("PipeWire: no registry"));
            }
            let (methods_of_registry, registry_object) = methods::<RegistryMethods>(registry);
            (methods_of_registry.add_listener)(
                registry_object,
                &mut *registry_hook,
                &REGISTRY_EVENTS,
                (&mut *listing as *mut Listing).cast(),
            );
            let mut result = self.roundtrip();
            if result.is_ok() {
                for node in &mut listing.nodes {
                    node.proxy = (methods_of_registry.bind)(
                        registry_object,
                        node.global,
                        c"PipeWire:Interface:Node".as_ptr(),
                        PW_VERSION_NODE,
                        0,
                    );
                    if node.proxy.is_null() {
                        continue;
                    }
                    let (node_methods, node_object) = methods::<NodeMethods>(node.proxy);
                    let data = (&mut **node as *mut Found).cast();
                    (node_methods.add_listener)(node_object, &mut *node.hook, &NODE_EVENTS, data);
                    (node_methods.enum_params)(
                        node_object,
                        0,
                        pod::PARAM_ENUM_FORMAT,
                        0,
                        u32::MAX,
                        std::ptr::null(),
                    );
                }
                result = self.roundtrip();
            }
            for node in &listing.nodes {
                if !node.proxy.is_null() {
                    (self.pw.proxy_destroy)(node.proxy);
                }
            }
            (self.pw.proxy_destroy)(registry);
            result?;
        }
        Ok(listing
            .nodes
            .into_iter()
            .filter(|node| !node.modes.is_empty())
            .map(|node| {
                Device::with_modes(
                    format!("pipewire:{}", node.serial),
                    node.name,
                    node.facing,
                    node.orientation,
                    node.modes,
                )
            })
            .collect())
    }
}

impl Drop for Remote {
    fn drop(&mut self) {
        // SAFETY: the loop's thread is joined first; then nothing runs on these objects.
        unsafe {
            (self.pw.thread_loop_stop)(self.thread_loop);
            if !self.core.is_null() {
                (self.pw.core_disconnect)(self.core);
            }
            (self.pw.context_destroy)(self.context);
            (self.pw.thread_loop_destroy)(self.thread_loop);
        }
    }
}

struct Listing {
    /// Boxed: node listeners point at their `Found` while a camera plugged in meanwhile grows the list.
    #[allow(clippy::vec_box)]
    nodes: Vec<Box<Found>>,
}

/// A camera node of the registry, and the modes its `EnumFormat` params offer.
struct Found {
    global: u32,
    serial: String,
    name: String,
    facing: Facing,
    orientation: u32,
    proxy: Ptr,
    hook: Box<SpaHook>,
    modes: Vec<Mode>,
}

static REGISTRY_EVENTS: RegistryEvents = RegistryEvents {
    version: 0,
    global: Some(on_global),
    global_remove: None,
};
static NODE_EVENTS: NodeEvents = NodeEvents {
    version: 0,
    info: None,
    param: Some(on_node_param),
};

unsafe extern "C" fn on_global(
    data: Ptr,
    id: u32,
    _permissions: u32,
    kind: *const c_char,
    _version: u32,
    props: *const SpaDict,
) {
    // SAFETY: the Listing this listener was added with, under the loop's lock; PipeWire's strings.
    unsafe {
        let listing = &mut *(data as *mut Listing);
        if kind.is_null()
            || CStr::from_ptr(kind).to_bytes() != b"PipeWire:Interface:Node"
            || lookup(props, "media.class").as_deref() != Some("Video/Source")
        {
            return;
        }
        let name = lookup(props, "node.description")
            .or_else(|| lookup(props, "node.nick"))
            .or_else(|| lookup(props, "node.name"))
            .unwrap_or_else(|| format!("Camera {id}"));
        let facing = match lookup(props, "api.libcamera.location").as_deref() {
            Some("front") => Facing::Front,
            Some("back") => Facing::Back,
            Some("external") => Facing::External,
            _ => Facing::Unknown,
        };
        // libcamera's Rotation is the counter-clockwise turn that stands the picture upright.
        let rotation = lookup(props, "api.libcamera.rotation")
            .and_then(|value| value.parse::<u32>().ok())
            .unwrap_or(0)
            % 360;
        let serial = lookup(props, "object.serial").unwrap_or_else(|| id.to_string());
        listing.nodes.push(Box::new(Found {
            global: id,
            serial,
            name,
            facing,
            orientation: (360 - rotation) % 360,
            proxy: std::ptr::null_mut(),
            hook: hook(),
            modes: Vec::new(),
        }));
    }
}

unsafe extern "C" fn on_node_param(
    data: Ptr,
    _seq: c_int,
    id: u32,
    _index: u32,
    _next: u32,
    param: *const u8,
) {
    // SAFETY: the Found this listener was added with, under the loop's lock; a pod of PipeWire's.
    unsafe {
        let node = &mut *(data as *mut Found);
        if id == pod::PARAM_ENUM_FORMAT {
            node.modes.extend(pod::offered(pod::from_raw(param)));
        }
    }
}

pub struct PipeWire {
    portal: &'static Portal,
}

impl PipeWire {
    pub fn new(portal: &'static Portal) -> PipeWire {
        PipeWire { portal }
    }
}

impl Backend for PipeWire {
    fn name(&self) -> &'static str {
        "pipewire"
    }

    fn list(&self) -> Result<Vec<Device>> {
        Remote::connect(library().map_err(Error::failed)?, self.portal.remote()?)?.list()
    }

    fn permission(&self, request: bool) -> Result<Permission> {
        self.portal.permission(request)
    }

    fn recording(&self) -> bool {
        false
    }

    fn open(
        &self,
        device: &Device,
        mode: Mode,
        session: &dyn Fn(Mode) -> Arc<Shared>,
    ) -> Result<Box<dyn Capture>> {
        let pw = library().map_err(Error::failed)?;
        let serial = device.id.strip_prefix("pipewire:").unwrap_or(&device.id);
        let format = aligned(&pod::format(mode).ok_or_else(|| {
            Error::new(
                ErrorCode::Unsupported,
                "PipeWire has no name for this pixel format",
            )
        })?);
        let props = CString::new(format!("media.type=Video media.category=Capture media.role=Camera node.dont-fallback=true target.object={serial}"))
            .map_err(|_| Error::new(ErrorCode::NotFound, "bad camera id"))?;
        let remote = Remote::connect(pw, self.portal.remote()?)?;
        let state = Box::into_raw(Box::new(StreamState {
            pw,
            thread_loop: remote.thread_loop,
            stream: std::ptr::null_mut(),
            buffers: aligned(&pod::buffers()),
            negotiated: None,
            error: None,
            streaming: false,
            stopping: false,
            shared: None,
            presenters: Presenters::default(),
            mjpeg: Mjpeg::default(),
        }));
        let mut capture = PwCapture {
            remote,
            stream: std::ptr::null_mut(),
            state,
            stream_hook: hook(),
        };
        capture.remote.lock();
        // SAFETY: a stream of this connection, under its lock; `state` and the hook outlive it.
        let started = unsafe {
            let stream = (pw.stream_new)(
                capture.remote.core,
                c"tarve-camera".as_ptr(),
                (pw.properties_new_string)(props.as_ptr()),
            );
            if stream.is_null() {
                Err(Error::failed("PipeWire: no stream"))
            } else {
                capture.stream = stream;
                (*state).stream = stream;
                (pw.stream_add_listener)(
                    stream,
                    &mut *capture.stream_hook,
                    &STREAM_EVENTS,
                    state.cast(),
                );
                let mut params = [format.as_ptr().cast::<u8>()];
                let code = (pw.stream_connect)(
                    stream,
                    DIRECTION_INPUT,
                    PW_ID_ANY,
                    STREAM_FLAG_AUTOCONNECT | STREAM_FLAG_MAP_BUFFERS,
                    params.as_mut_ptr(),
                    1,
                );
                if code < 0 {
                    Err(Error::failed(format!(
                        "PipeWire: pw_stream_connect returned {code}"
                    )))
                } else {
                    Ok(())
                }
            }
        };
        let negotiated = started.and_then(|()| {
            let deadline = Instant::now() + LINK_WAIT;
            loop {
                // SAFETY: read under the loop's lock.
                let (negotiated, error) = unsafe { ((*state).negotiated, (*state).error.clone()) };
                if let Some(error) = error {
                    break Err(Error::failed(error));
                }
                if let Some(negotiated) = negotiated {
                    break Ok(negotiated);
                }
                if !capture.remote.wait_until(deadline) {
                    break Err(Error::failed(format!(
                        "{} did not start streaming",
                        device.name
                    )));
                }
            }
        });
        capture.remote.unlock();
        let (actual, _) = negotiated?;
        let shared = session(actual);
        capture.remote.lock();
        // SAFETY: under the loop's lock.
        unsafe { (*state).shared = Some(shared) };
        capture.remote.unlock();
        Ok(Box::new(capture))
    }
}

/// What a stream's callbacks share with the thread that opened it.
struct StreamState {
    pw: &'static Pw,
    thread_loop: Ptr,
    stream: Ptr,
    buffers: Vec<u64>,
    negotiated: Option<(Mode, Range)>,
    error: Option<String>,
    streaming: bool,
    stopping: bool,
    shared: Option<Arc<Shared>>,
    presenters: Presenters,
    mjpeg: Mjpeg,
}

static STREAM_EVENTS: StreamEvents = StreamEvents {
    version: 0,
    destroy: None,
    state_changed: Some(on_state_changed),
    control_info: None,
    io_changed: None,
    param_changed: Some(on_param_changed),
    add_buffer: None,
    remove_buffer: None,
    process: Some(on_process),
    drained: None,
};

unsafe extern "C" fn on_state_changed(data: Ptr, _old: c_int, state: c_int, error: *const c_char) {
    // SAFETY: the StreamState this listener was added with, under the loop's lock.
    unsafe {
        let stream = &mut *(data as *mut StreamState);
        if state == STREAM_STATE_ERROR {
            let text = if error.is_null() {
                "the stream failed".into()
            } else {
                CStr::from_ptr(error).to_string_lossy().into_owned()
            };
            stream.error = Some(format!("PipeWire: {text}"));
        }
        if (state == STREAM_STATE_ERROR || state == STREAM_STATE_UNCONNECTED)
            && stream.streaming
            && !stream.stopping
            && let Some(shared) = &stream.shared
        {
            shared.end(Error::failed(
                stream
                    .error
                    .clone()
                    .unwrap_or_else(|| "the camera went away".into()),
            ));
        }
        stream.streaming |= state > STREAM_STATE_UNCONNECTED;
        (stream.pw.thread_loop_signal)(stream.thread_loop, false);
    }
}

unsafe extern "C" fn on_param_changed(data: Ptr, id: u32, param: *const u8) {
    // SAFETY: as in on_state_changed; `param` is null or a pod of PipeWire's.
    unsafe {
        let stream = &mut *(data as *mut StreamState);
        if id != pod::PARAM_FORMAT || param.is_null() {
            return;
        }
        stream.negotiated = pod::negotiated(pod::from_raw(param));
        if stream.negotiated.is_none() {
            stream.error = Some("PipeWire settled on a format this library does not read".into());
        } else {
            let mut params = [stream.buffers.as_ptr().cast::<u8>()];
            (stream.pw.stream_update_params)(stream.stream, params.as_mut_ptr(), 1);
        }
        (stream.pw.thread_loop_signal)(stream.thread_loop, false);
    }
}

/// The bytes of a buffer's `index`th data block and its stride (0: not stated).
///
/// # Safety
/// `buffer` is a live, mapped buffer of the stream.
unsafe fn block<'a>(buffer: &SpaBuffer, index: u32) -> Option<(&'a [u8], usize)> {
    if index >= buffer.n_datas {
        return None;
    }
    // SAFETY: the caller's promise; chunk offsets are clamped to the block as PipeWire asks.
    unsafe {
        let data = &*buffer.datas.add(index as usize);
        if data.data.is_null() || data.chunk.is_null() {
            return None;
        }
        let chunk = &*data.chunk;
        let offset = chunk.offset.min(data.maxsize) as usize;
        let size = (chunk.size as usize).min(data.maxsize as usize - offset);
        Some((
            std::slice::from_raw_parts(data.data.cast::<u8>().add(offset), size),
            chunk.stride.max(0) as usize,
        ))
    }
}

unsafe extern "C" fn on_process(data: Ptr) {
    // SAFETY: as in on_state_changed; the dequeued buffer is the stream's until queued back.
    unsafe {
        let stream = &mut *(data as *mut StreamState);
        let buffer = (stream.pw.stream_dequeue_buffer)(stream.stream);
        if buffer.is_null() {
            return;
        }
        if let (Some(shared), Some((mode, range)), Some(spa)) =
            (&stream.shared, stream.negotiated, (*buffer).buffer.as_ref())
            && let Some(first) = block(spa, 0)
        {
            if mode.pixel == PixelFormat::Mjpeg {
                if let Some((width, height, rgb)) = stream.mjpeg.decode(first.0) {
                    let image = Image {
                        width,
                        height,
                        planes: Planes::Rgb24 {
                            data: rgb,
                            stride: width as usize * 3,
                        },
                        range: Range::Full,
                    };
                    shared.frame(&image, &mut stream.presenters);
                }
            } else if let Some(planes) = planes(mode, first, block(spa, 1)) {
                shared.frame(
                    &Image {
                        width: mode.width,
                        height: mode.height,
                        planes,
                        range,
                    },
                    &mut stream.presenters,
                );
            }
        }
        (stream.pw.stream_queue_buffer)(stream.stream, buffer);
    }
}

struct PwCapture {
    remote: Remote,
    stream: Ptr,
    state: *mut StreamState,
    stream_hook: Box<SpaHook>,
}

// SAFETY: the stream and its state are touched under the loop's lock, or after its thread stopped.
unsafe impl Send for PwCapture {}

impl Capture for PwCapture {}

impl Drop for PwCapture {
    fn drop(&mut self) {
        self.remote.lock();
        // SAFETY: under the loop's lock.
        unsafe { (*self.state).stopping = true };
        self.remote.unlock();
        // SAFETY: the loop's thread is joined before the stream and its state go.
        unsafe {
            (self.remote.pw.thread_loop_stop)(self.remote.thread_loop);
            if !self.stream.is_null() {
                (self.remote.pw.stream_destroy)(self.stream);
            }
            drop(Box::from_raw(self.state));
        }
    }
}
