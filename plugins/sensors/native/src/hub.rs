//! Subscriptions and their batches. A platform backend starts one stream per sensor kind
//! while any subscription wants it (at the fastest interval and shortest batch time they ask
//! for) and pushes its readings here; each subscription keeps the readings it asked for and a
//! flusher thread sends, in one `sensors.readings` event, the readings of every subscription
//! whose oldest pending reading has waited its batch time, with those of the same batch time.
//! With no subscription there is no stream and no thread; while paused (the app in the
//! background) neither, and subscriptions wait for `resume`.
//!
//! `sensors.readings`: per subscription with readings, `[id u32][count u32]` then `count` times
//! `[time f64 (ms since the Unix epoch)][4 × f64 values]`, little-endian (src/native.ts reads it).
//! `sensors.error`: `[id u32]` then the UTF-8 reason; the subscription has ended.

use crate::kind::{Info, Kind};
use std::collections::HashMap;
use std::ffi::CStr;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub const READINGS: &CStr = c"sensors.readings";
pub const ERRORS: &CStr = c"sensors.error";
/// Bytes of one encoded reading: its time and four values.
pub const READING_BYTES: usize = 40;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reading {
    /// Milliseconds since the Unix epoch.
    pub time: f64,
    pub values: [f64; 4],
}

/// Sends an event to JavaScript: `tarve_plugin_emit` in an app.
pub type Emit = Box<dyn Fn(&CStr, &[u8]) + Send + Sync>;

/// What the subscriptions of a kind ask of its sensor together.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rate {
    /// The fastest interval subscribed.
    pub interval_us: u32,
    /// The shortest batch time subscribed: how long the platform may hold readings back
    /// (Android's hardware batching) without delaying any subscription's batch.
    pub latency_us: u32,
}

/// A platform's sensors.
pub trait Backend: Send + Sync {
    fn availability(&self) -> Vec<(Kind, Info)>;
    /// The Android runtime permission `kind` needs before it reports.
    fn permission(&self, _kind: Kind) -> Option<&'static str> {
        None
    }
    /// Starts `kind` reporting to `sink` at `rate`; an error says why it cannot.
    fn start(&self, kind: Kind, rate: Rate, sink: Sink) -> Result<Box<dyn Stream>, String>;
}

/// A started sensor. Dropping it stops the sensor, and any thread of its own has ended when
/// the drop returns.
pub trait Stream: Send {
    /// The subscriptions of its kind now want `rate`.
    fn set_rate(&mut self, rate: Rate);
}

/// Where a started sensor reports.
#[derive(Clone)]
pub struct Sink {
    shared: Arc<Shared>,
    kind: Kind,
}

impl Sink {
    pub fn push(&self, reading: Reading) {
        let mut state = self.shared.lock();
        if state.paused {
            return;
        }
        let now = Instant::now();
        let mut first = false;
        for subscription in state.subscriptions.iter_mut() {
            if subscription.kind != self.kind
                || (self.kind.continuous() && !subscription.keeps(reading.time))
            {
                continue;
            }
            if subscription.pending.is_empty() {
                subscription.since = Some(now);
                first = true;
            }
            subscription.pending.push(reading);
        }
        drop(state);
        if first {
            self.shared.wake.notify_all();
        }
    }

    /// The sensor stopped for good: its subscriptions get what is pending, then `message`, and end.
    pub fn fail(&self, message: &str) {
        let mut state = self.shared.lock();
        let mut batch = Vec::new();
        let mut ended = Vec::new();
        state.subscriptions.retain_mut(|subscription| {
            if subscription.kind != self.kind {
                return true;
            }
            encode(&mut batch, subscription.id, &subscription.pending);
            ended.push(subscription.id);
            false
        });
        state.failed.push(self.kind);
        drop(state);
        self.shared.wake.notify_all();
        if !batch.is_empty() {
            (self.shared.emit)(READINGS, &batch);
        }
        for id in ended {
            let mut bytes = id.to_le_bytes().to_vec();
            bytes.extend_from_slice(message.as_bytes());
            (self.shared.emit)(ERRORS, &bytes);
        }
    }
}

