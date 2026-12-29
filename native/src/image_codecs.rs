//! The image codecs (decoders, encoders, animated frames) sit behind two slots, filled by the
//! values of `crate::image_data` as they are made (and by a host that speaks JSON as it starts),
//! so an app that never puts image data into the protocol links none of them: the icon slot
//! decodes PNG and ICO, the full one every format and fills the icon slot and SVG's
//! (`crate::svg`) too. A decode reads its slot once; an empty one is a value made past its
//! constructor, which fails the image (and, in a debug build, panics), or a slot the host's library
//! was built without (`install_host`), which fails it naming the `--native-features` that keeps it.
//! Code every app reaches only reads the slots: an installer it called would link what it installs
//! into every app.
use std::sync::Arc;
use std::sync::atomic::{AtomicPtr, AtomicU8, Ordering};

/// Decodes PNG and ICO icons.
pub(crate) struct IconCodecs {
    pub(crate) decode: fn(&[u8]) -> Result<image::RgbaImage, String>,
}

/// Proof that the icon slot is filled (`install_icon`): what an icon file's `IconImage` is made
/// with, so code every app reaches can make one without linking the icon decoders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IconSlot(());

/// An encoded image's size and EXIF orientation, from its header.
type HeaderReader = fn(&[u8]) -> Result<((u32, u32), image::metadata::Orientation), String>;
/// Straight-alpha RGBA rows (width, height) as a file of a media type, at a quality.
type Encoder = fn(&[u8], u32, u32, &str, f64) -> Result<Vec<u8>, String>;

/// Every codec Tarve uses.
pub(crate) struct FullCodecs {
    /// Any format the `image` crate reads, told by its bytes.
    pub(crate) any_image: fn(&[u8]) -> image::ImageResult<image::DynamicImage>,
    pub(crate) png_image: fn(&[u8]) -> image::ImageResult<image::DynamicImage>,
    /// Straight-alpha RGBA rows as a PNG file.
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    pub(crate) png_file: fn(u32, u32, &[u8]) -> Option<Vec<u8>>,
    pub(crate) encoded_header: HeaderReader,
    pub(crate) file_dimensions: fn(&str) -> Result<(u32, u32), String>,
    pub(crate) raster_oriented: fn(&[u8]) -> Result<vello::peniko::ImageData, String>,
    pub(crate) raster_sized:
        fn(&[u8], crate::tree::DecodeTarget) -> Result<crate::tree::DecodedImage, String>,
    pub(crate) frames: crate::tree::FrameReader<Arc<[u8]>>,
    pub(crate) encode: Encoder,
    /// Straight-alpha RGBA rows (width, height) saved as the file a path's extension names.
    pub(crate) save_file: fn(&str, &[u8], u32, u32) -> Result<(), String>,
    /// A device-independent bitmap without its file header.
    #[cfg(target_os = "windows")]
    pub(crate) dib_image: fn(Vec<u8>) -> Option<image::DynamicImage>,
    #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
    pub(crate) clipboard_image:
        fn(&mut arboard::Clipboard) -> Result<arboard::ImageData<'static>, arboard::Error>,
    #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
    pub(crate) set_clipboard_image:
        fn(arboard::Set<'_>, arboard::ImageData<'_>) -> Result<(), arboard::Error>,
}

static ICON: AtomicPtr<IconCodecs> = AtomicPtr::new(std::ptr::null_mut());
static FULL: AtomicPtr<FullCodecs> = AtomicPtr::new(std::ptr::null_mut());

static ICON_CODECS: IconCodecs = IconCodecs { decode: png_or_ico };

