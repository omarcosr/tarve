//! Animated GIF, APNG and animated WebP: told from still images by their headers, and played one
//! frame at a time onto a canvas of the image's size, disposed and blended as browsers do, whatever
//! the number of frames.
use super::image_decode::validate_dimensions;
use super::*;

#[cfg(test)]
pub(crate) mod testing;
#[cfg(test)]
mod tests;

/// For an animated GIF, APNG or WebP (two frames or more), how long its first frame shows, in
/// ms; `None` for a still image. Read from chunk and block headers alone: a still PNG or WebP
/// costs a few chunk headers, a JPEG none.
pub(super) fn first_frame_ms(bytes: &[u8]) -> Option<f64> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        png_first_frame_ms(bytes)
    } else if bytes.starts_with(b"GIF8") {
        gif_first_frame_ms(bytes)
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        webp_first_frame_ms(bytes)
    } else {
        None
    }
}

/// An `acTL` chunk of two frames or more before the image data, and the first `fcTL`'s delay: a
/// default image outside the animation (its `fcTL` after the image data) is not one of its
/// frames, which browsers show alone.
fn png_first_frame_ms(bytes: &[u8]) -> Option<f64> {
    let be16 = |at: usize| {
        bytes
            .get(at..at + 2)
            .map(|b| u16::from_be_bytes([b[0], b[1]]))
    };
    let mut at = 8usize;
    let mut animated = false;
    while let Some(header) = bytes.get(at..at + 8) {
        let length = u32::from_be_bytes([header[0], header[1], header[2], header[3]]) as usize;
        match &header[4..8] {
            b"acTL" => {
                let frames = bytes.get(at + 8..at + 12)?;
                if u32::from_be_bytes([frames[0], frames[1], frames[2], frames[3]]) < 2 {
                    return None;
                }
                animated = true;
            }
            b"fcTL" if animated => {
                let numerator = f64::from(be16(at + 28)?);
                let denominator = match be16(at + 30)? {
                    0 => 100.0,
                    denominator => f64::from(denominator),
                };
                return Some(shown_delay(numerator * 1000.0 / denominator));
            }
            b"IDAT" if animated => {}
            b"IDAT" | b"IEND" => return None,
            _ => {}
        }
        at = at.saturating_add(12).saturating_add(length);
    }
    None
}

/// A second image descriptor, and the delay the first one's control block gives: the blocks are
/// walked by their sizes, no pixels decoded.
fn gif_first_frame_ms(bytes: &[u8]) -> Option<f64> {
    /// The sub-blocks starting at `at` skipped: where what follows them starts.
    fn skip_sub_blocks(bytes: &[u8], mut at: usize) -> Option<usize> {
        loop {
            let size = usize::from(*bytes.get(at)?);
            at += 1 + size;
            if size == 0 {
                return Some(at);
            }
        }
    }
    /// The colour table a descriptor's `flags` announce, in bytes.
    fn table(flags: u8) -> usize {
        if flags & 0x80 == 0 {
            0
        } else {
            3 << ((flags & 7) + 1)
        }
    }
    let screen = *bytes.get(10)?;
    let mut at = 13 + table(screen);
    // In hundredths: the last control block's, and the first frame's.
    let mut delay = 0u16;
    let mut first = None;
    loop {
        match bytes.get(at) {
            Some(0x2C) => {
                if let Some(first) = first {
                    return Some(shown_delay(f64::from(first) * 10.0));
                }
                first = Some(std::mem::take(&mut delay));
                let flags = *bytes.get(at + 9)?;
                // The descriptor, its colour table and the LZW code size.
                at = skip_sub_blocks(bytes, at + 10 + table(flags) + 1)?;
            }
            Some(0x21) => {
                if bytes.get(at + 1) == Some(&0xF9) {
                    let control = bytes.get(at + 4..at + 6)?;
                    delay = u16::from_le_bytes([control[0], control[1]]);
                }
                at = skip_sub_blocks(bytes, at + 2)?;
            }
            _ => return None,
        }
    }
}

