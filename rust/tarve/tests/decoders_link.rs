//! A counter links none of the image decoders: they sit behind tarve_native's codec slots, which
//! only what puts image data into the protocol fills (`image_codecs`). What gives a decoder away
//! is its crate's source paths, which its panic locations keep in the executable: none may be in
//! the counter example (examples/counter.rs) as cargo builds it, and this test's own executable,
//! which fills the slots, shows they would be seen.
mod support;

/// Each decoder crate, with the part of its sources that decodes (all of it where empty). The
/// `png` crate is not one: text needs its decoder, vello's for emoji drawn from PNG bitmaps.
const DECODERS: &[(&str, &str)] = &[
    ("jpeg-decoder", ""),
    ("zune-jpeg", ""),
    ("image-webp", ""),
    ("gif", ""),
    ("image", "src/codecs"),
];

/// The decoder source files `exe` names, as `crate-version/path`.
fn decoder_files(exe: &[u8]) -> Vec<String> {
    let path_byte = |byte: u8| byte.is_ascii_graphic() && !b"\"'<>|*?".contains(&byte);
    let mut files = Vec::new();
    for at in 0..exe.len() {
        if !matches!(exe[at], b'\\' | b'/') {
            continue;
        }
        let rest = &exe[at + 1..];
        for (name, part) in DECODERS {
            let Some(version) = rest
                .strip_prefix(name.as_bytes())
                .and_then(|rest| rest.strip_prefix(b"-"))
            else {
                continue;
            };
            if !version.first().is_some_and(u8::is_ascii_digit) {
                continue;
            }
            let end = version
                .iter()
                .position(|&byte| !path_byte(byte))
                .unwrap_or(version.len());
            let file = String::from_utf8_lossy(&rest[..name.len() + 1 + end]).replace('\\', "/");
            let path = file.split_once('/').map_or("", |(_, path)| path);
            if path.starts_with(part) && !files.contains(&file) {
                files.push(file);
            }
        }
    }
    files
}

#[test]
fn a_counter_links_no_image_decoder() {
    std::hint::black_box(tarve::host::install_image_codecs as fn());
    let own = decoder_files(&std::fs::read(std::env::current_exe().unwrap()).unwrap());
    for (name, _) in DECODERS {
        assert!(
            own.iter().any(|file| file.starts_with(&format!("{name}-"))),
            "this test's executable names no file of {name}: {own:?}"
        );
    }
    let counter = support::example("counter");
    let found = decoder_files(&std::fs::read(&counter).unwrap());
    assert!(
        found.is_empty(),
        "{} links image decoders: {found:#?}",
        counter.display()
    );
}
