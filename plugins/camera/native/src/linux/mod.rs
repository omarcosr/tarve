//! Linux: the PipeWire camera portal (`org.freedesktop.portal.Camera`) where a desktop portal
//! offers cameras, else V4L2 devices (`/dev/video*`) straight. The choice is made by the calls
//! that look for cameras, not when the library loads, and made again while no camera is open (a
//! portal, or a camera, may have come since); the user's answer stays the process's, and the
//! portal's connection too until the session bus drops it (the next look connects again).

pub mod gl;
mod pipewire;
mod pod;
mod portal;
mod v4l2;

use crate::backend::{Backend, Capture};
use crate::convert::Planes;
use crate::session::Shared;
use crate::types::{Device, Mode, Permission, PixelFormat, Result};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

pub fn backend() -> Box<dyn Backend> {
    Box::new(Linux::new(decide))
}

static PORTAL: portal::Portal = portal::Portal::new(portal::Dbus::connect);

fn decide() -> Arc<dyn Backend> {
    choose(&PORTAL, pipewire::available)
}

/// The portal where a desktop portal has cameras and libpipewire loads, else V4L2.
fn choose(portal: &'static portal::Portal, pipewire: fn() -> bool) -> Arc<dyn Backend> {
    if portal.present() && pipewire() {
        Arc::new(pipewire::PipeWire::new(portal))
    } else {
        Arc::new(v4l2::V4l2)
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poison| poison.into_inner())
}

struct Linux {
    decide: fn() -> Arc<dyn Backend>,
    chosen: Mutex<Option<Arc<dyn Backend>>>,
    /// Cameras open through the chosen stack: it stays while there are.
    open: Arc<AtomicUsize>,
}

impl Linux {
    fn new(decide: fn() -> Arc<dyn Backend>) -> Linux {
        Linux {
            decide,
            chosen: Mutex::new(None),
            open: Arc::default(),
        }
    }

    /// Chosen again unless a camera is open.
    fn looking(&self) -> Arc<dyn Backend> {
        let mut chosen = lock(&self.chosen);
        if chosen.is_none() || self.open.load(Ordering::Acquire) == 0 {
            *chosen = Some((self.decide)());
        }
        chosen.clone().expect("chosen above")
    }

    /// The stack the last look chose.
    fn current(&self) -> Arc<dyn Backend> {
        let chosen = lock(&self.chosen).clone();
        chosen.unwrap_or_else(|| self.looking())
    }
}

/// A capture of the chosen stack, counted while it runs.
struct Counted {
    capture: Option<Box<dyn Capture>>,
    open: Arc<AtomicUsize>,
}

impl Capture for Counted {}

impl Drop for Counted {
    fn drop(&mut self) {
        drop(self.capture.take());
        self.open.fetch_sub(1, Ordering::Release);
    }
}

impl Backend for Linux {
    fn name(&self) -> &'static str {
        self.current().name()
    }

    fn list(&self) -> Result<Vec<Device>> {
        self.looking().list()
    }

    fn permission(&self, request: bool) -> Result<Permission> {
        self.looking().permission(request)
    }

    fn recording(&self) -> bool {
        false
    }

    /// With the stack whose list found `device`.
    fn open(
        &self,
        device: &Device,
        mode: Mode,
        session: &dyn Fn(Mode) -> Arc<Shared>,
    ) -> Result<Box<dyn Capture>> {
        let chosen = self.current();
        // Counted before it opens: a look meanwhile keeps the stack this camera opens on.
        self.open.fetch_add(1, Ordering::AcqRel);
        match chosen.open(device, mode, session) {
            Ok(capture) => Ok(Box::new(Counted {
                capture: Some(capture),
                open: self.open.clone(),
            })),
            Err(error) => {
                self.open.fetch_sub(1, Ordering::Release);
                Err(error)
            }
        }
    }
}

