//! One open camera: what its capture thread and the C ABI share, and what the capture thread does
//! with each frame (a copy for a photo when one is asked for, the preview through its target).

use crate::convert::{Fit, Image, Placement, Planes, Range};
use crate::present::{self, Presenter, Status};
use crate::types::{Error, Facing, SessionInfo};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetKind {
    None,
    /// `TarveFrames`: pictures handed to `tarve_surface_present`.
    Frames,
    /// `ISwapChainPanelNative` (Windows, D3D11 renderer): a swap chain this library presents.
    Panel,
    /// `TarveGL` (Linux, Vulkan renderer): pictures drawn into the surface's GL framebuffer.
    Gl,
}

/// Where the preview goes: a `<surface>`'s handle and its size in device pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TargetSpec {
    pub kind: TargetKind,
    pub handle: u64,
    pub width: u32,
    pub height: u32,
    pub fit: Fit,
    /// None: mirrored for front cameras.
    pub mirror: Option<bool>,
}

impl TargetSpec {
    pub const NONE: TargetSpec = TargetSpec {
        kind: TargetKind::None,
        handle: 0,
        width: 0,
        height: 0,
        fit: Fit::Cover,
        mirror: None,
    };
}

/// What keeps a target's surface alive while the library may use it: on Windows the library's own
/// reference to the `ISwapChainPanelNative`, from the runtime's `tarve_surface_target`.
pub type Keep = Option<Arc<dyn std::any::Any + Send + Sync>>;

/// Tells the app's `onEvent` listeners.
pub fn event(event: serde_json::Value) {
    crate::runtime::emit(c"camera.event", event.to_string().as_bytes());
}

/// A recording failed while running: the app hears of it now, `stopRecording` rejects with it.
#[cfg_attr(not(any(windows, target_os = "android")), allow(dead_code))]
pub fn record_error(session: u32, message: &str) {
    event(serde_json::json!({ "session": session, "type": "recordError", "error": message }));
}

/// A frame copied out of the capture for a photo, rows packed.
pub struct OwnedFrame {
    width: u32,
    height: u32,
    range: Range,
    layout: Layout,
    data: Vec<u8>,
}

#[derive(Clone, Copy)]
enum Layout {
    Nv12,
    I420,
    Yuyv,
    Bgrx,
    Rgb24,
}

impl OwnedFrame {
    pub fn copy(image: &Image<'_>) -> OwnedFrame {
        let (w, h) = (image.width as usize, image.height as usize);
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        let mut data = Vec::new();
        let rows = |data: &mut Vec<u8>, plane: &[u8], stride: usize, row: usize, count: usize| {
            for y in 0..count {
                data.extend_from_slice(&plane[y * stride..y * stride + row]);
            }
        };
        let layout = match image.planes {
            Planes::Nv12 {
                y,
                y_stride,
                uv,
                uv_stride,
            } => {
                data.reserve(w * h + cw * 2 * ch);
                rows(&mut data, y, y_stride, w, h);
                rows(&mut data, uv, uv_stride, cw * 2, ch);
                Layout::Nv12
            }
            Planes::Yuv420 {
                y,
                y_stride,
                u,
                v,
                uv_stride,
                uv_step,
            } => {
                data.reserve(w * h + cw * ch * 2);
                rows(&mut data, y, y_stride, w, h);
                for plane in [u, v] {
                    for row in 0..ch {
                        data.extend((0..cw).map(|x| plane[row * uv_stride + x * uv_step]));
                    }
                }
                Layout::I420
            }
            Planes::Yuyv {
                data: plane,
                stride,
            } => {
                rows(&mut data, plane, stride, cw * 4, h);
                Layout::Yuyv
            }
            Planes::Bgrx {
                data: plane,
                stride,
            } => {
                rows(&mut data, plane, stride, w * 4, h);
                Layout::Bgrx
            }
            Planes::Rgb24 {
                data: plane,
                stride,
            } => {
                rows(&mut data, plane, stride, w * 3, h);
                Layout::Rgb24
            }
        };
        OwnedFrame {
            width: image.width,
            height: image.height,
            range: image.range,
            layout,
            data,
        }
    }

