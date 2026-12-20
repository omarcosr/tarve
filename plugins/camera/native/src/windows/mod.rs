//! Windows: Media Foundation. Devices from `MFEnumDeviceSources` (their panel and mounting angle
//! from `Windows.Devices.Enumeration`), frames from an `IMFSourceReader` in asynchronous mode
//! handed to the capture thread (NV12 or YUY2 as the camera sends them; MJPEG decoded by the reader
//! to NV12), recording through an `IMFSinkWriter` (H.264 in MP4, the system's encoder, hardware
//! where there is one).

pub mod panel;

use crate::backend::{Backend, Capture};
use crate::convert::{Image, Planes, Range};
use crate::session::{Presenters, Shared};
use crate::types::{
    Device, Error, ErrorCode, Facing, Mode, Permission, PixelFormat, Recording, Result,
};
use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread::JoinHandle;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree};
use windows::core::{GUID, HRESULT, HSTRING, PWSTR, Ref, implement};

pub struct MediaFoundation;

const FIRST_VIDEO_STREAM: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
/// `MF_E_HW_MFT_FAILED_START_STREAMING` and `MF_E_VIDEO_RECORDING_DEVICE_INVALIDATED` (another
/// app took the camera, or it went away), `E_ACCESSDENIED` (privacy settings deny camera access).
const HW_MFT_FAILED_START_STREAMING: i32 = 0xC00D_3704_u32 as i32;
const VIDEO_RECORDING_DEVICE_INVALIDATED: i32 = 0xC00D_3E85_u32 as i32;
const VIDEO_RECORDING_DEVICE_PREEMPTED: i32 = 0xC00D_3E86_u32 as i32;
const E_ACCESSDENIED: i32 = 0x8007_0005_u32 as i32;

fn error(context: &str, error: windows::core::Error) -> Error {
    let code = match error.code().0 {
        E_ACCESSDENIED => ErrorCode::Permission,
        HW_MFT_FAILED_START_STREAMING | VIDEO_RECORDING_DEVICE_PREEMPTED => ErrorCode::Busy,
        VIDEO_RECORDING_DEVICE_INVALIDATED => ErrorCode::NotFound,
        _ => ErrorCode::Failed,
    };
    let message = match code {
        ErrorCode::Permission => format!(
            "{context}: camera access is turned off (Settings > Privacy & security > Camera)"
        ),
        ErrorCode::Busy => format!("{context}: the camera is in use by another app"),
        _ => format!("{context}: {}", error.message()),
    };
    Error::new(code, message)
}

/// COM on this thread (the plugin's worker and capture threads) and Media Foundation once.
fn startup() -> Result<()> {
    // SAFETY: plain COM initialisation; an apartment the thread already has is kept.
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    static STARTED: OnceLock<std::result::Result<(), String>> = OnceLock::new();
    STARTED
        // SAFETY: MFStartup has no preconditions; it is never shut down (the process ends it).
        .get_or_init(|| {
            unsafe { MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET) }.map_err(|e| e.message())
        })
        .clone()
        .map_err(|message| Error::failed(format!("MFStartup: {message}")))
}

fn attributes(count: u32) -> Result<IMFAttributes> {
    let mut attributes = None;
    // SAFETY: an out pointer for the new store.
    unsafe { MFCreateAttributes(&mut attributes, count) }
        .map_err(|e| error("MFCreateAttributes", e))?;
    attributes.ok_or_else(|| Error::failed("MFCreateAttributes gave nothing"))
}

fn string(attributes: &IMFAttributes, key: &GUID) -> Option<String> {
    let mut value = PWSTR::null();
    let mut length = 0;
    // SAFETY: GetAllocatedString hands over a CoTaskMem string freed below.
    unsafe {
        attributes
            .GetAllocatedString(key, &mut value, &mut length)
            .ok()?;
        let text = value.to_string().ok();
        CoTaskMemFree(Some(value.0 as *const _));
        text
    }
}

fn video_capture_attributes() -> Result<IMFAttributes> {
    let attributes = attributes(2)?;
    // SAFETY: setting a GUID on a live store.
    unsafe {
        attributes.SetGUID(
            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
        )
    }
    .map_err(|e| error("camera attributes", e))?;
    Ok(attributes)
}

