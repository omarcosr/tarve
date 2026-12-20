//! Fake devices (`ac_fake(1)`): they replace the system backend so tests, CI and apps without a
//! microphone exercise the whole pipeline. Frames come from `ac_fake_push`, on the caller's
//! thread, exactly as a device's audio thread would push them.

use crate::pipeline::Request;
use crate::{Device, DeviceInfo, Error, Opened, devices_changed};
use std::sync::atomic::{AtomicBool, Ordering};

static ENABLED: AtomicBool = AtomicBool::new(false);
/// Whether the second fake device is plugged in.
static SECOND: AtomicBool = AtomicBool::new(true);

pub fn enabled() -> bool {
    ENABLED.load(Ordering::Acquire)
}

pub fn set_enabled(on: bool) {
    SECOND.store(true, Ordering::Release);
    ENABLED.store(on, Ordering::Release);
}

pub fn devices() -> Vec<DeviceInfo> {
    let mut list = vec![DeviceInfo {
        id: "fake:mic".into(),
        name: "Fake microphone".into(),
        is_default: true,
        channels: 2,
        rate: 48_000,
        monitor: false,
    }];
    if SECOND.load(Ordering::Acquire) {
        list.push(DeviceInfo {
            id: "fake:usb".into(),
            name: "Fake USB microphone".into(),
            is_default: false,
            channels: 1,
            rate: 16_000,
            monitor: false,
        });
    }
    list
}

/// Plugs the second fake device in or out, as a hot-plug would.
pub fn plug(present: bool) {
    if SECOND.swap(present, Ordering::AcqRel) != present {
        devices_changed();
    }
}

struct FakeDevice;

impl Device for FakeDevice {
    fn start(&mut self) -> Result<(), Error> {
        Ok(())
    }
    fn pause(&mut self) -> Result<(), Error> {
        Ok(())
    }
    fn stop(&mut self) -> Result<(), Error> {
        Ok(())
    }
}

pub fn open(request: &Request) -> Result<Opened, Error> {
    let list = devices();
    let device = match &request.device {
        Some(id) => list
            .iter()
            .find(|device| device.id == *id)
            .ok_or_else(|| Error::new("not-found", format!("No input device {id}")))?,
        None => &list[0],
    };
    let format = request.format(device.rate, device.channels)?;
    Ok(Opened {
        device: Box::new(FakeDevice),
        format,
        latency_frames: 0,
        id: device.id.clone(),
        name: device.name.clone(),
        fault: crate::pipeline::unknown_fault,
    })
}
