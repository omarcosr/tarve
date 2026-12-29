use std::{
    borrow::Cow,
    path::PathBuf,
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicPtr, AtomicU64, Ordering},
    },
};

use crate::paint::PaintTarget;
use memchr::memmem;
use resvg::usvg;
use serde::{Deserialize, Serialize};
use vello::{
    kurbo::{Affine, BezPath, Cap, Circle, Join, ParamCurve, PathEl, Rect, Shape, Stroke},
    peniko::{Blob, Color, Fill, ImageAlphaType, ImageData, ImageFormat},
};

mod scheme;
mod text;

const MAX_FALLBACK_RASTER_DIMENSION: u32 = 2048;
/// How many of an SVG's variants stay past the frames that drew them (`Variants`).
const MAX_VARIANT_TREE_CACHE_ENTRIES: usize = 4;
const MAX_RASTER_CACHE_ENTRIES: usize = 2;
/// Rasters of an SVG whose look varies: both schemes in two colours (a hovered icon).
const MAX_VARIANT_RASTER_CACHE_ENTRIES: usize = 4;
const CURRENT_COLOR_ROOT: &str = "color=\"#000000\"";
/// `color_key` of opaque black, the colour `currentColor` takes in an SVG's own source.
const BLACK: u32 = 0x0000_00ff;
static NEXT_FALLBACK_IMAGE_KEY: AtomicU64 = AtomicU64::new(1);

/// usvg's parser, resvg and tiny-skia, behind a slot as the image codecs are
/// (`crate::image_codecs`): an app that never puts an SVG into the protocol links none of them.
/// What puts one in fills it: an `SvgSource` as it is made, every image value
/// (`image_codecs::install_full`: an image may be an SVG) and a JSON host built with the `svg`
/// feature as it starts (`image_codecs::install_host`). A parsed scene draws as vectors without them.
struct SvgCodecs {
    compile: fn(&str, Resources) -> Result<SvgScene, String>,
    /// A variant's tree, parsed again, and whether it draws as vectors.
    variant: fn(&CompiledSvg, Variant) -> Option<(usvg::Tree, bool)>,
    /// A tree's premultiplied RGBA pixels, `None` for a target too large.
    render: fn(&usvg::Tree, u32, u32, usvg::Transform) -> Option<Vec<u8>>,
    #[cfg(target_os = "linux")]
    parse_data: fn(&[u8], &Resources) -> Result<usvg::Tree, String>,
}

static SVG: AtomicPtr<SvgCodecs> = AtomicPtr::new(std::ptr::null_mut());

static SVG_CODECS: SvgCodecs = SvgCodecs {
    compile: compile_now,
    variant: parse_variant,
    render: render_now,
    #[cfg(target_os = "linux")]
    parse_data: |bytes, resources| {
        usvg::Tree::from_data(bytes, &options(resources)).map_err(|error| error.to_string())
    },
};

/// Fills the SVG slot. Each store writes the one value it can hold, so stores from any thread,
/// in any order, end the same.
pub fn install() {
    SVG.store(
        std::ptr::from_ref(&SVG_CODECS).cast_mut(),
        Ordering::Release,
    );
}

/// Whether the SVG slot is filled.
#[cfg_attr(not(feature = "rust-host"), allow(dead_code))]
pub fn installed() -> bool {
    !SVG.load(Ordering::Acquire).is_null()
}

/// The codecs behind the SVG slot, for `entry`.
fn codecs(entry: &str) -> Result<&'static SvgCodecs, String> {
    #[cfg(any(test, target_arch = "wasm32"))]
    crate::image_codecs::fill_unasked(install);
    let codecs = crate::image_codecs::unseen(&SVG).load(Ordering::Acquire);
    // SAFETY: the slot holds null or a pointer to a static.
    unsafe { codecs.as_ref() }.ok_or_else(|| {
        crate::image_codecs::empty("SVG", entry, Some(crate::image_codecs::Feature::Svg))
    })
}

/// The SVG document a node draws (`NodeExtra::svg`). Making one fills the SVG slot, so an app
/// links the parser only once it puts an SVG into the protocol; the crate's own `Deserialize`
/// fills none (a host that speaks JSON fills the slots its library was built with as it starts).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SvgSource(String);

#[cfg_attr(not(feature = "rust-host"), allow(dead_code))]
impl SvgSource {
    /// No SVG.
    pub const EMPTY: Self = Self(String::new());

    pub fn new(source: impl Into<String>) -> Self {
        let source = source.into();
        if !source.is_empty() {
            install();
        }
        Self(source)
    }
}

impl std::ops::Deref for SvgSource {
    type Target = str;
    fn deref(&self) -> &str {
        &self.0
    }
}

pub(crate) type SvgScene = Arc<CompiledSvg>;

/// Where an SVG's `<image href>`s come from.
#[derive(Clone, Debug)]
pub(crate) enum Resources {
    /// Relative paths resolve from the working directory (usvg's default).
    Default,
    /// An SVG file's own directory.
    Dir(PathBuf),
    /// A fetched SVG: data URLs only, never local files.
    Untrusted,
}

pub(crate) struct CompiledSvg {
    /// Kept while its look varies (`current_color`, `scheme`): each variant parses it again.
    /// Its `<text>` is already paths unless the scheme can change how it is laid out (`text`).
    source: Option<Arc<str>>,
    resources: Resources,
    tree: Arc<usvg::Tree>,
    vector: bool,
    current_color: Option<CurrentColor>,
    /// Its style sheets ask for `prefers-color-scheme`.
    scheme: bool,
    /// `source` still holds `<text>`, laid out again for each scheme.
    text: bool,
    scene_id: u64,
    variant_trees: Variants<Variant, (Arc<usvg::Tree>, bool)>,
    rasters: Variants<RasterKey, RasterSvg>,
}

/// Variants of an SVG, each with the last frame that drew it. One drawn in the current frame
/// is never dropped (an SVG drawn in more looks than are kept would be made again on every
/// lookup); past `keep`, the one drawn longest ago makes room.
struct Variants<K, V>(Mutex<Vec<(K, V, u64)>>);

impl<K, V> Default for Variants<K, V> {
    fn default() -> Self {
        Self(Mutex::new(Vec::new()))
    }
}

impl<K: PartialEq + Copy, V: Clone> Variants<K, V> {
    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<(K, V, u64)>> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn get(&self, key: K, frame: u64) -> Option<V> {
        self.lock()
            .iter_mut()
            .find(|(known, ..)| *known == key)
            .map(|(_, value, drawn)| {
                *drawn = (*drawn).max(frame);
                value.clone()
            })
    }

    fn insert(&self, key: K, value: V, frame: u64, keep: usize) -> V {
        let mut entries = self.lock();
        if let Some((_, known, drawn)) = entries.iter_mut().find(|(known, ..)| *known == key) {
            *drawn = (*drawn).max(frame);
            return known.clone();
        }
        while entries.len() >= keep {
            let Some(oldest) = (0..entries.len())
                .filter(|&index| entries[index].2 < frame)
                .min_by_key(|&index| entries[index].2)
            else {
                break;
            };
            entries.remove(oldest);
        }
        entries.push((key, value.clone(), frame));
        drop(entries);
        value
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.lock().len()
    }
}

/// How an SVG using `currentColor` is given the colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CurrentColor {
    /// Tarve's own serialization (`<Svg>`): its root's `color="#000000"` is replaced.
    Marked,
    /// Any other SVG: a `color` on its root, unless the root sets its own, as an inherited
    /// colour loses to it.
    Root,
}

/// What an SVG looks like besides its source: the colour `currentColor` takes (0 when it uses
/// none) and the window's scheme (dark only when its style sheets ask).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Variant {
    color: u32,
    dark: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RasterKey {
    width: u32,
    height: u32,
    variant: Variant,
}

#[derive(Clone)]
struct RasterSvg {
    image_key: String,
    image: ImageData,
}

impl CompiledSvg {
    /// The tree of its default look (light, `currentColor` black).
    pub(crate) fn tree(&self) -> &usvg::Tree {
        &self.tree
    }

    /// Its look follows a node's colour or the window's scheme.
    pub(crate) fn varies(&self) -> bool {
        self.source.is_some()
    }

    pub(crate) fn follows_scheme(&self) -> bool {
        self.scheme
    }

    fn variant(&self, foreground: Color, dark: bool) -> Variant {
        Variant {
            color: if self.current_color.is_some() {
                color_key(foreground)
            } else {
                0
            },
            dark: self.scheme && dark,
        }
    }

    fn default_variant(&self) -> Variant {
        Variant {
            color: if self.current_color.is_some() {
                BLACK
            } else {
                0
            },
            dark: false,
        }
    }
}

/// usvg's options for an SVG, each set here: built without text, it reads none of its font
/// settings.
fn options(resources: &Resources) -> usvg::Options<'static> {
    usvg::Options {
        resources_dir: match resources {
            Resources::Dir(dir) => Some(dir.clone()),
            Resources::Default | Resources::Untrusted => None,
        },
        dpi: 96.0,
        font_family: String::new(),
        font_size: 12.0,
        languages: vec!["en".to_owned()],
        shape_rendering: usvg::ShapeRendering::default(),
        text_rendering: usvg::TextRendering::default(),
        image_rendering: usvg::ImageRendering::default(),
        default_size: usvg::Size::from_wh(100.0, 100.0).expect("a positive size"),
        image_href_resolver: match resources {
            Resources::Untrusted => usvg::ImageHrefResolver {
                resolve_data: usvg::ImageHrefResolver::default_data_resolver(),
                resolve_string: Box::new(|_, _| None),
            },
            Resources::Default | Resources::Dir(_) => usvg::ImageHrefResolver::default(),
        },
        style_sheet: None,
    }
}

