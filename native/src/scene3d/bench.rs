//! What one scene costs per frame, rendered as a window shows it on Vello's GPU: CPU (its sync and
//! render on the calling thread, and the process's CPU time across Bevy's threads), GPU (each
//! compute pass, the models' vertex writes and each of Bevy's render passes, from timestamp
//! queries), the GPU memory its device holds and the process memory it adds.
//! `scripts/bench-scene3d.ts` makes the fixtures from the examples' own views and runs it:
//!
//! TARVE_SCENE3D_BENCH=<fixture.json> cargo test --release --lib scene3d::bench -- --ignored --nocapture
//!
//! TARVE_SCENE3D_PROFILE=1 (Windows) also samples the measured frames' CPU (`crate::profiler`);
//! TARVE_SCENE3D_TIMESTAMPS=0 measures without the timestamp queries and Bevy's diagnostics;
//! TARVE_SCENE3D_GPU_CLUSTERING (`1` or `0`) overrides that choice of `world::Setup`, and
//! TARVE_SCENE3D_MULTI_THREADED `1` or `0` runs Bevy's schedules on its thread pool or the calling
//! thread whatever the scene's size (also in `tests::measure_ten_thousand_instances`);
//! TARVE_SCENE3D_BENCH_SYNC=1 starts and ends the measured frames on a line read from stdin, once
//! it wrote `SCENE3D_BENCH_START` or `SCENE3D_BENCH_END`, for a sampler outside the process.
use super::{Fault, Gpu, SCENE_FEATURES, world};
use crate::protocol::Node;
use crate::tree::Tree;
use bevy::diagnostic::DiagnosticsStore;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// Tarve's `world::Setup` with each choice its variable names (`1` or `0`) overridden.
pub(super) fn setup() -> world::Setup {
    let choice = |name: &str| std::env::var(name).ok().map(|value| value == "1");
    let own = world::Setup::default();
    world::Setup {
        gpu_clustering: choice("TARVE_SCENE3D_GPU_CLUSTERING").unwrap_or(own.gpu_clustering),
        multi_threaded_from: match choice("TARVE_SCENE3D_MULTI_THREADED") {
            Some(true) => 0,
            Some(false) => usize::MAX,
            None => own.multi_threaded_from,
        },
    }
}

/// Worlds made while set record Bevy's render diagnostics: CPU and GPU time per render pass.
pub(super) static RENDER_DIAGNOSTICS: AtomicBool = AtomicBool::new(false);

/// The compute passes of the frame being timed: their labels, in the order they write into `set`.
struct Timer {
    set: wgpu::QuerySet,
    labels: Vec<String>,
}

static TIMER: Mutex<Option<Timer>> = Mutex::new(None);
/// Timestamps a frame's compute passes may write: two each.
const TIMESTAMPS: u32 = 128;

/// The query set and index at which a compute pass labelled `label` writes its start time (its
/// end at the next), while a measurement times passes.
pub(super) fn timed(label: &str) -> Option<(wgpu::QuerySet, u32)> {
    TIMER
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
        .and_then(|timer| {
            let at = timer.labels.len() as u32 * 2;
            if at + 2 > TIMESTAMPS {
                return None;
            }
            timer.labels.push(label.to_string());
            Some((timer.set.clone(), at))
        })
}

/// Where the timed passes' timestamps are read back.
struct Readback {
    resolve: wgpu::Buffer,
    read: wgpu::Buffer,
}

impl Readback {
    fn new(device: &wgpu::Device) -> Self {
        let buffer = |usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("tarve-bench-timestamps"),
                size: u64::from(TIMESTAMPS) * 8,
                usage,
                mapped_at_creation: false,
            })
        };
        Self {
            resolve: buffer(wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC),
            read: buffer(wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ),
        }
    }

    /// The compute passes timed since the last call (label, ms), once the GPU finished them.
    fn take(&self, gpu: &Gpu) -> Vec<(String, f64)> {
        let taken = TIMER
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_mut()
            .map(|timer| (timer.set.clone(), std::mem::take(&mut timer.labels)));
        let Some((set, labels)) = taken.filter(|(_, labels)| !labels.is_empty()) else {
            let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
            return Vec::new();
        };
        let count = labels.len() as u32 * 2;
        let bytes = u64::from(count) * 8;
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        encoder.resolve_query_set(&set, 0..count, &self.resolve, 0);
        encoder.copy_buffer_to_buffer(&self.resolve, 0, &self.read, 0, bytes);
        gpu.queue.submit([encoder.finish()]);
        self.read
            .slice(..bytes)
            .map_async(wgpu::MapMode::Read, |_| {});
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("the GPU finishes the frame");
        let ticks: Vec<u64> = self
            .read
            .slice(..bytes)
            .get_mapped_range()
            .expect("the timestamps are mapped")
            .as_chunks::<8>()
            .0
            .iter()
            .map(|tick| u64::from_le_bytes(*tick))
            .collect();
        self.read.unmap();
        let period = f64::from(gpu.queue.get_timestamp_period());
        labels
            .into_iter()
            .zip(ticks.as_chunks::<2>().0)
            .map(|(label, [start, end])| (label, end.saturating_sub(*start) as f64 * period / 1e6))
            .collect()
    }
}

