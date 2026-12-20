//! Two cameras that need no hardware (tests, demos on machines without a camera): NV12 frames of
//! four coloured quadrants as they stand upright (red, green / blue, white), drawn turned the way
//! the sensor's orientation says, with a black bar crossing the white quadrant every second.

use crate::backend::{Backend, Capture};
use crate::convert::{Image, Planes, Range};
use crate::session::{Presenters, Shared};
use crate::types::{Device, Facing, Mode, Permission, PixelFormat, Result};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub struct Fake;

/// Studio-range BT.601 YUV of the quadrants, in upright order, and of the bar.
pub const QUADRANTS: [[u8; 3]; 4] = [
    [81, 90, 240],
    [145, 54, 34],
    [41, 240, 110],
    [235, 128, 128],
];
const BAR: [u8; 3] = [16, 128, 128];

fn modes() -> Vec<Mode> {
    let mode = |width, height, fps| Mode {
        width,
        height,
        fps,
        pixel: PixelFormat::Nv12,
    };
    vec![
        mode(1920, 1080, 30.0),
        mode(1280, 720, 30.0),
        mode(1280, 720, 15.0),
        mode(640, 480, 30.0),
    ]
}

impl Backend for Fake {
    fn name(&self) -> &'static str {
        "fake"
    }

    fn list(&self) -> Result<Vec<Device>> {
        Ok(vec![
            Device::with_modes(
                "fake:front".into(),
                "Fake front camera".into(),
                Facing::Front,
                0,
                modes(),
            ),
            // Mounted as phones mount their back sensor: its picture turns 90° to stand upright.
            Device::with_modes(
                "fake:back".into(),
                "Fake back camera".into(),
                Facing::Back,
                90,
                modes(),
            ),
        ])
    }

    fn permission(&self, _request: bool) -> Result<Permission> {
        Ok(Permission::Granted)
    }

    fn recording(&self) -> bool {
        false
    }

    fn open(
        &self,
        device: &Device,
        mode: Mode,
        session: &dyn Fn(Mode) -> Arc<Shared>,
    ) -> Result<Box<dyn Capture>> {
        let shared = session(mode);
        let orientation = device.orientation;
        let thread = std::thread::Builder::new()
            .name("tarve-camera-fake".into())
            .spawn({
                let shared = shared.clone();
                move || run(&shared, mode, orientation)
            })
            .map_err(|error| crate::types::Error::failed(error.to_string()))?;
        Ok(Box::new(FakeCapture {
            shared,
            thread: Some(thread),
        }))
    }
}

