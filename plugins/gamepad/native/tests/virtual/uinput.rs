//! uinput: a kernel input device as an Xbox 360 pad on USB (xpad's buttons and axes, so SDL's
//! database maps it), with force feedback whose uploads a thread answers.

use super::{Motors, PRODUCT, State, VENDOR};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

const fn ioc(dir: u32, nr: u32, size: usize) -> u32 {
    (dir << 30) | ((size as u32) << 16) | ((b'U' as u32) << 8) | nr
}
const WRITE: u32 = 1;
const READ: u32 = 2;

#[repr(C)]
struct Setup {
    id: libc::input_id,
    name: [u8; 80],
    ff_effects_max: u32,
}

#[repr(C)]
struct AbsSetup {
    code: u16,
    info: libc::input_absinfo,
}

#[repr(C)]
struct FfUpload {
    request_id: u32,
    retval: i32,
    effect: libc::ff_effect,
    old: libc::ff_effect,
}

#[repr(C)]
struct FfErase {
    request_id: u32,
    retval: i32,
    effect_id: u32,
}

const UI_SET_EVBIT: u32 = ioc(WRITE, 100, 4);
const UI_SET_KEYBIT: u32 = ioc(WRITE, 101, 4);
const UI_SET_ABSBIT: u32 = ioc(WRITE, 103, 4);
const UI_SET_FFBIT: u32 = ioc(WRITE, 107, 4);
const UI_DEV_CREATE: u32 = ioc(0, 1, 0);
const UI_DEV_DESTROY: u32 = ioc(0, 2, 0);
const UI_DEV_SETUP: u32 = ioc(WRITE, 3, std::mem::size_of::<Setup>());
const UI_ABS_SETUP: u32 = ioc(WRITE, 4, std::mem::size_of::<AbsSetup>());
const UI_BEGIN_FF_UPLOAD: u32 = ioc(READ | WRITE, 200, std::mem::size_of::<FfUpload>());
const UI_END_FF_UPLOAD: u32 = ioc(WRITE, 201, std::mem::size_of::<FfUpload>());
const UI_BEGIN_FF_ERASE: u32 = ioc(READ | WRITE, 202, std::mem::size_of::<FfErase>());
const UI_END_FF_ERASE: u32 = ioc(WRITE, 203, std::mem::size_of::<FfErase>());

const EV_SYN: u16 = 0;
const EV_KEY: u16 = 1;
const EV_ABS: u16 = 3;
const EV_FF: u16 = 0x15;
const EV_UINPUT: u16 = 0x0101;
const UI_FF_UPLOAD: u16 = 1;
const UI_FF_ERASE: u16 = 2;
const FF_RUMBLE: u16 = 0x50;

/// xpad's keys, by XInput bit.
const KEYS: [(u16, u16); 15] = [
    (0x1000, 0x130), // A: BTN_SOUTH
    (0x2000, 0x131), // B: BTN_EAST
    (0x4000, 0x133), // X: BTN_NORTH
    (0x8000, 0x134), // Y: BTN_WEST
    (0x0100, 0x136), // LB: BTN_TL
    (0x0200, 0x137), // RB: BTN_TR
    (0x0020, 0x13a), // Back: BTN_SELECT
    (0x0010, 0x13b), // Start: BTN_START
    (0x0400, 0x13c), // Guide: BTN_MODE
    (0x0040, 0x13d), // LS: BTN_THUMBL
    (0x0080, 0x13e), // RS: BTN_THUMBR
    (0, 0),
    (0, 0),
    (0, 0),
    (0, 0),
];

pub struct VirtualPad {
    fd: std::sync::Arc<OwnedFd>,
    /// Closing it ends the responder.
    stop: Option<OwnedFd>,
    responder: Option<std::thread::JoinHandle<()>>,
}

