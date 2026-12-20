//! Android: Camera2 through the NDK (`ACameraManager`). Frames come from an `AImageReader` of
//! YUV_420_888 on the reader's own thread; recordings go through the platform's H.264 encoder.
//! The CAMERA permission is the app's: the plugin asks for it through the core's permission flow,
//! so `permission` here is never the way to it.
//!
//! The NDK calls back with a context pointer; it carries a key into `LIVE`, not a pointer, so a
//! callback that comes after its session closed finds nothing instead of freed memory.

mod ndk;
mod record;

use crate::backend::{Backend, Capture};
use crate::convert::{Image, Planes, Range};
use crate::session::{Presenters, Shared, upright_rotation};
use crate::types::{
    Device, Error, ErrorCode, Facing, Mode, Permission, PixelFormat, Recording, Result,
};
use ndk::*;
use std::collections::HashMap;
use std::ffi::{CStr, CString, c_int, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

/// Images the reader holds: one being converted, one being filled, one spare.
const READER_IMAGES: i32 = 3;

struct Stream {
    shared: Arc<Shared>,
    presenters: Mutex<Presenters>,
}

// SAFETY: Android's only presenter is `Frames` (plain memory and a function pointer); the mutex
// keeps the reader's callbacks from using it at once.
unsafe impl Send for Stream {}
unsafe impl Sync for Stream {}

static LIVE: Mutex<Option<HashMap<usize, Arc<Stream>>>> = Mutex::new(None);
static NEXT_KEY: AtomicUsize = AtomicUsize::new(1);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poison| poison.into_inner())
}

fn live(key: usize) -> Option<Arc<Stream>> {
    lock(&LIVE)
        .as_ref()
        .and_then(|streams| streams.get(&key).cloned())
}

fn status_error(what: &str, status: camera_status_t) -> Error {
    let code = match status {
        ACAMERA_ERROR_PERMISSION_DENIED | ACAMERA_ERROR_CAMERA_DISABLED => ErrorCode::Permission,
        ACAMERA_ERROR_CAMERA_IN_USE | ACAMERA_ERROR_MAX_CAMERA_IN_USE => ErrorCode::Busy,
        ACAMERA_ERROR_CAMERA_DISCONNECTED => ErrorCode::NotFound,
        _ => ErrorCode::Failed,
    };
    Error::new(code, format!("{what} failed ({status})"))
}

fn check(what: &str, status: camera_status_t) -> Result<()> {
    if status == ACAMERA_OK {
        Ok(())
    } else {
        Err(status_error(what, status))
    }
}

struct Manager(*mut ACameraManager);

// SAFETY: ACameraManager is thread-safe.
unsafe impl Send for Manager {}

impl Manager {
    fn new() -> Result<Manager> {
        // SAFETY: a new manager, deleted by Drop.
        let manager = unsafe { ACameraManager_create() };
        if manager.is_null() {
            Err(Error::failed("ACameraManager_create failed"))
        } else {
            Ok(Manager(manager))
        }
    }
}

impl Drop for Manager {
    fn drop(&mut self) {
        // SAFETY: this manager's own.
        unsafe { ACameraManager_delete(self.0) };
    }
}

/// A camera's characteristics, freed on drop.
struct Characteristics(*mut ACameraMetadata);

impl Drop for Characteristics {
    fn drop(&mut self) {
        // SAFETY: metadata the manager gave.
        unsafe { ACameraMetadata_free(self.0) };
    }
}

impl Characteristics {
    /// The values of `tag` as `T`s (empty when the camera does not state it).
    fn values<T: Copy>(&self, tag: u32) -> &[T] {
        let mut entry = ACameraMetadata_const_entry {
            tag: 0,
            kind: 0,
            count: 0,
            data: std::ptr::null(),
        };
        // SAFETY: live metadata; the entry's data lives as long as it, as `count` values of the
        // tag's type, which callers name.
        unsafe {
            if ACameraMetadata_getConstEntry(self.0, tag, &mut entry) != ACAMERA_OK
                || entry.data.is_null()
            {
                return &[];
            }
            std::slice::from_raw_parts(entry.data.cast::<T>(), entry.count as usize)
        }
    }
}

