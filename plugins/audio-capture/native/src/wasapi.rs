//! Windows: WASAPI shared mode, event driven. Each stream owns a thread (COM MTA, MMCSS "Pro
//! Audio") that opens the endpoint, waits on the engine's buffer event and pushes every packet
//! through the pipeline; start/pause/stop reach it as commands. The engine converts to the
//! requested rate, channels and sample format (AUTOCONVERTPCM). A device that goes away ends the
//! stream with `disconnected`: the session says so (IAudioSessionEvents), and a running stream
//! whose engine stops signalling checks its device. Microphone privacy settings that deny the
//! app fail with `denied` before the device is touched.

use crate::pipeline::{Format, Request, Sample, Shared, unknown_fault};
use crate::{Device, DeviceInfo, Error, Opened, Permission, devices_changed, lock};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::{
    CloseHandle, E_ACCESSDENIED, ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, HANDLE, PROPERTYKEY,
    WAIT_EVENT, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY, AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_E_DEVICE_IN_USE,
    AUDCLNT_E_DEVICE_INVALIDATED, AUDCLNT_E_SERVICE_NOT_RUNNING, AUDCLNT_E_UNSUPPORTED_FORMAT,
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
    AudioSessionDisconnectReason, AudioSessionState, DEVICE_STATE, DEVICE_STATE_ACTIVE,
    DisconnectReasonExclusiveModeOverride, DisconnectReasonFormatChanged,
    DisconnectReasonServerShutdown, DisconnectReasonSessionLogoff, EDataFlow, ERole,
    IAudioCaptureClient, IAudioClient, IAudioSessionControl, IAudioSessionEvents,
    IAudioSessionEvents_Impl, IMMDevice, IMMDeviceEnumerator, IMMNotificationClient,
    IMMNotificationClient_Impl, MMDeviceEnumerator, PKEY_AudioEngine_DeviceFormat, WAVEFORMATEX,
    WAVEFORMATEXTENSIBLE, WAVEFORMATEXTENSIBLE_0, eCapture, eConsole,
};
use windows::Win32::Media::KernelStreaming::{KSDATAFORMAT_SUBTYPE_PCM, WAVE_FORMAT_EXTENSIBLE};
use windows::Win32::Media::Multimedia::KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
use windows::Win32::Storage::Packaging::Appx::GetCurrentPackageFamilyName;
use windows::Win32::System::Com::StructuredStorage::PropVariantClear;
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize, STGM_READ,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW,
};
use windows::Win32::System::Threading::{
    AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW, CreateEventW, INFINITE,
    SetEvent, WaitForMultipleObjects,
};
use windows::Win32::System::Variant::{VT_BLOB, VT_LPWSTR};
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::core::{BOOL, GUID, HRESULT, HSTRING, PCWSTR, PWSTR, implement, w};

pub const NAME: &str = "wasapi";

/// HRESULT_FROM_WIN32(ERROR_NOT_FOUND): no such endpoint, or no default one.
const E_NOTFOUND: HRESULT = HRESULT(0x8007_0490_u32 as i32);
const CONSENT: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\CapabilityAccessManager\\ConsentStore\\microphone";
/// A running stream whose engine has not signalled for this long checks that its device is still there.
const STALL_MS: u32 = 2_000;

/// COM (multithreaded) for the calling thread, released on drop.
struct Com;

impl Com {
    fn init() -> Result<Com, Error> {
        // SAFETY: paired with CoUninitialize in Drop, on the same thread.
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
            .ok()
            .map_err(|error| failure("CoInitializeEx", &error))?;
        Ok(Com)
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        // SAFETY: this thread initialised COM in Com::init.
        unsafe { CoUninitialize() };
    }
}

/// An event handle usable from any thread, closed on drop.
struct Event(HANDLE);
// SAFETY: a kernel event handle may be signalled and waited on from any thread.
unsafe impl Send for Event {}
// SAFETY: as above.
unsafe impl Sync for Event {}

impl Event {
    fn new() -> Result<Event, Error> {
        // SAFETY: an unnamed auto-reset event.
        unsafe { CreateEventW(None, false, false, None) }
            .map(Event)
            .map_err(|error| failure("CreateEventW", &error))
    }