/// The planes of a frame `mode` describes from its memory: the planes one after another in one
/// block (V4L2, most PipeWire sources), or the chroma in a second block (libcamera's NV12).
/// `stride` 0: rows packed.
pub fn planes<'a>(
    mode: Mode,
    first: (&'a [u8], usize),
    second: Option<(&'a [u8], usize)>,
) -> Option<Planes<'a>> {
    let (bytes, stated) = first;
    let (width, rows) = (mode.width as usize, mode.height as usize);
    let chroma_rows = rows.div_ceil(2);
    let packed = |bpp: usize| if stated > 0 { stated } else { width * bpp };
    match mode.pixel {
        PixelFormat::Nv12 => {
            let stride = packed(1);
            let y = bytes.get(..stride * rows)?;
            let (uv, uv_stride) = match second {
                Some((uv, uv_stride)) => (uv, if uv_stride > 0 { uv_stride } else { stride }),
                None => (
                    bytes.get(stride * rows..stride * rows + stride * chroma_rows)?,
                    stride,
                ),
            };
            (uv.len() >= uv_stride * chroma_rows).then_some(Planes::Nv12 {
                y,
                y_stride: stride,
                uv,
                uv_stride,
            })
        }
        PixelFormat::Yuv420 => {
            let stride = packed(1);
            let uv_stride = stride.div_ceil(2);
            let y = bytes.get(..stride * rows)?;
            let u = bytes.get(stride * rows..stride * rows + uv_stride * chroma_rows)?;
            let v = bytes.get(
                stride * rows + uv_stride * chroma_rows
                    ..stride * rows + 2 * uv_stride * chroma_rows,
            )?;
            Some(Planes::Yuv420 {
                y,
                y_stride: stride,
                u,
                v,
                uv_stride,
                uv_step: 1,
            })
        }
        PixelFormat::Yuyv => {
            let stride = packed(2);
            Some(Planes::Yuyv {
                data: bytes.get(..stride * rows)?,
                stride,
            })
        }
        PixelFormat::Bgrx => {
            let stride = packed(4);
            Some(Planes::Bgrx {
                data: bytes.get(..stride * rows)?,
                stride,
            })
        }
        PixelFormat::Rgb24 => {
            let stride = packed(3);
            Some(Planes::Rgb24 {
                data: bytes.get(..stride * rows)?,
                stride,
            })
        }
        PixelFormat::Mjpeg => None,
    }
}

/// MJPEG frames decoded into one buffer reused from frame to frame.
#[derive(Default)]
pub struct Mjpeg {
    rgb: Vec<u8>,
}

impl Mjpeg {
    /// The frame as packed RGB; None for a damaged frame (some webcams send a few at start).
    pub fn decode(&mut self, jpeg: &[u8]) -> Option<(u32, u32, &[u8])> {
        use zune_jpeg::zune_core::colorspace::ColorSpace;
        use zune_jpeg::zune_core::options::DecoderOptions;
        let mut decoder = zune_jpeg::JpegDecoder::new_with_options(
            jpeg,
            DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGB),
        );
        decoder.decode_headers().ok()?;
        let info = decoder.info()?;
        let size = decoder.output_buffer_size()?;
        self.rgb.resize(size, 0);
        decoder.decode_into(&mut self.rgb).ok()?;
        Some((u32::from(info.width), u32::from(info.height), &self.rgb))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nv12_planes_come_from_one_block_or_two() {
        let mode = Mode {
            width: 4,
            height: 2,
            fps: 30.0,
            pixel: PixelFormat::Nv12,
        };
        let one = [1u8; 8 * 3];
        let Some(Planes::Nv12 {
            y,
            y_stride,
            uv,
            uv_stride,
        }) = planes(mode, (&one, 8), None)
        else {
            panic!("one block")
        };
        assert_eq!((y.len(), y_stride, uv.len(), uv_stride), (16, 8, 8, 8));
        let (luma, chroma) = ([1u8; 8], [2u8; 4]);
        let Some(Planes::Nv12 { uv, uv_stride, .. }) = planes(mode, (&luma, 4), Some((&chroma, 4)))
        else {
            panic!("two blocks")
        };
        assert_eq!((uv, uv_stride), (&chroma[..], 4));
        // A block shorter than its rows is no frame.
        assert!(planes(mode, (&one[..20], 8), None).is_none());
    }

    #[test]
    fn mjpeg_frames_decode_into_the_same_buffer() {
        let mut jpeg = Vec::new();
        let red: Vec<u8> = [200u8, 20, 20].repeat(32 * 16);
        jpeg_encoder::Encoder::new(&mut jpeg, 95)
            .encode(&red, 32, 16, jpeg_encoder::ColorType::Rgb)
            .unwrap();
        let mut mjpeg = Mjpeg::default();
        let (width, height, rgb) = mjpeg.decode(&jpeg).unwrap();
        assert_eq!((width, height, rgb.len()), (32, 16, 32 * 16 * 3));
        assert!(
            rgb[..3]
                .iter()
                .zip([200u8, 20, 20])
                .all(|(a, e)| a.abs_diff(e) <= 4),
            "{:?}",
            &rgb[..3]
        );
        let first = mjpeg.rgb.as_ptr();
        mjpeg.decode(&jpeg).unwrap();
        assert_eq!(mjpeg.rgb.as_ptr(), first);
        assert!(mjpeg.decode(&[0xFF, 0xD8]).is_none());
    }

