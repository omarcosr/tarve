//! ViGEmBus (Nefarius' virtual gamepad bus driver): a virtual wired Xbox 360 controller, driven
//! through the bus's device interface as ViGEmClient does (ViGEmBusShared.h's IOCTLs).

use super::{Motors, PRODUCT, State, VENDOR};
use std::time::Duration;
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, SP_DEVICE_INTERFACE_DATA,
    SP_DEVICE_INTERFACE_DETAIL_DATA_W, SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces,
    SetupDiGetClassDevsW, SetupDiGetDeviceInterfaceDetailW,
};
use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::IO::{CancelIoEx, DeviceIoControl, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Threading::CreateEventW;
use windows_core::{GUID, PCWSTR};

/// GUID_DEVINTERFACE_BUSENUM_VIGEM.
const BUS: GUID = GUID::from_u128(0x96E42B22_F5E9_42F8_B043_ED0F932F014F);

const fn ctl(function: u32, access: u32) -> u32 {
    // FILE_DEVICE_BUS_EXTENDER, METHOD_BUFFERED.
    (0x2a << 16) | (access << 14) | (function << 2)
}
const WRITE: u32 = 2;
const READ_WRITE: u32 = 3;
const PLUGIN_TARGET: u32 = ctl(0x801, WRITE);
const UNPLUG_TARGET: u32 = ctl(0x802, WRITE);
const CHECK_VERSION: u32 = ctl(0x803, WRITE);
const WAIT_DEVICE_READY: u32 = ctl(0x804, WRITE);
const XUSB_REQUEST_NOTIFICATION: u32 = ctl(0xa01, READ_WRITE);
const XUSB_SUBMIT_REPORT: u32 = ctl(0xa02, WRITE);

#[repr(C)]
struct Plugin {
    size: u32,
    serial: u32,
    /// Xbox360Wired.
    kind: u32,
    vendor: u16,
    product: u16,
}

#[repr(C)]
struct Serial {
    size: u32,
    serial: u32,
}

#[repr(C)]
struct Report {
    size: u32,
    serial: u32,
    buttons: u16,
    left_trigger: u8,
    right_trigger: u8,
    thumbs: [i16; 4],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Notification {
    size: u32,
    serial: u32,
    large_motor: u8,
    small_motor: u8,
    led: u8,
}

struct Bus(HANDLE);
unsafe impl Send for Bus {}
unsafe impl Sync for Bus {}

impl Drop for Bus {
    fn drop(&mut self) {
        // SAFETY: the bus handle this owns.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

impl Bus {
    fn open() -> Result<Bus, String> {
        // SAFETY: SetupAPI enumeration of the bus's interface, freed below.
        unsafe {
            let set = SetupDiGetClassDevsW(
                Some(std::ptr::from_ref(&BUS)),
                PCWSTR::null(),
                None,
                DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
            )
            .map_err(|error| format!("ViGEmBus: {}", error.message()))?;
            let mut interface = SP_DEVICE_INTERFACE_DATA {
                cbSize: std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
                ..Default::default()
            };
            let found = SetupDiEnumDeviceInterfaces(set, None, &BUS, 0, &mut interface);
            if found.is_err() {
                let _ = SetupDiDestroyDeviceInfoList(set);
                return Err("ViGEmBus is not installed (no bus device interface)".into());
            }
            let mut size = 0;
            let _ = SetupDiGetDeviceInterfaceDetailW(
                set,
                &interface,
                None,
                0,
                Some(&raw mut size),
                None,
            );
            let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
            let detail = buffer
                .as_mut_ptr()
                .cast::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>();
            (*detail).cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            let got =
                SetupDiGetDeviceInterfaceDetailW(set, &interface, Some(detail), size, None, None);
            let _ = SetupDiDestroyDeviceInfoList(set);
            got.map_err(|error| format!("ViGEmBus interface path: {}", error.message()))?;
            let path = PCWSTR((&raw const (*detail).DevicePath).cast());
            let handle = CreateFileW(
                path,
                (GENERIC_READ | GENERIC_WRITE).0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                None,
            )
            .map_err(|error| format!("open ViGEmBus: {}", error.message()))?;
            Ok(Bus(handle))
        }
    }

    /// One IOCTL through an overlapped request, waited for up to `wait`; `Ok(false)` when it timed out.
    fn control<T>(
        &self,
        code: u32,
        input: &T,
        output: Option<&mut T>,
        wait: Option<Duration>,
    ) -> Result<bool, String> {
        // SAFETY: an event and an OVERLAPPED that outlive the request (cancelled and waited
        // for before returning on a timeout).
        unsafe {
            let event =
                CreateEventW(None, true, false, PCWSTR::null()).map_err(|error| error.message())?;
            let mut overlapped = OVERLAPPED {
                hEvent: event,
                ..Default::default()
            };
            let size = std::mem::size_of::<T>() as u32;
            let out = output.map(|output| std::ptr::from_mut(output).cast());
            let started = DeviceIoControl(
                self.0,
                code,
                Some(std::ptr::from_ref(input).cast()),
                size,
                out,
                if out.is_some() { size } else { 0 },
                None,
                Some(&raw mut overlapped),
            );
            let pending = match started {
                Ok(()) => false,
                Err(error)
                    if error.code()
                        == windows::Win32::Foundation::ERROR_IO_PENDING.to_hresult() =>
                {
                    true
                }
                Err(error) => {
                    let _ = CloseHandle(event);
                    return Err(format!("IOCTL {code:#x}: {}", error.message()));
                }
            };
            let mut transferred = 0;
            let mut done = true;
            if pending && let Some(wait) = wait {
                use windows::Win32::System::Threading::WaitForSingleObject;
                if WaitForSingleObject(event, wait.as_millis() as u32)
                    != windows::Win32::Foundation::WAIT_OBJECT_0
                {
                    let _ = CancelIoEx(self.0, Some(&raw const overlapped));
                    done = false;
                }
            }
            let result = GetOverlappedResult(self.0, &overlapped, &mut transferred, true);
            let _ = CloseHandle(event);
            if !done {
                return Ok(false);
            }
            result.map_err(|error| format!("IOCTL {code:#x}: {}", error.message()))?;
            Ok(true)
        }
    }
}

pub struct VirtualPad {
    bus: std::sync::Arc<Bus>,
    serial: u32,
}

impl VirtualPad {
    /// `on_rumble` hears each rumble the controller plays, on a thread of its own.
    pub fn plug(on_rumble: impl Fn(Motors) + Send + 'static) -> Result<VirtualPad, String> {
        let bus = Bus::open()?;
        // Older buses do not know the version check; plugging in tells.
        let _ = bus.control(CHECK_VERSION, &Serial { size: 8, serial: 1 }, None, None);
        let mut plugged = None;
        for serial in 1..=16 {
            let plugin = Plugin {
                size: std::mem::size_of::<Plugin>() as u32,
                serial,
                kind: 0,
                vendor: VENDOR,
                product: PRODUCT,
            };
            if bus.control(PLUGIN_TARGET, &plugin, None, None).is_ok() {
                plugged = Some(serial);
                break;
            }
        }
        let serial = plugged.ok_or("ViGEmBus took no virtual controller (16 serials in use?)")?;
        let _ = bus.control(WAIT_DEVICE_READY, &Serial { size: 8, serial }, None, None);
        let bus = std::sync::Arc::new(bus);
        let listener = bus.clone();
        // The bus completes a notification request when the host sets the motors; one stays
        // pending at all times, until the pad is unplugged (which fails the pending one).
        std::thread::spawn(move || {
            loop {
                let request = Notification {
                    size: std::mem::size_of::<Notification>() as u32,
                    serial,
                    large_motor: 0,
                    small_motor: 0,
                    led: 0,
                };
                let mut answer = request;
                if !matches!(
                    listener.control(XUSB_REQUEST_NOTIFICATION, &request, Some(&mut answer), None),
                    Ok(true)
                ) {
                    return;
                }
                on_rumble(Motors {
                    strong: f32::from(answer.large_motor) / 255.0,
                    weak: f32::from(answer.small_motor) / 255.0,
                });
            }
        });
        Ok(VirtualPad { bus, serial })
    }

    pub fn set(&self, state: State) -> Result<(), String> {
        let report = Report {
            size: std::mem::size_of::<Report>() as u32,
            serial: self.serial,
            buttons: state.buttons,
            left_trigger: state.left_trigger,
            right_trigger: state.right_trigger,
            thumbs: [state.left.0, state.left.1, state.right.0, state.right.1],
        };
        self.bus
            .control(XUSB_SUBMIT_REPORT, &report, None, None)
            .map(|_| ())
    }

    pub fn unplug(self) {
        let _ = self.bus.control(
            UNPLUG_TARGET,
            &Serial {
                size: 8,
                serial: self.serial,
            },
            None,
            None,
        );
    }
}