static FULL_CODECS: FullCodecs = FullCodecs {
    any_image: image::load_from_memory,
    png_image,
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    png_file,
    encoded_header: crate::tree::read_header,
    file_dimensions: crate::tree::read_file_dimensions,
    raster_oriented: crate::tree::raster_oriented,
    raster_sized: crate::tree::raster_sized,
    frames: crate::tree::FrameReader::DIRECT,
    encode: crate::tree::image_bitmaps::encode_rgba,
    save_file,
    #[cfg(target_os = "windows")]
    dib_image,
    #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
    clipboard_image: |clipboard| clipboard.get_image(),
    #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
    set_clipboard_image: |set, image| set.image(image),
};

/// Fills the icon slot. Each store writes the one value it can hold, so stores from any thread,
/// in any order, end the same.
pub fn install_icon() -> IconSlot {
    ICON.store(
        std::ptr::from_ref(&ICON_CODECS).cast_mut(),
        Ordering::Release,
    );
    IconSlot(())
}

/// Fills both slots, and the SVG one (`crate::svg`): an image a value carries may be an SVG.
pub fn install_full() {
    install_icon();
    crate::svg::install();
    fill_full();
}

fn fill_full() {
    FULL.store(
        std::ptr::from_ref(&FULL_CODECS).cast_mut(),
        Ordering::Release,
    );
}

/// A slot `tarve build` leaves out of the library of an app that cannot show what it decodes: the
/// Cargo feature that keeps it, as `--native-features` names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Feature {
    /// The full slot.
    Images = 1,
    /// The SVG slot.
    Svg = 2,
}

impl Feature {
    const fn name(self) -> &'static str {
        match self {
            Self::Images => "images",
            Self::Svg => "svg",
        }
    }
}

/// The `Feature`s whose slots the host's library left empty (`install_host`), as bits.
static LEFT_OUT: AtomicU8 = AtomicU8::new(0);

/// What a host that speaks JSON fills before it reads any (`tarve_start`, the canvas entry
/// points): every slot its library was built with. The icon slot always (window, tray and taskbar
/// icons), the full and SVG ones with the `images` and `svg` features; a slot left out says so as
/// it is read. Only `cfg` keeps an installer out: one called at all is linked.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn install_host() {
    install_icon();
    #[cfg(feature = "svg")]
    crate::svg::install();
    #[cfg(feature = "images")]
    fill_full();
    record_left_out(!cfg!(feature = "images"), !cfg!(feature = "svg"));
}

/// Records which slots the host's library left out (`install_host`).
fn record_left_out(images: bool, svg: bool) {
    let bit = |feature: Feature, out: bool| if out { feature as u8 } else { 0 };
    LEFT_OUT.store(
        bit(Feature::Images, images) | bit(Feature::Svg, svg),
        Ordering::Release,
    );
}

/// Whether the host's library was built without `feature` (`install_host`).
pub(crate) fn left_out(feature: Feature) -> bool {
    LEFT_OUT.load(Ordering::Acquire) & feature as u8 != 0
}

/// What fails, for `entry`, in a library built without `feature`.
#[cold]
fn without(feature: Feature, entry: &str) -> String {
    format!(
        "{entry}: this app's native library was built without the \"{}\" feature; {}",
        feature.name(),
        built_in(feature)
    )
}

/// What builds `feature` into an app's library: only `--native-features auto` leaves it out, on
/// finding no use of it in the app's source.
fn built_in(feature: Feature) -> String {
    format!(
        "build the app with --native-features all or any explicit list (--native-features auto found no use of {})",
        feature.name()
    )
}

/// Whether the icon slot and the full one are filled.
#[cfg_attr(not(feature = "rust-host"), allow(dead_code))]
pub fn installed() -> (bool, bool) {
    (
        !ICON.load(Ordering::Acquire).is_null(),
        !FULL.load(Ordering::Acquire).is_null(),
    )
}

/// What a test process sets to keep every slot (these two, SVG's and the services',
/// runtime/services.rs) empty, as a value made past its constructor finds them; tests fill them
/// otherwise, as most build protocol values from JSON.
#[cfg(test)]
pub(crate) const EMPTY_IN_TESTS: &str = "TARVE_TEST_EMPTY_IMAGE_CODECS";

