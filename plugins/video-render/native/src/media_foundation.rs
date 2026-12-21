//! Windows: Media Foundation. A sink writer encodes NV12 frames to H.264 in an MP4 file with the
//! system's encoder transform (a hardware one when the GPU has it); a source reader decodes a file
//! to NV12. Each runs on a thread of its own, where COM and Media Foundation are started.

use std::sync::mpsc::{channel, Receiver, Sender};
use std::thread::JoinHandle;

use windows::core::{Interface, GUID, HSTRING};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{
    CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_MULTITHREADED,
};

use crate::convert::{rgba_to_nv12, yuv_to_rgba, Planes};
use crate::{probe_json, Backend, Codec, Container, FrameReader, Settings};

/// Media Foundation times are in 100 ns units.
const HNS: u64 = 10_000_000;

fn win(error: windows::core::Error) -> String {
    format!(
        "{} (0x{:08X})",
        error.message().trim(),
        error.code().0 as u32
    )
}

/// COM (multithreaded) and Media Foundation, started on this thread and stopped when dropped.
struct Session;

impl Session {
    fn start() -> Result<Self, String> {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED)
                .ok()
                .map_err(win)?;
            if let Err(error) = MFStartup(MF_VERSION, MFSTARTUP_FULL) {
                CoUninitialize();
                return Err(format!(
                    "Media Foundation did not start: {} (a Windows N edition needs the Media Feature Pack)",
                    win(error)
                ));
            }
        }
        Ok(Session)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
            CoUninitialize();
        }
    }
}

unsafe fn string(attributes: &IMFAttributes, key: &GUID) -> Option<String> {
    let length = attributes.GetStringLength(key).ok()?;
    let mut buffer = vec![0_u16; length as usize + 1];
    attributes.GetString(key, &mut buffer, None).ok()?;
    Some(String::from_utf16_lossy(&buffer[..length as usize]))
}

/// The H.264 encoders Media Foundation offers, preferred (hardware) first.
fn h264_encoders() -> Result<Vec<String>, String> {
    let _session = Session::start()?;
    unsafe {
        let output = MFT_REGISTER_TYPE_INFO {
            guidMajorType: MFMediaType_Video,
            guidSubtype: MFVideoFormat_H264,
        };
        let flags = MFT_ENUM_FLAG(
            MFT_ENUM_FLAG_SYNCMFT.0
                | MFT_ENUM_FLAG_ASYNCMFT.0
                | MFT_ENUM_FLAG_HARDWARE.0
                | MFT_ENUM_FLAG_SORTANDFILTER.0,
        );
        let mut activates: *mut Option<IMFActivate> = std::ptr::null_mut();
        let mut count = 0_u32;
        MFTEnumEx(
            MFT_CATEGORY_VIDEO_ENCODER,
            flags,
            None,
            Some(&output),
            &mut activates,
            &mut count,
        )
        .map_err(win)?;
        let mut names = Vec::new();
        if !activates.is_null() {
            for activate in std::slice::from_raw_parts_mut(activates, count as usize) {
                if let Some(activate) = activate.take() {
                    names.push(string(&activate, &MFT_FRIENDLY_NAME_Attribute).unwrap_or_default());
                }
            }
            CoTaskMemFree(Some(activates as *const _));
        }
        Ok(names)
    }
}

pub fn probe() -> String {
    // On a thread of its own: the caller's COM apartment is left as it is.
    let encoders = std::thread::spawn(h264_encoders)
        .join()
        .unwrap_or_else(|_| Err("the probe panicked".into()));
    let result = encoders.and_then(|names| match names.first() {
        Some(name) => Ok(vec![(Container::Mp4, Codec::H264, name.clone())]),
        None => Err("Media Foundation has no H.264 encoder here (a Windows N edition needs the Media Feature Pack)".into()),
    });
    probe_json("media-foundation", None, result)
}

/// A video media type of the frame size and rate, BT.709 limited range, progressive.
unsafe fn video_type(settings: &Settings, subtype: &GUID) -> windows::core::Result<IMFMediaType> {
    let kind = MFCreateMediaType()?;
    kind.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
    kind.SetGUID(&MF_MT_SUBTYPE, subtype)?;
    kind.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
    kind.SetUINT64(
        &MF_MT_FRAME_SIZE,
        (u64::from(settings.width) << 32) | u64::from(settings.height),
    )?;
    kind.SetUINT64(
        &MF_MT_FRAME_RATE,
        (u64::from(settings.fps_num) << 32) | u64::from(settings.fps_den),
    )?;
    kind.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1 << 32) | 1)?;
    kind.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
    kind.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
    kind.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
    kind.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
    Ok(kind)
}

