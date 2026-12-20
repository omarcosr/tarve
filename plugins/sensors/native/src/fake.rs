//! The fake sensors, selected with `TARVE_SENSORS=fake` in the app's environment (read once,
//! at the first call): the platform's sensors are replaced, everything else (subscriptions,
//! batching, events to JavaScript) is the real path, so tests and CI drive it on every runtime
//! and on machines without sensors. Every reading is deterministic:
//!
//! - Continuous kinds report every `PERIOD_MS` with times `EPOCH + n * PERIOD_MS`:
//!   accelerometer `[n, 2n, 9.75]`, gyroscope `[n/4, 0.5, 1]`, magnetometer `[20, n, 40]`,
//!   orientation a turn of `n` degrees about the vertical axis (`[0, 0, sin(n°/2), cos(n°/2)]`).
//! - On-change kinds report `SEQUENCES` once, `PERIOD_MS` apart, then nothing.
//! - `compass` is unavailable; `stepCounter` needs the `ACTIVITY_RECOGNITION` permission.

use crate::hub::{Backend, Rate, Reading, Sink, Stream};
use crate::kind::{ALL, Info, Kind, screen};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

pub const VARIABLE: &str = "TARVE_SENSORS";
pub const EPOCH: f64 = 1_700_000_000_000.0;
pub const PERIOD_MS: u64 = 10;
const NO_COMPASS: &str = "fake: no compass";

pub struct Fake;

/// The `n`th reading of a continuous kind.
pub fn continuous(kind: Kind, n: u64) -> [f64; 4] {
    let n = n as f64;
    match kind {
        Kind::Accelerometer => [n, 2.0 * n, 9.75, 0.0],
        Kind::Gyroscope => [n / 4.0, 0.5, 1.0, 0.0],
        Kind::Magnetometer => [20.0, n, 40.0, 0.0],
        _ => {
            let half = n.to_radians() / 2.0;
            [0.0, 0.0, half.sin(), half.cos()]
        }
    }
}

/// What an on-change kind reports, in order.
pub fn sequence(kind: Kind) -> &'static [[f64; 4]] {
    match kind {
        Kind::Light => &[
            [10.0, 0.0, 0.0, 0.0],
            [20.0, 0.0, 0.0, 0.0],
            [30.0, 0.0, 0.0, 0.0],
        ],
        Kind::Proximity => &[[0.0, 1.0, 0.0, 0.0], [5.0, 0.0, 0.0, 0.0]],
        Kind::StepCounter => &[
            [100.0, 0.0, 0.0, 0.0],
            [101.0, 0.0, 0.0, 0.0],
            [102.0, 0.0, 0.0, 0.0],
        ],
        Kind::ScreenOrientation => &[
            [screen::NORMAL, 0.0, 0.0, 0.0],
            [screen::LEFT_UP, 0.0, 0.0, 0.0],
            [screen::FACE_UP, 0.0, 0.0, 0.0],
        ],
        _ => &[],
    }
}

impl Backend for Fake {
    fn availability(&self) -> Vec<(Kind, Info)> {
        ALL.iter()
            .map(|&kind| {
                let info = match kind {
                    Kind::Compass => Info::unavailable(NO_COMPASS),
                    _ => Info {
                        name: Some(format!("Fake {}", kind.name())),
                        vendor: Some("Tarve".into()),
                        max_rate_hz: kind.continuous().then_some(1000.0 / PERIOD_MS as f64),
                        permission: self.permission(kind),
                        ..Info::available()
                    },
                };
                (kind, info)
            })
            .collect()
    }

    fn permission(&self, kind: Kind) -> Option<&'static str> {
        (kind == Kind::StepCounter).then_some("ACTIVITY_RECOGNITION")
    }

    fn start(&self, kind: Kind, _rate: Rate, sink: Sink) -> Result<Box<dyn Stream>, String> {
        if kind == Kind::Compass {
            return Err(NO_COMPASS.into());
        }
        let stop = Arc::new((Mutex::new(false), Condvar::new()));
        let stopped = stop.clone();
        // The fake sensor's own clock: true after a period, false once stopped; without a
        // period it only waits for the stop.
        let tick = move |period: Option<Duration>| {
            let (flag, wake) = &*stopped;
            let flag = flag.lock().unwrap_or_else(PoisonError::into_inner);
            let flag = match period {
                Some(period) => {
                    wake.wait_timeout_while(flag, period, |stop| !*stop)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0
                }
                None => wake
                    .wait_while(flag, |stop| !*stop)
                    .unwrap_or_else(PoisonError::into_inner),
            };
            !*flag
        };
        let period = Some(Duration::from_millis(PERIOD_MS));
        let thread = std::thread::Builder::new()
            .name("tarve-sensors-fake".into())
            .spawn(move || {
                let time = |n: u64| EPOCH + (n * PERIOD_MS) as f64;
                if kind.continuous() {
                    for n in 0.. {
                        let values = continuous(kind, n);
                        sink.push(Reading {
                            time: time(n),
                            values,
                        });
                        if !tick(period) {
                            return;
                        }
                    }
                }
                for (n, values) in sequence(kind).iter().enumerate() {
                    sink.push(Reading {
                        time: time(n as u64),
                        values: *values,
                    });
                    if !tick(period) {
                        return;
                    }
                }
                tick(None);
            })
            .map_err(|error| format!("cannot start the fake sensor: {error}"))?;
        Ok(Box::new(FakeStream {
            stop,
            thread: Some(thread),
        }))
    }
}

struct FakeStream {
    stop: Arc<(Mutex<bool>, Condvar)>,
    thread: Option<JoinHandle<()>>,
}

impl Stream for FakeStream {
    fn set_rate(&mut self, _rate: Rate) {}
}

impl Drop for FakeStream {
    fn drop(&mut self) {
        let (flag, wake) = &*self.stop;
        *flag.lock().unwrap_or_else(PoisonError::into_inner) = true;
        wake.notify_all();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
