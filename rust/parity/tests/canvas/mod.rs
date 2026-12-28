//! A `<canvas>`'s typed drawing (`Command::CanvasDraw`) in the form rust/parity/lib/canvas-list.ts
//! decodes the TypeScript node's TVCL list to: one list of ops with their arguments, numbers as the
//! list's f32s, colours `#rrggbbaa`, paths their verbs with their points.

use serde_json::{Value, json};
use tarve::host::kurbo::{BezPath, PathEl, Point};
use tarve::host::{
    CanvasDrawing, CanvasFillRule, CanvasFilter, CanvasGradientKind, CanvasOp, CanvasPaint,
};

const CAPS: [&str; 3] = ["butt", "round", "square"];
const JOINS: [&str; 3] = ["miter", "round", "bevel"];
const ALIGNS: [&str; 5] = ["start", "end", "left", "right", "center"];
const BASELINES: [&str; 6] = [
    "alphabetic",
    "top",
    "hanging",
    "middle",
    "ideographic",
    "bottom",
];
const COMPOSITES: [&str; 27] = [
    "source-over",
    "source-in",
    "source-out",
    "source-atop",
    "destination-over",
    "destination-in",
    "destination-out",
    "destination-atop",
    "lighter",
    "copy",
    "xor",
    "multiply",
    "screen",
    "overlay",
    "darken",
    "lighten",
    "color-dodge",
    "color-burn",
    "hard-light",
    "soft-light",
    "difference",
    "exclusion",
    "hue",
    "saturation",
    "color",
    "luminosity",
    "clear",
];
const VARIANT_CAPS: [&str; 7] = [
    "normal",
    "small-caps",
    "all-small-caps",
    "petite-caps",
    "all-petite-caps",
    "unicase",
    "titling-caps",
];

fn colour(rgba: u32) -> String {
    let [r, g, b, a] = rgba.to_le_bytes();
    format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
}

fn numbers(values: &[f32]) -> Vec<f64> {
    values.iter().map(|value| f64::from(*value)).collect()
}

fn rule(rule: CanvasFillRule) -> &'static str {
    match rule {
        CanvasFillRule::NonZero => "nonzero",
        CanvasFillRule::EvenOdd => "evenodd",
    }
}

fn path(path: &BezPath) -> Value {
    let point = |p: &Point| [f64::from(p.x as f32), f64::from(p.y as f32)];
    let segment = |verb: &str, points: &[Point]| {
        let mut out = vec![json!(verb)];
        out.extend(points.iter().flat_map(point).map(Value::from));
        Value::Array(out)
    };
    path.elements()
        .iter()
        .map(|element| match element {
            PathEl::MoveTo(a) => segment("M", &[*a]),
            PathEl::LineTo(a) => segment("L", &[*a]),
            PathEl::QuadTo(a, b) => segment("Q", &[*a, *b]),
            PathEl::CurveTo(a, b, c) => segment("C", &[*a, *b, *c]),
            PathEl::ClosePath => segment("Z", &[]),
        })
        .collect()
}

fn paint(paint: &CanvasPaint) -> Value {
    match paint {
        CanvasPaint::Solid(rgba) => json!({ "kind": "solid", "color": colour(*rgba) }),
        CanvasPaint::Gradient {
            kind,
            coords,
            alpha,
            stops,
        } => {
            let (kind, count) = match kind {
                CanvasGradientKind::Linear => ("linear", 4),
                CanvasGradientKind::Radial => ("radial", 6),
                CanvasGradientKind::Conic => ("conic", 3),
            };
            let stops: Vec<Value> = stops
                .iter()
                .map(|(offset, rgba)| json!([f64::from(*offset), colour(*rgba)]))
                .collect();
            json!({ "kind": kind, "coords": numbers(&coords[..count]), "alpha": f64::from(*alpha), "stops": stops })
        }
        CanvasPaint::Pattern {
            image,
            repeat_x,
            repeat_y,
            sampling,
            matrix,
            alpha,
        } => json!({
            "kind": "pattern", "image": image, "repeat": [repeat_x, repeat_y], "sampling": sampling, "matrix": numbers(matrix), "alpha": f64::from(*alpha),
        }),
    }
}