/// The modes of a camera's YUV_420_888 outputs: each size at each frame rate of the auto-exposure
/// ranges it can reach (its minimum frame duration bounds it).
fn modes(characteristics: &Characteristics) -> Vec<Mode> {
    let configs: &[i32] = characteristics.values(ACAMERA_SCALER_AVAILABLE_STREAM_CONFIGURATIONS);
    let durations: &[i64] = characteristics.values(ACAMERA_SCALER_AVAILABLE_MIN_FRAME_DURATIONS);
    let ranges: &[i32] = characteristics.values(ACAMERA_CONTROL_AE_AVAILABLE_TARGET_FPS_RANGES);
    let mut tops: Vec<i32> = ranges
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&[_, top]| top)
        .collect();
    tops.sort_unstable();
    tops.dedup();
    let mut modes = Vec::new();
    for &[format, width, height, input] in configs.as_chunks::<4>().0 {
        if format != AIMAGE_FORMAT_YUV_420_888
            || input != ACAMERA_SCALER_AVAILABLE_STREAM_CONFIGURATIONS_OUTPUT
            || width <= 0
            || height <= 0
        {
            continue;
        }
        let min_duration = durations
            .as_chunks::<4>()
            .0
            .iter()
            .find(|d| {
                d[0] == i64::from(format) && d[1] == i64::from(width) && d[2] == i64::from(height)
            })
            .map(|d| d[3])
            .filter(|&ns| ns > 0);
        let top = min_duration.map_or(f64::INFINITY, |ns| 1e9 / ns as f64);
        for &fps in tops.iter().filter(|&&fps| f64::from(fps) <= top + 0.5) {
            modes.push(Mode {
                width: width as u32,
                height: height as u32,
                fps: f64::from(fps),
                pixel: PixelFormat::Yuv420,
            });
        }
    }
    modes
}

fn characteristics(manager: &Manager, id: &CStr) -> Result<Characteristics> {
    let mut metadata = std::ptr::null_mut();
    // SAFETY: a live manager and a camera id it listed.
    check("ACameraManager_getCameraCharacteristics", unsafe {
        ACameraManager_getCameraCharacteristics(manager.0, id.as_ptr(), &mut metadata)
    })?;
    Ok(Characteristics(metadata))
}

/// The auto-exposure range for `fps`: the fixed one when there is, else the widest that tops at it.
fn fps_range(characteristics: &Characteristics, fps: f64) -> Option<[i32; 2]> {
    let ranges: &[i32] = characteristics.values(ACAMERA_CONTROL_AE_AVAILABLE_TARGET_FPS_RANGES);
    let want = fps.round() as i32;
    ranges
        .as_chunks::<2>()
        .0
        .iter()
        .copied()
        .filter(|range| range[1] == want)
        .max_by_key(|range| range[0])
}

pub struct Camera2;

