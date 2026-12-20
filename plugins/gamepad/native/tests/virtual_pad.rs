//! End to end through the C ABI, with a virtual Xbox 360 controller: ViGEmBus on Windows,
//! uinput on Linux (as root). It plugs in, presses A and tilts the left stick, takes a
//! rumble, has a long rumble stopped by unwatching, and unplugs, and the library must report each. Needs the virtual device, so it runs
//! on request: `cargo test --test virtual_pad -- --ignored`.

#[path = "virtual/mod.rs"]
mod virtual_pad_support;

use std::sync::{Condvar, Mutex, mpsc};
use std::time::{Duration, Instant};
use tarve_plugin_gamepad::*;
use virtual_pad_support::{A, Motors, PRODUCT, State, VENDOR, VirtualPad};

static WAKES: (Mutex<u32>, Condvar) = (Mutex::new(0), Condvar::new());

/// Stands in for `tarve_plugin_emit`: counts the library's `gamepad.wake` events.
unsafe extern "C" fn emit(channel: *const std::ffi::c_char, _data: *const u8, _len: usize) -> i32 {
    assert_eq!(
        unsafe { std::ffi::CStr::from_ptr(channel) },
        c"gamepad.wake"
    );
    *WAKES.0.lock().unwrap() += 1;
    WAKES.1.notify_all();
    0
}

const LIMIT: Duration = Duration::from_secs(15);

/// A polled pad: (id, vendor, product, flags, buttons, axes).
type Polled = (u32, u16, u16, u8, Vec<f32>, Vec<f32>);
type Pads = Vec<Polled>;

fn poll() -> (u8, Pads) {
    let mut out = vec![0u8; 4096];
    let size = unsafe { gamepad_poll(out.as_mut_ptr(), out.len() as u32) } as usize;
    assert!(
        size >= 8 && size <= out.len(),
        "poll record of {size} bytes"
    );
    let u32_at = |at: usize| u32::from_le_bytes(out[at..at + 4].try_into().unwrap());
    let u16_at = |at: usize| u16::from_le_bytes(out[at..at + 2].try_into().unwrap());
    let f32_at = |at: usize| f32::from_le_bytes(out[at..at + 4].try_into().unwrap());
    let mut pads = Vec::new();
    let mut at = 8;
    for _ in 0..u32_at(4) {
        let (buttons, axes) = (usize::from(u16_at(at + 8)), usize::from(u16_at(at + 10)));
        let values: Vec<f32> = (0..buttons + axes)
            .map(|index| f32_at(at + 16 + 4 * index))
            .collect();
        pads.push((
            u32_at(at),
            u16_at(at + 4),
            u16_at(at + 6),
            out[at + 12],
            values[..buttons].to_vec(),
            values[buttons..].to_vec(),
        ));
        at += 16 + 4 * (buttons + axes);
    }
    (out[1], pads)
}

/// Polls when the library wakes (Linux) or, where it says input has no notification
/// (`POLL_EVERY_FRAME`: Windows), again and again, until `done` holds; fails after `LIMIT`.
fn wait_until(what: &str, done: impl Fn(&Pads) -> bool) -> Pads {
    let deadline = Instant::now() + LIMIT;
    let mut seen = *WAKES.0.lock().unwrap();
    loop {
        let (flags, pads) = poll();
        if done(&pads) {
            return pads;
        }
        assert!(
            Instant::now() < deadline,
            "{what}: not within {LIMIT:?}; last poll {pads:?}"
        );
        if flags & POLL_EVERY_FRAME != 0 {
            std::thread::yield_now();
            continue;
        }
        let guard = WAKES.0.lock().unwrap();
        let (guard, _) = WAKES
            .1
            .wait_timeout_while(
                guard,
                deadline.saturating_duration_since(Instant::now()),
                |wakes| *wakes == seen,
            )
            .unwrap();
        seen = *guard;
    }
}

/// The motors as the host sets them, until they are as `wanted`; fails after `LIMIT`.
fn motors_until(rumbles: &mpsc::Receiver<Motors>, what: &str, wanted: impl Fn(&Motors) -> bool) {
    let deadline = Instant::now() + LIMIT;
    loop {
        let motors = rumbles
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap_or_else(|_| panic!("{what}: not within {LIMIT:?}"));
        if wanted(&motors) {
            return;
        }
    }
}

