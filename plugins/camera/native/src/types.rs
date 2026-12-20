//! What the C ABI exchanges as JSON, and the errors it reports.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Facing {
    Front,
    Back,
    External,
    Unknown,
}

/// A camera's pixel layout as it delivers it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelFormat {
    Nv12,
    // Camera2 streams YUV_420_888 only.
    #[cfg_attr(target_os = "android", allow(dead_code))]
    Yuyv,
    #[cfg_attr(target_os = "android", allow(dead_code))]
    Mjpeg,
    /// Android's YUV_420_888 (planes with a pixel stride).
    #[cfg(any(target_os = "linux", target_os = "android"))]
    Yuv420,
    #[cfg(target_os = "linux")]
    Bgrx,
    #[cfg(target_os = "linux")]
    Rgb24,
}

impl PixelFormat {
    pub fn name(self) -> &'static str {
        match self {
            PixelFormat::Nv12 => "nv12",
            PixelFormat::Yuyv => "yuyv",
            PixelFormat::Mjpeg => "mjpeg",
            #[cfg(any(target_os = "linux", target_os = "android"))]
            PixelFormat::Yuv420 => "yuv420",
            #[cfg(target_os = "linux")]
            PixelFormat::Bgrx => "bgrx",
            #[cfg(target_os = "linux")]
            PixelFormat::Rgb24 => "rgb24",
        }
    }
}

/// One way a camera can stream: a size, a frame rate and a pixel format.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mode {
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub pixel: PixelFormat,
}

/// A size and pixel format with the frame rates the camera offers for it.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Format {
    pub width: u32,
    pub height: u32,
    pub fps: Vec<f64>,
    #[serde(rename = "pixelFormat")]
    pub pixel_format: &'static str,
}

#[derive(Clone, Debug, Serialize)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub facing: Facing,
    /// Clockwise degrees the sensor's picture turns to stand upright on the device held naturally.
    pub orientation: u32,
    pub formats: Vec<Format>,
    #[serde(skip)]
    pub modes: Vec<Mode>,
}

impl Device {
    /// The listed formats from its modes: one entry per size and pixel format, frame rates descending.
    pub fn with_modes(
        id: String,
        name: String,
        facing: Facing,
        orientation: u32,
        mut modes: Vec<Mode>,
    ) -> Device {
        modes.sort_by(|a, b| {
            (b.width * b.height)
                .cmp(&(a.width * a.height))
                .then(b.width.cmp(&a.width))
                .then(a.pixel.name().cmp(b.pixel.name()))
                .then(b.fps.total_cmp(&a.fps))
        });
        modes.dedup();
        let mut formats: Vec<Format> = Vec::new();
        for mode in &modes {
            let fps = (mode.fps * 100.0).round() / 100.0;
            match formats.last_mut() {
                Some(last)
                    if last.width == mode.width
                        && last.height == mode.height
                        && last.pixel_format == mode.pixel.name() =>
                {
                    if !last.fps.contains(&fps) {
                        last.fps.push(fps);
                    }
                }
                _ => formats.push(Format {
                    width: mode.width,
                    height: mode.height,
                    fps: vec![fps],
                    pixel_format: mode.pixel.name(),
                }),
            }
        }
        Device {
            id,
            name,
            facing,
            orientation,
            formats,
            modes,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
pub struct OpenRequest {
    pub device: Option<String>,
    pub facing: Option<Facing>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<f64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct SessionInfo {
    pub session: u32,
    pub device: String,
    pub name: String,
    pub facing: Facing,
    pub orientation: u32,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    #[serde(rename = "pixelFormat")]
    pub pixel_format: &'static str,
    /// Whether `camera_record_start` can record on this platform.
    pub recording: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ErrorCode {
    /// The user or the system refused camera access.
    Permission,
    NotFound,
    /// Another app holds the camera.
    Busy,
    Unsupported,
    Failed,
}

#[derive(Clone, Debug, Serialize)]
pub struct Error {
    pub code: ErrorCode,
    #[serde(rename = "error")]
    pub message: String,
}

impl Error {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Error {
        Error {
            code,
            message: message.into(),
        }
    }

    pub fn failed(message: impl Into<String>) -> Error {
        Error::new(ErrorCode::Failed, message)
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Permission {
    Granted,
    /// Android asks through the core's permission flow instead.
    #[cfg(not(target_os = "android"))]
    Denied,
    /// Only the camera portal asks the user later; the other backends know at once.
    #[cfg(target_os = "linux")]
    Prompt,
}

#[derive(Clone, Debug, Serialize)]
pub struct Recording {
    pub path: String,
    pub frames: u64,
    #[serde(rename = "durationMs")]
    pub duration_ms: f64,
    pub width: u32,
    pub height: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_group_modes_by_size_and_pixel_format() {
        let mode = |width, height, fps, pixel| Mode {
            width,
            height,
            fps,
            pixel,
        };
        let device = Device::with_modes(
            "a".into(),
            "A".into(),
            Facing::Front,
            0,
            vec![
                mode(640, 480, 30.0, PixelFormat::Yuyv),
                mode(1280, 720, 15.0, PixelFormat::Nv12),
                mode(1280, 720, 30.0, PixelFormat::Nv12),
                mode(1280, 720, 30.0, PixelFormat::Mjpeg),
                mode(1280, 720, 30.0, PixelFormat::Nv12),
            ],
        );
        let formats: Vec<_> = device
            .formats
            .iter()
            .map(|f| (f.width, f.height, f.pixel_format, f.fps.clone()))
            .collect();
        assert_eq!(
            formats,
            vec![
                (1280, 720, "mjpeg", vec![30.0]),
                (1280, 720, "nv12", vec![30.0, 15.0]),
                (640, 480, "yuyv", vec![30.0]),
            ]
        );
        assert_eq!(device.modes.len(), 4);
    }
}
