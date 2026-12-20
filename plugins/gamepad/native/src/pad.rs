//! A connected controller as the poll reports it, and the record `gamepad_poll` writes.

use std::sync::atomic::{AtomicU32, Ordering};

/// Buttons of the W3C "standard" mapping, in its order.
pub const STANDARD_BUTTONS: usize = 17;
/// Axes of the W3C "standard" mapping: left x, left y, right x, right y (down and right positive).
pub const STANDARD_AXES: usize = 4;

pub mod button {
    pub const A: usize = 0;
    pub const B: usize = 1;
    pub const X: usize = 2;
    pub const Y: usize = 3;
    pub const LEFT_SHOULDER: usize = 4;
    pub const RIGHT_SHOULDER: usize = 5;
    pub const LEFT_TRIGGER: usize = 6;
    pub const RIGHT_TRIGGER: usize = 7;
    pub const BACK: usize = 8;
    pub const START: usize = 9;
    pub const LEFT_STICK: usize = 10;
    pub const RIGHT_STICK: usize = 11;
    pub const DPAD_UP: usize = 12;
    pub const DPAD_DOWN: usize = 13;
    pub const DPAD_LEFT: usize = 14;
    pub const DPAD_RIGHT: usize = 15;
    pub const GUIDE: usize = 16;
}

pub const FLAG_STANDARD: u8 = 1;
pub const FLAG_RUMBLE: u8 = 2;

#[derive(Clone, Debug, PartialEq)]
pub struct Pad {
    /// Unique in the process: a controller that reconnects gets a new one.
    pub id: u32,
    pub name: String,
    pub vendor: u16,
    pub product: u16,
    pub flags: u8,
    /// 0..1.
    pub buttons: Vec<f32>,
    /// -1..1.
    pub axes: Vec<f32>,
}

impl Pad {
    pub fn new(
        name: String,
        vendor: u16,
        product: u16,
        flags: u8,
        buttons: usize,
        axes: usize,
    ) -> Pad {
        Pad {
            id: next_id(),
            name,
            vendor,
            product,
            flags,
            buttons: vec![0.0; buttons],
            axes: vec![0.0; axes],
        }
    }
}

/// The highest value of each button since the last poll, so that a press released before the
/// poll still shows: pressed in that poll, released in the next.
#[derive(Clone, Debug, Default)]
pub struct Presses(Vec<f32>);

impl Presses {
    /// After each change of `buttons`.
    pub fn note(&mut self, buttons: &[f32]) {
        self.0.resize(buttons.len(), 0.0);
        for (peak, &value) in self.0.iter_mut().zip(buttons) {
            *peak = peak.max(value);
        }
    }

    /// Shows each button in `buttons` at its peak and starts over; true when one was lower
    /// already, which the next poll shows.
    pub fn show(&mut self, buttons: &mut [f32]) -> bool {
        let mut lower = false;
        for (peak, value) in self.0.iter_mut().zip(buttons.iter_mut()) {
            let peak = std::mem::take(peak);
            if peak > *value {
                *value = peak;
                lower = true;
            }
        }
        lower
    }
}

static NEXT_ID: AtomicU32 = AtomicU32::new(1);

pub fn next_id() -> u32 {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

const PAD_HEADER: usize = 16;

/// The values of a pad's buttons or axes the record holds: all but past 65535 (more than any
/// device has; Linux numbers 768 keys), so that its count is theirs.
fn recorded(values: &[f32]) -> &[f32] {
    &values[..values.len().min(usize::from(u16::MAX))]
}

/// Writes the poll record into `out` when it fits and returns its size:
/// `u32 count`, then per pad `u32 id, u16 vendor, u16 product, u16 buttons, u16 axes, u8 flags,
/// u8 0, u8 0, u8 0`, the buttons and the axes as f32, all little-endian.
pub fn encode<'a>(pads: impl Iterator<Item = &'a Pad> + Clone, out: &mut [u8]) -> usize {
    let size = 4 + pads
        .clone()
        .map(|pad| PAD_HEADER + 4 * (recorded(&pad.buttons).len() + recorded(&pad.axes).len()))
        .sum::<usize>();
    if size > out.len() {
        return size;
    }
    let mut at = 0;
    let mut put = |bytes: &[u8]| {
        out[at..at + bytes.len()].copy_from_slice(bytes);
        at += bytes.len();
    };
    put(&(pads.clone().count() as u32).to_le_bytes());
    for pad in pads {
        let (buttons, axes) = (recorded(&pad.buttons), recorded(&pad.axes));
        put(&pad.id.to_le_bytes());
        put(&pad.vendor.to_le_bytes());
        put(&pad.product.to_le_bytes());
        put(&(buttons.len() as u16).to_le_bytes());
        put(&(axes.len() as u16).to_le_bytes());
        put(&[pad.flags, 0, 0, 0]);
        for value in buttons.iter().chain(axes) {
            put(&value.to_le_bytes());
        }
    }
    size
}