/// A device made as the window's Vello makes it (`renderer::GpuGraphics`: Vulkan first on Windows
/// when a window shows a scene; `WGPU_BACKEND`, `WGPU_ADAPTER_NAME` and `WGPU_POWER_PREF` choose
/// as they do for it), with timestamp queries where the adapter has them.
fn window_like_gpu() -> Gpu {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        display: None,
        backends: wgpu::Backends::from_env().unwrap_or(wgpu::Backends::VULKAN),
        flags: wgpu::InstanceFlags::from_build_config().with_env(),
        memory_budget_thresholds: wgpu::MemoryBudgetThresholds::default(),
        backend_options: wgpu::BackendOptions::from_env_or_default(),
    });
    let adapter = pollster::block_on(wgpu::util::initialize_adapter_from_env_or_default(
        &instance, None,
    ))
    .expect("a GPU adapter");
    let wanted = wgpu::Features::CLEAR_TEXTURE
        | wgpu::Features::PIPELINE_CACHE
        | wgpu::Features::SHADER_F16
        | SCENE_FEATURES
        | wgpu::Features::TIMESTAMP_QUERY
        | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS
        | wgpu::Features::TIMESTAMP_QUERY_INSIDE_PASSES;
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: None,
        required_features: adapter.features() & wanted,
        required_limits: wgpu::Limits::default(),
        memory_hints: wgpu::MemoryHints::MemoryUsage,
        ..Default::default()
    }))
    .expect("a GPU device");
    Gpu {
        instance,
        adapter,
        device,
        queue,
    }
}

/// CPU time this process has used, user and kernel, on all its threads (ms).
#[cfg(target_os = "windows")]
fn process_cpu_ms() -> f64 {
    unsafe extern "system" {
        fn GetCurrentProcess() -> isize;
        fn GetProcessTimes(
            process: isize,
            creation: *mut u64,
            exit: *mut u64,
            kernel: *mut u64,
            user: *mut u64,
        ) -> i32;
    }
    let (mut creation, mut exit, mut kernel, mut user) = (0, 0, 0, 0);
    // SAFETY: four FILETIMEs (100 ns units) to write, for the current process's pseudo-handle.
    unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut creation,
            &mut exit,
            &mut kernel,
            &mut user,
        )
    };
    (kernel + user) as f64 / 10_000.0
}

/// CPU time this process has used, user and kernel, on all its threads (ms; Linux clock ticks
/// of 10 ms).
#[cfg(not(target_os = "windows"))]
fn process_cpu_ms() -> f64 {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
    let fields: Vec<&str> = stat
        .rsplit_once(')')
        .map_or(Vec::new(), |(_, rest)| rest.split_whitespace().collect());
    let ticks = |index: usize| {
        fields
            .get(index)
            .and_then(|field| field.parse::<f64>().ok())
    };
    (ticks(11).unwrap_or(0.0) + ticks(12).unwrap_or(0.0)) * 10.0
}

fn round(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}

/// Median (nearest rank), 95th percentile and mean of `values`.
fn summary(mut values: Vec<f64>) -> Value {
    if values.is_empty() {
        return Value::Null;
    }
    values.sort_by(f64::total_cmp);
    let at =
        |q: f64| values[((values.len() as f64 * q).ceil() as usize).clamp(1, values.len()) - 1];
    let mean = values.iter().sum::<f64>() / values.len() as f64;
    json!({"p50": round(at(0.5)), "p95": round(at(0.95)), "mean": round(mean), "n": values.len()})
}

