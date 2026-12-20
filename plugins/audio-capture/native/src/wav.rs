//! WAV recording. The stream's worker hands the frames to a writer thread of its own through a
//! preallocated ring (ring.rs), so a slow disk drops (and counts) frames instead of stalling
//! capture. The file is written beside the target as `<name>.<pid>-<id>.tarve-recording` and
//! renamed over it once finished: a recording that fails, or one refused, never touches an
//! existing file. A target the rename could not replace is refused up front; when the rename
//! fails anyway, the finished file stays under its temporary name and the error carries it
//! (`Error::path`). A process that ends mid-recording leaves that file with zero sizes in its
//! header; the next recording to the same target removes those of processes that have ended.
//! WAV sizes are 32-bit, so a recording holds at most 4 GiB; later frames are dropped (counted)
//! and reported once.

use crate::pipeline::{Format, Sample};
use crate::ring::Ring;
use crate::{Error, RECORD_ERROR, notify};
use std::ffi::OsStr;
use std::fs::{File, OpenOptions};
use std::io::{BufWriter, ErrorKind, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{JoinHandle, Thread};

/// How far the writer may fall behind, in seconds of audio.
const PENDING_SECONDS: usize = 2;
const SUFFIX: &str = ".tarve-recording";

pub struct Header {
    pub bytes: Vec<u8>,
    riff_size_at: usize,
    fact_at: Option<usize>,
    data_size_at: usize,
}

const PCM_GUID: [u8; 16] = [
    1, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71,
];
const FLOAT_GUID: [u8; 16] = [
    3, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71,
];

/// PCM (16-bit) or IEEE float (32-bit); WAVE_FORMAT_EXTENSIBLE past two channels.
pub fn header(format: &Format) -> Header {
    let float = format.sample == Sample::F32;
    let extensible = format.channels > 2;
    let bits = (format.sample.bytes() * 8) as u16;
    let block = format.frame_bytes() as u16;
    let mut bytes = Vec::with_capacity(80);
    bytes.extend_from_slice(b"RIFF");
    let riff_size_at = bytes.len();
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    let fmt_size: u32 = if extensible {
        40
    } else if float {
        18
    } else {
        16
    };
    bytes.extend_from_slice(&fmt_size.to_le_bytes());
    let tag: u16 = if extensible {
        0xFFFE
    } else if float {
        3
    } else {
        1
    };
    bytes.extend_from_slice(&tag.to_le_bytes());
    bytes.extend_from_slice(&format.channels.to_le_bytes());
    bytes.extend_from_slice(&format.rate.to_le_bytes());
    bytes.extend_from_slice(&(format.rate * u32::from(block)).to_le_bytes());
    bytes.extend_from_slice(&block.to_le_bytes());
    bytes.extend_from_slice(&bits.to_le_bytes());
    if extensible {
        bytes.extend_from_slice(&22u16.to_le_bytes());
        bytes.extend_from_slice(&bits.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(if float { &FLOAT_GUID } else { &PCM_GUID });
    } else if float {
        bytes.extend_from_slice(&0u16.to_le_bytes());
    }
    let fact_at = float.then(|| {
        bytes.extend_from_slice(b"fact");
        bytes.extend_from_slice(&4u32.to_le_bytes());
        let at = bytes.len();
        bytes.extend_from_slice(&0u32.to_le_bytes());
        at
    });
    bytes.extend_from_slice(b"data");
    let data_size_at = bytes.len();
    bytes.extend_from_slice(&0u32.to_le_bytes());
    Header {
        bytes,
        riff_size_at,
        fact_at,
        data_size_at,
    }
}

/// What the worker and the writer thread share.
struct Writing {
    ring: Ring,
    closing: AtomicBool,
}

pub struct Recorder {
    writing: Arc<Writing>,
    writer: Option<JoinHandle<Result<u64, String>>>,
    waker: Thread,
    path: PathBuf,
    temporary: PathBuf,
    frame_bytes: usize,
    /// Frames a WAV file can hold.
    limit: u64,
    limit_reported: bool,
    id: u32,
    accepted: u64,
    over_limit: u64,
    /// Frames lost before they reached the recorder (the stream's ring fell behind).
    missed: u64,
}

impl Recorder {
    /// Checks that the target can be replaced and creates the temporary file now, so a bad path
    /// fails here rather than when the recording ends.
    pub fn create(path: &str, format: &Format, id: u32) -> Result<Recorder, Error> {
        let target = PathBuf::from(path);
        let name = target
            .file_name()
            .ok_or_else(|| Error::new("invalid", format!("{path} is not a file path")))?
            .to_os_string();
        check_replaceable(&target, path)?;
        remove_leftovers(&target, &name);
        let mut temporary = name;
        temporary.push(format!(".{}-{id}{SUFFIX}", std::process::id()));
        let temporary = target.with_file_name(temporary);
        let file = File::create(&temporary).map_err(|error| {
            Error::new(
                io_code(&error),
                format!("Cannot create a file beside {path}: {error}"),
            )
        })?;
        let header = header(format);
        let mut writer = BufWriter::with_capacity(1 << 16, file);
        if let Err(error) = writer.write_all(&header.bytes) {
            drop(writer);
            let _ = std::fs::remove_file(&temporary);
            return Err(Error::new(
                "failed",
                format!("Cannot write {path}: {error}"),
            ));
        }
        let frame_bytes = format.frame_bytes();
        let writing = Arc::new(Writing {
            ring: Ring::new(format.rate as usize * PENDING_SECONDS, frame_bytes),
            closing: AtomicBool::new(false),
        });
        let limit = (u64::from(u32::MAX) - header.bytes.len() as u64) / frame_bytes as u64;
        let spawned = {
            let writing = writing.clone();
            std::thread::Builder::new()
                .name("tarve-audio-wav".into())
                .spawn(move || write(writer, &writing, header, frame_bytes, id))
        };
        let writer = match spawned {
            Ok(writer) => writer,
            Err(error) => {
                let _ = std::fs::remove_file(&temporary);
                return Err(Error::new(
                    "failed",
                    format!("Cannot start the WAV writer: {error}"),
                ));
            }
        };
        Ok(Recorder {
            waker: writer.thread().clone(),
            writer: Some(writer),
            writing,
            path: target,
            temporary,
            frame_bytes,
            limit,
            limit_reported: false,
            id,
            accepted: 0,
            over_limit: 0,
            missed: 0,
        })
    }

    /// Frames on their way into the file.
    pub fn frames(&self) -> u64 {
        self.accepted - self.writing.ring.dropped()
    }

    /// Frames left out: they never reached the recorder (`missed`), the writer fell behind, or
    /// the file reached its 4 GiB.
    pub fn dropped(&self) -> u64 {
        self.missed + self.over_limit + self.writing.ring.dropped()
    }

    /// Frames captured while recording that the stream lost before they reached the recorder.
    pub fn missed(&mut self, frames: u64) {
        self.missed += frames;
    }

    /// From the stream's worker: never waits on the disk.
    pub fn write(&mut self, data: &[u8]) {
        let frames = (data.len() / self.frame_bytes) as u64;
        if self.frames() + frames > self.limit {
            self.over_limit += frames;
            if !self.limit_reported {
                self.limit_reported = true;
                let error = Error::new(
                    "failed",
                    "The WAV file reached its 4 GiB limit; later frames are not recorded",
                );
                notify(RECORD_ERROR, self.id, error.json().as_bytes());
            }
            return;
        }
        self.writing.ring.push(data);
        self.accepted += frames;
        self.waker.unpark();
    }

    /// Ends the file: waits for the writer, fills in the header's sizes and puts the file in
    /// place. Returns [frames written, frames dropped].
    pub fn finish(mut self) -> Result<(u64, u64), Error> {
        let written = self.close()?;
        Ok((written / self.frame_bytes as u64, self.dropped()))
    }

    fn close(&mut self) -> Result<u64, Error> {
        let Some(writer) = self.writer.take() else {
            return Ok(0);
        };
        self.writing.closing.store(true, Ordering::Release);
        self.waker.unpark();
        let written = match writer
            .join()
            .unwrap_or_else(|_| Err("the WAV writer panicked".into()))
        {
            Ok(written) => written,
            Err(message) => {
                let _ = std::fs::remove_file(&self.temporary);
                return Err(Error::new("failed", message));
            }
        };
        // The finished recording stays where it is when it cannot be put in place.
        std::fs::rename(&self.temporary, &self.path)
            .map(|()| written)
            .map_err(|error| {
                let kept = self.temporary.display().to_string();
                let message = format!(
                    "Cannot put the recording at {}: {error}; the finished recording is {kept}",
                    self.path.display()
                );
                Error::new(io_code(&error), message).kept_at(kept)
            })
    }
}

fn io_code(error: &std::io::Error) -> &'static str {
    if error.kind() == ErrorKind::PermissionDenied {
        "denied"
    } else if held_open(error) {
        "busy"
    } else {
        "failed"
    }
}

/// Another program holds the file open without sharing what the call needs.
#[cfg(windows)]
fn held_open(error: &std::io::Error) -> bool {
    use windows::Win32::Foundation::{ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION};
    let code = error.raw_os_error();
    code == Some(ERROR_SHARING_VIOLATION.0 as i32) || code == Some(ERROR_LOCK_VIOLATION.0 as i32)
}

#[cfg(not(windows))]
fn held_open(_: &std::io::Error) -> bool {
    false
}

/// Refuses, before anything is written, a target the finished recording could not replace: a
/// directory, a file this process may not write, or (Windows) one a program holds open without
/// letting it be replaced. A missing target is fine; the temporary file tests the directory.
fn check_replaceable(target: &Path, path: &str) -> Result<(), Error> {
    let refused = |error: std::io::Error| {
        Error::new(io_code(&error), format!("Cannot replace {path}: {error}"))
    };
    match std::fs::metadata(target) {
        Ok(metadata) if metadata.is_dir() => {
            return Err(Error::new("invalid", format!("{path} is a directory")));
        }
        Ok(_) => {}
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(refused(error)),
    }
    let mut options = OpenOptions::new();
    options.write(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // winnt.h GENERIC_WRITE and DELETE. Replacing takes DELETE access, which a handle that
        // does not share delete refuses; the read-only attribute refuses the write access.
        const GENERIC_WRITE: u32 = 0x4000_0000;
        const DELETE: u32 = 0x0001_0000;
        options.access_mode(GENERIC_WRITE | DELETE);
    }
    options.open(target).map(drop).map_err(refused)
}

/// Removes the temporary files of recordings to `target` whose process has ended.
fn remove_leftovers(target: &Path, name: &OsStr) {
    let Some(name) = name.to_str() else { return };
    let directory = match target.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    let prefix = format!("{name}.");
    for entry in entries.flatten() {
        let file = entry.file_name();
        let Some(tag) = file
            .to_str()
            .and_then(|file| file.strip_prefix(&prefix)?.strip_suffix(SUFFIX))
        else {
            continue;
        };
        let Some((pid, id)) = tag.split_once('-') else {
            continue;
        };
        let (Ok(pid), Ok(_)) = (pid.parse::<u32>(), id.parse::<u32>()) else {
            continue;
        };
        if pid != std::process::id() && !process_alive(pid) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(windows)]
fn process_alive(pid: u32) -> bool {
    use windows::Win32::Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, WAIT_TIMEOUT};
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    };
    // SAFETY: the handle OpenProcess gives is waited on and closed here.
    unsafe {
        match OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            Ok(process) => {
                let running = WaitForSingleObject(process, 0) == WAIT_TIMEOUT;
                let _ = CloseHandle(process);
                running
            }
            // Only a pid no process has is an invalid parameter; access denied is someone's live process.
            Err(error) => error.code() != ERROR_INVALID_PARAMETER.to_hresult(),
        }
    }
}