fn activates() -> Result<Vec<IMFActivate>> {
    let attributes = video_capture_attributes()?;
    let mut array: *mut Option<IMFActivate> = std::ptr::null_mut();
    let mut count = 0;
    // SAFETY: MFEnumDeviceSources hands over a CoTaskMem array of `count` activates.
    unsafe {
        MFEnumDeviceSources(&attributes, &mut array, &mut count)
            .map_err(|e| error("MFEnumDeviceSources", e))?;
        if array.is_null() {
            return Ok(Vec::new());
        }
        let items = std::slice::from_raw_parts_mut(array, count as usize)
            .iter_mut()
            .filter_map(Option::take)
            .collect();
        CoTaskMemFree(Some(array as *const _));
        Ok(items)
    }
}

/// The panel (front or back) and the mounting angle of each camera, by lowercase device id:
/// what the PC's firmware says (built-in cameras); external cameras have no panel.
fn enclosures() -> HashMap<String, (Facing, u32)> {
    use windows::Devices::Enumeration::{DeviceClass, DeviceInformation, Panel};
    let mut found = HashMap::new();
    let Ok(collection) = DeviceInformation::FindAllAsyncDeviceClass(DeviceClass::VideoCapture)
        .and_then(|operation| operation.join())
    else {
        return found;
    };
    for index in 0..collection.Size().unwrap_or(0) {
        let Ok(device) = collection.GetAt(index) else {
            continue;
        };
        let Ok(id) = device.Id() else { continue };
        let (facing, rotation) = match device.EnclosureLocation() {
            Ok(location) => (
                match location.Panel() {
                    Ok(Panel::Front) => Facing::Front,
                    Ok(Panel::Back) => Facing::Back,
                    _ => Facing::Unknown,
                },
                location.RotationAngleInDegreesClockwise().unwrap_or(0) % 360,
            ),
            // No enclosure: a camera plugged in, not built into the PC.
            Err(_) => (Facing::External, 0),
        };
        found.insert(id.to_string().to_lowercase(), (facing, rotation));
    }
    found
}

const SUBTYPES: [(GUID, PixelFormat); 3] = [
    (MFVideoFormat_NV12, PixelFormat::Nv12),
    (MFVideoFormat_YUY2, PixelFormat::Yuyv),
    (MFVideoFormat_MJPG, PixelFormat::Mjpeg),
];

fn subtype_format(subtype: &GUID) -> Option<PixelFormat> {
    SUBTYPES
        .iter()
        .find(|(guid, _)| guid == subtype)
        .map(|&(_, format)| format)
}

fn format_subtype(format: PixelFormat) -> GUID {
    SUBTYPES
        .iter()
        .find(|&&(_, known)| known == format)
        .map_or(MFVideoFormat_NV12, |&(guid, _)| guid)
}

fn pair(value: u64) -> (u32, u32) {
    ((value >> 32) as u32, value as u32)
}

fn media_mode(media_type: &IMFMediaType) -> Option<Mode> {
    // SAFETY: reading attributes of a live media type.
    unsafe {
        let pixel = subtype_format(&media_type.GetGUID(&MF_MT_SUBTYPE).ok()?)?;
        let (width, height) = pair(media_type.GetUINT64(&MF_MT_FRAME_SIZE).ok()?);
        let (numerator, denominator) = pair(media_type.GetUINT64(&MF_MT_FRAME_RATE).ok()?);
        let fps = if denominator == 0 {
            0.0
        } else {
            f64::from(numerator) / f64::from(denominator)
        };
        Some(Mode {
            width,
            height,
            fps,
            pixel,
        })
    }
}

/// The camera's media source, by its symbolic link.
fn source(id: &str) -> Result<IMFMediaSource> {
    let attributes = video_capture_attributes()?;
    // SAFETY: setting a string on a live store and creating the device's source.
    unsafe {
        attributes
            .SetString(
                &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK,
                &HSTRING::from(id),
            )
            .map_err(|e| error("camera id", e))?;
        MFCreateDeviceSource(&attributes).map_err(|e| error("open camera", e))
    }
}

fn native_types(reader: &IMFSourceReader) -> Vec<(IMFMediaType, Mode)> {
    (0..)
        // SAFETY: enumerating the stream's native types until there are no more.
        .map_while(|index| unsafe { reader.GetNativeMediaType(FIRST_VIDEO_STREAM, index) }.ok())
        .filter_map(|media_type| media_mode(&media_type).map(|mode| (media_type, mode)))
        .collect()
}

const CONSENT: &str =
    "Software\\Microsoft\\Windows\\CurrentVersion\\CapabilityAccessManager\\ConsentStore\\webcam";

