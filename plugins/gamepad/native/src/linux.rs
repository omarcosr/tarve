//! Linux: evdev. A reader thread waits in `poll` on the controllers' `/dev/input/event*` nodes,
//! an inotify watch of `/dev/input` (controllers connecting and going, and udev granting
//! access after creating a node) and a pipe that stops it; it wakes only when one has
//! something. Raw buttons, axes and hats become the W3C standard layout through SDL's
//! controller database (`gamecontrollerdb.txt`), else through the kernel's gamepad key codes
//! (Documentation/input/gamepad.rst), else stay raw. Rumble is a force-feedback `FF_RUMBLE`
//! effect, which needs write access to the node (udev's `uaccess` gives it to the seat's user).

use crate::mapping::{self, Input, Mapping, Output, Range, Raw};
use crate::pad::{
    FLAG_RUMBLE, FLAG_STANDARD, Pad, Presses, Rumble, Rumbled, STANDARD_AXES, STANDARD_BUTTONS,
    button,
};
use crate::{BACKEND_EVDEV, Backend};
use std::ffi::CString;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

/// SDL_GameControllerDB's Linux entries (zlib license, see native/gamecontrollerdb.LICENSE).
const DATABASE: &str = include_str!("../gamecontrollerdb.txt");

pub const EV_SYN: u16 = 0x00;
pub const EV_KEY: u16 = 0x01;
pub const EV_ABS: u16 = 0x03;
pub const EV_FF: u16 = 0x15;
const SYN_REPORT: u16 = 0;
const SYN_DROPPED: u16 = 3;
pub const KEY_MAX: usize = 0x2ff;
pub const ABS_MAX: usize = 0x3f;
const FF_MAX: usize = 0x7f;
pub const FF_RUMBLE: u16 = 0x50;
const BTN_LEFT: usize = 0x110;
pub const BTN_JOYSTICK: usize = 0x120;
pub const BTN_SOUTH: usize = 0x130;
pub const BTN_EAST: usize = 0x131;
pub const BTN_X: usize = 0x133;
pub const BTN_Y: usize = 0x134;
pub const BTN_TL: usize = 0x136;
pub const BTN_TR: usize = 0x137;
pub const BTN_TL2: usize = 0x138;
pub const BTN_TR2: usize = 0x139;
pub const BTN_SELECT: usize = 0x13a;
pub const BTN_START: usize = 0x13b;
pub const BTN_MODE: usize = 0x13c;
pub const BTN_THUMBL: usize = 0x13d;
pub const BTN_THUMBR: usize = 0x13e;
const BTN_DIGI: usize = 0x140;
const BTN_TOUCH: usize = 0x14a;
pub const BTN_DPAD_UP: usize = 0x220;
pub const BTN_DPAD_DOWN: usize = 0x221;
pub const BTN_DPAD_LEFT: usize = 0x222;
pub const BTN_DPAD_RIGHT: usize = 0x223;
pub const ABS_X: usize = 0x00;
pub const ABS_Y: usize = 0x01;
pub const ABS_Z: usize = 0x02;
pub const ABS_RX: usize = 0x03;
pub const ABS_RY: usize = 0x04;
pub const ABS_RZ: usize = 0x05;
const ABS_GAS: usize = 0x09;
const ABS_BRAKE: usize = 0x0a;
pub const ABS_HAT0X: usize = 0x10;
const ABS_HAT3Y: usize = 0x17;
const INPUT_PROP_ACCELEROMETER: usize = 0x06;

const fn ioc(dir: u32, nr: u32, size: usize) -> u32 {
    (dir << 30) | ((size as u32) << 16) | ((b'E' as u32) << 8) | nr
}
const IOC_WRITE: u32 = 1;
const IOC_READ: u32 = 2;
const fn eviocgbit(ev: usize, len: usize) -> u32 {
    ioc(IOC_READ, 0x20 + ev as u32, len)
}
const EVIOCGID: u32 = ioc(IOC_READ, 0x02, std::mem::size_of::<libc::input_id>());
const fn eviocgname(len: usize) -> u32 {
    ioc(IOC_READ, 0x06, len)
}
const fn eviocgprop(len: usize) -> u32 {
    ioc(IOC_READ, 0x09, len)
}
const fn eviocgkey(len: usize) -> u32 {
    ioc(IOC_READ, 0x18, len)
}
const fn eviocgabs(abs: usize) -> u32 {
    ioc(
        IOC_READ,
        0x40 + abs as u32,
        std::mem::size_of::<libc::input_absinfo>(),
    )
}
const EVIOCSFF: u32 = ioc(IOC_WRITE, 0x80, std::mem::size_of::<libc::ff_effect>());