/// The animation flag of a `VP8X` header, two `ANMF` frames, and the first one's duration.
fn webp_first_frame_ms(bytes: &[u8]) -> Option<f64> {
    if bytes.get(12..16) != Some(b"VP8X") || bytes.get(20).is_none_or(|flags| flags & 0x02 == 0) {
        return None;
    }
    let mut at = 12usize;
    let mut first = None;
    while let Some(header) = bytes.get(at..at + 8) {
        let size = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
        if &header[..4] == b"ANMF" {
            if first.is_some() {
                return first;
            }
            let duration = bytes.get(at + 20..at + 23)?;
            first = Some(shown_delay(f64::from(u32::from_le_bytes([
                duration[0],
                duration[1],
                duration[2],
                0,
            ]))));
        }
        at = at.saturating_add(8).saturating_add(size + (size & 1));
    }
    None
}

/// How long a frame shows, from the `ms` its file gives: 10 ms or less shows for 100 ms, as in
/// Chromium and Firefox (GIFs made for old browsers count on it).
fn shown_delay(ms: f64) -> f64 {
    if ms <= 10.0 { 100.0 } else { ms }
}

/// The first frame of an animated image, as its animation draws it (straight-alpha RGBA rows):
/// what a still decode shows. An APNG's default image may not be one of its frames, and a frame
/// blended over the transparent canvas keeps its colours exactly.
pub(super) fn first_frame(bytes: &[u8]) -> Result<image::RgbaImage, String> {
    let mut frames = FrameDecoder::new(bytes)?;
    frames.next_frame()?.ok_or("the animation has no frames")?;
    let (width, height) = frames.size;
    let shown = std::mem::take(&mut frames.canvases[frames.shown]);
    let pixels = Arc::try_unwrap(shown).unwrap_or_else(|shared| shared.to_vec());
    image::RgbaImage::from_raw(width, height, pixels).ok_or_else(|| "the frame is cut short".into())
}

/// A frame's rectangle on the canvas, cut to it.
#[derive(Clone, Copy)]
struct Region {
    x: usize,
    y: usize,
    width: usize,
    height: usize,
}

impl Region {
    fn clipped(x: u32, y: u32, width: u32, height: u32, canvas: (u32, u32)) -> Self {
        let x = x.min(canvas.0);
        let y = y.min(canvas.1);
        Self {
            x: x as usize,
            y: y as usize,
            width: width.min(canvas.0 - x) as usize,
            height: height.min(canvas.1 - y) as usize,
        }
    }

    /// The canvas rows it covers, as byte ranges.
    fn rows(self, canvas_width: u32) -> impl Iterator<Item = Range<usize>> {
        let stride = canvas_width as usize * 4;
        (self.y..self.y + self.height).map(move |row| {
            let start = row * stride + self.x * 4;
            start..start + self.width * 4
        })
    }

    fn clear(self, canvas: &mut [u8], canvas_width: u32) {
        for row in self.rows(canvas_width) {
            canvas[row].fill(0);
        }
    }

    /// What the canvas holds under it, row after row.
    fn save(self, canvas: &[u8], canvas_width: u32, saved: &mut Vec<u8>) {
        saved.clear();
        for row in self.rows(canvas_width) {
            saved.extend_from_slice(&canvas[row]);
        }
    }

    fn restore(self, canvas: &mut [u8], canvas_width: u32, saved: &[u8]) {
        for (row, from) in self
            .rows(canvas_width)
            .zip(saved.chunks_exact(self.width * 4))
        {
            canvas[row].copy_from_slice(from);
        }
    }
}

/// How a frame leaves the canvas for the next one.
#[derive(Clone, Copy, PartialEq)]
enum Dispose {
    Keep,
    /// Its rectangle cleared to transparent (browsers ignore a file's background colour).
    Clear,
    /// Its rectangle as it was before it was drawn.
    Restore,
}

/// A frame decoded into the decoder's rows, and how it goes onto the canvas.
struct Drawn {
    region: Region,
    /// Bytes from one of its rows to the next, and per pixel: grey, grey and alpha, RGB or RGBA.
    stride: usize,
    channels: usize,
    /// Blended over what the canvas holds, or in its place.
    over: bool,
    dispose: Dispose,
    /// As the file gives it.
    delay_ms: f64,
}