impl Backend for Camera2 {
    fn name(&self) -> &'static str {
        "camera2"
    }

    fn list(&self) -> Result<Vec<Device>> {
        let manager = Manager::new()?;
        let mut list = std::ptr::null_mut::<ACameraIdList>();
        // SAFETY: a live manager; the list is deleted below.
        check("ACameraManager_getCameraIdList", unsafe {
            ACameraManager_getCameraIdList(manager.0, &mut list)
        })?;
        // SAFETY: the list the manager gave, read then deleted.
        let ids: Vec<CString> = unsafe {
            let ids = (0..(*list).num_cameras as usize)
                .map(|i| CStr::from_ptr(*(*list).camera_ids.add(i)).to_owned())
                .collect();
            ACameraManager_deleteCameraIdList(list);
            ids
        };
        let mut devices = Vec::new();
        for id in ids {
            let characteristics = characteristics(&manager, &id)?;
            let facing = match characteristics.values::<u8>(ACAMERA_LENS_FACING).first() {
                Some(&ACAMERA_LENS_FACING_FRONT) => Facing::Front,
                Some(&ACAMERA_LENS_FACING_BACK) => Facing::Back,
                Some(_) => Facing::External,
                None => Facing::Unknown,
            };
            let orientation = characteristics
                .values::<i32>(ACAMERA_SENSOR_ORIENTATION)
                .first()
                .map_or(0, |&degrees| degrees.rem_euclid(360) as u32);
            let modes = modes(&characteristics);
            if modes.is_empty() {
                continue;
            }
            let id = id.to_string_lossy().into_owned();
            let side = match facing {
                Facing::Front => "Front",
                Facing::Back => "Back",
                Facing::External => "External",
                Facing::Unknown => "",
            };
            devices.push(Device::with_modes(
                id.clone(),
                format!("{side} camera {id}").trim().to_string(),
                facing,
                orientation,
                modes,
            ));
        }
        Ok(devices)
    }

    fn permission(&self, _request: bool) -> Result<Permission> {
        Err(Error::new(
            ErrorCode::Unsupported,
            "on Android the CAMERA permission goes through app.requestPermissions",
        ))
    }

    fn recording(&self) -> bool {
        true
    }

    fn open(
        &self,
        device: &Device,
        mode: Mode,
        session: &dyn Fn(Mode) -> Arc<Shared>,
    ) -> Result<Box<dyn Capture>> {
        let manager = Manager::new()?;
        let id = CString::new(device.id.as_str())
            .map_err(|_| Error::new(ErrorCode::NotFound, "bad camera id"))?;
        let range = fps_range(&characteristics(&manager, &id)?, mode.fps);
        let key = NEXT_KEY.fetch_add(1, Ordering::Relaxed);
        let mut capture = Camera2Capture {
            key,
            manager,
            id,
            device: std::ptr::null_mut(),
            reader: std::ptr::null_mut(),
            window: std::ptr::null_mut(),
            running: None,
            range,
            mode,
            orientation: device.orientation,
            facing: device.facing,
            shared: None,
            recorder: None,
        };
        // SAFETY: NDK objects owned by `capture` and freed by its Drop, whatever fails here.
        unsafe {
            let status = AImageReader_new(
                mode.width as i32,
                mode.height as i32,
                AIMAGE_FORMAT_YUV_420_888,
                READER_IMAGES,
                &mut capture.reader,
            );
            if status != 0 || capture.reader.is_null() {
                return Err(Error::failed(format!("AImageReader_new failed ({status})")));
            }
            if AImageReader_getWindow(capture.reader, &mut capture.window) != 0
                || capture.window.is_null()
            {
                return Err(Error::failed("AImageReader_getWindow failed"));
            }
        }
        capture.open_device()?;
        let shared = session(Mode {
            fps: range.map_or(mode.fps, |range| f64::from(range[1])),
            ..mode
        });
        lock(&LIVE).get_or_insert_with(HashMap::new).insert(
            key,
            Arc::new(Stream {
                shared: shared.clone(),
                presenters: Mutex::new(Presenters::default()),
            }),
        );
        capture.shared = Some(shared);
        // SAFETY: the reader's listener: copied by the NDK, calling back with the key.
        unsafe {
            let mut listener = AImageReader_ImageListener {
                context: key as *mut c_void,
                on_image_available: Some(on_image),
            };
            AImageReader_setImageListener(capture.reader, &mut listener);
        }
        capture.restart(false)?;
        Ok(Box::new(capture))
    }
}

/// A capture session and what it was made of.
struct Running {
    session: *mut ACameraCaptureSession,
    container: *mut ACaptureSessionOutputContainer,
    outputs: Vec<*mut ACaptureSessionOutput>,
    targets: Vec<*mut ACameraOutputTarget>,
    request: *mut ACaptureRequest,
}

impl Running {
    /// A session drawing into `windows` with one repeating request of `template`.
    ///
    /// # Safety
    /// `device` is open and `windows` live while the session runs.
    unsafe fn start(
        device: *mut ACameraDevice,
        windows: &[*mut ANativeWindow],
        template: c_int,
        range: Option<[i32; 2]>,
    ) -> Result<Running> {
        let mut running = Running {
            session: std::ptr::null_mut(),
            container: std::ptr::null_mut(),
            outputs: Vec::new(),
            targets: Vec::new(),
            request: std::ptr::null_mut(),
        };
        // SAFETY: the caller's promise; every object lands in `running`, whose Drop frees it.
        unsafe {
            check(
                "ACaptureSessionOutputContainer_create",
                ACaptureSessionOutputContainer_create(&mut running.container),
            )?;
            check(
                "ACameraDevice_createCaptureRequest",
                ACameraDevice_createCaptureRequest(device, template, &mut running.request),
            )?;
            for &window in windows {
                let mut output = std::ptr::null_mut();
                check(
                    "ACaptureSessionOutput_create",
                    ACaptureSessionOutput_create(window, &mut output),
                )?;
                running.outputs.push(output);
                check(
                    "ACaptureSessionOutputContainer_add",
                    ACaptureSessionOutputContainer_add(running.container, output),
                )?;
                let mut target = std::ptr::null_mut();
                check(
                    "ACameraOutputTarget_create",
                    ACameraOutputTarget_create(window, &mut target),
                )?;
                running.targets.push(target);
                check(
                    "ACaptureRequest_addTarget",
                    ACaptureRequest_addTarget(running.request, target),
                )?;
            }
            if let Some(range) = range {
                ACaptureRequest_setEntry_i32(
                    running.request,
                    ACAMERA_CONTROL_AE_TARGET_FPS_RANGE,
                    2,
                    range.as_ptr(),
                );
            }
            let callbacks = ACameraCaptureSession_stateCallbacks {
                context: std::ptr::null_mut(),
                on_closed: None,
                on_ready: None,
                on_active: None,
            };
            check(
                "ACameraDevice_createCaptureSession",
                ACameraDevice_createCaptureSession(
                    device,
                    running.container,
                    &callbacks,
                    &mut running.session,
                ),
            )?;
            let mut requests = [running.request];
            check(
                "ACameraCaptureSession_setRepeatingRequest",
                ACameraCaptureSession_setRepeatingRequest(
                    running.session,
                    std::ptr::null_mut(),
                    1,
                    requests.as_mut_ptr(),
                    std::ptr::null_mut(),
                ),
            )?;
        }
        Ok(running)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        // SAFETY: objects `start` made.
        unsafe {
            if !self.session.is_null() {
                ACameraCaptureSession_stopRepeating(self.session);
                ACameraCaptureSession_close(self.session);
            }
            if !self.request.is_null() {
                ACaptureRequest_free(self.request);
            }
            for &target in &self.targets {
                ACameraOutputTarget_free(target);
            }
            for &output in &self.outputs {
                ACaptureSessionOutput_free(output);
            }
            if !self.container.is_null() {
                ACaptureSessionOutputContainer_free(self.container);
            }
        }
    }
}

