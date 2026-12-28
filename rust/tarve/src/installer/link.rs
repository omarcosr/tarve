//! Windows shortcuts (.lnk) after MS-SHLLINK, byte for byte as packages/core/src/shell-link.ts
//! writes them: the target as an item ID list and a LinkInfo local path, the working directory,
//! the description, the icon and the AppUserModelID the shell groups the app's windows under.

/// What a shortcut opens and how it shows.
pub(crate) struct ShellLink<'a> {
    /// An absolute path (`C:\…`).
    pub target: &'a str,
    pub working_directory: &'a str,
    pub description: &'a str,
    pub icon: &'a str,
    pub icon_index: i32,
    pub app_user_model_id: &'a str,
}

const HEADER_SIZE: usize = 0x4c;
const LINK_CLSID: [u8; 16] = [
    0x01, 0x14, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46,
];
/// {9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3}: System.AppUserModel.*; property 5 is the ID.
const APP_USER_MODEL_FORMAT: [u8; 16] = [
    0x55, 0x28, 0x4c, 0x9f, 0x79, 0x9f, 0x39, 0x4b, 0xa8, 0xd0, 0xe1, 0xd4, 0x2d, 0xe1, 0xd5, 0xf3,
];

fn utf16(out: &mut Vec<u8>, text: &str, terminated: bool) {
    for unit in text.encode_utf16().chain(terminated.then_some(0)) {
        out.extend_from_slice(&unit.to_le_bytes());
    }
}

/// The ANSI copy of a path: ASCII, other characters as `?`, NUL-terminated.
fn ansi(out: &mut Vec<u8>, text: &str) {
    out.extend(
        text.encode_utf16()
            .map(|unit| if unit < 0x80 { unit as u8 } else { b'?' }),
    );
    out.push(0);
}

fn u16_le(out: &mut Vec<u8>, value: usize) {
    out.extend_from_slice(&(value as u16).to_le_bytes());
}

fn u32_le(out: &mut Vec<u8>, value: usize) {
    out.extend_from_slice(&(value as u32).to_le_bytes());
}

/// StringData: a character count, then the UTF-16 text.
fn string_data(out: &mut Vec<u8>, text: &str) {
    u16_le(out, text.encode_utf16().count());
    utf16(out, text, false);
}

/// The LinkTargetIDList: My Computer, the drive, then each folder and the file, file items with
/// their ANSI name and a 0xBEEF0004 extension block holding the Unicode one.
fn id_list(out: &mut Vec<u8>, target: &str) {
    let mut parts = target.split(['\\', '/']).filter(|part| !part.is_empty());
    let drive = parts.next().unwrap_or_default();
    let parts: Vec<&str> = parts.collect();
    let mut list = vec![
        0x14, 0x00, 0x1f, 0x50, 0xe0, 0x4f, 0xd0, 0x20, 0xea, 0x3a, 0x69, 0x10, 0xa2, 0xd8, 0x08,
        0x00, 0x2b, 0x30, 0x30, 0x9d,
    ];
    let mut drive_item = vec![0x19, 0x00, 0x2f];
    ansi(&mut drive_item, &format!("{}\\", drive.to_uppercase()));
    drive_item.resize(0x19, 0);
    list.extend_from_slice(&drive_item);
    for (index, name) in parts.iter().enumerate() {
        let directory = index < parts.len() - 1;
        let mut padded = vec![if directory { 0x31 } else { 0x32 }, 0];
        u32_le(&mut padded, 0);
        u32_le(&mut padded, 0);
        u16_le(&mut padded, if directory { 0x10 } else { 0x20 });
        let primary: String = name
            .encode_utf16()
            .map(|unit| {
                if (0x20..=0x7e).contains(&unit) {
                    unit as u8 as char
                } else {
                    '_'
                }
            })
            .collect();
        ansi(&mut padded, &primary);
        if padded.len() % 2 == 1 {
            padded.push(0);
        }
        let mut long_name = Vec::new();
        utf16(&mut long_name, name, true);
        let mut extension = Vec::new();
        u16_le(
            &mut extension,
            2 + 2 + 4 + 4 + 4 + 2 + 2 + long_name.len() + 2,
        );
        u16_le(&mut extension, 3);
        u32_le(&mut extension, 0xbeef0004);
        u32_le(&mut extension, 0);
        u32_le(&mut extension, 0);
        u16_le(&mut extension, 0x14);
        u16_le(&mut extension, 0);
        extension.extend_from_slice(&long_name);
        u16_le(&mut extension, 2 + padded.len());
        u16_le(&mut list, 2 + padded.len() + extension.len());
        list.extend_from_slice(&padded);
        list.extend_from_slice(&extension);
    }
    u16_le(&mut list, 0);
    u16_le(out, list.len());
    out.extend_from_slice(&list);
}