/// The camera privacy switches that apply to this app: the device's, the user's, then the app's
/// own: "Let desktop apps access your camera" for an unpackaged app, its package's switch for one
/// with package identity (`package`, its family name). `read(machine, key)` reads a switch's
/// `Value` under HKEY_LOCAL_MACHINE or HKEY_CURRENT_USER.
fn consent(read: impl Fn(bool, &str) -> Option<String>, package: Option<&str>) -> Permission {
    let denied = |machine: bool, key: &str| {
        read(machine, key).is_some_and(|value| value.eq_ignore_ascii_case("Deny"))
    };
    let app = format!("{CONSENT}\\{}", package.unwrap_or("NonPackaged"));
    if denied(true, CONSENT) || denied(false, CONSENT) || denied(false, &app) {
        Permission::Denied
    } else {
        Permission::Granted
    }
}

/// The package family name of an app running with package identity (an MSIX install).
fn package_family() -> Option<String> {
    use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS};
    use windows::Win32::Storage::Packaging::Appx::GetCurrentPackageFamilyName;
    let mut length = 0u32;
    // SAFETY: asks for the length only; an unpackaged process answers APPMODEL_ERROR_NO_PACKAGE.
    if unsafe { GetCurrentPackageFamilyName(&mut length, None) } != ERROR_INSUFFICIENT_BUFFER {
        return None;
    }
    let mut name = vec![0u16; length as usize];
    // SAFETY: `name` holds `length` characters.
    if unsafe { GetCurrentPackageFamilyName(&mut length, Some(PWSTR(name.as_mut_ptr()))) }
        != ERROR_SUCCESS
    {
        return None;
    }
    Some(String::from_utf16_lossy(
        &name[..(length as usize).saturating_sub(1)],
    ))
}