/// The friendly name of the encoder transform the sink writer chose, when it has one.
unsafe fn encoder_name(writer: &IMFSinkWriter, stream: u32) -> String {
    let Ok(writer) = writer.cast::<IMFSinkWriterEx>() else {
        return String::new();
    };
    for index in 0_u32.. {
        let mut category = GUID::zeroed();
        let mut transform = None;
        if writer
            .GetTransformForStream(stream, index, Some(&mut category), &mut transform)
            .is_err()
        {
            break;
        }
        if category == MFT_CATEGORY_VIDEO_ENCODER {
            return transform
                .and_then(|transform| transform.GetAttributes().ok())
                .and_then(|attributes| string(&attributes, &MFT_FRIENDLY_NAME_Attribute))
                .unwrap_or_default();
        }
    }
    String::new()
}

pub struct Encoder {
    writer: IMFSinkWriter,
    stream: u32,
    settings: Settings,
    element: String,
    // Last: Media Foundation stops after the writer is released.
    _session: Session,
}

impl Encoder {
    pub fn open(settings: &Settings) -> Result<Self, String> {
        if settings.container != Container::Mp4 || settings.codec != Codec::H264 {
            return Err(
                "Media Foundation writes H.264 in MP4 only; WebM (VP9, VP8) needs encoder: \"ffmpeg\""
                    .into(),
            );
        }
        let session = Session::start()?;
        let keyframes = (settings.fps_num * 2).div_ceil(settings.fps_den).max(1);
        let (writer, stream) = unsafe {
            (|| -> windows::core::Result<(IMFSinkWriter, u32)> {
                let mut attributes = None;
                MFCreateAttributes(&mut attributes, 3)?;
                let attributes = attributes.ok_or_else(windows::core::Error::empty)?;
                attributes.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
                // Offline: take frames as fast as they come, not at the frame rate.
                attributes.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)?;
                attributes.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4)?;
                let writer = MFCreateSinkWriterFromURL(
                    &HSTRING::from(settings.path.as_str()),
                    None::<&IMFByteStream>,
                    &attributes,
                )?;
                let output = video_type(settings, &MFVideoFormat_H264)?;
                output.SetUINT32(&MF_MT_AVG_BITRATE, settings.bitrate)?;
                output.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
                output.SetUINT32(&MF_MT_MAX_KEYFRAME_SPACING, keyframes)?;
                let stream = writer.AddStream(&output)?;
                let input = video_type(settings, &MFVideoFormat_NV12)?;
                input.SetUINT32(&MF_MT_DEFAULT_STRIDE, settings.width)?;
                // No B-frames: the MP4 sink writes no edit list, so their reordering delay
                // would present every frame that late.
                let mut encoding = None;
                MFCreateAttributes(&mut encoding, 1)?;
                let encoding = encoding.ok_or_else(windows::core::Error::empty)?;
                encoding.SetUINT32(&CODECAPI_AVEncMPVDefaultBPictureCount, 0)?;
                writer.SetInputMediaType(stream, &input, &encoding)?;
                writer.BeginWriting()?;
                Ok((writer, stream))
            })()
            .map_err(|error| format!("cannot write {}: {}", settings.path, win(error)))?
        };
        let element = unsafe { encoder_name(&writer, stream) };
        Ok(Self {
            writer,
            stream,
            settings: settings.clone(),
            element,
            _session: session,
        })
    }
}

impl Backend for Encoder {
    fn element(&self) -> String {
        self.element.clone()
    }

    fn write(&mut self, rgba: &[u8], index: u64) -> Result<(), String> {
        let (width, height) = (self.settings.width as usize, self.settings.height as usize);
        let length = width * height * 3 / 2;
        let start = self.settings.frame_time(index, HNS);
        let duration = self.settings.frame_time(index + 1, HNS) - start;
        unsafe {
            (|| -> windows::core::Result<()> {
                let buffer = MFCreateMemoryBuffer(length as u32)?;
                let mut data = std::ptr::null_mut();
                buffer.Lock(&mut data, None, None)?;
                rgba_to_nv12(
                    rgba,
                    width,
                    height,
                    std::slice::from_raw_parts_mut(data, length),
                );
                buffer.Unlock()?;
                buffer.SetCurrentLength(length as u32)?;
                let sample = MFCreateSample()?;
                sample.AddBuffer(&buffer)?;
                sample.SetSampleTime(start as i64)?;
                sample.SetSampleDuration(duration as i64)?;
                self.writer.WriteSample(self.stream, &sample)
            })()
            .map_err(|error| format!("frame {index}: {}", win(error)))
        }
    }

    fn finish(self: Box<Self>) -> Result<(), String> {
        unsafe { self.writer.Finalize() }
            .map_err(|error| format!("cannot complete {}: {}", self.settings.path, win(error)))
    }
}

/// How a decoded NV12 frame is laid out: the visible size, and the coded height its chroma plane follows.
struct Layout {
    width: u32,
    height: u32,
    coded_height: u32,
    /// Bytes from a row to the next in a contiguous frame; negative for bottom-up rows.
    stride: i32,
}

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