fn megabytes(bytes: f64) -> f64 {
    (bytes / 1048576.0 * 10.0).round() / 10.0
}

/// The process's working set and private bytes now (MB).
fn process_memory() -> Value {
    serde_json::to_value(crate::stats::MemoryStages::default().summary().current)
        .unwrap_or_default()
}

/// What the scene's device allocated, by allocation name (largest first), where its backend
/// reports it.
fn allocator(gpu: &Gpu) -> Value {
    let Some(report) = gpu.device.generate_allocator_report() else {
        return Value::Null;
    };
    let mut named: HashMap<&str, u64> = HashMap::new();
    for allocation in &report.allocations {
        *named.entry(allocation.name.as_str()).or_default() += allocation.size;
    }
    let mut named: Vec<(&str, u64)> = named.into_iter().collect();
    named.sort_by_key(|(_, size)| std::cmp::Reverse(*size));
    json!({
        "allocatedMb": megabytes(report.total_allocated_bytes as f64),
        "reservedMb": megabytes(report.total_reserved_bytes as f64),
        "allocations": report.allocations.len(),
        "largest": named.iter().take(30).map(|(name, size)| json!([name, megabytes(*size as f64)])).collect::<Vec<_>>(),
    })
}

/// Under TARVE_SCENE3D_BENCH_SYNC, tells `mark` and waits for a line from stdin: the GPU is idle.
#[expect(clippy::print_stdout, reason = "the sampler outside reads the mark")]
fn handshake(mark: &str) {
    if std::env::var_os("TARVE_SCENE3D_BENCH_SYNC").is_none() {
        return;
    }
    println!("SCENE3D_BENCH_{mark}");
    let _ = std::io::Write::flush(&mut std::io::stdout());
    let _ = std::io::stdin().read_line(&mut String::new());
}

/// A scene as `scripts/bench-scene3d.ts` wrote it from an example's view.
struct Fixture {
    name: String,
    scene: String,
    size: (u32, u32),
    fps: f64,
    warmup: f64,
    seconds: f64,
    root: Node,
    /// The nodes the view changed in each frame after the first, played in a loop.
    frames: Vec<Vec<Node>>,
    /// The vertices and triangles the view expects its model to tell of (its buffers' sizes).
    model: Option<(u64, u64)>,
}

impl Fixture {
    fn read(path: &std::ffi::OsStr) -> Self {
        let fixture: Value = serde_json::from_slice(&std::fs::read(path).expect("the fixture"))
            .expect("the fixture's JSON");
        let size = (
            fixture["size"][0].as_u64().expect("size") as u32,
            fixture["size"][1].as_u64().expect("size") as u32,
        );
        let scene = fixture["scene"]["id"]
            .as_str()
            .expect("the scene's id")
            .to_string();
        let mut scene_node = fixture["scene"].clone();
        scene_node["style"] = json!({"width": size.0, "height": size.1});
        let root = serde_json::from_value(json!({
            "id": "root", "kind": "window", "style": {"width": size.0, "height": size.1},
            "children": [scene_node],
        }))
        .expect("the scene's nodes");
        let frames = fixture["frames"]
            .as_array()
            .map(|frames| {
                frames
                    .iter()
                    .map(|nodes| serde_json::from_value(nodes.clone()).expect("a frame's nodes"))
                    .collect()
            })
            .unwrap_or_default();
        Self {
            name: fixture["name"].as_str().unwrap_or("scene").to_string(),
            scene,
            size,
            fps: fixture["fps"].as_f64().unwrap_or(60.0),
            warmup: fixture["warmup"].as_f64().unwrap_or(4.0),
            seconds: fixture["seconds"].as_f64().unwrap_or(6.0),
            root,
            frames,
            model: fixture["model"]["vertices"]
                .as_u64()
                .zip(fixture["model"]["triangles"].as_u64()),
        }
    }
}

/// What the measured frames recorded.
#[derive(Default)]
struct Frames {
    apply: Vec<f64>,
    sync: Vec<f64>,
    render: Vec<f64>,
    scene: Vec<f64>,
    rendered: usize,
    /// Each compute pass's GPU time per frame, by label.
    compute: BTreeMap<String, Vec<f64>>,
    compute_total: Vec<f64>,
    /// Bevy's render diagnostics per frame, by path (`render/<span>/elapsed_gpu`, `elapsed_cpu`).
    bevy: BTreeMap<String, Vec<f64>>,
    /// Bevy's top-level spans' GPU time, summed per frame it rendered.
    bevy_total: Vec<f64>,
}

