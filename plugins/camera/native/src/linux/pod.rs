//! SPA pods, PipeWire's binary values: reading the formats a camera node lists and the one a
//! stream settled on, writing the format and buffer types a stream asks for.

use crate::convert::Range;
use crate::types::{Mode, PixelFormat};

const TYPE_ID: u32 = 3;
const TYPE_INT: u32 = 4;
const TYPE_RECTANGLE: u32 = 10;
const TYPE_FRACTION: u32 = 11;
const TYPE_OBJECT: u32 = 15;
const TYPE_CHOICE: u32 = 19;

const OBJECT_FORMAT: u32 = 0x40003;
const OBJECT_PARAM_BUFFERS: u32 = 0x40004;
pub const PARAM_ENUM_FORMAT: u32 = 3;
pub const PARAM_FORMAT: u32 = 4;
const PARAM_BUFFERS: u32 = 5;

const FORMAT_MEDIA_TYPE: u32 = 1;
const FORMAT_MEDIA_SUBTYPE: u32 = 2;
const VIDEO_FORMAT: u32 = 0x20001;
const VIDEO_SIZE: u32 = 0x20003;
const VIDEO_FRAMERATE: u32 = 0x20004;
const VIDEO_COLOR_RANGE: u32 = 0x2000C;
const BUFFERS_DATA_TYPE: u32 = 6;

const MEDIA_TYPE_VIDEO: u32 = 2;
const SUBTYPE_RAW: u32 = 1;
const SUBTYPE_MJPG: u32 = 0x20002;

const CHOICE_NONE: u32 = 0;
const CHOICE_RANGE: u32 = 1;
const CHOICE_STEP: u32 = 2;
const CHOICE_ENUM: u32 = 3;
const CHOICE_FLAGS: u32 = 4;

/// `spa_video_format` values this library reads.
const VIDEO_FORMATS: [(u32, PixelFormat); 5] = [
    (2, PixelFormat::Yuv420),
    (4, PixelFormat::Yuyv),
    (8, PixelFormat::Bgrx),
    (15, PixelFormat::Rgb24),
    (23, PixelFormat::Nv12),
];
const COLOR_RANGE_FULL: u32 = 1;
const DATA_MEM_PTR: i32 = 1;
const DATA_MEM_FD: i32 = 2;

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_ne_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

/// One pod: its type and body.
#[derive(Clone, Copy)]
struct Pod<'a> {
    kind: u32,
    body: &'a [u8],
}

/// The pod at the start of `bytes` and what follows it (pods are padded to 8 bytes).
fn pod(bytes: &[u8]) -> Option<(Pod<'_>, &[u8])> {
    let size = u32_at(bytes, 0)? as usize;
    let kind = u32_at(bytes, 4)?;
    let body = bytes.get(8..8 + size)?;
    let rest = bytes
        .get((8 + size).next_multiple_of(8).min(bytes.len())..)
        .unwrap_or(&[]);
    Some((Pod { kind, body }, rest))
}

/// The whole pod at `bytes`, from its header's size.
///
/// # Safety
/// `pointer` is null or points to a pod whose header's size is right.
pub unsafe fn from_raw<'a>(pointer: *const u8) -> &'a [u8] {
    if pointer.is_null() {
        return &[];
    }
    // SAFETY: the header's 8 bytes, then the body its size gives.
    unsafe {
        let size = std::ptr::read_unaligned(pointer.cast::<u32>()) as usize;
        std::slice::from_raw_parts(pointer, 8 + size)
    }
}

/// The values of a pod: one for a plain value, all of a choice (with its kind).
fn values(pod: Pod<'_>) -> (u32, u32, Vec<&[u8]>) {
    if pod.kind != TYPE_CHOICE {
        return (CHOICE_NONE, pod.kind, vec![pod.body]);
    }
    let (Some(choice), Some(size), Some(kind)) = (
        u32_at(pod.body, 0),
        u32_at(pod.body, 8),
        u32_at(pod.body, 12),
    ) else {
        return (CHOICE_NONE, 0, Vec::new());
    };
    let size = size as usize;
    let items = if size == 0 {
        Vec::new()
    } else {
        pod.body
            .get(16..)
            .unwrap_or(&[])
            .chunks_exact(size)
            .collect()
    };
    (choice, kind, items)
}

/// The useful values of a choice: all alternatives of an enum, the default and the top of a range.
fn alternatives(choice: u32, items: Vec<&[u8]>) -> Vec<&[u8]> {
    match choice {
        CHOICE_ENUM if items.len() > 1 => items[1..].to_vec(),
        CHOICE_RANGE | CHOICE_STEP if items.len() >= 3 => vec![items[0], items[2]],
        _ => items.into_iter().take(1).collect(),
    }
}