fn ioctl(fd: RawFd, request: u32, argument: *mut libc::c_void) -> bool {
    // SAFETY: each request names the size of what `argument` points to.
    unsafe { libc::ioctl(fd, request as _, argument) >= 0 }
}

pub fn bits(fd: RawFd, ev: usize, max: usize) -> Vec<u8> {
    let mut bits = vec![0u8; max / 8 + 1];
    if !ioctl(fd, eviocgbit(ev, bits.len()), bits.as_mut_ptr().cast()) {
        bits.fill(0);
    }
    bits
}

pub fn test_bit(bits: &[u8], bit: usize) -> bool {
    bits.get(bit / 8)
        .is_some_and(|byte| byte & (1 << (bit % 8)) != 0)
}

/// How a node's raw state is numbered (as SDL's Linux joystick driver numbers it).
#[derive(Debug, PartialEq)]
pub struct Layout {
    /// Key codes in button order.
    pub keys: Vec<u16>,
    /// Absolute axis codes in axis order (hats left out).
    pub axes: Vec<u16>,
    /// The hats present (0..4), in hat order.
    pub hats: Vec<u8>,
}

impl Layout {
    pub fn new(key_bits: &[u8], abs_bits: &[u8]) -> Layout {
        let keys = (BTN_JOYSTICK..KEY_MAX)
            .chain(0..BTN_JOYSTICK)
            .filter(|&key| test_bit(key_bits, key))
            .map(|key| key as u16)
            .collect();
        let axes = (0..ABS_MAX)
            .filter(|&abs| !(ABS_HAT0X..=ABS_HAT3Y).contains(&abs) && test_bit(abs_bits, abs))
            .map(|abs| abs as u16)
            .collect();
        let hats = (0..4u8)
            .filter(|&hat| {
                let x = ABS_HAT0X + 2 * usize::from(hat);
                test_bit(abs_bits, x) || test_bit(abs_bits, x + 1)
            })
            .collect();
        Layout { keys, axes, hats }
    }

    /// The standard layout from the kernel's gamepad codes, as SDL guesses one for a controller
    /// its database does not know; `None` without a south button or a D-pad.
    pub fn kernel_gamepad_mapping(&self, name: &str) -> Option<Mapping> {
        let key = |code: usize| {
            self.keys
                .iter()
                .position(|&key| usize::from(key) == code)
                .map(Input::Button)
        };
        let axis = |code: usize| {
            self.axes
                .iter()
                .position(|&abs| usize::from(abs) == code)
                .map(|index| Input::Axis {
                    index,
                    range: Range::Full,
                    invert: false,
                })
        };
        let has_dpad = key(BTN_DPAD_UP).is_some() || self.hats.first() == Some(&0);
        if key(BTN_SOUTH).is_none() && !has_dpad {
            return None;
        }
        let mut bindings = Vec::new();
        let mut bind = |output: Output, input: Option<Input>| {
            if let Some(input) = input {
                bindings.push((output, input));
            }
        };
        for (code, standard) in [
            (BTN_SOUTH, button::A),
            (BTN_EAST, button::B),
            (BTN_X, button::X),
            (BTN_Y, button::Y),
            (BTN_TL, button::LEFT_SHOULDER),
            (BTN_TR, button::RIGHT_SHOULDER),
            (BTN_SELECT, button::BACK),
            (BTN_START, button::START),
            (BTN_MODE, button::GUIDE),
            (BTN_THUMBL, button::LEFT_STICK),
            (BTN_THUMBR, button::RIGHT_STICK),
            (BTN_DPAD_UP, button::DPAD_UP),
            (BTN_DPAD_DOWN, button::DPAD_DOWN),
            (BTN_DPAD_LEFT, button::DPAD_LEFT),
            (BTN_DPAD_RIGHT, button::DPAD_RIGHT),
        ] {
            bind(Output::Button(standard), key(code));
        }
        if self.hats.first() == Some(&0) {
            for (mask, standard) in [
                (1, button::DPAD_UP),
                (2, button::DPAD_RIGHT),
                (4, button::DPAD_DOWN),
                (8, button::DPAD_LEFT),
            ] {
                bind(
                    Output::Button(standard),
                    Some(Input::Hat { index: 0, mask }),
                );
            }
        }
        // Analog triggers on Z/RZ (xpad's layout), else on brake and gas, else digital.
        let (left, right) = match (axis(ABS_Z), axis(ABS_RZ), axis(ABS_BRAKE), axis(ABS_GAS)) {
            (Some(left), Some(right), _, _) if axis(ABS_RX).is_some() => (Some(left), Some(right)),
            (_, _, Some(left), Some(right)) => (Some(left), Some(right)),
            _ => (key(BTN_TL2), key(BTN_TR2)),
        };
        bind(Output::Button(button::LEFT_TRIGGER), left);
        bind(Output::Button(button::RIGHT_TRIGGER), right);
        bind(
            Output::Axis {
                index: 0,
                range: Range::Full,
            },
            axis(ABS_X),
        );
        bind(
            Output::Axis {
                index: 1,
                range: Range::Full,
            },
            axis(ABS_Y),
        );
        // The right stick on RX/RY, else (no RX: a pad whose Z/RZ are not triggers) on Z/RZ.
        if axis(ABS_RX).is_some() {
            bind(
                Output::Axis {
                    index: 2,
                    range: Range::Full,
                },
                axis(ABS_RX),
            );
            bind(
                Output::Axis {
                    index: 3,
                    range: Range::Full,
                },
                axis(ABS_RY),
            );
        } else {
            bind(
                Output::Axis {
                    index: 2,
                    range: Range::Full,
                },
                axis(ABS_Z),
            );
            bind(
                Output::Axis {
                    index: 3,
                    range: Range::Full,
                },
                axis(ABS_RZ),
            );
        }
        Some(Mapping {
            name: name.to_string(),
            bindings,
        })
    }
}