#[cfg(any(test, target_arch = "wasm32"))]
pub(crate) fn fill_unasked(install: fn()) {
    #[cfg(test)]
    if std::env::var_os(EMPTY_IN_TESTS).is_some() {
        return;
    }
    install();
}

/// The codecs behind the icon slot, for `entry`.
pub(crate) fn icon(entry: &str) -> Result<&'static IconCodecs, String> {
    #[cfg(any(test, target_arch = "wasm32"))]
    fill_unasked(|| {
        install_icon();
    });
    let codecs = unseen(&ICON).load(Ordering::Acquire);
    // SAFETY: the slot holds null or a pointer to a static.
    unsafe { codecs.as_ref() }.ok_or_else(|| empty("image decoders", entry, None))
}

/// The codecs behind the full slot, for `entry`.
pub(crate) fn full(entry: &str) -> Result<&'static FullCodecs, String> {
    filled_full().ok_or_else(|| empty("image decoders", entry, Some(Feature::Images)))
}

/// The full slot's codecs if it is filled: for what the system hands over (a pasted or dropped
/// image), which reaches only an app that installed them as it asked for it.
pub(crate) fn filled_full() -> Option<&'static FullCodecs> {
    #[cfg(any(test, target_arch = "wasm32"))]
    fill_unasked(install_full);
    let codecs = unseen(&FULL).load(Ordering::Acquire);
    // SAFETY: the slot holds null or a pointer to a static.
    unsafe { codecs.as_ref() }
}

/// A slot as its readers reach it: through an address the optimizer cannot follow. Seeing that a
/// slot only ever holds its one table, it would call that table's codecs directly where the slot
/// is read, linking them into an app that never fills it.
pub(crate) fn unseen<T>(slot: &'static AtomicPtr<T>) -> &'static AtomicPtr<T> {
    std::hint::black_box(slot)
}

/// A slot read before its constructor filled it: `what` it holds, for `entry`; or one the host's
/// library was built without (`feature`, `install_host`), which is no mistake of the code.
#[cold]
pub(crate) fn empty(what: &str, entry: &str, feature: Option<Feature>) -> String {
    if let Some(feature) = feature.filter(|&feature| left_out(feature)) {
        return without(feature, entry);
    }
    let message = format!("{what} not registered: {entry}");
    if cfg!(debug_assertions) {
        panic!("{message}");
    }
    message
}

/// What an app that links only the PNG and ICO decoders does to decode every image format.
const CURE: &str = "call tarve::host::install_image_codecs(), which links every image decoder";

/// `CURE`, or for a host whose library was built without the decoders, what builds them in.
fn cure() -> std::borrow::Cow<'static, str> {
    if left_out(Feature::Images) {
        built_in(Feature::Images).into()
    } else {
        CURE.into()
    }
}

/// Decodes an icon: PNG or ICO through the icon slot, which an icon fills; another format only
/// where the full slot is filled too (an app that shows images, or that installed it: `cure`).
pub(crate) fn decode_icon(bytes: &[u8], entry: &str) -> Result<image::RgbaImage, String> {
    if is_png_or_ico(bytes) {
        return (icon(entry)?.decode)(bytes);
    }
    let codecs = filled_full().ok_or_else(|| {
        format!(
            "only PNG and ICO icons decode in an app that shows no image; for JPEG and WebP, {}",
            cure()
        )
    })?;
    (codecs.any_image)(bytes)
        .map(|image| image.into_rgba8())
        .map_err(|error| error.to_string())
}

pub(crate) fn is_png_or_ico(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        || (bytes.len() >= 6 && bytes.starts_with(&[0, 0, 1, 0]))
}