    /// Counts the allocations of the thread that turned counting on.
    struct Counting;

    thread_local! {
        static COUNTED: std::cell::Cell<Option<(usize, usize)>> = const { std::cell::Cell::new(None) };
    }

    // SAFETY: the system allocator's, with a count on the side.
    unsafe impl std::alloc::GlobalAlloc for Counting {
        unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 {
            let _ = COUNTED.try_with(|counted| {
                if let Some((count, bytes)) = counted.get() {
                    counted.set(Some((count + 1, bytes + layout.size())));
                }
            });
            // SAFETY: the caller's layout.
            unsafe { std::alloc::System.alloc(layout) }
        }

        unsafe fn dealloc(&self, ptr: *mut u8, layout: std::alloc::Layout) {
            // SAFETY: memory `alloc` gave.
            unsafe { std::alloc::System.dealloc(ptr, layout) }
        }
    }

    #[global_allocator]
    static ALLOCATOR: Counting = Counting;

    /// Allocations and bytes `run` asks for.
    fn counted(run: impl FnOnce()) -> (usize, usize) {
        COUNTED.with(|counted| counted.set(Some((0, 0))));
        run();
        COUNTED.with(|counted| counted.take()).unwrap()
    }

    #[test]
    fn an_mjpeg_frame_allocates_the_decoders_working_rows_not_a_frame() {
        let (width, height) = (1280u16, 720u16);
        let rgb: Vec<u8> = (0..u32::from(width) * u32::from(height))
            .flat_map(|i| [(i % 251) as u8, (i / 7 % 241) as u8, (i / 1280 % 239) as u8])
            .collect();
        let mut jpeg = Vec::new();
        let mut encoder = jpeg_encoder::Encoder::new(&mut jpeg, 85);
        // UVC webcams send 4:2:2.
        encoder.set_sampling_factor(jpeg_encoder::SamplingFactor::F_2_1);
        encoder
            .encode(&rgb, width, height, jpeg_encoder::ColorType::Rgb)
            .unwrap();
        let mut mjpeg = Mjpeg::default();
        mjpeg.decode(&jpeg).unwrap();
        let (count, bytes) = counted(|| {
            mjpeg.decode(&jpeg).unwrap();
        });
        let frame = rgb.len();
        println!(
            "MJPEG {width}x{height} 4:2:2: {count} allocations, {bytes} bytes per frame (a frame is {frame} bytes)"
        );
        assert!(bytes < frame / 4, "{bytes} bytes per frame");
    }

    struct Stub(&'static str, usize);

    impl Backend for Stub {
        fn name(&self) -> &'static str {
            self.0
        }
        fn list(&self) -> Result<Vec<Device>> {
            Ok((0..self.1)
                .map(|i| {
                    Device::with_modes(
                        format!("{}:{i}", self.0),
                        "Camera".into(),
                        crate::types::Facing::External,
                        0,
                        vec![],
                    )
                })
                .collect())
        }
        fn permission(&self, _request: bool) -> Result<Permission> {
            Ok(Permission::Granted)
        }
        fn recording(&self) -> bool {
            false
        }
        fn open(
            &self,
            _device: &Device,
            _mode: Mode,
            _session: &dyn Fn(Mode) -> Arc<Shared>,
        ) -> Result<Box<dyn Capture>> {
            struct Running;
            impl Capture for Running {}
            Ok(Box::new(Running))
        }
    }

    static DECISIONS: AtomicUsize = AtomicUsize::new(0);

    /// No portal at first (V4L2, no camera), then a portal with a camera.
    fn decide_later() -> Arc<dyn Backend> {
        if DECISIONS.fetch_add(1, Ordering::SeqCst) == 0 {
            Arc::new(Stub("v4l2", 0))
        } else {
            Arc::new(Stub("pipewire", 1))
        }
    }

    #[test]
    fn the_stack_is_chosen_again_while_no_camera_is_open() {
        let linux = Linux::new(decide_later);
        assert_eq!((linux.list().unwrap().len(), linux.name()), (0, "v4l2"));
        let devices = linux.list().unwrap();
        assert_eq!((devices.len(), linux.name()), (1, "pipewire"));
        let mode = Mode {
            width: 640,
            height: 480,
            fps: 30.0,
            pixel: PixelFormat::Nv12,
        };
        let capture = linux.open(&devices[0], mode, &|_| unreachable!()).unwrap();
        let decided = DECISIONS.load(Ordering::SeqCst);
        linux.list().unwrap();
        assert_eq!(
            (DECISIONS.load(Ordering::SeqCst), linux.name()),
            (decided, "pipewire"),
            "kept while a camera is open"
        );
        drop(capture);
        linux.list().unwrap();
        assert_eq!(DECISIONS.load(Ordering::SeqCst), decided + 1);
    }