struct Subscription {
    id: u32,
    kind: Kind,
    interval_us: u32,
    batch: Duration,
    /// When the next reading is due (ms, readings' clock).
    due: Option<f64>,
    pending: Vec<Reading>,
    /// When the oldest pending reading arrived.
    since: Option<Instant>,
}

impl Subscription {
    /// Whether a continuous reading at `time` is the one for the next interval: one per
    /// interval on average, whatever rate the sensor runs at.
    fn keeps(&mut self, time: f64) -> bool {
        let interval = f64::from(self.interval_us) / 1000.0;
        let Some(due) = self.due else {
            self.due = Some(time + interval);
            return true;
        };
        // Later than the reading kept last, but sooner than a tenth of an interval before due.
        if time >= due - interval && time < due - interval * 0.1 {
            return false;
        }
        // On time keeps the grid; behind it (or a clock that went back) starts it again.
        self.due = Some(if (due - interval..due + interval).contains(&time) {
            due + interval
        } else {
            time + interval
        });
        true
    }
}

/// What the subscriptions of `kind` ask of its sensor; none when there is none.
fn wanted(subscriptions: &[Subscription], kind: Kind) -> Option<Rate> {
    subscriptions
        .iter()
        .filter(|subscription| subscription.kind == kind)
        .map(|subscription| Rate {
            interval_us: subscription.interval_us,
            latency_us: u32::try_from(subscription.batch.as_micros()).unwrap_or(u32::MAX),
        })
        .reduce(|a, b| Rate {
            interval_us: a.interval_us.min(b.interval_us),
            latency_us: a.latency_us.min(b.latency_us),
        })
}

struct State {
    subscriptions: Vec<Subscription>,
    next_id: u32,
    flusher_alive: bool,
    /// Kinds whose stream failed, to drop at the next subscribe or unsubscribe.
    failed: Vec<Kind>,
    /// Between `pause` and `resume`: readings are dropped and the flusher ends.
    paused: bool,
}

struct Shared {
    state: Mutex<State>,
    wake: Condvar,
    emit: Emit,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

struct Running {
    stream: Box<dyn Stream>,
    rate: Rate,
}

/// Streams and the flusher: only the `Hub`'s methods touch them, one at a time, and never
/// while holding `Shared::state` (a stream's thread may be waiting for it).
#[derive(Default)]
struct Control {
    streams: HashMap<Kind, Running>,
    flusher: Option<JoinHandle<()>>,
    /// After `shutdown` until `open`: a subscribe still in flight then starts nothing.
    shut: bool,
    /// After `pause` until `resume`: no stream runs.
    paused: bool,
}

pub struct Hub {
    shared: Arc<Shared>,
    control: Mutex<Control>,
}

impl Hub {
    pub fn new(emit: Emit) -> Hub {
        Hub {
            shared: Arc::new(Shared {
                state: Mutex::new(State {
                    subscriptions: Vec::new(),
                    next_id: 0,
                    flusher_alive: false,
                    failed: Vec::new(),
                    paused: false,
                }),
                wake: Condvar::new(),
                emit,
            }),
            control: Mutex::new(Control::default()),
        }
    }

    fn control(&self) -> MutexGuard<'_, Control> {
        self.control.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn sink(&self, kind: Kind) -> Sink {
        Sink {
            shared: self.shared.clone(),
            kind,
        }
    }

    /// Starts the flusher unless it runs.
    fn flusher(&self, control: &mut Control) -> Result<(), String> {
        if std::mem::replace(&mut self.shared.lock().flusher_alive, true) {
            return Ok(());
        }
        if let Some(ended) = control.flusher.take() {
            let _ = ended.join();
        }
        let shared = self.shared.clone();
        let flusher = std::thread::Builder::new()
            .name("tarve-sensors-flush".into())
            .spawn(move || flush(&shared));
        match flusher {
            Ok(handle) => {
                control.flusher = Some(handle);
                Ok(())
            }
            Err(error) => {
                self.shared.lock().flusher_alive = false;
                Err(format!("cannot start the sensors thread: {error}"))
            }
        }
    }