/// The REG_SZ `Value` of `key` under HKEY_LOCAL_MACHINE (`machine`) or HKEY_CURRENT_USER.
fn registry_value(machine: bool, key: &str) -> Option<String> {
    use windows::Win32::System::Registry::{
        HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW,
    };
    let root = if machine {
        HKEY_LOCAL_MACHINE
    } else {
        HKEY_CURRENT_USER
    };
    let key = HSTRING::from(key);
    let mut buffer = [0u16; 16];
    let mut size = std::mem::size_of_val(&buffer) as u32;
    // SAFETY: a REG_SZ read into a buffer of `size` bytes; `key` outlives the call.
    let status = unsafe {
        RegGetValueW(
            root,
            windows::core::PCWSTR(key.as_ptr()),
            windows::core::w!("Value"),
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    status
        .is_ok()
        .then(|| String::from_utf16_lossy(&buffer[..(size as usize / 2).saturating_sub(1)]))
}

impl Backend for MediaFoundation {
    fn name(&self) -> &'static str {
        "mediafoundation"
    }

    fn list(&self) -> Result<Vec<Device>> {
        startup()?;
        let enclosures = enclosures();
        let mut devices = Vec::new();
        for activate in activates()? {
            let Some(id) = string(
                &activate,
                &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK,
            ) else {
                continue;
            };
            let name = string(&activate, &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME)
                .unwrap_or_else(|| "Camera".into());
            let (facing, orientation) = enclosures
                .get(&id.to_lowercase())
                .copied()
                .unwrap_or((Facing::Unknown, 0));
            // SAFETY: the source exists only to read its formats; streaming never starts.
            let modes = unsafe {
                match activate.ActivateObject::<IMFMediaSource>() {
                    Ok(source) => {
                        let modes = MFCreateSourceReaderFromMediaSource(&source, None)
                            .map(|reader| {
                                native_types(&reader)
                                    .into_iter()
                                    .map(|(_, mode)| mode)
                                    .collect()
                            })
                            .unwrap_or_default();
                        let _ = activate.ShutdownObject();
                        modes
                    }
                    // In use by another app or blocked by privacy settings: listed without formats.
                    Err(_) => Vec::new(),
                }
            };
            devices.push(Device::with_modes(id, name, facing, orientation, modes));
        }
        Ok(devices)
    }

    fn permission(&self, _request: bool) -> Result<Permission> {
        // No prompt to ask for: the switches allow or deny, and opening the camera reports a denial.
        Ok(consent(registry_value, package_family().as_deref()))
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
        startup()?;
        let source = source(&device.id)?;
        let reads = Arc::new(Reads::default());
        let reader = (|| -> Result<IMFSourceReader> {
            let attributes = attributes(4)?;
            let callback: IMFSourceReaderCallback = Callback(reads.clone()).into();
            // SAFETY: attributes of a new store, then the reader over the source.
            unsafe {
                attributes
                    .SetUnknown(&MF_SOURCE_READER_ASYNC_CALLBACK, &callback)
                    .map_err(|e| error("reader attributes", e))?;
                attributes
                    .SetUINT32(&MF_LOW_LATENCY, 1)
                    .map_err(|e| error("reader attributes", e))?;
                // MJPEG cameras: the reader decodes to NV12 (and converts what it must).
                attributes
                    .SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)
                    .map_err(|e| error("reader attributes", e))?;
                attributes
                    .SetUINT32(&MF_SOURCE_READER_DISCONNECT_MEDIASOURCE_ON_SHUTDOWN, 1)
                    .map_err(|e| error("reader attributes", e))?;
                MFCreateSourceReaderFromMediaSource(&source, &attributes)
                    .map_err(|e| error("open camera", e))
            }
        })();
        let reader = match reader {
            Ok(reader) => reader,
            Err(error) => {
                // SAFETY: the source goes with the failure.
                let _ = unsafe { source.Shutdown() };
                return Err(error);
            }
        };
        let configured = (|| -> Result<(Mode, Range)> {
            let native = native_types(&reader)
                .into_iter()
                .find(|(_, candidate)| {
                    candidate.width == mode.width
                        && candidate.height == mode.height
                        && candidate.pixel == mode.pixel
                        && (candidate.fps - mode.fps).abs() < 0.01
                })
                .ok_or_else(|| Error::failed("the camera no longer offers that format"))?;
            // SAFETY: the native type the camera offered, then the output the reader converts to.
            unsafe {
                reader
                    .SetStreamSelection(FIRST_VIDEO_STREAM, true)
                    .map_err(|e| error("select stream", e))?;
                reader
                    .SetCurrentMediaType(FIRST_VIDEO_STREAM, None, &native.0)
                    .map_err(|e| error("camera format", e))?;
                if mode.pixel == PixelFormat::Mjpeg {
                    let output = MFCreateMediaType().map_err(|e| error("output type", e))?;
                    output
                        .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                        .map_err(|e| error("output type", e))?;
                    output
                        .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)
                        .map_err(|e| error("output type", e))?;
                    reader
                        .SetCurrentMediaType(FIRST_VIDEO_STREAM, None, &output)
                        .map_err(|e| error("decode MJPEG", e))?;
                }
                let current = reader
                    .GetCurrentMediaType(FIRST_VIDEO_STREAM)
                    .map_err(|e| error("camera format", e))?;
                let mode = media_mode(&current).ok_or_else(|| {
                    Error::failed("the camera streams a format this plugin does not read")
                })?;
                // MFNominalRange_0_255; studio range otherwise (MF's default for video).
                let range = if current.GetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE) == Ok(1) {
                    Range::Full
                } else {
                    Range::Limited
                };
                Ok((mode, range))
            }
        })();
        let (output, range) = match configured {
            Ok(output) => output,
            Err(error) => {
                // SAFETY: the source goes with the failure.
                let _ = unsafe { source.Shutdown() };
                return Err(error);
            }
        };
        // What the app sees: the camera's own format, delivered as the reader's output.
        let shared = session(Mode {
            pixel: mode.pixel,
            ..output
        });
        let recorder: Arc<Mutex<Option<Recorder>>> = Arc::default();
        let thread = std::thread::Builder::new()
            .name("tarve-camera-mf".into())
            .spawn({
                let shared = shared.clone();
                let recorder = recorder.clone();
                let reads = reads.clone();
                let reader = Send(reader);
                move || {
                    let _ = startup();
                    let reader = reader;
                    run(&shared, &reader.0, &reads, output, range, &recorder);
                    // SAFETY: flushing the live reader this thread read from.
                    stop_reading(&reads, || unsafe { reader.0.Flush(FIRST_VIDEO_STREAM) });
                }
            })
            .map_err(|e| Error::failed(e.to_string()))?;
        Ok(Box::new(MfCapture {
            reads,
            source: Send(source),
            thread: Some(thread),
            recorder,
            output,
        }))
    }
}

/// The reader's answer to the capture thread's one pending read. A synchronous read can wait
/// forever on a camera that sends nothing (even after its source shuts down); this wait ends
/// as soon as the session closes.
#[derive(Default)]
struct Reads {
    state: Mutex<ReadState>,
    ready: Condvar,
}