impl Frames {
    /// Takes the render diagnostics Bevy stored since `seen`: each batch (one rendered frame) is
    /// stored at one time.
    fn take_bevy(&mut self, store: &DiagnosticsStore, seen: &mut HashMap<String, Instant>) {
        let mut totals: HashMap<Instant, f64> = HashMap::new();
        for diagnostic in store.iter() {
            let path = diagnostic.path().as_str();
            if !path.starts_with("render/") {
                continue;
            }
            let Some(measurement) = diagnostic.measurement() else {
                continue;
            };
            if seen.get(path) == Some(&measurement.time) {
                continue;
            }
            seen.insert(path.to_string(), measurement.time);
            self.bevy
                .entry(path.to_string())
                .or_default()
                .push(measurement.value);
            if path.ends_with("/elapsed_gpu") && path.matches('/').count() == 2 {
                *totals.entry(measurement.time).or_default() += measurement.value;
            }
        }
        self.bevy_total.extend(totals.into_values());
    }
}

#[test]
#[ignore]
#[expect(clippy::print_stdout, reason = "benchmark: its output is the result")]
fn measure_scene() {
    let Some(path) = std::env::var_os("TARVE_SCENE3D_BENCH") else {
        return;
    };
    let fixture = Fixture::read(&path);
    let memory_before = process_memory();
    let video_before = crate::stats::process_video_memory();
    let gpu = window_like_gpu();
    let info = gpu.adapter.get_info();
    let features = gpu.device.features();
    let timed = std::env::var_os("TARVE_SCENE3D_TIMESTAMPS").is_none_or(|value| value != "0");
    let timestamps = timed && features.contains(wgpu::Features::TIMESTAMP_QUERY);
    if timestamps {
        *TIMER.lock().unwrap_or_else(PoisonError::into_inner) = Some(Timer {
            set: gpu.device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("tarve-bench-passes"),
                ty: wgpu::QueryType::Timestamp,
                count: TIMESTAMPS,
            }),
            labels: Vec::new(),
        });
    }
    let readback = Readback::new(&gpu.device);
    RENDER_DIAGNOSTICS.store(timed, Ordering::Relaxed);
    let setup = setup();
    let mut world = world::World::with_setup(&gpu, &Fault::default(), setup);
    RENDER_DIAGNOSTICS.store(false, Ordering::Relaxed);
    let mut tree = Tree::new(fixture.root.clone());
    tree.compute(fixture.size.0 as f32, fixture.size.1 as f32)
        .unwrap();
    let mut events = Vec::new();
    let mut loaded = fixture.model.is_none();
    let deadline = Instant::now() + Duration::from_secs(60);
    world.sync(&tree, &fixture.scene);
    world.resize(fixture.size);
    while !loaded {
        world.render();
        let _ = readback.take(&gpu);
        for event in world.take_events() {
            if event["event"] == "loaded" {
                loaded = true;
                let told = (event["vertices"].as_u64(), event["triangles"].as_u64());
                assert_eq!(
                    fixture
                        .model
                        .map(|(vertices, triangles)| (Some(vertices), Some(triangles))),
                    Some(told),
                    "the fixture's buffers are sized for the model as it loads"
                );
            }
            events.push(event);
        }
        assert!(
            Instant::now() < deadline,
            "the model never loaded: {events:?}"
        );
    }
    let period = Duration::from_secs_f64(1.0 / fixture.fps);
    let warmup = (fixture.warmup * fixture.fps).round() as usize;
    let measured = (fixture.seconds * fixture.fps).round() as usize;
    let mut frames = Frames::default();
    let mut seen = HashMap::new();
    let mut cpu_start = 0.0;
    #[cfg(target_os = "windows")]
    let mut sampler = None;
    // Frames are paced from here, and again from the measured frames' start.
    let (mut start, mut first) = (Instant::now(), 0);
    for frame in 0..warmup + measured {
        let measuring = frame >= warmup;
        if frame == warmup {
            handshake("START");
            (start, first) = (Instant::now(), frame);
            frames = Frames::default();
            cpu_start = process_cpu_ms();
            #[cfg(target_os = "windows")]
            if std::env::var_os("TARVE_SCENE3D_PROFILE").is_some() {
                sampler = Some(crate::profiler::Sampler::start());
            }
        }
        let due = start + period * (frame - first) as u32;
        if let Some(wait) = due.checked_duration_since(Instant::now()) {
            std::thread::sleep(wait);
        }
        let patch = (!fixture.frames.is_empty())
            .then(|| fixture.frames[frame % fixture.frames.len()].clone())
            .filter(|nodes| !nodes.is_empty());
        let started = Instant::now();
        if let Some(nodes) = patch {
            tree.patch(nodes).unwrap();
        }
        let applied = Instant::now();
        world.sync(&tree, &fixture.scene);
        let synced = Instant::now();
        let rendered = world.wants_render();
        if rendered {
            world.render();
        }
        let done = Instant::now();
        events.extend(
            world
                .take_events()
                .into_iter()
                .filter(|event| event["event"] == "error"),
        );
        let passes = readback.take(&gpu);
        let store = world.bevy_world().resource::<DiagnosticsStore>();
        frames.take_bevy(store, &mut seen);
        if !measuring {
            continue;
        }
        let ms = |from: Instant, to: Instant| to.duration_since(from).as_secs_f64() * 1000.0;
        frames.apply.push(ms(started, applied));
        frames.sync.push(ms(applied, synced));
        frames.render.push(ms(synced, done));
        frames.scene.push(ms(applied, done));
        frames.rendered += usize::from(rendered);
        if !passes.is_empty() {
            frames
                .compute_total
                .push(passes.iter().map(|(_, ms)| ms).sum());
        }
        for (label, ms) in passes {
            frames.compute.entry(label).or_default().push(ms);
        }
    }
    let cpu = process_cpu_ms() - cpu_start;
    handshake("END");
    #[cfg(target_os = "windows")]
    if let Some(sampler) = sampler {
        let top = std::env::var("TOP")
            .ok()
            .and_then(|top| top.parse().ok())
            .unwrap_or(40);
        sampler.report(top);
    }
    *TIMER.lock().unwrap_or_else(PoisonError::into_inner) = None;
    let result = json!({
        "name": fixture.name,
        "adapter": {
            "name": info.name, "backend": format!("{:?}", info.backend),
            "type": format!("{:?}", info.device_type), "driver": info.driver, "driverInfo": info.driver_info,
        },
        "timestamps": {
            "enabled": timed,
            "passes": timestamps,
            "insidePasses": features.contains(wgpu::Features::TIMESTAMP_QUERY_INSIDE_PASSES),
            "insideEncoders": features.contains(wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS),
        },
        "setup": {
            "gpuClustering": setup.gpu_clustering,
            "multiThreadedFrom": setup.multi_threaded_from,
            "multiThreaded": world.multi_threaded(),
        },
        "size": [fixture.size.0, fixture.size.1],
        "fps": fixture.fps,
        "frames": measured,
        "rendered": frames.rendered,
        "patchedFrames": fixture.frames.iter().filter(|nodes| !nodes.is_empty()).count(),
        "cpu": {
            "apply": summary(frames.apply),
            "sync": summary(frames.sync),
            "render": summary(frames.render),
            "scene": summary(frames.scene),
            "processPerFrame": round(cpu / measured as f64),
        },
        "gpu": {
            "compute": frames.compute.into_iter().map(|(label, values)| (label, summary(values))).collect::<serde_json::Map<_, _>>(),
            "computeTotal": summary(frames.compute_total),
            "bevy": frames.bevy.into_iter().map(|(path, values)| (path, summary(values))).collect::<serde_json::Map<_, _>>(),
            "bevyTotal": summary(frames.bevy_total),
        },
        "memory": {
            "before": memory_before,
            "after": process_memory(),
            "videoBeforeMb": video_before.map(megabytes),
            "videoAfterMb": crate::stats::process_video_memory().map(megabytes),
            "allocator": allocator(&gpu),
        },
        "errors": events.iter().filter(|event| event["event"] == "error").collect::<Vec<_>>(),
    });
    println!("SCENE3D_BENCH {result}");
}