unsafe fn layout(reader: &IMFSourceReader) -> windows::core::Result<Layout> {
    let kind = reader.GetCurrentMediaType(VIDEO)?;
    let packed = kind.GetUINT64(&MF_MT_FRAME_SIZE)?;
    let (coded_width, coded_height) = ((packed >> 32) as u32, packed as u32);
    let (mut width, mut height) = (coded_width, coded_height);
    let mut area = MFVideoArea::default();
    let bytes = std::slice::from_raw_parts_mut(
        (&mut area as *mut MFVideoArea).cast::<u8>(),
        std::mem::size_of::<MFVideoArea>(),
    );
    if kind
        .GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, bytes, None)
        .is_ok()
        && area.Area.cx > 0
        && area.Area.cy > 0
    {
        width = area.Area.cx as u32;
        height = area.Area.cy as u32;
    }
    // A signed value in a UINT32; not set, the format's own for this width.
    let stride = match kind.GetUINT32(&MF_MT_DEFAULT_STRIDE) {
        Ok(stride) => stride as i32,
        Err(_) => MFGetStrideForBitmapInfoHeader(MFVideoFormat_NV12.data1, coded_width)?,
    };
    Ok(Layout {
        width,
        height,
        coded_height,
        stride,
    })
}

/// A source reader decoding the first video stream of a file to NV12, on the thread that made it.
struct Reader {
    reader: IMFSourceReader,
    layout: Layout,
    _session: Session,
}

impl Reader {
    fn open(path: &str) -> Result<Self, String> {
        let session = Session::start()?;
        unsafe {
            (|| -> windows::core::Result<Self> {
                let reader =
                    MFCreateSourceReaderFromURL(&HSTRING::from(path), None::<&IMFAttributes>)?;
                reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
                reader.SetStreamSelection(VIDEO, true)?;
                let nv12 = MFCreateMediaType()?;
                nv12.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                nv12.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
                reader.SetCurrentMediaType(VIDEO, None, &nv12)?;
                let layout = layout(&reader)?;
                Ok(Self {
                    reader,
                    layout,
                    _session: session,
                })
            })()
            .map_err(|error| format!("cannot read {path}: {}", win(error)))
        }
    }

    fn read(&mut self, rgba: &mut [u8]) -> Result<Option<f64>, String> {
        loop {
            let (mut flags, mut time, mut sample) = (0_u32, 0_i64, None);
            unsafe {
                self.reader.ReadSample(
                    VIDEO,
                    0,
                    None,
                    Some(&mut flags),
                    Some(&mut time),
                    Some(&mut sample),
                )
            }
            .map_err(win)?;
            if flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 {
                return Err("the video could not be decoded".into());
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                return Ok(None);
            }
            if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
                let changed = unsafe { layout(&self.reader) }.map_err(win)?;
                if (changed.width, changed.height) != (self.layout.width, self.layout.height) {
                    return Err(format!(
                        "the video changes size from {}x{} to {}x{}",
                        self.layout.width, self.layout.height, changed.width, changed.height
                    ));
                }
                self.layout = changed;
            }
            let Some(sample) = sample else { continue };
            unsafe { self.convert(&sample, rgba) }?;
            return Ok(Some(time as f64 / HNS as f64));
        }
    }

    unsafe fn convert(&self, sample: &IMFSample, rgba: &mut [u8]) -> Result<(), String> {
        let buffer = sample.ConvertToContiguousBuffer().map_err(win)?;
        let Layout {
            width,
            height,
            coded_height,
            stride,
        } = self.layout;
        let planar = buffer.cast::<IMF2DBuffer2>().ok();
        let (bytes, pitch) = match &planar {
            Some(planar) => {
                let (mut scanline, mut pitch) = (std::ptr::null_mut(), 0_i32);
                let (mut start, mut length) = (std::ptr::null_mut(), 0_u32);
                planar
                    .Lock2DSize(
                        MF2DBuffer_LockFlags_Read,
                        &mut scanline,
                        &mut pitch,
                        &mut start,
                        &mut length,
                    )
                    .map_err(win)?;
                // The bytes from the first row to the buffer's end.
                let offset = (scanline as usize).wrapping_sub(start as usize);
                let available = (length as usize).saturating_sub(offset);
                (
                    std::slice::from_raw_parts(scanline.cast_const(), available),
                    pitch,
                )
            }
            None => {
                let (mut data, mut current) = (std::ptr::null_mut(), 0_u32);
                buffer
                    .Lock(&mut data, None, Some(&mut current))
                    .map_err(win)?;
                (
                    std::slice::from_raw_parts(data.cast_const(), current as usize),
                    stride,
                )
            }
        };
        let converted = nv12_planes(bytes, pitch, width as usize, coded_height as usize)
            .map(|planes| yuv_to_rgba(&planes, width as usize, height as usize, rgba));
        let unlocked = match &planar {
            Some(planar) => planar.Unlock2D(),
            None => buffer.Unlock(),
        };
        converted?;
        unlocked.map_err(win)
    }
}

