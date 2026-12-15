//! The XSETTINGS property (`_XSETTINGS_SETTINGS`, freedesktop's XSETTINGS specification): a
//! byte-order byte, a serial, then each setting's type, name, serial and value.

/// The integer setting `name` of `data`; None when it has none or `data` is cut short.
pub(crate) fn int_setting(data: &[u8], name: &str) -> Option<i32> {
    // MSBFirst is 1, LSBFirst 0.
    let big = *data.first()? == 1;
    let u16_at = |at: usize| -> Option<u16> {
        let bytes = data.get(at..at + 2)?.try_into().ok()?;
        Some(if big {
            u16::from_be_bytes(bytes)
        } else {
            u16::from_le_bytes(bytes)
        })
    };
    let u32_at = |at: usize| -> Option<u32> {
        let bytes = data.get(at..at + 4)?.try_into().ok()?;
        Some(if big {
            u32::from_be_bytes(bytes)
        } else {
            u32::from_le_bytes(bytes)
        })
    };
    let padded = |length: usize| length.div_ceil(4) * 4;
    let mut at = 12;
    for _ in 0..u32_at(8)? {
        let kind = *data.get(at)?;
        let name_length = usize::from(u16_at(at + 2)?);
        let key = data.get(at + 4..at + 4 + name_length)?;
        // The name, its padding and the setting's last-change serial.
        at += 4 + padded(name_length) + 4;
        let value = at;
        at += match kind {
            0 => 4,
            1 => 4 + padded(usize::try_from(u32_at(at)?).ok()?),
            2 => 8,
            _ => return None,
        };
        if kind == 0 && key == name.as_bytes() {
            return u32_at(value).map(|value| value as i32);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::int_setting;

    /// The property as the specification lays it out, in either byte order.
    fn property(big: bool) -> Vec<u8> {
        let u16b = |value: u16| {
            if big {
                value.to_be_bytes()
            } else {
                value.to_le_bytes()
            }
        };
        let u32b = |value: u32| {
            if big {
                value.to_be_bytes()
            } else {
                value.to_le_bytes()
            }
        };
        let mut data = vec![u8::from(big), 0, 0, 0];
        data.extend(u32b(7));
        data.extend(u32b(4));
        let head = |data: &mut Vec<u8>, kind: u8, name: &str| {
            data.extend([kind, 0]);
            data.extend(u16b(name.len() as u16));
            data.extend(name.as_bytes());
            data.resize(data.len().div_ceil(4) * 4, 0);
            data.extend(u32b(3));
        };
        head(&mut data, 1, "Net/ThemeName");
        data.extend(u32b(7));
        data.extend(b"Adwaita\0");
        head(&mut data, 2, "Gtk/Color");
        data.extend([1, 2, 3, 4, 5, 6, 7, 8]);
        head(&mut data, 0, "Net/DoubleClickTime");
        data.extend(u32b(250));
        head(&mut data, 0, "Net/DoubleClickDistance");
        data.extend(u32b(8));
        data
    }

    #[test]
    fn integer_settings_are_found_past_strings_and_colours_in_either_byte_order() {
        for big in [false, true] {
            let data = property(big);
            assert_eq!(
                int_setting(&data, "Net/DoubleClickTime"),
                Some(250),
                "{big}"
            );
            assert_eq!(
                int_setting(&data, "Net/DoubleClickDistance"),
                Some(8),
                "{big}"
            );
            assert_eq!(
                int_setting(&data, "Net/ThemeName"),
                None,
                "a string is no integer"
            );
            assert_eq!(int_setting(&data, "Net/CursorBlinkTime"), None);
        }
    }

    #[test]
    fn a_property_cut_short_gives_nothing() {
        let data = property(false);
        assert_eq!(
            int_setting(&data[..data.len() - 2], "Net/DoubleClickDistance"),
            None
        );
        assert_eq!(int_setting(&[], "Net/DoubleClickTime"), None);
    }
}
