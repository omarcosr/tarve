//! Images loaded whole while the update is applied (raw pixels, SVGs, shell icons), and the
//! renderer of SVG sources.
use super::image_decode::{
    decode_raster_oriented, encoded_bytes, looks_like_svg, rgba_image_data,
};
use super::*;

pub(super) fn load_image_data(node: &Node) -> Result<ImageData, String> {
    if let Some(source) = node.extra().image.as_deref() {
        return match source {
            ImageSource::Encoded {
                data, media_type, ..
            } => {
                let bytes = encoded_bytes(data)?;
                if media_type.eq_ignore_ascii_case("image/svg+xml") || looks_like_svg(&bytes) {
                    load_svg_data(&bytes, None)
                } else {
                    decode_raster_oriented(&bytes)
                }
            }
            ImageSource::Rgba {
                data,
                width,
                height,
                premultiplied,
                ..
            } => {
                if data
                    .base64_len()
                    .is_some_and(|len| len > MAX_IMAGE_BASE64_BYTES)
                {
                    return Err(format!(
                        "base64 RGBA data exceeds the {MAX_IMAGE_BASE64_BYTES} byte transport limit"
                    ));
                }
                let bytes = data
                    .bytes()
                    .map_err(|error| format!("invalid base64 RGBA data: {error}"))?;
                rgba_image_data(*width, *height, bytes, *premultiplied)
            }
        };
    }
    load_image_path(&node.extra().src)
}

pub(super) fn load_image_path(path: &str) -> Result<ImageData, String> {
    let extension = Path::new(path)
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default();
    if extension.eq_ignore_ascii_case("svg") {
        return load_svg_image(path);
    }
    #[cfg(target_os = "windows")]
    if crate::exe_icon::is_icon_path(path) {
        let (width, height, rgba) = crate::exe_icon::load(path)?;
        return rgba_image_data(width, height, rgba, true);
    }
    let bytes = fs::read(path).map_err(|error| error.to_string())?;
    decode_raster_oriented(&bytes)
}

fn load_svg_image(path: &str) -> Result<ImageData, String> {
    let bytes = fs::read(path).map_err(|error| error.to_string())?;
    let resources_dir = fs::canonicalize(path)
        .ok()
        .and_then(|resolved| resolved.parent().map(Path::to_path_buf));
    load_svg_data(&bytes, resources_dir)
}

pub(super) fn load_svg_data(
    bytes: &[u8],
    resources_dir: Option<PathBuf>,
) -> Result<ImageData, String> {
    let options = resvg::usvg::Options {
        resources_dir,
        ..resvg::usvg::Options::default()
    };
    render_svg_tree(bytes, &options)
}

/// An SVG from the network: its `<image href>`s may embed data URLs but never
/// read local files, which usvg's default resolver would.
pub(super) fn load_untrusted_svg_data(bytes: &[u8]) -> Result<ImageData, String> {
    let options = resvg::usvg::Options {
        image_href_resolver: resvg::usvg::ImageHrefResolver {
            resolve_data: resvg::usvg::ImageHrefResolver::default_data_resolver(),
            resolve_string: Box::new(|_, _| None),
        },
        ..resvg::usvg::Options::default()
    };
    render_svg_tree(bytes, &options)
}

fn render_svg_tree(bytes: &[u8], options: &resvg::usvg::Options) -> Result<ImageData, String> {
    if bytes.is_empty() || bytes.len() > MAX_IMAGE_ENCODED_BYTES {
        return Err(format!(
            "encoded SVG size must be 1..={MAX_IMAGE_ENCODED_BYTES} bytes"
        ));
    }
    let tree = resvg::usvg::Tree::from_data(bytes, options).map_err(|error| error.to_string())?;
    let intrinsic = tree.size().to_int_size();
    let largest = intrinsic.width().max(intrinsic.height()).max(1);
    let scale = if largest > MAX_SVG_RASTER_DIMENSION {
        MAX_SVG_RASTER_DIMENSION as f32 / largest as f32
    } else {
        1.0
    };
    let width = ((intrinsic.width() as f32 * scale).round() as u32).max(1);
    let height = ((intrinsic.height() as f32 * scale).round() as u32).max(1);
    let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height)
        .ok_or_else(|| format!("SVG raster target is too large: {width}x{height}"))?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    rgba_image_data(width, height, pixmap.take(), true)
}
