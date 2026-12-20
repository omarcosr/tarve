//! Time to draw each frame of the fixtures (`tarve_lottie_render`'s work: velato's evaluation,
//! vello_cpu's rasterization, unpremultiplication), single-threaded as the plugin draws.
//! cargo run --release --example bench --manifest-path plugins/lottie/native/Cargo.toml -- [size] [rounds]
#![expect(clippy::print_stdout, reason = "the bench's report")]

use std::time::Instant;
use tarve_plugin_lottie::{Animation, Fit, OpenOptions};

fn main() {
    let mut args = std::env::args().skip(1);
    let size: u32 = args.next().map_or(256, |value| value.parse().unwrap());
    let rounds: usize = args.next().map_or(3, |value| value.parse().unwrap());
    let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures");
    let mut files: Vec<_> = std::fs::read_dir(&fixtures)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.extension()
                .is_some_and(|ext| ext == "json" || ext == "lottie")
        })
        .collect();
    files.sort();
    println!("fixture\tsize\tframes\tmean_ms\tp95_ms\tmax_ms");
    for path in files {
        let name = path.file_name().unwrap().to_string_lossy();
        let source = std::fs::read(&path).unwrap();
        let mut animation = Animation::open(&source, &OpenOptions::default()).unwrap();
        let [first, end, ..] = animation.info();
        let mut out = vec![0; (size * size * 4) as usize];
        // One unmeasured pass: the context and its buffers grow to the animation's needs.
        let mut frame = first;
        while frame < end {
            animation
                .render(frame, size, size, Fit::Contain, &mut out)
                .unwrap();
            frame += 1.0;
        }
        let mut times = Vec::new();
        for _ in 0..rounds {
            let mut frame = first;
            while frame < end {
                let start = Instant::now();
                animation
                    .render(frame, size, size, Fit::Contain, &mut out)
                    .unwrap();
                times.push(start.elapsed().as_secs_f64() * 1000.0);
                frame += 1.0;
            }
        }
        times.sort_by(f64::total_cmp);
        let mean = times.iter().sum::<f64>() / times.len() as f64;
        let p95 = times[(times.len() * 95 / 100).min(times.len() - 1)];
        println!(
            "{name}\t{size}\t{}\t{mean:.3}\t{p95:.3}\t{:.3}",
            times.len() / rounds,
            times.last().unwrap()
        );
    }
}