struct Device {
    path: String,
    fd: OwnedFd,
    pad: Pad,
    layout: Layout,
    mapping: Option<Mapping>,
    /// By key code and by axis code: where each lands in the raw state.
    key_index: Vec<Option<u16>>,
    abs_index: Vec<Option<u16>>,
    abs_range: Vec<(i32, i32)>,
    buttons: Vec<bool>,
    axes: Vec<f32>,
    hat_values: [[i32; 2]; 4],
    hats: Vec<u8>,
    effect: i16,
    presses: Presses,
}

impl Device {
    fn open(path: &str) -> Option<Device> {
        let c_path = CString::new(path).ok()?;
        let flags = libc::O_NONBLOCK | libc::O_CLOEXEC;
        // SAFETY: a NUL-terminated path; the descriptor is owned below.
        let mut fd = unsafe { libc::open(c_path.as_ptr(), libc::O_RDWR | flags) };
        if fd < 0 {
            fd = unsafe { libc::open(c_path.as_ptr(), libc::O_RDONLY | flags) };
        }
        if fd < 0 {
            return None;
        }
        let writable = unsafe { libc::fcntl(fd, libc::F_GETFL) } & libc::O_ACCMODE == libc::O_RDWR;
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };
        let raw = fd.as_raw_fd();
        let ev_bits = bits(raw, 0, 0x1f);
        let key_bits = bits(raw, EV_KEY.into(), KEY_MAX);
        let abs_bits = bits(raw, EV_ABS.into(), ABS_MAX);
        let ff_bits = bits(raw, EV_FF.into(), FF_MAX);
        let mut props = [0u8; 4];
        ioctl(raw, eviocgprop(props.len()), props.as_mut_ptr().cast());
        if !is_controller(&ev_bits, &key_bits, &abs_bits, &props) {
            return None;
        }
        let mut id = libc::input_id {
            bustype: 0,
            vendor: 0,
            product: 0,
            version: 0,
        };
        ioctl(raw, EVIOCGID, (&raw mut id).cast());
        let mut name = [0u8; 256];
        let name = if ioctl(raw, eviocgname(name.len() - 1), name.as_mut_ptr().cast()) {
            String::from_utf8_lossy(&name[..name.iter().position(|&byte| byte == 0).unwrap_or(0)])
                .into_owned()
        } else {
            String::new()
        };
        let layout = Layout::new(&key_bits, &abs_bits);
        let guid = mapping::guid(id.bustype, id.vendor, id.product, id.version, &name);
        let mapping =
            mapping::lookup([DATABASE], &guid).or_else(|| layout.kernel_gamepad_mapping(&name));
        let rumble = writable && test_bit(&ff_bits, FF_RUMBLE.into());
        let mut device = Device::new(
            path,
            fd,
            name,
            (id.vendor, id.product),
            rumble,
            layout,
            mapping,
        );
        for (abs, range) in device.abs_range.iter_mut().enumerate() {
            if test_bit(&abs_bits, abs) {
                let mut info = libc::input_absinfo {
                    value: 0,
                    minimum: 0,
                    maximum: 0,
                    fuzz: 0,
                    flat: 0,
                    resolution: 0,
                };
                if ioctl(raw, eviocgabs(abs), (&raw mut info).cast()) {
                    *range = (info.minimum, info.maximum);
                }
            }
        }
        device.resync();
        device.update_pad();
        Some(device)
    }

    /// A controller whose state `fd` reads, numbered by `layout` and mapped by `mapping`; its axes'
    /// ranges are still to be filled in.
    fn new(
        path: &str,
        fd: OwnedFd,
        name: String,
        (vendor, product): (u16, u16),
        rumble: bool,
        layout: Layout,
        mapping: Option<Mapping>,
    ) -> Device {
        let flags = if mapping.is_some() { FLAG_STANDARD } else { 0 }
            | if rumble { FLAG_RUMBLE } else { 0 };
        let (buttons, axes) = if mapping.is_some() {
            (STANDARD_BUTTONS, STANDARD_AXES)
        } else {
            (layout.keys.len(), layout.axes.len() + 2 * layout.hats.len())
        };
        let mut key_index = vec![None; KEY_MAX + 1];
        for (index, &key) in layout.keys.iter().enumerate() {
            key_index[usize::from(key)] = Some(index as u16);
        }
        let mut abs_index = vec![None; ABS_MAX + 1];
        for (index, &abs) in layout.axes.iter().enumerate() {
            abs_index[usize::from(abs)] = Some(index as u16);
        }
        Device {
            path: path.to_string(),
            pad: Pad::new(name, vendor, product, flags, buttons, axes),
            key_index,
            abs_index,
            abs_range: vec![(0, 0); ABS_MAX + 1],
            buttons: vec![false; layout.keys.len()],
            axes: vec![0.0; layout.axes.len()],
            hat_values: [[0; 2]; 4],
            hats: vec![0; layout.hats.len()],
            layout,
            mapping,
            effect: -1,
            presses: Presses::default(),
            fd,
        }
    }

    /// Reads the whole state again (at open, and after the kernel dropped events).
    fn resync(&mut self) {
        let raw = self.fd.as_raw_fd();
        let mut keys = vec![0u8; KEY_MAX / 8 + 1];
        if ioctl(raw, eviocgkey(keys.len()), keys.as_mut_ptr().cast()) {
            for (index, &key) in self.layout.keys.iter().enumerate() {
                self.buttons[index] = test_bit(&keys, key.into());
            }
        }
        for abs in 0..=ABS_MAX {
            let tracked = self.abs_index[abs].is_some() || (ABS_HAT0X..=ABS_HAT3Y).contains(&abs);
            if !tracked || self.abs_range[abs] == (0, 0) {
                continue;
            }
            let mut info = libc::input_absinfo {
                value: 0,
                minimum: 0,
                maximum: 0,
                fuzz: 0,
                flat: 0,
                resolution: 0,
            };
            if ioctl(raw, eviocgabs(abs), (&raw mut info).cast()) {
                self.set_abs(abs, info.value);
            }
        }
    }

    fn set_abs(&mut self, abs: usize, value: i32) {
        if (ABS_HAT0X..=ABS_HAT3Y).contains(&abs) {
            let hat = (abs - ABS_HAT0X) / 2;
            self.hat_values[hat][(abs - ABS_HAT0X) % 2] = value.signum();
            if let Some(index) = self
                .layout
                .hats
                .iter()
                .position(|&present| usize::from(present) == hat)
            {
                let [x, y] = self.hat_values[hat];
                self.hats[index] = u8::from(y < 0)
                    | u8::from(x > 0) << 1
                    | u8::from(y > 0) << 2
                    | u8::from(x < 0) << 3;
            }
            return;
        }
        if let Some(index) = self.abs_index.get(abs).copied().flatten() {
            let (min, max) = self.abs_range[abs];
            let span = f64::from(max) - f64::from(min);
            let value = if span > 0.0 {
                2.0 * (f64::from(value) - f64::from(min)) / span - 1.0
            } else {
                0.0
            };
            self.axes[usize::from(index)] = value.clamp(-1.0, 1.0) as f32;
        }
    }

    /// Takes what the node has to read; false once the controller is gone.
    fn read(&mut self) -> (bool, bool) {
        let size = std::mem::size_of::<libc::input_event>();
        let mut events: [libc::input_event; 64] = unsafe { std::mem::zeroed() };
        let mut changed = false;
        loop {
            // SAFETY: reads whole events into the array.
            let read = unsafe {
                libc::read(
                    self.fd.as_raw_fd(),
                    events.as_mut_ptr().cast(),
                    size * events.len(),
                )
            };
            if read < 0 {
                let error = std::io::Error::last_os_error();
                return match error.raw_os_error() {
                    Some(libc::EAGAIN) => (true, changed),
                    Some(libc::EINTR) => continue,
                    _ => (false, true),
                };
            }
            if read == 0 {
                return (false, true);
            }
            for event in &events[..read as usize / size] {
                match event.type_ {
                    EV_KEY => {
                        if let Some(index) = self
                            .key_index
                            .get(usize::from(event.code))
                            .copied()
                            .flatten()
                        {
                            self.buttons[usize::from(index)] = event.value != 0;
                            changed = true;
                        }
                    }
                    EV_ABS => {
                        self.set_abs(event.code.into(), event.value);
                        changed = true;
                    }
                    // Each report is a state of the controller; a press may last only one.
                    EV_SYN if event.code == SYN_REPORT => {
                        self.update_pad();
                        self.presses.note(&self.pad.buttons);
                    }
                    EV_SYN if event.code == SYN_DROPPED => {
                        self.resync();
                        self.update_pad();
                        changed = true;
                    }
                    _ => {}
                }
            }
        }
    }

    /// The pad as a poll shows it, with the presses since the last; true when one is released
    /// already (the next poll shows that).
    fn polled(&mut self) -> (Pad, bool) {
        let mut pad = self.pad.clone();
        let again = self.presses.show(&mut pad.buttons);
        (pad, again)
    }

    fn update_pad(&mut self) {
        let raw = Raw {
            buttons: &self.buttons,
            axes: &self.axes,
            hats: &self.hats,
        };
        match &self.mapping {
            Some(mapping) => {
                let (mut buttons, mut axes) = ([0.0; STANDARD_BUTTONS], [0.0; STANDARD_AXES]);
                mapping.apply(&raw, &mut buttons, &mut axes);
                self.pad.buttons.copy_from_slice(&buttons);
                self.pad.axes.copy_from_slice(&axes);
            }
            None => {
                for (value, &pressed) in self.pad.buttons.iter_mut().zip(&self.buttons) {
                    *value = if pressed { 1.0 } else { 0.0 };
                }
                let hats = self.hats.iter().flat_map(|&hat| {
                    let axis = |negative: u8, positive: u8| {
                        f32::from(u8::from(hat & positive != 0))
                            - f32::from(u8::from(hat & negative != 0))
                    };
                    [axis(8, 2), axis(1, 4)]
                });
                for (value, raw) in self
                    .pad
                    .axes
                    .iter_mut()
                    .zip(self.axes.iter().copied().chain(hats))
                {
                    *value = raw;
                }
            }
        }
    }

    fn rumble(&mut self, rumble: Rumble) -> Rumbled {
        if self.pad.flags & FLAG_RUMBLE == 0 {
            return Rumbled::Unsupported;
        }
        let raw = self.fd.as_raw_fd();
        let play = |effect: i16, value: i32| {
            let event = libc::input_event {
                time: libc::timeval {
                    tv_sec: 0,
                    tv_usec: 0,
                },
                type_: EV_FF,
                code: effect as u16,
                value,
            };
            // SAFETY: one whole event.
            unsafe {
                libc::write(
                    raw,
                    (&raw const event).cast(),
                    std::mem::size_of::<libc::input_event>(),
                ) >= 0
            }
        };
        if rumble.is_stop() {
            if self.effect >= 0 {
                play(self.effect, 0);
            }
            return Rumbled::Played;
        }
        // SAFETY: all-zero is a valid ff_effect.
        let mut effect: libc::ff_effect = unsafe { std::mem::zeroed() };
        effect.type_ = FF_RUMBLE;
        effect.id = self.effect;
        effect.replay.length = rumble.duration_ms.min(u16::MAX.into()) as u16;
        let magnitude = |value: f32| (value * 65535.0).round() as u16;
        // SAFETY: the union starts with ff_rumble_effect for FF_RUMBLE.
        let fields = unsafe { &mut *(&raw mut effect.u).cast::<libc::ff_rumble_effect>() };
        fields.strong_magnitude = magnitude(rumble.strong);
        fields.weak_magnitude = magnitude(rumble.weak);
        if !ioctl(raw, EVIOCSFF, (&raw mut effect).cast()) {
            // An effect id the device dropped: upload a new one.
            effect.id = -1;
            if !ioctl(raw, EVIOCSFF, (&raw mut effect).cast()) {
                return Rumbled::Unsupported;
            }
        }
        self.effect = effect.id;
        if play(self.effect, 1) {
            Rumbled::Played
        } else {
            Rumbled::Unsupported
        }
    }
}