    fn set(&self) {
        // SAFETY: a live event handle.
        let _ = unsafe { SetEvent(self.0) };
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        // SAFETY: the handle is owned here.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn failure(context: &str, error: &windows::core::Error) -> Error {
    let code = error.code();
    let kind = if code == E_ACCESSDENIED {
        return Error::new("denied", privacy(package_family().is_some()));
    } else if code == AUDCLNT_E_DEVICE_INVALIDATED {
        "disconnected"
    } else if code == E_NOTFOUND {
        "not-found"
    } else if code == AUDCLNT_E_DEVICE_IN_USE {
        "busy"
    } else if code == AUDCLNT_E_UNSUPPORTED_FORMAT {
        "format"
    } else if code == AUDCLNT_E_SERVICE_NOT_RUNNING {
        "unavailable"
    } else {
        "failed"
    };
    Error::new(
        kind,
        format!("{context}: {} (0x{:08X})", error.message(), code.0 as u32),
    )
}

/// Runs COM work on a short-lived MTA thread: the caller's thread may be in any apartment.
fn on_mta<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, Error> + Send + 'static,
) -> Result<T, Error> {
    std::thread::Builder::new()
        .name("tarve-audio-com".into())
        .spawn(move || {
            let _com = Com::init()?;
            work()
        })
        .map_err(|error| Error::new("failed", format!("Cannot start a thread: {error}")))?
        .join()
        .map_err(|_| Error::new("failed", "The audio thread panicked"))?
}

fn enumerator() -> Result<IMMDeviceEnumerator, Error> {
    // SAFETY: COM is initialised on this thread.
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
        .map_err(|error| failure("MMDeviceEnumerator", &error))
}

fn device_id(device: &IMMDevice) -> Result<String, Error> {
    // SAFETY: GetId returns a CoTaskMemAlloc'ed string, freed here.
    unsafe {
        let id = device
            .GetId()
            .map_err(|error| failure("IMMDevice::GetId", &error))?;
        let text = id.to_string().unwrap_or_default();
        CoTaskMemFree(Some(id.0 as *const _));
        Ok(text)
    }
}

/// Friendly name, and the engine's own rate and channel count.
fn describe(device: &IMMDevice) -> (Option<String>, Option<(u32, u16)>) {
    // SAFETY: reads two properties and clears each PROPVARIANT.
    unsafe {
        let Ok(store) = device.OpenPropertyStore(STGM_READ) else {
            return (None, None);
        };
        let name = property(&store, &PKEY_Device_FriendlyName, |value| {
            let inner = &value.Anonymous.Anonymous;
            (inner.vt == VT_LPWSTR)
                .then(|| inner.Anonymous.pwszVal.to_string().ok())
                .flatten()
        });
        let format = property(&store, &PKEY_AudioEngine_DeviceFormat, |value| {
            let inner = &value.Anonymous.Anonymous;
            let blob = inner.Anonymous.blob;
            (inner.vt == VT_BLOB
                && blob.cbSize as usize >= size_of::<WAVEFORMATEX>()
                && !blob.pBlobData.is_null())
            .then(|| {
                let wave = std::ptr::read_unaligned(blob.pBlobData as *const WAVEFORMATEX);
                (wave.nSamplesPerSec, wave.nChannels)
            })
        });
        (name, format)
    }
}

unsafe fn property<T>(
    store: &IPropertyStore,
    key: &PROPERTYKEY,
    read: impl FnOnce(&windows::Win32::System::Com::StructuredStorage::PROPVARIANT) -> Option<T>,
) -> Option<T> {
    // SAFETY: the value is cleared after `read`.
    unsafe {
        let mut value = store.GetValue(key).ok()?;
        let result = read(&value);
        let _ = PropVariantClear(&mut value);
        result
    }
}

pub fn devices() -> Result<Vec<DeviceInfo>, Error> {
    on_mta(|| {
        let enumerator = enumerator()?;
        // SAFETY: COM calls on this MTA thread.
        unsafe {
            let default = enumerator
                .GetDefaultAudioEndpoint(eCapture, eConsole)
                .ok()
                .and_then(|device| device_id(&device).ok());
            let collection = enumerator
                .EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)
                .map_err(|error| failure("EnumAudioEndpoints", &error))?;
            let count = collection
                .GetCount()
                .map_err(|error| failure("IMMDeviceCollection::GetCount", &error))?;
            let mut list = Vec::with_capacity(count as usize);
            for index in 0..count {
                let Ok(device) = collection.Item(index) else {
                    continue;
                };
                let id = device_id(&device)?;
                let (name, format) = describe(&device);
                let (rate, channels) = format.unwrap_or((0, 0));
                list.push(DeviceInfo {
                    is_default: default.as_deref() == Some(id.as_str()),
                    name: name.unwrap_or_else(|| id.clone()),
                    id,
                    channels,
                    rate,
                    monitor: false,
                });
            }
            Ok(list)
        }
    })
}

