//! A virtual Xbox 360 controller driven from stdin, for plugins/gamepad/smoke/smoke.ts: ViGEmBus
//! on Windows, /dev/uinput on Linux (neither is installed here).
//! In: `set <XInput button bits> <left stick x> <left stick y>` (decimal; the stick -32768 to
//! 32767, up positive), `front <HWND>` (Windows: brings the app's window to the foreground, where
//! Windows.Gaming.Input serves input), `foreground` (Windows: which window is there),
//! `unplug` (or the end of stdin). Out: `plugged`, `set`, `front`, `foreground <HWND>`,
//! `rumble <strong> <weak>` for each rumble the controller plays, `unplugged`. Exits 2 when a
//! command fails.

#[path = "../tests/virtual/mod.rs"]
mod virtual_pad_support;

use std::io::{BufRead, Write};
use virtual_pad_support::{State, VirtualPad};

fn say(line: &str) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
}

fn fail(message: &str) -> ! {
    eprintln!("virtual_pad: {message}");
    std::process::exit(2);
}

fn main() {
    let pad = VirtualPad::plug(|motors| {
        if motors.strong > 0.0 || motors.weak > 0.0 {
            say(&format!("rumble {:.2} {:.2}", motors.strong, motors.weak));
        }
    })
    .unwrap_or_else(|error| fail(&error));
    say("plugged");
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        match line.split_whitespace().collect::<Vec<_>>().as_slice() {
            ["set", buttons, x, y] => {
                let (Ok(buttons), Ok(x), Ok(y)) = (buttons.parse(), x.parse(), y.parse()) else {
                    fail(&format!("bad command: {line}"))
                };
                pad.set(State {
                    buttons,
                    left: (x, y),
                    ..State::default()
                })
                .unwrap_or_else(|error| fail(&error));
                say("set");
            }
            #[cfg(windows)]
            ["front", window] => {
                let Ok(window) = window.parse() else {
                    fail(&format!("bad command: {line}"))
                };
                virtual_pad_support::foreground::bring_to_front(window)
                    .unwrap_or_else(|error| fail(&error));
                say("front");
            }
            #[cfg(windows)]
            ["foreground"] => say(&format!(
                "foreground {}",
                virtual_pad_support::foreground::foreground_window()
            )),
            ["unplug"] => break,
            _ => fail(&format!("unknown command: {line}")),
        }
    }
    pad.unplug();
    say("unplugged");
}