    pub fn image(&self) -> Image<'_> {
        let (w, h) = (self.width as usize, self.height as usize);
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        let planes = match self.layout {
            Layout::Nv12 => {
                let (y, uv) = self.data.split_at(w * h);
                Planes::Nv12 {
                    y,
                    y_stride: w,
                    uv,
                    uv_stride: cw * 2,
                }
            }
            Layout::I420 => {
                let (y, chroma) = self.data.split_at(w * h);
                let (u, v) = chroma.split_at(cw * ch);
                Planes::Yuv420 {
                    y,
                    y_stride: w,
                    u,
                    v,
                    uv_stride: cw,
                    uv_step: 1,
                }
            }
            Layout::Yuyv => Planes::Yuyv {
                data: &self.data,
                stride: cw * 4,
            },
            Layout::Bgrx => Planes::Bgrx {
                data: &self.data,
                stride: w * 4,
            },
            Layout::Rgb24 => Planes::Rgb24 {
                data: &self.data,
                stride: w * 3,
            },
        };
        Image {
            width: self.width,
            height: self.height,
            planes,
            range: self.range,
        }
    }
}

struct PhotoSlot {
    frame: Option<OwnedFrame>,
}

/// Clockwise degrees a picture turns to stand upright with the device turned `device` degrees
/// clockwise from its natural orientation (Camera2's JPEG_ORIENTATION arithmetic: a front camera
/// looks the other way, so it sees the device turn the other way). The preview uses it with the
/// UI's turn, a photo with the device's.
pub fn upright_rotation(sensor: u32, facing: Facing, device: u32) -> u32 {
    match facing {
        Facing::Front => (sensor + 360 - device % 360) % 360,
        _ => (sensor + device) % 360,
    }
}

pub struct Shared {
    pub info: SessionInfo,
    target: Mutex<(TargetSpec, Keep)>,
    target_serial: AtomicU64,
    paused: AtomicBool,
    /// Clockwise degrees the UI turned with the device from its natural orientation.
    rotation: AtomicU32,
    photo_wanted: AtomicBool,
    photo: Mutex<PhotoSlot>,
    photo_ready: Condvar,
    pub stop: AtomicBool,
    frames: AtomicU64,
    presented: AtomicU64,
    failed: AtomicU64,
    started: Instant,
    /// Microseconds from `started` to the last frame.
    last_frame: AtomicU64,
    ended: Mutex<Option<Error>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// What `camera_stats` reports.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stats {
    pub frames: u64,
    pub presented: u64,
    pub failed: u64,
    pub uptime_ms: f64,
    /// Milliseconds since the last frame (the uptime before the first).
    pub idle_ms: f64,
    pub ended: bool,
}

impl Shared {
    pub fn new(info: SessionInfo) -> Shared {
        Shared {
            info,
            target: Mutex::new((TargetSpec::NONE, None)),
            target_serial: AtomicU64::new(0),
            paused: AtomicBool::new(false),
            rotation: AtomicU32::new(0),
            photo_wanted: AtomicBool::new(false),
            photo: Mutex::new(PhotoSlot { frame: None }),
            photo_ready: Condvar::new(),
            stop: AtomicBool::new(false),
            frames: AtomicU64::new(0),
            presented: AtomicU64::new(0),
            failed: AtomicU64::new(0),
            started: Instant::now(),
            last_frame: AtomicU64::new(0),
            ended: Mutex::new(None),
        }
    }

    pub fn id(&self) -> u32 {
        self.info.session
    }

    /// The preview's next frames go to `spec`, its surface held by `keep` (the capture thread
    /// picks it up at its next frame; the previous surface's hold goes once nothing uses it).
    pub fn set_target(&self, spec: TargetSpec, keep: Keep) {
        *lock(&self.target) = (spec, keep);
        self.target_serial.fetch_add(1, Ordering::Release);
    }