#[derive(Default)]
struct ReadState {
    read: Option<Read>,
    stop: bool,
    /// The reader answered the flush that ends the reads (`OnFlush`).
    flushed: bool,
}

/// How long a closing session waits for the reader to answer its flush: a camera driver that
/// never answers must not hold `camera_close` for good.
const FLUSH_BOUND: std::time::Duration = std::time::Duration::from_secs(1);

/// Ends the reads before the reader is released: `flush` cancels the one in flight, and the
/// reader's `OnFlush` comes after the callbacks of what it cancelled, so none runs on a Media
/// Foundation thread once the session's close returns.
fn stop_reading(reads: &Reads, flush: impl FnOnce() -> windows::core::Result<()>) {
    reads.state.lock().unwrap_or_else(|p| p.into_inner()).stop = true;
    if flush().is_err() {
        return;
    }
    let state = reads.state.lock().unwrap_or_else(|p| p.into_inner());
    let _ = reads
        .ready
        .wait_timeout_while(state, FLUSH_BOUND, |state| !state.flushed);
}

struct Read {
    status: HRESULT,
    flags: u32,
    timestamp: i64,
    sample: Option<Send<IMFSample>>,
}

#[implement(IMFSourceReaderCallback)]
struct Callback(Arc<Reads>);

impl IMFSourceReaderCallback_Impl for Callback_Impl {
    fn OnReadSample(
        &self,
        status: HRESULT,
        _stream: u32,
        flags: u32,
        timestamp: i64,
        sample: Ref<IMFSample>,
    ) -> windows::core::Result<()> {
        let mut state = self.0.state.lock().unwrap_or_else(|p| p.into_inner());
        // A read answered after the session closed is dropped: nothing holds its sample.
        if !state.stop {
            state.read = Some(Read {
                status,
                flags,
                timestamp,
                sample: sample.cloned().map(Send),
            });
            self.0.ready.notify_all();
        }
        Ok(())
    }

    fn OnFlush(&self, _stream: u32) -> windows::core::Result<()> {
        self.0
            .state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .flushed = true;
        self.0.ready.notify_all();
        Ok(())
    }

    fn OnEvent(&self, _stream: u32, _event: Ref<IMFMediaEvent>) -> windows::core::Result<()> {
        Ok(())
    }
}

/// Media Foundation objects are free-threaded.
struct Send<T>(T);
// SAFETY: IMFSourceReader, IMFMediaSource and IMFSinkWriter are free-threaded (agile) objects.
unsafe impl<T> std::marker::Send for Send<T> {}

struct MfCapture {
    reads: Arc<Reads>,
    source: Send<IMFMediaSource>,
    thread: Option<JoinHandle<()>>,
    recorder: Arc<Mutex<Option<Recorder>>>,
    output: Mode,
}

