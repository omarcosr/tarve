//! Recordings: the platform's H.264 encoder (`AMediaCodec`) fed by the camera through its input
//! surface, its output written to an MP4 by `AMediaMuxer` on a thread that waits on the encoder.

use super::ndk::*;
use crate::types::{Error, ErrorCode, Recording, Result};
use std::ffi::{CString, c_int};
use std::thread::JoinHandle;

/// What the drain thread wrote: frames, the time from the first to the last, whether the muxer
/// started (with the encoder's first output format).
struct Written {
    frames: u64,
    duration_ms: f64,
    started: bool,
    error: Option<String>,
}

pub struct Recorder {
    codec: *mut AMediaCodec,
    muxer: *mut AMediaMuxer,
    window: *mut ANativeWindow,
    fd: c_int,
    path: String,
    width: u32,
    height: u32,
    thread: Option<JoinHandle<Written>>,
    /// What the drain thread wrote, once joined.
    written: Option<Written>,
}

// SAFETY: the codec and muxer are used by the drain thread and, once it is joined, by their owner.
unsafe impl Send for Recorder {}

fn failed(what: &str, status: impl std::fmt::Display) -> Error {
    Error::failed(format!("recording: {what} failed ({status})"))
}

impl Recorder {
    /// An encoder of `width`×`height` at `fps` and `bitrate` writing to the MP4 at `path`, turned
    /// `orientation` degrees for players; a failure while it runs is a `recordError` of `session`.
    pub fn start(
        path: &str,
        width: u32,
        height: u32,
        fps: f64,
        bitrate: u32,
        orientation: u32,
        session: u32,
    ) -> Result<Recorder> {
        let c_path = CString::new(path)
            .map_err(|_| Error::new(ErrorCode::Failed, "recording: the path has a NUL"))?;
        // SAFETY: a NUL-terminated path; the descriptor is the recorder's.
        let fd = unsafe {
            libc::open(
                c_path.as_ptr(),
                libc::O_CREAT | libc::O_TRUNC | libc::O_RDWR | libc::O_CLOEXEC,
                0o644,
            )
        };
        if fd < 0 {
            return Err(Error::failed(format!(
                "recording: {path}: {}",
                std::io::Error::last_os_error()
            )));
        }
        let mut recorder = Recorder {
            codec: std::ptr::null_mut(),
            muxer: std::ptr::null_mut(),
            window: std::ptr::null_mut(),
            fd,
            path: path.into(),
            width,
            height,
            thread: None,
            written: None,
        };
        // SAFETY: the NDK's encoder setup on objects this recorder owns (freed by its Drop).
        unsafe {
            recorder.muxer = AMediaMuxer_new(fd, AMEDIAMUXER_OUTPUT_FORMAT_MPEG_4);
            if recorder.muxer.is_null() {
                return Err(failed("AMediaMuxer_new", "null"));
            }
            AMediaMuxer_setOrientationHint(recorder.muxer, orientation as c_int);
            recorder.codec = AMediaCodec_createEncoderByType(c"video/avc".as_ptr());
            if recorder.codec.is_null() {
                return Err(Error::new(
                    ErrorCode::Unsupported,
                    "recording: this device has no H.264 encoder",
                ));
            }
            let format = AMediaFormat_new();
            AMediaFormat_setString(format, c"mime".as_ptr(), c"video/avc".as_ptr());
            AMediaFormat_setInt32(format, c"width".as_ptr(), width as i32);
            AMediaFormat_setInt32(format, c"height".as_ptr(), height as i32);
            AMediaFormat_setInt32(format, c"bitrate".as_ptr(), bitrate as i32);
            AMediaFormat_setInt32(format, c"frame-rate".as_ptr(), fps.round().max(1.0) as i32);
            AMediaFormat_setInt32(format, c"i-frame-interval".as_ptr(), 1);
            AMediaFormat_setInt32(format, c"color-format".as_ptr(), COLOR_FORMAT_SURFACE);
            let status = AMediaCodec_configure(
                recorder.codec,
                format,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                AMEDIACODEC_CONFIGURE_FLAG_ENCODE,
            );
            AMediaFormat_delete(format);
            if status != 0 {
                return Err(failed("AMediaCodec_configure", status));
            }
            let status = AMediaCodec_createInputSurface(recorder.codec, &mut recorder.window);
            if status != 0 || recorder.window.is_null() {
                return Err(failed("AMediaCodec_createInputSurface", status));
            }
            let status = AMediaCodec_start(recorder.codec);
            if status != 0 {
                return Err(failed("AMediaCodec_start", status));
            }
        }
        let (codec, muxer) = (recorder.codec as usize, recorder.muxer as usize);
        recorder.thread = Some(
            std::thread::Builder::new()
                .name("tarve-camera-record".into())
                // SAFETY: the codec and muxer outlive the thread (joined before they are freed).
                .spawn(move || unsafe {
                    drain(
                        codec as *mut AMediaCodec,
                        muxer as *mut AMediaMuxer,
                        session,
                    )
                })
                .map_err(|error| Error::failed(error.to_string()))?,
        );
        Ok(recorder)
    }

    /// The surface the camera draws the recorded frames into.
    pub fn window(&self) -> *mut ANativeWindow {
        self.window
    }