fn consent(root: HKEY, key: &str) -> Option<String> {
    let mut buffer = [0u16; 16];
    let mut size = std::mem::size_of_val(&buffer) as u32;
    // SAFETY: `buffer` holds `size` bytes.
    let status = unsafe {
        RegGetValueW(
            root,
            &HSTRING::from(key),
            w!("Value"),
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&raw mut size),
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    let len = (size as usize / 2).saturating_sub(1).min(buffer.len());
    Some(String::from_utf16_lossy(&buffer[..len]))
}

/// The package family name of an app running with package identity (an MSIX install).
fn package_family() -> Option<String> {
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

fn privacy(packaged: bool) -> &'static str {
    if packaged {
        "Windows blocks microphone access: turn on Settings > Privacy & security > Microphone > Microphone access and the switch for this app"
    } else {
        "Windows blocks microphone access: turn on Settings > Privacy & security > Microphone > Microphone access and \"Let desktop apps access your microphone\""
    }
}

/// The microphone privacy switches that apply to this app: the device's, the user's, then the
/// app's own: "Let desktop apps access your microphone" for an unpackaged app, its package's
/// switch for one with package identity.
fn denied_by(consent: &dyn Fn(HKEY, &str) -> Option<String>, package: Option<&str>) -> bool {
    let denied = |root: HKEY, key: &str| {
        consent(root, key).is_some_and(|value| value.eq_ignore_ascii_case("Deny"))
    };
    let app = format!("{CONSENT}\\{}", package.unwrap_or("NonPackaged"));
    denied(HKEY_LOCAL_MACHINE, CONSENT)
        || denied(HKEY_CURRENT_USER, CONSENT)
        || denied(HKEY_CURRENT_USER, &app)
}

pub fn permission() -> Permission {
    if denied_by(&consent, package_family().as_deref()) {
        Permission::Denied
    } else {
        Permission::Granted
    }
}

#[derive(Clone, Copy)]
enum Command {
    Start,
    Pause,
    Stop,
}

type Reply = Sender<Result<(), Error>>;

struct Control {
    wake: Event,
    commands: Mutex<VecDeque<(Command, Reply)>>,
    closing: AtomicBool,
}

struct Wasapi {
    control: Arc<Control>,
    thread: Option<JoinHandle<()>>,
}

impl Wasapi {
    fn send(&self, command: Command) -> Result<(), Error> {
        let (reply, answer) = channel();
        lock(&self.control.commands).push_back((command, reply));
        self.control.wake.set();
        answer
            .recv()
            .map_err(|_| Error::new("disconnected", "The capture thread ended"))?
    }
}

impl Device for Wasapi {
    fn start(&mut self) -> Result<(), Error> {
        self.send(Command::Start)
    }
    fn pause(&mut self) -> Result<(), Error> {
        self.send(Command::Pause)
    }
    fn stop(&mut self) -> Result<(), Error> {
        self.send(Command::Stop)
    }
}

impl Drop for Wasapi {
    fn drop(&mut self) {
        self.control.closing.store(true, Ordering::Release);
        self.control.wake.set();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct Ready {
    format: Format,
    latency_frames: u32,
    id: String,
    name: String,
}

pub fn open(request: &Request, shared: Arc<Shared>) -> Result<Opened, Error> {
    let package = package_family();
    if denied_by(&consent, package.as_deref()) {
        return Err(Error::new("denied", privacy(package.is_some())));
    }
    let control = Arc::new(Control {
        wake: Event::new()?,
        commands: Mutex::new(VecDeque::new()),
        closing: AtomicBool::new(false),
    });
    let (ready, opened) = channel();
    let thread = {
        let control = control.clone();
        let request = request.clone();
        std::thread::Builder::new()
            .name("tarve-audio-capture".into())
            .spawn(move || capture(&request, &shared, &control, ready))
            .map_err(|error| {
                Error::new(
                    "failed",
                    format!("Cannot start the capture thread: {error}"),
                )
            })?
    };
    let device = Wasapi {
        control,
        thread: Some(thread),
    };
    let ready = opened.recv().map_err(|_| {
        Error::new(
            "failed",
            "The capture thread ended while opening the device",
        )
    })??;
    Ok(Opened {
        device: Box::new(device),
        format: ready.format,
        latency_frames: ready.latency_frames,
        id: ready.id,
        name: ready.name,
        fault: unknown_fault,
    })
}

fn wave_format(format: &Format) -> WAVEFORMATEXTENSIBLE {
    let bits = (format.sample.bytes() * 8) as u16;
    let block = format.frame_bytes() as u16;
    WAVEFORMATEXTENSIBLE {
        Format: WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_EXTENSIBLE as u16,
            nChannels: format.channels,
            nSamplesPerSec: format.rate,
            nAvgBytesPerSec: format.rate * u32::from(block),
            nBlockAlign: block,
            wBitsPerSample: bits,
            cbSize: 22,
        },
        Samples: WAVEFORMATEXTENSIBLE_0 {
            wValidBitsPerSample: bits,
        },
        // Mono front centre, stereo front left/right, then the usual layouts up to 7.1.
        dwChannelMask: match format.channels {
            1 => 0x4,
            2 => 0x3,
            3 => 0x7,
            4 => 0x33,
            5 => 0x37,
            6 => 0x3F,
            7 => 0x13F,
            _ => 0x63F,
        },
        SubFormat: match format.sample {
            Sample::F32 => KSDATAFORMAT_SUBTYPE_IEEE_FLOAT,
            Sample::I16 => KSDATAFORMAT_SUBTYPE_PCM,
        },
    }
}

/// Tells the capture thread the session ended (device removed, format changed, service stopped…).
#[implement(IAudioSessionEvents)]
struct SessionEvents {
    ended: Arc<Event>,
    reason: Arc<AtomicI32>,
}

impl IAudioSessionEvents_Impl for SessionEvents_Impl {
    fn OnDisplayNameChanged(
        &self,
        _name: &PCWSTR,
        _context: *const GUID,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn OnIconPathChanged(
        &self,
        _path: &PCWSTR,
        _context: *const GUID,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn OnSimpleVolumeChanged(
        &self,
        _volume: f32,
        _mute: BOOL,
        _context: *const GUID,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn OnChannelVolumeChanged(
        &self,
        _count: u32,
        _volumes: *const f32,
        _changed: u32,
        _context: *const GUID,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn OnGroupingParamChanged(
        &self,
        _grouping: *const GUID,
        _context: *const GUID,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn OnStateChanged(&self, _state: AudioSessionState) -> windows::core::Result<()> {
        Ok(())
    }
    fn OnSessionDisconnected(
        &self,
        reason: AudioSessionDisconnectReason,
    ) -> windows::core::Result<()> {
        self.reason.store(reason.0, Ordering::Release);
        self.ended.set();
        Ok(())
    }
}

fn disconnected(reason: AudioSessionDisconnectReason) -> Error {
    if reason == DisconnectReasonServerShutdown {
        Error::new("unavailable", "The Windows audio service stopped")
    } else if reason == DisconnectReasonExclusiveModeOverride {
        Error::new(
            "busy",
            "Another app took the input device in exclusive mode",
        )
    } else if reason == DisconnectReasonFormatChanged {
        Error::new(
            "disconnected",
            "The input device's format changed in the sound settings",
        )
    } else if reason == DisconnectReasonSessionLogoff {
        Error::new("disconnected", "The user signed out")
    } else {
        Error::new("disconnected", "The input device was disconnected")
    }
}

struct Session {
    client: IAudioClient,
    capture: IAudioCaptureClient,
    buffer_event: Event,
    control: IAudioSessionControl,
    events: IAudioSessionEvents,
    ended: Arc<Event>,
    reason: Arc<AtomicI32>,
    buffer_frames: u32,
    ready: Ready,
}

fn initialize(request: &Request) -> Result<Session, Error> {
    let enumerator = enumerator()?;
    // SAFETY: COM calls on the capture thread, which initialised the MTA.
    unsafe {
        let device = match &request.device {
            Some(id) => enumerator
                .GetDevice(&HSTRING::from(id.as_str()))
                .map_err(|error| {
                    if error.code() == E_NOTFOUND {
                        Error::new("not-found", format!("No input device {id}"))
                    } else {
                        failure("IMMDeviceEnumerator::GetDevice", &error)
                    }
                })?,
            None => enumerator
                .GetDefaultAudioEndpoint(eCapture, eConsole)
                .map_err(|error| {
                    if error.code() == E_NOTFOUND {
                        Error::new(
                            "not-found",
                            "No microphone or other input device is connected",
                        )
                    } else {
                        failure("GetDefaultAudioEndpoint", &error)
                    }
                })?,
        };
        let id = device_id(&device)?;
        let name = describe(&device).0.unwrap_or_else(|| id.clone());
        let client: IAudioClient = device
            .Activate(CLSCTX_ALL, None)
            .map_err(|error| failure("IMMDevice::Activate", &error))?;
        let mix = client
            .GetMixFormat()
            .map_err(|error| failure("IAudioClient::GetMixFormat", &error))?;
        let (mix_rate, mix_channels) = ((*mix).nSamplesPerSec, (*mix).nChannels);
        CoTaskMemFree(Some(mix as *const _));
        let format = request.format(mix_rate, mix_channels)?;
        let wave = wave_format(&format);
        // Room for two batches (at least 20 ms): the engine still wakes every device period.
        let frames = i64::from(format.batch.max(format.rate / 100)) * 2;
        let duration = frames * 10_000_000 / i64::from(format.rate);
        client
            .Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_EVENTCALLBACK
                    | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                    | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                duration,
                0,
                (&raw const wave).cast::<WAVEFORMATEX>(),
                None,
            )
            .map_err(|error| failure("IAudioClient::Initialize", &error))?;
        let buffer_event = Event::new()?;
        client
            .SetEventHandle(buffer_event.0)
            .map_err(|error| failure("IAudioClient::SetEventHandle", &error))?;
        let capture: IAudioCaptureClient = client
            .GetService()
            .map_err(|error| failure("IAudioClient::GetService", &error))?;
        let control: IAudioSessionControl = client
            .GetService()
            .map_err(|error| failure("IAudioClient::GetService", &error))?;
        let buffer_frames = client
            .GetBufferSize()
            .map_err(|error| failure("IAudioClient::GetBufferSize", &error))?;
        let ended = Arc::new(Event::new()?);
        let reason = Arc::new(AtomicI32::new(0));
        let events: IAudioSessionEvents = SessionEvents {
            ended: ended.clone(),
            reason: reason.clone(),
        }
        .into();
        // The last call that can fail: a registration is never left behind.
        control
            .RegisterAudioSessionNotification(&events)
            .map_err(|error| {
                failure(
                    "IAudioSessionControl::RegisterAudioSessionNotification",
                    &error,
                )
            })?;
        let latency = client.GetStreamLatency().unwrap_or(0);
        let mut period = 0i64;
        let _ = client.GetDevicePeriod(Some(&raw mut period), None);
        let latency_frames =
            ((latency + period).max(0) * i64::from(format.rate) / 10_000_000) as u32;
        Ok(Session {
            client,
            capture,
            buffer_event,
            control,
            events,
            ended,
            reason,
            buffer_frames,
            ready: Ready {
                format,
                latency_frames,
                id,
                name,
            },
        })
    }
}

fn capture(
    request: &Request,
    shared: &Shared,
    control: &Control,
    ready: Sender<Result<Ready, Error>>,
) {
    let com = match Com::init() {
        Ok(com) => com,
        Err(error) => {
            let _ = ready.send(Err(error));
            return;
        }
    };
    let session = match initialize(request) {
        Ok(session) => session,
        Err(error) => {
            let _ = ready.send(Err(error));
            return;
        }
    };
    let Session {
        client,
        capture,
        buffer_event,
        control: session,
        events,
        ended,
        reason,
        buffer_frames,
        ready: opened,
    } = session;
    let frame_bytes = opened.format.frame_bytes();
    if ready.send(Ok(opened)).is_err() {
        // SAFETY: the registration made in initialize().
        let _ = unsafe { session.UnregisterAudioSessionNotification(&events) };
        return;
    }
    let mut task = 0u32;
    // SAFETY: registers this thread with MMCSS; reverted below.
    let mmcss = unsafe { AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut task) }.ok();
    // Silent packets are pushed from here: no packet is longer than the buffer.
    let silence = vec![0u8; buffer_frames as usize * frame_bytes];
    let mut failed = false;
    let mut running = false;
    let mut fresh = false;
    let handles = [buffer_event.0, control.wake.0, ended.0];
    loop {
        let timeout = if running && !failed {
            STALL_MS
        } else {
            INFINITE
        };
        // SAFETY: three live event handles.
        let woke = unsafe { WaitForMultipleObjects(&handles, false, timeout) };
        if woke == WAIT_EVENT(WAIT_OBJECT_0.0 + 1) {
            loop {
                let Some((command, reply)) = lock(&control.commands).pop_front() else {
                    break;
                };
                let result = if failed {
                    Err(shared
                        .error()
                        .unwrap_or_else(|| Error::new("disconnected", "The input device is gone")))
                } else {
                    // SAFETY: the client lives on this thread.
                    unsafe {
                        match command {
                            Command::Start => {
                                fresh = true;
                                client.Start()
                            }
                            Command::Pause => client.Stop(),
                            Command::Stop => client.Stop().and_then(|()| client.Reset()),
                        }
                    }
                    .map(|()| running = matches!(command, Command::Start))
                    .map_err(|error| failure("IAudioClient", &error))
                };
                let _ = reply.send(result);
            }
            if control.closing.load(Ordering::Acquire) {
                break;
            }
            continue;
        }
        if failed {
            continue;
        }
        let outcome = if woke == WAIT_OBJECT_0 {
            drain(&capture, shared, frame_bytes, &silence, &mut fresh)
                .map_err(|error| failure("Capture", &error))
        } else if woke == WAIT_EVENT(WAIT_OBJECT_0.0 + 2) {
            Err(disconnected(AudioSessionDisconnectReason(
                reason.load(Ordering::Acquire),
            )))
        } else if woke == WAIT_TIMEOUT {
            // SAFETY: the client lives on this thread.
            unsafe { client.GetCurrentPadding() }
                .map(drop)
                .map_err(|error| failure("Capture", &error))
        } else {
            Ok(())
        };
        if let Err(error) = outcome {
            failed = true;
            shared.fail(error);
        }
    }
    // SAFETY: the client lives on this thread; MMCSS was set above.
    unsafe {
        let _ = client.Stop();
        let _ = session.UnregisterAudioSessionNotification(&events);
        if let Some(handle) = mmcss {
            let _ = AvRevertMmThreadCharacteristics(handle);
        }
    }
    drop(events);
    drop(session);
    drop(capture);
    drop(client);
    drop(buffer_event);
    drop(com);
}

/// Every packet the engine has ready, through the pipeline. No locks, no allocation.
fn drain(
    capture: &IAudioCaptureClient,
    shared: &Shared,
    frame_bytes: usize,
    silence: &[u8],
    fresh: &mut bool,
) -> windows::core::Result<()> {
    loop {
        // SAFETY: buffers are released before the next GetBuffer.
        unsafe {
            if capture.GetNextPacketSize()? == 0 {
                return Ok(());
            }
            let mut data = std::ptr::null_mut();
            let mut frames = 0u32;
            let mut flags = 0u32;
            capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
            let bytes = frames as usize * frame_bytes;
            // The first packet after Start always reports a discontinuity.
            if flags & AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32 != 0 && !*fresh {
                shared.glitch();
            }
            *fresh = false;
            if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                shared.push(&silence[..bytes.min(silence.len())]);
            } else {
                shared.push(std::slice::from_raw_parts(data, bytes));
            }
            capture.ReleaseBuffer(frames)?;
        }
    }
}

#[implement(IMMNotificationClient)]
struct Notifier;

impl IMMNotificationClient_Impl for Notifier_Impl {
    fn OnDeviceStateChanged(
        &self,
        _id: &PCWSTR,
        _state: DEVICE_STATE,
    ) -> windows::core::Result<()> {
        devices_changed();
        Ok(())
    }
    fn OnDeviceAdded(&self, _id: &PCWSTR) -> windows::core::Result<()> {
        devices_changed();
        Ok(())
    }
    fn OnDeviceRemoved(&self, _id: &PCWSTR) -> windows::core::Result<()> {
        devices_changed();
        Ok(())
    }
    fn OnDefaultDeviceChanged(
        &self,
        flow: EDataFlow,
        role: ERole,
        _id: &PCWSTR,
    ) -> windows::core::Result<()> {
        if flow == eCapture && role == eConsole {
            devices_changed();
        }
        Ok(())
    }
    fn OnPropertyValueChanged(
        &self,
        _id: &PCWSTR,
        _key: &PROPERTYKEY,
    ) -> windows::core::Result<()> {
        Ok(())
    }
}

struct Watcher {
    stop: Arc<Event>,
    thread: JoinHandle<()>,
}

static WATCHER: Mutex<Option<Watcher>> = Mutex::new(None);

/// Endpoint notifications on a thread of their own while watched.
pub fn watch(on: bool) -> Result<(), Error> {
    let mut watcher = lock(&WATCHER);
    if !on {
        if let Some(Watcher { stop, thread }) = watcher.take() {
            stop.set();
            let _ = thread.join();
        }
        return Ok(());
    }
    if watcher.is_some() {
        return Ok(());
    }
    let stop = Arc::new(Event::new()?);
    let (ready, registered) = channel::<Result<(), Error>>();
    let thread = {
        let stop = stop.clone();
        std::thread::Builder::new()
            .name("tarve-audio-devices".into())
            .spawn(move || {
                let registration = (|| {
                    let com = Com::init()?;
                    let enumerator = enumerator()?;
                    let client: IMMNotificationClient = Notifier.into();
                    // SAFETY: unregistered below, before COM is released.
                    unsafe { enumerator.RegisterEndpointNotificationCallback(&client) }
                        .map_err(|error| failure("RegisterEndpointNotificationCallback", &error))?;
                    Ok((com, enumerator, client))
                })();
                let (com, enumerator, client) = match registration {
                    Ok(registered) => registered,
                    Err(error) => {
                        let _ = ready.send(Err(error));
                        return;
                    }
                };
                let _ = ready.send(Ok(()));
                // SAFETY: a live event handle.
                unsafe { WaitForMultipleObjects(&[stop.0], false, INFINITE) };
                // SAFETY: the callback registered above.
                let _ = unsafe { enumerator.UnregisterEndpointNotificationCallback(&client) };
                drop(client);
                drop(enumerator);
                drop(com);
            })
            .map_err(|error| {
                Error::new(
                    "failed",
                    format!("Cannot start the device watcher: {error}"),
                )
            })?
    };
    registered
        .recv()
        .map_err(|_| Error::new("failed", "The device watcher ended"))??;
    *watcher = Some(Watcher { stop, thread });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A registry holding `values` under the user's microphone consent store.
    fn user(
        values: &'static [(&'static str, &'static str)],
    ) -> impl Fn(HKEY, &str) -> Option<String> {
        move |root, key| {
            let app = key.strip_prefix(CONSENT)?.strip_prefix('\\')?;
            (root == HKEY_CURRENT_USER).then_some(())?;
            values
                .iter()
                .find(|(name, _)| *name == app)
                .map(|(_, value)| (*value).to_owned())
        }
    }

    #[test]
    fn an_app_with_package_identity_answers_to_its_package_switch_not_the_desktop_one() {
        let desktop_off = user(&[
            ("NonPackaged", "Deny"),
            ("Acme.Notes_8wekyb3d8bbwe", "Allow"),
        ]);
        assert!(denied_by(&desktop_off, None));
        assert!(!denied_by(&desktop_off, Some("Acme.Notes_8wekyb3d8bbwe")));
        let package_off = user(&[
            ("NonPackaged", "Allow"),
            ("Acme.Notes_8wekyb3d8bbwe", "Deny"),
        ]);
        assert!(!denied_by(&package_off, None));
        assert!(denied_by(&package_off, Some("Acme.Notes_8wekyb3d8bbwe")));
        let device_off = |root: HKEY, key: &str| {
            (root == HKEY_LOCAL_MACHINE && key == CONSENT).then(|| "Deny".to_owned())
        };
        assert!(denied_by(&device_off, None));
        assert!(denied_by(&device_off, Some("Acme.Notes_8wekyb3d8bbwe")));
    }
}