/// `count` spinning boxes in rows of 100 under a directional light, as
/// `tests::measure_ten_thousand_instances` shows 10,000, in a scene of `size`: `count` meshes.
fn spinning_boxes(count: usize, size: (u32, u32)) -> Tree {
    let copies: Vec<f64> = (0..count)
        .flat_map(|i| {
            let (x, y) = ((i % 100) as f64 * 0.3 - 15.0, (i / 100) as f64 * 0.3 - 15.0);
            [x, y, 0.0, 0.0, 0.0, 0.0, 1.0]
        })
        .collect();
    let root: Node = serde_json::from_value(json!({
        "id": "root", "kind": "window", "style": {"width": size.0, "height": size.1},
        "children": [{
            "id": "scene", "kind": "scene", "style": {"width": size.0, "height": size.1},
            "children": [
                {"id": "camera", "kind": "camera", "scene3d": {"position": [0, 0, 40]}},
                {"id": "sun", "kind": "light", "scene3d": {"type": "directional", "position": [1, 2, 3]}},
                {"id": "dots", "kind": "instances", "scene3d": {
                    "geometry": {"type": "box", "size": [0.2, 0.2, 0.2]}, "spin": [0, 0.5, 0],
                    "instances": copies,
                }},
            ],
        }],
    }))
    .expect("the scene's nodes");
    let mut tree = Tree::new(root);
    tree.compute(size.0 as f32, size.1 as f32).unwrap();
    tree
}