    fn target(&self) -> (TargetSpec, Keep) {
        lock(&self.target).clone()
    }

    /// The app went away (`true`) or came back: photos fail at once while it is away.
    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Release);
        self.wake_photos();
        event(
            serde_json::json!({ "session": self.id(), "type": if paused { "paused" } else { "resumed" } }),
        );
    }

    pub fn set_rotation(&self, degrees: u32) {
        self.rotation
            .store(degrees % 360 / 90 * 90, Ordering::Relaxed);
        self.target_serial.fetch_add(1, Ordering::Release);
    }

    pub fn rotation(&self) -> u32 {
        self.rotation.load(Ordering::Relaxed)
    }

    pub fn stats(&self) -> Stats {
        let now = self.started.elapsed().as_micros() as u64;
        let frames = self.frames.load(Ordering::Relaxed);
        let last = self.last_frame.load(Ordering::Relaxed);
        Stats {
            frames,
            presented: self.presented.load(Ordering::Relaxed),
            failed: self.failed.load(Ordering::Relaxed),
            uptime_ms: now as f64 / 1000.0,
            idle_ms: now.saturating_sub(last) as f64 / 1000.0,
            ended: lock(&self.ended).is_some(),
        }
    }

    /// The capture stopped on its own (unplugged, taken by another app, failed): photos waiting
    /// fail with `error`, and the app hears of it.
    pub fn end(&self, error: Error) {
        let message = serde_json::json!({ "session": self.id(), "type": "ended", "code": error.code, "error": error.message });
        *lock(&self.ended) = Some(error);
        self.wake_photos();
        event(message);
    }

    /// The app closed the session: photos waiting fail at once.
    pub fn close(&self) {
        lock(&self.ended).get_or_insert_with(|| Error::failed("the camera was closed"));
        self.wake_photos();
    }

    /// Under the photo lock, so a photo between its check and its wait does not miss it.
    fn wake_photos(&self) {
        let _slot = lock(&self.photo);
        self.photo_ready.notify_all();
    }

    pub fn ended(&self) -> Option<Error> {
        lock(&self.ended).clone()
    }

    /// The next frame, copied (for a photo); fails when none comes within `timeout`.
    pub fn next_frame(&self, timeout: Duration) -> crate::types::Result<OwnedFrame> {
        let deadline = Instant::now() + timeout;
        let mut slot = lock(&self.photo);
        slot.frame = None;
        self.photo_wanted.store(true, Ordering::Release);
        let result = loop {
            if let Some(frame) = slot.frame.take() {
                break Ok(frame);
            }
            if let Some(error) = self.ended() {
                break Err(error);
            }
            if self.paused.load(Ordering::Acquire) {
                break Err(Error::failed(
                    "the camera is paused while the app is in the background",
                ));
            }
            let now = Instant::now();
            if now >= deadline {
                break Err(Error::failed(format!(
                    "no frame from the camera within {} ms",
                    timeout.as_millis()
                )));
            }
            slot = self
                .photo_ready
                .wait_timeout(slot, deadline - now)
                .unwrap_or_else(|poison| poison.into_inner())
                .0;
        };
        self.photo_wanted.store(false, Ordering::Release);
        result
    }

    /// Called by the capture thread with each frame.
    pub fn frame(&self, image: &Image<'_>, presenters: &mut Presenters) {
        self.frames.fetch_add(1, Ordering::Relaxed);
        self.last_frame
            .store(self.started.elapsed().as_micros() as u64, Ordering::Relaxed);
        if self.photo_wanted.load(Ordering::Acquire) {
            let mut slot = lock(&self.photo);
            if slot.frame.is_none() {
                slot.frame = Some(OwnedFrame::copy(image));
                self.photo_ready.notify_all();
            }
        }
        let serial = self.target_serial.load(Ordering::Acquire);
        if serial != presenters.serial {
            presenters.serial = serial;
            let (spec, keep) = self.target();
            presenters.retarget(spec, keep);
        }
        let Some(presenter) = presenters.current.as_mut() else {
            return;
        };
        let spec = presenters.spec;
        let placement = Placement {
            rotation: upright_rotation(self.info.orientation, self.info.facing, self.rotation()),
            mirror: spec.mirror.unwrap_or(self.info.facing == Facing::Front),
            fit: spec.fit,
        };
        match presenter.present(image, placement) {
            Status::Shown => {
                self.presented.fetch_add(1, Ordering::Relaxed);
            }
            // Nothing shown, nothing wrong (a GL surface with no free image yet).
            Status::Skipped => {}
            Status::Gone => {
                self.failed.fetch_add(1, Ordering::Relaxed);
                presenters.current = None;
            }
            Status::Failed(message) => {
                self.failed.fetch_add(1, Ordering::Relaxed);
                presenters.current = None;
                event(
                    serde_json::json!({ "session": self.id(), "type": "previewError", "error": message }),
                );
            }
        }
    }
}

