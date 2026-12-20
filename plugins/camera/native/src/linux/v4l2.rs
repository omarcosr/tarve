//! V4L2 devices (`/dev/video*`) read straight, for desktops without a camera portal: memory-mapped
//! buffers and a capture thread that sleeps in `poll` until a frame comes or the session closes.

use super::{Mjpeg, planes};
use crate::backend::{Backend, Capture};
use crate::convert::{Image, Planes, Range};
use crate::session::{Presenters, Shared};
use crate::types::{Device, Error, ErrorCode, Facing, Mode, Permission, PixelFormat, Result};
use std::ffi::{CString, c_ulong, c_void};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread::JoinHandle;

const BUF_TYPE_VIDEO_CAPTURE: u32 = 1;
const MEMORY_MMAP: u32 = 1;
const FIELD_NONE: u32 = 1;
const CAP_VIDEO_CAPTURE: u32 = 0x1;
const CAP_STREAMING: u32 = 0x0400_0000;
const CAP_DEVICE_CAPS: u32 = 0x8000_0000;
const FRMSIZE_TYPE_DISCRETE: u32 = 1;
const FRMIVAL_TYPE_DISCRETE: u32 = 1;
const QUANTIZATION_FULL_RANGE: u32 = 1;
/// Buffers the driver fills in turn: one being read, one being filled, spares for jitter.
const BUFFERS: u32 = 4;

const fn fourcc(code: &[u8; 4]) -> u32 {
    u32::from_le_bytes(*code)
}

const PIXEL_FORMATS: [(u32, PixelFormat); 7] = [
    (fourcc(b"NV12"), PixelFormat::Nv12),
    (fourcc(b"YU12"), PixelFormat::Yuv420),
    (fourcc(b"YUYV"), PixelFormat::Yuyv),
    (fourcc(b"MJPG"), PixelFormat::Mjpeg),
    (fourcc(b"JPEG"), PixelFormat::Mjpeg),
    (fourcc(b"XR24"), PixelFormat::Bgrx),
    (fourcc(b"RGB3"), PixelFormat::Rgb24),
];

#[repr(C)]
#[derive(Default)]
struct Capability {
    driver: [u8; 16],
    card: [u8; 32],
    bus_info: [u8; 32],
    version: u32,
    capabilities: u32,
    device_caps: u32,
    reserved: [u32; 3],
}

#[repr(C)]
#[derive(Default)]
struct FmtDesc {
    index: u32,
    kind: u32,
    flags: u32,
    description: [u8; 32],
    pixelformat: u32,
    mbus_code: u32,
    reserved: [u32; 3],
}

#[repr(C)]
#[derive(Default)]
struct FrmSizeEnum {
    index: u32,
    pixel_format: u32,
    kind: u32,
    /// Discrete: width, height. Stepwise: min, max and step of the width, then of the height.
    size: [u32; 6],
    reserved: [u32; 2],
}

