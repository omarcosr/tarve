//! Which device and mode an open request gets.

use crate::types::{Device, Error, ErrorCode, Mode, OpenRequest, PixelFormat, Result};

/// What an open request without a size or frame rate gets.
pub const DEFAULT_WIDTH: u32 = 1280;
pub const DEFAULT_HEIGHT: u32 = 720;
pub const DEFAULT_FPS: f64 = 30.0;

/// The requested device; else the first facing the preferred way, else the first (a desktop with
/// only a webcam opens it for `back`: the session says how it really faces).
pub fn device<'a>(devices: &'a [Device], request: &OpenRequest) -> Result<&'a Device> {
    if let Some(id) = &request.device {
        return devices
            .iter()
            .find(|device| &device.id == id)
            .ok_or_else(|| Error::new(ErrorCode::NotFound, format!("no camera with id {id}")));
    }
    request
        .facing
        .and_then(|facing| devices.iter().find(|device| device.facing == facing))
        .or_else(|| devices.first())
        .ok_or_else(|| Error::new(ErrorCode::NotFound, "no camera found"))
}

/// Decoding and converting a format costs CPU: at the same size and rate the cheapest wins.
fn pixel_cost(pixel: PixelFormat) -> f64 {
    match pixel {
        PixelFormat::Nv12 => 0.0,
        #[cfg(any(target_os = "linux", target_os = "android"))]
        PixelFormat::Yuv420 => 0.0,
        PixelFormat::Yuyv => 0.05,
        #[cfg(target_os = "linux")]
        PixelFormat::Bgrx | PixelFormat::Rgb24 => 0.1,
        PixelFormat::Mjpeg => 0.15,
    }
}

/// The mode closest to `width`×`height` at `fps`: the size first (one smaller than asked for costs
/// more than one larger), then a rate below the one asked for (much more than one above), then the
/// pixel format's decoding cost. A size given alone keeps its aspect ratio's other side free.
pub fn mode(
    modes: &[Mode],
    width: Option<u32>,
    height: Option<u32>,
    fps: Option<f64>,
) -> Option<Mode> {
    let (want_w, want_h) = match (width, height) {
        (Some(w), Some(h)) => (f64::from(w.max(1)), f64::from(h.max(1))),
        (Some(w), None) => (f64::from(w.max(1)), f64::from(w.max(1)) * 9.0 / 16.0),
        (None, Some(h)) => (f64::from(h.max(1)) * 16.0 / 9.0, f64::from(h.max(1))),
        (None, None) => (f64::from(DEFAULT_WIDTH), f64::from(DEFAULT_HEIGHT)),
    };
    let aspect_matters = width.is_some() && height.is_some() || width.is_none() && height.is_none();
    let want_fps = fps.unwrap_or(DEFAULT_FPS).max(1.0);
    let cost = |mode: &Mode| {
        let (w, h) = (f64::from(mode.width), f64::from(mode.height));
        let mut size = ((w * h) / (want_w * want_h)).ln().abs();
        if aspect_matters {
            size += 2.0 * ((w / h) / (want_w / want_h)).ln().abs();
        }
        if w + 0.5 < want_w || h + 0.5 < want_h {
            size += 0.5;
        }
        let rate = if mode.fps + 0.5 < want_fps {
            4.0 * (want_fps - mode.fps) / want_fps
        } else {
            0.25 * (mode.fps - want_fps).max(0.0) / want_fps
        };
        size + rate + pixel_cost(mode.pixel)
    };
    modes
        .iter()
        .copied()
        .min_by(|a, b| cost(a).total_cmp(&cost(b)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Facing;

    fn m(width: u32, height: u32, fps: f64, pixel: PixelFormat) -> Mode {
        Mode {
            width,
            height,
            fps,
            pixel,
        }
    }

    #[test]
    fn exact_size_and_rate_win() {
        let modes = [
            m(640, 480, 30.0, PixelFormat::Yuyv),
            m(1280, 720, 30.0, PixelFormat::Nv12),
            m(1920, 1080, 30.0, PixelFormat::Nv12),
        ];
        assert_eq!(
            mode(&modes, Some(1920), Some(1080), Some(30.0)),
            Some(modes[2])
        );
        assert_eq!(mode(&modes, None, None, None), Some(modes[1]));
        assert_eq!(mode(&modes, Some(640), Some(480), None), Some(modes[0]));
    }

    #[test]
    fn uncompressed_wins_at_the_same_size_and_rate() {
        let modes = [
            m(1280, 720, 30.0, PixelFormat::Mjpeg),
            m(1280, 720, 30.0, PixelFormat::Yuyv),
            m(1280, 720, 30.0, PixelFormat::Nv12),
        ];
        assert_eq!(
            mode(&modes, Some(1280), Some(720), Some(30.0))
                .unwrap()
                .pixel,
            PixelFormat::Nv12
        );
    }

    #[test]
    fn a_full_rate_mjpeg_beats_a_slow_uncompressed_mode() {
        // UVC webcams: 1080p as YUYV only at 5 fps, MJPEG at 30.
        let modes = [
            m(1920, 1080, 5.0, PixelFormat::Yuyv),
            m(1920, 1080, 30.0, PixelFormat::Mjpeg),
            m(1280, 720, 10.0, PixelFormat::Yuyv),
        ];
        assert_eq!(
            mode(&modes, Some(1920), Some(1080), Some(30.0)),
            Some(modes[1])
        );
    }

    #[test]
    fn a_larger_size_beats_a_smaller_one_equally_far() {
        let modes = [
            m(960, 540, 30.0, PixelFormat::Nv12),
            m(1600, 900, 30.0, PixelFormat::Nv12),
        ];
        // 1200x675: 960x540 is nearer in area (0.64x against 1.78x) but smaller than asked for.
        assert_eq!(mode(&modes, Some(1200), Some(675), None), Some(modes[1]));
    }

    #[test]
    fn devices_by_id_else_the_preferred_facing_else_the_first() {
        let device = |id: &str, facing| Device::with_modes(id.into(), id.into(), facing, 0, vec![]);
        let devices = [device("a", Facing::Back), device("b", Facing::Front)];
        let request = |device: Option<&str>, facing| OpenRequest {
            device: device.map(String::from),
            facing,
            ..Default::default()
        };
        assert_eq!(
            super::device(&devices, &request(Some("b"), None))
                .unwrap()
                .id,
            "b"
        );
        assert_eq!(
            super::device(&devices, &request(None, Some(Facing::Front)))
                .unwrap()
                .id,
            "b"
        );
        assert_eq!(
            super::device(&devices, &request(None, None)).unwrap().id,
            "a"
        );
        assert_eq!(
            super::device(&devices, &request(Some("z"), None))
                .unwrap_err()
                .code,
            ErrorCode::NotFound
        );
        // A preference: no external camera, so the first.
        assert_eq!(
            super::device(&devices, &request(None, Some(Facing::External)))
                .unwrap()
                .id,
            "a"
        );
        // A desktop with only a webcam, asked for the back camera.
        assert_eq!(
            super::device(
                &[device("usb", Facing::External)],
                &request(None, Some(Facing::Back))
            )
            .unwrap()
            .id,
            "usb"
        );
        assert_eq!(
            super::device(&[], &request(None, Some(Facing::Back)))
                .unwrap_err()
                .code,
            ErrorCode::NotFound
        );
    }
}