/// An object pod: its object type, its id and its (key, value) properties.
struct Object<'a> {
    kind: u32,
    id: u32,
    props: Vec<(u32, Pod<'a>)>,
}

fn object(bytes: &[u8]) -> Option<Object<'_>> {
    let (top, _) = pod(bytes)?;
    if top.kind != TYPE_OBJECT {
        return None;
    }
    let (kind, id) = (u32_at(top.body, 0)?, u32_at(top.body, 4)?);
    let mut props = Vec::new();
    let mut rest = top.body.get(8..)?;
    while rest.len() >= 16 {
        let key = u32_at(rest, 0)?;
        let (value, next) = pod(&rest[8..])?;
        props.push((key, value));
        rest = next;
    }
    Some(Object { kind, id, props })
}

fn pixel_of(subtype: u32, format: u32) -> Option<PixelFormat> {
    match subtype {
        SUBTYPE_MJPG => Some(PixelFormat::Mjpeg),
        SUBTYPE_RAW => VIDEO_FORMATS
            .iter()
            .find(|(id, _)| *id == format)
            .map(|&(_, pixel)| pixel),
        _ => None,
    }
}

fn id_of(pixel: PixelFormat) -> (u32, Option<u32>) {
    match pixel {
        PixelFormat::Mjpeg => (SUBTYPE_MJPG, None),
        pixel => (
            SUBTYPE_RAW,
            VIDEO_FORMATS
                .iter()
                .find(|&&(_, known)| known == pixel)
                .map(|&(id, _)| id),
        ),
    }
}

fn pair(bytes: &[u8]) -> Option<(u32, u32)> {
    Some((u32_at(bytes, 0)?, u32_at(bytes, 4)?))
}

#[derive(Default)]
struct Fields {
    media: Option<u32>,
    subtype: Option<u32>,
    formats: Vec<u32>,
    sizes: Vec<(u32, u32)>,
    rates: Vec<f64>,
    range: Option<u32>,
}

fn fields(bytes: &[u8]) -> Option<Fields> {
    let object = object(bytes)?;
    if object.kind != OBJECT_FORMAT || (object.id != PARAM_ENUM_FORMAT && object.id != PARAM_FORMAT)
    {
        return None;
    }
    let mut fields = Fields::default();
    for (key, value) in object.props {
        let (choice, kind, items) = values(value);
        let items = alternatives(choice, items);
        match (key, kind) {
            (FORMAT_MEDIA_TYPE, TYPE_ID) => fields.media = items.first().and_then(|v| u32_at(v, 0)),
            (FORMAT_MEDIA_SUBTYPE, TYPE_ID) => {
                fields.subtype = items.first().and_then(|v| u32_at(v, 0))
            }
            (VIDEO_FORMAT, TYPE_ID) => {
                fields.formats = items.iter().filter_map(|v| u32_at(v, 0)).collect()
            }
            (VIDEO_SIZE, TYPE_RECTANGLE) => {
                fields.sizes = items
                    .iter()
                    .filter_map(|v| pair(v))
                    .filter(|&(w, h)| w > 0 && h > 0)
                    .collect()
            }
            (VIDEO_FRAMERATE, TYPE_FRACTION) => {
                fields.rates = items
                    .iter()
                    .filter_map(|v| pair(v))
                    .filter(|&(n, d)| n > 0 && d > 0)
                    .map(|(n, d)| f64::from(n) / f64::from(d))
                    .collect();
            }
            (VIDEO_COLOR_RANGE, TYPE_ID) => fields.range = items.first().and_then(|v| u32_at(v, 0)),
            _ => {}
        }
    }
    (fields.media == Some(MEDIA_TYPE_VIDEO)).then_some(fields)
}

/// The modes one `EnumFormat` param offers (none for formats this library does not read).
pub fn offered(bytes: &[u8]) -> Vec<Mode> {
    let Some(fields) = fields(bytes) else {
        return Vec::new();
    };
    let Some(subtype) = fields.subtype else {
        return Vec::new();
    };
    let formats = if subtype == SUBTYPE_RAW {
        fields.formats
    } else {
        vec![0]
    };
    // A source that states no rate runs at a variable one: 0, as PipeWire's 0/1.
    let rates = if fields.rates.is_empty() {
        vec![0.0]
    } else {
        fields.rates
    };
    let mut modes = Vec::new();
    for pixel in formats
        .iter()
        .filter_map(|&format| pixel_of(subtype, format))
    {
        for &(width, height) in &fields.sizes {
            for &fps in &rates {
                modes.push(Mode {
                    width,
                    height,
                    fps,
                    pixel,
                });
            }
        }
    }
    modes
}

