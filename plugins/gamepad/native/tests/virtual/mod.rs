//! A virtual Xbox 360 controller the tests (and examples/virtual_pad.rs) plug in: through the
//! ViGEmBus driver on Windows, uinput on Linux. Each reports the motors as the host sets them,
//! stops (both at 0) included.
// Each user takes the parts it needs.
#![allow(dead_code)]

#[cfg(target_os = "linux")]
mod uinput;
#[cfg(target_os = "linux")]
pub use uinput::VirtualPad;
#[cfg(windows)]
pub mod foreground;
#[cfg(windows)]
mod vigem;
#[cfg(windows)]
pub use vigem::VirtualPad;

/// What `VirtualPad::set` sends: Xbox 360 report fields.
#[derive(Clone, Copy, Debug, Default)]
pub struct State {
    /// XInput button bits (`A` 0x1000, `B` 0x2000, D-pad up 0x0001…).
    pub buttons: u16,
    pub left_trigger: u8,
    pub right_trigger: u8,
    /// Up is positive, as XInput reports it.
    pub left: (i16, i16),
    pub right: (i16, i16),
}

pub const A: u16 = 0x1000;
pub const B: u16 = 0x2000;
pub const DPAD_DOWN: u16 = 0x0002;

/// Motor strengths a rumble reached the controller with, 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Motors {
    pub strong: f32,
    pub weak: f32,
}

pub const VENDOR: u16 = 0x045e;
pub const PRODUCT: u16 = 0x028e;