    /// What a fake camera portal was asked, and how its session bus behaves.
    struct SessionBus {
        connects: AtomicUsize,
        requests: AtomicUsize,
        camera: std::sync::atomic::AtomicBool,
        /// The connections up to this one were dropped.
        dropped: AtomicUsize,
    }

    impl SessionBus {
        const fn new() -> SessionBus {
            SessionBus {
                connects: AtomicUsize::new(0),
                requests: AtomicUsize::new(0),
                camera: std::sync::atomic::AtomicBool::new(true),
                dropped: AtomicUsize::new(0),
            }
        }

        fn connect(&'static self) -> Option<Box<dyn portal::Bus>> {
            let connection = self.connects.fetch_add(1, Ordering::SeqCst) + 1;
            Some(Box::new(FakePortal {
                bus: self,
                connection,
            }))
        }

        /// The session bus drops every connection so far.
        fn drop_connections(&self) {
            self.dropped
                .store(self.connects.load(Ordering::SeqCst), Ordering::SeqCst);
        }

        /// Access requests and connections.
        fn asked(&self) -> (usize, usize) {
            (
                self.requests.load(Ordering::SeqCst),
                self.connects.load(Ordering::SeqCst),
            )
        }
    }

    /// A connection to a camera portal that grants every request.
    struct FakePortal {
        bus: &'static SessionBus,
        connection: usize,
    }

    impl portal::Bus for FakePortal {
        fn closed(&self) -> bool {
            self.bus.dropped.load(Ordering::SeqCst) >= self.connection
        }
        fn present(&self) -> bool {
            !self.closed() && self.bus.camera.load(Ordering::SeqCst)
        }
        fn access(&self) -> Result<Permission> {
            if self.closed() {
                return Err(crate::types::Error::failed("the connection was dropped"));
            }
            self.bus.requests.fetch_add(1, Ordering::SeqCst);
            Ok(Permission::Granted)
        }
        fn remote(&self) -> Result<std::os::fd::OwnedFd> {
            Err(crate::types::Error::failed(
                "no PipeWire behind the fake portal",
            ))
        }
    }

    static LOOKS: SessionBus = SessionBus::new();
    static LOOKS_PORTAL: portal::Portal = portal::Portal::new(|| LOOKS.connect());

    #[test]
    fn the_portals_answer_and_connection_outlive_the_stack_being_chosen_again() {
        let linux = Linux::new(|| choose(&LOOKS_PORTAL, || true));
        assert_eq!(linux.permission(false).unwrap(), Permission::Prompt);
        assert_eq!(linux.permission(true).unwrap(), Permission::Granted);
        // Each look chooses the stack again; the answer stays and nothing asks the user again.
        assert_eq!(
            (linux.permission(false).unwrap(), linux.name()),
            (Permission::Granted, "pipewire")
        );
        assert_eq!(linux.permission(true).unwrap(), Permission::Granted);
        assert_eq!(LOOKS.asked().0, 1);
        // The portal loses its camera: V4L2 for that look, then the portal again with its answer.
        LOOKS.camera.store(false, Ordering::SeqCst);
        linux.permission(false).unwrap();
        assert_eq!(linux.name(), "v4l2");
        LOOKS.camera.store(true, Ordering::SeqCst);
        assert_eq!(
            (linux.permission(false).unwrap(), linux.name()),
            (Permission::Granted, "pipewire")
        );
        assert_eq!(LOOKS.asked(), (1, 1));
    }

    static DROPS: SessionBus = SessionBus::new();
    static DROPS_PORTAL: portal::Portal = portal::Portal::new(|| DROPS.connect());

    #[test]
    fn a_dropped_session_bus_is_connected_again_at_the_next_look_with_the_answer_kept() {
        let linux = Linux::new(|| choose(&DROPS_PORTAL, || true));
        assert_eq!(linux.permission(true).unwrap(), Permission::Granted);
        DROPS.drop_connections();
        assert_eq!(
            (linux.permission(false).unwrap(), linux.name()),
            (Permission::Granted, "pipewire")
        );
        assert_eq!(DROPS.asked(), (1, 2), "one request, a second connection");
    }
}