/// Saves a capture (straight-alpha RGBA rows): as the file its extension names where the full
/// slot is filled, else as a PNG, what a capture is, a path of another extension failing.
pub(crate) fn save_capture(path: &str, rgba: &[u8], width: u32, height: u32) -> Result<(), String> {
    if let Some(codecs) = filled_full() {
        return (codecs.save_file)(path, rgba, width, height);
    }
    let png = std::path::Path::new(path)
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("png"));
    if !png {
        return Err(format!(
            "{path}: an app that shows no image saves captures as .png files; for .webp and .gif, {}",
            cure()
        ));
    }
    let file = png_file(width, height, rgba).ok_or("the capture could not be encoded as PNG")?;
    std::fs::write(path, file).map_err(|error| error.to_string())
}

/// A decoder's image within `image`'s default limits, as `image::ImageReader` decodes it.
fn decoded(mut decoder: impl image::ImageDecoder) -> image::ImageResult<image::DynamicImage> {
    decoder.set_limits(image::Limits::default())?;
    image::DynamicImage::from_decoder(decoder)
}

/// The PNG and ICO decoders by name: a decode by format would link every format's.
fn png_or_ico(bytes: &[u8]) -> Result<image::RgbaImage, String> {
    let image = if bytes.starts_with(b"\x89PNG") {
        png_image(bytes)
    } else {
        image::codecs::ico::IcoDecoder::new(std::io::Cursor::new(bytes)).and_then(decoded)
    };
    image
        .map(|image| image.into_rgba8())
        .map_err(|error| error.to_string())
}

fn png_image(bytes: &[u8]) -> image::ImageResult<image::DynamicImage> {
    image::codecs::png::PngDecoder::new(std::io::Cursor::new(bytes)).and_then(decoded)
}

fn png_file(width: u32, height: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().ok()?;
    writer.write_image_data(rgba).ok()?;
    writer.finish().ok()?;
    Some(out)
}

fn save_file(path: &str, rgba: &[u8], width: u32, height: u32) -> Result<(), String> {
    image::save_buffer(path, rgba, width, height, image::ColorType::Rgba8)
        .map_err(|error| error.to_string())
}