impl Drop for MfCapture {
    fn drop(&mut self) {
        {
            let mut state = self.reads.state.lock().unwrap_or_else(|p| p.into_inner());
            state.stop = true;
            self.reads.ready.notify_all();
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        // SAFETY: shutting down a live source; its reader went with the capture thread.
        let _ = unsafe { self.source.0.Shutdown() };
        if let Some(recorder) = self
            .recorder
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
        {
            let _ = recorder.finish();
        }
    }
}

struct Recorder {
    writer: Send<IMFSinkWriter>,
    path: String,
    start: Option<i64>,
    last: i64,
    frames: u64,
    width: u32,
    height: u32,
    /// The first frame the writer refused: nothing more is written and `finish` fails with it.
    error: Option<String>,
}

impl Recorder {
    fn new(path: &str, mode: Mode, bitrate: u32) -> Result<Recorder> {
        let attributes = attributes(2)?;
        // SAFETY: Media Foundation calls on new objects; the writer encodes with the system's H.264 encoder.
        unsafe {
            attributes
                .SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)
                .map_err(|e| error("recorder", e))?;
            attributes
                .SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4)
                .map_err(|e| error("recorder", e))?;
            let writer = MFCreateSinkWriterFromURL(&HSTRING::from(path), None, &attributes)
                .map_err(|e| error("create recording", e))?;
            let size = (u64::from(mode.width) << 32) | u64::from(mode.height);
            let rate = ((mode.fps * 1000.0).round() as u64) << 32 | 1000;
            let common = |media_type: &IMFMediaType| -> windows::core::Result<()> {
                media_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                media_type.SetUINT64(&MF_MT_FRAME_SIZE, size)?;
                media_type.SetUINT64(&MF_MT_FRAME_RATE, rate)?;
                media_type.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, 1 << 32 | 1)?;
                media_type.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
            };
            let encoded = MFCreateMediaType().map_err(|e| error("recorder", e))?;
            common(&encoded).map_err(|e| error("recorder", e))?;
            encoded
                .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)
                .map_err(|e| error("recorder", e))?;
            encoded
                .SetUINT32(&MF_MT_AVG_BITRATE, bitrate)
                .map_err(|e| error("recorder", e))?;
            let stream = writer
                .AddStream(&encoded)
                .map_err(|e| error("recording stream", e))?;
            let input = MFCreateMediaType().map_err(|e| error("recorder", e))?;
            common(&input).map_err(|e| error("recorder", e))?;
            input
                .SetGUID(&MF_MT_SUBTYPE, &format_subtype(mode.pixel))
                .map_err(|e| error("recorder", e))?;
            writer
                .SetInputMediaType(stream, &input, None)
                .map_err(|e| error("recording input", e))?;
            writer
                .BeginWriting()
                .map_err(|e| error("start recording", e))?;
            Ok(Recorder {
                writer: Send(writer),
                path: path.to_string(),
                start: None,
                last: 0,
                frames: 0,
                width: mode.width,
                height: mode.height,
                error: None,
            })
        }
    }

    /// Writes the reader's sample as it is (no copy), its time from the first one. The first
    /// refusal ends the recording; the app hears of it at once.
    fn write(&mut self, sample: &IMFSample, timestamp: i64, session: u32) {
        if self.error.is_some() {
            return;
        }
        let start = *self.start.get_or_insert(timestamp);
        let time = timestamp - start;
        // SAFETY: a live sample the writer encodes (it keeps its own reference).
        let written = unsafe {
            sample
                .SetSampleTime(time)
                .and_then(|()| self.writer.0.WriteSample(0, sample))
        };
        match written {
            Ok(()) => {
                self.last = time;
                self.frames += 1;
            }
            Err(e) => {
                let message = format!("writing a frame failed: {}", e.message());
                crate::session::record_error(session, &message);
                self.error = Some(message);
            }
        }
    }

    fn finish(self) -> Result<Recording> {
        let Recorder {
            writer,
            path,
            last,
            frames,
            width,
            height,
            error,
            ..
        } = self;
        // SAFETY: finishing the file the writer holds.
        let finalized = unsafe { writer.0.Finalize() }
            .map_err(|e| format!("finishing the file failed: {}", e.message()));
        // Released before a failed recording's file is removed.
        drop(writer);
        let closed = match error {
            Some(message) => Err(message),
            None => finalized,
        };
        crate::backend::finished(
            Recording {
                path,
                frames,
                duration_ms: last as f64 / 10_000.0,
                width,
                height,
            },
            closed,
        )
    }
}

impl Capture for MfCapture {
    fn record_start(&mut self, path: &str, bitrate: u32) -> Result<()> {
        if self
            .recorder
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .is_some()
        {
            return Err(Error::failed("already recording"));
        }
        let mode = Mode {
            pixel: if self.output.pixel == PixelFormat::Yuyv {
                PixelFormat::Yuyv
            } else {
                PixelFormat::Nv12
            },
            ..self.output
        };
        // Made before the capture thread sees it: its frames keep flowing while the encoder starts.
        let recorder = Recorder::new(path, mode, bitrate)?;
        *self.recorder.lock().unwrap_or_else(|p| p.into_inner()) = Some(recorder);
        Ok(())
    }

    fn record_stop(&mut self) -> Result<Recording> {
        let recorder = self
            .recorder
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take();
        recorder
            .ok_or_else(|| Error::failed("not recording"))?
            .finish()
    }
}

