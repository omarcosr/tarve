//! Runtime diagnostics for `app.stats()`: how long each frame phase took
//! (percentiles over the recent frames) and the process memory at each
//! startup stage. Always on: a sample is two clock reads and an `f32`.

use crate::event::{FramePhases, MemoryReading, MemoryReport, MemoryStage, SampleSummary};
use std::collections::VecDeque;

/// Samples kept per phase: ten seconds of frames at 60 Hz.
const CAPACITY: usize = 600;

#[derive(Default)]
pub(crate) struct Samples(VecDeque<f32>);

impl Samples {
    pub(crate) fn push(&mut self, ms: f64) {
        if self.0.len() == CAPACITY {
            self.0.pop_front();
        }
        self.0.push_back(ms as f32);
    }

    pub(crate) fn summary(&self) -> SampleSummary {
        let mut sorted: Vec<f32> = self.0.iter().copied().collect();
        sorted.sort_by(f32::total_cmp);
        let at = |q: f64| -> f64 {
            if sorted.is_empty() {
                return 0.0;
            }
            let index = ((sorted.len() as f64 * q).ceil() as usize).clamp(1, sorted.len()) - 1;
            round(f64::from(sorted[index]))
        };
        SampleSummary {
            count: sorted.len(),
            max: sorted.last().map_or(0.0, |max| round(f64::from(*max))),
            p50: at(0.50),
            p95: at(0.95),
            p99: at(0.99),
        }
    }
}

fn round(ms: f64) -> f64 {
    (ms * 1000.0).round() / 1000.0
}

/// Native frame phases, in the order a frame runs them.
#[derive(Default)]
pub(crate) struct FrameStats {
    /// Applying a JS update (patch, mutate or replace) to the retained tree.
    pub apply: Samples,
    /// Layout and text measurement (`Tree::compute`).
    pub layout: Samples,
    /// Bringing `<scene>`s up to date and rendering them (`Scenes::sync`); frames without one
    /// have no sample.
    pub scene: Samples,
    /// Recording the frame for the renderer (`Tree::paint`).
    pub paint: Samples,
    /// Rasterizing and presenting (GPU submit or CPU blit, including vsync waits).
    pub present: Samples,
    /// Motion, layout, scenes and paint: the CPU cost of a frame before present.
    pub frame: Samples,
    /// GPU execution of a presented frame (D3D11 timestamp queries; empty elsewhere).
    pub gpu: Samples,
}

impl FrameStats {
    pub(crate) fn summary(&self) -> FramePhases {
        FramePhases {
            apply: self.apply.summary(),
            event_wait: EVENT_WAIT
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .summary(),
            frame: self.frame.summary(),
            gpu: self.gpu.summary(),
            layout: self.layout.summary(),
            paint: self.paint.summary(),
            present: self.present.summary(),
            scene: self.scene.summary(),
        }
    }

    pub(crate) fn reset(&mut self) {
        *self = Self::default();
        *EVENT_WAIT.lock().unwrap_or_else(|p| p.into_inner()) = Samples::default();
    }
}

/// How long native events (input, IME text, timers' replies) waited in the queue before JS took
/// them: a JS thread busy elsewhere shows up here as keys arriving in bursts.
static EVENT_WAIT: std::sync::Mutex<Samples> = std::sync::Mutex::new(Samples(VecDeque::new()));

pub(crate) fn record_event_wait(queued: std::time::Instant) {
    let ms = queued.elapsed().as_secs_f64() * 1000.0;
    EVENT_WAIT
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .push(ms);
}

/// Process memory and elapsed time at named startup stages, plus a current reading on request.
#[derive(Default)]
pub(crate) struct MemoryStages(Vec<(&'static str, Option<ProcessMemory>, f64)>);

/// When the native side started (`tarve_start`): stage times count from here.
static STARTED: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

#[expect(clippy::print_stderr, reason = "TARVE_TRACE=1 traces to stderr")]
pub(crate) fn mark_started() {
    STARTED.get_or_init(std::time::Instant::now);
    // Where the native heap lives, to tell it from the JS engine's in a memory map.
    if trace_enabled() {
        let probe = Box::new(0_u64);
        eprintln!("[native] heap at {:p}", &*probe);
    }
}

fn trace_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("TARVE_TRACE").is_some_and(|v| v == "1"))
}

/// Milliseconds since `tarve_start`; logged to stderr under TARVE_TRACE=1.
#[expect(clippy::print_stderr, reason = "TARVE_TRACE=1 traces to stderr")]
pub(crate) fn trace(label: &str) -> f64 {
    let ms = STARTED
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_secs_f64()
        * 1000.0;
    if trace_enabled() {
        eprintln!("[native] {label:<12} {ms:8.2} ms");
    }
    ms
}