/// A joystick or gamepad, not a mouse, touchpad, tablet or motion sensor: SDL's test.
pub fn is_controller(ev_bits: &[u8], key_bits: &[u8], abs_bits: &[u8], props: &[u8]) -> bool {
    if !test_bit(ev_bits, EV_KEY.into()) || test_bit(props, INPUT_PROP_ACCELEROMETER) {
        return false;
    }
    let joystick_keys = (BTN_JOYSTICK..BTN_DIGI).any(|key| test_bit(key_bits, key));
    let sticks =
        test_bit(ev_bits, EV_ABS.into()) && test_bit(abs_bits, ABS_X) && test_bit(abs_bits, ABS_Y);
    let pointer = test_bit(key_bits, BTN_TOUCH)
        || (BTN_LEFT..BTN_LEFT + 8).any(|key| test_bit(key_bits, key));
    joystick_keys || (sticks && !pointer)
}

struct Shared {
    devices: Vec<Device>,
}

pub struct Evdev {
    shared: Arc<Mutex<Shared>>,
    stop: Option<OwnedFd>,
    thread: Option<JoinHandle<()>>,
}

fn pipe() -> Result<(OwnedFd, OwnedFd), String> {
    let mut fds = [0; 2];
    // SAFETY: two descriptors written into `fds`, owned below.
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) } != 0 {
        return Err(format!("pipe: {}", std::io::Error::last_os_error()));
    }
    Ok(unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) })
}

