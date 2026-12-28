//! Registers the files of `src/components` and `src/elements` (`$OUT_DIR/components.rs`,
//! `$OUT_DIR/elements.rs`, included by each folder's `mod.rs`), so a new component or element is a
//! new file and no shared one changes: each file the folder's `mod.rs` does not declare itself
//! becomes a module whose public items the folder re-exports, and every tag a file declares (a
//! `tag!(Name, ..)`, an `intrinsic!` entry `name: Name = ..;`, an `impl .. Tag for Name<..>`) is
//! listed in the folder's `TAGS` (`surface::describe`), a generic one as `Name<()>`.
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

fn main() {
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    for folder in ["components", "elements"] {
        let dir = root.join("src").join(folder);
        println!("cargo:rerun-if-changed={}", dir.display());
        let declared = declared(&read(&dir.join("mod.rs")));
        let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
            .unwrap_or_else(|error| panic!("{}: {error}", dir.display()))
            .filter_map(|entry| {
                let path = entry.ok()?.path();
                (path.extension()? == "rs" && path.file_stem()? != "mod").then_some(path)
            })
            .collect();
        files.sort();
        let mut code = String::new();
        let mut tags = Vec::new();
        for path in &files {
            let name = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .expect("a file name")
                .to_string();
            let source = read(path);
            if !declared.contains(&name) {
                let file = path.to_str().expect("a UTF-8 path");
                writeln!(code, "#[path = {file:?}]\npub(crate) mod {name};\n#[allow(unused_imports)]\npub use {name}::*;").unwrap();
            }
            tags.extend(
                tags_of(&source)
                    .into_iter()
                    .map(|tag| format!("{name}::{tag}::INFO")),
            );
        }
        if folder == "components" {
            // Control flow components (`AnimatePresence`, `ErrorBoundary`) build no element of their
            // own: each file declares its `INFO` by hand.
            let control = root.join("src").join("control");
            println!("cargo:rerun-if-changed={}", control.display());
            let mut sources: Vec<PathBuf> = std::fs::read_dir(&control)
                .unwrap_or_else(|error| panic!("{}: {error}", control.display()))
                .filter_map(|entry| entry.ok().map(|entry| entry.path()))
                .filter(|path| path.extension().is_some_and(|extension| extension == "rs"))
                .collect();
            sources.sort();
            for path in sources {
                if read(&path)
                    .lines()
                    .any(|line| line.trim_start().starts_with("pub(crate) const INFO: &"))
                {
                    let name = path
                        .file_stem()
                        .and_then(|stem| stem.to_str())
                        .expect("a file name");
                    tags.push(format!("crate::control::{name}::INFO"));
                }
            }
        }
        writeln!(
            code,
            "/// Every tag this folder's files declare (`surface::describe`).\n#[cfg(feature = \"testing\")]\npub(crate) const TAGS: &[&crate::surface::TagInfo] = {{\n    use crate::elements::Tag;\n    &[{}]\n}};",
            tags.join(", ")
        )
        .unwrap();
        let target = out.join(format!("{folder}.rs"));
        if std::fs::read_to_string(&target).ok().as_deref() != Some(code.as_str()) {
            std::fs::write(&target, code)
                .unwrap_or_else(|error| panic!("{}: {error}", target.display()));
        }
    }
    app_metadata(&out);
    if std::env::var_os("CARGO_FEATURE_INSTALLER").is_some() {
        setup(&out);
    }
    style_keys(&root, &out);
    // This build's features, which tests/support builds an example with (no feature name has a `-`,
    // which cargo's variable writes as `_`).
    let mut features: Vec<String> = std::env::vars()
        .filter_map(|(key, _)| key.strip_prefix("CARGO_FEATURE_").map(str::to_lowercase))
        .collect();
    features.sort();
    println!("cargo:rustc-env=TARVE_FEATURES={}", features.join(","));
}