/// One line per presented frame under TARVE_TRACE=1: when it ended, its CPU cost and its total
/// (CPU plus present), so a device run can be measured from the log alone.
#[expect(clippy::print_stderr, reason = "TARVE_TRACE=1 traces to stderr")]
pub(crate) fn trace_frame(cpu_ms: f64, total_ms: f64) {
    if trace_enabled() {
        let at = STARTED
            .get_or_init(std::time::Instant::now)
            .elapsed()
            .as_secs_f64()
            * 1000.0;
        eprintln!("[frame] {at:.2} {cpu_ms:.2} {total_ms:.2}");
    }
}

impl MemoryStages {
    pub(crate) fn record(&mut self, label: &'static str) {
        let ms = trace(label);
        #[cfg(feature = "mimalloc")]
        #[expect(clippy::print_stderr, reason = "TARVE_ALLOC_TRACE reports to stderr")]
        if let Some(live) = crate::alloc_trace::live() {
            eprintln!(
                "[alloc] stage {label} live={:.1} MB",
                live as f64 / 1048576.0
            );
        }
        self.0.push((label, process_memory(), ms));
    }

    /// The stages and a current reading without the video memory (`with_video_memory` adds it).
    pub(crate) fn summary(&self) -> MemoryReport {
        MemoryReport {
            current: process_memory().map(|memory| MemoryReading {
                // The native heap's live bytes, while TARVE_ALLOC_TRACE counts them.
                #[cfg(feature = "mimalloc")]
                native_live_mb: crate::alloc_trace::live().map(|live| megabytes(live as f64)),
                ..memory.reading()
            }),
            stages: self
                .0
                .iter()
                .filter_map(|(label, memory, ms)| {
                    let reading = memory.as_ref()?.reading();
                    Some(MemoryStage {
                        label,
                        ms: (ms * 100.0).round() / 100.0,
                        private_mb: reading.private_mb,
                        working_set_mb: reading.working_set_mb,
                    })
                })
                .collect(),
        }
    }
}

/// `bytes` in MB, to a tenth.
fn megabytes(bytes: f64) -> f64 {
    (bytes / 1048576.0 * 10.0).round() / 10.0
}

/// Hands `answer` a `MemoryStages::summary` with the video memory (`gpuMb`) in its current
/// reading. The query (`process_video_memory`) blocks its caller for tens of milliseconds
/// while the GPU is busy, so it runs on a thread of its own and the window's frames go on.
pub(crate) fn with_video_memory<Q, A>(memory: MemoryReport, video_memory: Q, answer: A)
where
    Q: FnOnce() -> Option<f64> + Send + 'static,
    A: FnOnce(MemoryReport) + Send + 'static,
{
    let (start, started) = std::sync::mpsc::channel::<(MemoryReport, Q, A)>();
    let spawned = std::thread::Builder::new()
        .name("tarve-stats".into())
        .spawn(move || {
            let Ok((mut memory, video_memory, answer)) = started.recv() else {
                return;
            };
            if let Some(current) = memory.current.as_mut()
                && let Some(gpu) = video_memory()
            {
                current.gpu_mb = Some(megabytes(gpu));
            }
            answer(memory);
        });
    match spawned {
        Ok(_) => {
            let _ = start.send((memory, video_memory, answer));
        }
        // No thread for the query: the answer goes now, without the reading.
        Err(_) => answer(memory),
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ProcessMemory {
    /// Resident pages (Task Manager's "Memory" column on Windows, VmRSS on Linux).
    working_set: f64,
    /// Private committed bytes on Windows; anonymous resident memory on Linux.
    private: f64,
}

impl ProcessMemory {
    fn reading(self) -> MemoryReading {
        MemoryReading {
            gpu_mb: None,
            native_live_mb: None,
            private_mb: megabytes(self.private),
            working_set_mb: megabytes(self.working_set),
        }
    }
}

#[cfg(target_os = "windows")]
pub(crate) fn process_memory() -> Option<ProcessMemory> {
    #[repr(C)]
    #[derive(Default)]
    struct Counters {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
    }
    unsafe extern "system" {
        fn GetCurrentProcess() -> isize;
        fn K32GetProcessMemoryInfo(process: isize, counters: *mut Counters, cb: u32) -> i32;
    }
    let mut counters = Counters {
        cb: size_of::<Counters>() as u32,
        ..Default::default()
    };
    // SAFETY: the counters struct matches PROCESS_MEMORY_COUNTERS and its size is passed in.
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb) };
    (ok != 0).then_some(ProcessMemory {
        working_set: counters.working_set_size as f64,
        private: counters.pagefile_usage as f64,
    })
}