    /// Starts delivering `kind` every `interval_us` (continuous kinds; the others deliver every
    /// change) in batches at most `batch_ms` old. Returns the subscription id.
    pub fn subscribe(
        &self,
        backend: &dyn Backend,
        kind: Kind,
        interval_us: u32,
        batch_ms: u32,
    ) -> Result<u32, String> {
        let interval_us = interval_us.max(1);
        let mut control = self.control();
        if control.shut {
            return Err("sensors: the app has closed".into());
        }
        let (id, failed, rate) = {
            let mut state = self.shared.lock();
            // Ids stay positive i32s: sensors_subscribe returns them, or minus an error's length.
            state.next_id = if state.next_id >= i32::MAX as u32 {
                1
            } else {
                state.next_id + 1
            };
            let id = state.next_id;
            state.subscriptions.push(Subscription {
                id,
                kind,
                interval_us,
                batch: Duration::from_millis(batch_ms.into()),
                due: None,
                pending: Vec::new(),
                since: None,
            });
            let rate = wanted(&state.subscriptions, kind);
            (id, std::mem::take(&mut state.failed), rate)
        };
        let rate = rate.expect("the subscription just added");
        reap(&mut control, failed);
        let started = if control.paused {
            // No sensor runs in the background: starting it tells whether it can, and `resume`
            // starts it again.
            backend.start(kind, rate, self.sink(kind)).map(drop)
        } else {
            match control.streams.get_mut(&kind) {
                Some(running) => {
                    if running.rate != rate {
                        running.stream.set_rate(rate);
                        running.rate = rate;
                    }
                    Ok(())
                }
                None => backend.start(kind, rate, self.sink(kind)).map(|stream| {
                    control.streams.insert(kind, Running { stream, rate });
                }),
            }
        };
        if let Err(error) = started {
            self.shared
                .lock()
                .subscriptions
                .retain(|subscription| subscription.id != id);
            return Err(error);
        }
        if !control.paused
            && let Err(error) = self.flusher(&mut control)
        {
            drop(control);
            self.unsubscribe(id);
            return Err(error);
        }
        Ok(id)
    }

    /// Ends a subscription; false when there is none with that id (it ended already).
    pub fn unsubscribe(&self, id: u32) -> bool {
        let mut control = self.control();
        let (removed, failed, rate, empty) = {
            let mut state = self.shared.lock();
            let failed = std::mem::take(&mut state.failed);
            let index = state
                .subscriptions
                .iter()
                .position(|subscription| subscription.id == id);
            let removed = index.map(|index| state.subscriptions.remove(index).kind);
            let rate = removed.and_then(|kind| wanted(&state.subscriptions, kind));
            (removed, failed, rate, state.subscriptions.is_empty())
        };
        if empty {
            self.shared.wake.notify_all();
        }
        reap(&mut control, failed);
        if let Some(kind) = removed {
            match rate {
                None => drop(control.streams.remove(&kind)),
                Some(rate) => {
                    if let Some(running) = control.streams.get_mut(&kind)
                        && running.rate != rate
                    {
                        running.stream.set_rate(rate);
                        running.rate = rate;
                    }
                }
            }
        }
        if empty && let Some(flusher) = control.flusher.take() {
            let _ = flusher.join();
        }
        removed.is_some()
    }

    /// The app went to the background: every sensor and the flusher stop and pending readings
    /// are dropped; subscriptions stay until `resume` starts their sensors again.
    pub fn pause(&self) {
        let mut control = self.control();
        if control.paused {
            return;
        }
        control.paused = true;
        self.shared.lock().paused = true;
        self.shared.wake.notify_all();
        control.streams.clear();
        if let Some(flusher) = control.flusher.take() {
            let _ = flusher.join();
        }
        let mut state = self.shared.lock();
        state.failed.clear();
        for subscription in state.subscriptions.iter_mut() {
            subscription.pending.clear();
            subscription.since = None;
            subscription.due = None;
        }
    }

