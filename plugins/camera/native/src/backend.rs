//! A platform's camera stack, behind one interface.

use crate::session::Shared;
use crate::types::{Device, Error, ErrorCode, Mode, Permission, Recording, Result};
use std::sync::Arc;

pub trait Backend: Send + Sync {
    fn name(&self) -> &'static str;
    fn list(&self) -> Result<Vec<Device>>;
    /// The camera permission; `request` asks the user where the platform has a prompt.
    fn permission(&self, request: bool) -> Result<Permission>;
    /// Whether sessions can record video with the platform's encoders.
    fn recording(&self) -> bool;
    /// Starts streaming `device` in `mode`. `session` makes the shared state once the mode the
    /// camera actually runs in is known; the capture thread hands each frame to `Shared::frame`.
    fn open(
        &self,
        device: &Device,
        mode: Mode,
        session: &dyn Fn(Mode) -> Arc<Shared>,
    ) -> Result<Box<dyn Capture>>;
}

/// A running capture. Dropping it stops the capture and joins its threads.
pub trait Capture: Send {
    fn record_start(&mut self, _path: &str, _bitrate: u32) -> Result<()> {
        Err(Error::new(
            ErrorCode::Unsupported,
            "recording is not supported on this platform",
        ))
    }

    fn record_stop(&mut self) -> Result<Recording> {
        Err(Error::new(
            ErrorCode::Unsupported,
            "recording is not supported on this platform",
        ))
    }

    /// Android, the app away and back: stops streaming and frees the camera for other apps, or
    /// opens it again into the same preview.
    fn set_paused(&mut self, _paused: bool) -> Result<()> {
        Err(Error::new(
            ErrorCode::Unsupported,
            "pausing is not supported on this platform",
        ))
    }
}

/// What a recording ends as once its file is closed (`closed`: what closing it answered). A
/// recording without a frame, or one whose file could not be finished, is an error and leaves no file.
// Linux records nothing.
#[cfg_attr(target_os = "linux", allow(dead_code))]
pub fn finished(
    recording: Recording,
    closed: std::result::Result<(), String>,
) -> Result<Recording> {
    let failure = match closed {
        Err(message) => format!("recording: {message}"),
        Ok(()) if recording.frames == 0 => "recording: no frame was recorded".to_string(),
        Ok(()) => return Ok(recording),
    };
    let _ = std::fs::remove_file(&recording.path);
    Err(Error::failed(failure))
}

/// The platform's backend.
pub fn platform() -> Box<dyn Backend> {
    #[cfg(windows)]
    return Box::new(crate::windows::MediaFoundation);
    #[cfg(target_os = "linux")]
    return crate::linux::backend();
    #[cfg(target_os = "android")]
    return Box::new(crate::android::Camera2);
    #[cfg(not(any(windows, target_os = "linux", target_os = "android")))]
    return Box::new(Unsupported);
}

#[cfg(not(any(windows, target_os = "linux", target_os = "android")))]
struct Unsupported;

#[cfg(not(any(windows, target_os = "linux", target_os = "android")))]
impl Backend for Unsupported {
    fn name(&self) -> &'static str {
        "unsupported"
    }
    fn list(&self) -> Result<Vec<Device>> {
        Err(Error::new(
            ErrorCode::Unsupported,
            "cameras are not supported on this platform",
        ))
    }
    fn permission(&self, _request: bool) -> Result<Permission> {
        Err(Error::new(
            ErrorCode::Unsupported,
            "cameras are not supported on this platform",
        ))
    }
    fn recording(&self) -> bool {
        false
    }
    fn open(
        &self,
        _device: &Device,
        _mode: Mode,
        _session: &dyn Fn(Mode) -> Arc<Shared>,
    ) -> Result<Box<dyn Capture>> {
        Err(Error::new(
            ErrorCode::Unsupported,
            "cameras are not supported on this platform",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recording(path: &std::path::Path, frames: u64) -> Recording {
        Recording {
            path: path.to_string_lossy().into_owned(),
            frames,
            duration_ms: 0.0,
            width: 2,
            height: 2,
        }
    }

    #[test]
    fn a_recording_without_frames_or_a_finished_file_fails_and_leaves_no_file() {
        let dir =
            std::env::temp_dir().join(format!("tarve-camera-finished-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("clip.mp4");
        std::fs::write(&path, b"x").unwrap();
        let empty = finished(recording(&path, 0), Ok(())).unwrap_err();
        assert_eq!(
            (empty.code, empty.message.as_str(), path.exists()),
            (ErrorCode::Failed, "recording: no frame was recorded", false)
        );
        std::fs::write(&path, b"x").unwrap();
        let unfinished = finished(
            recording(&path, 3),
            Err("AMediaMuxer_stop failed (-10000)".into()),
        )
        .unwrap_err();
        assert_eq!(
            (unfinished.message.as_str(), path.exists()),
            ("recording: AMediaMuxer_stop failed (-10000)", false)
        );
        std::fs::write(&path, b"x").unwrap();
        assert_eq!(finished(recording(&path, 3), Ok(())).unwrap().frames, 3);
        assert!(path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