fn ours(pads: &Pads) -> Option<&Polled> {
    pads.iter().find(|pad| pad.1 == VENDOR && pad.2 == PRODUCT)
}

#[test]
#[ignore = "plugs a virtual controller: ViGEmBus (Windows) or /dev/uinput as root (Linux)"]
fn a_virtual_pad_connects_reports_input_rumbles_and_disconnects() {
    #[cfg(windows)]
    let _window = {
        use virtual_pad_support::foreground::{Window, bring_to_front};
        let window = Window::open().expect("a window");
        bring_to_front(window.handle).expect("the test's window in front");
        window
    };
    let backend = gamepad_watch(emit as *const () as usize);
    assert!(backend != 0, "no backend");
    let (played, rumbles) = mpsc::channel();
    let pad = VirtualPad::plug(move |motors| {
        let _ = played.send(motors);
    })
    .expect("plug the virtual pad");

    let pads = wait_until("the pad connects", |pads| ours(pads).is_some());
    let (id, _, _, flags, buttons, axes) = ours(&pads).unwrap().clone();
    assert_eq!(
        flags & pad::FLAG_STANDARD,
        pad::FLAG_STANDARD,
        "the standard layout"
    );
    assert_eq!(
        (buttons.len(), axes.len()),
        (pad::STANDARD_BUTTONS, pad::STANDARD_AXES)
    );
    let mut name = [0u8; 256];
    let length = unsafe { gamepad_name(id, name.as_mut_ptr(), name.len() as u32) };
    assert!(length > 0, "a name");
    println!(
        "backend {backend}, pad {id}: {}",
        String::from_utf8_lossy(&name[..length as usize])
    );

    pad.set(State {
        buttons: A,
        left: (i16::MAX, 0),
        right_trigger: 255,
        ..State::default()
    })
    .expect("send input");
    let pads = wait_until(
        "A, the left stick and the right trigger reach the poll",
        |pads| {
            ours(pads).is_some_and(|pad| {
                pad.4[pad::button::A] == 1.0
                    && pad.5[0] > 0.99
                    && pad.4[pad::button::RIGHT_TRIGGER] > 0.99
            })
        },
    );
    let (_, _, _, _, buttons, axes) = ours(&pads).unwrap();
    assert_eq!(buttons[pad::button::B], 0.0);
    assert!(axes[1].abs() < 0.01, "left y at rest: {}", axes[1]);
    pad.set(State::default()).expect("send the release");
    wait_until("the release reaches the poll", |pads| {
        ours(pads).is_some_and(|pad| pad.4[pad::button::A] == 0.0)
    });

    assert_eq!(
        gamepad_rumble(id, 1.0, 0.5, 0.0, 0.0, 300),
        0,
        "rumble starts"
    );
    motors_until(&rumbles, "the controller got the rumble", |motors| {
        (motors.strong - 1.0).abs() < 0.01 && (motors.weak - 0.5).abs() < 0.02
    });
    assert_eq!(
        gamepad_rumble(u32::MAX, 1.0, 1.0, 0.0, 0.0, 100),
        2,
        "no such pad"
    );

    assert_eq!(
        gamepad_rumble(id, 1.0, 1.0, 0.0, 0.0, 60_000),
        0,
        "a long rumble starts"
    );
    motors_until(&rumbles, "the controller got the long rumble", |motors| {
        motors.strong > 0.99 && motors.weak > 0.99
    });
    gamepad_unwatch();
    motors_until(&rumbles, "unwatching stops the motors at once", |motors| {
        motors.strong == 0.0 && motors.weak == 0.0
    });
    assert!(
        gamepad_watch(emit as *const () as usize) != 0,
        "watching again"
    );
    wait_until("the pad is listed again", |pads| ours(pads).is_some());

    pad.unplug();
    wait_until("the pad disconnects", |pads| ours(pads).is_none());
    gamepad_unwatch();
    assert_eq!(
        unsafe { gamepad_poll(std::ptr::null_mut(), 0) },
        0,
        "nothing after unwatch"
    );
}