/// The mode and range of the `Format` param a stream settled on.
pub fn negotiated(bytes: &[u8]) -> Option<(Mode, Range)> {
    let fields = fields(bytes)?;
    let pixel = pixel_of(
        fields.subtype?,
        fields.formats.first().copied().unwrap_or(0),
    )?;
    let (width, height) = fields.sizes.first().copied()?;
    let fps = fields.rates.first().copied().unwrap_or(0.0);
    // Camera nodes state their range; YUV from cameras is studio range unless they say otherwise.
    let range = if fields.range == Some(COLOR_RANGE_FULL) || pixel == PixelFormat::Mjpeg {
        Range::Full
    } else {
        Range::Limited
    };
    Some((
        Mode {
            width,
            height,
            fps,
            pixel,
        },
        range,
    ))
}

enum Value {
    Id(u32),
    Rectangle(u32, u32),
    Fraction(u32, u32),
    FlagsInt(i32),
}

fn push(out: &mut Vec<u8>, words: &[u32]) {
    for word in words {
        out.extend_from_slice(&word.to_ne_bytes());
    }
}

fn pad(out: &mut Vec<u8>) {
    out.resize(out.len().next_multiple_of(8), 0);
}

fn build_object(kind: u32, id: u32, props: &[(u32, Value)]) -> Vec<u8> {
    let mut body = Vec::new();
    push(&mut body, &[kind, id]);
    for (key, value) in props {
        push(&mut body, &[*key, 0]);
        match *value {
            Value::Id(id) => push(&mut body, &[4, TYPE_ID, id]),
            Value::Rectangle(w, h) => push(&mut body, &[8, TYPE_RECTANGLE, w, h]),
            Value::Fraction(n, d) => push(&mut body, &[8, TYPE_FRACTION, n, d]),
            Value::FlagsInt(flags) => push(
                &mut body,
                &[20, TYPE_CHOICE, CHOICE_FLAGS, 0, 4, TYPE_INT, flags as u32],
            ),
        }
        pad(&mut body);
    }
    let mut out = Vec::with_capacity(8 + body.len());
    push(&mut out, &[body.len() as u32, TYPE_OBJECT]);
    out.extend_from_slice(&body);
    out
}

/// The `EnumFormat` a stream connects with: exactly `mode` (None when PipeWire has no name for its pixels).
pub fn format(mode: Mode) -> Option<Vec<u8>> {
    let (subtype, format) = id_of(mode.pixel);
    let mut props = vec![
        (FORMAT_MEDIA_TYPE, Value::Id(MEDIA_TYPE_VIDEO)),
        (FORMAT_MEDIA_SUBTYPE, Value::Id(subtype)),
    ];
    if subtype == SUBTYPE_RAW {
        props.push((VIDEO_FORMAT, Value::Id(format?)));
    }
    props.push((VIDEO_SIZE, Value::Rectangle(mode.width, mode.height)));
    let (num, den) = if mode.fps.fract() == 0.0 {
        (mode.fps as u32, 1)
    } else {
        ((mode.fps * 1000.0).round() as u32, 1000)
    };
    props.push((VIDEO_FRAMERATE, Value::Fraction(num, den)));
    Some(build_object(OBJECT_FORMAT, PARAM_ENUM_FORMAT, &props))
}