/// What `gamepad_rumble` asks for: motor strengths 0..1 and how long, in milliseconds.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rumble {
    pub strong: f32,
    pub weak: f32,
    pub left_trigger: f32,
    pub right_trigger: f32,
    pub duration_ms: u32,
}

impl Rumble {
    pub fn is_stop(&self) -> bool {
        self.duration_ms == 0
            || (self.strong <= 0.0
                && self.weak <= 0.0
                && self.left_trigger <= 0.0
                && self.right_trigger <= 0.0)
    }
}

/// What a backend did with a rumble request.
#[derive(Debug, PartialEq)]
pub enum Rumbled {
    Played,
    /// The controller has no motors this backend can drive.
    Unsupported,
    /// No connected controller has this id.
    NoPad,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_pads_little_endian_and_reports_the_size_needed() {
        let pad = Pad {
            id: 7,
            name: "pad".into(),
            vendor: 0x045e,
            product: 0x028e,
            flags: FLAG_STANDARD | FLAG_RUMBLE,
            buttons: vec![1.0, 0.5],
            axes: vec![-1.0],
        };
        let mut small = [0u8; 8];
        assert_eq!(encode([&pad].into_iter(), &mut small), 4 + 16 + 12);
        assert_eq!(small, [0; 8]);
        let mut out = [0u8; 32];
        assert_eq!(encode([&pad].into_iter(), &mut out), 32);
        assert_eq!(&out[..4], &1u32.to_le_bytes());
        assert_eq!(&out[4..8], &7u32.to_le_bytes());
        assert_eq!(&out[8..12], &[0x5e, 0x04, 0x8e, 0x02]);
        assert_eq!(&out[12..20], &[2, 0, 1, 0, 3, 0, 0, 0]);
        assert_eq!(&out[20..24], &1.0f32.to_le_bytes());
        assert_eq!(&out[24..28], &0.5f32.to_le_bytes());
        assert_eq!(&out[28..32], &(-1.0f32).to_le_bytes());
        let mut empty = [0u8; 4];
        assert_eq!(encode(std::iter::empty::<&Pad>(), &mut empty), 4);
        assert_eq!(empty, [0; 4]);
    }

    #[test]
    fn a_device_with_more_than_255_buttons_keeps_the_next_pad_where_its_count_says() {
        let many = Pad {
            id: 1,
            name: "keys".into(),
            vendor: 0,
            product: 0,
            flags: 0,
            buttons: vec![1.0; 300],
            axes: vec![0.25],
        };
        let next = Pad {
            id: 2,
            name: "pad".into(),
            vendor: 0,
            product: 0,
            flags: FLAG_STANDARD,
            buttons: vec![1.0],
            axes: vec![],
        };
        let mut out = vec![0u8; encode([&many, &next].into_iter(), &mut [])];
        encode([&many, &next].into_iter(), &mut out);
        let u16_at = |at: usize| usize::from(u16::from_le_bytes([out[at], out[at + 1]]));
        let (buttons, axes) = (u16_at(4 + 8), u16_at(4 + 10));
        assert_eq!((buttons, axes), (300, 1));
        let after = 4 + 16 + 4 * (buttons + axes);
        assert_eq!(
            &out[after..after + 4],
            &2u32.to_le_bytes(),
            "the second pad starts after the first's values"
        );
        assert_eq!(out[after + 12], FLAG_STANDARD);
        assert_eq!(out.len(), after + 16 + 4);
    }

    #[test]
    fn a_press_released_between_polls_shows_in_the_first_and_its_release_in_the_next() {
        let mut presses = Presses::default();
        presses.note(&[1.0, 0.0]);
        presses.note(&[0.0, 0.0]);
        let mut polled = [0.0, 0.0];
        assert!(presses.show(&mut polled), "the next frame polls again");
        assert_eq!(polled, [1.0, 0.0]);
        let mut polled = [0.0, 0.0];
        assert!(!presses.show(&mut polled));
        assert_eq!(polled, [0.0, 0.0]);
        presses.note(&[1.0, 0.5]);
        let mut held = [1.0, 0.5];
        assert!(!presses.show(&mut held), "held buttons show as they are");
        assert_eq!(held, [1.0, 0.5]);
    }
}