fn parse(source: &str, resources: &Resources) -> Result<usvg::Tree, String> {
    usvg::Tree::from_str(source, &options(resources)).map_err(|error| error.to_string())
}

/// An inline `<Svg>`.
pub(crate) fn compile(source: &str) -> Result<SvgScene, String> {
    compile_with(source, Resources::Default)
}

pub(crate) fn compile_with(source: &str, resources: Resources) -> Result<SvgScene, String> {
    (codecs("SVG")?.compile)(source, resources)
}

/// A tree's premultiplied RGBA pixels at `width` by `height`, drawn through `transform`; `None`
/// for a target too large.
pub(crate) fn render(
    tree: &usvg::Tree,
    width: u32,
    height: u32,
    transform: usvg::Transform,
) -> Result<Option<Vec<u8>>, String> {
    Ok((codecs("SVG raster")?.render)(
        tree, width, height, transform,
    ))
}

/// The tree of an SVG file's bytes (gzipped too), as an untrusted one: data URLs only.
#[cfg(target_os = "linux")]
pub(crate) fn parse_data(bytes: &[u8]) -> Result<usvg::Tree, String> {
    (codecs("SVG")?.parse_data)(bytes, &Resources::Untrusted)
}

fn render_now(
    tree: &usvg::Tree,
    width: u32,
    height: u32,
    transform: usvg::Transform,
) -> Option<Vec<u8>> {
    let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height)?;
    resvg::render(tree, transform, &mut pixmap.as_mut());
    Some(pixmap.take())
}

fn compile_now(source: &str, resources: Resources) -> Result<SvgScene, String> {
    let found = scan(source);
    let source: Cow<'_, str> = if found.respelled.is_empty() {
        Cow::Borrowed(source)
    } else {
        // usvg reads `currentColor` spelled just so; CSS keywords are any case.
        let mut source = source.to_owned();
        for &at in &found.respelled {
            source.replace_range(at..at + CURRENT_COLOR.len(), CURRENT_COLOR);
        }
        Cow::Owned(source)
    };
    let current_color = match root_tag(&source).filter(|_| found.current_color) {
        Some(root) if root.marked => Some(CurrentColor::Marked),
        // A root with a colour of its own gives `currentColor` that colour, whatever the node's.
        Some(root) if !root.own_color => Some(CurrentColor::Root),
        _ => None,
    };
    let follows_scheme = found.style && scheme::depends_on_scheme(&source);
    let schemed = if follows_scheme {
        Cow::Owned(scheme::resolve(&source, false))
    } else {
        Cow::Borrowed(&*source)
    };
    let look = match found.text.then(|| text::outlined(&schemed)).flatten() {
        Some(outlined) => Cow::Owned(outlined),
        None => schemed,
    };
    let tree = Arc::new(parse(&look, &resources)?);
    // Its text lays out the same in every colour: variants of only that start from the paths.
    let kept = if follows_scheme {
        Some(Arc::from(&*source))
    } else {
        current_color.map(|_| Arc::from(&*look))
    };
    Ok(Arc::new(CompiledSvg {
        source: kept,
        resources,
        vector: vector_compatible(tree.root()),
        current_color,
        scheme: follows_scheme,
        text: follows_scheme && found.text,
        scene_id: NEXT_FALLBACK_IMAGE_KEY.fetch_add(1, Ordering::Relaxed),
        tree,
        variant_trees: Variants::default(),
        rasters: Variants::default(),
    }))
}

const CURRENT_COLOR: &str = "currentColor";

/// What `compile_with` looks for in a source, found in one pass.
#[derive(Default)]
struct Found {
    style: bool,
    text: bool,
    /// `currentColor` is a value in it (in any case).
    current_color: bool,
    /// Where it is spelled otherwise.
    respelled: Vec<usize>,
}

static STYLE_ELEMENT: LazyLock<memmem::Finder<'static>> =
    LazyLock::new(|| memmem::Finder::new("<style"));
static TEXT_ELEMENT: LazyLock<memmem::Finder<'static>> =
    LazyLock::new(|| memmem::Finder::new("<text"));

fn has_element(bytes: &[u8], open: &memmem::Finder<'_>) -> bool {
    let name_end = open.needle().len();
    open.find_iter(bytes).any(|at| {
        bytes
            .get(at + name_end)
            .is_some_and(|byte| byte.is_ascii_whitespace() || matches!(byte, b'>' | b'/'))
    })
}

fn scan(source: &str) -> Found {
    let bytes = source.as_bytes();
    let mut found = Found {
        style: has_element(bytes, &STYLE_ELEMENT),
        text: has_element(bytes, &TEXT_ELEMENT),
        ..Found::default()
    };
    let word = |at: usize| {
        bytes
            .get(at)
            .is_some_and(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    };
    // The `u` of `currentcolor`, rare in markup and path data.
    let mut candidates = Vec::new();
    for at in memchr::memchr2_iter(b'u', b'U', bytes) {
        let Some(start) = at.checked_sub(1) else {
            continue;
        };
        let end = start + CURRENT_COLOR.len();
        if bytes
            .get(start..end)
            .is_some_and(|candidate| candidate.eq_ignore_ascii_case(CURRENT_COLOR.as_bytes()))
            && !start.checked_sub(1).is_some_and(word)
            && !word(end)
        {
            candidates.push(start);
        }
    }
    if candidates.is_empty() {
        return found;
    }
    let values = value_ranges(bytes);
    let mut range = values.iter().peekable();
    for start in candidates {
        while range.next_if(|(_, end)| *end <= start).is_some() {}
        if range
            .peek()
            .is_some_and(|(from, end)| (*from..*end).contains(&start))
        {
            found.current_color = true;
            if &bytes[start..start + CURRENT_COLOR.len()] != CURRENT_COLOR.as_bytes() {
                found.respelled.push(start);
            }
        }
    }
    found
}

static STYLE_END: LazyLock<memmem::Finder<'static>> =
    LazyLock::new(|| memmem::Finder::new("</style"));
static COMMENT_END: LazyLock<memmem::Finder<'static>> =
    LazyLock::new(|| memmem::Finder::new("-->"));
static CDATA_END: LazyLock<memmem::Finder<'static>> = LazyLock::new(|| memmem::Finder::new("]]>"));
static PI_END: LazyLock<memmem::Finder<'static>> = LazyLock::new(|| memmem::Finder::new("?>"));

/// Where in `bytes`, in order, `currentColor` is a value: inside tags (attribute values, the
/// DTD) and in `<style>` elements; not in text an SVG draws, comments or instructions. One
/// pass forward.
fn value_ranges(bytes: &[u8]) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut at = 0;
    let after = |finder: &memmem::Finder<'_>, from: usize| {
        finder
            .find(&bytes[from..])
            .map_or(bytes.len(), |found| from + found + finder.needle().len())
    };
    while let Some(open) = memchr::memchr(b'<', &bytes[at..]).map(|found| at + found) {
        let rest = &bytes[open..];
        if rest.starts_with(b"<!--") {
            at = after(&COMMENT_END, open + 4);
        } else if rest.starts_with(b"<![CDATA[") {
            at = after(&CDATA_END, open + 9);
        } else if rest.starts_with(b"<?") {
            at = after(&PI_END, open + 2);
        } else if rest.starts_with(b"<!") {
            // A DTD: its internal subset in brackets, quoted entity values, then `>`.
            let (mut depth, mut quote, mut end) = (0_i32, None, bytes.len());
            for (offset, &byte) in rest.iter().enumerate().skip(2) {
                match (quote, byte) {
                    (Some(mark), _) if byte == mark => quote = None,
                    (Some(_), _) => {}
                    (None, b'"' | b'\'') => quote = Some(byte),
                    (None, b'[') => depth += 1,
                    (None, b']') => depth -= 1,
                    (None, b'>') if depth <= 0 => {
                        end = open + offset + 1;
                        break;
                    }
                    _ => {}
                }
            }
            ranges.push((open, end));
            at = end;
        } else {
            let mut end = bytes.len();
            let mut cursor = open + 1;
            while let Some(found) = memchr::memchr3(b'>', b'"', b'\'', &bytes[cursor..]) {
                let byte_at = cursor + found;
                if bytes[byte_at] == b'>' {
                    end = byte_at + 1;
                    break;
                }
                cursor = memchr::memchr(bytes[byte_at], &bytes[byte_at + 1..])
                    .map_or(bytes.len(), |close| byte_at + 1 + close + 1);
            }
            ranges.push((open, end));
            at = end;
            let name = &bytes[open + 1..];
            let style = name.starts_with(b"style")
                && name
                    .get(5)
                    .is_some_and(|byte| byte.is_ascii_whitespace() || matches!(byte, b'>' | b'/'));
            if style && bytes.get(end.saturating_sub(2)) != Some(&b'/') {
                let close = STYLE_END
                    .find(&bytes[end..])
                    .map_or(bytes.len(), |found| end + found);
                ranges.push((end, close));
                at = close;
            }
        }
        if at >= bytes.len() {
            break;
        }
    }
    ranges
}