/// What a scene of each size (TARVE_SCENE3D_SWEEP: counts of `spinning_boxes`, comma-separated)
/// costs per frame with Bevy's schedules on the calling thread and on its thread pool, frames
/// paced at 60 per second on a device made as the window's: the process's CPU time across its
/// threads, and the render's time on the calling thread, alone and until the GPU finished it.
/// Where the pool starts to pay is `world::MULTI_THREADED_FROM`:
///
/// cargo test --release --lib scene3d::bench::sweep_executors -- --ignored --nocapture
#[test]
#[ignore]
#[expect(clippy::print_stdout, reason = "benchmark: its output is the result")]
fn sweep_executors() {
    let counts: Vec<usize> = std::env::var("TARVE_SCENE3D_SWEEP").map_or_else(
        |_| {
            vec![
                100, 250, 500, 1_000, 2_000, 3_000, 4_000, 5_000, 7_500, 10_000,
            ]
        },
        |counts| {
            counts
                .split(',')
                .map(|count| count.trim().parse().expect("a count of boxes"))
                .collect()
        },
    );
    let gpu = window_like_gpu();
    let size = (1280, 720);
    let period = Duration::from_secs_f64(1.0 / 60.0);
    let (warmup, measured) = (60, 240);
    for count in counts {
        let tree = spinning_boxes(count, size);
        for (executor, multi_threaded_from) in [("calling thread", usize::MAX), ("pool", 0)] {
            let setup = world::Setup {
                multi_threaded_from,
                ..setup()
            };
            let mut world = world::World::with_setup(&gpu, &Fault::default(), setup);
            world.sync(&tree, "scene");
            world.resize(size);
            let (mut render, mut finished) = (Vec::new(), Vec::new());
            let mut cpu_start = 0.0;
            let (mut start, mut first) = (Instant::now(), 0);
            for frame in 0..warmup + measured {
                if frame == warmup {
                    (start, first) = (Instant::now(), frame);
                    cpu_start = process_cpu_ms();
                }
                let due = start + period * (frame - first) as u32;
                if let Some(wait) = due.checked_duration_since(Instant::now()) {
                    std::thread::sleep(wait);
                }
                let started = Instant::now();
                world.render();
                let rendered = Instant::now();
                let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
                if frame >= warmup {
                    let ms = |to: Instant| to.duration_since(started).as_secs_f64() * 1000.0;
                    render.push(ms(rendered));
                    finished.push(ms(Instant::now()));
                }
            }
            let cpu = process_cpu_ms() - cpu_start;
            assert_eq!(world.multi_threaded(), multi_threaded_from == 0);
            let errors: Vec<_> = world
                .take_events()
                .into_iter()
                .filter(|event| event["event"] == "error")
                .collect();
            assert!(errors.is_empty(), "{errors:?}");
            let result = json!({
                "meshes": count,
                "executor": executor,
                "frames": measured,
                "processCpuPerFrame": round(cpu / measured as f64),
                "render": summary(render),
                "renderUntilGpuFinished": summary(finished),
            });
            println!("SCENE3D_SWEEP {result}");
        }
    }
}