/// The capture thread: reads frames until the session stops or the camera ends.
fn run(
    shared: &Shared,
    reader: &IMFSourceReader,
    reads: &Reads,
    output: Mode,
    range: Range,
    recorder: &Mutex<Option<Recorder>>,
) {
    let mut presenters = Presenters::default();
    loop {
        // SAFETY: an asynchronous read: the callback gets its answer.
        if let Err(e) = unsafe { reader.ReadSample(FIRST_VIDEO_STREAM, 0, None, None, None, None) }
        {
            shared.end(error("camera", e));
            return;
        }
        let Read {
            status,
            flags,
            timestamp,
            sample,
        } = {
            let mut state = reads.state.lock().unwrap_or_else(|p| p.into_inner());
            loop {
                if state.stop {
                    return;
                }
                if let Some(read) = state.read.take() {
                    break read;
                }
                state = reads.ready.wait(state).unwrap_or_else(|p| p.into_inner());
            }
        };
        if let Err(e) = status.ok() {
            shared.end(error("camera", e));
            return;
        }
        if flags & (MF_SOURCE_READERF_ERROR.0 as u32 | MF_SOURCE_READERF_ENDOFSTREAM.0 as u32) != 0
        {
            shared.end(Error::new(
                ErrorCode::NotFound,
                "the camera stopped (unplugged or turned off)",
            ));
            return;
        }
        let Some(Send(sample)) = sample else { continue };
        if let Some(recording) = recorder.lock().unwrap_or_else(|p| p.into_inner()).as_mut() {
            recording.write(&sample, timestamp, shared.id());
        }
        let yuyv = output.pixel == PixelFormat::Yuyv;
        let rows = output.height as usize;
        // Rows of all planes: YUY2 one, NV12 the luma and half as many of chroma.
        let plane_rows = if yuyv { rows } else { rows + rows.div_ceil(2) };
        // SAFETY: the sample's buffer, locked for the frame's processing and unlocked after.
        unsafe {
            let Ok(buffer) = sample.ConvertToContiguousBuffer() else {
                continue;
            };
            let two_d = windows::core::Interface::cast::<IMF2DBuffer>(&buffer).ok();
            let mut data = std::ptr::null_mut();
            let (locked, stride, length) = match &two_d {
                Some(two_d) => {
                    let mut pitch = 0i32;
                    let locked = two_d.Lock2D(&mut data, &mut pitch).is_ok();
                    // A negative pitch is a bottom-up picture: only RGB types are, never NV12 or YUY2.
                    (
                        locked,
                        pitch.max(0) as usize,
                        pitch.max(0) as usize * plane_rows,
                    )
                }
                None => {
                    let mut length = 0u32;
                    let locked = buffer.Lock(&mut data, None, Some(&mut length)).is_ok();
                    (
                        locked,
                        output.width as usize * if yuyv { 2 } else { 1 },
                        length as usize,
                    )
                }
            };
            if !locked {
                continue;
            }
            if !data.is_null() && stride > 0 && length >= stride * plane_rows {
                let bytes = std::slice::from_raw_parts(data, stride * plane_rows);
                let planes = if yuyv {
                    Planes::Yuyv {
                        data: bytes,
                        stride,
                    }
                } else {
                    let (y, uv) = bytes.split_at(stride * rows);
                    Planes::Nv12 {
                        y,
                        y_stride: stride,
                        uv,
                        uv_stride: stride,
                    }
                };
                shared.frame(
                    &Image {
                        width: output.width,
                        height: output.height,
                        planes,
                        range,
                    },
                    &mut presenters,
                );
            }
            unlock(&buffer, two_d.as_ref());
        }
    }
}