const INPUT_DIRECTORY: &str = "/dev/input";

pub fn start() -> Result<Evdev, String> {
    let (stop_read, stop_write) = pipe()?;
    // SAFETY: a new descriptor, owned below.
    let inotify = unsafe { libc::inotify_init1(libc::IN_CLOEXEC | libc::IN_NONBLOCK) };
    if inotify < 0 {
        return Err(format!("inotify: {}", std::io::Error::last_os_error()));
    }
    let inotify = unsafe { OwnedFd::from_raw_fd(inotify) };
    let shared = Arc::new(Mutex::new(Shared {
        devices: Vec::new(),
    }));
    let thread_shared = shared.clone();
    let thread = std::thread::Builder::new()
        .name("tarve-gamepad".into())
        .spawn(move || reader(&thread_shared, &stop_read, &inotify))
        .map_err(|error| format!("could not start the reader thread: {error}"))?;
    Ok(Evdev {
        shared,
        stop: Some(stop_write),
        thread: Some(thread),
    })
}

/// Watches `/dev/input`, or `/dev` until it appears (a system with no input device yet).
fn watch_directory(inotify: RawFd) -> bool {
    let input = CString::new(INPUT_DIRECTORY).expect("no NUL");
    let mask = libc::IN_CREATE | libc::IN_DELETE | libc::IN_ATTRIB | libc::IN_MOVED_TO;
    // SAFETY: a NUL-terminated path.
    if unsafe { libc::inotify_add_watch(inotify, input.as_ptr(), mask) } >= 0 {
        return true;
    }
    let dev = CString::new("/dev").expect("no NUL");
    unsafe { libc::inotify_add_watch(inotify, dev.as_ptr(), libc::IN_CREATE) };
    false
}

