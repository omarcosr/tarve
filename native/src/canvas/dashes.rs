//! Dashes as Chromium's canvas (Skia) cuts them: past `MAX_DASHES` it gives up dashing a path,
//! counting what a drawing cannot show of an axis-aligned line out first.
use super::*;
use vello::kurbo::{CubicBez, ParamCurveArclen, QuadBez};

/// Past this many dashes Skia gives up dashing a path (crbug.com/165432) and strokes it
/// undashed, a lone butt-capped line excepted: its dashing has made the stroke a fill by then, so
/// it shows nothing.
const MAX_DASHES: f32 = 1_000_000.0;

/// How a stroke with dashes draws.
pub(super) enum Dashing {
    /// As these dashes stroked undashed: those that can show on the bitmap.
    Dashes(BezPath),
    /// Undashed.
    Whole,
    /// Not at all.
    Nothing,
}

/// How `style` (which has dashes) strokes `path` (user space) through `ctm` onto a bitmap
/// `width`×`height` big.
pub(super) fn dashing(
    style: &Stroke,
    path: &BezPath,
    ctm: Affine,
    width: f64,
    height: f64,
) -> Dashing {
    let pattern = &style.dash_pattern;
    // Skia takes an even number of lengths: an odd list goes twice.
    let count = pattern.len() * (1 + pattern.len() % 2);
    let period = pattern
        .iter()
        .cycle()
        .take(count)
        .fold(0.0f32, |sum, &length| sum + length as f32);
    if !(period > 0.0 && period.is_finite()) {
        return Dashing::Whole;
    }
    let Some(inverse) = invert(ctm) else {
        return Dashing::Nothing;
    };
    // Skia's conservative clip bounds: the bitmap and a pixel around it, in user space.
    let bounds = inverse.transform_rect_bbox(Rect::new(-1.0, -1.0, width + 1.0, height + 1.0));
    let line = match path.elements() {
        [PathEl::MoveTo(a), PathEl::LineTo(b)] => Some((*a, *b)),
        _ => None,
    };
    let culled = line.and_then(|(a, b)| cull(a, b, style, bounds, period));
    let path = culled.as_ref().unwrap_or(path);
    if dash_count(path, count / 2, period) <= MAX_DASHES {
        return Dashing::Dashes(showing_dashes(style, path, bounds));
    }
    if line.is_some() && style.start_cap == Cap::Butt {
        Dashing::Nothing
    } else {
        Dashing::Whole
    }
}

/// The dashes `style` cuts `path` into, as stroking it would, but those whose stroke cannot reach
/// `bounds`: they would paint nothing, and leaving them out bounds the memory stroking takes by
/// what shows.
fn showing_dashes(style: &Stroke, path: &BezPath, bounds: Rect) -> BezPath {
    let reach = style.width / 2.0 * style.miter_limit.max(std::f64::consts::SQRT_2);
    let bounds = bounds.inflate(reach, reach);
    let mut dashes = BezPath::new();
    let mut start = 0;
    let mut extent: Option<Rect> = None;
    let reaches = |extent: Option<Rect>| {
        extent.is_some_and(|r| {
            r.x0 <= bounds.x1 && r.x1 >= bounds.x0 && r.y0 <= bounds.y1 && r.y1 >= bounds.y0
        })
    };
    for element in vello::kurbo::dash(path.iter(), style.dash_offset, &style.dash_pattern) {
        if let PathEl::MoveTo(_) = element {
            if !reaches(extent) {
                dashes.truncate(start);
            }
            start = dashes.elements().len();
            extent = None;
        }
        let (points, count) = match element {
            PathEl::MoveTo(p) | PathEl::LineTo(p) => ([p; 3], 1),
            PathEl::QuadTo(a, p) => ([a, p, p], 2),
            PathEl::CurveTo(a, b, p) => ([a, b, p], 3),
            PathEl::ClosePath => ([Point::ZERO; 3], 0),
        };
        for &p in &points[..count] {
            extent = Some(extent.map_or_else(|| Rect::from_points(p, p), |r| r.union_pt(p)));
        }
        dashes.push(element);
    }
    if !reaches(extent) {
        dashes.truncate(start);
    }
    dashes
}

/// How many dashes `pairs` dash-gap pairs `period` long cut `path` into, as Skia counts them:
/// in f32, subpath by subpath.
fn dash_count(path: &BezPath, pairs: usize, period: f32) -> f32 {
    let (mut count, mut length) = (0.0f32, 0.0f64);
    let (mut start, mut last) = (Point::ZERO, Point::ZERO);
    for element in path.elements() {
        last = match *element {
            PathEl::MoveTo(p) => {
                count += length as f32 * pairs as f32 / period;
                length = 0.0;
                start = p;
                p
            }
            PathEl::LineTo(p) => {
                length += last.distance(p);
                p
            }
            PathEl::QuadTo(a, p) => {
                length += QuadBez::new(last, a, p).arclen(1e-3);
                p
            }
            PathEl::CurveTo(a, b, p) => {
                length += CubicBez::new(last, a, b, p).arclen(1e-3);
                p
            }
            PathEl::ClosePath => {
                length += last.distance(start);
                start
            }
        };
    }
    count + length as f32 * pairs as f32 / period
}

/// The axis-aligned line from `a` to `b` cut to what of its stroke can show in `bounds`, its ends
/// moved by whole dash periods, as Skia's `cull_path` cuts it (in f32); `None` when Skia leaves it
/// whole.
fn cull(a: Point, b: Point, style: &Stroke, bounds: Rect, period: f32) -> Option<BezPath> {
    let (mut from, mut to) = ([a.x as f32, a.y as f32], [b.x as f32, b.y as f32]);
    let axis = match (from[0] != to[0], from[1] != to[1]) {
        (true, false) => 0,
        (false, true) => 1,
        _ => return None,
    };
    // As far out as Skia reckons the stroke reaches.
    let mut reach = style.width as f32 / 2.0;
    if reach == 0.0 {
        reach = 1.0;
    }
    if style.join == Join::Miter {
        reach *= style.miter_limit as f32;
    }
    let (low, high) = if axis == 0 {
        (bounds.x0 as f32 - reach, bounds.x1 as f32 + reach)
    } else {
        (bounds.y0 as f32 - reach, bounds.y1 as f32 + reach)
    };
    let swapped = to[axis] < from[axis];
    let (mut min, mut max) = if swapped {
        (to[axis], from[axis])
    } else {
        (from[axis], to[axis])
    };
    if max < low || min > high {
        return None;
    }
    if min < low {
        min = low - (low - min) % period;
    }
    if max > high {
        max = high + (max - high) % period;
    }
    (from[axis], to[axis]) = if swapped { (max, min) } else { (min, max) };
    let mut line = BezPath::new();
    line.move_to((f64::from(from[0]), f64::from(from[1])));
    line.line_to((f64::from(to[0]), f64::from(to[1])));
    Some(line)
}