    /// The app is active again: the sensors the subscriptions want start again; a kind whose
    /// sensor cannot ends its subscriptions with the reason (`sensors.error`).
    pub fn resume(&self, backend: &dyn Backend) {
        let mut control = self.control();
        if !control.paused {
            return;
        }
        control.paused = false;
        let rates: Vec<(Kind, Rate)> = {
            let mut state = self.shared.lock();
            state.paused = false;
            let mut kinds: Vec<Kind> = Vec::new();
            for subscription in &state.subscriptions {
                if !kinds.contains(&subscription.kind) {
                    kinds.push(subscription.kind);
                }
            }
            kinds
                .into_iter()
                .filter_map(|kind| Some((kind, wanted(&state.subscriptions, kind)?)))
                .collect()
        };
        for (kind, rate) in rates {
            match backend.start(kind, rate, self.sink(kind)) {
                Ok(stream) => {
                    control.streams.insert(kind, Running { stream, rate });
                }
                Err(reason) => self.sink(kind).fail(&reason),
            }
        }
        let failed = std::mem::take(&mut self.shared.lock().failed);
        reap(&mut control, failed);
        if self.shared.lock().subscriptions.is_empty() {
            return;
        }
        if let Err(error) = self.flusher(&mut control) {
            let kinds: Vec<Kind> = control.streams.keys().copied().collect();
            for kind in kinds {
                self.sink(kind).fail(&error);
            }
        }
    }

    /// Takes subscriptions again after a `shutdown` (another app in the same process).
    pub fn open(&self) {
        self.control().shut = false;
    }

    /// Ends every subscription, stops every sensor and the flusher; subscriptions fail until
    /// `open`. The next app starts unpaused.
    pub fn shutdown(&self) {
        let mut control = self.control();
        control.shut = true;
        control.paused = false;
        {
            let mut state = self.shared.lock();
            state.subscriptions.clear();
            state.failed.clear();
            state.paused = false;
        }
        self.shared.wake.notify_all();
        control.streams.clear();
        if let Some(flusher) = control.flusher.take() {
            let _ = flusher.join();
        }
    }

    /// No sensor started and no flusher thread.
    #[cfg(test)]
    pub fn idle(&self) -> bool {
        let control = self.control();
        control.streams.is_empty() && control.flusher.is_none()
    }
}

/// Drops the streams of kinds that failed (their threads have ended or are ending).
fn reap(control: &mut Control, failed: Vec<Kind>) {
    for kind in failed {
        drop(control.streams.remove(&kind));
    }
}

/// The flusher: sends a subscription's pending readings once the oldest has waited its batch
/// time; ends when no subscription is left or the hub pauses.
fn flush(shared: &Shared) {
    let mut state = shared.lock();
    loop {
        if state.subscriptions.is_empty() || state.paused {
            state.flusher_alive = false;
            return;
        }
        let deadline = state
            .subscriptions
            .iter()
            .filter_map(|subscription| subscription.since.map(|since| since + subscription.batch))
            .min();
        let now = Instant::now();
        match deadline {
            None => {
                state = shared
                    .wake
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner)
            }
            Some(deadline) if deadline > now => {
                state = shared
                    .wake
                    .wait_timeout(state, deadline - now)
                    .unwrap_or_else(PoisonError::into_inner)
                    .0;
            }
            Some(_) => {
                // Subscriptions with the batch time of one that is due go with it: one event
                // per batch time, not per subscription.
                let due: Vec<Duration> = state
                    .subscriptions
                    .iter()
                    .filter(|subscription| {
                        subscription
                            .since
                            .is_some_and(|since| since + subscription.batch <= now)
                    })
                    .map(|subscription| subscription.batch)
                    .collect();
                let mut batch = Vec::new();
                for subscription in state.subscriptions.iter_mut() {
                    if subscription.since.is_some() && due.contains(&subscription.batch) {
                        encode(&mut batch, subscription.id, &subscription.pending);
                        subscription.pending.clear();
                        subscription.since = None;
                    }
                }
                drop(state);
                (shared.emit)(READINGS, &batch);
                state = shared.lock();
            }
        }
    }
}

/// Appends one subscription's readings (nothing when there are none).
pub fn encode(bytes: &mut Vec<u8>, id: u32, readings: &[Reading]) {
    if readings.is_empty() {
        return;
    }
    bytes.reserve(8 + readings.len() * READING_BYTES);
    bytes.extend_from_slice(&id.to_le_bytes());
    bytes.extend_from_slice(&(readings.len() as u32).to_le_bytes());
    for reading in readings {
        bytes.extend_from_slice(&reading.time.to_le_bytes());
        for value in reading.values {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
}

#[cfg(test)]
mod tests;