/// An animated WebP read chunk by chunk: the image of each `ANMF` frame decodes as a still WebP
/// of its own and is composited here (`image-webp`'s own compositing blends an opaque pixel one
/// short of its colour, where libwebp and browsers keep it).
struct WebpFrames {
    size: (u32, u32),
    loops: u16,
    /// Where the first frame's chunk starts, and the next one's.
    first: usize,
    at: usize,
    /// The frame's image as a still file, kept for the next frame's.
    still: Vec<u8>,
}

fn le24(bytes: &[u8], at: usize) -> Option<u32> {
    let b = bytes.get(at..at + 3)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], 0]))
}

fn le32(bytes: &[u8], at: usize) -> Option<u32> {
    let b = bytes.get(at..at + 4)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

impl WebpFrames {
    fn open(bytes: &[u8]) -> Result<Self, String> {
        if bytes.get(12..16) != Some(b"VP8X") || bytes.get(20).is_none_or(|flags| flags & 0x02 == 0)
        {
            return Err("the WebP image is not animated".into());
        }
        let header = "the WebP header is cut short";
        let size = (
            le24(bytes, 24).ok_or(header)? + 1,
            le24(bytes, 27).ok_or(header)? + 1,
        );
        let mut loops = 0;
        let mut at = 12usize;
        while let Some(chunk) = bytes.get(at..at + 8) {
            let length = le32(chunk, 4).unwrap_or(0) as usize;
            match &chunk[..4] {
                b"ANIM" => {
                    loops = bytes
                        .get(at + 12..at + 14)
                        .map_or(0, |count| u16::from_le_bytes([count[0], count[1]]));
                }
                b"ANMF" => {
                    return Ok(Self {
                        size,
                        loops,
                        first: at,
                        at,
                        still: Vec::new(),
                    });
                }
                _ => {}
            }
            at = at.saturating_add(8).saturating_add(length + (length & 1));
        }
        Err("the WebP image has no frames".into())
    }

    /// The next frame's image decoded into `rows`; `None` where the file's chunks end.
    fn next(&mut self, bytes: &[u8], rows: &mut Vec<u8>) -> Result<Option<Drawn>, String> {
        loop {
            let Some(header) = bytes.get(self.at..self.at + 8) else {
                return Ok(None);
            };
            let length = le32(header, 4).unwrap_or(0) as usize;
            let start = self.at + 8;
            let Some(payload) = bytes.get(start..start.saturating_add(length)) else {
                return Ok(None);
            };
            self.at = start.saturating_add(length + (length & 1));
            if &header[..4] != b"ANMF" {
                continue;
            }
            let short = "a WebP frame is cut short";
            let x = le24(payload, 0).ok_or(short)? * 2;
            let y = le24(payload, 3).ok_or(short)? * 2;
            let width = le24(payload, 6).ok_or(short)? + 1;
            let height = le24(payload, 9).ok_or(short)? + 1;
            let delay = le24(payload, 12).ok_or(short)?;
            let flags = *payload.get(15).ok_or(short)?;
            if x + width > self.size.0 || y + height > self.size.1 {
                return Err("a WebP frame goes past the image".into());
            }
            self.still_image(&payload[16..], (width, height))?;
            let mut decoder = image_webp::WebPDecoder::new(Cursor::new(&self.still[..]))
                .map_err(|error| error.to_string())?;
            if decoder.dimensions() != (width, height) {
                return Err("a WebP frame is not the size its header says".into());
            }
            let channels = if decoder.has_alpha() { 4 } else { 3 };
            let length = width as usize * height as usize * channels;
            rows.resize(length, 0);
            decoder
                .read_image(&mut rows[..length])
                .map_err(|error| error.to_string())?;
            return Ok(Some(Drawn {
                region: Region::clipped(x, y, width, height, self.size),
                stride: width as usize * channels,
                channels,
                over: flags & 0x02 == 0,
                dispose: if flags & 0x01 == 0 {
                    Dispose::Keep
                } else {
                    Dispose::Clear
                },
                delay_ms: f64::from(delay),
            }));
        }
    }

    /// An `ANMF` frame's image chunks (`ALPH` and `VP8 `, or `VP8L`) as a still WebP file of
    /// `size`, in `still`.
    fn still_image(&mut self, chunks: &[u8], (width, height): (u32, u32)) -> Result<(), String> {
        let mut alpha = None;
        let mut image = None;
        let mut at = 0usize;
        while let Some(header) = chunks.get(at..at + 8) {
            let length = le32(header, 4).unwrap_or(0) as usize;
            let chunk = chunks
                .get(at..(at + 8).saturating_add(length))
                .ok_or("a WebP frame is cut short")?;
            match &header[..4] {
                b"ALPH" => alpha = Some(chunk),
                b"VP8 " | b"VP8L" => {
                    image = Some(chunk);
                    break;
                }
                _ => {}
            }
            at = at.saturating_add(8).saturating_add(length + (length & 1));
        }
        let image = image.ok_or("a WebP frame has no image")?;
        let still = &mut self.still;
        let push = |still: &mut Vec<u8>, chunk: &[u8]| {
            still.extend_from_slice(chunk);
            if chunk.len() % 2 == 1 {
                still.push(0);
            }
        };
        still.clear();
        still.extend_from_slice(b"RIFF\0\0\0\0WEBP");
        let lossless = image.starts_with(b"VP8L");
        if let Some(alpha) = alpha.filter(|_| !lossless) {
            still.extend_from_slice(b"VP8X");
            still.extend_from_slice(&10u32.to_le_bytes());
            // Alpha.
            still.extend_from_slice(&[0x10, 0, 0, 0]);
            still.extend_from_slice(&(width - 1).to_le_bytes()[..3]);
            still.extend_from_slice(&(height - 1).to_le_bytes()[..3]);
            push(still, alpha);
        }
        let start = still.len();
        push(still, image);
        if lossless && still.len() > start + 12 {
            // Said to use alpha: decoded straight into RGBA rows (alpha 255 where it is unused)
            // instead of through an RGBA copy of its own.
            still[start + 12] |= 0x10;
        }
        let riff = (still.len() - 8) as u32;
        still[4..8].copy_from_slice(&riff.to_le_bytes());
        Ok(())
    }
}

enum Frames<B: AsRef<[u8]>> {
    Gif(Box<gif::Decoder<Cursor<B>>>),
    Png {
        reader: Box<png::Reader<Cursor<B>>>,
        /// Frames left in this play.
        remaining: u32,
        /// The default image is not part of the animation: read past it first.
        skip_default: bool,
        first: bool,
    },
    Webp(WebpFrames),
}

impl<B: AsRef<[u8]> + Clone> Frames<B> {
    /// Opened at the first frame; `rows` sized for the frames a PNG decodes into.
    fn open(bytes: &B, rows: &mut Vec<u8>) -> Result<Self, String> {
        let data = bytes.as_ref();
        if data.starts_with(b"GIF8") {
            let mut options = gif::DecodeOptions::new();
            options.set_color_output(gif::ColorOutput::RGBA);
            let decoder = options
                .read_info(Cursor::new(bytes.clone()))
                .map_err(|error| error.to_string())?;
            return Ok(Self::Gif(Box::new(decoder)));
        }
        if data.starts_with(b"RIFF") {
            return WebpFrames::open(data).map(Self::Webp);
        }
        let mut decoder = png::Decoder::new_with_limits(
            Cursor::new(bytes.clone()),
            png::Limits {
                bytes: MAX_IMAGE_DECODED_BYTES * 2,
            },
        );
        decoder.set_transformations(png::Transformations::normalize_to_color8());
        let reader = decoder.read_info().map_err(|error| error.to_string())?;
        let info = reader.info();
        let Some(control) = info.animation_control else {
            return Err("the PNG image is not animated".into());
        };
        rows.resize(
            reader
                .output_buffer_size()
                .ok_or("the PNG frames are too large")?,
            0,
        );
        Ok(Self::Png {
            remaining: control.num_frames,
            skip_default: info.frame_control.is_none(),
            first: true,
            reader: Box::new(reader),
        })
    }

    fn size(&self) -> (u32, u32) {
        match self {
            Self::Gif(decoder) => (u32::from(decoder.width()), u32::from(decoder.height())),
            Self::Png { reader, .. } => reader.info().size(),
            Self::Webp(frames) => frames.size,
        }
    }

    /// Plays in all, `None` for ever. A GIF's loop count is how many times it plays again
    /// (none without one), an APNG's and a WebP's how many times it plays, as browsers read them.
    fn plays(&self) -> Option<u32> {
        match self {
            Self::Gif(decoder) => match decoder.repeat() {
                gif::Repeat::Infinite => None,
                gif::Repeat::Finite(again) => Some(u32::from(again) + 1),
            },
            Self::Png { reader, .. } => reader
                .info()
                .animation_control
                .and_then(|control| (control.num_plays > 0).then_some(control.num_plays)),
            Self::Webp(frames) => (frames.loops > 0).then_some(u32::from(frames.loops)),
        }
    }

    /// The next frame of this play decoded into `rows`; `None` once the play is over.
    /// `played`: frames of this play already drawn.
    fn next(
        &mut self,
        bytes: &B,
        rows: &mut Vec<u8>,
        played: u32,
    ) -> Result<Option<Drawn>, String> {
        let size = self.size();
        match self {
            Self::Gif(decoder) => {
                // A file missing its trailer, or cut short in a frame, ends its play where its
                // data ends, as in browsers; the loop count still applies.
                let ended = |error: &gif::DecodingError| {
                    played > 0 && matches!(error, gif::DecodingError::UnexpectedEof)
                };
                let frame = match decoder.next_frame_info() {
                    Ok(Some(frame)) => frame,
                    Ok(None) => return Ok(None),
                    Err(error) if ended(&error) => return Ok(None),
                    Err(error) => return Err(error.to_string()),
                };
                let region = Region::clipped(
                    u32::from(frame.left),
                    u32::from(frame.top),
                    u32::from(frame.width),
                    u32::from(frame.height),
                    size,
                );
                let stride = usize::from(frame.width) * 4;
                let dispose = match frame.dispose {
                    gif::DisposalMethod::Background => Dispose::Clear,
                    gif::DisposalMethod::Previous => Dispose::Restore,
                    _ => Dispose::Keep,
                };
                let delay_ms = f64::from(frame.delay) * 10.0;
                let length = decoder.buffer_size();
                rows.resize(length, 0);
                match decoder.read_into_buffer(&mut rows[..length]) {
                    Ok(()) => {}
                    Err(error) if ended(&error) => return Ok(None),
                    Err(error) => return Err(error.to_string()),
                }
                // A GIF pixel is opaque or transparent: transparent ones leave the canvas.
                Ok(Some(Drawn {
                    region,
                    stride,
                    channels: 4,
                    over: true,
                    dispose,
                    delay_ms,
                }))
            }
            Self::Png {
                reader,
                remaining,
                skip_default,
                first,
            } => {
                if *remaining == 0 {
                    return Ok(None);
                }
                if std::mem::take(skip_default) {
                    reader.next_frame(rows).map_err(|error| error.to_string())?;
                }
                let output = reader.next_frame(rows).map_err(|error| error.to_string())?;
                *remaining -= 1;
                let info = reader.info();
                let control = info.frame_control.ok_or("an APNG frame has no fcTL")?;
                // Interlaced frames come out at the stride of the whole image.
                let stride = if info.interlaced {
                    reader
                        .output_line_size(info.width)
                        .ok_or("the PNG frames are too large")?
                } else {
                    output.line_size
                };
                let dispose = match control.dispose_op {
                    png::DisposeOp::Background => Dispose::Clear,
                    // On the first frame it clears, as the APNG specification says.
                    png::DisposeOp::Previous if *first => Dispose::Clear,
                    png::DisposeOp::Previous => Dispose::Restore,
                    png::DisposeOp::None => Dispose::Keep,
                };
                *first = false;
                // A delay is a fraction of a second; a denominator of 0 means hundredths.
                let denominator = if control.delay_den == 0 {
                    100.0
                } else {
                    f64::from(control.delay_den)
                };
                Ok(Some(Drawn {
                    region: Region::clipped(
                        control.x_offset,
                        control.y_offset,
                        control.width,
                        control.height,
                        size,
                    ),
                    stride,
                    channels: output.color_type.samples(),
                    over: control.blend_op == png::BlendOp::Over,
                    dispose,
                    delay_ms: f64::from(control.delay_num) * 1000.0 / denominator,
                }))
            }
            Self::Webp(frames) => frames.next(bytes.as_ref(), rows),
        }
    }
}

/// The next frame of an opened image decoded into the rows; the last argument is the frames of
/// this play already drawn.
type NextFrame<B> = fn(&mut Frames<B>, &B, &mut Vec<u8>, u32) -> Result<Option<Drawn>, String>;

/// How a `FrameDecoder` opens its image and decodes its frames: straight for `first_frame`
/// (behind the codec slot already), through the full slot for an animation (`FrameBytes`).
pub(crate) struct FrameReader<B: AsRef<[u8]>> {
    open: fn(&B, &mut Vec<u8>) -> Result<Frames<B>, String>,
    next: NextFrame<B>,
}

impl<B: AsRef<[u8]>> Clone for FrameReader<B> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<B: AsRef<[u8]>> Copy for FrameReader<B> {}

impl<B: AsRef<[u8]> + Clone> FrameReader<B> {
    pub(crate) const DIRECT: Self = Self {
        open: Frames::open,
        next: Frames::next,
    };
}

/// The bytes a `FrameDecoder` reads, and where its `FrameReader` comes from.
pub(super) trait FrameBytes: AsRef<[u8]> + Clone {
    fn reader() -> Result<FrameReader<Self>, String>;
}

impl FrameBytes for Arc<[u8]> {
    fn reader() -> Result<FrameReader<Self>, String> {
        crate::image_codecs::full("animated image").map(|codecs| codecs.frames)
    }
}

impl FrameBytes for &[u8] {
    fn reader() -> Result<FrameReader<Self>, String> {
        Ok(FrameReader::DIRECT)
    }
}

/// The frames of an animated image, one play after another, each composited onto a canvas of the
/// image's size. Its buffers, each at most the whole image in straight-alpha RGBA: the frame
/// shown, the next one drawn (a copy of the shown one, so a renderer still holding that one's
/// pixels never sees them change), the frame the decoder reads, and what a frame that restores
/// the canvas drew over. They are made once and drawn into again; a WebP frame's image decoder
/// (`image-webp`) also allocates its own working buffers for each frame.
pub(super) struct FrameDecoder<B: AsRef<[u8]> = Arc<[u8]>> {
    bytes: B,
    reader: FrameReader<B>,
    frames: Frames<B>,
    size: (u32, u32),
    canvases: [Arc<Vec<u8>>; 2],
    /// Which of `canvases` holds the frame drawn last.
    shown: usize,
    /// The frame the decoder reads: its rows, or a PNG's whole image.
    rows: Vec<u8>,
    /// How the last frame leaves the canvas, over which rectangle.
    dispose: Option<(Dispose, Region)>,
    /// What a frame that restores the canvas drew over.
    saved: Vec<u8>,
    /// Frames of this play drawn.
    played: u32,
    plays: Option<u32>,
}

impl<B: FrameBytes> FrameDecoder<B> {
    pub(super) fn new(bytes: B) -> Result<Self, String> {
        let reader = B::reader()?;
        let mut rows = Vec::new();
        let frames = (reader.open)(&bytes, &mut rows)?;
        let size = frames.size();
        validate_dimensions(size)?;
        Ok(Self {
            plays: frames.plays(),
            bytes,
            reader,
            frames,
            size,
            canvases: Default::default(),
            shown: 0,
            rows,
            dispose: None,
            saved: Vec::new(),
            played: 0,
        })
    }

    pub(super) fn size(&self) -> (u32, u32) {
        self.size
    }

    /// Plays in all, `None` for ever.
    pub(super) fn plays(&self) -> Option<u32> {
        self.plays
    }

    /// Frames of this play drawn.
    pub(super) fn played(&self) -> u32 {
        self.played
    }

    /// Starts the play again from its first frame, on a transparent canvas.
    pub(super) fn restart(&mut self) -> Result<(), String> {
        match &mut self.frames {
            Frames::Webp(frames) => frames.at = frames.first,
            frames => *frames = (self.reader.open)(&self.bytes, &mut self.rows)?,
        }
        self.dispose = None;
        self.played = 0;
        Ok(())
    }

    /// Draws the next frame of this play (`frame` gives it): how long it shows in ms, `None`
    /// once the play is over.
    pub(super) fn next_frame(&mut self) -> Result<Option<f64>, String> {
        let Some(drawn) =
            (self.reader.next)(&mut self.frames, &self.bytes, &mut self.rows, self.played)?
        else {
            return Ok(None);
        };
        let width = self.size.0;
        let dispose = self.dispose.take();
        let length = self.size.0 as usize * self.size.1 as usize * 4;
        let canvas = next_canvas(
            &mut self.canvases,
            &mut self.shown,
            length,
            self.played == 0,
        );
        if let Some((dispose, region)) = dispose {
            match dispose {
                Dispose::Keep => {}
                Dispose::Clear => region.clear(canvas, width),
                Dispose::Restore => region.restore(canvas, width, &self.saved),
            }
        }
        let region = drawn.region;
        if drawn.dispose == Dispose::Restore {
            region.save(canvas, width, &mut self.saved);
        }
        for (row, target) in region.rows(width).enumerate() {
            let source = &self.rows[row * drawn.stride..][..region.width * drawn.channels];
            for (to, from) in canvas[target]
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(source.chunks_exact(drawn.channels))
            {
                let pixel = match drawn.channels {
                    1 => [from[0], from[0], from[0], 255],
                    2 => [from[0], from[0], from[0], from[1]],
                    3 => [from[0], from[1], from[2], 255],
                    _ => [from[0], from[1], from[2], from[3]],
                };
                if drawn.over {
                    blend_over(to, pixel);
                } else {
                    *to = pixel;
                }
            }
        }
        self.dispose = Some((drawn.dispose, region));
        self.played += 1;
        Ok(Some(shown_delay(drawn.delay_ms)))
    }

    /// The frame drawn last: straight-alpha RGBA rows of the whole image.
    pub(super) fn frame(&self) -> &Arc<Vec<u8>> {
        &self.canvases[self.shown]
    }
}

/// The canvas of `canvases` the next frame is drawn on, of `length` bytes, made the one `shown`:
/// the frame shown copied, or transparent at the start of a play (`fresh`).
fn next_canvas<'a>(
    canvases: &'a mut [Arc<Vec<u8>>; 2],
    shown: &mut usize,
    length: usize,
    fresh: bool,
) -> &'a mut Vec<u8> {
    let [first, second] = canvases;
    let (drawn, next) = if *shown == 0 {
        (&*first, second)
    } else {
        (&*second, first)
    };
    match Arc::get_mut(next) {
        Some(pixels) => {
            pixels.clear();
            if fresh {
                pixels.resize(length, 0);
            } else {
                pixels.extend_from_slice(drawn);
            }
        }
        // Still held where it was drawn (a frame not painted yet): a new one.
        None => {
            *next = Arc::new(if fresh {
                vec![0; length]
            } else {
                drawn.to_vec()
            });
        }
    }
    *shown = 1 - *shown;
    Arc::make_mut(next)
}

/// `pixel` over `to`, both straight alpha.
fn blend_over(to: &mut [u8; 4], pixel: [u8; 4]) {
    let source = u32::from(pixel[3]);
    if source == 255 {
        *to = pixel;
        return;
    }
    if source == 0 {
        return;
    }
    // In 255ths: alpha out = a + b (1 - a), colour out = (c a + d b (1 - a)) / alpha out.
    let below = u32::from(to[3]) * (255 - source);
    let alpha = source * 255 + below;
    for channel in 0..3 {
        to[channel] = ((u32::from(pixel[channel]) * source * 255
            + u32::from(to[channel]) * below
            + alpha / 2)
            / alpha) as u8;
    }
    to[3] = ((alpha + 127) / 255) as u8;
}
