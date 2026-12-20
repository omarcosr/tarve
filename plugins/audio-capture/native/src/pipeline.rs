//! What every captured buffer goes through, whatever the backend. A backend's audio thread calls
//! `push`, which only copies the frames into a lock-free ring (ring.rs) and wakes the stream's
//! worker thread once a batch is in: it never locks, allocates or reaches JavaScript. The worker
//! measures the level, hands the frames to the WAV recorder and to the bounded queue JavaScript
//! reads from, and sends the notifications. JavaScript calls `read` when READY arrives.

use crate::ring::Ring;
use crate::wav::Recorder;
use crate::{ERROR, Error, READY, devices_changed, lock, notify};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicI32, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::thread::{JoinHandle, Thread};
use std::time::Instant;

pub const MAX_CHANNELS: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sample {
    F32,
    I16,
}

impl Sample {
    pub fn bytes(self) -> usize {
        match self {
            Sample::F32 => 4,
            Sample::I16 => 2,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Sample::F32 => "f32",
            Sample::I16 => "i16",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Format {
    pub rate: u32,
    pub channels: u16,
    pub sample: Sample,
    /// Frames per batch: a READY notification goes out once this many frames arrived.
    pub batch: u32,
    /// Frames the queue holds before the oldest are dropped.
    pub queue: u32,
}

impl Format {
    pub fn frame_bytes(&self) -> usize {
        usize::from(self.channels) * self.sample.bytes()
    }
}

/// What `open` asked for; `None` takes the device's own value.
#[derive(Clone, Debug)]
pub struct Request {
    pub device: Option<String>,
    pub rate: Option<u32>,
    pub channels: Option<u16>,
    pub sample: Sample,
    pub batch: Option<u32>,
    pub queue: Option<u32>,
}

impl Request {
    /// The stream format on a device whose own rate and channel count are given.
    pub fn format(&self, device_rate: u32, device_channels: u16) -> Result<Format, Error> {
        let rate = self.rate.unwrap_or(device_rate);
        if !(8_000..=384_000).contains(&rate) {
            return Err(Error::new(
                "format",
                format!("sampleRate {rate} is outside 8000-384000"),
            ));
        }
        let channels = self
            .channels
            .unwrap_or_else(|| device_channels.clamp(1, MAX_CHANNELS as u16));
        if !(1..=MAX_CHANNELS as u16).contains(&channels) {
            return Err(Error::new(
                "format",
                format!("channels {channels} is outside 1-{MAX_CHANNELS}"),
            ));
        }
        let batch = self.batch.unwrap_or(rate / 100);
        if !(16..=rate).contains(&batch) {
            return Err(Error::new(
                "format",
                format!("bufferFrames {batch} is outside 16-{rate} (one second)"),
            ));
        }
        let queue = self.queue.unwrap_or(rate.max(batch * 4));
        if queue < batch || u64::from(queue) > u64::from(rate) * 60 {
            return Err(Error::new(
                "format",
                format!(
                    "queueFrames {queue} must be between bufferFrames ({batch}) and 60 seconds"
                ),
            ));
        }
        Ok(Format {
            rate,
            channels,
            sample: self.sample,
            batch,
            queue,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    Opened = 0,
    Running = 1,
    Paused = 2,
    Stopped = 3,
    Failed = 4,
}

impl State {
    fn from_u8(value: u8) -> State {
        match value {
            0 => State::Opened,
            1 => State::Running,
            2 => State::Paused,
            3 => State::Stopped,
            _ => State::Failed,
        }
    }
}

/// Layout of the Float64Array `read` and `stats` fill (src/native.ts mirrors it).
pub mod stat {
    pub const STATE: usize = 0;
    pub const FRAMES: usize = 1;
    pub const PEAK: usize = 2;
    pub const RMS: usize = 3;
    pub const CAPTURED: usize = 4;
    pub const DROPPED: usize = 5;
    pub const QUEUED: usize = 6;
    pub const GLITCHES: usize = 7;
    pub const DEVICE_LATENCY_MS: usize = 8;
    pub const DELIVERY_LATENCY_MS: usize = 9;
    pub const RECORDED: usize = 10;
    pub const RECORD_DROPPED: usize = 11;
    pub const LEVEL_FRAMES: usize = 12;
    pub const CHANNELS: usize = 13;
    pub const CHANNEL_PEAK: usize = 14;
    pub const CHANNEL_RMS: usize = CHANNEL_PEAK + super::MAX_CHANNELS;
    pub const LEN: usize = CHANNEL_RMS + super::MAX_CHANNELS;
}

/// What a backend's `fault` code means, for backends that report none.
pub fn unknown_fault(code: i32) -> Error {
    Error::new("failed", format!("The input device failed (error {code})"))
}

pub struct Shared {
    pub id: u32,
    state: AtomicU8,
    captured: AtomicU64,
    glitches: AtomicU64,
    /// The backend code an audio thread failed the stream with (`fault`); 0 for none.
    fault: AtomicI32,
    pipe: OnceLock<Pipe>,
    inner: Mutex<Inner>,
    control: Mutex<Control>,
    changed: Condvar,
    worker: Mutex<Option<JoinHandle<()>>>,
}

/// Set once the format is known, before the device starts.
struct Pipe {
    format: Format,
    latency_frames: u32,
    describe: fn(i32) -> Error,
    ring: Ring,
    worker: OnceLock<Thread>,
    /// Frames pushed since the worker was last woken (the producer's own count).
    unwoken: AtomicU32,
}

impl Pipe {
    fn wake(&self) {
        if let Some(worker) = self.worker.get() {
            worker.unpark();
        }
    }
}

/// Requests from the JavaScript thread to the worker.
#[derive(Default)]
struct Control {
    asked: u64,
    answered: u64,
    discard: bool,
    closing: bool,
    exited: bool,
}

struct Inner {
    format: Format,
    queue: Queue,
    error: Option<Error>,
    reported: bool,
    /// A READY notification may go out (JavaScript read since the last one).
    armed: bool,
    frames_on: bool,
    levels_on: bool,
    /// Frames since the last read.
    since: u64,
    peak: [f32; MAX_CHANNELS],
    squares: [f64; MAX_CHANNELS],
    level_frames: u64,
    /// Frames the queue dropped for a slow consumer.
    dropped: u64,
    recorder: Option<Recorder>,
    /// The ring's dropped count when the recording started: what it drops since is the recording's.
    record_base: u64,
}

/// The frames waiting for JavaScript: a ring allocated only while frames are delivered.
#[derive(Default)]
struct Queue {
    buffer: Vec<u8>,
    /// Stream position (bytes) of the oldest queued byte.
    head: u64,
    len: usize,
    /// Where each queued chunk starts and when it arrived, oldest first.
    arrivals: VecDeque<(u64, Instant)>,
}

impl Queue {
    /// Appends whole frames; when full the oldest make room. Returns the bytes dropped.
    fn push(&mut self, mut data: &[u8], now: Instant) -> usize {
        let capacity = self.buffer.len();
        if capacity == 0 || data.is_empty() {
            return 0;
        }
        let mut dropped = 0;
        if data.len() > capacity {
            dropped += data.len() - capacity;
            data = &data[data.len() - capacity..];
        }
        let overflow = (self.len + data.len()).saturating_sub(capacity);
        if overflow > 0 {
            self.advance(overflow);
            dropped += overflow;
        }
        let tail = self.head + self.len as u64;
        self.arrivals.push_back((tail, now));
        let start = (tail % capacity as u64) as usize;
        let first = data.len().min(capacity - start);
        self.buffer[start..start + first].copy_from_slice(&data[..first]);
        self.buffer[..data.len() - first].copy_from_slice(&data[first..]);
        self.len += data.len();
        dropped
    }

    /// Moves the oldest whole frames into `out`; returns the bytes and how long the first of them
    /// waited (ms).
    fn pop(&mut self, out: &mut [u8], frame_bytes: usize, now: Instant) -> (usize, f64) {
        let capacity = self.buffer.len();
        let bytes = self.len.min(out.len() / frame_bytes * frame_bytes);
        if bytes == 0 || capacity == 0 {
            return (0, 0.0);
        }
        let waited = self.arrivals.front().map_or(0.0, |(_, at)| {
            now.saturating_duration_since(*at).as_micros() as f64 / 1000.0
        });
        let start = (self.head % capacity as u64) as usize;
        let first = bytes.min(capacity - start);
        out[..first].copy_from_slice(&self.buffer[start..start + first]);
        out[first..bytes].copy_from_slice(&self.buffer[..bytes - first]);
        self.advance(bytes);
        (bytes, waited)
    }

    fn advance(&mut self, bytes: usize) {
        self.head += bytes as u64;
        self.len -= bytes;
        if self.len == 0 {
            self.arrivals.clear();
            return;
        }
        while self
            .arrivals
            .get(1)
            .is_some_and(|(start, _)| *start <= self.head)
        {
            self.arrivals.pop_front();
        }
    }

    fn clear(&mut self) {
        self.advance(self.len);
    }
}

/// Answers the worker's waiters however it ends.
struct Exit<'a>(&'a Shared);

impl Drop for Exit<'_> {
    fn drop(&mut self) {
        lock(&self.0.control).exited = true;
        self.0.changed.notify_all();
    }
}

impl Shared {
    pub fn new(id: u32) -> Self {
        Shared {
            id,
            state: AtomicU8::new(State::Opened as u8),
            captured: AtomicU64::new(0),
            glitches: AtomicU64::new(0),
            fault: AtomicI32::new(0),
            pipe: OnceLock::new(),
            inner: Mutex::new(Inner {
                format: Format {
                    rate: 48_000,
                    channels: 1,
                    sample: Sample::F32,
                    batch: 480,
                    queue: 480,
                },
                queue: Queue::default(),
                error: None,
                reported: false,
                armed: true,
                frames_on: false,
                levels_on: false,
                since: 0,
                peak: [0.0; MAX_CHANNELS],
                squares: [0.0; MAX_CHANNELS],
                level_frames: 0,
                dropped: 0,
                recorder: None,
                record_base: 0,
            }),
            control: Mutex::new(Control::default()),
            changed: Condvar::new(),
            worker: Mutex::new(None),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        lock(&self.inner)
    }

    /// The negotiated format, before the device starts: allocates the ring (room for the worker
    /// to fall a quarter second, at least four batches, behind) and starts the worker.
    /// `describe` turns the backend's `fault` codes into errors.
    pub fn configure(
        self: &Arc<Self>,
        format: Format,
        latency_frames: u32,
        describe: fn(i32) -> Error,
    ) -> Result<(), Error> {
        let frames = (format.batch as usize * 4).max(format.rate as usize / 4);
        let pipe = Pipe {
            format,
            latency_frames,
            describe,
            ring: Ring::new(frames, format.frame_bytes()),
            worker: OnceLock::new(),
            unwoken: AtomicU32::new(0),
        };
        self.lock().format = format;
        if self.pipe.set(pipe).is_err() {
            return Err(Error::new(
                "failed",
                "The audio stream is already configured",
            ));
        }
        let shared = self.clone();
        let worker = std::thread::Builder::new()
            .name("tarve-audio-worker".into())
            .spawn(move || shared.work())
            .map_err(|error| {
                Error::new("failed", format!("Cannot start the audio worker: {error}"))
            })?;
        if let Some(pipe) = self.pipe.get() {
            let _ = pipe.worker.set(worker.thread().clone());
        }
        *lock(&self.worker) = Some(worker);
        Ok(())
    }

    pub fn format(&self) -> Format {
        self.lock().format
    }

    pub fn state(&self) -> State {
        State::from_u8(self.state.load(Ordering::Acquire))
    }

    /// Any state but after `Failed`, which stays.
    pub fn set_state(&self, state: State) {
        let mut current = self.state.load(Ordering::Acquire);
        while current != State::Failed as u8 {
            match self.state.compare_exchange_weak(
                current,
                state as u8,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return,
                Err(actual) => current = actual,
            }
        }
    }

    pub fn error(&self) -> Option<Error> {
        let error = self.lock().error.clone();
        error.or_else(|| {
            let pipe = self.pipe.get()?;
            (self.state() == State::Failed)
                .then(|| (pipe.describe)(self.fault.load(Ordering::Acquire)))
        })
    }

    /// Which notifications JavaScript wants: frames (queued, with their levels) or levels only.
    /// Neither: nothing is queued or measured and no notification goes out. The queue exists
    /// only while frames are delivered.
    pub fn deliver(&self, frames: bool, levels: bool) {
        let mut inner = self.lock();
        inner.frames_on = frames;
        inner.levels_on = frames || levels;
        if frames && inner.queue.buffer.is_empty() {
            let bytes = inner.format.queue as usize * inner.format.frame_bytes();
            inner.queue.buffer = vec![0; bytes];
        } else if !frames {
            inner.queue = Queue::default();
        }
        if !inner.levels_on {
            inner.reset_levels();
        }
    }

    /// From the device's audio thread: whole frames in the stream's format, ignored unless
    /// running. Lock- and allocation-free. Returns the frames taken.
    pub fn push(&self, data: &[u8]) -> usize {
        if self.state() != State::Running {
            return 0;
        }
        let Some(pipe) = self.pipe.get() else {
            return 0;
        };
        let frames = data.len() / pipe.format.frame_bytes();
        if frames == 0 {
            return 0;
        }
        self.captured.fetch_add(frames as u64, Ordering::Relaxed);
        pipe.ring.push(data);
        let unwoken = pipe
            .unwoken
            .load(Ordering::Relaxed)
            .saturating_add(frames as u32);
        if unwoken >= pipe.format.batch {
            pipe.unwoken.store(0, Ordering::Relaxed);
            pipe.wake();
        } else {
            pipe.unwoken.store(unwoken, Ordering::Relaxed);
        }
        frames
    }

    /// The device reported lost or out-of-order data.
    pub fn glitch(&self) {
        self.glitches.fetch_add(1, Ordering::Relaxed);
    }

    /// From an audio thread, lock- and allocation-free: the device failed with a backend code,
    /// which the worker turns into the stream's error (`configure`'s `describe`).
    #[cfg_attr(not(any(target_os = "android", target_os = "linux")), allow(dead_code))]
    pub fn fault(&self, code: i32) {
        let _ = self
            .fault
            .compare_exchange(0, code, Ordering::AcqRel, Ordering::Acquire);
        self.state.store(State::Failed as u8, Ordering::Release);
        if let Some(pipe) = self.pipe.get() {
            pipe.wake();
        }
    }

    /// The device failed (unplugged, revoked): the stream stops for good and the worker tells
    /// JavaScript why.
    pub fn fail(&self, error: Error) {
        {
            let mut inner = self.lock();
            if inner.error.is_none() {
                inner.error = Some(error);
            }
        }
        self.state.store(State::Failed as u8, Ordering::Release);
        if let Some(pipe) = self.pipe.get() {
            pipe.wake();
        }
    }

    /// Returns once the worker took every frame pushed so far (`discard`: dropping them, the
    /// queue and the levels, though a recording still gets them). Pausing delivers what is left;
    /// stopping drops it.
    pub fn sync(&self, discard: bool) {
        let Some(pipe) = self.pipe.get() else { return };
        let mut control = lock(&self.control);
        control.asked += 1;
        control.discard |= discard;
        let ticket = control.asked;
        pipe.wake();
        while control.answered < ticket && !control.exited {
            control = self
                .changed
                .wait(control)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
    }

    /// Ends the worker once it took what is left (`ac_close`).
    pub fn shutdown(&self) {
        if let Some(pipe) = self.pipe.get() {
            lock(&self.control).closing = true;
            pipe.wake();
        }
        if let Some(worker) = lock(&self.worker).take() {
            let _ = worker.join();
        }
    }

    fn work(&self) {
        let _exit = Exit(self);
        let Some(pipe) = self.pipe.get() else { return };
        let mut chunk = vec![0u8; pipe.ring.capacity()];
        loop {
            let (asked, discard, closing) = {
                let mut control = lock(&self.control);
                (
                    control.asked,
                    std::mem::take(&mut control.discard),
                    control.closing,
                )
            };
            loop {
                let bytes = pipe.ring.pop(&mut chunk);
                if bytes == 0 {
                    break;
                }
                if discard {
                    // Stopping drops the queue and the levels, never what a recording captured.
                    if let Some(recorder) = self.lock().recorder.as_mut() {
                        recorder.write(&chunk[..bytes]);
                    }
                } else {
                    self.consume(&chunk[..bytes]);
                }
            }
            if discard {
                self.lock().clear();
            }
            self.report(pipe);
            let ready = self.lock().take_notification(self.state());
            if ready {
                notify(READY, self.id, &[]);
            }
            {
                let mut control = lock(&self.control);
                if control.answered < asked {
                    control.answered = asked;
                    self.changed.notify_all();
                }
                if closing {
                    return;
                }
            }
            std::thread::park();
        }
    }

    fn consume(&self, data: &[u8]) {
        let now = Instant::now();
        let state = self.state();
        let mut inner = self.lock();
        let frames = (data.len() / inner.format.frame_bytes()) as u64;
        if inner.levels_on {
            inner.measure(data);
        }
        if let Some(recorder) = inner.recorder.as_mut() {
            recorder.write(data);
        }
        if inner.frames_on {
            let dropped = inner.queue.push(data, now) / inner.format.frame_bytes();
            inner.dropped += dropped as u64;
        }
        inner.since += frames;
        let ready = inner.take_notification(state);
        drop(inner);
        if ready {
            notify(READY, self.id, &[]);
        }
    }

    /// The stream failed: one ERROR notification (and a device list change when the device went away).
    fn report(&self, pipe: &Pipe) {
        if self.state() != State::Failed {
            return;
        }
        let mut inner = self.lock();
        if inner.reported {
            return;
        }
        // Failed without an error: an audio thread's `fault`.
        let error = inner
            .error
            .get_or_insert_with(|| (pipe.describe)(self.fault.load(Ordering::Acquire)))
            .clone();
        inner.reported = true;
        drop(inner);
        notify(ERROR, self.id, error.json().as_bytes());
        if error.code == "disconnected" {
            devices_changed();
        }
    }

    /// Moves queued frames into `out` (whole frames, oldest first), fills `stats` and lets the
    /// next READY notification go out. Returns the bytes written.
    pub fn read(&self, out: &mut [u8], stats: &mut [f64]) -> usize {
        let now = Instant::now();
        let state = self.state();
        let mut inner = self.lock();
        let frame_bytes = inner.format.frame_bytes();
        let (bytes, waited) = inner.queue.pop(out, frame_bytes, now);
        self.fill(&inner, stats, (bytes / frame_bytes) as u64, waited);
        inner.reset_levels();
        inner.since = (inner.queue.len / frame_bytes) as u64;
        inner.armed = true;
        let again = inner.take_notification(state);
        drop(inner);
        if again {
            notify(READY, self.id, &[]);
        }
        bytes
    }

    /// `stats` without reading or resetting the levels.
    pub fn stats(&self, stats: &mut [f64]) {
        self.fill(&self.lock(), stats, 0, 0.0);
    }

    pub fn recording(&self) -> bool {
        self.lock().recorder.is_some()
    }

    pub fn record(&self, recorder: Recorder) -> Result<(), Error> {
        let mut inner = self.lock();
        if inner.recorder.is_some() {
            return Err(Error::new("busy", "The stream is already recording"));
        }
        inner.recorder = Some(recorder);
        inner.record_base = self.ring_dropped();
        Ok(())
    }

    /// The recording, with the frames the ring dropped meanwhile counted as its own.
    pub fn take_recorder(&self) -> Option<Recorder> {
        let mut inner = self.lock();
        let missed = self.ring_dropped() - inner.record_base;
        let mut recorder = inner.recorder.take()?;
        recorder.missed(missed);
        Some(recorder)
    }

    fn ring_dropped(&self) -> u64 {
        self.pipe.get().map_or(0, |pipe| pipe.ring.dropped())
    }

    fn fill(&self, inner: &Inner, stats: &mut [f64], frames: u64, waited_ms: f64) {
        let format = inner.format;
        let channels = usize::from(format.channels);
        let samples = inner.level_frames as f64;
        let total: f64 = inner.squares[..channels].iter().sum();
        let ring_dropped = self.ring_dropped();
        let latency_frames = self.pipe.get().map_or(0, |pipe| pipe.latency_frames);
        stats[stat::STATE] = f64::from(self.state() as u8);
        stats[stat::FRAMES] = frames as f64;
        stats[stat::PEAK] = f64::from(inner.peak[..channels].iter().copied().fold(0.0, f32::max));
        stats[stat::RMS] = if samples > 0.0 {
            (total / (samples * channels as f64)).sqrt()
        } else {
            0.0
        };
        stats[stat::CAPTURED] = self.captured.load(Ordering::Relaxed) as f64;
        stats[stat::DROPPED] = (inner.dropped + ring_dropped) as f64;
        stats[stat::QUEUED] = (inner.queue.len / format.frame_bytes()) as f64;
        stats[stat::GLITCHES] = self.glitches.load(Ordering::Relaxed) as f64;
        stats[stat::DEVICE_LATENCY_MS] =
            f64::from(latency_frames) * 1000.0 / f64::from(format.rate);
        stats[stat::DELIVERY_LATENCY_MS] = waited_ms;
        stats[stat::RECORDED] = inner
            .recorder
            .as_ref()
            .map_or(0.0, |recorder| recorder.frames() as f64);
        stats[stat::RECORD_DROPPED] = inner.recorder.as_ref().map_or(0.0, |recorder| {
            (recorder.dropped() + ring_dropped - inner.record_base) as f64
        });
        stats[stat::LEVEL_FRAMES] = samples;
        stats[stat::CHANNELS] = channels as f64;
        for channel in 0..MAX_CHANNELS {
            let (peak, rms) = if channel < channels && samples > 0.0 {
                (
                    f64::from(inner.peak[channel]),
                    (inner.squares[channel] / samples).sqrt(),
                )
            } else {
                (0.0, 0.0)
            };
            stats[stat::CHANNEL_PEAK + channel] = peak;
            stats[stat::CHANNEL_RMS + channel] = rms;
        }
    }
}

impl Inner {
    /// A batch is in (or, paused, whatever is left), JavaScript read the last one and wants some.
    fn take_notification(&mut self, state: State) -> bool {
        let due = self.since >= u64::from(self.format.batch)
            || (state == State::Paused && self.since > 0);
        let ready =
            self.armed && self.levels_on && matches!(state, State::Running | State::Paused) && due;
        if ready {
            self.armed = false;
        }
        ready
    }

    fn measure(&mut self, data: &[u8]) {
        let channels = usize::from(self.format.channels);
        match self.format.sample {
            Sample::F32 => {
                for frame in data.chunks_exact(4 * channels) {
                    for (channel, sample) in frame.as_chunks::<4>().0.iter().enumerate() {
                        self.level(channel, f32::from_le_bytes(*sample));
                    }
                }
            }
            Sample::I16 => {
                for frame in data.chunks_exact(2 * channels) {
                    for (channel, sample) in frame.as_chunks::<2>().0.iter().enumerate() {
                        self.level(channel, f32::from(i16::from_le_bytes(*sample)) / 32768.0);
                    }
                }
            }
        }
        self.level_frames += (data.len() / self.format.frame_bytes()) as u64;
    }

    #[inline]
    fn level(&mut self, channel: usize, value: f32) {
        let magnitude = value.abs();
        if magnitude > self.peak[channel] {
            self.peak[channel] = magnitude;
        }
        self.squares[channel] += f64::from(value) * f64::from(value);
    }

    fn reset_levels(&mut self) {
        self.peak = [0.0; MAX_CHANNELS];
        self.squares = [0.0; MAX_CHANNELS];
        self.level_frames = 0;
    }

    /// Stopped: queued frames and levels are dropped.
    fn clear(&mut self) {
        self.queue.clear();
        self.reset_levels();
        self.since = 0;
        self.armed = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// A running stream whose worker ends with the test.
    struct Stream(Arc<Shared>);

    impl Drop for Stream {
        fn drop(&mut self) {
            self.0.shutdown();
        }
    }

    impl std::ops::Deref for Stream {
        type Target = Shared;
        fn deref(&self) -> &Shared {
            &self.0
        }
    }

    fn stream(channels: u16, sample: Sample, batch: u32, queue: u32) -> Stream {
        let shared = Arc::new(Shared::new(7));
        shared
            .configure(
                Format {
                    rate: 48_000,
                    channels,
                    sample,
                    batch,
                    queue,
                },
                0,
                unknown_fault,
            )
            .unwrap();
        shared.set_state(State::Running);
        Stream(shared)
    }

    fn f32_bytes(values: &[f32]) -> Vec<u8> {
        values
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect()
    }

    #[test]
    fn a_full_queue_drops_the_oldest_frames_and_counts_them() {
        let shared = stream(1, Sample::F32, 16, 4);
        shared.deliver(true, false);
        shared.push(&f32_bytes(&[1.0, 2.0, 3.0]));
        shared.push(&f32_bytes(&[4.0, 5.0, 6.0]));
        shared.sync(false);
        let mut out = vec![0u8; 64];
        let mut stats = [0.0; stat::LEN];
        let bytes = shared.read(&mut out, &mut stats);
        assert_eq!(out[..bytes], f32_bytes(&[3.0, 4.0, 5.0, 6.0])[..]);
        assert_eq!(stats[stat::DROPPED], 2.0);
        assert_eq!(stats[stat::CAPTURED], 6.0);
        shared.push(&f32_bytes(&[7.0, 8.0, 9.0, 10.0, 11.0, 12.0]));
        shared.sync(false);
        let bytes = shared.read(&mut out, &mut stats);
        assert_eq!(out[..bytes], f32_bytes(&[9.0, 10.0, 11.0, 12.0])[..]);
        assert_eq!(stats[stat::DROPPED], 4.0);
    }

    #[test]
    fn levels_are_per_channel_peak_and_rms_since_the_last_read() {
        let shared = stream(2, Sample::I16, 16, 64);
        shared.deliver(false, true);
        let frames: Vec<u8> = [(16384i16, -8192i16), (-16384, 8192)]
            .iter()
            .flat_map(|(left, right)| [left.to_le_bytes(), right.to_le_bytes()].concat())
            .collect();
        shared.push(&frames);
        shared.sync(false);
        let mut stats = [0.0; stat::LEN];
        assert_eq!(shared.read(&mut [], &mut stats), 0);
        assert_eq!(stats[stat::CHANNEL_PEAK], 0.5);
        assert_eq!(stats[stat::CHANNEL_PEAK + 1], 0.25);
        assert_eq!(stats[stat::CHANNEL_RMS], 0.5);
        assert_eq!(stats[stat::CHANNEL_RMS + 1], 0.25);
        assert_eq!(stats[stat::PEAK], 0.5);
        assert!((stats[stat::RMS] - (0.15625f64).sqrt()).abs() < 1e-12);
        shared.read(&mut [], &mut stats);
        assert_eq!(stats[stat::PEAK], 0.0);
        assert_eq!(stats[stat::LEVEL_FRAMES], 0.0);
    }

    #[test]
    fn only_a_stream_that_delivers_frames_holds_a_queue() {
        let shared = stream(2, Sample::F32, 480, 48_000);
        shared.deliver(false, true);
        assert_eq!(shared.lock().queue.buffer.len(), 0);
        shared.deliver(true, true);
        assert_eq!(shared.lock().queue.buffer.len(), 48_000 * 8);
        shared.deliver(false, true);
        assert_eq!(shared.lock().queue.buffer.len(), 0);
    }

    #[test]
    fn the_audio_thread_never_waits_for_the_javascript_thread() {
        let shared = stream(1, Sample::F32, 16, 64);
        shared.deliver(true, true);
        let held = shared.lock();
        let (done, finished) = std::sync::mpsc::channel();
        let device = {
            let shared = shared.0.clone();
            std::thread::spawn(move || {
                for _ in 0..8 {
                    shared.push(&f32_bytes(&[0.5; 16]));
                }
                shared.glitch();
                let _ = done.send(());
            })
        };
        // A push that took the lock JavaScript holds would still be waiting for it.
        let pushed = finished.recv_timeout(Duration::from_secs(10));
        drop(held);
        device.join().unwrap();
        assert!(pushed.is_ok(), "push waited for the stream's lock");
        shared.sync(false);
        let mut stats = [0.0; stat::LEN];
        shared.stats(&mut stats);
        assert_eq!(stats[stat::CAPTURED], 128.0);
        assert_eq!(stats[stat::QUEUED], 64.0);
        assert_eq!(stats[stat::DROPPED], 64.0);
        assert_eq!(stats[stat::GLITCHES], 1.0);
    }

    #[test]
    fn stopping_records_what_the_worker_had_not_taken_and_the_recording_counts_what_the_ring_dropped()
     {
        let path = std::env::temp_dir().join(format!("tarve-stop-test-{}.wav", std::process::id()));
        let shared = stream(1, Sample::F32, 64, 64);
        let format = shared.format();
        shared
            .record(Recorder::create(path.to_str().unwrap(), &format, 7).unwrap())
            .unwrap();
        // The ring holds a quarter second (configure): one push 16 frames longer drops 16.
        let room = format.rate as usize / 4;
        shared.push(&f32_bytes(&vec![0.25; room + 16]));
        shared.sync(false);
        // Less than a batch does not wake the worker: these are still in the ring when it stops.
        shared.push(&f32_bytes(&[0.5; 10]));
        shared.set_state(State::Stopped);
        shared.sync(true);
        let mut stats = [0.0; stat::LEN];
        shared.stats(&mut stats);
        let finished = shared.take_recorder().unwrap().finish();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(stats[stat::CAPTURED], (room + 26) as f64);
        assert_eq!(
            (stats[stat::RECORDED], stats[stat::RECORD_DROPPED]),
            ((room + 10) as f64, 16.0)
        );
        assert_eq!(finished.unwrap(), (room as u64 + 10, 16));
    }

    #[test]
    fn frames_outside_running_are_ignored() {
        let shared = stream(1, Sample::F32, 16, 8);
        shared.deliver(true, false);
        shared.set_state(State::Paused);
        assert_eq!(shared.push(&f32_bytes(&[1.0])), 0);
        shared.sync(false);
        let mut stats = [0.0; stat::LEN];
        shared.stats(&mut stats);
        assert_eq!(stats[stat::QUEUED], 0.0);
        assert_eq!(stats[stat::CAPTURED], 0.0);
    }

    #[test]
    fn a_failed_stream_stays_failed() {
        let shared = stream(1, Sample::F32, 16, 64);
        shared.fault(-899);
        shared.set_state(State::Running);
        assert_eq!(shared.state(), State::Failed);
        assert_eq!(
            shared.error().unwrap().message,
            "The input device failed (error -899)"
        );
    }

    #[test]
    fn waited_is_measured_from_the_oldest_frame_kept() {
        let mut queue = Queue {
            buffer: vec![0; 16],
            ..Queue::default()
        };
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        queue.push(&f32_bytes(&[1.0, 2.0]), at(0));
        queue.push(&f32_bytes(&[3.0, 4.0]), at(100));
        // Full: 1.0 and 2.0 make room, so the oldest frame kept arrived at 100 ms.
        assert_eq!(queue.push(&f32_bytes(&[5.0, 6.0]), at(200)), 8);
        let mut frame = [0u8; 4];
        assert_eq!(queue.pop(&mut frame, 4, at(250)), (4, 150.0));
        assert_eq!(frame, 3.0f32.to_le_bytes());
        // Partly read: 4.0 came with 3.0.
        assert_eq!(queue.pop(&mut frame, 4, at(300)), (4, 200.0));
        assert_eq!(queue.pop(&mut frame, 4, at(300)), (4, 100.0));
        assert_eq!(frame, 5.0f32.to_le_bytes());
    }

    #[test]
    fn request_defaults_and_limits() {
        let request = Request {
            device: None,
            rate: None,
            channels: None,
            sample: Sample::I16,
            batch: None,
            queue: None,
        };
        assert_eq!(
            request.format(44_100, 12).unwrap(),
            Format {
                rate: 44_100,
                channels: 8,
                sample: Sample::I16,
                batch: 441,
                queue: 44_100
            }
        );
        let bad = Request {
            channels: Some(9),
            ..request.clone()
        };
        assert_eq!(bad.format(48_000, 2).unwrap_err().code, "format");
        let bad = Request {
            batch: Some(8),
            ..request.clone()
        };
        assert_eq!(bad.format(48_000, 2).unwrap_err().code, "format");
        let bad = Request {
            batch: Some(480),
            queue: Some(100),
            ..request
        };
        assert_eq!(bad.format(48_000, 2).unwrap_err().code, "format");
    }
}