pub(crate) fn draw<P: PaintTarget>(
    target: &mut P,
    scene: &SvgScene,
    rect: Rect,
    foreground: Color,
    dark: bool,
    device_scale: f64,
    frame: u64,
) {
    let variant = scene.variant(foreground, dark);
    let (tree, vector) = tree_for(scene, variant, frame);
    if !vector {
        if let Some(raster) = raster_for(scene, &tree, rect, variant, device_scale, frame) {
            draw_raster(target, &raster, rect, device_scale);
        }
        return;
    }

    let size = tree.size();
    let width = f64::from(size.width());
    let height = f64::from(size.height());
    if width <= 0.0 || height <= 0.0 || rect.width() <= 0.0 || rect.height() <= 0.0 {
        return;
    }

    let content_scale = (rect.width() / width).min(rect.height() / height);
    let tx = rect.x0 + (rect.width() - width * content_scale) * 0.5;
    let ty = rect.y0 + (rect.height() - height * content_scale) * 0.5;
    let viewport =
        Affine::scale(device_scale) * Affine::translate((tx, ty)) * Affine::scale(content_scale);
    paint_group(target, tree.root(), viewport, 1.0);
}

fn vector_compatible(group: &usvg::Group) -> bool {
    if group.should_isolate() {
        return false;
    }

    group.children().iter().all(|node| match node {
        usvg::Node::Group(child) => vector_compatible(child),
        usvg::Node::Path(path) => {
            path.rendering_mode() == usvg::ShapeRendering::GeometricPrecision
                && path
                    .fill()
                    .is_none_or(|fill| matches!(fill.paint(), usvg::Paint::Color(_)))
                && path.stroke().is_none_or(|stroke| {
                    matches!(stroke.paint(), usvg::Paint::Color(_))
                        && stroke.linejoin() != usvg::LineJoin::MiterClip
                })
        }
        usvg::Node::Image(_) | usvg::Node::Text(_) => false,
    })
}

/// The tree of `variant`, and whether it draws as vectors: parsed once per variant, kept
/// while drawn (`Variants`).
fn tree_for(scene: &CompiledSvg, variant: Variant, frame: u64) -> (Arc<usvg::Tree>, bool) {
    if scene.source.is_none() || variant == scene.default_variant() {
        return (scene.tree.clone(), scene.vector);
    }
    if let Some(kept) = scene.variant_trees.get(variant, frame) {
        return kept;
    }
    // A scene is made through the slot, so it is filled.
    let Some((tree, vector)) = codecs("SVG variant")
        .ok()
        .and_then(|codecs| (codecs.variant)(scene, variant))
    else {
        return (scene.tree.clone(), scene.vector);
    };
    scene.variant_trees.insert(
        variant,
        (Arc::new(tree), vector),
        frame,
        MAX_VARIANT_TREE_CACHE_ENTRIES,
    )
}

/// `variant`'s tree of a scene whose look varies (`tree_for`), parsed from its source again.
fn parse_variant(scene: &CompiledSvg, variant: Variant) -> Option<(usvg::Tree, bool)> {
    let mut resolved = Cow::Borrowed(scene.source.as_deref()?);
    if scene.scheme {
        resolved = Cow::Owned(scheme::resolve(&resolved, variant.dark));
    }
    if scene.text
        && let Some(outlined) = text::outlined(&resolved)
    {
        resolved = Cow::Owned(outlined);
    }
    if let Some(mode) = scene.current_color {
        let color = format!("#{:08x}", variant.color);
        resolved = match mode {
            CurrentColor::Marked => {
                Cow::Owned(resolved.replacen(CURRENT_COLOR_ROOT, &format!("color=\"{color}\""), 1))
            }
            CurrentColor::Root => match root_tag(&resolved) {
                Some(root) if !root.own_color => Cow::Owned(format!(
                    "{} color=\"{color}\"{}",
                    &resolved[..root.name_end],
                    &resolved[root.name_end..]
                )),
                _ => resolved,
            },
        };
    }
    let tree = parse(&resolved, &scene.resources).ok()?;
    let vector = vector_compatible(tree.root());
    Some((tree, vector))
}

/// An SVG's root start tag, as `currentColor` reads it.
struct RootTag {
    /// Where its name ends in the source.
    name_end: usize,
    /// It sets `color`.
    own_color: bool,
    /// Tarve's own serialization (`<Svg>`), which marks it.
    marked: bool,
}

/// The root element's start tag in `source`.
fn root_tag(source: &str) -> Option<RootTag> {
    let mut from = 0;
    loop {
        let open = source[from..].find('<')? + from;
        let rest = &source[open..];
        let skip = if rest.starts_with("<?") {
            rest.find("?>")? + 2
        } else if rest.starts_with("<!--") {
            rest.find("-->")? + 3
        } else if rest.starts_with("<!") {
            let close = rest.find('>')?;
            match rest.find('[') {
                Some(subset) if subset < close => rest.find("]>")? + 2,
                _ => close + 1,
            }
        } else {
            let tag = &rest[..scheme::tag_end(rest)?];
            let name_end =
                1 + tag[1..].find(|c: char| c.is_ascii_whitespace() || c == '>' || c == '/')?;
            let (mut own_color, mut marked) = (false, false);
            for (name, value) in scheme::attributes(tag) {
                own_color |= name == "color";
                marked |= name == "data-tarve-current-color" && value == "1";
            }
            return Some(RootTag {
                name_end: open + name_end,
                own_color,
                marked,
            });
        };
        from = open + skip;
    }
}

fn raster_for(
    scene: &CompiledSvg,
    tree: &usvg::Tree,
    rect: Rect,
    variant: Variant,
    device_scale: f64,
    frame: u64,
) -> Option<RasterSvg> {
    let (width, height) = raster_dimensions(tree, rect, device_scale)?;
    cached_raster(
        scene,
        RasterKey {
            width,
            height,
            variant,
        },
        frame,
        || rasterize(tree, width, height),
    )
}

/// An SVG image's pixels in a node's colour and the window's scheme, at the size its default
/// pixels have, with the key renderers cache them by: `None` while it looks as by default.
pub(crate) fn image_variant(
    scene: &CompiledSvg,
    (width, height): (u32, u32),
    foreground: Color,
    dark: bool,
    frame: u64,
) -> Option<(String, ImageData)> {
    let variant = scene.variant(foreground, dark);
    if variant == scene.default_variant() {
        return None;
    }
    let raster = cached_raster(
        scene,
        RasterKey {
            width,
            height,
            variant,
        },
        frame,
        || rasterize(&tree_for(scene, variant, frame).0, width, height),
    )?;
    Some((raster.image_key, raster.image))
}

fn cached_raster(
    scene: &CompiledSvg,
    cache_key: RasterKey,
    frame: u64,
    render: impl FnOnce() -> Result<ImageData, String>,
) -> Option<RasterSvg> {
    if let Some(raster) = scene.rasters.get(cache_key, frame) {
        return Some(raster);
    }
    let image = render().ok()?;
    let RasterKey {
        width,
        height,
        variant,
    } = cache_key;
    let raster = RasterSvg {
        image_key: format!(
            "tarve-svg-fallback-{}-{width}x{height}-{:08x}{}",
            scene.scene_id,
            variant.color,
            if variant.dark { "-dark" } else { "" }
        ),
        image,
    };
    let keep = if scene.varies() {
        MAX_VARIANT_RASTER_CACHE_ENTRIES
    } else {
        MAX_RASTER_CACHE_ENTRIES
    };
    Some(scene.rasters.insert(cache_key, raster, frame, keep))
}

fn raster_dimensions(tree: &usvg::Tree, rect: Rect, device_scale: f64) -> Option<(u32, u32)> {
    let size = tree.size();
    let intrinsic_width = f64::from(size.width());
    let intrinsic_height = f64::from(size.height());
    if intrinsic_width <= 0.0
        || intrinsic_height <= 0.0
        || rect.width() <= 0.0
        || rect.height() <= 0.0
        || !device_scale.is_finite()
        || device_scale <= 0.0
    {
        return None;
    }
    let contain = (rect.width() / intrinsic_width).min(rect.height() / intrinsic_height);
    let mut width = (intrinsic_width * contain * device_scale).ceil().max(1.0);
    let mut height = (intrinsic_height * contain * device_scale).ceil().max(1.0);
    let largest = width.max(height);
    if largest > f64::from(MAX_FALLBACK_RASTER_DIMENSION) {
        let scale = f64::from(MAX_FALLBACK_RASTER_DIMENSION) / largest;
        width = (width * scale).round().max(1.0);
        height = (height * scale).round().max(1.0);
    }
    Some((width as u32, height as u32))
}

fn rasterize(tree: &usvg::Tree, width: u32, height: u32) -> Result<ImageData, String> {
    let intrinsic = tree.size();
    let scale = (width as f32 / intrinsic.width()).min(height as f32 / intrinsic.height());
    let pixels = render(
        tree,
        width,
        height,
        usvg::Transform::from_scale(scale, scale),
    )?
    .ok_or_else(|| format!("SVG fallback raster target is too large: {width}x{height}"))?;
    Ok(ImageData {
        width,
        height,
        format: ImageFormat::Rgba8,
        alpha_type: ImageAlphaType::AlphaPremultiplied,
        data: Blob::new(Arc::new(pixels)),
    })
}