fn scan(shared: &Mutex<Shared>) -> bool {
    let Ok(entries) = std::fs::read_dir(INPUT_DIRECTORY) else {
        return false;
    };
    let mut paths: Vec<String> = entries
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| name.starts_with("event"))
        .map(|name| format!("{INPUT_DIRECTORY}/{name}"))
        .collect();
    paths.sort_by_key(|path| {
        path[INPUT_DIRECTORY.len() + 6..]
            .parse::<u32>()
            .unwrap_or(u32::MAX)
    });
    let mut changed = false;
    for path in paths {
        changed |= add(shared, &path);
    }
    changed
}

fn add(shared: &Mutex<Shared>, path: &str) -> bool {
    if lock(shared)
        .devices
        .iter()
        .any(|device| device.path == path)
    {
        return false;
    }
    let Some(device) = Device::open(path) else {
        return false;
    };
    lock(shared).devices.push(device);
    true
}

fn lock(shared: &Mutex<Shared>) -> std::sync::MutexGuard<'_, Shared> {
    shared
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn reader(shared: &Mutex<Shared>, stop: &OwnedFd, inotify: &OwnedFd) {
    let mut watching_input = watch_directory(inotify.as_raw_fd());
    if watching_input && scan(shared) {
        crate::wake();
    }
    let mut buffer = [0u8; 4096];
    loop {
        let mut fds = vec![
            libc::pollfd {
                fd: stop.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: inotify.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        fds.extend(lock(shared).devices.iter().map(|device| libc::pollfd {
            fd: device.fd.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        }));
        // SAFETY: `fds` stays alive across the call; only this thread closes device descriptors.
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, -1) };
        if ready < 0 {
            if std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            return;
        }
        if fds[0].revents != 0 {
            return;
        }
        let mut changed = false;
        {
            let mut shared = lock(shared);
            for poll in fds[2..].iter().filter(|poll| poll.revents != 0) {
                let Some(index) = shared
                    .devices
                    .iter()
                    .position(|device| device.fd.as_raw_fd() == poll.fd)
                else {
                    continue;
                };
                let (alive, read) = shared.devices[index].read();
                changed |= read;
                if !alive {
                    shared.devices.remove(index);
                }
            }
        }
        if fds[1].revents != 0 {
            let mut names = Vec::new();
            loop {
                // SAFETY: reads inotify records into the buffer.
                let read = unsafe {
                    libc::read(
                        inotify.as_raw_fd(),
                        buffer.as_mut_ptr().cast(),
                        buffer.len(),
                    )
                };
                if read <= 0 {
                    break;
                }
                let mut at = 0;
                while at + std::mem::size_of::<libc::inotify_event>() <= read as usize {
                    // SAFETY: a whole record at `at`, as the kernel wrote it.
                    let event = unsafe {
                        std::ptr::read_unaligned(
                            buffer.as_ptr().add(at).cast::<libc::inotify_event>(),
                        )
                    };
                    let start = at + std::mem::size_of::<libc::inotify_event>();
                    let name = &buffer[start..start + event.len as usize];
                    let name = String::from_utf8_lossy(
                        &name[..name
                            .iter()
                            .position(|&byte| byte == 0)
                            .unwrap_or(name.len())],
                    )
                    .into_owned();
                    names.push((event.mask, name));
                    at = start + event.len as usize;
                }
            }
            for (mask, name) in names {
                if !watching_input {
                    if name == "input" {
                        watching_input = watch_directory(inotify.as_raw_fd());
                        changed |= scan(shared);
                    }
                    continue;
                }
                if !name.starts_with("event") {
                    continue;
                }
                let path = format!("{INPUT_DIRECTORY}/{name}");
                if mask & libc::IN_DELETE != 0 {
                    let mut shared = lock(shared);
                    let before = shared.devices.len();
                    shared.devices.retain(|device| device.path != path);
                    changed |= shared.devices.len() != before;
                } else {
                    changed |= add(shared, &path);
                }
            }
        }
        if changed {
            crate::wake();
        }
    }
}