#[repr(C)]
#[derive(Default)]
struct FrmIvalEnum {
    index: u32,
    pixel_format: u32,
    width: u32,
    height: u32,
    kind: u32,
    /// Discrete: numerator, denominator. Stepwise: min, max and step fractions.
    interval: [u32; 6],
    reserved: [u32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct PixFormat {
    width: u32,
    height: u32,
    pixelformat: u32,
    field: u32,
    bytesperline: u32,
    sizeimage: u32,
    colorspace: u32,
    private: u32,
    flags: u32,
    ycbcr_enc: u32,
    quantization: u32,
    xfer_func: u32,
}

#[repr(C)]
union FormatUnion {
    pix: PixFormat,
    raw: [u8; 200],
    /// `struct v4l2_window` holds pointers: the union is pointer-aligned.
    _align: *mut c_void,
}

#[repr(C)]
struct Format {
    kind: u32,
    fmt: FormatUnion,
}

#[repr(C)]
#[derive(Default)]
struct RequestBuffers {
    count: u32,
    kind: u32,
    memory: u32,
    capabilities: u32,
    flags: u8,
    reserved: [u8; 3],
}

#[repr(C)]
#[derive(Default)]
struct Timecode {
    kind: u32,
    flags: u32,
    frames: u8,
    seconds: u8,
    minutes: u8,
    hours: u8,
    userbits: [u8; 4],
}

#[repr(C)]
struct Buffer {
    index: u32,
    kind: u32,
    bytesused: u32,
    flags: u32,
    field: u32,
    timestamp: libc::timeval,
    timecode: Timecode,
    sequence: u32,
    memory: u32,
    /// `m.offset` for memory-mapped buffers (the union is as wide as a pointer).
    offset: usize,
    length: u32,
    reserved2: u32,
    request_fd: i32,
}

impl Buffer {
    fn new(index: u32) -> Buffer {
        Buffer {
            index,
            kind: BUF_TYPE_VIDEO_CAPTURE,
            bytesused: 0,
            flags: 0,
            field: 0,
            timestamp: libc::timeval {
                tv_sec: 0,
                tv_usec: 0,
            },
            timecode: Timecode::default(),
            sequence: 0,
            memory: MEMORY_MMAP,
            offset: 0,
            length: 0,
            reserved2: 0,
            request_fd: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CaptureParm {
    capability: u32,
    capturemode: u32,
    /// Seconds per frame: numerator, denominator.
    timeperframe: [u32; 2],
    extendedmode: u32,
    readbuffers: u32,
    reserved: [u32; 4],
}

#[repr(C)]
struct StreamParm {
    kind: u32,
    capture: CaptureParm,
    raw: [u8; 160],
}

/// `_IOC(read | write, 'V', nr, size)`.
const fn iowr<T>(nr: u32) -> c_ulong {
    ((3 << 30) | ((std::mem::size_of::<T>() as u32) << 16) | ((b'V' as u32) << 8) | nr) as c_ulong
}

const fn ior<T>(nr: u32) -> c_ulong {
    ((2 << 30) | ((std::mem::size_of::<T>() as u32) << 16) | ((b'V' as u32) << 8) | nr) as c_ulong
}

const fn iow<T>(nr: u32) -> c_ulong {
    ((1 << 30) | ((std::mem::size_of::<T>() as u32) << 16) | ((b'V' as u32) << 8) | nr) as c_ulong
}

const QUERYCAP: c_ulong = ior::<Capability>(0);
const ENUM_FMT: c_ulong = iowr::<FmtDesc>(2);
const S_FMT: c_ulong = iowr::<Format>(5);
const REQBUFS: c_ulong = iowr::<RequestBuffers>(8);
const QUERYBUF: c_ulong = iowr::<Buffer>(9);
const QBUF: c_ulong = iowr::<Buffer>(15);
const DQBUF: c_ulong = iowr::<Buffer>(17);
const STREAMON: c_ulong = iow::<i32>(18);
const STREAMOFF: c_ulong = iow::<i32>(19);
const S_PARM: c_ulong = iowr::<StreamParm>(22);
const ENUM_FRAMESIZES: c_ulong = iowr::<FrmSizeEnum>(74);
const ENUM_FRAMEINTERVALS: c_ulong = iowr::<FrmIvalEnum>(75);

/// One ioctl, retried when a signal interrupted it.
fn ioctl<T>(fd: RawFd, request: c_ulong, arg: &mut T) -> std::io::Result<()> {
    loop {
        // SAFETY: `arg` is the struct `request` reads and writes.
        if unsafe { libc::ioctl(fd, request as _, arg as *mut T) } >= 0 {
            return Ok(());
        }
        let error = std::io::Error::last_os_error();
        if error.raw_os_error() != Some(libc::EINTR) {
            return Err(error);
        }
    }
}

fn text(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).trim().to_string()
}

fn open_device(path: &str, nonblocking: bool) -> std::io::Result<OwnedFd> {
    let path =
        CString::new(path).map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
    let flags = libc::O_RDWR | libc::O_CLOEXEC | if nonblocking { libc::O_NONBLOCK } else { 0 };
    // SAFETY: a NUL-terminated path.
    let fd = unsafe { libc::open(path.as_ptr(), flags) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: a descriptor this call opened.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

/// `/dev/video*`, in number order.
fn nodes() -> Vec<String> {
    let mut found: Vec<(u32, String)> = std::fs::read_dir("/dev")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let number = name.strip_prefix("video")?.parse().ok()?;
            Some((number, format!("/dev/{name}")))
        })
        .collect();
    found.sort();
    found.into_iter().map(|(_, path)| path).collect()
}

fn pixel_of(fourcc: u32) -> Option<PixelFormat> {
    PIXEL_FORMATS
        .iter()
        .find(|(code, _)| *code == fourcc)
        .map(|&(_, pixel)| pixel)
}

/// The frame rates of one size: each discrete one, or the top and bottom of a range.
fn rates(fd: RawFd, fourcc: u32, width: u32, height: u32) -> Vec<f64> {
    let mut rates = Vec::new();
    for index in 0.. {
        let mut interval = FrmIvalEnum {
            index,
            pixel_format: fourcc,
            width,
            height,
            ..Default::default()
        };
        if ioctl(fd, ENUM_FRAMEINTERVALS, &mut interval).is_err() {
            break;
        }
        let rate = |num: u32, den: u32| {
            if num > 0 {
                f64::from(den) / f64::from(num)
            } else {
                0.0
            }
        };
        if interval.kind == FRMIVAL_TYPE_DISCRETE {
            rates.push(rate(interval.interval[0], interval.interval[1]));
        } else {
            // Stepwise or continuous: the shortest interval is the top rate, the longest the bottom.
            rates.push(rate(interval.interval[0], interval.interval[1]));
            rates.push(rate(interval.interval[2], interval.interval[3]));
            break;
        }
    }
    rates.retain(|&rate| rate > 0.0);
    rates
}

fn modes(fd: RawFd) -> Vec<Mode> {
    let mut modes = Vec::new();
    for index in 0.. {
        let mut desc = FmtDesc {
            index,
            kind: BUF_TYPE_VIDEO_CAPTURE,
            ..Default::default()
        };
        if ioctl(fd, ENUM_FMT, &mut desc).is_err() {
            break;
        }
        let Some(pixel) = pixel_of(desc.pixelformat) else {
            continue;
        };
        for size_index in 0.. {
            let mut size = FrmSizeEnum {
                index: size_index,
                pixel_format: desc.pixelformat,
                ..Default::default()
            };
            if ioctl(fd, ENUM_FRAMESIZES, &mut size).is_err() {
                break;
            }
            // Stepwise or continuous: the largest size stands for the range.
            let (width, height) = if size.kind == FRMSIZE_TYPE_DISCRETE {
                (size.size[0], size.size[1])
            } else {
                (size.size[1], size.size[4])
            };
            let rates = rates(fd, desc.pixelformat, width, height);
            // A driver that lists no rate runs at its own: 0, unknown.
            for fps in if rates.is_empty() { vec![0.0] } else { rates } {
                modes.push(Mode {
                    width,
                    height,
                    fps,
                    pixel,
                });
            }
            if size.kind != FRMSIZE_TYPE_DISCRETE {
                break;
            }
        }
    }
    modes
}

/// A capture device's name and modes; None for other nodes (metadata, output, codecs).
fn describe(fd: RawFd) -> Option<(String, Vec<Mode>)> {
    let mut caps = Capability::default();
    ioctl(fd, QUERYCAP, &mut caps).ok()?;
    let device_caps = if caps.capabilities & CAP_DEVICE_CAPS != 0 {
        caps.device_caps
    } else {
        caps.capabilities
    };
    if device_caps & CAP_VIDEO_CAPTURE == 0 || device_caps & CAP_STREAMING == 0 {
        return None;
    }
    let modes = modes(fd);
    (!modes.is_empty()).then(|| (text(&caps.card), modes))
}

pub struct V4l2;

impl Backend for V4l2 {
    fn name(&self) -> &'static str {
        "v4l2"
    }

    fn list(&self) -> Result<Vec<Device>> {
        let mut devices = Vec::new();
        let mut denied = false;
        for path in nodes() {
            match open_device(&path, true) {
                Ok(fd) => {
                    if let Some((name, modes)) = describe(fd.as_raw_fd()) {
                        // V4L2 does not say where a camera faces.
                        devices.push(Device::with_modes(path, name, Facing::Unknown, 0, modes));
                    }
                }
                Err(error) => denied |= error.raw_os_error() == Some(libc::EACCES),
            }
        }
        if devices.is_empty() && denied {
            return Err(Error::new(
                ErrorCode::Permission,
                "no access to /dev/video* (the user is not in the video group)",
            ));
        }
        Ok(devices)
    }

    fn permission(&self, _request: bool) -> Result<Permission> {
        // File permissions decide; there is nothing to ask.
        let paths = nodes();
        let denied = !paths.is_empty()
            && paths.iter().all(|path| {
                open_device(path, true)
                    .is_err_and(|error| error.raw_os_error() == Some(libc::EACCES))
            });
        Ok(if denied {
            Permission::Denied
        } else {
            Permission::Granted
        })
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
        let stream = Stream::start(&device.id, mode)?;
        let shared = session(stream.mode);
        let (wake_read, wake_write) = pipe()?;
        let thread = std::thread::Builder::new()
            .name("tarve-camera-v4l2".into())
            .spawn({
                let shared = shared.clone();
                move || stream.run(&shared, &wake_read)
            })
            .map_err(|error| Error::failed(error.to_string()))?;
        Ok(Box::new(V4l2Capture {
            shared,
            wake: wake_write,
            thread: Some(thread),
        }))
    }
}

fn pipe() -> Result<(OwnedFd, OwnedFd)> {
    let mut fds = [0; 2];
    // SAFETY: two writable descriptors.
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return Err(Error::failed(format!(
            "pipe: {}",
            std::io::Error::last_os_error()
        )));
    }
    // SAFETY: descriptors this call opened.
    Ok(unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) })
}