/// # Safety
/// The buffer was locked by `Lock2D` (when `two_d`) or `Lock`.
unsafe fn unlock(buffer: &IMFMediaBuffer, two_d: Option<&IMF2DBuffer>) {
    // SAFETY: the caller locked it this way.
    let _ = unsafe {
        match two_d {
            Some(two_d) => two_d.Unlock2D(),
            None => buffer.Unlock(),
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_device_the_user_or_the_apps_own_privacy_switch_denies_the_camera() {
        let switches = |set: &'static [(bool, &'static str, &'static str)]| {
            move |machine: bool, key: &str| {
                set.iter()
                    .find(|&&(m, name, _)| m == machine && key.ends_with(name))
                    .map(|&(_, _, value)| value.to_string())
            }
        };
        let package = Some("Acme.Notes_8wekyb3d8bbwe");
        assert_eq!(
            consent(
                switches(&[
                    (false, "\\webcam", "Allow"),
                    (false, "\\NonPackaged", "Allow")
                ]),
                None
            ),
            Permission::Granted
        );
        assert_eq!(consent(switches(&[]), None), Permission::Granted);
        // "Let desktop apps access your camera" off, camera access on.
        assert_eq!(
            consent(
                switches(&[
                    (false, "\\webcam", "Allow"),
                    (false, "\\NonPackaged", "Deny")
                ]),
                None
            ),
            Permission::Denied
        );
        assert_eq!(
            consent(
                switches(&[(true, "\\webcam", "Deny"), (false, "\\webcam", "Allow")]),
                None
            ),
            Permission::Denied
        );
        assert_eq!(
            consent(switches(&[(true, "\\webcam", "Deny")]), package),
            Permission::Denied
        );
        // An app with package identity answers to its package's switch, not the desktop apps' one.
        let desktop_off = switches(&[
            (false, "\\NonPackaged", "Deny"),
            (false, "\\Acme.Notes_8wekyb3d8bbwe", "Allow"),
        ]);
        assert_eq!(consent(desktop_off, package), Permission::Granted);
        let package_off = switches(&[
            (false, "\\NonPackaged", "Allow"),
            (false, "\\Acme.Notes_8wekyb3d8bbwe", "Deny"),
        ]);
        assert_eq!(consent(package_off, None), Permission::Granted);
        assert_eq!(consent(package_off, package), Permission::Denied);
    }

    /// Media Foundation answers a flush on its own thread: the read it cancelled, then `OnFlush`.
    #[test]
    fn a_closing_capture_returns_only_after_the_reader_answered_its_flush() {
        let reads = Arc::new(Reads::default());
        let callback: IMFSourceReaderCallback = Callback(reads.clone()).into();
        let order = Arc::new(Mutex::new(Vec::new()));
        let (flushing, flush_called) = std::sync::mpsc::channel();
        let closer = std::thread::spawn({
            let (reads, order) = (reads.clone(), order.clone());
            move || {
                stop_reading(&reads, || {
                    flushing.send(()).unwrap();
                    Ok(())
                });
                order.lock().unwrap().push("closed");
            }
        });
        flush_called
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("the capture flushes its reader");
        order.lock().unwrap().push("read cancelled");
        // SAFETY: the callback's own methods, as the reader calls them.
        unsafe { callback.OnReadSample(HRESULT(0), FIRST_VIDEO_STREAM, 0, 0, None::<&IMFSample>) }
            .unwrap();
        order.lock().unwrap().push("flushed");
        // SAFETY: as above.
        unsafe { callback.OnFlush(FIRST_VIDEO_STREAM) }.unwrap();
        closer.join().unwrap();
        assert_eq!(
            *order.lock().unwrap(),
            ["read cancelled", "flushed", "closed"]
        );
        assert!(
            reads.state.lock().unwrap().read.is_none(),
            "a read answered while closing holds no sample"
        );
    }

    /// NV12 frames of `width`×`height` written to the system's H.264 encoder, as the capture thread
    /// hands it the reader's samples.
    fn record(path: &std::path::Path, frames: u32) -> Result<Recording> {
        startup()?;
        let (width, height) = (320u32, 240u32);
        let mut recorder = Recorder::new(
            &path.to_string_lossy(),
            Mode {
                width,
                height,
                fps: 30.0,
                pixel: PixelFormat::Nv12,
            },
            1_000_000,
        )?;
        let size = width * height * 3 / 2;
        for frame in 0..frames {
            // SAFETY: a new sample and buffer of `size` bytes, filled while locked.
            unsafe {
                let buffer = MFCreateMemoryBuffer(size).unwrap();
                let mut data = std::ptr::null_mut();
                buffer.Lock(&mut data, None, None).unwrap();
                std::ptr::write_bytes(data, (frame * 20 % 256) as u8, size as usize);
                buffer.Unlock().unwrap();
                buffer.SetCurrentLength(size).unwrap();
                let sample = MFCreateSample().unwrap();
                sample.AddBuffer(&buffer).unwrap();
                sample.SetSampleDuration(333_333).unwrap();
                recorder.write(&sample, 1_000_000 + i64::from(frame) * 333_333, 0);
            }
        }
        recorder.finish()
    }

    #[test]
    fn a_recording_is_an_mp4_of_its_frames_and_one_without_frames_leaves_no_file() {
        let dir = std::env::temp_dir().join(format!("tarve-camera-mf-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let clip = dir.join("clip.mp4");
        let recording = record(&clip, 30).unwrap();
        assert_eq!(
            (recording.frames, recording.width, recording.height),
            (30, 320, 240)
        );
        assert!(
            (recording.duration_ms - 29.0 * 33.3333).abs() < 1.0,
            "{}",
            recording.duration_ms
        );
        let bytes = std::fs::read(&clip).unwrap();
        assert_eq!(&bytes[4..8], b"ftyp", "an MP4");
        let empty = dir.join("empty.mp4");
        let error = record(&empty, 0).unwrap_err();
        assert!(
            error.message.starts_with("recording: "),
            "{}",
            error.message
        );
        assert!(!empty.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