fn draw_raster<P: PaintTarget>(target: &mut P, raster: &RasterSvg, rect: Rect, device_scale: f64) {
    let image = &raster.image;
    if image.width == 0 || image.height == 0 || rect.width() <= 0.0 || rect.height() <= 0.0 {
        return;
    }
    let content_scale =
        (rect.width() / f64::from(image.width)).min(rect.height() / f64::from(image.height));
    let tx = rect.x0 + (rect.width() - f64::from(image.width) * content_scale) * 0.5;
    let ty = rect.y0 + (rect.height() - f64::from(image.height) * content_scale) * 0.5;
    target.draw_image(
        &raster.image_key,
        image,
        Affine::scale(device_scale) * Affine::translate((tx, ty)) * Affine::scale(content_scale),
    );
}

fn paint_group<P: PaintTarget>(
    target: &mut P,
    group: &usvg::Group,
    viewport: Affine,
    parent_opacity: f32,
) {
    let opacity = parent_opacity * group.opacity().get();
    for node in group.children() {
        match node {
            usvg::Node::Group(child) => {
                paint_group(target, child, viewport, opacity);
            }
            usvg::Node::Path(path) if path.is_visible() => {
                paint_path(target, path, viewport, opacity);
            }
            // A scene holding images is drawn by resvg (`vector_compatible`); text is paths.
            usvg::Node::Image(_) | usvg::Node::Text(_) | usvg::Node::Path(_) => {}
        }
    }
}

fn paint_path<P: PaintTarget>(target: &mut P, path: &usvg::Path, viewport: Affine, opacity: f32) {
    let shape = to_bez_path(path.data());
    let transform = viewport * to_affine(path.abs_transform());
    if let Some(circle) = circle_of(&shape) {
        paint_shape(target, path, transform, opacity, &circle);
    } else {
        paint_shape(target, path, transform, opacity, &shape);
    }
}

fn paint_shape<P: PaintTarget, S: Shape>(
    target: &mut P,
    path: &usvg::Path,
    transform: Affine,
    opacity: f32,
    shape: &S,
) {
    match path.paint_order() {
        usvg::PaintOrder::FillAndStroke => {
            paint_fill(target, path, transform, opacity, &shape);
            paint_stroke(target, path, transform, opacity, &shape);
        }
        usvg::PaintOrder::StrokeAndFill => {
            paint_stroke(target, path, transform, opacity, &shape);
            paint_fill(target, path, transform, opacity, &shape);
        }
    }
}

fn paint_fill<P: PaintTarget, S: Shape>(
    target: &mut P,
    path: &usvg::Path,
    transform: Affine,
    opacity: f32,
    shape: &S,
) {
    let Some(fill) = path.fill() else { return };
    let Some(color) = paint_color(fill.paint(), opacity * fill.opacity().get()) else {
        return;
    };
    let rule = match fill.rule() {
        usvg::FillRule::EvenOdd => Fill::EvenOdd,
        usvg::FillRule::NonZero => Fill::NonZero,
    };
    target.fill(rule, transform, color, shape);
}

fn paint_stroke<P: PaintTarget, S: Shape>(
    target: &mut P,
    path: &usvg::Path,
    transform: Affine,
    opacity: f32,
    shape: &S,
) {
    let Some(stroke) = path.stroke() else { return };
    let Some(color) = paint_color(stroke.paint(), opacity * stroke.opacity().get()) else {
        return;
    };
    let mut style = Stroke::new(f64::from(stroke.width().get()))
        .with_caps(match stroke.linecap() {
            usvg::LineCap::Butt => Cap::Butt,
            usvg::LineCap::Round => Cap::Round,
            usvg::LineCap::Square => Cap::Square,
        })
        .with_join(match stroke.linejoin() {
            usvg::LineJoin::Round => Join::Round,
            usvg::LineJoin::Bevel => Join::Bevel,
            usvg::LineJoin::Miter | usvg::LineJoin::MiterClip => Join::Miter,
        })
        .with_miter_limit(f64::from(stroke.miterlimit().get()));
    if let Some(dashes) = stroke.dasharray() {
        style = style.with_dashes(
            f64::from(stroke.dashoffset()),
            dashes.iter().map(|value| f64::from(*value)),
        );
    }
    target.stroke(&style, transform, color, shape);
}

fn paint_color(paint: &usvg::Paint, opacity: f32) -> Option<Color> {
    let usvg::Paint::Color(value) = paint else {
        return None;
    };
    let color = Color::from_rgb8(value.red, value.green, value.blue);
    Some(color.multiply_alpha(opacity.clamp(0.0, 1.0)))
}

fn color_key(color: Color) -> u32 {
    let rgba = color.to_rgba8();
    u32::from_be_bytes([rgba.r, rgba.g, rgba.b, rgba.a])
}

fn to_affine(transform: usvg::Transform) -> Affine {
    Affine::new([
        f64::from(transform.sx),
        f64::from(transform.ky),
        f64::from(transform.kx),
        f64::from(transform.sy),
        f64::from(transform.tx),
        f64::from(transform.ty),
    ])
}

/// The circle a path traces, if it is one: usvg turns `<circle>` into curves,
/// and a circle is drawn analytically (one quad on D3D11) where a path is
/// tessellated. One closed contour whose points all lie on the circle that
/// fits its bounds.
pub(crate) fn circle_of(path: &BezPath) -> Option<Circle> {
    let elements = path.elements();
    if !matches!(elements.first(), Some(PathEl::MoveTo(_)))
        || !matches!(elements.last(), Some(PathEl::ClosePath))
        || elements[1..]
            .iter()
            .any(|element| matches!(element, PathEl::MoveTo(_)))
        || elements
            .iter()
            .filter(|element| matches!(element, PathEl::QuadTo(..) | PathEl::CurveTo(..)))
            .count()
            < 4
    {
        return None;
    }
    let bounds = path.bounding_box();
    let (width, height) = (bounds.width(), bounds.height());
    if width.is_nan() || width <= 0.0 || (width - height).abs() > width * 1e-3 {
        return None;
    }
    let (center, radius) = (bounds.center(), width / 2.0);
    let tolerance = (radius * 0.005).max(1e-4);
    for segment in path.segments() {
        for t in [0.0, 0.25, 0.5, 0.75] {
            if (segment.eval(t).distance(center) - radius).abs() > tolerance {
                return None;
            }
        }
    }
    Some(Circle::new(center, radius))
}