struct Camera2Capture {
    key: usize,
    manager: Manager,
    id: CString,
    /// Null while paused (the app in the background).
    device: *mut ACameraDevice,
    reader: *mut AImageReader,
    /// The reader's own window (not released here).
    window: *mut ANativeWindow,
    running: Option<Running>,
    range: Option<[i32; 2]>,
    mode: Mode,
    orientation: u32,
    facing: Facing,
    shared: Option<Arc<Shared>>,
    recorder: Option<record::Recorder>,
}

// SAFETY: the NDK's camera objects are thread-safe; the capture is used from one thread at a time.
unsafe impl Send for Camera2Capture {}

impl Camera2Capture {
    /// Opens the camera; its callbacks carry this capture's key.
    fn open_device(&mut self) -> Result<()> {
        let mut callbacks = ACameraDevice_StateCallbacks {
            context: self.key as *mut c_void,
            on_disconnected: Some(on_disconnected),
            on_error: Some(on_error),
        };
        // SAFETY: a live manager and a camera id it listed; the NDK copies the callbacks.
        check("ACameraManager_openCamera", unsafe {
            ACameraManager_openCamera(
                self.manager.0,
                self.id.as_ptr(),
                &mut callbacks,
                &mut self.device,
            )
        })
    }

    /// (Re)makes the session: the preview, and the recorder's surface while recording. Paused,
    /// there is no device: the session starts again on resume.
    fn restart(&mut self, recording: bool) -> Result<()> {
        self.running = None;
        if self.device.is_null() {
            return Ok(());
        }
        let mut windows = vec![self.window];
        if recording && let Some(recorder) = &self.recorder {
            windows.push(recorder.window());
        }
        let template = if recording {
            TEMPLATE_RECORD
        } else {
            TEMPLATE_PREVIEW
        };
        // SAFETY: the open device and live windows (the recorder outlives its session).
        self.running =
            Some(unsafe { Running::start(self.device, &windows, template, self.range)? });
        Ok(())
    }
}

impl Capture for Camera2Capture {
    fn record_start(&mut self, path: &str, bitrate: u32) -> Result<()> {
        if self.recorder.is_some() {
            return Err(Error::new(ErrorCode::Busy, "already recording"));
        }
        let rotation = self.shared.as_ref().map_or(0, |shared| shared.rotation());
        let session = self.shared.as_ref().map_or(0, |shared| shared.id());
        let fps = self
            .range
            .map_or(self.mode.fps, |range| f64::from(range[1]));
        let recorder = record::Recorder::start(
            path,
            self.mode.width,
            self.mode.height,
            fps,
            bitrate,
            upright_rotation(self.orientation, self.facing, rotation),
            session,
        )?;
        self.recorder = Some(recorder);
        if let Err(error) = self.restart(true) {
            self.recorder = None;
            self.restart(false)?;
            return Err(error);
        }
        Ok(())
    }