impl Drop for Evdev {
    fn drop(&mut self) {
        // Closing the write end wakes the reader, which returns.
        self.stop.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Backend for Evdev {
    fn kind(&self) -> u32 {
        BACKEND_EVDEV
    }

    fn poll(&mut self, pads: &mut Vec<Pad>) -> bool {
        let mut shared = lock(&self.shared);
        pads.clear();
        let mut again = false;
        for device in &mut shared.devices {
            let (pad, released) = device.polled();
            again |= released;
            pads.push(pad);
        }
        again
    }

    fn rumble(&mut self, _pads: &[Pad], id: u32, rumble: Rumble) -> Rumbled {
        let mut shared = lock(&self.shared);
        match shared.devices.iter_mut().find(|device| device.pad.id == id) {
            Some(device) => device.rumble(rumble),
            None => Rumbled::NoPad,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(bits: &mut [u8], bit: usize) {
        bits[bit / 8] |= 1 << (bit % 8);
    }

    #[test]
    fn numbers_keys_from_the_joystick_range_then_below_and_leaves_hats_apart() {
        let mut keys = vec![0u8; KEY_MAX / 8 + 1];
        let mut abs = vec![0u8; ABS_MAX / 8 + 1];
        for key in [0x100, BTN_SOUTH, BTN_EAST, BTN_DPAD_UP] {
            set(&mut keys, key);
        }
        for axis in [ABS_X, ABS_Y, ABS_HAT0X, ABS_HAT0X + 1, ABS_RX] {
            set(&mut abs, axis);
        }
        let layout = Layout::new(&keys, &abs);
        assert_eq!(
            layout.keys,
            vec![BTN_SOUTH as u16, BTN_EAST as u16, BTN_DPAD_UP as u16, 0x100]
        );
        assert_eq!(layout.axes, vec![ABS_X as u16, ABS_Y as u16, ABS_RX as u16]);
        assert_eq!(layout.hats, vec![0]);
    }

    #[test]
    fn guesses_the_standard_layout_from_kernel_gamepad_codes() {
        let mut keys = vec![0u8; KEY_MAX / 8 + 1];
        let mut abs = vec![0u8; ABS_MAX / 8 + 1];
        for key in [
            BTN_SOUTH, BTN_EAST, BTN_X, BTN_Y, BTN_TL, BTN_TR, BTN_SELECT, BTN_START, BTN_MODE,
            BTN_THUMBL, BTN_THUMBR,
        ] {
            set(&mut keys, key);
        }
        for axis in [
            ABS_X,
            ABS_Y,
            ABS_Z,
            ABS_RX,
            ABS_RY,
            ABS_RZ,
            ABS_HAT0X,
            ABS_HAT0X + 1,
        ] {
            set(&mut abs, axis);
        }
        let layout = Layout::new(&keys, &abs);
        let mapping = layout.kernel_gamepad_mapping("pad").unwrap();
        let mut buttons_raw = vec![false; layout.keys.len()];
        buttons_raw[1] = true; // BTN_EAST
        let raw = Raw {
            buttons: &buttons_raw,
            axes: &[0.0, -1.0, 1.0, 0.5, 0.0, -1.0],
            hats: &[8],
        };
        let (mut buttons, mut axes) = ([0.0; STANDARD_BUTTONS], [0.0; STANDARD_AXES]);
        mapping.apply(&raw, &mut buttons, &mut axes);
        assert_eq!(buttons[button::B], 1.0);
        assert_eq!(buttons[button::A], 0.0);
        assert_eq!(buttons[button::LEFT_TRIGGER], 1.0);
        assert_eq!(buttons[button::RIGHT_TRIGGER], 0.0);
        assert_eq!(buttons[button::DPAD_LEFT], 1.0);
        assert_eq!(axes, [0.0, -1.0, 0.5, 0.0]);
    }

    #[test]
    fn tells_controllers_from_mice_touchpads_and_motion_sensors() {
        let ev = |types: &[u16]| {
            let mut bits = vec![0u8; 4];
            types.iter().for_each(|&kind| set(&mut bits, kind.into()));
            bits
        };
        let keys = |codes: &[usize]| {
            let mut bits = vec![0u8; KEY_MAX / 8 + 1];
            codes.iter().for_each(|&code| set(&mut bits, code));
            bits
        };
        let mut sticks = vec![0u8; ABS_MAX / 8 + 1];
        set(&mut sticks, ABS_X);
        set(&mut sticks, ABS_Y);
        let none = [0u8; 4];
        assert!(is_controller(
            &ev(&[EV_KEY, EV_ABS]),
            &keys(&[BTN_SOUTH]),
            &sticks,
            &none
        ));
        assert!(is_controller(
            &ev(&[EV_KEY, EV_ABS]),
            &keys(&[0x120]),
            &sticks,
            &none
        ));
        assert!(
            !is_controller(&ev(&[EV_KEY, EV_ABS]), &keys(&[BTN_TOUCH]), &sticks, &none),
            "touchpad"
        );
        assert!(
            !is_controller(&ev(&[EV_KEY, EV_ABS]), &keys(&[BTN_LEFT]), &sticks, &none),
            "mouse"
        );
        let mut accelerometer = [0u8; 4];
        set(&mut accelerometer, INPUT_PROP_ACCELEROMETER);
        assert!(!is_controller(
            &ev(&[EV_KEY, EV_ABS]),
            &keys(&[BTN_SOUTH]),
            &sticks,
            &accelerometer
        ));
        assert!(
            !is_controller(&ev(&[EV_KEY]), &keys(&[0x1e]), &[0u8; 8], &none),
            "keyboard"
        );
    }

    #[test]
    fn a_press_released_before_the_poll_shows_in_it_and_its_release_in_the_next() {
        let mut keys = vec![0u8; KEY_MAX / 8 + 1];
        for key in [BTN_SOUTH, BTN_EAST] {
            set(&mut keys, key);
        }
        let layout = Layout::new(&keys, &[0u8; ABS_MAX / 8 + 1]);
        let mapping = layout.kernel_gamepad_mapping("pad");
        // A pipe stands in for the controller's node: the reader reads its events the same way.
        let (node, kernel) = pipe().unwrap();
        let mut device = Device::new("pipe", node, "pad".into(), (0, 0), false, layout, mapping);
        let event = |type_: u16, code: usize, value: i32| libc::input_event {
            time: libc::timeval {
                tv_sec: 0,
                tv_usec: 0,
            },
            type_,
            code: code as u16,
            value,
        };
        let events = [
            event(EV_KEY, BTN_SOUTH, 1),
            event(EV_SYN, 0, 0),
            event(EV_KEY, BTN_SOUTH, 0),
            event(EV_SYN, 0, 0),
        ];
        let size = std::mem::size_of_val(&events);
        // SAFETY: the whole array.
        assert_eq!(
            unsafe { libc::write(kernel.as_raw_fd(), events.as_ptr().cast(), size) },
            size as isize
        );
        assert_eq!(device.read(), (true, true));
        let (pad, again) = device.polled();
        assert_eq!(
            (pad.buttons[button::A], again),
            (1.0, true),
            "the press shows, and the next frame polls again"
        );
        let (pad, again) = device.polled();
        assert_eq!(
            (pad.buttons[button::A], again),
            (0.0, false),
            "then its release"
        );
    }
}