/// `$OUT_DIR/style_keys.rs`, included by `style::keys`: a constant per style key, named as markup
/// names it (`width`, `_2xl`), read from tarve-style's schema and host key lists, so that `style!`
/// finds a key by name resolution instead of evaluating a lookup for each entry.
fn style_keys(root: &Path, out: &Path) {
    let style = root.join("../../native/crates/tarve-style/src");
    let mut code = String::new();
    let mut all = Vec::new();
    for (file, kind, opener) in [
        ("schema.rs", "Style", "style_schema! {"),
        ("host.rs", "Host", "host_keys! {"),
    ] {
        let path = style.join(file);
        println!("cargo:rerun-if-changed={}", path.display());
        let source = read(&path);
        let at = source
            .rfind(opener)
            .unwrap_or_else(|| panic!("{}: no `{opener}`", path.display()));
        let block = &source[at + opener.len()..];
        let block = &block[..block.find("\n}").unwrap_or(block.len())];
        for line in block.lines() {
            let line = line.trim();
            let variant = ident(line);
            let Some(rest) = line[variant.len()..].strip_prefix(" \"") else {
                continue;
            };
            let Some(name) = rest.split('"').next() else {
                continue;
            };
            let rust = if name.starts_with(|c: char| c.is_ascii_digit()) {
                format!("_{name}")
            } else {
                format!("r#{name}")
            };
            let key = format!("AnyKey::{kind}({kind}Key::{variant})");
            writeln!(code, "pub const {rust}: AnyKey = {key};").unwrap();
            all.push(format!("({name:?}, {key})"));
        }
    }
    assert!(
        all.len() > 200,
        "style_keys: only {} keys read from tarve-style",
        all.len()
    );
    writeln!(code, "/// Every key with its name (a test checks it against the schema).\npub const ALL: &[(&str, AnyKey)] = &[{}];", all.join(", ")).unwrap();
    let target = out.join("style_keys.rs");
    if std::fs::read_to_string(&target).ok().as_deref() != Some(code.as_str()) {
        std::fs::write(&target, code)
            .unwrap_or_else(|error| panic!("{}: {error}", target.display()));
    }
}

/// What `tarve build`, `tarve run` and `tarve dev` give the app, read here so that the app reads no
/// JSON (`$OUT_DIR/app_metadata.rs`, included by `src/api/window_state.rs`): `BAKED_METADATA`, the
/// metadata of the JSON file `TARVE_APP_METADATA_FILE` names (`tarve build`: `TARVE_APP_METADATA`'s
/// packaged form), else of `TARVE_APP_METADATA` (`tarve run`, `tarve dev`, a `cargo run` with it
/// set), else none; and `BAKED_ICON`, the PNG or ICO `TARVE_APP_ICON_FILE` names, `None` without
/// it. Both files are named by absolute paths.
fn app_metadata(out: &Path) {
    let mut code = String::new();
    for variable in [
        "TARVE_APP_METADATA_FILE",
        "TARVE_APP_METADATA",
        "TARVE_APP_ICON_FILE",
    ] {
        println!("cargo:rerun-if-env-changed={variable}");
    }
    let baked = std::env::var_os("TARVE_APP_METADATA_FILE")
        .filter(|value| !value.is_empty())
        .map(|path| {
            let path = PathBuf::from(path);
            assert!(
                path.is_absolute(),
                "TARVE_APP_METADATA_FILE must be an absolute path: {}",
                path.display()
            );
            println!("cargo:rerun-if-changed={}", path.display());
            let bytes = std::fs::read(&path).unwrap_or_else(|error| {
                panic!("TARVE_APP_METADATA_FILE {}: {error}", path.display())
            });
            let text = String::from_utf8(bytes).unwrap_or_else(|_| {
                panic!("TARVE_APP_METADATA_FILE {} is not UTF-8", path.display())
            });
            let metadata: serde_json::Value = serde_json::from_str(&text)
                .ok()
                .filter(serde_json::Value::is_object)
                .unwrap_or_else(|| {
                    panic!(
                        "TARVE_APP_METADATA_FILE {} is not a JSON object",
                        path.display()
                    )
                });
            metadata
        });
    // A variable that is no JSON object names nothing, as the app took it before.
    let metadata =
        baked.or_else(|| serde_json::from_str(&std::env::var("TARVE_APP_METADATA").ok()?).ok());
    writeln!(
        code,
        "pub(crate) const BAKED_METADATA: BakedMetadata = {};",
        metadata_literal(metadata.as_ref())
    )
    .unwrap();
    let icon = match std::env::var_os("TARVE_APP_ICON_FILE").filter(|value| !value.is_empty()) {
        None => "None".to_string(),
        Some(path) => {
            let path = PathBuf::from(path);
            assert!(
                path.is_absolute(),
                "TARVE_APP_ICON_FILE must be an absolute path: {}",
                path.display()
            );
            let bytes = std::fs::read(&path)
                .unwrap_or_else(|error| panic!("TARVE_APP_ICON_FILE {}: {error}", path.display()));
            let png = bytes.starts_with(b"\x89PNG\r\n\x1a\n");
            let ico = bytes.len() >= 6 && bytes.starts_with(&[0, 0, 1, 0]);
            assert!(
                png || ico,
                "TARVE_APP_ICON_FILE {} is not a PNG or ICO file",
                path.display()
            );
            let file = path.to_str().unwrap_or_else(|| {
                panic!("TARVE_APP_ICON_FILE {} is not a UTF-8 path", path.display())
            });
            format!("Some(include_bytes!({file:?}).as_slice())")
        }
    };
    writeln!(code, "pub(crate) const BAKED_ICON: Option<&[u8]> = {icon};").unwrap();
    code += &icon_pixels(out);
    let target = out.join("app_metadata.rs");
    if std::fs::read_to_string(&target).ok().as_deref() != Some(code.as_str()) {
        std::fs::write(&target, code)
            .unwrap_or_else(|error| panic!("{}: {error}", target.display()));
    }
}