/// The `Buffers` param asking for memory this library can read (no DMA-BUF it would have to map
/// through a GPU).
pub fn buffers() -> Vec<u8> {
    build_object(
        OBJECT_PARAM_BUFFERS,
        PARAM_BUFFERS,
        &[(
            BUFFERS_DATA_TYPE,
            Value::FlagsInt((1 << DATA_MEM_PTR) | (1 << DATA_MEM_FD)),
        )],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choice(kind: u32, child: u32, size: u32, values: &[u32]) -> Vec<u32> {
        let mut words = vec![
            16 + 4 * values.len() as u32,
            TYPE_CHOICE,
            kind,
            0,
            size,
            child,
        ];
        words.extend_from_slice(values);
        words
    }

    /// An object pod from raw property words (each value padded to 8 bytes).
    fn object_of(kind: u32, id: u32, props: &[(u32, Vec<u32>)]) -> Vec<u8> {
        let mut body = Vec::new();
        push(&mut body, &[kind, id]);
        for (key, value) in props {
            push(&mut body, &[*key, 0]);
            push(&mut body, value);
            pad(&mut body);
        }
        let mut out = Vec::new();
        push(&mut out, &[body.len() as u32, TYPE_OBJECT]);
        out.extend_from_slice(&body);
        out
    }

    #[test]
    fn a_v4l2_node_lists_each_size_and_rate() {
        // What PipeWire's V4L2 source lists for a YUY2 webcam: one size, an enum of rates.
        let param = object_of(
            OBJECT_FORMAT,
            PARAM_ENUM_FORMAT,
            &[
                (FORMAT_MEDIA_TYPE, vec![4, TYPE_ID, MEDIA_TYPE_VIDEO]),
                (FORMAT_MEDIA_SUBTYPE, vec![4, TYPE_ID, SUBTYPE_RAW]),
                (VIDEO_FORMAT, vec![4, TYPE_ID, 4]),
                (VIDEO_SIZE, vec![8, TYPE_RECTANGLE, 1280, 720]),
                (
                    VIDEO_FRAMERATE,
                    choice(CHOICE_ENUM, TYPE_FRACTION, 8, &[30, 1, 30, 1, 15, 1]),
                ),
            ],
        );
        let modes = offered(&param);
        let pixel = PixelFormat::Yuyv;
        assert_eq!(
            modes,
            vec![
                Mode {
                    width: 1280,
                    height: 720,
                    fps: 30.0,
                    pixel
                },
                Mode {
                    width: 1280,
                    height: 720,
                    fps: 15.0,
                    pixel
                }
            ]
        );
    }

    #[test]
    fn ranges_offer_their_default_and_top_and_unknown_formats_nothing() {
        let param = object_of(
            OBJECT_FORMAT,
            PARAM_ENUM_FORMAT,
            &[
                (FORMAT_MEDIA_TYPE, vec![4, TYPE_ID, MEDIA_TYPE_VIDEO]),
                (FORMAT_MEDIA_SUBTYPE, vec![4, TYPE_ID, SUBTYPE_RAW]),
                (VIDEO_FORMAT, choice(CHOICE_ENUM, TYPE_ID, 4, &[23, 23, 99])),
                (
                    VIDEO_SIZE,
                    choice(
                        CHOICE_RANGE,
                        TYPE_RECTANGLE,
                        8,
                        &[640, 480, 1, 1, 1920, 1080],
                    ),
                ),
                (VIDEO_FRAMERATE, vec![8, TYPE_FRACTION, 30000, 1001]),
            ],
        );
        let sizes: Vec<_> = offered(&param)
            .iter()
            .map(|m| (m.width, m.height, m.pixel, (m.fps * 100.0).round()))
            .collect();
        assert_eq!(
            sizes,
            vec![
                (640, 480, PixelFormat::Nv12, 2997.0),
                (1920, 1080, PixelFormat::Nv12, 2997.0)
            ]
        );
    }

    #[test]
    fn a_built_format_reads_back_as_negotiated() {
        for mode in [
            Mode {
                width: 1280,
                height: 720,
                fps: 30.0,
                pixel: PixelFormat::Nv12,
            },
            Mode {
                width: 640,
                height: 480,
                fps: 29.97,
                pixel: PixelFormat::Mjpeg,
            },
        ] {
            let bytes = format(mode).unwrap();
            assert_eq!(bytes.len() % 8, 0);
            let (back, range) = negotiated(&bytes).unwrap();
            assert_eq!(
                (back.width, back.height, back.pixel),
                (mode.width, mode.height, mode.pixel)
            );
            assert!((back.fps - mode.fps).abs() < 0.001);
            assert_eq!(
                range,
                if mode.pixel == PixelFormat::Mjpeg {
                    Range::Full
                } else {
                    Range::Limited
                }
            );
        }
        assert_eq!(
            format(Mode {
                width: 1,
                height: 1,
                fps: 1.0,
                pixel: PixelFormat::Yuv420
            })
            .map(|b| negotiated(&b).unwrap().0.pixel),
            Some(PixelFormat::Yuv420)
        );
    }

    #[test]
    fn the_buffers_param_asks_for_mappable_memory() {
        let bytes = buffers();
        let Object { kind, id, props } = object(&bytes).unwrap();
        assert_eq!(
            (kind, id, props.len()),
            (OBJECT_PARAM_BUFFERS, PARAM_BUFFERS, 1)
        );
        let (choice, child, items) = values(props[0].1);
        assert_eq!(
            (props[0].0, choice, child),
            (BUFFERS_DATA_TYPE, CHOICE_FLAGS, TYPE_INT)
        );
        assert_eq!(u32_at(items[0], 0), Some(0b110));
    }
}