/// LinkInfo: a VolumeID and the local base path, in ANSI and Unicode.
fn link_info(out: &mut Vec<u8>, target: &str) {
    let header_size = 0x24;
    let mut volume = Vec::new();
    for value in [0x11, 3, 0, 0x10] {
        u32_le(&mut volume, value);
    }
    volume.push(0);
    let mut base_path = Vec::new();
    ansi(&mut base_path, target);
    let mut base_path_unicode = Vec::new();
    utf16(&mut base_path_unicode, target, true);
    let volume_offset = header_size;
    let base_path_offset = volume_offset + volume.len();
    let suffix_offset = base_path_offset + base_path.len();
    let base_path_unicode_offset = suffix_offset + 1;
    let suffix_unicode_offset = base_path_unicode_offset + base_path_unicode.len();
    let size = suffix_unicode_offset + 2;
    for value in [
        size,
        header_size,
        1,
        volume_offset,
        base_path_offset,
        0,
        suffix_offset,
        base_path_unicode_offset,
        suffix_unicode_offset,
    ] {
        u32_le(out, value);
    }
    out.extend_from_slice(&volume);
    out.extend_from_slice(&base_path);
    out.push(0);
    out.extend_from_slice(&base_path_unicode);
    u16_le(out, 0);
}

/// A PropertyStoreDataBlock holding System.AppUserModel.ID.
fn app_user_model_block(out: &mut Vec<u8>, id: &str) {
    let mut text = Vec::new();
    utf16(&mut text, id, true);
    let characters = text.len() / 2;
    text.resize(text.len().div_ceil(4) * 4, 0);
    let mut value = Vec::new();
    u32_le(&mut value, 4 + 4 + 1 + 4 + 4 + text.len());
    u32_le(&mut value, 5);
    value.push(0);
    u16_le(&mut value, 0x1f);
    u16_le(&mut value, 0);
    u32_le(&mut value, characters);
    value.extend_from_slice(&text);
    let storage_size = 4 + 4 + 16 + value.len() + 4;
    u32_le(out, 8 + storage_size + 4);
    u32_le(out, 0xa0000009);
    u32_le(out, storage_size);
    u32_le(out, 0x53505331);
    out.extend_from_slice(&APP_USER_MODEL_FORMAT);
    out.extend_from_slice(&value);
    u32_le(out, 0);
    u32_le(out, 0);
}

impl ShellLink<'_> {
    /// The bytes of the .lnk file; `None` unless the target is an absolute Windows path.
    pub(crate) fn bytes(&self) -> Option<Vec<u8>> {
        let target = self.target.as_bytes();
        if target.len() < 3
            || !target[0].is_ascii_alphabetic()
            || target[1] != b':'
            || target[2] != b'\\'
        {
            return None;
        }
        let mut flags = 0x01 | 0x02 | 0x80;
        let mut strings = Vec::new();
        for (text, flag) in [
            (self.description, 0x04),
            (self.working_directory, 0x10),
            (self.icon, 0x40),
        ] {
            if !text.is_empty() {
                flags |= flag;
                string_data(&mut strings, text);
            }
        }
        let mut out = Vec::with_capacity(1024);
        u32_le(&mut out, HEADER_SIZE);
        out.extend_from_slice(&LINK_CLSID);
        out.resize(20, 0);
        u32_le(&mut out, flags);
        u32_le(&mut out, 0x80);
        out.resize(56, 0);
        out.extend_from_slice(&self.icon_index.to_le_bytes());
        u32_le(&mut out, 1);
        out.resize(HEADER_SIZE, 0);
        id_list(&mut out, self.target);
        link_info(&mut out, self.target);
        out.extend_from_slice(&strings);
        if !self.app_user_model_id.is_empty() {
            app_user_model_block(&mut out, self.app_user_model_id);
        }
        u32_le(&mut out, 0);
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// packages/core/src/shell-link.ts `createShellLink` of the same options, in hex (written by Bun).
    const TYPESCRIPT: &str = include_str!("link.test.hex");

    #[test]
    fn links_are_the_bytes_typescript_writes() {
        let link = ShellLink {
            target: r"C:\Users\José\AppData\Local\Programs\Acme Notes\AcmeNotes.exe",
            working_directory: r"C:\Users\José\AppData\Local\Programs\Acme Notes",
            description: "Notes ✓",
            icon: r"C:\Users\José\AppData\Local\Programs\Acme Notes\AcmeNotes.exe",
            icon_index: 0,
            app_user_model_id: "Acme.Notes",
        };
        let hex: String = link
            .bytes()
            .expect("an absolute target")
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        assert_eq!(hex, TYPESCRIPT.trim());
        assert!(
            ShellLink {
                target: r"relative\App.exe",
                ..link
            }
            .bytes()
            .is_none()
        );
    }
}