/// `metadata`'s fields as a `BakedMetadata` literal: each string where it is one, `packaged` where
/// it is true.
fn metadata_literal(metadata: Option<&serde_json::Value>) -> String {
    let field = |key: &str| metadata.and_then(|metadata| metadata.get(key));
    let text = |key: &str| {
        field(key)
            .and_then(serde_json::Value::as_str)
            .map_or_else(|| "None".to_string(), |text| format!("Some({text:?})"))
    };
    let packaged = field("packaged")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    format!(
        "BakedMetadata {{ name: {}, app_id: {}, version: {}, icon: {}, packaged: {packaged} }}",
        text("name"),
        text("appId"),
        text("version"),
        text("icon")
    )
}

/// What `tarve package --format setup` bakes into an app built with the `installer` feature
/// (`$OUT_DIR/setup.rs`, included by `src/installer/mod.rs`): `BAKED_SETUP_RECORD`, the setup
/// manifest (JSON) of the file `TARVE_SETUP_MANIFEST_FILE` names, an absolute path, in a section of
/// its own (`SETUP_SECTION`), which `tarve release` finds through the executable's section headers;
/// `BAKED_SETUP_EXECUTABLE`, `BAKED_SETUP_FILE` and `BAKED_SETUP_NAME`, the installed executable's
/// and the setup's file names and the app's name (`TARVE_SETUP_EXECUTABLE`, `TARVE_SETUP_FILE`,
/// `TARVE_SETUP_NAME`); each `None` without its variable.
fn setup(out: &Path) {
    const SETUP_SECTION: &str = ".tsetup";
    let mut code = String::new();
    for variable in [
        "TARVE_SETUP_MANIFEST_FILE",
        "TARVE_SETUP_EXECUTABLE",
        "TARVE_SETUP_FILE",
        "TARVE_SETUP_NAME",
    ] {
        println!("cargo:rerun-if-env-changed={variable}");
    }
    match std::env::var_os("TARVE_SETUP_MANIFEST_FILE").filter(|value| !value.is_empty()) {
        None => code += "pub(crate) static BAKED_SETUP_RECORD: Option<&[u8]> = None;\n",
        Some(path) => {
            let path = PathBuf::from(path);
            assert!(
                path.is_absolute(),
                "TARVE_SETUP_MANIFEST_FILE must be an absolute path: {}",
                path.display()
            );
            assert!(
                read(&path).trim_start().starts_with('{'),
                "TARVE_SETUP_MANIFEST_FILE {} is not a JSON object",
                path.display()
            );
            let file = path.to_str().unwrap_or_else(|| {
                panic!(
                    "TARVE_SETUP_MANIFEST_FILE {} is not a UTF-8 path",
                    path.display()
                )
            });
            writeln!(
                code,
                "#[used]\n#[unsafe(link_section = {SETUP_SECTION:?})]\nstatic BAKED_SETUP_SECTION: [u8; include_bytes!({file:?}).len()] = *include_bytes!({file:?});\npub(crate) static BAKED_SETUP_RECORD: Option<&[u8]> = Some(&BAKED_SETUP_SECTION);"
            )
            .unwrap();
        }
    }
    let name = |variable: &str| match std::env::var(variable)
        .ok()
        .filter(|value| !value.is_empty())
    {
        None => "None".to_string(),
        Some(name) => format!("Some({name:?})"),
    };
    for (constant, variable) in [
        ("BAKED_SETUP_EXECUTABLE", "TARVE_SETUP_EXECUTABLE"),
        ("BAKED_SETUP_FILE", "TARVE_SETUP_FILE"),
        ("BAKED_SETUP_NAME", "TARVE_SETUP_NAME"),
    ] {
        writeln!(
            code,
            "pub(crate) const {constant}: Option<&str> = {};",
            name(variable)
        )
        .unwrap();
    }
    let target = out.join("setup.rs");
    if std::fs::read_to_string(&target).ok().as_deref() != Some(code.as_str()) {
        std::fs::write(&target, code)
            .unwrap_or_else(|error| panic!("{}: {error}", target.display()));
    }
}