fn open_error(error: std::io::Error, path: &str) -> Error {
    let code = match error.raw_os_error() {
        Some(libc::EBUSY) => ErrorCode::Busy,
        Some(libc::EACCES) | Some(libc::EPERM) => ErrorCode::Permission,
        Some(libc::ENOENT) | Some(libc::ENODEV) => ErrorCode::NotFound,
        _ => ErrorCode::Failed,
    };
    Error::new(code, format!("{path}: {error}"))
}

struct Mapping {
    address: *mut c_void,
    length: usize,
}

/// A streaming device: its descriptor, its mapped buffers and the mode the driver settled on.
struct Stream {
    fd: OwnedFd,
    maps: Vec<Mapping>,
    mode: Mode,
    stride: usize,
    range: Range,
}

// SAFETY: the mappings belong to the stream and move with it to its thread.
unsafe impl Send for Stream {}

impl Stream {
    fn start(path: &str, mode: Mode) -> Result<Stream> {
        let fourcc = PIXEL_FORMATS
            .iter()
            .find(|(_, pixel)| *pixel == mode.pixel)
            .map(|&(code, _)| code)
            .ok_or_else(|| {
                Error::new(ErrorCode::Unsupported, "no V4L2 code for this pixel format")
            })?;
        let fd = open_device(path, false).map_err(|error| open_error(error, path))?;
        let raw = fd.as_raw_fd();
        let fail = |what: &'static str| {
            move |error: std::io::Error| {
                let code = if error.raw_os_error() == Some(libc::EBUSY) {
                    ErrorCode::Busy
                } else {
                    ErrorCode::Failed
                };
                Error::new(code, format!("{path}: {what}: {error}"))
            }
        };
        let mut format = Format {
            kind: BUF_TYPE_VIDEO_CAPTURE,
            fmt: FormatUnion {
                pix: PixFormat {
                    width: mode.width,
                    height: mode.height,
                    pixelformat: fourcc,
                    field: FIELD_NONE,
                    ..Default::default()
                },
            },
        };
        ioctl(raw, S_FMT, &mut format).map_err(fail("VIDIOC_S_FMT"))?;
        // SAFETY: the driver filled the pix member for a capture type.
        let pix = unsafe { format.fmt.pix };
        if pix.pixelformat != fourcc {
            return Err(Error::new(
                ErrorCode::Unsupported,
                format!("{path} does not stream {}", mode.pixel.name()),
            ));
        }
        let mut fps = mode.fps;
        if mode.fps > 0.0 {
            let mut parm = StreamParm {
                kind: BUF_TYPE_VIDEO_CAPTURE,
                capture: CaptureParm {
                    timeperframe: [1000, (mode.fps * 1000.0).round() as u32],
                    ..Default::default()
                },
                raw: [0; 160],
            };
            // Drivers without frame rate control refuse it and run at their own rate.
            if ioctl(raw, S_PARM, &mut parm).is_ok() && parm.capture.timeperframe[0] > 0 {
                fps = f64::from(parm.capture.timeperframe[1])
                    / f64::from(parm.capture.timeperframe[0]);
            }
        }
        let mut request = RequestBuffers {
            count: BUFFERS,
            kind: BUF_TYPE_VIDEO_CAPTURE,
            memory: MEMORY_MMAP,
            ..Default::default()
        };
        ioctl(raw, REQBUFS, &mut request).map_err(fail("VIDIOC_REQBUFS"))?;
        let mut stream = Stream {
            fd,
            maps: Vec::new(),
            mode: Mode {
                width: pix.width,
                height: pix.height,
                fps,
                pixel: mode.pixel,
            },
            stride: pix.bytesperline as usize,
            range: if pix.quantization == QUANTIZATION_FULL_RANGE {
                Range::Full
            } else {
                Range::Limited
            },
        };
        for index in 0..request.count {
            let mut buffer = Buffer::new(index);
            ioctl(raw, QUERYBUF, &mut buffer).map_err(fail("VIDIOC_QUERYBUF"))?;
            // SAFETY: mapping the driver's buffer at the offset it gave.
            let address = unsafe {
                libc::mmap(
                    std::ptr::null_mut(),
                    buffer.length as usize,
                    libc::PROT_READ | libc::PROT_WRITE,
                    libc::MAP_SHARED,
                    raw,
                    buffer.offset as libc::off_t,
                )
            };
            if address == libc::MAP_FAILED {
                return Err(Error::failed(format!(
                    "{path}: mmap: {}",
                    std::io::Error::last_os_error()
                )));
            }
            stream.maps.push(Mapping {
                address,
                length: buffer.length as usize,
            });
            ioctl(raw, QBUF, &mut buffer).map_err(fail("VIDIOC_QBUF"))?;
        }
        let mut kind = BUF_TYPE_VIDEO_CAPTURE as i32;
        ioctl(raw, STREAMON, &mut kind).map_err(fail("VIDIOC_STREAMON"))?;
        Ok(stream)
    }

    fn run(self, shared: &Shared, wake: &OwnedFd) {
        let raw = self.fd.as_raw_fd();
        let mut presenters = Presenters::default();
        let mut mjpeg = Mjpeg::default();
        loop {
            let mut fds = [
                libc::pollfd {
                    fd: raw,
                    events: libc::POLLIN,
                    revents: 0,
                },
                libc::pollfd {
                    fd: wake.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                },
            ];
            // SAFETY: two pollfds; no timeout: a frame or the wake pipe ends the wait.
            let ready = unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) };
            if ready < 0 {
                if std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                    continue;
                }
                shared.end(Error::failed(format!(
                    "poll: {}",
                    std::io::Error::last_os_error()
                )));
                return;
            }
            if fds[1].revents != 0 || shared.stop.load(Ordering::Acquire) {
                return;
            }
            if fds[0].revents & (libc::POLLERR | libc::POLLHUP) != 0 {
                shared.end(Error::new(ErrorCode::NotFound, "the camera went away"));
                return;
            }
            let mut buffer = Buffer::new(0);
            if let Err(error) = ioctl(raw, DQBUF, &mut buffer) {
                if error.raw_os_error() == Some(libc::EAGAIN) {
                    continue;
                }
                shared.end(Error::new(
                    if error.raw_os_error() == Some(libc::ENODEV) {
                        ErrorCode::NotFound
                    } else {
                        ErrorCode::Failed
                    },
                    format!("VIDIOC_DQBUF: {error}"),
                ));
                return;
            }
            if let Some(map) = self.maps.get(buffer.index as usize) {
                // SAFETY: the dequeued buffer's mapping, which the driver leaves alone until queued back.
                let bytes = unsafe {
                    std::slice::from_raw_parts(
                        map.address.cast::<u8>(),
                        (buffer.bytesused as usize).min(map.length),
                    )
                };
                if self.mode.pixel == PixelFormat::Mjpeg {
                    if let Some((width, height, rgb)) = mjpeg.decode(bytes) {
                        shared.frame(
                            &Image {
                                width,
                                height,
                                planes: Planes::Rgb24 {
                                    data: rgb,
                                    stride: width as usize * 3,
                                },
                                range: Range::Full,
                            },
                            &mut presenters,
                        );
                    }
                } else if let Some(planes) = planes(self.mode, (bytes, self.stride), None) {
                    shared.frame(
                        &Image {
                            width: self.mode.width,
                            height: self.mode.height,
                            planes,
                            range: self.range,
                        },
                        &mut presenters,
                    );
                }
            }
            if let Err(error) = ioctl(raw, QBUF, &mut buffer) {
                shared.end(Error::failed(format!("VIDIOC_QBUF: {error}")));
                return;
            }
        }
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        let mut kind = BUF_TYPE_VIDEO_CAPTURE as i32;
        let _ = ioctl(self.fd.as_raw_fd(), STREAMOFF, &mut kind);
        for map in &self.maps {
            // SAFETY: a mapping this stream made.
            unsafe { libc::munmap(map.address, map.length) };
        }
    }
}

struct V4l2Capture {
    shared: Arc<Shared>,
    wake: OwnedFd,
    thread: Option<JoinHandle<()>>,
}

impl Capture for V4l2Capture {}

impl Drop for V4l2Capture {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        // SAFETY: one byte into the pipe the capture thread polls.
        unsafe { libc::write(self.wake.as_raw_fd(), [1u8].as_ptr().cast(), 1) };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