/// The planes of an NV12 frame: `bytes` from its first row on, rows `pitch` bytes apart, the
/// interleaved chroma rows after `coded_height` luma rows. An error, not a read past them, for
/// rows that run bottom-up (a negative pitch), are narrower than the picture, or do not fit.
fn nv12_planes(
    bytes: &[u8],
    pitch: i32,
    width: usize,
    coded_height: usize,
) -> Result<Planes<'_>, String> {
    let stride = usize::try_from(pitch)
        .ok()
        .filter(|&stride| stride >= width)
        .ok_or_else(|| {
            format!("a decoded frame's rows are {pitch} bytes apart, for {width} pixels")
        })?;
    let luma = stride * coded_height;
    let needed = luma + stride * (coded_height.div_ceil(2).max(1) - 1) + width;
    if bytes.len() < needed {
        return Err(format!(
            "a decoded frame of {} bytes, short of the {needed} its NV12 rows take",
            bytes.len()
        ));
    }
    Ok(Planes {
        y: bytes,
        y_stride: stride,
        u: &bytes[luma..],
        v: &bytes[luma + 1..],
        chroma_stride: stride,
        chroma_step: 2,
    })
}

/// A frame buffer the decoder thread filled, and what reading it gave.
type Decoded = (Vec<u8>, Result<Option<f64>, String>);

/// A file's frames, decoded on a thread of its own (where COM and Media Foundation run) as they are read.
pub struct Decoder {
    size: (u32, u32),
    requests: Option<Sender<Vec<u8>>>,
    replies: Receiver<Decoded>,
    spare: Option<Vec<u8>>,
    worker: Option<JoinHandle<()>>,
}

impl Decoder {
    pub fn open(path: &str) -> Result<Self, String> {
        let (requests, queue) = channel::<Vec<u8>>();
        let (reply, replies) = channel();
        let (opened, open_result) = channel();
        let path = path.to_string();
        let worker = std::thread::Builder::new()
            .name("tarve-video-decoder".into())
            .spawn(move || {
                let mut reader = match Reader::open(&path) {
                    Ok(reader) => reader,
                    Err(error) => {
                        let _ = opened.send(Err(error));
                        return;
                    }
                };
                let _ = opened.send(Ok((reader.layout.width, reader.layout.height)));
                for mut frame in queue {
                    let result = reader.read(&mut frame);
                    if reply.send((frame, result)).is_err() {
                        break;
                    }
                }
            })
            .map_err(|error| format!("cannot start the decoder thread: {error}"))?;
        match open_result.recv() {
            Ok(Ok(size)) => Ok(Self {
                size,
                requests: Some(requests),
                replies,
                spare: None,
                worker: Some(worker),
            }),
            Ok(Err(error)) => {
                let _ = worker.join();
                Err(error)
            }
            Err(_) => {
                let _ = worker.join();
                Err("the decoder thread ended before it opened the file".into())
            }
        }
    }
}

impl FrameReader for Decoder {
    fn size(&self) -> (u32, u32) {
        self.size
    }

    fn read(&mut self, rgba: &mut [u8]) -> Result<Option<f64>, String> {
        let requests = self.requests.as_ref().ok_or("the decoder is closed")?;
        let frame = self.spare.take().unwrap_or_else(|| vec![0; rgba.len()]);
        requests
            .send(frame)
            .map_err(|_| "the decoder thread stopped")?;
        let (frame, result) = self
            .replies
            .recv()
            .map_err(|_| "the decoder thread stopped")?;
        if let Ok(Some(_)) = result {
            rgba.copy_from_slice(&frame);
        }
        self.spare = Some(frame);
        result
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        self.requests = None;
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::nv12_planes;

    #[test]
    fn nv12_planes_refuse_bottom_up_narrow_or_short_frames_instead_of_reading_past_them() {
        // 4×2: two luma rows and one chroma row, 8 bytes apart.
        let bytes = [0_u8; 8 * 2 + 4];
        let planes = nv12_planes(&bytes, 8, 4, 2).expect("a frame that fits");
        assert_eq!((planes.y_stride, planes.u.len(), planes.v.len()), (8, 4, 3));
        assert!(nv12_planes(&bytes, -8, 4, 2).is_err(), "bottom-up rows");
        assert!(
            nv12_planes(&bytes, 2, 4, 2).is_err(),
            "rows narrower than the picture"
        );
        assert!(nv12_planes(&bytes[..19], 8, 4, 2).is_err(), "a byte short");
    }
}