/// The longest side of a window icon native keeps (native/src/runtime.rs `ICON_SIDE`).
const ICON_SIDE: u32 = 256;

/// `BAKED_ICON_PIXELS`: the app icon's straight-alpha RGBA rows as native decodes a window icon
/// (`decode_window_icon`), so the app decodes no icon to show it: the file `TARVE_APP_ICON_FILE`
/// names, else the path `TARVE_APP_METADATA` gives (`tarve run`, `tarve dev`, a `cargo run` with it
/// set). None on Android, which shows no window icon, and for a Windows `tarve build`
/// (`TARVE_APP_ICON_RESOURCE` is 1): its executable holds the icon (`BAKED_ICON_RESOURCE`).
/// `BAKED_WIZARD_ICON`, with the `installer` feature on Windows: the icon as the setup wizard shows
/// it (`wizard_icon`), so the setup links no image decoder.
fn icon_pixels(out: &Path) -> String {
    for variable in ["TARVE_APP_ICON_RESOURCE", "TARVE_APP_METADATA"] {
        println!("cargo:rerun-if-env-changed={variable}");
    }
    let target = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let resource = target == "windows"
        && std::env::var_os("TARVE_APP_ICON_RESOURCE").is_some_and(|value| value == "1");
    let path = std::env::var_os("TARVE_APP_ICON_FILE")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            let metadata: serde_json::Value =
                serde_json::from_str(&std::env::var("TARVE_APP_METADATA").ok()?).ok()?;
            let icon = metadata.get("icon")?.as_str()?;
            (!icon.is_empty() && !icon.starts_with("data:")).then(|| PathBuf::from(icon))
        });
    let pixels = match &path {
        Some(path) if !resource && target != "android" => {
            println!("cargo:rerun-if-changed={}", path.display());
            match std::fs::read(path)
                .map_err(|error| error.to_string())
                .and_then(|bytes| icon_rgba(&bytes))
            {
                Ok((width, height, rgba)) => {
                    let file = out.join("app-icon.rgba");
                    if std::fs::read(&file).ok().as_deref() != Some(rgba.as_slice()) {
                        std::fs::write(&file, &rgba)
                            .unwrap_or_else(|error| panic!("{}: {error}", file.display()));
                    }
                    let file = file.to_str().expect("a UTF-8 OUT_DIR");
                    format!("Some(({width}, {height}, include_bytes!({file:?}).as_slice()))")
                }
                Err(error) => {
                    println!(
                        "cargo:warning=the app icon {} is not baked in: {error}",
                        path.display()
                    );
                    "None".into()
                }
            }
        }
        _ => "None".into(),
    };
    let mut code = format!(
        "pub(crate) const BAKED_ICON_RESOURCE: bool = {resource};\npub(crate) const BAKED_ICON_PIXELS: Option<(u32, u32, &[u8])> = {pixels};\n"
    );
    if target == "windows" && std::env::var_os("CARGO_FEATURE_INSTALLER").is_some() {
        let shown = path.and_then(|path| {
            println!("cargo:rerun-if-changed={}", path.display());
            icon_rgba(&std::fs::read(path).ok()?).ok()
        });
        let shown = shown.map_or_else(
            || "None".into(),
            |(width, height, rgba)| {
                let (width, height, rgba) = wizard_icon(width, height, rgba);
                let file = out.join("wizard-icon.rgba");
                if std::fs::read(&file).ok().as_deref() != Some(rgba.as_slice()) {
                    std::fs::write(&file, &rgba)
                        .unwrap_or_else(|error| panic!("{}: {error}", file.display()));
                }
                format!(
                    "Some(({width}, {height}, include_bytes!({:?}).as_slice()))",
                    file.to_str().expect("a UTF-8 OUT_DIR")
                )
            },
        );
        writeln!(
            code,
            "pub(crate) const BAKED_WIZARD_ICON: Option<(u32, u32, &[u8])> = {shown};"
        )
        .unwrap();
    }
    code
}