#[cfg(target_os = "windows")]
fn dib_image(bytes: Vec<u8>) -> Option<image::DynamicImage> {
    let decoder =
        image::codecs::bmp::BmpDecoder::new_without_file_header(std::io::Cursor::new(bytes))
            .ok()?;
    image::DynamicImage::from_decoder(decoder).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs in the process `an_icon_and_a_capture_need_only_the_icon_slot` starts with the slots
    /// kept empty: what an app that fills only the icon slot (an icon given at run time) does, and
    /// what the cure its errors name gives it.
    #[test]
    fn with_the_icon_slot_alone() {
        if std::env::var_os(EMPTY_IN_TESTS).is_none() {
            return;
        }
        install_icon();
        assert_eq!(installed(), (true, false));
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(2, 1, image::Rgba([1, 2, 3, 255]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        assert_eq!(
            decode_icon(&png, "icon").unwrap().into_raw(),
            [1, 2, 3, 255, 1, 2, 3, 255]
        );
        let mut jpeg = Vec::new();
        image::RgbImage::from_pixel(2, 1, image::Rgb([200, 100, 50]))
            .write_to(
                &mut std::io::Cursor::new(&mut jpeg),
                image::ImageFormat::Jpeg,
            )
            .unwrap();
        let error = decode_icon(&jpeg, "icon").unwrap_err();
        assert!(
            error.ends_with(
                "call tarve::host::install_image_codecs(), which links every image decoder"
            ),
            "{error}"
        );
        let directory = std::env::temp_dir();
        let path = directory.join(format!("tarve-capture-{}.PNG", std::process::id()));
        let path = path.to_str().unwrap();
        save_capture(path, &[9, 8, 7, 255], 1, 1).unwrap();
        let saved = std::fs::read(path).unwrap();
        std::fs::remove_file(path).unwrap();
        let saved = image::load_from_memory_with_format(&saved, image::ImageFormat::Png).unwrap();
        assert_eq!(saved.into_rgba8().into_raw(), [9, 8, 7, 255]);
        let other = directory.join(format!("tarve-capture-{}.webp", std::process::id()));
        let other = other.to_str().unwrap();
        let error = save_capture(other, &[9, 8, 7, 255], 1, 1).unwrap_err();
        assert!(
            error.contains("tarve::host::install_image_codecs()"),
            "{error}"
        );
        assert_eq!(installed(), (true, false));
        // The cure: what `tarve::host::install_image_codecs` calls.
        install_full();
        assert_eq!(decode_icon(&jpeg, "icon").unwrap().dimensions(), (2, 1));
        save_capture(other, &[9, 8, 7, 255], 1, 1).unwrap();
        let saved = std::fs::read(other).unwrap();
        std::fs::remove_file(other).unwrap();
        assert!(saved.starts_with(b"RIFF"), "a WebP file");
    }

    /// Runs in the process `a_library_without_images_and_svg_names_the_flag_that_builds_them_in`
    /// starts with the slots kept empty: what the host of a library built without the `images` and
    /// `svg` features (`install_host`) does with an icon, an image and an SVG; then what
    /// `install_host` fills in one built with them, as tests are.
    #[test]
    fn with_images_and_svg_left_out() {
        if std::env::var_os(EMPTY_IN_TESTS).is_none() {
            return;
        }
        install_icon();
        record_left_out(true, true);
        let cure = |name: &str| {
            format!(
                "build the app with --native-features all or any explicit list (--native-features auto found no use of {name})"
            )
        };
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(1, 1, image::Rgba([1, 2, 3, 255]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        assert_eq!(
            decode_icon(&png, "icon").unwrap().into_raw(),
            [1, 2, 3, 255]
        );
        // Read, the empty slots fail as errors that name the flag, not as a debug build's panic.
        let without = |name: &str| {
            format!(
                "this app's native library was built without the \"{name}\" feature; {}",
                cure(name)
            )
        };
        let error = crate::tree::decode_remote_image(&png).err().unwrap();
        assert!(error.ends_with(&without("images")), "{error}");
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"/>"#;
        let error = crate::tree::decode_remote_image(svg.as_bytes())
            .err()
            .unwrap();
        assert!(error.ends_with(&without("svg")), "{error}");
        let error = crate::svg::compile(svg).err().unwrap();
        assert_eq!(error, format!("SVG: {}", without("svg")));
        let error = decode_icon(b"\xff\xd8\xff\xe0 a JPEG", "icon").unwrap_err();
        assert!(error.ends_with(&cure("images")), "{error}");
        let other =
            std::env::temp_dir().join(format!("tarve-left-out-{}.webp", std::process::id()));
        let error = save_capture(other.to_str().unwrap(), &[9, 8, 7, 255], 1, 1).unwrap_err();
        assert!(error.ends_with(&cure("images")), "{error}");
        assert_eq!(installed(), (true, false));
        assert!(!crate::svg::installed());
        // A library built with both features (as tests are) fills every slot.
        install_host();
        assert_eq!(installed(), (true, true));
        assert!(crate::svg::installed());
        assert!(!left_out(Feature::Images) && !left_out(Feature::Svg));
        assert!(crate::tree::decode_remote_image(&png).is_ok());
        assert!(crate::svg::compile(svg).is_ok());
    }

    fn run_alone(name: &str) {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--test-threads", "1"])
            .env(EMPTY_IN_TESTS, "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success(),
            "{stdout}{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            stdout.contains("1 passed"),
            "the case did not run: {stdout}"
        );
    }

    #[test]
    fn an_icon_and_a_capture_need_only_the_icon_slot() {
        run_alone("image_codecs::tests::with_the_icon_slot_alone");
    }

    #[test]
    fn a_library_without_images_and_svg_names_the_flag_that_builds_them_in() {
        run_alone("image_codecs::tests::with_images_and_svg_left_out");
    }
}