fn op(op: &CanvasOp) -> Value {
    match op {
        CanvasOp::Fill {
            rule: fill,
            paint: with,
            path: shape,
        } => {
            json!({ "op": "fill", "rule": rule(*fill), "paint": paint(with), "path": path(shape) })
        }
        CanvasOp::Stroke {
            paint: with,
            cap,
            join,
            width,
            miter_limit,
            dash_offset,
            dashes,
            path: shape,
        } => json!({
            "op": "stroke", "paint": paint(with), "cap": CAPS[*cap as usize], "join": JOINS[*join as usize], "width": f64::from(*width),
            "miterLimit": f64::from(*miter_limit), "dashOffset": f64::from(*dash_offset), "dashes": numbers(dashes), "path": path(shape),
        }),
        CanvasOp::Text(text) => json!({
            "op": "text", "align": ALIGNS[text.align as usize], "baseline": BASELINES[text.baseline as usize], "stroke": text.stroke,
            "italic": text.italic, "maxWidth": text.max_width.map(f64::from), "color": colour(text.rgba), "x": f64::from(text.x),
            "y": f64::from(text.y), "size": f64::from(text.size), "weight": f64::from(text.weight), "lineWidth": f64::from(text.line_width),
            "family": text.family, "text": text.text,
        }),
        CanvasOp::Image(image) => json!({
            "op": "image", "image": image.image, "sampling": image.sampling, "alpha": f64::from(image.alpha), "x": f64::from(image.x),
            "y": f64::from(image.y), "size": image.size.map(|size| numbers(&size)), "source": image.source.map(|source| numbers(&source)),
        }),
        CanvasOp::Pixels {
            x,
            y,
            width,
            height,
            rgba,
        } => json!({
            "op": "pixels", "x": x, "y": y, "width": width, "height": height,
            "rgba": rgba.iter().map(|byte| format!("{byte:02x}")).collect::<String>(),
        }),
        CanvasOp::Clear(corners) => json!({ "op": "clear", "corners": numbers(corners) }),
        CanvasOp::Transform(matrix) => json!({ "op": "transform", "matrix": numbers(matrix) }),
        CanvasOp::Clip {
            rule: fill,
            path: shape,
        } => json!({ "op": "clip", "rule": rule(*fill), "path": path(shape) }),
        CanvasOp::Unclip(count) => json!({ "op": "unclip", "count": count }),
        CanvasOp::Composite(mode) => {
            json!({ "op": "composite", "mode": COMPOSITES[*mode as usize] })
        }
        CanvasOp::Shadow { rgba, blur, x, y } => {
            json!({ "op": "shadow", "color": colour(*rgba), "blur": f64::from(*blur), "x": f64::from(*x), "y": f64::from(*y) })
        }
        CanvasOp::Filter(filters) => {
            let filters: Vec<Value> = filters
                .iter()
                .map(|filter| {
                    let (name, amount) = match *filter {
                        CanvasFilter::DropShadow { x, y, sigma, rgba } => {
                            return json!({ "fn": "drop-shadow", "x": f64::from(x), "y": f64::from(y), "sigma": f64::from(sigma), "color": colour(rgba) });
                        }
                        CanvasFilter::Blur(amount) => ("blur", amount),
                        CanvasFilter::Brightness(amount) => ("brightness", amount),
                        CanvasFilter::Contrast(amount) => ("contrast", amount),
                        CanvasFilter::Grayscale(amount) => ("grayscale", amount),
                        CanvasFilter::HueRotate(amount) => ("hue-rotate", amount),
                        CanvasFilter::Invert(amount) => ("invert", amount),
                        CanvasFilter::Opacity(amount) => ("opacity", amount),
                        CanvasFilter::Saturate(amount) => ("saturate", amount),
                        CanvasFilter::Sepia(amount) => ("sepia", amount),
                    };
                    json!({ "fn": name, "amount": f64::from(amount) })
                })
                .collect();
            json!({ "op": "filter", "filters": filters })
        }
        CanvasOp::TextPaint(with) => json!({ "op": "textPaint", "paint": paint(with) }),
        CanvasOp::TextStyle(style) => json!({
            "op": "textStyle", "rtl": style.rtl, "kerning": style.kerning, "speed": style.speed, "caps": VARIANT_CAPS[style.caps as usize],
            "letterSpacing": f64::from(style.letter_spacing), "wordSpacing": f64::from(style.word_spacing), "stretch": f64::from(style.stretch),
        }),
        CanvasOp::Reveal(corners) => json!({ "op": "reveal", "box": numbers(corners) }),
    }
}

/// The drawing as its ops, with the images they name.
pub fn ops(drawing: &CanvasDrawing) -> Value {
    json!({
        "width": drawing.width,
        "height": drawing.height,
        "clears": drawing.clears,
        "opaque": drawing.opaque,
        "ops": drawing.ops.iter().map(op).collect::<Vec<_>>(),
        "images": serde_json::to_value(&drawing.images).expect("a canvas's images serialize"),
    })
}

/// `document` with each `<canvas>` node's drawing (`drawing` gives it by node id) as its ops.
pub fn with_drawings(document: &mut Value, drawing: &mut dyn FnMut(&str) -> Option<CanvasDrawing>) {
    fn visit(node: &mut Value, drawing: &mut dyn FnMut(&str) -> Option<CanvasDrawing>) {
        if node["kind"] == "canvas"
            && let Some(id) = node["id"].as_str()
            && let Some(drawn) = drawing(id)
        {
            node["canvas"] = ops(&drawn);
        }
        if let Some(children) = node.get_mut("children").and_then(Value::as_array_mut) {
            for child in children {
                visit(child, drawing);
            }
        }
    }
    if let Some(root) = document.get_mut("root") {
        visit(root, drawing);
    }
}