#[cfg(unix)]
fn process_alive(pid: u32) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return false;
    };
    // SAFETY: signal 0 only asks whether the process exists.
    unsafe {
        libc::kill(pid, 0) == 0
            || std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

fn write(
    mut writer: BufWriter<File>,
    writing: &Writing,
    header: Header,
    frame_bytes: usize,
    id: u32,
) -> Result<u64, String> {
    let mut chunk = vec![0u8; (1 << 16) / frame_bytes * frame_bytes];
    let mut written = 0u64;
    let mut failure = None;
    loop {
        // Read before the ring: once closing shows, every frame pushed before it is in the ring.
        let closing = writing.closing.load(Ordering::Acquire);
        let bytes = writing.ring.pop(&mut chunk);
        if bytes == 0 {
            if closing {
                break;
            }
            std::thread::park();
            continue;
        }
        if failure.is_some() {
            continue;
        }
        match writer.write_all(&chunk[..bytes]) {
            Ok(()) => written += bytes as u64,
            Err(error) => {
                let error = Error::new("failed", format!("Writing the WAV file failed: {error}"));
                notify(RECORD_ERROR, id, error.json().as_bytes());
                failure = Some(error.message);
            }
        }
    }
    if let Some(message) = failure {
        return Err(message);
    }
    let finish = || -> std::io::Result<()> {
        writer.flush()?;
        let mut file = writer.into_inner().map_err(|error| error.into_error())?;
        let data = written as u32;
        let patches = [
            (header.riff_size_at, header.bytes.len() as u32 - 8 + data),
            (header.data_size_at, data),
        ];
        for (at, value) in patches
            .into_iter()
            .chain(header.fact_at.map(|at| (at, data / frame_bytes as u32)))
        {
            file.seek(SeekFrom::Start(at as u64))?;
            file.write_all(&value.to_le_bytes())?;
        }
        Ok(())
    };
    finish().map_err(|error| format!("Finishing the WAV file failed: {error}"))?;
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_u16(bytes: &[u8], at: usize) -> u16 {
        u16::from_le_bytes([bytes[at], bytes[at + 1]])
    }

    fn read_u32(bytes: &[u8], at: usize) -> u32 {
        u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
    }

    #[test]
    fn a_recording_is_a_complete_wav_file_put_in_place_once_finished() {
        let path = std::env::temp_dir().join(format!("tarve-wav-test-{}.wav", std::process::id()));
        std::fs::write(&path, b"keep").unwrap();
        let format = Format {
            rate: 16_000,
            channels: 1,
            sample: Sample::I16,
            batch: 160,
            queue: 1600,
        };
        let mut recorder = Recorder::create(path.to_str().unwrap(), &format, 1).unwrap();
        let samples: Vec<u8> = (0..100i16)
            .flat_map(|value| (value * 300).to_le_bytes())
            .collect();
        recorder.write(&samples);
        assert_eq!(std::fs::read(&path).unwrap(), b"keep");
        assert_eq!(recorder.finish().unwrap(), (100, 0));
        let bytes = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(&bytes[..4], b"RIFF");
        assert_eq!(read_u32(&bytes, 4) as usize, bytes.len() - 8);
        assert_eq!(&bytes[8..16], b"WAVEfmt ");
        assert_eq!(read_u16(&bytes, 20), 1);
        assert_eq!(read_u16(&bytes, 22), 1);
        assert_eq!(read_u32(&bytes, 24), 16_000);
        assert_eq!(read_u16(&bytes, 34), 16);
        assert_eq!(&bytes[36..40], b"data");
        assert_eq!(read_u32(&bytes, 40), 200);
        assert_eq!(&bytes[44..], &samples[..]);
    }

    #[cfg(windows)]
    #[test]
    fn a_target_held_open_without_delete_sharing_is_refused_and_a_take_it_blocks_is_kept() {
        use std::os::windows::fs::OpenOptionsExt;
        let directory = std::env::temp_dir().join(format!("tarve-wav-held-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("take.wav");
        std::fs::write(&path, b"old").unwrap();
        let target = path.to_str().unwrap();
        let names = || {
            let mut names: Vec<String> = std::fs::read_dir(&directory)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        };
        // FILE_SHARE_READ only, as a player reading the file holds it.
        let hold = || {
            std::fs::OpenOptions::new()
                .read(true)
                .share_mode(1)
                .open(&path)
                .unwrap()
        };
        let format = Format {
            rate: 16_000,
            channels: 1,
            sample: Sample::I16,
            batch: 160,
            queue: 1600,
        };

        let held = hold();
        assert_eq!(
            Recorder::create(target, &format, 1)
                .err()
                .map(|error| error.code),
            Some("busy")
        );
        assert_eq!(names(), ["take.wav"]);
        drop(held);

        let mut recorder = Recorder::create(target, &format, 2).unwrap();
        recorder.write(&[1, 0, 2, 0]);
        let held = hold();
        let error = recorder.finish().unwrap_err();
        drop(held);
        let kept = error
            .path
            .clone()
            .expect("the error names the finished recording");
        let bytes = std::fs::read(&kept).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"old");
        std::fs::remove_dir_all(&directory).unwrap();
        assert!(error.message.contains(&kept));
        assert_eq!(read_u32(&bytes, 40), 4);
        assert_eq!(&bytes[44..], &[1, 0, 2, 0]);
    }

    #[test]
    fn float_and_multichannel_headers() {
        let stereo = header(&Format {
            rate: 48_000,
            channels: 2,
            sample: Sample::F32,
            batch: 480,
            queue: 4800,
        });
        assert_eq!(read_u16(&stereo.bytes, 20), 3);
        assert_eq!(&stereo.bytes[38..42], b"fact");
        assert_eq!(stereo.bytes.len(), 58);
        let surround = header(&Format {
            rate: 48_000,
            channels: 6,
            sample: Sample::I16,
            batch: 480,
            queue: 4800,
        });
        assert_eq!(read_u16(&surround.bytes, 20), 0xFFFE);
        assert_eq!(read_u16(&surround.bytes, 32), 12);
        assert_eq!(&surround.bytes[44..60], &PCM_GUID);
    }
}