fn to_bez_path(path: &usvg::tiny_skia_path::Path) -> BezPath {
    use usvg::tiny_skia_path::PathSegment;

    let mut result = BezPath::new();
    for segment in path.segments() {
        match segment {
            PathSegment::MoveTo(point) => {
                result.move_to((f64::from(point.x), f64::from(point.y)));
            }
            PathSegment::LineTo(point) => {
                result.line_to((f64::from(point.x), f64::from(point.y)));
            }
            PathSegment::QuadTo(control, point) => {
                result.quad_to(
                    (f64::from(control.x), f64::from(control.y)),
                    (f64::from(point.x), f64::from(point.y)),
                );
            }
            PathSegment::CubicTo(control1, control2, point) => {
                result.curve_to(
                    (f64::from(control1.x), f64::from(control1.y)),
                    (f64::from(control2.x), f64::from(control2.y)),
                    (f64::from(point.x), f64::from(point.y)),
                );
            }
            PathSegment::Close => result.close_path(),
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn first_path(body: &str) -> BezPath {
        let source = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="800" height="800" viewBox="0 0 800 800">{body}</svg>"#
        );
        let tree = usvg::Tree::from_str(&source, &usvg::Options::default()).unwrap();
        fn find(group: &usvg::Group) -> Option<BezPath> {
            group.children().iter().find_map(|node| match node {
                usvg::Node::Path(path) => Some(to_bez_path(path.data())),
                usvg::Node::Group(group) => find(group),
                _ => None,
            })
        }
        find(tree.root()).unwrap()
    }

    const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"><rect width="4" height="4" fill="red"/></svg>"#;

    /// Run in processes `svg_is_parsed_once_something_puts_it_in` starts with every slot kept
    /// empty, as an app that has put no SVG and no image into the protocol finds them.
    #[test]
    fn the_svg_slot_by_a_source() {
        if std::env::var_os(crate::image_codecs::EMPTY_IN_TESTS).is_none() {
            return;
        }
        assert_eq!(SvgSource::new(""), SvgSource::EMPTY);
        assert!(!installed(), "an empty source fills nothing");
        let source = SvgSource::new(SQUARE);
        assert!(installed());
        assert_eq!(crate::image_codecs::installed(), (false, false));
        let scene = compile(&source).unwrap();
        assert!(rasterize(scene.tree(), 4, 4).is_ok());
    }

    #[test]
    fn the_svg_slot_by_an_image() {
        if std::env::var_os(crate::image_codecs::EMPTY_IN_TESTS).is_none() {
            return;
        }
        crate::image_codecs::install_icon();
        assert!(!installed());
        crate::image_codecs::install_full();
        assert!(installed());
        assert!(compile(SQUARE).is_ok());
    }

    #[test]
    fn svg_is_parsed_once_something_puts_it_in() {
        for name in [
            "svg::tests::the_svg_slot_by_a_source",
            "svg::tests::the_svg_slot_by_an_image",
        ] {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", name, "--test-threads", "1"])
                .env(crate::image_codecs::EMPTY_IN_TESTS, "1")
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success(),
                "{name}: {stdout}{}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(stdout.contains("1 passed"), "{name} did not run: {stdout}");
        }
    }

    #[test]
    fn svg_circles_are_recognized_and_other_shapes_are_not() {
        for (cx, cy, r) in [(10.0, 20.0, 3.5), (440.0, 380.0, 326.0), (0.5, 0.5, 0.25)] {
            let circle = circle_of(&first_path(&format!(
                r#"<circle cx="{cx}" cy="{cy}" r="{r}"/>"#
            )))
            .expect("a <circle> is a circle");
            assert!((circle.center.x - cx).abs() < 1e-3 && (circle.center.y - cy).abs() < 1e-3);
            assert!(
                (circle.radius - r).abs() < r * 1e-3,
                "{} vs {r}",
                circle.radius
            );
        }
        assert!(
            circle_of(&first_path(
                r#"<path d="M0 10a10 10 0 1 0 20 0a10 10 0 1 0-20 0z"/>"#
            ))
            .is_some()
        );
        for other in [
            r#"<ellipse cx="50" cy="50" rx="30" ry="29"/>"#,
            r#"<rect x="0" y="0" width="40" height="40" rx="12"/>"#,
            r#"<rect x="0" y="0" width="40" height="40" rx="20" ry="19"/>"#,
            r#"<rect x="0" y="0" width="40" height="40"/>"#,
            r#"<path d="M0 10a10 10 0 1 0 20 0z"/>"#,
            r#"<path d="M0 10a10 10 0 1 0 20 0a10 10 0 1 0-20 0zM40 10h5v5z"/>"#,
        ] {
            assert!(circle_of(&first_path(other)).is_none(), "{other}");
        }
    }

    #[test]
    fn usvg_normalizes_geometry_and_resolves_current_color_without_sentinel_collisions() {
        let scene = compile(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" color="#000000" data-tarve-current-color="1" fill="none"><rect x="2" y="2" width="5" height="5" fill="#010203"/><path d="M6 12h12" stroke="currentColor"/></svg>"##,
        )
        .unwrap();
        assert!(scene.vector);
        assert_eq!(scene.current_color, Some(CurrentColor::Marked));

        let resolved = tree_for(
            &scene,
            scene.variant(Color::from_rgba8(200, 10, 20, 128), false),
            1,
        )
        .0;
        assert_eq!(resolved.root().children().len(), 2);
        let usvg::Node::Path(literal) = &resolved.root().children()[0] else {
            panic!("usvg should normalize rect geometry to a path");
        };
        let literal = literal.fill().expect("literal fill");
        assert!(matches!(
            literal.paint(),
            usvg::Paint::Color(value) if (value.red, value.green, value.blue) == (1, 2, 3)
        ));

        let usvg::Node::Path(dynamic) = &resolved.root().children()[1] else {
            panic!("usvg should normalize path geometry");
        };
        let dynamic = dynamic.stroke().expect("currentColor stroke");
        assert!(matches!(
            dynamic.paint(),
            usvg::Paint::Color(value) if (value.red, value.green, value.blue) == (200, 10, 20)
        ));
        assert!((dynamic.opacity().get() - 128.0 / 255.0).abs() < 0.01);
    }

    #[test]
    fn complex_usvg_features_use_size_aware_bounded_resvg_fallback() {
        let scene = compile(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><defs><linearGradient id="g"><stop offset="0" stop-color="#ff0000"/><stop offset="1" stop-color="#0000ff"/></linearGradient></defs><rect width="24" height="24" fill="url(#g)"/></svg>"##,
        )
        .unwrap();
        assert!(!scene.vector);
        assert_eq!(scene.rasters.len(), 0);

        let variant = scene.variant(Color::from_rgb8(1, 2, 3), false);
        let (tree, vector) = tree_for(&scene, variant, 1);
        assert!(!vector);
        let box_24 = Rect::new(0.0, 0.0, 24.0, 24.0);
        let one_x = raster_for(&scene, &tree, box_24, variant, 1.0, 1).unwrap();
        assert_eq!((one_x.image.width, one_x.image.height), (24, 24));

        let two_x = raster_for(&scene, &tree, box_24, variant, 2.0, 2).unwrap();
        assert_eq!((two_x.image.width, two_x.image.height), (48, 48));
        assert_eq!(scene.rasters.len(), 2);

        let same_two_x = raster_for(&scene, &tree, box_24, variant, 2.0, 3).unwrap();
        assert_eq!(same_two_x.image.data.id(), two_x.image.data.id());

        let box_4096 = Rect::new(0.0, 0.0, 4096.0, 4096.0);
        let large = raster_for(&scene, &tree, box_4096, variant, 2.0, 4).unwrap();
        assert_eq!((large.image.width, large.image.height), (2048, 2048));
        assert_eq!(scene.rasters.len(), 2, "the one drawn longest ago went");
        assert!(
            large
                .image
                .data
                .data()
                .as_chunks::<4>()
                .0
                .iter()
                .any(|pixel| pixel[3] != 0)
        );
    }

    #[test]
    fn resvg_fallback_tracks_current_color_and_exact_rendering_features() {
        let scene = compile(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8" viewBox="0 0 8 8" color="#000000" data-tarve-current-color="1"><g opacity="0.5"><rect width="8" height="8" fill="currentColor"/></g></svg>"##,
        )
        .unwrap();
        assert!(!scene.vector, "group opacity requires isolated composition");

        let red = scene.variant(Color::from_rgb8(240, 0, 0), false);
        let (red_tree, _) = tree_for(&scene, red, 1);
        let red_raster = raster_for(
            &scene,
            &red_tree,
            Rect::new(0.0, 0.0, 8.0, 8.0),
            red,
            1.0,
            1,
        )
        .unwrap();
        let pixel = &red_raster.image.data.data()[(4 * 8 + 4) * 4..][..4];
        assert!(pixel[0] > 100 && pixel[1] == 0 && pixel[2] == 0 && pixel[3] > 100);

        let crisp = compile(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><path d="M0 4h8" stroke="#fff" shape-rendering="crispEdges"/></svg>"##,
        )
        .unwrap();
        assert!(!crisp.vector);

        let miter_clip = compile(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><path d="M0 8L4 0l4 8" fill="none" stroke="#fff" stroke-linejoin="miter-clip"/></svg>"##,
        )
        .unwrap();
        assert!(!miter_clip.vector);
    }

    const BLACK_INK: Color = Color::from_rgb8(0, 0, 0);

    thread_local! {
        static FRAME: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    }

    /// A frame of its own for each `painted`.
    fn next_frame() -> u64 {
        FRAME.with(|frame| {
            frame.set(frame.get() + 1);
            frame.get()
        })
    }

    /// What `draw` paints of `scene` over a `width`×`height` box, row by row.
    fn painted(scene: &SvgScene, (width, height): (u16, u16), dark: bool) -> Vec<[u8; 4]> {
        use vello_cpu::{Pixmap, RenderContext, Resources};
        let mut context = RenderContext::new(width, height);
        let mut resources = Resources::new();
        let mut images = Default::default();
        {
            let mut target =
                crate::paint::CpuPaintTarget::new(&mut context, &mut resources, &mut images);
            let rect = Rect::new(0.0, 0.0, f64::from(width), f64::from(height));
            draw(&mut target, scene, rect, BLACK_INK, dark, 1.0, next_frame());
            target.finish();
        }
        context.flush();
        let mut pixmap = Pixmap::new(width, height);
        context.render(&mut pixmap, &mut resources);
        pixmap
            .data()
            .iter()
            .map(|pixel| pixel.to_u8_array())
            .collect()
    }

    /// The box of the pixels `inked` picks (left, top, right, bottom; right and bottom
    /// exclusive) and how many there are.
    fn ink(
        pixels: &[[u8; 4]],
        width: usize,
        inked: impl Fn([u8; 4]) -> bool,
    ) -> Option<((usize, usize, usize, usize), usize)> {
        let mut bounds: Option<(usize, usize, usize, usize)> = None;
        let mut count = 0;
        for (index, pixel) in pixels.iter().enumerate() {
            if !inked(*pixel) {
                continue;
            }
            count += 1;
            let (x, y) = (index % width, index / width);
            bounds = Some(match bounds {
                None => (x, y, x + 1, y + 1),
                Some((l, t, r, b)) => (l.min(x), t.min(y), r.max(x + 1), b.max(y + 1)),
            });
        }
        bounds.map(|bounds| (bounds, count))
    }

    fn red(pixel: [u8; 4]) -> bool {
        pixel[3] > 128 && pixel[0] > 128 && pixel[1] < 96 && pixel[2] < 96
    }

    /// `<text {attrs}>{content}</text>` over 160×40, in red 24 px Arial unless `attrs` says.
    fn text_ink(attrs: &str, content: &str) -> ((usize, usize, usize, usize), usize) {
        let scene = compile(&format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="160" height="40"><g font-family="Arial, sans-serif" font-size="24" fill="#ff0000"><text {attrs}>{content}</text></g></svg>"##
        ))
        .unwrap();
        ink(&painted(&scene, (160, 40), false), 160, red)
            .unwrap_or_else(|| panic!("<text {attrs}>{content}</text> drew nothing"))
    }

    // Expected boxes are Arial's metrics (Liberation Sans has the same): "Tarve" at 24 px
    // advances 61.4 px, caps stand 17.2 px, T's ink starts 0.5 px in and e's ends 0.9 px short.
    #[test]
    fn svg_text_is_drawn_in_the_app_fonts_where_its_attributes_put_it() {
        let ((left, top, right, bottom), _) = text_ink(r#"x="10" y="30""#, "Tarve");
        assert!((10..=12).contains(&left), "left {left}");
        assert!((11..=15).contains(&top), "top {top}");
        assert!((67..=74).contains(&right), "right {right}");
        assert!(
            (30..=31).contains(&bottom),
            "the baseline is y: bottom {bottom}"
        );

        let ((left, _, right, _), _) = text_ink(r#"x="80" y="30" text-anchor="middle""#, "Tarve");
        assert!(
            (left + right).abs_diff(160) <= 4,
            "middle centres the run on x: {left}..{right}"
        );
        let ((_, _, right, _), _) = text_ink(r#"x="150" y="30" text-anchor="end""#, "Tarve");
        assert!(
            (147..=151).contains(&right),
            "end ends the run at x: {right}"
        );
    }

    #[test]
    fn svg_text_styling_changes_what_is_drawn() {
        let ((left, top, right, bottom), normal) = text_ink(r#"x="10" y="30""#, "Tarve");
        let ((spaced_left, _, spaced_right, _), _) =
            text_ink(r#"x="10" y="30" letter-spacing="8""#, "Tarve");
        let growth = (spaced_right - spaced_left) - (right - left);
        assert!(
            (30..=34).contains(&growth),
            "8 px after each of the four inner letters: {growth}"
        );

        let (_, bold) = text_ink(r#"x="10" y="30" font-weight="bold""#, "Tarve");
        assert!(
            bold * 10 > normal * 13,
            "bold strokes are heavier: {bold} vs {normal}"
        );

        let ((_, big_top, _, big_bottom), _) = text_ink(r#"x="10" y="38" font-size="36""#, "Tarve");
        let ratio = (big_bottom - big_top) as f64 / (bottom - top) as f64;
        assert!(
            (1.4..=1.6).contains(&ratio),
            "36 px caps over 24 px: {ratio}"
        );

        let ((sans_left, _, sans_right, _), _) = text_ink(r#"x="10" y="30""#, "iiiii");
        let ((mono_left, _, mono_right, _), _) = text_ink(
            r#"x="10" y="30" font-family="'Courier New', monospace""#,
            "iiiii",
        );
        assert!(
            (mono_right - mono_left) > 2 * (sans_right - sans_left),
            "a monospace i advances as far as an M: {}..{} vs {}..{}",
            mono_left,
            mono_right,
            sans_left,
            sans_right
        );

        // An upright l is a vertical stem; an italic one leans right as it rises.
        let scene = |style: &str| {
            compile(&format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="60"><text x="10" y="50" font-family="Arial, sans-serif" font-size="48" fill="#ff0000" font-style="{style}">l</text></svg>"##
            ))
            .unwrap()
        };
        let lean = |style: &str| {
            let pixels = painted(&scene(style), (40, 60), false);
            let ((_, top, _, bottom), _) = ink(&pixels, 40, red).unwrap();
            let row_left = |y: usize| (0..40).find(|x| red(pixels[y * 40 + x])).unwrap();
            row_left(top + 2) as isize - row_left(bottom - 2) as isize
        };
        assert!(lean("normal").abs() <= 1, "upright: {}", lean("normal"));
        assert!(lean("italic") >= 4, "italic: {}", lean("italic"));

        let ((left, top, right, bottom), _) = text_ink(
            r#"x="80" y="4" transform="rotate(90 80 4)" font-size="12""#,
            "Tarve",
        );
        assert!(
            bottom - top > 2 * (right - left),
            "rotated a quarter turn the run stands: {left},{top}..{right},{bottom}"
        );

        let scene = compile(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="160" height="40"><text x="10" y="30" font-family="Arial, sans-serif" font-size="24" fill="none" stroke="#0000ff" stroke-width="1.5">Tarve</text></svg>"##,
        )
        .unwrap();
        let pixels = painted(&scene, (160, 40), false);
        assert!(ink(&pixels, 160, red).is_none(), "fill none fills nothing");
        let blue = |pixel: [u8; 4]| pixel[3] > 128 && pixel[2] > 128 && pixel[0] < 96;
        let ((left, _, right, _), _) = ink(&pixels, 160, blue).expect("the outline is stroked");
        assert!((9..=12).contains(&left) && (67..=76).contains(&right));
    }

    #[test]
    fn svg_text_is_laid_out_in_the_text_engines_fonts_without_making_fonts_of_its_own() {
        let _engine = crate::text::TextEngine::new();
        let made = crate::text::CONTEXTS_MADE.with(std::cell::Cell::get);
        let scene = compile(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><text x="2" y="16" font-family="Arial" font-size="16" fill="#ff0000">Hi</text></svg>"##,
        )
        .unwrap();
        assert!(ink(&painted(&scene, (40, 20), false), 40, red).is_some());
        assert_eq!(
            crate::text::CONTEXTS_MADE.with(std::cell::Cell::get),
            made,
            "no font collection is made for SVG text"
        );
    }

    #[test]
    fn svg_text_reads_style_sheets_spans_and_paths_as_a_browser() {
        let ink_of = |body: &str, width: u16| {
            let scene = compile(&format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="40">{body}</svg>"##
            ))
            .unwrap();
            ink(
                &painted(&scene, (width, 40), false),
                usize::from(width),
                red,
            )
        };
        // Type and class rules reach the text; one for paths does not reach its glyphs.
        let styled = ink_of(
            r##"<style>text { font: bold 24px Arial, sans-serif; fill: #ff0000 } .far { letter-spacing: 6px } path { fill: #0000ff }</style><text class="far" x="4" y="30">Tarve</text>"##,
            200,
        )
        .expect("the text is red as its rule says");
        let plain = ink_of(
            r##"<text x="4" y="30" font-family="Arial, sans-serif" font-size="24" font-weight="bold" fill="#ff0000">Tarve</text>"##,
            200,
        )
        .unwrap();
        let ((left, _, right, _), _) = styled;
        let ((plain_left, _, plain_right, _), _) = plain;
        assert_eq!(left, plain_left);
        assert!(
            (right - left).abs_diff(plain_right - plain_left + 24) <= 2,
            "6 px after each of the four inner letters: {left}..{right} vs {plain_left}..{plain_right}"
        );

        // A span's dy moves it and what follows down; dx moves it right.
        let ((_, top, _, bottom), _) = ink_of(
            r##"<text x="4" y="20" font-family="Arial" font-size="16" fill="#ff0000">H<tspan dx="10" dy="10">H</tspan></text>"##,
            60,
        )
        .unwrap();
        assert!(
            bottom - top >= 20,
            "the span sits 10 px lower: {top}..{bottom}"
        );

        // Along a path: a straight path down the middle stands the text up.
        let ((left, top, right, bottom), _) = ink_of(
            r##"<defs><path id="p" d="M20 2V38"/></defs><text font-family="Arial" font-size="12" fill="#ff0000"><textPath href="#p">Tarve</textPath></text>"##,
            40,
        )
        .unwrap();
        assert!(
            bottom - top > 2 * (right - left) && (8..=30).contains(&left),
            "laid along the path: {left},{top}..{right},{bottom}"
        );
    }

    #[test]
    fn prefers_color_scheme_follows_the_window_and_keeps_a_look_per_scheme() {
        let style = "<style>.s { fill: #000000 } @media (prefers-color-scheme: dark) { .s { fill: #ffffff } }</style>";
        let shapes = compile(&format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8">{style}<rect class="s" width="8" height="8"/></svg>"##
        ))
        .unwrap();
        assert!(shapes.follows_scheme());
        assert_eq!(painted(&shapes, (8, 8), false)[36], [0, 0, 0, 255]);
        assert_eq!(painted(&shapes, (8, 8), true)[36], [255, 255, 255, 255]);

        let text = |style: &str| {
            compile(&format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20">{style}<text class="s" x="2" y="16" font-family="Arial" font-size="16">Hi</text></svg>"##
            ))
            .unwrap()
        };
        let white = |pixel: [u8; 4]| pixel[3] > 200 && pixel[0] > 200;
        let black = |pixel: [u8; 4]| pixel[3] > 200 && pixel[0] < 60;
        let follows = text(style);
        let light = painted(&follows, (40, 20), false);
        assert!(ink(&light, 40, black).is_some() && ink(&light, 40, white).is_none());
        let dark = painted(&follows, (40, 20), true);
        assert!(ink(&dark, 40, white).is_some() && ink(&dark, 40, black).is_none());
        let dark_look =
            |svg: &SvgScene| tree_for(svg, svg.variant(BLACK_INK, true), next_frame()).0;
        let kept = dark_look(&follows);
        painted(&follows, (40, 20), false);
        assert!(
            Arc::ptr_eq(&kept, &dark_look(&follows)),
            "each scheme's look is kept"
        );

        let plain = text("<style>.s { fill: #000000 }</style>");
        assert!(!plain.follows_scheme());
        let dark = painted(&plain, (40, 20), true);
        assert!(ink(&dark, 40, black).is_some());
        assert!(
            Arc::ptr_eq(&dark_look(&plain), &plain.tree),
            "an SVG not asking for the scheme is not laid out again for it"
        );
    }

    #[test]
    fn prefers_color_scheme_nested_in_other_at_rules_applies() {
        for css in [
            "@media screen { @media (prefers-color-scheme: dark) { rect { fill: #ffffff } } }",
            "@supports (display: block) { @media (prefers-color-scheme: dark) { rect { fill: #ffffff } } }",
            "@media (prefers-color-scheme: dark) { @media screen { rect { fill: #ffffff } } }",
            "@media (prefers-color-scheme: dark) { @supports (display: block) { rect { fill: #ffffff } } }",
        ] {
            let scene = compile(&format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="2" height="2"><style>rect {{ fill: #000000 }} {css}</style><rect width="2" height="2"/></svg>"##
            ))
            .unwrap();
            assert_eq!(
                painted(&scene, (2, 2), false)[0],
                [0, 0, 0, 255],
                "light: {css}"
            );
            assert_eq!(
                painted(&scene, (2, 2), true)[0],
                [255, 255, 255, 255],
                "dark: {css}"
            );
        }
    }

    #[test]
    fn svg_text_follows_the_document_as_a_browser_does() {
        let scene = compile(
            r##"<!DOCTYPE svg [<!ENTITY t "<text x='2' y='30' font-family='Arial' font-size='24' fill='#00ff00'>Hi</text>">]><svg xmlns="http://www.w3.org/2000/svg" width="160" height="40"><rect width="20" height="20" fill="#ff0000"/>&t;</svg>"##,
        )
        .expect("an SVG with text declared in its DTD loads");
        assert!(ink(&painted(&scene, (160, 40), false), 160, red).is_some());

        let blue = |pixel: [u8; 4]| pixel[3] > 128 && pixel[2] > 128 && pixel[0] < 96;
        let scene = compile(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="160" height="40" font-family="Arial" font-size="24"><switch><text x="2" y="30" systemLanguage="xx" fill="#0000ff">Other</text><text x="2" y="30" fill="#ff0000">Fallback</text></switch></svg>"##,
        )
        .unwrap();
        let pixels = painted(&scene, (160, 40), false);
        assert!(ink(&pixels, 160, red).is_some() && ink(&pixels, 160, blue).is_none());

        let scene = compile(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="160" height="40"><style>path { marker-end: url(#m) }</style><marker id="m" markerWidth="40" markerHeight="40" markerUnits="userSpaceOnUse"><rect width="40" height="40" fill="#0000ff"/></marker><text x="2" y="30" font-family="Arial" font-size="24" fill="#ff0000">Hi</text></svg>"##,
        )
        .unwrap();
        let pixels = painted(&scene, (160, 40), false);
        assert!(ink(&pixels, 160, red).is_some());
        assert!(ink(&pixels, 160, blue).is_none(), "no marker on glyphs");

        let ((left, ..), _) =
            text_ink(r#"x="2" y="30" style="transform: translate(100, 0)""#, "Hi");
        assert!(left >= 100, "CSS transform moves the text: {left}");

        // spacingAndGlyphs scales the run's advance, bearings and all, to textLength.
        let stretched = |length: u32| {
            let ((left, _, right, _), _) = text_ink(
                &format!(r#"x="2" y="30" textLength="{length}" lengthAdjust="spacingAndGlyphs""#),
                "Hi",
            );
            (right - left) as f64
        };
        let (wide, narrow) = (stretched(150), stretched(75));
        assert!(
            (1.85..=2.15).contains(&(wide / narrow)),
            "twice the textLength draws the run twice as wide: {wide} vs {narrow}"
        );

        let ((_, plain, ..), _) = text_ink(r#"x="2" y="34""#, "x");
        let ((_, raised, ..), _) = text_ink(
            r#"x="2" y="34""#,
            r#"<tspan baseline-shift="super">x</tspan>"#,
        );
        assert!(
            (10..=16).contains(&(plain - raised)),
            "super sits half a line up: {plain} vs {raised}"
        );
    }

    type Ink = Option<((usize, usize, usize, usize), usize)>;

    fn blue(pixel: [u8; 4]) -> bool {
        pixel[3] > 128 && pixel[2] > 128 && pixel[0] < 96
    }

    /// The red and the blue ink of `body` in a 400×140 SVG. The boxes the tests below expect
    /// are Chrome's, measured on the same SVGs at 1x; those that depend on Arial's metrics fall
    /// back to Liberation Sans, which shares them, where Arial is missing (Linux).
    fn red_and_blue(body: &str) -> (Ink, Ink) {
        let scene = compile(&format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="400" height="140">{body}</svg>"##
        ))
        .unwrap();
        let pixels = painted(&scene, (400, 140), false);
        (ink(&pixels, 400, red), ink(&pixels, 400, blue))
    }

    fn near(value: usize, expected: usize) -> bool {
        value.abs_diff(expected) <= 2
    }

    #[test]
    fn svg_text_length_ending_before_a_later_chunk_lays_out_both() {
        let (red, _) = red_and_blue(
            r##"<text x="10" y="40" font-family="Arial" font-size="20" fill="#ff0000"><tspan textLength="150">ab</tspan>c<tspan x="10" y="90">next line</tspan></text>"##,
        );
        let ((left, _, _, bottom), _) = red.expect("the text is drawn");
        assert!(
            near(left, 11) && near(bottom, 90),
            "the second chunk starts at x on the next line: {left}, {bottom}"
        );
    }

    #[test]
    fn svg_text_length_spaces_what_follows_one_step_further_as_chrome_does() {
        let (_, after) = red_and_blue(
            r##"<text x="10" y="40" font-family="Arial" font-size="20" fill="#ff0000">a<tspan textLength="150">tspan len</tspan><tspan fill="#0000ff">b</tspan></text>"##,
        );
        let ((left, ..), _) = after.unwrap();
        assert!(near(left, 181), "one more step after the span: {left}");

        let (_, after) = red_and_blue(
            r##"<text x="10" y="40" font-family="Arial" font-size="20" fill="#ff0000">a<tspan textLength="60">x</tspan><tspan fill="#0000ff">b</tspan></text>"##,
        );
        let ((left, ..), _) = after.unwrap();
        assert!(near(left, 33), "one character is not spaced: {left}");
    }

    #[test]
    fn svg_text_length_of_right_to_left_text_spans_it_and_spaces_it_in_visual_order() {
        let (red, _) = red_and_blue(
            r##"<text x="390" y="40" font-family="Arial" font-size="20" direction="rtl" textLength="150" fill="#ff0000">שלום עולם</text>"##,
        );
        let ((left, _, right, _), _) = red.unwrap();
        assert!(
            near(left, 242) && near(right, 389),
            "150 px ending at x: {left}..{right}"
        );

        let (_, hebrew) = red_and_blue(
            r##"<text x="10" y="40" font-family="Arial" font-size="20" textLength="380" fill="#ff0000">English <tspan fill="#0000ff">עברית</tspan> English</text>"##,
        );
        let ((left, _, right, _), _) = hebrew.unwrap();
        assert!(
            near(left, 157) && near(right, 242),
            "the right-to-left word is spaced as the rest: {left}..{right}"
        );
    }

    #[test]
    fn svg_text_inside_a_sub_or_super_span_sits_on_its_shifted_baseline() {
        let (_, small) = red_and_blue(
            r##"<text x="10" y="60" font-family="Arial" font-size="32" fill="#ff0000">X<tspan baseline-shift="super">a<tspan font-size="12" fill="#0000ff">b12</tspan></tspan></text>"##,
        );
        let ((_, top, _, bottom), _) = small.unwrap();
        assert!(
            near(top, 33) && near(bottom, 42),
            "raised half the 32 px font's height: {top}..{bottom}"
        );
    }

    #[test]
    fn svg_text_gradients_over_the_bounding_box_span_the_whole_text() {
        let gradients = r##"<defs><linearGradient id="h"><stop offset=".5" stop-color="#ff0000"/><stop offset=".5" stop-color="#0000ff"/></linearGradient><linearGradient id="v" x2="0" y2="1"><stop offset=".5" stop-color="#ff0000"/><stop offset=".5" stop-color="#0000ff"/></linearGradient><linearGradient id="t" href="#h" gradientTransform="translate(.25 0)"/><linearGradient id="c" href="#t"/></defs>"##;
        for (text, red_right, blue_left) in [
            (
                r##"fill="#00ff00">Plain <tspan fill="url(#h)">gradient</tspan>"##,
                129,
                135,
            ),
            (
                r##"fill="url(#h)">Grad<tspan font-size="60">IENT</tspan>ient"##,
                152,
                160,
            ),
            (
                r##"fill="url(#h)">Grad<tspan stroke="url(#h)" stroke-width="2">ient</tspan> end"##,
                126,
                126,
            ),
            // Its own transform, or one it takes by `href`, moves it over the text's box.
            (
                r##"fill="url(#t)">Grad<tspan font-size="60">IENT</tspan>ient"##,
                228,
                228,
            ),
            (
                r##"fill="url(#c)">Grad<tspan font-size="60">IENT</tspan>ient"##,
                228,
                228,
            ),
        ] {
            let (red, blue) = red_and_blue(&format!(
                r#"{gradients}<text x="10" y="100" font-family="Arial, 'Liberation Sans'" font-size="40" {text}</text>"#
            ));
            let (((_, _, right, _), _), ((left, ..), _)) = (red.unwrap(), blue.unwrap());
            assert!(
                near(right, red_right) && near(left, blue_left),
                "{text}: red to {right}, blue from {left}"
            );
        }
        // Inherited from a group, by attribute or by a style rule.
        for group in [
            r##"<g fill="url(#h)">"##,
            r##"<style>.k { fill: url(#h) }</style><g class="k">"##,
        ] {
            let (red, blue) = red_and_blue(&format!(
                r#"{gradients}{group}<text x="10" y="100" font-family="Arial, 'Liberation Sans'" font-size="40">Grad<tspan font-size="60">IENT</tspan>ient</text></g>"#
            ));
            let (((_, _, right, _), _), ((left, ..), _)) = (red.unwrap(), blue.unwrap());
            assert!(
                near(right, 152) && near(left, 160),
                "{group}: red to {right}, blue from {left}"
            );
        }
        // The box is the glyphs' cells, ascent to descent, not their ink.
        let (red, blue) = red_and_blue(&format!(
            r#"{gradients}<text x="10" y="120" font-family="Arial, 'Liberation Sans'" font-size="100" fill="url(#v)">xx</text>"#
        ));
        let (((_, _, _, bottom), _), ((_, top, ..), _)) = (red.unwrap(), blue.unwrap());
        assert!(
            near(bottom, 85) && near(top, 85),
            "red above 85, blue below: {bottom}, {top}"
        );
    }

    #[test]
    fn svg_text_patterns_over_the_bounding_box_tile_the_whole_text() {
        let patterns = r##"<defs>
            <pattern id="q" width="1" height="1"><rect width="1000" height="30" fill="#ff0000"/><rect y="30" width="1000" height="1000" fill="#0000ff"/></pattern>
            <pattern id="r" width="0.5" height="1"><rect width="20" height="1000" fill="#ff0000"/><rect x="20" width="1000" height="1000" fill="#0000ff"/></pattern>
            <pattern id="s" width="1" height="1" patternContentUnits="objectBoundingBox"><rect width="1" height=".5" fill="#ff0000"/><rect y=".5" width="1" height=".5" fill="#0000ff"/></pattern>
            <pattern id="u" patternUnits="userSpaceOnUse" width="400" height="140" patternContentUnits="objectBoundingBox"><rect width=".5" height="10" fill="#ff0000"/><rect x=".5" width="10" height="10" fill="#0000ff"/></pattern>
            <pattern id="t" href="#q" patternTransform="translate(0 10)"/>
            <pattern id="v" width="1" height="1" viewBox="0 0 10 10" preserveAspectRatio="none"><rect width="10" height="5" fill="#ff0000"/><rect y="5" width="10" height="5" fill="#0000ff"/></pattern>
        </defs>"##;
        // Where the red ends and the blue begins, across (x) or down (y).
        for (pattern, across, red_end, blue_start) in [
            ("q", false, 67, 67),
            ("r", true, 122, 30),
            ("s", false, 76, 76),
            ("u", true, 92, 93),
            ("t", false, 77, 77),
            ("v", false, 76, 76),
        ] {
            let (red, blue) = red_and_blue(&format!(
                r#"{patterns}<text x="10" y="100" font-family="Arial, 'Liberation Sans'" font-size="40" fill="url(#{pattern})">Pat<tspan font-size="70">TE</tspan>rn</text>"#
            ));
            let (((_, _, right, bottom), _), ((left, top, ..), _)) = (red.unwrap(), blue.unwrap());
            let (end, start) = if across { (right, left) } else { (bottom, top) };
            assert!(
                near(end, red_end) && near(start, blue_start),
                "{pattern}: red to {end}, blue from {start}"
            );
        }
    }

    #[test]
    fn svg_text_length_inside_another_takes_one_step_of_the_outer_spacing() {
        for (length, body, expected) in [
            (
                300,
                r##"a<tspan textLength="100">b<tspan fill="#0000ff">c</tspan>d</tspan>efg"##,
                131,
            ),
            (
                300,
                r##"a<tspan textLength="100">bcd</tspan><tspan fill="#0000ff">e</tspan>fg"##,
                219,
            ),
            (
                320,
                r##"a<tspan textLength="200">b<tspan textLength="60">cd</tspan><tspan fill="#0000ff">e</tspan></tspan>f"##,
                275,
            ),
            (
                300,
                r##"a<tspan textLength="60">bc</tspan><tspan textLength="60"><tspan fill="#0000ff">d</tspan>e</tspan>f"##,
                179,
            ),
            // One element alone inside is one step: nothing to space.
            (
                300,
                r##"<tspan textLength="100">bc<tspan fill="#0000ff">d</tspan></tspan>"##,
                100,
            ),
        ] {
            let (_, blue) = red_and_blue(&format!(
                r##"<text x="10" y="90" font-family="Arial, 'Liberation Sans'" font-size="20" fill="#ff0000" textLength="{length}">{body}</text>"##
            ));
            let ((left, ..), _) = blue.unwrap();
            assert!(near(left, expected), "{body}: {left}");
        }
    }

    #[test]
    fn svg_text_transform_origin_turns_it_about_that_point() {
        let (about_origin, _) = red_and_blue(
            r##"<text x="200" y="60" font-family="Arial" font-size="20" fill="#ff0000" transform="rotate(5)" transform-origin="200 60">Transform origin</text>"##,
        );
        let (about_point, _) = red_and_blue(
            r##"<text x="200" y="60" font-family="Arial" font-size="20" fill="#ff0000" transform="rotate(5 200 60)">Transform origin</text>"##,
        );
        assert_eq!(about_origin.unwrap().0, about_point.unwrap().0);
    }

    #[test]
    fn current_color_after_a_closing_angle_in_markup_still_follows_the_node() {
        for body in [
            "<style><![CDATA[svg > rect { fill: currentColor }]]></style><rect width=\"2\" height=\"2\"/>",
            "<rect data-note=\"a>b\" width=\"2\" height=\"2\" fill=\"currentColor\"/>",
        ] {
            let scene = compile_with(
                &format!(
                    r##"<svg xmlns="http://www.w3.org/2000/svg" width="2" height="2">{body}</svg>"##
                ),
                Resources::Default,
            )
            .unwrap();
            let (_, image) =
                image_variant(&scene, (2, 2), Color::from_rgb8(0, 200, 0), false, 1).unwrap();
            assert_eq!(&image.data.data()[..4], &[0, 200, 0, 255], "{body}");
        }
    }

    #[test]
    fn current_color_in_any_case_takes_the_node_colour() {
        let follows = compile_with(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="6" height="2"><style>.b { fill: CurrentColor }</style><rect width="2" height="2" fill="currentcolor"/><rect class="b" x="2" width="2" height="2"/><rect x="4" width="2" height="2" style="fill:CURRENTCOLOR"/></svg>"##,
            Resources::Default,
        )
        .unwrap();
        let (_, image) =
            image_variant(&follows, (6, 2), Color::from_rgb8(0, 200, 0), false, 1).unwrap();
        for x in [0, 2, 4] {
            assert_eq!(
                &image.data.data()[x * 4..x * 4 + 4],
                &[0, 200, 0, 255],
                "column {x}"
            );
        }
    }

    #[test]
    fn every_variant_drawn_in_a_frame_is_kept_for_the_next() {
        let colours: Vec<Color> = (1..=5).map(|i| Color::from_rgb8(40 * i, 0, 0)).collect();
        let image = compile_with(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"><rect width="4" height="4" fill="currentColor"/></svg>"##,
            Resources::Default,
        )
        .unwrap();
        let rasters = |frame| -> Vec<u64> {
            colours
                .iter()
                .map(|&colour| {
                    image_variant(&image, (4, 4), colour, false, frame)
                        .unwrap()
                        .1
                        .data
                        .id()
                })
                .collect()
        };
        let first = rasters(1);
        assert_eq!(
            rasters(2),
            first,
            "repainted, no colour is rasterized again"
        );

        let inline = compile(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4" color="#000000" data-tarve-current-color="1"><path d="M0 0h4v4z" fill="currentColor"/></svg>"##,
        )
        .unwrap();
        let trees = |frame| -> Vec<Arc<usvg::Tree>> {
            colours
                .iter()
                .map(|&colour| tree_for(&inline, inline.variant(colour, false), frame).0)
                .collect()
        };
        let first = trees(1);
        for (kept, again) in first.iter().zip(trees(2)) {
            assert!(Arc::ptr_eq(kept, &again), "repainted, none is parsed again");
        }
    }

    #[test]
    fn current_color_in_svg_images_takes_the_node_colour_unless_the_svg_sets_one() {
        let follows = compile_with(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"><rect width="4" height="4" fill="currentColor"/></svg>"##,
            Resources::Default,
        )
        .unwrap();
        assert!(follows.varies());
        let (_, image) =
            image_variant(&follows, (4, 4), Color::from_rgb8(0, 200, 0), false, 1).unwrap();
        assert_eq!(&image.data.data()[..4], &[0, 200, 0, 255]);
        assert!(
            image_variant(&follows, (4, 4), BLACK_INK, false, 1).is_none(),
            "black is what its default pixels show"
        );

        let own = compile_with(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4" color="#0000ff"><rect width="4" height="4" fill="currentColor"/></svg>"##,
            Resources::Default,
        )
        .unwrap();
        assert!(!own.varies());
        assert!(image_variant(&own, (4, 4), Color::from_rgb8(0, 200, 0), false, 1).is_none());
    }
}