    /// Ends the stream, waits for the encoder's last frame and closes the file: an error when the
    /// encoder failed, no frame came or the muxer could not finish the MP4 (no file is left then).
    pub fn finish(mut self) -> Result<Recording> {
        self.end();
        let stopped = self.stop_muxer();
        let Some(written) = self.written.take() else {
            let _ = std::fs::remove_file(&self.path);
            return Err(Error::failed("recording: the encoder thread was lost"));
        };
        let closed = match written.error {
            Some(error) => Err(error),
            None => stopped,
        };
        let recording = Recording {
            path: self.path.clone(),
            frames: written.frames,
            duration_ms: written.duration_ms,
            width: self.width,
            height: self.height,
        };
        crate::backend::finished(recording, closed)
    }

    fn end(&mut self) {
        let Some(thread) = self.thread.take() else {
            return;
        };
        // SAFETY: the running encoder: its last output carries END_OF_STREAM, which ends the thread.
        unsafe { AMediaCodec_signalEndOfInputStream(self.codec) };
        self.written = thread.join().ok();
    }

    /// Writes the MP4's index and frees the muxer; a muxer that never started (no frame) has nothing to stop.
    fn stop_muxer(&mut self) -> std::result::Result<(), String> {
        if self.muxer.is_null() {
            return Ok(());
        }
        let started = self.written.as_ref().is_some_and(|written| written.started);
        // SAFETY: the muxer this recorder made; the drain thread that wrote to it is joined.
        let status = unsafe {
            let status = if started {
                AMediaMuxer_stop(self.muxer)
            } else {
                0
            };
            AMediaMuxer_delete(self.muxer);
            status
        };
        self.muxer = std::ptr::null_mut();
        if status == 0 {
            Ok(())
        } else {
            Err(format!("AMediaMuxer_stop failed ({status})"))
        }
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.end();
        let _ = self.stop_muxer();
        // SAFETY: the drain thread is joined; these objects are this recorder's.
        unsafe {
            if !self.codec.is_null() {
                AMediaCodec_stop(self.codec);
                AMediaCodec_delete(self.codec);
            }
            if !self.window.is_null() {
                ANativeWindow_release(self.window);
            }
            libc::close(self.fd);
        }
    }
}

/// Writes the encoder's output to the muxer until its END_OF_STREAM buffer; a failure is reported
/// as `session`'s `recordError` at once.
///
/// # Safety
/// `codec` is a started encoder and `muxer` a muxer, both alive until this returns.
unsafe fn drain(codec: *mut AMediaCodec, muxer: *mut AMediaMuxer, session: u32) -> Written {
    // SAFETY: the caller's promise.
    let written = unsafe { write(codec, muxer) };
    if let Some(error) = &written.error {
        crate::session::record_error(session, error);
    }
    written
}

/// # Safety
/// As `drain`.
unsafe fn write(codec: *mut AMediaCodec, muxer: *mut AMediaMuxer) -> Written {
    let mut written = Written {
        frames: 0,
        duration_ms: 0.0,
        started: false,
        error: None,
    };
    let mut track: Option<usize> = None;
    let mut first: Option<i64> = None;
    loop {
        let mut info = AMediaCodecBufferInfo::default();
        // SAFETY: the caller's promise. No timeout: the end of stream comes after signalEndOfInputStream.
        let index = unsafe { AMediaCodec_dequeueOutputBuffer(codec, &mut info, -1) };
        if index == AMEDIACODEC_INFO_OUTPUT_FORMAT_CHANGED {
            // SAFETY: as above; the format is freed once the muxer has its track.
            unsafe {
                let format = AMediaCodec_getOutputFormat(codec);
                let added = AMediaMuxer_addTrack(muxer, format);
                AMediaFormat_delete(format);
                if added < 0 {
                    written.error = Some(format!("AMediaMuxer_addTrack returned {added}"));
                    return written;
                }
                let status = AMediaMuxer_start(muxer);
                if status != 0 {
                    written.error = Some(format!("AMediaMuxer_start failed ({status})"));
                    return written;
                }
                written.started = true;
                track = Some(added as usize);
            }
            continue;
        }
        // INFO_TRY_AGAIN_LATER (-1) and INFO_OUTPUT_BUFFERS_CHANGED (-3) carry no buffer.
        if index == -1 || index == -3 {
            continue;
        }
        if index < 0 {
            written.error = Some(format!("AMediaCodec_dequeueOutputBuffer returned {index}"));
            return written;
        }
        // SAFETY: a dequeued output buffer, released back below.
        unsafe {
            let mut size = 0;
            let data = AMediaCodec_getOutputBuffer(codec, index as usize, &mut size);
            if let Some(track) = track
                && !data.is_null()
                && info.size > 0
                && info.flags & AMEDIACODEC_BUFFER_FLAG_CODEC_CONFIG == 0
            {
                AMediaMuxer_writeSampleData(muxer, track, data, &info);
                written.frames += 1;
                let first = *first.get_or_insert(info.presentation_time_us);
                written.duration_ms = (info.presentation_time_us - first) as f64 / 1000.0;
            }
            AMediaCodec_releaseOutputBuffer(codec, index as usize, false);
        }
        if info.flags & AMEDIACODEC_BUFFER_FLAG_END_OF_STREAM != 0 {
            return written;
        }
    }
}
