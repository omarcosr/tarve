//! SDL game controller mappings (the format of SDL_GameControllerDB) applied to a device's raw
//! buttons, axes and hats, which give the W3C "standard" layout to Linux evdev devices.
//!
//! A mapping line is `<guid>,<name>,<output>:<input>,...`: outputs are SDL's names (`a`, `leftx`,
//! `+lefty`…), inputs the device's n-th button (`b3`), axis (`a2`, `-a1`, `+a5`, `a3~`) or hat
//! direction (`h0.4`), numbered as SDL's Linux joystick driver numbers them.

use crate::pad::{STANDARD_AXES, STANDARD_BUTTONS, button};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Range {
    Full,
    Positive,
    Negative,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Input {
    Button(usize),
    Axis {
        index: usize,
        range: Range,
        invert: bool,
    },
    Hat {
        index: usize,
        mask: u8,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Output {
    /// A W3C standard button.
    Button(usize),
    /// A W3C standard axis.
    Axis { index: usize, range: Range },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mapping {
    pub name: String,
    pub bindings: Vec<(Output, Input)>,
}

/// A device's raw state as SDL numbers it: buttons pressed, axes in -1..1, hats as SDL's
/// direction masks (1 up, 2 right, 4 down, 8 left).
pub struct Raw<'a> {
    pub buttons: &'a [bool],
    pub axes: &'a [f32],
    pub hats: &'a [u8],
}

pub type Guid = [u8; 16];

fn output(name: &str) -> Option<Output> {
    let (range, name) = match name.as_bytes().first() {
        Some(b'+') => (Range::Positive, &name[1..]),
        Some(b'-') => (Range::Negative, &name[1..]),
        _ => (Range::Full, name),
    };
    let standard = match name {
        "a" => button::A,
        "b" => button::B,
        "x" => button::X,
        "y" => button::Y,
        "leftshoulder" => button::LEFT_SHOULDER,
        "rightshoulder" => button::RIGHT_SHOULDER,
        "lefttrigger" => button::LEFT_TRIGGER,
        "righttrigger" => button::RIGHT_TRIGGER,
        "back" => button::BACK,
        "start" => button::START,
        "leftstick" => button::LEFT_STICK,
        "rightstick" => button::RIGHT_STICK,
        "dpup" => button::DPAD_UP,
        "dpdown" => button::DPAD_DOWN,
        "dpleft" => button::DPAD_LEFT,
        "dpright" => button::DPAD_RIGHT,
        "guide" => button::GUIDE,
        "leftx" => return Some(Output::Axis { index: 0, range }),
        "lefty" => return Some(Output::Axis { index: 1, range }),
        "rightx" => return Some(Output::Axis { index: 2, range }),
        "righty" => return Some(Output::Axis { index: 3, range }),
        // misc1, paddles, touchpad: no place in the standard layout.
        _ => return None,
    };
    Some(Output::Button(standard))
}

fn input(text: &str) -> Option<Input> {
    let (range, text) = match text.as_bytes().first() {
        Some(b'+') => (Range::Positive, &text[1..]),
        Some(b'-') => (Range::Negative, &text[1..]),
        _ => (Range::Full, text),
    };
    let (invert, text) = match text.strip_suffix('~') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let kind = text.as_bytes().first()?;
    let rest = &text[1..];
    match kind {
        b'b' if range == Range::Full && !invert => Some(Input::Button(rest.parse().ok()?)),
        b'a' => Some(Input::Axis {
            index: rest.parse().ok()?,
            range,
            invert,
        }),
        b'h' if range == Range::Full && !invert => {
            let (hat, mask) = rest.split_once('.')?;
            Some(Input::Hat {
                index: hat.parse().ok()?,
                mask: mask.parse().ok()?,
            })
        }
        _ => None,
    }
}

pub fn parse_guid(text: &str) -> Option<Guid> {
    if text.len() != 32 {
        return None;
    }
    let mut guid = [0u8; 16];
    for (index, byte) in guid.iter_mut().enumerate() {
        *byte = u8::from_str_radix(text.get(index * 2..index * 2 + 2)?, 16).ok()?;
    }
    Some(guid)
}

impl Mapping {
    /// Parses one line; `None` for comments, other platforms' lines and malformed ones.
    pub fn parse(line: &str) -> Option<(Guid, Mapping)> {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            return None;
        }
        let mut fields = line.split(',');
        let guid = parse_guid(fields.next()?)?;
        let name = fields.next()?.to_string();
        let mut bindings = Vec::new();
        for field in fields {
            let Some((key, value)) = field.split_once(':') else {
                continue;
            };
            if key == "platform" {
                if value != "Linux" {
                    return None;
                }
                continue;
            }
            if let (Some(output), Some(input)) = (output(key), input(value)) {
                bindings.push((output, input));
            }
        }
        Some((guid, Mapping { name, bindings }))
    }

    /// The W3C standard buttons (0..1) and axes (-1..1) of `raw`.
    pub fn apply(
        &self,
        raw: &Raw,
        buttons: &mut [f32; STANDARD_BUTTONS],
        axes: &mut [f32; STANDARD_AXES],
    ) {
        buttons.fill(0.0);
        axes.fill(0.0);
        for (output, input) in &self.bindings {
            // A full-range axis value (-1..1), or how far a button, hat or half axis is held (0..1).
            let (full, held) = match *input {
                Input::Button(index) => (
                    None,
                    if raw.buttons.get(index) == Some(&true) {
                        1.0
                    } else {
                        0.0
                    },
                ),
                Input::Hat { index, mask } => (
                    None,
                    if raw.hats.get(index).is_some_and(|hat| hat & mask != 0) {
                        1.0
                    } else {
                        0.0
                    },
                ),
                Input::Axis {
                    index,
                    range,
                    invert,
                } => {
                    let value = raw.axes.get(index).copied().unwrap_or(0.0);
                    let value = if invert { -value } else { value };
                    match range {
                        Range::Full => (Some(value), 0.0),
                        Range::Positive => (None, value.max(0.0)),
                        Range::Negative => (None, (-value).max(0.0)),
                    }
                }
            };
            match *output {
                Output::Button(index) => {
                    let value = full.map_or(held, |value| (value + 1.0) / 2.0);
                    buttons[index] = buttons[index].max(value.clamp(0.0, 1.0));
                }
                Output::Axis { index, range } => {
                    let value = match (full, range) {
                        (Some(value), Range::Full) => value,
                        (Some(value), Range::Positive) => (value + 1.0) / 2.0,
                        (Some(value), Range::Negative) => -(value + 1.0) / 2.0,
                        (None, Range::Full) => held * 2.0 - 1.0,
                        (None, Range::Positive) => held,
                        (None, Range::Negative) => -held,
                    };
                    axes[index] = (axes[index] + value).clamp(-1.0, 1.0);
                }
            }
        }
    }
}

/// The best mapping for `guid` among `lines`: the same GUID, else one whose CRC (bytes 2-3) or,
/// failing that, whose version (bytes 12-13) is left out of the comparison, as SDL matches.
pub fn lookup<'a>(sources: impl IntoIterator<Item = &'a str>, guid: &Guid) -> Option<Mapping> {
    let without_crc = |guid: &Guid| {
        let mut guid = *guid;
        guid[2] = 0;
        guid[3] = 0;
        guid
    };
    let without_version = |guid: &Guid| {
        let mut guid = without_crc(guid);
        guid[12] = 0;
        guid[13] = 0;
        guid
    };
    let mut best: Option<(u8, Mapping)> = None;
    for source in sources {
        for line in source.lines() {
            // A cheap filter first: the vendor and product bytes must be there.
            let Some(head) = line.get(..32) else { continue };
            let Some(candidate) = parse_guid(head) else {
                continue;
            };
            let level = if candidate == *guid {
                0
            } else if without_crc(&candidate) == without_crc(guid) {
                1
            } else if without_version(&candidate) == without_version(guid) {
                2
            } else {
                continue;
            };
            if best.as_ref().is_some_and(|(best, _)| *best <= level) {
                continue;
            }
            if let Some((_, mapping)) = Mapping::parse(line) {
                if level == 0 {
                    return Some(mapping);
                }
                best = Some((level, mapping));
            }
        }
    }
    best.map(|(_, mapping)| mapping)
}

/// SDL's GUID of an input device: bus, vendor, product and version, little-endian, or the bus
/// and the start of the name when the device has no vendor and product ids.
pub fn guid(bus: u16, vendor: u16, product: u16, version: u16, name: &str) -> Guid {
    let mut guid = [0u8; 16];
    guid[0..2].copy_from_slice(&bus.to_le_bytes());
    if vendor != 0 && product != 0 {
        guid[4..6].copy_from_slice(&vendor.to_le_bytes());
        guid[8..10].copy_from_slice(&product.to_le_bytes());
        guid[12..14].copy_from_slice(&version.to_le_bytes());
    } else {
        let bytes = name.as_bytes();
        let length = bytes.len().min(12);
        guid[4..4 + length].copy_from_slice(&bytes[..length]);
    }
    guid
}

#[cfg(test)]
mod tests {
    use super::*;

    const XBOX: &str = "030000005e0400008e02000014010000,Xbox 360 Controller,a:b0,b:b1,back:b6,dpdown:h0.4,dpleft:h0.8,dpright:h0.2,dpup:h0.1,guide:b8,leftshoulder:b4,leftstick:b9,lefttrigger:a2,leftx:a0,lefty:a1,rightshoulder:b5,rightstick:b10,righttrigger:a5,rightx:a3,righty:a4,start:b7,x:b2,y:b3,platform:Linux,";

    #[test]
    fn parses_a_database_line() {
        let (guid, mapping) = Mapping::parse(XBOX).unwrap();
        assert_eq!(guid, super::guid(3, 0x045e, 0x028e, 0x0114, "ignored"));
        assert_eq!(mapping.name, "Xbox 360 Controller");
        assert!(
            mapping
                .bindings
                .contains(&(Output::Button(button::A), Input::Button(0)))
        );
        assert!(mapping.bindings.contains(&(
            Output::Button(button::DPAD_LEFT),
            Input::Hat { index: 0, mask: 8 }
        )));
        assert!(mapping.bindings.contains(&(
            Output::Axis {
                index: 3,
                range: Range::Full
            },
            Input::Axis {
                index: 4,
                range: Range::Full,
                invert: false
            }
        )));
        assert_eq!(
            Mapping::parse(&XBOX.replace("platform:Linux", "platform:Windows")),
            None
        );
        assert_eq!(Mapping::parse("# comment"), None);
    }

    #[test]
    fn applies_buttons_hats_axes_and_triggers() {
        let (_, mapping) = Mapping::parse(XBOX).unwrap();
        let mut buttons_raw = [false; 11];
        buttons_raw[0] = true;
        buttons_raw[8] = true;
        let axes_raw = [0.5, -1.0, -1.0, 0.25, 1.0, 1.0];
        let raw = Raw {
            buttons: &buttons_raw,
            axes: &axes_raw,
            hats: &[1 | 2],
        };
        let (mut buttons, mut axes) = ([0.0; STANDARD_BUTTONS], [0.0; STANDARD_AXES]);
        mapping.apply(&raw, &mut buttons, &mut axes);
        assert_eq!(buttons[button::A], 1.0);
        assert_eq!(buttons[button::GUIDE], 1.0);
        assert_eq!(buttons[button::B], 0.0);
        // A trigger at rest is the axis minimum.
        assert_eq!(buttons[button::LEFT_TRIGGER], 0.0);
        assert_eq!(buttons[button::RIGHT_TRIGGER], 1.0);
        assert_eq!(buttons[button::DPAD_UP], 1.0);
        assert_eq!(buttons[button::DPAD_RIGHT], 1.0);
        assert_eq!(buttons[button::DPAD_DOWN], 0.0);
        assert_eq!(axes, [0.5, -1.0, 0.25, 1.0]);
    }

    #[test]
    fn applies_half_and_inverted_axes() {
        let line = "03000000aaaa0000bbbb000000000000,Odd,+leftx:b0,-leftx:b1,lefty:a0~,dpup:-a1,dpdown:+a1,righttrigger:+a2,platform:Linux,";
        let (_, mapping) = Mapping::parse(line).unwrap();
        let raw = Raw {
            buttons: &[false, true],
            axes: &[0.5, -0.75, -0.5],
            hats: &[],
        };
        let (mut buttons, mut axes) = ([0.0; STANDARD_BUTTONS], [0.0; STANDARD_AXES]);
        mapping.apply(&raw, &mut buttons, &mut axes);
        assert_eq!(axes[0], -1.0);
        assert_eq!(axes[1], -0.5);
        assert_eq!(buttons[button::DPAD_UP], 0.75);
        assert_eq!(buttons[button::DPAD_DOWN], 0.0);
        assert_eq!(buttons[button::RIGHT_TRIGGER], 0.0);
    }

    #[test]
    fn looks_up_exact_then_without_version() {
        let other = XBOX
            .replace("Xbox 360 Controller", "Any version")
            .replace("14010000", "99990000");
        let sources = [other.as_str(), XBOX];
        let exact = lookup(sources, &guid(3, 0x045e, 0x028e, 0x0114, "")).unwrap();
        assert_eq!(exact.name, "Xbox 360 Controller");
        let fallback = lookup(sources, &guid(3, 0x045e, 0x028e, 0x0777, "")).unwrap();
        assert_eq!(fallback.name, "Any version");
        assert_eq!(lookup(sources, &guid(3, 0x045e, 0x0001, 0x0114, "")), None);
    }

    #[test]
    fn the_embedded_database_parses_and_knows_the_xbox_360_pad() {
        let database = include_str!("../gamecontrollerdb.txt");
        let lines = database
            .lines()
            .filter(|line| !line.trim().is_empty() && !line.starts_with('#'));
        let (mut count, mut parsed) = (0, 0);
        for line in lines {
            count += 1;
            parsed += usize::from(Mapping::parse(line).is_some());
        }
        assert!(count > 500, "{count} entries");
        assert_eq!(parsed, count);
        let mapping = lookup([database], &guid(3, 0x045e, 0x028e, 0x0114, "")).unwrap();
        assert!(mapping.name.contains("Xbox 360"), "{}", mapping.name);
    }
}
