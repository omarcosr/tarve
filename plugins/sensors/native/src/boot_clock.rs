//! Android and Linux: time since boot (CLOCK_BOOTTIME, Android's sensor event clock) placed on
//! the wall clock once per process. Unlike CLOCK_MONOTONIC (`Instant`) it keeps counting while
//! the system is suspended, so readings after a suspend stay on the wall clock; and a change of
//! the system clock does not move them.

use std::sync::OnceLock;

/// CLOCK_BOOTTIME now, in nanoseconds.
pub fn boot_ns() -> i64 {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: a valid timespec to fill.
    unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut now) };
    now.tv_sec * 1_000_000_000 + now.tv_nsec
}

/// A boot time and the wall clock, read together.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Anchor {
    pub boot_ns: i64,
    pub epoch_ms: f64,
}

impl Anchor {
    /// The process's anchor, read once: every kind and every start places its readings the same
    /// way.
    pub fn process() -> Anchor {
        static ANCHOR: OnceLock<Anchor> = OnceLock::new();
        *ANCHOR.get_or_init(|| {
            let boot_ns = boot_ns();
            let epoch = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default();
            Anchor {
                boot_ns,
                epoch_ms: epoch.as_secs_f64() * 1000.0,
            }
        })
    }

    /// A boot time (ns) in milliseconds since the Unix epoch.
    pub fn epoch_ms(&self, boot_ns: i64) -> f64 {
        self.epoch_ms - (self.boot_ns - boot_ns) as f64 / 1e6
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_start_in_the_process_shares_one_anchor_on_the_wall_clock() {
        let first = std::thread::spawn(Anchor::process).join().unwrap();
        assert_eq!(Anchor::process(), first);
        let wall = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs_f64()
            * 1000.0;
        let now = first.epoch_ms(boot_ns());
        assert!(
            (wall - now).abs() < 1000.0,
            "boot time now placed at {now} ms, the wall clock reads {wall} ms"
        );
    }
}