    fn record_stop(&mut self) -> Result<Recording> {
        let Some(recorder) = self.recorder.take() else {
            return Err(Error::new(ErrorCode::Failed, "not recording"));
        };
        // The preview alone again, then the encoder's end of stream.
        let restarted = self.restart(false);
        let recording = recorder.finish();
        restarted?;
        recording
    }

    fn set_paused(&mut self, paused: bool) -> Result<()> {
        if paused == self.device.is_null() {
            return Ok(());
        }
        if paused {
            // The session, then the device: the camera is free for other apps meanwhile.
            self.running = None;
            // SAFETY: the open device, its session closed.
            unsafe { ACameraDevice_close(self.device) };
            self.device = std::ptr::null_mut();
            return Ok(());
        }
        self.open_device()?;
        self.restart(self.recorder.is_some())
    }
}

impl Drop for Camera2Capture {
    fn drop(&mut self) {
        self.running = None;
        // SAFETY: the device and reader this capture opened; deleting the reader stops its thread,
        // so no frame callback runs after it.
        unsafe {
            if !self.device.is_null() {
                ACameraDevice_close(self.device);
            }
            if !self.reader.is_null() {
                AImageReader_delete(self.reader);
            }
        }
        self.recorder = None;
        lock(&LIVE)
            .as_mut()
            .and_then(|streams| streams.remove(&self.key));
    }
}

unsafe extern "C" fn on_disconnected(context: *mut c_void, _device: *mut ACameraDevice) {
    let _ = catch_unwind(|| {
        if let Some(stream) = live(context as usize) {
            stream.shared.end(Error::new(
                ErrorCode::NotFound,
                "the camera was disconnected",
            ));
        }
    });
}

unsafe extern "C" fn on_error(context: *mut c_void, _device: *mut ACameraDevice, error: c_int) {
    let _ = catch_unwind(|| {
        if let Some(stream) = live(context as usize) {
            // ERROR_CAMERA_IN_USE, ERROR_MAX_CAMERAS_IN_USE, ERROR_CAMERA_DISABLED; else device or service.
            let code = match error {
                1 | 2 => ErrorCode::Busy,
                3 => ErrorCode::Permission,
                _ => ErrorCode::Failed,
            };
            stream.shared.end(Error::new(
                code,
                format!("the camera failed (error {error})"),
            ));
        }
    });
}

unsafe extern "C" fn on_image(context: *mut c_void, reader: *mut AImageReader) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let mut image = std::ptr::null_mut();
        // SAFETY: the reader calling back; the image is returned to it below.
        if unsafe { AImageReader_acquireLatestImage(reader, &mut image) } != 0 || image.is_null() {
            return;
        }
        if let Some(stream) = live(context as usize) {
            // SAFETY: an acquired image, read before it is deleted.
            unsafe { present(&stream, image) };
        }
        // SAFETY: the image acquired above.
        unsafe { AImage_delete(image) };
    }));
}

/// Hands an acquired YUV_420_888 image to the session.
///
/// # Safety
/// `image` is acquired and alive for the call.
unsafe fn present(stream: &Stream, image: *mut AImage) {
    // SAFETY: the caller's promise; plane pointers live as long as the image.
    unsafe {
        let (mut width, mut height) = (0, 0);
        AImage_getWidth(image, &mut width);
        AImage_getHeight(image, &mut height);
        let mut planes = [(std::ptr::null_mut::<u8>(), 0, 0, 0); 3];
        for (index, plane) in planes.iter_mut().enumerate() {
            let index = index as c_int;
            if AImage_getPlaneData(image, index, &mut plane.0, &mut plane.1) != 0
                || AImage_getPlaneRowStride(image, index, &mut plane.2) != 0
                || AImage_getPlanePixelStride(image, index, &mut plane.3) != 0
                || plane.0.is_null()
            {
                return;
            }
        }
        let bytes = |(data, length, _, _): (*mut u8, c_int, i32, i32)| {
            std::slice::from_raw_parts(data.cast_const(), length.max(0) as usize)
        };
        let image = Image {
            width: width.max(0) as u32,
            height: height.max(0) as u32,
            planes: Planes::Yuv420 {
                y: bytes(planes[0]),
                y_stride: planes[0].2.max(0) as usize,
                u: bytes(planes[1]),
                v: bytes(planes[2]),
                uv_stride: planes[1].2.max(0) as usize,
                uv_step: planes[1].3.max(1) as usize,
            },
            // YUV_420_888 from the camera is JFIF (full range).
            range: Range::Full,
        };
        stream.shared.frame(&image, &mut lock(&stream.presenters));
    }
}