fn ioctl(fd: i32, request: u32, argument: usize) -> Result<(), String> {
    // SAFETY: each request takes what `argument` is (a value or a pointer to its struct).
    if unsafe { libc::ioctl(fd, request as _, argument) } < 0 {
        return Err(format!(
            "ioctl {request:#x}: {}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(())
}

fn write_event(fd: i32, kind: u16, code: u16, value: i32) -> Result<(), String> {
    let event = libc::input_event {
        time: libc::timeval {
            tv_sec: 0,
            tv_usec: 0,
        },
        type_: kind,
        code,
        value,
    };
    let size = std::mem::size_of::<libc::input_event>();
    // SAFETY: one whole event.
    if unsafe { libc::write(fd, (&raw const event).cast(), size) } != size as isize {
        return Err(format!(
            "write an input event: {}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(())
}

impl VirtualPad {
    /// `on_rumble` hears each rumble the controller plays, on a thread of its own.
    pub fn plug(on_rumble: impl Fn(Motors) + Send + 'static) -> Result<VirtualPad, String> {
        // SAFETY: a path literal; the descriptor is owned below.
        let fd = unsafe { libc::open(c"/dev/uinput".as_ptr(), libc::O_RDWR | libc::O_CLOEXEC) };
        if fd < 0 {
            return Err(format!(
                "/dev/uinput: {} (run as root, with the uinput module loaded)",
                std::io::Error::last_os_error()
            ));
        }
        let owned = unsafe { OwnedFd::from_raw_fd(fd) };
        for kind in [EV_KEY, EV_ABS, EV_FF] {
            ioctl(fd, UI_SET_EVBIT, kind.into())?;
        }
        for (_, key) in KEYS.iter().filter(|(bit, _)| *bit != 0) {
            ioctl(fd, UI_SET_KEYBIT, (*key).into())?;
        }
        ioctl(fd, UI_SET_FFBIT, FF_RUMBLE.into())?;
        let axes: [(u16, i32, i32); 8] = [
            (0, -32768, 32767),
            (1, -32768, 32767),
            (2, 0, 255),
            (3, -32768, 32767),
            (4, -32768, 32767),
            (5, 0, 255),
            (0x10, -1, 1),
            (0x11, -1, 1),
        ];
        for (code, minimum, maximum) in axes {
            ioctl(fd, UI_SET_ABSBIT, code.into())?;
            let setup = AbsSetup {
                code,
                info: libc::input_absinfo {
                    value: 0,
                    minimum,
                    maximum,
                    fuzz: 0,
                    flat: 0,
                    resolution: 0,
                },
            };
            ioctl(fd, UI_ABS_SETUP, (&raw const setup) as usize)?;
        }
        let mut name = [0u8; 80];
        name[..17].copy_from_slice(b"Tarve Virtual Pad");
        let setup = Setup {
            id: libc::input_id {
                bustype: 3,
                vendor: VENDOR,
                product: PRODUCT,
                version: 0x0114,
            },
            name,
            ff_effects_max: 4,
        };
        ioctl(fd, UI_DEV_SETUP, (&raw const setup) as usize)?;
        ioctl(fd, UI_DEV_CREATE, 0)?;
        let fd = std::sync::Arc::new(owned);
        let reader = fd.clone();
        let mut pipe = [0; 2];
        // SAFETY: two descriptors written into `pipe`, owned below.
        if unsafe { libc::pipe2(pipe.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
            return Err(format!("pipe: {}", std::io::Error::last_os_error()));
        }
        let (stopped, stop) =
            unsafe { (OwnedFd::from_raw_fd(pipe[0]), OwnedFd::from_raw_fd(pipe[1])) };
        let responder = std::thread::spawn(move || respond(&reader, &stopped, &on_rumble));
        Ok(VirtualPad {
            fd,
            stop: Some(stop),
            responder: Some(responder),
        })
    }

    pub fn set(&self, state: State) -> Result<(), String> {
        let fd = self.fd.as_raw_fd();
        for (bit, key) in KEYS.iter().filter(|(bit, _)| *bit != 0) {
            write_event(fd, EV_KEY, *key, i32::from(state.buttons & bit != 0))?;
        }
        let dpad = |negative: u16, positive: u16| {
            i32::from(state.buttons & positive != 0) - i32::from(state.buttons & negative != 0)
        };
        write_event(fd, EV_ABS, 0x10, dpad(0x0004, 0x0008))?;
        write_event(fd, EV_ABS, 0x11, dpad(0x0001, 0x0002))?;
        // evdev's Y axes grow downwards.
        write_event(fd, EV_ABS, 0, state.left.0.into())?;
        write_event(fd, EV_ABS, 1, -i32::from(state.left.1).max(-32767))?;
        write_event(fd, EV_ABS, 3, state.right.0.into())?;
        write_event(fd, EV_ABS, 4, -i32::from(state.right.1).max(-32767))?;
        write_event(fd, EV_ABS, 2, state.left_trigger.into())?;
        write_event(fd, EV_ABS, 5, state.right_trigger.into())?;
        write_event(fd, EV_SYN, 0, 0)
    }

    pub fn unplug(mut self) {
        let _ = ioctl(self.fd.as_raw_fd(), UI_DEV_DESTROY, 0);
        self.stop.take();
        if let Some(responder) = self.responder.take() {
            let _ = responder.join();
        }
    }
}

/// Answers the force-feedback uploads and erases (the ioctl or close that asks waits for that)
/// and reports the motors as each effect plays and stops, until `stopped` hangs up.
fn respond(fd: &OwnedFd, stopped: &OwnedFd, on_rumble: &dyn Fn(Motors)) {
    let raw = fd.as_raw_fd();
    let mut effects: Vec<(i16, Motors)> = Vec::new();
    loop {
        let mut polls = [
            libc::pollfd {
                fd: raw,
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: stopped.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        // SAFETY: two live pollfds.
        if unsafe { libc::poll(polls.as_mut_ptr(), 2, -1) } < 0 {
            return;
        }
        if polls[1].revents != 0
            || polls[0].revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0
        {
            return;
        }
        let mut event: libc::input_event = unsafe { std::mem::zeroed() };
        // SAFETY: reads one event.
        let read = unsafe {
            libc::read(
                raw,
                (&raw mut event).cast(),
                std::mem::size_of::<libc::input_event>(),
            )
        };
        if read <= 0 {
            return;
        }
        match (event.type_, event.code) {
            (EV_UINPUT, UI_FF_UPLOAD) => {
                // SAFETY: zeroed is a valid upload; the kernel fills it.
                let mut upload: FfUpload = unsafe { std::mem::zeroed() };
                upload.request_id = event.value as u32;
                if ioctl(raw, UI_BEGIN_FF_UPLOAD, (&raw mut upload) as usize).is_err() {
                    continue;
                }
                // SAFETY: FF_RUMBLE's union member.
                let rumble =
                    unsafe { &*(&raw const upload.effect.u).cast::<libc::ff_rumble_effect>() };
                let strength = |value: u16| f32::from(value) / 65535.0;
                let played = Motors {
                    strong: strength(rumble.strong_magnitude),
                    weak: strength(rumble.weak_magnitude),
                };
                effects.retain(|(id, _)| *id != upload.effect.id);
                effects.push((upload.effect.id, played));
                upload.retval = 0;
                let _ = ioctl(raw, UI_END_FF_UPLOAD, (&raw const upload) as usize);
            }
            (EV_UINPUT, UI_FF_ERASE) => {
                let mut erase = FfErase {
                    request_id: event.value as u32,
                    retval: 0,
                    effect_id: 0,
                };
                if ioctl(raw, UI_BEGIN_FF_ERASE, (&raw mut erase) as usize).is_err() {
                    continue;
                }
                effects.retain(|(id, _)| *id as u32 != erase.effect_id);
                erase.retval = 0;
                let _ = ioctl(raw, UI_END_FF_ERASE, (&raw const erase) as usize);
            }
            (EV_FF, code) if event.value > 0 => {
                if let Some((_, played)) = effects.iter().find(|(id, _)| *id as u16 == code) {
                    on_rumble(*played);
                }
            }
            (EV_FF, _) => on_rumble(Motors {
                strong: 0.0,
                weak: 0.0,
            }),
            _ => {}
        }
    }
}