/// The preview presenter a capture thread keeps (GPU objects live on the thread that made them).
pub struct Presenters {
    serial: u64,
    spec: TargetSpec,
    current: Option<Box<dyn Presenter>>,
}

impl Default for Presenters {
    fn default() -> Self {
        Presenters {
            serial: 0,
            spec: TargetSpec::NONE,
            current: None,
        }
    }
}

impl Presenters {
    fn retarget(&mut self, spec: TargetSpec, keep: Keep) {
        let same_surface = self.spec.kind == spec.kind && self.spec.handle == spec.handle;
        self.spec = spec;
        if spec.kind == TargetKind::None {
            self.current = None;
            return;
        }
        if same_surface && let Some(current) = self.current.as_mut() {
            current.resize(spec.width, spec.height);
            return;
        }
        self.current = None;
        match present::create(&spec, keep) {
            Ok(presenter) => self.current = Some(presenter),
            Err(message) => event(serde_json::json!({ "type": "previewError", "error": message })),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotations_follow_camera2() {
        // A back sensor mounted at 90° (Camera2's getJpegOrientation: sensor + device).
        assert_eq!(
            [0, 90, 180, 270].map(|d| upright_rotation(90, Facing::Back, d)),
            [90, 180, 270, 0]
        );
        // A front sensor at 270° (sensor - device).
        assert_eq!(
            [0, 90, 180, 270].map(|d| upright_rotation(270, Facing::Front, d)),
            [270, 180, 90, 0]
        );
        // Desktop webcams: never turned.
        assert_eq!(upright_rotation(0, Facing::External, 0), 0);
        assert_eq!(upright_rotation(0, Facing::Front, 0), 0);
    }

    #[test]
    fn a_copied_frame_packs_its_rows() {
        // NV12 2x2 with padded rows (stride 4); interleaved YUV_420_888 to I420.
        let y = [1, 2, 0, 0, 3, 4, 0, 0];
        let uv = [5, 6, 0, 0];
        let image = Image {
            width: 2,
            height: 2,
            planes: Planes::Nv12 {
                y: &y,
                y_stride: 4,
                uv: &uv,
                uv_stride: 4,
            },
            range: Range::Limited,
        };
        let copy = OwnedFrame::copy(&image);
        assert_eq!(copy.data, [1, 2, 3, 4, 5, 6]);
        let Planes::Nv12 {
            y_stride,
            uv_stride,
            ..
        } = copy.image().planes
        else {
            panic!("layout")
        };
        assert_eq!((y_stride, uv_stride), (2, 2));
        let (u, v) = ([7, 0, 9], [8, 0, 10]);
        let y = [1, 2, 3, 4];
        let image = Image {
            width: 2,
            height: 2,
            planes: Planes::Yuv420 {
                y: &y,
                y_stride: 2,
                u: &u,
                v: &v,
                uv_stride: 4,
                uv_step: 2,
            },
            range: Range::Full,
        };
        assert_eq!(OwnedFrame::copy(&image).data, [1, 2, 3, 4, 7, 8]);
    }
}