struct FakeCapture {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Capture for FakeCapture {}

impl Drop for FakeCapture {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Which upright quadrant (0-3) the sensor pixel (x, y) of a `width`×`height` picture turned
/// `orientation` degrees clockwise falls in, and its upright column as a fraction of the width.
fn upright(x: u32, y: u32, width: u32, height: u32, orientation: u32) -> (usize, f64) {
    let (ux, uy, uw, uh) = match orientation {
        90 => (height - 1 - y, x, height, width),
        180 => (width - 1 - x, height - 1 - y, width, height),
        270 => (y, width - 1 - x, height, width),
        _ => (x, y, width, height),
    };
    let quadrant = usize::from(ux >= uw / 2) + 2 * usize::from(uy >= uh / 2);
    (quadrant, f64::from(ux) / f64::from(uw))
}

/// The color of sensor pixel (x, y) with the bar at `bar` (0..1 of the upright width).
fn color(x: u32, y: u32, width: u32, height: u32, orientation: u32, bar: f64) -> [u8; 3] {
    let (quadrant, at) = upright(x, y, width, height, orientation);
    if quadrant == 3 && (at - bar).abs() < 0.02 {
        BAR
    } else {
        QUADRANTS[quadrant]
    }
}

/// The frame's planes for bar position `bar`.
fn paint(y: &mut [u8], uv: &mut [u8], width: u32, height: u32, orientation: u32, bar: f64) {
    for row in 0..height {
        for col in 0..width {
            let color = color(col, row, width, height, orientation, bar);
            y[(row * width + col) as usize] = color[0];
            if row % 2 == 0 && col % 2 == 0 {
                let index = ((row / 2) * width + col) as usize;
                uv[index] = color[1];
                uv[index + 1] = color[2];
            }
        }
    }
}

/// Moves the bar from `from` to `to`: only the luma of the two stripes changes (the bar and the
/// white quadrant share their chroma), so a moving frame costs a few thousand pixels, not all.
fn move_bar(y: &mut [u8], width: u32, height: u32, orientation: u32, from: f64, to: f64) {
    let (uw, uh) = if orientation % 180 == 90 {
        (height, width)
    } else {
        (width, height)
    };
    for bar in [from, to] {
        let x0 = ((bar - 0.03) * f64::from(uw)).floor().max(0.0) as u32;
        let x1 = (((bar + 0.03) * f64::from(uw)).ceil() as u32).min(uw);
        for uy in uh / 2..uh {
            for ux in x0..x1 {
                let (sx, sy) = match orientation {
                    90 => (uy, height - 1 - ux),
                    180 => (width - 1 - ux, height - 1 - uy),
                    270 => (width - 1 - uy, ux),
                    _ => (ux, uy),
                };
                y[(sy * width + sx) as usize] = color(sx, sy, width, height, orientation, to)[0];
            }
        }
    }
}

fn run(shared: &Shared, mode: Mode, orientation: u32) {
    let (width, height) = (mode.width, mode.height);
    let mut y = vec![0u8; (width * height) as usize];
    let mut uv = vec![0u8; (width * height.div_ceil(2)) as usize];
    let mut presenters = Presenters::default();
    let period = Duration::from_secs_f64(1.0 / mode.fps.max(1.0));
    let start = Instant::now();
    let mut next = start;
    let step = |elapsed: Duration| 0.55 + 0.04 * ((elapsed.as_millis() / 100) % 10) as f64;
    let mut painted_bar = step(Duration::ZERO);
    paint(&mut y, &mut uv, width, height, orientation, painted_bar);
    while !shared.stop.load(Ordering::Acquire) {
        // The bar crosses the white quadrant (the upright right half) once a second, in 10 steps.
        let bar = step(start.elapsed());
        if bar != painted_bar {
            move_bar(&mut y, width, height, orientation, painted_bar, bar);
            painted_bar = bar;
        }
        let image = Image {
            width,
            height,
            planes: Planes::Nv12 {
                y: &y,
                y_stride: width as usize,
                uv: &uv,
                uv_stride: width as usize,
            },
            range: Range::Limited,
        };
        shared.frame(&image, &mut presenters);
        next += period;
        let now = Instant::now();
        if next > now {
            std::thread::sleep(next - now);
        } else {
            next = now;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::{Order, Placement, Scaler, Target};
    use crate::session::upright_rotation;

    /// RGB at the centres of the upright quadrants once the preview turns the picture.
    fn upright_colors(orientation: u32) -> Vec<[u8; 3]> {
        let (width, height) = (64u32, 32u32);
        let mut y = vec![0; (width * height) as usize];
        let mut uv = vec![0; (width * height / 2) as usize];
        paint(&mut y, &mut uv, width, height, orientation, 0.75);
        let image = Image {
            width,
            height,
            planes: Planes::Nv12 {
                y: &y,
                y_stride: 64,
                uv: &uv,
                uv_stride: 64,
            },
            range: Range::Limited,
        };
        let rotation = upright_rotation(orientation, Facing::Back, 0);
        let (tw, th) = if rotation % 180 == 90 {
            (height, width)
        } else {
            (width, height)
        };
        let mut out = vec![0; (tw * th * 4) as usize];
        let mut target = Target {
            data: &mut out,
            width: tw,
            height: th,
            stride: tw as usize * 4,
            order: Order::Rgba,
        };
        Scaler::default().draw(
            &image,
            Placement {
                rotation,
                ..Placement::IDENTITY
            },
            &mut target,
        );
        [(1, 1), (3, 1), (1, 3), (3, 3)]
            .iter()
            .map(|&(qx, qy)| {
                let at = ((qy * th / 4) * tw + qx * tw / 4 - tw / 8) as usize * 4;
                [out[at], out[at + 1], out[at + 2]]
            })
            .collect()
    }

    #[test]
    fn moving_the_bar_repaints_as_a_full_paint_would() {
        for orientation in [0, 90, 180, 270] {
            let (width, height) = (40u32, 30u32);
            let mut moved = vec![0; (width * height) as usize];
            let mut uv = vec![0; (width * height / 2) as usize];
            paint(&mut moved, &mut uv, width, height, orientation, 0.59);
            move_bar(&mut moved, width, height, orientation, 0.59, 0.87);
            let mut fresh = vec![0; moved.len()];
            paint(&mut fresh, &mut uv, width, height, orientation, 0.87);
            assert_eq!(moved, fresh, "orientation {orientation}");
        }
    }

    #[test]
    fn quadrants_stand_upright_once_turned() {
        for orientation in [0, 90, 180, 270] {
            let colors = upright_colors(orientation);
            let near = |actual: [u8; 3], expected: [u8; 3]| {
                actual.iter().zip(expected).all(|(a, e)| a.abs_diff(e) <= 3)
            };
            assert!(
                near(colors[0], [255, 0, 0]),
                "{orientation}: top left {:?}",
                colors[0]
            );
            assert!(
                near(colors[1], [0, 255, 0]) || colors[1][1] > 240 && colors[1][0] < 10,
                "{orientation}: top right {:?}",
                colors[1]
            );
            assert!(
                near(colors[2], [0, 0, 255]) || colors[2][2] > 240 && colors[2][0] < 10,
                "{orientation}: bottom left {:?}",
                colors[2]
            );
            assert!(
                near(colors[3], [255, 255, 255]),
                "{orientation}: bottom right {:?}",
                colors[3]
            );
        }
    }
}
