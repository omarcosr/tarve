//! A Rust app runs no JSON and no wire protocol: a counter (examples/rust-counter, as cargo builds
//! it, and on Windows as `tarve package --format setup` builds it too: feature `installer` with a
//! setup manifest baked in) links neither serde_json's parser nor its `Value` (markup gives native
//! typed values, the installer reads its manifest and record itself), nor native's event JSON,
//! its JSON and wire command readers or its protocol check, which only the hosts that talk to
//! native through its C ABI use. Each gives itself away by a text it keeps in the executable: a
//! message, or a source file its panic locations name. This test's own executable, which parses
//! and writes JSON values, shows serde_json's would be seen; native's are checked to be in its
//! sources still.
use std::ffi::OsStr;
use std::path::Path;

mod support;

/// serde_json's parser: messages of its errors and the files that read text ("expected value" alone
/// is no sign: zune-core's JPEG errors say it too).
const PARSER_MESSAGES: &[&str] = &[
    "EOF while parsing",
    "trailing characters",
    "expected `,` or `]`",
];
const PARSER_FILES: &[&str] = &["src/de.rs", "src/read.rs"];
/// serde_json's `Value`: the error its `Display` writes through, and its files (`src/value/…`).
const VALUE_MESSAGE: &str = "fmt error";
const VALUE_FILES: &str = "src/value/";
/// The image decoders (zune-jpeg's), which the setup's icon, decoded by the build, does not need.
const IMAGE_DECODER: &str = "Bad Huffman Table";

/// Native's code for its JSON and wire hosts, each by a message only it has, in its source file:
/// the event JSON writer, the protocol check, the JSON command reader and the wire frame reader.
const WIRE: &[(&str, &str)] = &[
    ("src/event.rs", "an event is JSON"),
    ("src/bridge.rs", "Protocol version mismatch"),
    (
        "src/protocol/decode.rs",
        "a command: an object with a `type`",
    ),
    ("src/protocol/wire.rs", "Not a Tarve wire frame"),
];
/// The native files that hold nothing else (event.rs and bridge.rs hold a Rust app's code too).
const WIRE_FILES: &[&str] = &[
    "src\\protocol\\decode.rs",
    "src\\protocol\\wire.rs",
    "src/protocol/decode.rs",
    "src/protocol/wire.rs",
];
/// A setup manifest as packages/core/setup-build.ts writes one (the keys `Manifest::parse` needs).
const SETUP_MANIFEST: &str = r#"{"name":"Contador","version":"1.0.0","appId":"Acme.Contador","executable":"Contador.exe","directory":"Contador","shortcutName":"Contador","languages":["en","pt-BR"]}"#;

fn holds(exe: &[u8], text: &str) -> bool {
    exe.windows(text.len())
        .any(|window| window == text.as_bytes())
}

/// The files of serde_json `exe` names, as `src/...`.
fn serde_json_files(exe: &[u8]) -> Vec<String> {
    let path_byte = |byte: u8| byte.is_ascii_graphic() && !b"\"'<>|*?".contains(&byte);
    let mut files = Vec::new();
    for at in 0..exe.len() {
        let Some(version) = exe[at..].strip_prefix(b"serde_json-") else {
            continue;
        };
        if at > 0 && !matches!(exe[at - 1], b'\\' | b'/')
            || !version.first().is_some_and(u8::is_ascii_digit)
        {
            continue;
        }
        let end = version
            .iter()
            .position(|&byte| !path_byte(byte))
            .unwrap_or(version.len());
        let file = String::from_utf8_lossy(&version[..end]).replace('\\', "/");
        if let Some((_, path)) = file.split_once('/')
            && !files.iter().any(|known| known == path)
        {
            files.push(path.to_string());
        }
    }
    files
}

#[test]
fn a_counter_links_no_json_parser_and_no_wire_protocol() {
    let error = serde_json::from_str::<serde_json::Value>("{")
        .unwrap_err()
        .to_string();
    let written = std::hint::black_box(serde_json::Value::from(0.5)).to_string();
    let own = std::fs::read(std::env::current_exe().unwrap()).unwrap();
    for message in PARSER_MESSAGES.iter().chain([&VALUE_MESSAGE]) {
        assert!(
            holds(&own, message),
            "this test's executable does not hold {message:?} ({error}, {written})"
        );
    }
    let own_files = serde_json_files(&own);
    for file in PARSER_FILES {
        assert!(
            own_files.iter().any(|known| known == file),
            "this test's executable names no serde_json {file}: {own_files:?}"
        );
    }
    assert!(
        own_files.iter().any(|known| known.starts_with(VALUE_FILES)),
        "this test's executable names no serde_json {VALUE_FILES}: {own_files:?}"
    );
    let native = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../native");
    for (file, message) in WIRE {
        let source = std::fs::read_to_string(native.join(file)).unwrap();
        assert!(
            source.contains(message),
            "native/{file} no longer says {message:?}: name what gives it away now"
        );
    }

    unlinked(&support::example("counter"));
    if cfg!(windows) {
        let manifest = Path::new(env!("CARGO_TARGET_TMPDIR")).join("no-json-setup-manifest.json");
        // Written again only when it changes: the build includes the file, and a newer one builds tarve again.
        if std::fs::read_to_string(&manifest).ok().as_deref() != Some(SETUP_MANIFEST) {
            std::fs::write(&manifest, SETUP_MANIFEST).unwrap();
        }
        let env = [
            ("TARVE_SETUP_MANIFEST_FILE", manifest.as_os_str()),
            ("TARVE_SETUP_EXECUTABLE", OsStr::new("Contador.exe")),
        ];
        unlinked(&support::example_built("counter", "installer", &env));
    }
}

/// `counter` holds none of what gives away serde_json's parser or `Value`, native's JSON and wire code, or the image decoders.
fn unlinked(counter: &Path) {
    let exe = std::fs::read(counter).unwrap();
    let found: Vec<&str> = PARSER_MESSAGES
        .iter()
        .chain([&VALUE_MESSAGE, &IMAGE_DECODER])
        .chain(WIRE.iter().map(|(_, message)| message))
        .copied()
        .filter(|text| holds(&exe, text))
        .collect();
    assert!(found.is_empty(), "{} holds {found:?}", counter.display());
    let files: Vec<String> = serde_json_files(&exe)
        .into_iter()
        .filter(|file| PARSER_FILES.contains(&file.as_str()) || file.starts_with(VALUE_FILES))
        .collect();
    assert!(
        files.is_empty(),
        "{} links serde_json's parser or Value: {files:?}",
        counter.display()
    );
    let sources: Vec<&str> = WIRE_FILES
        .iter()
        .copied()
        .filter(|file| holds(&exe, file))
        .collect();
    assert!(
        sources.is_empty(),
        "{} links native's wire readers: {sources:?}",
        counter.display()
    );
}
