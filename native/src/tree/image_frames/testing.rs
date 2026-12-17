//! Animated GIF, APNG and WebP files for the tests, written by the formats' own encoders.
use std::borrow::Cow;

/// How a test frame leaves the canvas.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum TestDispose {
    Keep,
    Clear,
    Restore,
}

/// One frame of a test animation: a rectangle of one colour (alpha 0: transparent), shown for
/// `delay_ms`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TestFrame {
    pub(crate) x: u32,
    pub(crate) y: u32,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) rgba: [u8; 4],
    pub(crate) delay_ms: u32,
    pub(crate) dispose: TestDispose,
    /// Blended over the canvas (APNG, WebP); a GIF's transparent pixels always leave it.
    pub(crate) over: bool,
}

/// A frame covering a `size` canvas.
pub(crate) fn whole(size: (u32, u32), rgba: [u8; 4], delay_ms: u32) -> TestFrame {
    TestFrame {
        x: 0,
        y: 0,
        width: size.0,
        height: size.1,
        rgba,
        delay_ms,
        dispose: TestDispose::Keep,
        over: false,
    }
}

/// A GIF of `frames`; `repeat` is its NETSCAPE loop count (`None`: no loop extension).
pub(crate) fn gif(size: (u32, u32), frames: &[TestFrame], repeat: Option<gif::Repeat>) -> Vec<u8> {
    // Index 0 is transparent; each opaque colour gets the next.
    let mut colours: Vec<[u8; 3]> = vec![[0, 0, 0]];
    for frame in frames {
        let rgb = [frame.rgba[0], frame.rgba[1], frame.rgba[2]];
        if frame.rgba[3] != 0 && !colours.contains(&rgb) {
            colours.push(rgb);
        }
    }
    while !colours.len().is_power_of_two() || colours.len() < 2 {
        colours.push([0, 0, 0]);
    }
    let palette: Vec<u8> = colours.iter().flatten().copied().collect();
    let mut out = Vec::new();
    {
        let mut encoder = gif::Encoder::new(&mut out, size.0 as u16, size.1 as u16, &palette)
            .expect("a GIF encoder");
        if let Some(repeat) = repeat {
            encoder.set_repeat(repeat).expect("a loop count");
        }
        for frame in frames {
            let rgb = [frame.rgba[0], frame.rgba[1], frame.rgba[2]];
            let index = if frame.rgba[3] == 0 {
                0
            } else {
                colours.iter().position(|colour| *colour == rgb).unwrap() as u8
            };
            encoder
                .write_frame(&gif::Frame {
                    left: frame.x as u16,
                    top: frame.y as u16,
                    width: frame.width as u16,
                    height: frame.height as u16,
                    delay: (frame.delay_ms / 10) as u16,
                    dispose: match frame.dispose {
                        TestDispose::Keep => gif::DisposalMethod::Keep,
                        TestDispose::Clear => gif::DisposalMethod::Background,
                        TestDispose::Restore => gif::DisposalMethod::Previous,
                    },
                    transparent: Some(0),
                    buffer: Cow::Owned(vec![index; (frame.width * frame.height) as usize]),
                    ..gif::Frame::default()
                })
                .expect("a GIF frame");
        }
    }
    out
}

/// An APNG of `frames` played `plays` times (0: for ever); with `default`, a still default image
/// of that colour comes first, outside the animation.
pub(crate) fn apng(
    size: (u32, u32),
    frames: &[TestFrame],
    plays: u32,
    default: Option<[u8; 4]>,
) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, size.0, size.1);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .set_animated(frames.len() as u32, plays)
            .expect("an animated PNG");
        if default.is_some() {
            encoder.set_sep_def_img(true).expect("a default image");
        }
        let mut writer = encoder.write_header().expect("a PNG header");
        if let Some(rgba) = default {
            writer
                .write_image_data(&rgba.repeat((size.0 * size.1) as usize))
                .expect("the default image");
        }
        for frame in frames {
            writer.reset_frame_position().expect("a frame position");
            writer
                .set_frame_dimension(frame.width, frame.height)
                .expect("a frame size");
            writer
                .set_frame_position(frame.x, frame.y)
                .expect("a frame position");
            writer
                .set_frame_delay(frame.delay_ms as u16, 1000)
                .expect("a frame delay");
            writer
                .set_dispose_op(match frame.dispose {
                    TestDispose::Keep => png::DisposeOp::None,
                    TestDispose::Clear => png::DisposeOp::Background,
                    TestDispose::Restore => png::DisposeOp::Previous,
                })
                .expect("a dispose op");
            writer
                .set_blend_op(if frame.over {
                    png::BlendOp::Over
                } else {
                    png::BlendOp::Source
                })
                .expect("a blend op");
            writer
                .write_image_data(&frame.rgba.repeat((frame.width * frame.height) as usize))
                .expect("a frame");
        }
        writer.finish().expect("the PNG's end");
    }
    out
}

/// An animated WebP of `frames` (even offsets), played `loops` times (0: for ever).
pub(crate) fn webp(size: (u32, u32), frames: &[TestFrame], loops: u16) -> Vec<u8> {
    let three = |value: u32| value.to_le_bytes()[..3].to_vec();
    let mut chunks = Vec::new();
    chunks.extend_from_slice(b"VP8X");
    chunks.extend_from_slice(&10u32.to_le_bytes());
    // Animation and alpha.
    chunks.extend_from_slice(&[0x12, 0, 0, 0]);
    chunks.extend(three(size.0 - 1));
    chunks.extend(three(size.1 - 1));
    chunks.extend_from_slice(b"ANIM");
    chunks.extend_from_slice(&6u32.to_le_bytes());
    chunks.extend_from_slice(&[255, 255, 255, 255]);
    chunks.extend_from_slice(&loops.to_le_bytes());
    for frame in frames {
        let mut still = Vec::new();
        image_webp::WebPEncoder::new(&mut still)
            .encode(
                &frame.rgba.repeat((frame.width * frame.height) as usize),
                frame.width,
                frame.height,
                image_webp::ColorType::Rgba8,
            )
            .expect("a WebP frame");
        // Past the RIFF header: the frame's VP8L chunk, header and all.
        let bitstream = &still[12..];
        let mut payload = Vec::new();
        payload.extend(three(frame.x / 2));
        payload.extend(three(frame.y / 2));
        payload.extend(three(frame.width - 1));
        payload.extend(three(frame.height - 1));
        payload.extend(three(frame.delay_ms));
        payload.push(u8::from(!frame.over) << 1 | u8::from(frame.dispose == TestDispose::Clear));
        payload.extend_from_slice(bitstream);
        chunks.extend_from_slice(b"ANMF");
        chunks.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        chunks.extend_from_slice(&payload);
        if payload.len() % 2 == 1 {
            chunks.push(0);
        }
    }
    let mut file = Vec::new();
    file.extend_from_slice(b"RIFF");
    file.extend_from_slice(&(4 + chunks.len() as u32).to_le_bytes());
    file.extend_from_slice(b"WEBP");
    file.extend(chunks);
    file
}