/// Video memory this process holds on every adapter (dedicated and shared
/// segments), as DXGI budgets it. Readable with no device of our own, so a
/// minimized window that gave its device back reports what is left.
#[cfg(target_os = "windows")]
pub(crate) fn process_video_memory() -> Option<f64> {
    use windows::Win32::Graphics::Dxgi::{
        DXGI_MEMORY_SEGMENT_GROUP_LOCAL, DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL, IDXGIAdapter3,
    };
    use windows::core::Interface;
    let factory = crate::system_dll::create_dxgi_factory().ok()?.ok()?;
    // SAFETY: plain DXGI factory/adapter queries; every COM object is released on drop.
    unsafe {
        let mut total = 0.0;
        let mut index = 0;
        while let Ok(adapter) = factory.EnumAdapters1(index) {
            index += 1;
            let Ok(adapter) = adapter.cast::<IDXGIAdapter3>() else {
                continue;
            };
            for group in [
                DXGI_MEMORY_SEGMENT_GROUP_LOCAL,
                DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL,
            ] {
                let mut info = Default::default();
                if adapter.QueryVideoMemoryInfo(0, group, &mut info).is_ok() {
                    total += info.CurrentUsage as f64;
                }
            }
        }
        Some(total)
    }
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn process_video_memory() -> Option<f64> {
    None
}

#[cfg(any(target_os = "linux", target_os = "android"))]
pub(crate) fn process_memory() -> Option<ProcessMemory> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let field = |name: &str| -> Option<f64> {
        let line = status.lines().find(|line| line.starts_with(name))?;
        let kb: f64 = line[name.len()..]
            .trim()
            .trim_end_matches("kB")
            .trim()
            .parse()
            .ok()?;
        Some(kb * 1024.0)
    };
    Some(ProcessMemory {
        working_set: field("VmRSS:")?,
        private: field("RssAnon:").unwrap_or(0.0),
    })
}

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "android")))]
pub(crate) fn process_memory() -> Option<ProcessMemory> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn samples_report_nearest_rank_percentiles_over_the_recent_window() {
        let mut samples = Samples::default();
        assert_eq!(samples.summary().count, 0);
        for ms in 1..=100 {
            samples.push(f64::from(ms));
        }
        let summary = samples.summary();
        assert_eq!(
            (summary.p50, summary.p95, summary.p99, summary.max),
            (50.0, 95.0, 99.0, 100.0)
        );
        for _ in 0..CAPACITY {
            samples.push(1.0);
        }
        assert_eq!(samples.summary().max, 1.0);
        assert_eq!(samples.summary().count, CAPACITY);
    }

    #[test]
    fn a_held_video_memory_query_does_not_hold_up_the_stats_request() {
        use std::sync::mpsc::channel;
        use std::time::Duration;
        let (release, held) = channel::<()>();
        let (answered, answers) = channel();
        let (returned, request_returned) = channel();
        // The window's thread: its request must return while the query still waits.
        std::thread::spawn(move || {
            with_video_memory(
                MemoryReport {
                    current: Some(MemoryReading {
                        gpu_mb: None,
                        native_live_mb: None,
                        private_mb: 10.0,
                        working_set_mb: 12.5,
                    }),
                    stages: Vec::new(),
                },
                move || {
                    held.recv().ok()?;
                    Some(64.0 * 1048576.0)
                },
                move |memory| {
                    let _ = answered.send(memory);
                },
            );
            let _ = returned.send(());
        });
        // Generous: only a request blocked by the held query runs into it.
        let request_returned = request_returned.recv_timeout(Duration::from_secs(10));
        let _ = release.send(());
        assert!(
            request_returned.is_ok(),
            "the stats request waited for the video memory query"
        );
        let memory = answers
            .recv_timeout(Duration::from_secs(10))
            .expect("the answer once the query returns");
        assert_eq!(
            memory.current,
            Some(MemoryReading {
                gpu_mb: Some(64.0),
                native_live_mb: None,
                private_mb: 10.0,
                working_set_mb: 12.5,
            })
        );
    }

    #[test]
    fn the_process_memory_reading_is_plausible() {
        let mut stages = MemoryStages::default();
        stages.record("start");
        let summary = stages.summary();
        if cfg!(any(
            target_os = "windows",
            target_os = "linux",
            target_os = "android"
        )) {
            assert!(summary.current.unwrap().working_set_mb > 1.0);
            assert_eq!(summary.stages[0].label, "start");
        }
    }
}