/// The setup wizard's icon (`src/installer/wizard.rs`), shown at 72 px: `rgba` premultiplied and
/// averaged down to at most 144 px, its size at 200%.
fn wizard_icon(width: u32, height: u32, mut rgba: Vec<u8>) -> (u32, u32, Vec<u8>) {
    for pixel in rgba.as_chunks_mut::<4>().0 {
        let alpha = u32::from(pixel[3]);
        for channel in &mut pixel[..3] {
            *channel = ((u32::from(*channel) * alpha + 127) / 255) as u8;
        }
    }
    let side = |length: u32| {
        ((length as f32 * (144.0 / width.max(height) as f32).min(1.0)).round() as u32).max(1)
    };
    let image = image::RgbaImage::from_raw(width, height, rgba).expect("whole RGBA rows");
    // Weights that are never negative keep each colour at most its alpha.
    let image = image::imageops::resize(
        &image,
        side(width),
        side(height),
        image::imageops::FilterType::Triangle,
    );
    (image.width(), image.height(), image.into_raw())
}

/// A PNG or ICO decoded as native decodes a window icon: RGBA, its longer side at most `ICON_SIDE`
/// px (Lanczos3, native/src/runtime.rs `scale_icon`).
fn icon_rgba(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let format = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        image::ImageFormat::Png
    } else if bytes.len() >= 6 && bytes.starts_with(&[0, 0, 1, 0]) {
        image::ImageFormat::Ico
    } else {
        return Err("it is not a PNG or ICO file".into());
    };
    let image = image::load_from_memory_with_format(bytes, format)
        .map_err(|error| error.to_string())?
        .into_rgba8();
    let (width, height) = image.dimensions();
    let scale = (ICON_SIDE as f32 / width.max(height) as f32).min(1.0);
    let image = if scale < 1.0 {
        let size = |side: u32| ((side as f32 * scale).round() as u32).max(1);
        image::imageops::resize(
            &image,
            size(width),
            size(height),
            image::imageops::FilterType::Lanczos3,
        )
    } else {
        image
    };
    Ok((image.width(), image.height(), image.into_raw()))
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// The modules `mod.rs` declares itself (`mod glass;`, `pub(crate) mod window;`).
fn declared(source: &str) -> Vec<String> {
    source
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.starts_with("//") {
                return None;
            }
            let rest = line.strip_suffix(';')?;
            let name = rest.rsplit_once("mod ")?.1;
            (!name.is_empty()
                && ident(name) == name
                && rest[..rest.len() - name.len()].trim_end().ends_with("mod"))
            .then(|| name.to_string())
        })
        .collect()
}

fn ident(text: &str) -> &str {
    let end = text
        .find(|c: char| !(c.is_alphanumeric() || c == '_'))
        .unwrap_or(text.len());
    &text[..end]
}

/// The tags a file declares, as paths inside it (`ButtonTag`, `VirtualListTag::<()>`).
fn tags_of(source: &str) -> Vec<String> {
    let code: String = source
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut tags = Vec::new();
    for (at, _) in code.match_indices("tag!(") {
        let before = code[..at].chars().next_back();
        if before.is_some_and(|c| c.is_alphanumeric() || c == '_') {
            continue;
        }
        let name = ident(code[at + 5..].trim_start());
        if !name.is_empty() {
            tags.push(name.to_string());
        }
    }
    for line in code.lines() {
        let line = line.trim();
        if !line.starts_with("impl") {
            continue;
        }
        let Some(at) = line
            .find(" Tag for ")
            .map(|at| at + 9)
            .or_else(|| line.find("::Tag for ").map(|at| at + 10))
        else {
            continue;
        };
        let rest = &line[at..];
        let name = ident(rest);
        let after = &rest[name.len()..];
        match after.strip_prefix('<') {
            Some(generics) => {
                let count = generics.split('>').next().unwrap_or("").split(',').count();
                tags.push(format!("{name}::<{}>", vec!["()"; count].join(", ")));
            }
            None => tags.push(name.to_string()),
        }
    }
    let mut rest = code.as_str();
    while let Some(at) = rest.find("intrinsic! {") {
        let block = &rest[at + 12..];
        let mut depth = 1;
        let end = block
            .char_indices()
            .find(|(_, c)| {
                match c {
                    '{' => depth += 1,
                    '}' => depth -= 1,
                    _ => {}
                }
                depth == 0
            })
            .map_or(block.len(), |(end, _)| end);
        for line in block[..end].lines() {
            let line = line.trim();
            let name = ident(line);
            let Some(after) = line[name.len()..].strip_prefix(": ") else {
                continue;
            };
            let tag = ident(after);
            if !name.is_empty()
                && !tag.is_empty()
                && after[tag.len()..].trim_start().starts_with('=')
            {
                tags.push(tag.to_string());
            }
        }
        rest = &block[end..];
    }
    tags
}
