//! Paths for `<canvas>`'s 2D context (@tarve/core canvas-path.ts): HTML's CanvasPath methods,
//! which the context's current path and `Path2D` share, and the hit tests `is_point_in_path` and
//! `is_point_in_stroke` make on them. A path holds its points as a list does, as f32s (in f64s):
//! each went through the matrix of when it was added.
//! Differs from TSX: an arc is the whole circle only when its angles cover a turn in the direction it is drawn, as HTML and Chrome say, where canvas-path.ts also takes a turn the other way.
use super::super::Error;
use tarve_native::host::kurbo::{BezPath, PathEl, Point};

/// a, b, c, d, e, f.
pub(crate) type Matrix = [f64; 6];
pub(crate) const IDENTITY: Matrix = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// How far a quarter ellipse's Bézier control points sit towards its corner.
fn quarter() -> f64 {
    (4.0 / 3.0) * (std::f64::consts::PI / 8.0).tan()
}

/// `(x, y)` through `m`.
pub(crate) fn place([a, b, c, d, e, f]: &Matrix, x: f64, y: f64) -> (f64, f64) {
    (a * x + c * y + e, b * x + d * y + f)
}

/// A point as a list holds it: an f32 each way.
pub(crate) fn stored((x, y): (f64, f64)) -> Point {
    Point::new(f64::from(x as f32), f64::from(y as f32))
}

/// The matrix's inverse, `None` when it flattens the plane.
pub(crate) fn invert(&[a, b, c, d, e, f]: &Matrix) -> Option<Matrix> {
    let det = a * d - b * c;
    if det == 0.0 || !det.is_finite() {
        return None;
    }
    Some([
        d / det,
        -b / det,
        -c / det,
        a / det,
        (c * f - d * e) / det,
        (b * e - a * f) / det,
    ])
}

fn finite(values: &[f64]) -> bool {
    values.iter().all(|value| value.is_finite())
}

/// A `roundRect` corner radius: a circle's, or an ellipse's (`x` across, `y` down).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RoundRectRadius {
    Circle(f64),
    Ellipse { x: f64, y: f64 },
}

impl From<f64> for RoundRectRadius {
    fn from(radius: f64) -> Self {
        Self::Circle(radius)
    }
}

/// An ellipse's radius, `(x, y)`, as `DOMPointInit` gives it.
impl From<(f64, f64)> for RoundRectRadius {
    fn from((x, y): (f64, f64)) -> Self {
        Self::Ellipse { x, y }
    }
}

/// `round_rect`'s radii, 1 to 4 as CSS `border-radius` lists them: one radius (`8.0`, or an
/// ellipse's `(8.0, 4.0)`) or a list of them (`[8.0, 4.0]`, a slice).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoundRectRadii {
    radii: [RoundRectRadius; 4],
    /// How many were given, more than 4 included.
    count: usize,
}

impl RoundRectRadii {
    fn of<T: Into<RoundRectRadius> + Copy>(list: &[T]) -> Self {
        let mut radii = [RoundRectRadius::Circle(0.0); 4];
        for (slot, radius) in radii.iter_mut().zip(list) {
            *slot = (*radius).into();
        }
        Self {
            radii,
            count: list.len(),
        }
    }
}

impl From<RoundRectRadius> for RoundRectRadii {
    fn from(radius: RoundRectRadius) -> Self {
        Self::of(&[radius])
    }
}

impl From<f64> for RoundRectRadii {
    fn from(radius: f64) -> Self {
        Self::of(&[radius])
    }
}

impl From<(f64, f64)> for RoundRectRadii {
    fn from(radius: (f64, f64)) -> Self {
        Self::of(&[radius])
    }
}

impl<T: Into<RoundRectRadius> + Copy, const N: usize> From<[T; N]> for RoundRectRadii {
    fn from(radii: [T; N]) -> Self {
        Self::of(&radii)
    }
}

impl<T: Into<RoundRectRadius> + Copy, const N: usize> From<&[T; N]> for RoundRectRadii {
    fn from(radii: &[T; N]) -> Self {
        Self::of(radii)
    }
}

impl<T: Into<RoundRectRadius> + Copy> From<&[T]> for RoundRectRadii {
    fn from(radii: &[T]) -> Self {
        Self::of(radii)
    }
}

/// A 2D matrix as `DOMMatrix2DInit` gives it (`Path2D::add_path`, `CanvasPattern::set_transform`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Matrix2D {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub e: f64,
    pub f: f64,
}

impl Default for Matrix2D {
    fn default() -> Self {
        Self {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            e: 0.0,
            f: 0.0,
        }
    }
}

impl Matrix2D {
    pub(crate) fn coeffs(self) -> Matrix {
        [self.a, self.b, self.c, self.d, self.e, self.f]
    }
}

/// HTML's CanvasPath state: the path's verbs and points, where its subpath starts and is.
#[derive(Clone, Debug, Default)]
pub(crate) struct Builder {
    pub path: BezPath,
    start: (f64, f64),
    current: (f64, f64),
    has_current: bool,
    /// A moveTo not written yet.
    pending: bool,
}

impl Builder {
    /// `beginPath`.
    pub fn clear(&mut self) {
        self.path.truncate(0);
        self.has_current = false;
        self.pending = false;
    }

    pub fn move_to(&mut self, m: &Matrix, x: f64, y: f64) {
        if !finite(&[x, y]) {
            return;
        }
        let at = place(m, x, y);
        self.start = at;
        self.current = at;
        self.has_current = true;
        self.pending = true;
    }

    /// The subpath's moveTo when it is pending, before a verb.
    fn verb(&mut self) {
        if self.pending {
            self.path.move_to(stored(self.start));
            self.pending = false;
        }
    }

    pub fn line_to(&mut self, m: &Matrix, x: f64, y: f64) {
        if !finite(&[x, y]) {
            return;
        }
        if !self.has_current {
            return self.move_to(m, x, y);
        }
        let at = place(m, x, y);
        self.verb();
        self.path.line_to(stored(at));
        self.current = at;
    }

    pub fn close_path(&mut self) {
        if !self.has_current || self.pending {
            return;
        }
        self.verb();
        self.path.close_path();
        // A new subpath starts where this one did.
        self.current = self.start;
        self.pending = true;
    }

    pub fn quadratic_curve_to(&mut self, m: &Matrix, cx: f64, cy: f64, x: f64, y: f64) {
        if !finite(&[cx, cy, x, y]) {
            return;
        }
        if !self.has_current {
            self.move_to(m, cx, cy);
        }
        let (control, end) = (place(m, cx, cy), place(m, x, y));
        self.verb();
        self.path.quad_to(stored(control), stored(end));
        self.current = end;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn bezier_curve_to(
        &mut self,
        m: &Matrix,
        c1x: f64,
        c1y: f64,
        c2x: f64,
        c2y: f64,
        x: f64,
        y: f64,
    ) {
        if !finite(&[c1x, c1y, c2x, c2y, x, y]) {
            return;
        }
        if !self.has_current {
            self.move_to(m, c1x, c1y);
        }
        let (first, second, end) = (place(m, c1x, c1y), place(m, c2x, c2y), place(m, x, y));
        self.verb();
        self.path
            .curve_to(stored(first), stored(second), stored(end));
        self.current = end;
    }

    pub fn rect(&mut self, m: &Matrix, x: f64, y: f64, w: f64, h: f64) {
        if !finite(&[x, y, w, h]) {
            return;
        }
        self.move_to(m, x, y);
        self.line_to(m, x + w, y);
        self.line_to(m, x + w, y + h);
        self.line_to(m, x, y + h);
        self.close_path();
    }

    /// A rect with rounded corners: `radii` as CSS `border-radius` lists them, 1 to 4, scaled
    /// down where they would overlap. A negative width or height mirrors the rect, its radii with
    /// it, and the way it winds; the next subpath starts at its top left corner.
    #[allow(clippy::too_many_arguments)]
    pub fn round_rect(
        &mut self,
        m: &Matrix,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        radii: RoundRectRadii,
    ) -> Result<(), Error> {
        if !finite(&[x, y, w, h]) {
            return Ok(());
        }
        if radii.count == 0 || radii.count > 4 {
            return super::super::invalid(format!(
                "round_rect takes 1 to 4 radii, not {}",
                radii.count
            ));
        }
        let mut corners = Vec::with_capacity(4);
        for radius in &radii.radii[..radii.count] {
            let corner = match *radius {
                RoundRectRadius::Circle(r) => (r, r),
                RoundRectRadius::Ellipse { x, y } => (x, y),
            };
            if !finite(&[corner.0, corner.1]) {
                return Ok(());
            }
            if corner.0 < 0.0 || corner.1 < 0.0 {
                return super::super::invalid("round_rect radii must be non-negative");
            }
            corners.push(corner);
        }
        let first = corners[0];
        let second = corners.get(1).copied().unwrap_or(first);
        let third = corners.get(2).copied().unwrap_or(first);
        let fourth = corners.get(3).copied().unwrap_or(second);
        let [
            mut upper_left,
            mut upper_right,
            mut lower_right,
            mut lower_left,
        ] = if corners.len() == 2 {
            [first, second, first, second]
        } else {
            [first, second, third, fourth]
        };
        let (width, height) = (w.abs(), h.abs());
        // Corner curves must not overlap.
        let scale = (width / (upper_left.0 + upper_right.0))
            .min(height / (upper_right.1 + lower_right.1))
            .min(width / (lower_right.0 + lower_left.0))
            .min(height / (upper_left.1 + lower_left.1));
        if scale < 1.0 {
            let scaled = |(cx, cy): (f64, f64)| (cx * scale, cy * scale);
            [upper_left, upper_right, lower_right, lower_left] = [
                scaled(upper_left),
                scaled(upper_right),
                scaled(lower_right),
                scaled(lower_left),
            ];
        }
        let (sx, sy) = (
            if w < 0.0 { -1.0 } else { 1.0 },
            if h < 0.0 { -1.0 } else { 1.0 },
        );
        let (x1, y1) = (x + w, y + h);
        // Each corner: its point, where its arc starts and where it ends.
        let arcs = [
            [
                x1,
                y,
                x1 - sx * upper_right.0,
                y,
                x1,
                y + sy * upper_right.1,
            ],
            [
                x1,
                y1,
                x1,
                y1 - sy * lower_right.1,
                x1 - sx * lower_right.0,
                y1,
            ],
            [x, y1, x + sx * lower_left.0, y1, x, y1 - sy * lower_left.1],
            [x, y, x, y + sy * upper_left.1, x + sx * upper_left.0, y],
        ];
        let (mut at_x, mut at_y) = (x + sx * upper_left.0, y);
        self.move_to(m, at_x, at_y);
        let quarter = quarter();
        for [corner_x, corner_y, from_x, from_y, to_x, to_y] in arcs {
            if from_x != at_x || from_y != at_y {
                self.line_to(m, from_x, from_y);
            }
            if from_x == to_x && from_y == to_y {
                (at_x, at_y) = (to_x, to_y);
                continue;
            }
            if (from_x == corner_x && from_y == corner_y) || (to_x == corner_x && to_y == corner_y)
            {
                self.line_to(m, to_x, to_y);
            } else {
                // A quarter ellipse, as `ellipse` draws one.
                self.bezier_curve_to(
                    m,
                    from_x + quarter * (corner_x - from_x),
                    from_y + quarter * (corner_y - from_y),
                    to_x + quarter * (corner_x - to_x),
                    to_y + quarter * (corner_y - to_y),
                    to_x,
                    to_y,
                );
            }
            (at_x, at_y) = (to_x, to_y);
        }
        self.close_path();
        self.move_to(m, x.min(x1), y.min(y1));
        Ok(())
    }

    /// An arc as cubic Béziers in user space, so any transform maps it exactly.
    #[allow(clippy::too_many_arguments)]
    pub fn ellipse(
        &mut self,
        m: &Matrix,
        x: f64,
        y: f64,
        rx: f64,
        ry: f64,
        rotation: f64,
        start: f64,
        end: f64,
        ccw: bool,
    ) -> Result<(), Error> {
        if !finite(&[x, y, rx, ry, rotation, start, end]) {
            return Ok(());
        }
        if rx < 0.0 || ry < 0.0 {
            return super::super::invalid("ellipse radii must be non-negative");
        }
        let full = std::f64::consts::PI * 2.0;
        let mut sweep = end - start;
        if !ccw && sweep < 0.0 {
            sweep = (sweep % full) + full;
        }
        if ccw && sweep > 0.0 {
            sweep = (sweep % full) - full;
        }
        // The whole circumference only when the angles cover a turn in the drawn direction (HTML,
        // Chrome's `adjustEndAngle`): otherwise the sweep is what is left of it after whole turns.
        if (!ccw && end - start >= full) || (ccw && start - end >= full) {
            sweep = if ccw { -full } else { full };
        }
        let (cos_r, sin_r) = (rotation.cos(), rotation.sin());
        let first_x = x + start.cos() * rx * cos_r - start.sin() * ry * sin_r;
        let first_y = y + start.cos() * rx * sin_r + start.sin() * ry * cos_r;
        if !self.has_current {
            self.move_to(m, first_x, first_y);
        } else {
            let (px, py) = place(m, first_x, first_y);
            if (px - self.current.0).abs() > 1e-6 || (py - self.current.1).abs() > 1e-6 {
                self.line_to(m, first_x, first_y);
            }
        }
        let segments = ((sweep.abs() / (std::f64::consts::PI / 2.0) - 1e-9).ceil()).max(1.0);
        let step = sweep / segments;
        let k = (4.0 / 3.0) * (step / 4.0).tan();
        let (mut cos0, mut sin0) = (start.cos(), start.sin());
        for index in 0..segments as u32 {
            let t1 = start + step * f64::from(index + 1);
            let (cos1, sin1) = (t1.cos(), t1.sin());
            // Points and derivatives of the unrotated ellipse, then rotated about its centre.
            let (p0x, p0y, d0x, d0y) = (cos0 * rx, sin0 * ry, -sin0 * rx, cos0 * ry);
            let (p1x, p1y, d1x, d1y) = (cos1 * rx, sin1 * ry, -sin1 * rx, cos1 * ry);
            let (ax, ay, bx, by) = (p0x + k * d0x, p0y + k * d0y, p1x - k * d1x, p1y - k * d1y);
            self.bezier_curve_to(
                m,
                x + ax * cos_r - ay * sin_r,
                y + ax * sin_r + ay * cos_r,
                x + bx * cos_r - by * sin_r,
                y + bx * sin_r + by * cos_r,
                x + p1x * cos_r - p1y * sin_r,
                y + p1x * sin_r + p1y * cos_r,
            );
            (cos0, sin0) = (cos1, sin1);
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn arc(
        &mut self,
        m: &Matrix,
        x: f64,
        y: f64,
        r: f64,
        start: f64,
        end: f64,
        ccw: bool,
    ) -> Result<(), Error> {
        self.ellipse(m, x, y, r, r, 0.0, start, end, ccw)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn arc_to(
        &mut self,
        m: &Matrix,
        x1: f64,
        y1: f64,
        x2: f64,
        y2: f64,
        r: f64,
    ) -> Result<(), Error> {
        if !finite(&[x1, y1, x2, y2, r]) {
            return Ok(());
        }
        if r < 0.0 {
            return super::super::invalid("arc_to radius must be non-negative");
        }
        if !self.has_current {
            self.move_to(m, x1, y1);
        }
        let [a, b, c, d, e, f] = *m;
        let det = a * d - b * c;
        let (cx, cy) = self.current;
        let x0 = (d * (cx - e) - c * (cy - f)) / det;
        let y0 = (-b * (cx - e) + a * (cy - f)) / det;
        let l1 = (x0 - x1).hypot(y0 - y1);
        let l2 = (x2 - x1).hypot(y2 - y1);
        if r == 0.0 || l1 == 0.0 || l2 == 0.0 {
            self.line_to(m, x1, y1);
            return Ok(());
        }
        let u1 = ((x0 - x1) / l1, (y0 - y1) / l1);
        let u2 = ((x2 - x1) / l2, (y2 - y1) / l2);
        let cross = u1.0 * u2.1 - u1.1 * u2.0;
        if cross.abs() < 1e-9 {
            self.line_to(m, x1, y1);
            return Ok(());
        }
        let angle = (u1.0 * u2.0 + u1.1 * u2.1).clamp(-1.0, 1.0).acos();
        let tangent = r / (angle / 2.0).tan();
        let t1 = (x1 + u1.0 * tangent, y1 + u1.1 * tangent);
        let bisector = (u1.0 + u2.0, u1.1 + u2.1);
        let length = bisector.0.hypot(bisector.1);
        let distance = r / (angle / 2.0).sin();
        let center = (
            x1 + bisector.0 / length * distance,
            y1 + bisector.1 / length * distance,
        );
        let t2 = (x1 + u2.0 * tangent, y1 + u2.1 * tangent);
        let start = (t1.1 - center.1).atan2(t1.0 - center.0);
        let end = (t2.1 - center.1).atan2(t2.0 - center.0);
        // The corner arc is always the short way round.
        let mut sweep = end - start;
        while sweep > std::f64::consts::PI {
            sweep -= 2.0 * std::f64::consts::PI;
        }
        while sweep < -std::f64::consts::PI {
            sweep += 2.0 * std::f64::consts::PI;
        }
        self.line_to(m, t1.0, t1.1);
        self.arc(m, center.0, center.1, r, start, start + sweep, sweep < 0.0)
    }

    /// `other`'s subpaths through `m` (`Path2D::add_path`); a new subpath starts at its last point.
    fn add(&mut self, other: &Builder, m: &Matrix) {
        if !other.has_current || !finite(m) {
            return;
        }
        append_placed(&other.path, m, &mut self.path);
        let at = place(m, other.current.0, other.current.1);
        self.start = at;
        self.current = at;
        self.has_current = true;
        self.pending = true;
    }
}

/// `path`'s elements appended to `out`, each point through `m`.
pub(crate) fn append_placed(path: &BezPath, m: &Matrix, out: &mut BezPath) {
    let placed = |point: &Point| stored(place(m, point.x, point.y));
    for element in path.elements() {
        out.push(match element {
            PathEl::MoveTo(a) => PathEl::MoveTo(placed(a)),
            PathEl::LineTo(a) => PathEl::LineTo(placed(a)),
            PathEl::QuadTo(a, b) => PathEl::QuadTo(placed(a), placed(b)),
            PathEl::CurveTo(a, b, c) => PathEl::CurveTo(placed(a), placed(b), placed(c)),
            PathEl::ClosePath => PathEl::ClosePath,
        });
    }
}

/// The path methods the context and `Path2D` share: each runs on a `Builder` through a matrix
/// that `self.$with` hands it.
macro_rules! path_methods {
    ($with:ident) => {
        pub fn move_to(&self, x: f64, y: f64) {
            self.$with(|builder: &mut Builder, m: &Matrix| builder.move_to(m, x, y))
        }

        pub fn line_to(&self, x: f64, y: f64) {
            self.$with(|builder: &mut Builder, m: &Matrix| builder.line_to(m, x, y))
        }

        pub fn close_path(&self) {
            self.$with(|builder: &mut Builder, _: &Matrix| builder.close_path())
        }

        pub fn quadratic_curve_to(&self, cx: f64, cy: f64, x: f64, y: f64) {
            self.$with(|builder: &mut Builder, m: &Matrix| {
                builder.quadratic_curve_to(m, cx, cy, x, y)
            })
        }

        pub fn bezier_curve_to(&self, c1x: f64, c1y: f64, c2x: f64, c2y: f64, x: f64, y: f64) {
            self.$with(|builder: &mut Builder, m: &Matrix| {
                builder.bezier_curve_to(m, c1x, c1y, c2x, c2y, x, y)
            })
        }

        pub fn rect(&self, x: f64, y: f64, width: f64, height: f64) {
            self.$with(|builder: &mut Builder, m: &Matrix| builder.rect(m, x, y, width, height))
        }

        /// A rect with rounded corners: 1 to 4 radii, as CSS `border-radius` lists them (`8.0`,
        /// `(8.0, 4.0)` an ellipse's, `[8.0, 4.0]`, a slice).
        pub fn round_rect(
            &self,
            x: f64,
            y: f64,
            width: f64,
            height: f64,
            radii: impl Into<RoundRectRadii>,
        ) -> Result<(), Error> {
            let radii = radii.into();
            self.$with(|builder: &mut Builder, m: &Matrix| {
                builder.round_rect(m, x, y, width, height, radii)
            })
        }

        #[allow(clippy::too_many_arguments)]
        pub fn ellipse(
            &self,
            x: f64,
            y: f64,
            radius_x: f64,
            radius_y: f64,
            rotation: f64,
            start: f64,
            end: f64,
            counterclockwise: bool,
        ) -> Result<(), Error> {
            self.$with(|builder: &mut Builder, m: &Matrix| {
                builder.ellipse(
                    m,
                    x,
                    y,
                    radius_x,
                    radius_y,
                    rotation,
                    start,
                    end,
                    counterclockwise,
                )
            })
        }

        pub fn arc(
            &self,
            x: f64,
            y: f64,
            radius: f64,
            start: f64,
            end: f64,
            counterclockwise: bool,
        ) -> Result<(), Error> {
            self.$with(|builder: &mut Builder, m: &Matrix| {
                builder.arc(m, x, y, radius, start, end, counterclockwise)
            })
        }

        pub fn arc_to(&self, x1: f64, y1: f64, x2: f64, y2: f64, radius: f64) -> Result<(), Error> {
            self.$with(|builder: &mut Builder, m: &Matrix| {
                builder.arc_to(m, x1, y1, x2, y2, radius)
            })
        }
    };
}
pub(crate) use path_methods;

/// HTML's `Path2D`: a path apart from any context, in its own space. `fill`, `stroke`, `clip`
/// and the hit tests take it through their context's transform.
#[derive(Clone, Debug, Default)]
pub struct Path2D {
    builder: std::cell::RefCell<Builder>,
}

impl Path2D {
    pub fn new() -> Self {
        Self::default()
    }

    /// What SVG path data (a `d` attribute) draws, up to its first error.
    pub fn from_svg(data: &str) -> Self {
        let path = Self::new();
        draw_svg_path(&mut path.builder.borrow_mut(), data);
        path
    }

    /// Adds `path`'s subpaths through `transform` (the identity by default); a new subpath
    /// starts at its last point.
    pub fn add_path(&self, path: &Path2D, transform: Option<Matrix2D>) {
        let matrix = transform.unwrap_or_default().coeffs();
        let other = path.builder.borrow().clone();
        self.builder.borrow_mut().add(&other, &matrix);
    }

    fn with<T>(&self, work: impl FnOnce(&mut Builder, &Matrix) -> T) -> T {
        work(&mut self.builder.borrow_mut(), &IDENTITY)
    }

    path_methods!(with);

    /// Its path, in its own space.
    pub(crate) fn path(&self) -> std::cell::Ref<'_, BezPath> {
        std::cell::Ref::map(self.builder.borrow(), |builder| &builder.path)
    }
}

/// SVG path data drawn on `builder` up to its first error, as SVG renders a path that has one.
fn draw_svg_path(builder: &mut Builder, data: &str) {
    let bytes = data.as_bytes();
    let mut at = 0;
    let space = |at: &mut usize| {
        while *at < bytes.len() && b" \t\n\r\x0c".contains(&bytes[*at]) {
            *at += 1;
        }
    };
    let separator = |at: &mut usize| {
        space(at);
        if bytes.get(*at) == Some(&b',') {
            *at += 1;
            space(at);
        }
    };
    let number = |at: &mut usize| -> Option<f64> {
        let begin = *at;
        let mut end = begin;
        if matches!(bytes.get(end), Some(b'+' | b'-')) {
            end += 1;
        }
        let digits = |end: &mut usize| {
            let from = *end;
            while bytes.get(*end).is_some_and(u8::is_ascii_digit) {
                *end += 1;
            }
            *end > from
        };
        let whole = digits(&mut end);
        let fraction = if bytes.get(end) == Some(&b'.')
            && bytes.get(end + 1).is_some_and(u8::is_ascii_digit)
        {
            end += 1;
            digits(&mut end)
        } else {
            false
        };
        if !whole && !fraction {
            return None;
        }
        if matches!(bytes.get(end), Some(b'e' | b'E')) {
            let mut exponent = end + 1;
            if matches!(bytes.get(exponent), Some(b'+' | b'-')) {
                exponent += 1;
            }
            if bytes.get(exponent).is_some_and(u8::is_ascii_digit) {
                end = exponent;
                digits(&mut end);
            }
        }
        let value = data[begin..end].parse::<f64>().ok()?;
        *at = end;
        separator(at);
        Some(value)
    };
    let flag = |at: &mut usize| -> Option<bool> {
        let value = match bytes.get(*at) {
            Some(b'0') => false,
            Some(b'1') => true,
            _ => return None,
        };
        *at += 1;
        separator(at);
        Some(value)
    };
    let numbers = |at: &mut usize, count: usize| -> Option<Vec<f64>> {
        (0..count).map(|_| number(at)).collect()
    };
    // The current point, where its subpath started, and the last control point (for S and T).
    let (mut x, mut y, mut start_x, mut start_y, mut control_x, mut control_y) =
        (0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    let (mut command, mut previous) = (0u8, 0u8);
    let m = &IDENTITY;
    space(&mut at);
    while at < bytes.len() {
        let next = bytes[at];
        if b"MmZzLlHhVvCcSsQqTtAa".contains(&next) {
            command = next;
            at += 1;
            space(&mut at);
        } else if command == 0
            || command == b'Z'
            || command == b'z'
            || !(next.is_ascii_digit() || b"+-.".contains(&next))
        {
            return;
        } else if command == b'M' {
            command = b'L';
        } else if command == b'm' {
            command = b'l';
        }
        let upper = command.to_ascii_uppercase();
        if previous == 0 && upper != b'M' {
            return;
        }
        let relative = command != upper;
        let (ox, oy) = if relative { (x, y) } else { (0.0, 0.0) };
        match upper {
            b'M' => {
                let Some(values) = numbers(&mut at, 2) else {
                    return;
                };
                (x, y) = (ox + values[0], oy + values[1]);
                (start_x, start_y) = (x, y);
                builder.move_to(m, x, y);
            }
            b'Z' => {
                builder.close_path();
                (x, y) = (start_x, start_y);
            }
            b'L' | b'H' | b'V' => {
                let Some(values) = numbers(&mut at, if upper == b'L' { 2 } else { 1 }) else {
                    return;
                };
                match upper {
                    b'L' => (x, y) = (ox + values[0], oy + values[1]),
                    b'H' => x = ox + values[0],
                    _ => y = oy + values[0],
                }
                builder.line_to(m, x, y);
            }
            b'C' | b'S' => {
                let Some(values) = numbers(&mut at, if upper == b'C' { 6 } else { 4 }) else {
                    return;
                };
                let (c1x, c1y) = if upper == b'C' {
                    (ox + values[0], oy + values[1])
                } else if previous == b'C' || previous == b'S' {
                    (2.0 * x - control_x, 2.0 * y - control_y)
                } else {
                    (x, y)
                };
                let rest = if upper == b'C' {
                    &values[2..]
                } else {
                    &values[..]
                };
                (control_x, control_y) = (ox + rest[0], oy + rest[1]);
                let (end_x, end_y) = (ox + rest[2], oy + rest[3]);
                builder.bezier_curve_to(m, c1x, c1y, control_x, control_y, end_x, end_y);
                (x, y) = (end_x, end_y);
            }
            b'Q' | b'T' => {
                let Some(values) = numbers(&mut at, if upper == b'Q' { 4 } else { 2 }) else {
                    return;
                };
                if upper == b'Q' {
                    (control_x, control_y) = (ox + values[0], oy + values[1]);
                } else if previous == b'Q' || previous == b'T' {
                    (control_x, control_y) = (2.0 * x - control_x, 2.0 * y - control_y);
                } else {
                    (control_x, control_y) = (x, y);
                }
                let rest = if upper == b'Q' {
                    &values[2..]
                } else {
                    &values[..]
                };
                let (end_x, end_y) = (ox + rest[0], oy + rest[1]);
                builder.quadratic_curve_to(m, control_x, control_y, end_x, end_y);
                (x, y) = (end_x, end_y);
            }
            _ => {
                let Some(radii) = numbers(&mut at, 3) else {
                    return;
                };
                let Some(large) = flag(&mut at) else { return };
                let Some(sweep) = flag(&mut at) else { return };
                let Some(end) = numbers(&mut at, 2) else {
                    return;
                };
                let (end_x, end_y) = (ox + end[0], oy + end[1]);
                svg_arc(
                    builder,
                    (x, y),
                    (radii[0], radii[1], radii[2]),
                    large,
                    sweep,
                    (end_x, end_y),
                );
                (x, y) = (end_x, end_y);
            }
        }
        previous = upper;
    }
}

/// An SVG arc from `(x1, y1)` to `(x2, y2)`, through its centre (SVG's arc implementation notes).
fn svg_arc(
    builder: &mut Builder,
    (x1, y1): (f64, f64),
    (rx, ry, degrees): (f64, f64, f64),
    large: bool,
    sweep: bool,
    (x2, y2): (f64, f64),
) {
    if x1 == x2 && y1 == y2 {
        return;
    }
    let (mut rx, mut ry) = (rx.abs(), ry.abs());
    if rx == 0.0 || ry == 0.0 {
        return builder.line_to(&IDENTITY, x2, y2);
    }
    let angle = degrees * std::f64::consts::PI / 180.0;
    let (cos, sin) = (angle.cos(), angle.sin());
    let (dx, dy) = ((x1 - x2) / 2.0, (y1 - y2) / 2.0);
    let (x1p, y1p) = (cos * dx + sin * dy, -sin * dx + cos * dy);
    // Radii too small to reach the end grow until they just do.
    let reach = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry);
    if reach > 1.0 {
        rx *= reach.sqrt();
        ry *= reach.sqrt();
    }
    let (rx2, ry2) = (rx * rx, ry * ry);
    let across = rx2 * y1p * y1p + ry2 * x1p * x1p;
    let coef =
        (if large == sweep { -1.0 } else { 1.0 }) * ((rx2 * ry2 - across) / across).max(0.0).sqrt();
    let (cxp, cyp) = (coef * rx * y1p / ry, -coef * ry * x1p / rx);
    let (cx, cy) = (
        cos * cxp - sin * cyp + (x1 + x2) / 2.0,
        sin * cxp + cos * cyp + (y1 + y2) / 2.0,
    );
    let start = ((y1p - cyp) / ry).atan2((x1p - cxp) / rx);
    let mut turn = ((-y1p - cyp) / ry).atan2((-x1p - cxp) / rx) - start;
    if !sweep && turn > 0.0 {
        turn -= 2.0 * std::f64::consts::PI;
    } else if sweep && turn < 0.0 {
        turn += 2.0 * std::f64::consts::PI;
    }
    let _ = builder.ellipse(
        &IDENTITY,
        cx,
        cy,
        rx,
        ry,
        angle,
        start,
        start + turn,
        !sweep,
    );
}

/// A segment's points from where it starts (x, y pairs): a line, a quadratic or a cubic.
type Segment = Vec<f64>;

/// A subpath's segments and whether it closes.
struct Subpath {
    segments: Vec<Segment>,
    closed: bool,
}

/// The subpaths of `path`, each point through `m`.
fn subpaths(path: &BezPath, m: &Matrix) -> Vec<Subpath> {
    let mut out: Vec<Subpath> = Vec::new();
    let mut current: Option<usize> = None;
    let (mut x, mut y) = (0.0, 0.0);
    for element in path.elements() {
        let points: &[Point] = match element {
            PathEl::ClosePath => {
                if let Some(index) = current.take() {
                    out[index].closed = true;
                }
                continue;
            }
            PathEl::MoveTo(a) | PathEl::LineTo(a) => &[*a],
            PathEl::QuadTo(a, b) => &[*a, *b],
            PathEl::CurveTo(a, b, c) => &[*a, *b, *c],
        };
        let mut segment = vec![x, y];
        for point in points {
            let (px, py) = place(m, point.x, point.y);
            segment.extend([px, py]);
        }
        (x, y) = (segment[segment.len() - 2], segment[segment.len() - 1]);
        if matches!(element, PathEl::MoveTo(_)) {
            out.push(Subpath {
                segments: Vec::new(),
                closed: false,
            });
            current = Some(out.len() - 1);
        } else if let Some(index) = current {
            out[index].segments.push(segment);
        }
    }
    out.retain(|subpath| !subpath.segments.is_empty());
    out
}

/// A Bézier's x (`axis` 0) or y (1) at `t`: a line, quadratic or cubic by its point count.
fn bezier(p: &[f64], axis: usize, t: f64) -> f64 {
    let u = 1.0 - t;
    match p.len() {
        4 => u * p[axis] + t * p[2 + axis],
        6 => u * u * p[axis] + 2.0 * u * t * p[2 + axis] + t * t * p[4 + axis],
        _ => {
            u * u * u * p[axis]
                + 3.0 * u * u * t * p[2 + axis]
                + 3.0 * u * t * t * p[4 + axis]
                + t * t * t * p[6 + axis]
        }
    }
}

/// The roots of a t² + b t + c in (0, 1), in order.
fn unit_roots(a: f64, b: f64, c: f64) -> Vec<f64> {
    let mut roots = if a == 0.0 {
        if b == 0.0 { Vec::new() } else { vec![-c / b] }
    } else {
        let disc = b * b - 4.0 * a * c;
        if disc < 0.0 {
            return Vec::new();
        }
        let q = -0.5 * (b + (if b < 0.0 { -1.0 } else { 1.0 }) * disc.sqrt());
        if q == 0.0 {
            Vec::new()
        } else {
            vec![q / a, c / q]
        }
    };
    roots.retain(|t| *t > 0.0 && *t < 1.0);
    roots.sort_by(f64::total_cmp);
    roots
}

/// Where a curve's y turns back.
fn y_turns(p: &[f64]) -> Vec<f64> {
    if p.len() == 6 {
        let bend = p[1] - 2.0 * p[3] + p[5];
        if bend == 0.0 {
            return Vec::new();
        }
        let t = (p[1] - p[3]) / bend;
        return if t > 0.0 && t < 1.0 {
            vec![t]
        } else {
            Vec::new()
        };
    }
    let (y0, y1, y2, y3) = (p[1], p[3], p[5], p[7]);
    unit_roots(
        -y0 + 3.0 * y1 - 3.0 * y2 + y3,
        2.0 * (y0 - 2.0 * y1 + y2),
        y1 - y0,
    )
}

#[derive(Default)]
struct Hit {
    winding: i64,
    on: bool,
}

/// Adds how the segment `p` winds around the point (crossing the ray from it towards +x), or
/// notes the point on it.
fn wind(hit: &mut Hit, p: &[f64], px: f64, py: f64) {
    let last = p.len() - 2;
    if (p[0] == px && p[1] == py) || (p[last] == px && p[last + 1] == py) {
        hit.on = true;
        return;
    }
    let mut ends = vec![0.0];
    if p.len() > 4 {
        ends.extend(y_turns(p));
    }
    ends.push(1.0);
    for pair in ends.windows(2) {
        let (from, to) = (pair[0], pair[1]);
        let y0 = if from == 0.0 {
            p[1]
        } else {
            bezier(p, 1, from)
        };
        let y1 = if to == 1.0 {
            p[last + 1]
        } else {
            bezier(p, 1, to)
        };
        if y0 == y1 {
            if p.len() == 4 && py == y0 && (px - p[0]) * (px - p[2]) <= 0.0 {
                hit.on = true;
            }
            continue;
        }
        // Half open, so that a crossing where two segments meet counts once.
        let crosses = if y0 < y1 {
            y0 <= py && py < y1
        } else {
            y1 <= py && py < y0
        };
        if !crosses {
            continue;
        }
        let x = if p.len() == 4 {
            p[0] + (py - p[1]) * (p[2] - p[0]) / (p[3] - p[1])
        } else {
            let (mut low, mut high) = (from, to);
            let mut step = 0;
            while step < 60 && low < high {
                let mid = (low + high) / 2.0;
                if (bezier(p, 1, mid) < py) == (y0 < y1) {
                    low = mid;
                } else {
                    high = mid;
                }
                step += 1;
            }
            bezier(p, 0, (low + high) / 2.0)
        };
        if x == px {
            hit.on = true;
        } else if x > px {
            hit.winding += if y0 < y1 { 1 } else { -1 };
        }
    }
}

/// `is_point_in_path`: whether the area `path` (through `m`) encloses holds the point under the
/// rule (`even_odd`), each open subpath closed for it; a point on the path is in it.
pub(crate) fn fill_contains(
    path: &BezPath,
    m: Option<&Matrix>,
    px: f64,
    py: f64,
    even_odd: bool,
) -> bool {
    let mut hit = Hit::default();
    for Subpath { segments, .. } in subpaths(path, m.unwrap_or(&IDENTITY)) {
        for segment in &segments {
            wind(&mut hit, segment, px, py);
        }
        let (first, last) = (&segments[0], &segments[segments.len() - 1]);
        wind(
            &mut hit,
            &[
                last[last.len() - 2],
                last[last.len() - 1],
                first[0],
                first[1],
            ],
            px,
            py,
        );
    }
    hit.on
        || if even_odd {
            hit.winding % 2 != 0
        } else {
            hit.winding != 0
        }
}

/// What strokes a path: the line style, in the space the path is stroked in.
pub(crate) struct Pen<'a> {
    pub width: f64,
    pub cap: super::LineCap,
    pub join: super::LineJoin,
    pub miter_limit: f64,
    pub dash: &'a [f64],
    pub dash_offset: f64,
}

/// A subpath flattened: its points, whether each is one of the path's (a point inside a curve
/// joins round), and for a dash of no length, the way the path went there. An open one keeps a
/// curve's own way at its ends (`leaving`, `arriving`), which its caps face.
#[derive(Clone, Default)]
struct Polyline {
    xs: Vec<f64>,
    ys: Vec<f64>,
    corner: Vec<bool>,
    closed: bool,
    direction: Option<(f64, f64)>,
    leaving: Option<(f64, f64)>,
    arriving: Option<(f64, f64)>,
}

/// The way the segment `p` leaves its start (`end` false) or reaches its end.
fn tangent(p: &[f64], end: bool) -> Option<(f64, f64)> {
    let last = p.len() - 2;
    let mut at = 2;
    while at <= last {
        let (dx, dy) = if end {
            (p[last] - p[last - at], p[last + 1] - p[last - at + 1])
        } else {
            (p[at] - p[0], p[at + 1] - p[1])
        };
        let length = dx.hypot(dy);
        if length > 0.0 {
            return Some((dx / length, dy / length));
        }
        at += 2;
    }
    None
}

/// The most steps a curve flattens into.
const MAX_STEPS: f64 = 4096.0;

fn add_point(line: &mut Polyline, x: f64, y: f64, corner: bool) {
    if let (Some(&last_x), Some(&last_y)) = (line.xs.last(), line.ys.last())
        && last_x == x
        && last_y == y
    {
        if let Some(last) = line.corner.last_mut() {
            *last |= corner;
        }
        return;
    }
    line.xs.push(x);
    line.ys.push(y);
    line.corner.push(corner);
}

/// The subpaths of `path` (through `m`) as polylines within `tolerance` of their curves.
fn polylines(path: &BezPath, m: &Matrix, tolerance: f64) -> Vec<Polyline> {
    subpaths(path, m)
        .into_iter()
        .map(|Subpath { segments, closed }| {
            let mut line = Polyline {
                closed,
                ..Polyline::default()
            };
            add_point(&mut line, segments[0][0], segments[0][1], true);
            for p in &segments {
                if p.len() > 4 {
                    // Wang's formula: steps after which each chord is within `tolerance` of the curve.
                    let mut bend: f64 = 0.0;
                    let mut at = 0;
                    while at + 4 < p.len() {
                        bend = bend.max(
                            (p[at] - 2.0 * p[at + 2] + p[at + 4])
                                .hypot(p[at + 1] - 2.0 * p[at + 3] + p[at + 5]),
                        );
                        at += 2;
                    }
                    let factor = if p.len() == 6 { 0.25 } else { 0.75 };
                    let steps =
                        ((factor * bend / tolerance).sqrt().ceil()).clamp(1.0, MAX_STEPS) as u32;
                    for step in 1..steps {
                        let t = f64::from(step) / f64::from(steps);
                        add_point(&mut line, bezier(p, 0, t), bezier(p, 1, t), false);
                    }
                }
                add_point(&mut line, p[p.len() - 2], p[p.len() - 1], true);
            }
            let last = line.xs.len() - 1;
            if closed && last > 0 && line.xs[last] == line.xs[0] && line.ys[last] == line.ys[0] {
                line.xs.pop();
                line.ys.pop();
                line.corner.pop();
            }
            if !closed {
                line.leaving = tangent(&segments[0], false);
                line.arriving = tangent(&segments[segments.len() - 1], true);
            }
            line
        })
        .collect()
}

/// The box (x0, y0, x1, y1) around `path`'s segments, curves within `tolerance`.
pub(crate) fn path_bounds(path: &BezPath, tolerance: f64) -> Option<[f64; 4]> {
    let (mut x0, mut y0, mut x1, mut y1) = (
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    );
    for line in polylines(path, &IDENTITY, tolerance) {
        for (x, y) in line.xs.iter().zip(&line.ys) {
            x0 = x0.min(*x);
            x1 = x1.max(*x);
            y0 = y0.min(*y);
            y1 = y1.max(*y);
        }
    }
    (x0 <= x1).then_some([x0, y0, x1, y1])
}

/// Past this many dashes Skia gives up dashing a path and strokes it undashed.
const MAX_DASHES: f32 = 1_000_000.0;

/// How many dashes `dash` cuts subpaths `lengths` long into, as Skia counts them (in f32).
fn dash_count(lengths: &[f64], dash: &[f64]) -> f32 {
    let period = dash.iter().fold(0.0f32, |sum, length| sum + *length as f32);
    let pairs = (dash.len() >> 1) as f32;
    lengths.iter().fold(0.0f32, |count, length| {
        count + (*length as f32 * pairs) / period
    })
}

/// Whether `path` is one line alone: a moveTo then a lineTo.
fn is_line(path: &BezPath) -> bool {
    matches!(path.elements(), [PathEl::MoveTo(_), PathEl::LineTo(_)])
}

/// Whether a dash of `lines` (`dash` lengths from `offset` along each) passes `test`.
fn some_dash(
    lines: &[Polyline],
    dash: &[f64],
    offset: f64,
    test: &dyn Fn(&Polyline) -> bool,
) -> bool {
    let period: f64 = dash.iter().sum();
    let mut piece = Polyline::default();
    let begin = |piece: &mut Polyline,
                 x: f64,
                 y: f64,
                 corner: bool,
                 direction: Option<(f64, f64)>,
                 leaving: Option<(f64, f64)>| {
        piece.xs.clear();
        piece.ys.clear();
        piece.corner.clear();
        piece.xs.push(x);
        piece.ys.push(y);
        piece.corner.push(corner);
        piece.direction = direction;
        piece.leaving = leaving;
        piece.arriving = None;
    };
    for line in lines {
        let count = line.xs.len();
        let segments = if line.closed {
            count
        } else {
            count.saturating_sub(1)
        };
        if segments < 1 {
            continue;
        }
        let mut phase = ((offset % period) + period) % period;
        let mut index = 0;
        while phase >= dash[index] {
            phase -= dash[index];
            index = (index + 1) % dash.len();
        }
        let mut left = dash[index] - phase;
        let mut on = index % 2 == 0;
        let starts_on = on;
        // A closed subpath's last dash runs on into its first: the first waits for it.
        let mut first: Option<Polyline> = None;
        if on {
            begin(&mut piece, line.xs[0], line.ys[0], true, None, line.leaving);
        }
        for from in 0..segments {
            let to = (from + 1) % count;
            let (ax, ay, bx, by) = (line.xs[from], line.ys[from], line.xs[to], line.ys[to]);
            let length = (bx - ax).hypot(by - ay);
            let mut done = 0.0;
            while length - done > left {
                done += left;
                let (x, y) = (
                    ax + (bx - ax) * done / length,
                    ay + (by - ay) * done / length,
                );
                if on {
                    add_point(&mut piece, x, y, false);
                    if line.closed && starts_on && first.is_none() {
                        first = Some(Polyline {
                            closed: false,
                            direction: None,
                            arriving: None,
                            ..piece.clone()
                        });
                    } else if test(&piece) {
                        return true;
                    }
                } else {
                    begin(
                        &mut piece,
                        x,
                        y,
                        false,
                        Some(((bx - ax) / length, (by - ay) / length)),
                        None,
                    );
                }
                index = (index + 1) % dash.len();
                left = dash[index];
                on = !on;
            }
            left -= length - done;
            if on {
                add_point(&mut piece, bx, by, line.corner[to]);
            }
        }
        if on && line.closed && starts_on {
            let Some(first) = &first else {
                if test(line) {
                    return true;
                }
                continue;
            };
            for at in 1..first.xs.len() {
                add_point(&mut piece, first.xs[at], first.ys[at], first.corner[at]);
            }
        } else if let Some(first) = &first
            && test(first)
        {
            return true;
        }
        if on {
            piece.arriving = line.arriving;
            if test(&piece) {
                return true;
            }
        }
    }
    false
}

/// Whether the convex polygon (x, y pairs) holds the point, its edges included.
fn convex_holds(polygon: &[f64], px: f64, py: f64) -> bool {
    let mut sign = 0.0;
    let count = polygon.len();
    let mut at = 0;
    while at < count {
        let (ax, ay, bx, by) = (
            polygon[at],
            polygon[at + 1],
            polygon[(at + 2) % count],
            polygon[(at + 3) % count],
        );
        let side = js_sign((bx - ax) * (py - ay) - (by - ay) * (px - ax));
        at += 2;
        if side == 0.0 {
            continue;
        }
        if sign == 0.0 {
            sign = side;
        } else if side != sign {
            return false;
        }
    }
    true
}

/// `Math.sign`: -1, 0 or 1 (NaN stays NaN).
fn js_sign(value: f64) -> f64 {
    if value > 0.0 {
        1.0
    } else if value < 0.0 {
        -1.0
    } else {
        value
    }
}

/// Whether the line from A to B, `half` either side, holds the point (butt ends).
fn segment_holds(ax: f64, ay: f64, bx: f64, by: f64, px: f64, py: f64, half: f64) -> bool {
    let (dx, dy) = (bx - ax, by - ay);
    let length2 = dx * dx + dy * dy;
    let t = ((px - ax) * dx + (py - ay) * dy) / length2;
    (0.0..=1.0).contains(&t) && (dx * (py - ay) - dy * (px - ax)).abs() <= half * length2.sqrt()
}

/// Whether the join at V of the lines from H and to J holds the point.
#[allow(clippy::too_many_arguments)]
fn join_holds(
    h: (f64, f64),
    v: (f64, f64),
    j: (f64, f64),
    px: f64,
    py: f64,
    half: f64,
    join: super::LineJoin,
    miter_limit: f64,
) -> bool {
    let ((hx, hy), (vx, vy), (jx, jy)) = (h, v, j);
    if join == super::LineJoin::Round {
        return (px - vx).hypot(py - vy) <= half;
    }
    let (in_length, out_length) = ((vx - hx).hypot(vy - hy), (jx - vx).hypot(jy - vy));
    let (ux, uy, wx, wy) = (
        (vx - hx) / in_length,
        (vy - hy) / in_length,
        (jx - vx) / out_length,
        (jy - vy) / out_length,
    );
    let (cross, dot) = (ux * wy - uy * wx, ux * wx + uy * wy);
    if cross == 0.0 {
        return false;
    }
    // The corners of the two lines' ends on the outside of the turn.
    let side = if cross > 0.0 { half } else { -half };
    let (ax, ay, bx, by) = (
        vx + uy * side,
        vy - ux * side,
        vx + wy * side,
        vy - wx * side,
    );
    if join == super::LineJoin::Miter && ((1.0 + dot) / 2.0).sqrt() * miter_limit >= 1.0 {
        let (tip_x, tip_y) = (
            vx + (uy + wy) * side / (1.0 + dot),
            vy - (ux + wx) * side / (1.0 + dot),
        );
        return convex_holds(&[vx, vy, ax, ay, tip_x, tip_y, bx, by], px, py);
    }
    convex_holds(&[vx, vy, ax, ay, bx, by], px, py)
}

/// Whether the cap at the end V of a line going (dx, dy) there holds the point (`both`: a dot's
/// square, either way).
#[allow(clippy::too_many_arguments)]
fn cap_holds(
    vx: f64,
    vy: f64,
    dx: f64,
    dy: f64,
    px: f64,
    py: f64,
    half: f64,
    cap: super::LineCap,
    both: bool,
) -> bool {
    match cap {
        super::LineCap::Round => (px - vx).hypot(py - vy) <= half,
        super::LineCap::Butt => false,
        super::LineCap::Square => {
            let length = dx.hypot(dy);
            let (ux, uy) = (dx / length, dy / length);
            let along = (px - vx) * ux + (py - vy) * uy;
            let across = (py - vy) * ux - (px - vx) * uy;
            along <= half && along >= (if both { -half } else { 0.0 }) && across.abs() <= half
        }
    }
}

fn polyline_holds(line: &Polyline, px: f64, py: f64, half: f64, pen: &Pen<'_>) -> bool {
    let count = line.xs.len();
    let (xs, ys) = (&line.xs, &line.ys);
    if count == 1 {
        // A subpath of no length: its caps alone, square ones along the way it went.
        let (dx, dy) = line.direction.unwrap_or((1.0, 0.0));
        return cap_holds(xs[0], ys[0], dx, dy, px, py, half, pen.cap, true);
    }
    let segments = if line.closed { count } else { count - 1 };
    for from in 0..segments {
        let to = (from + 1) % count;
        if segment_holds(xs[from], ys[from], xs[to], ys[to], px, py, half) {
            return true;
        }
    }
    let range = if line.closed { 0..count } else { 1..count - 1 };
    for at in range {
        let (before, after) = ((at + count - 1) % count, (at + 1) % count);
        let join = if line.corner[at] {
            pen.join
        } else {
            super::LineJoin::Round
        };
        if join_holds(
            (xs[before], ys[before]),
            (xs[at], ys[at]),
            (xs[after], ys[after]),
            px,
            py,
            half,
            join,
            pen.miter_limit,
        ) {
            return true;
        }
    }
    if line.closed {
        return false;
    }
    let end = count - 1;
    end_holds(
        (xs[0], ys[0]),
        (xs[1] - xs[0], ys[1] - ys[0]),
        line.leaving,
        px,
        py,
        half,
        pen.cap,
    ) || end_holds(
        (xs[end], ys[end]),
        (xs[end - 1] - xs[end], ys[end - 1] - ys[end]),
        line.arriving.map(|(x, y)| (-x, -y)),
        px,
        py,
        half,
        pen.cap,
    )
}

/// Whether an open end V holds the point: its cap, facing away from `inward`, and the sliver of
/// stroke between the curve's end and its first chord's.
#[allow(clippy::too_many_arguments)]
fn end_holds(
    (vx, vy): (f64, f64),
    (cx, cy): (f64, f64),
    inward: Option<(f64, f64)>,
    px: f64,
    py: f64,
    half: f64,
    cap: super::LineCap,
) -> bool {
    let (ix, iy) = inward.unwrap_or((cx, cy));
    if cap_holds(vx, vy, -ix, -iy, px, py, half, cap, false) {
        return true;
    }
    let (dx, dy) = (px - vx, py - vy);
    inward.is_some() && dx.hypot(dy) <= half && dx * ix + dy * iy >= 0.0 && dx * cx + dy * cy <= 0.0
}

fn polyline_length(line: &Polyline) -> f64 {
    let count = line.xs.len();
    let mut length = 0.0;
    for at in 1..count {
        length += (line.xs[at] - line.xs[at - 1]).hypot(line.ys[at] - line.ys[at - 1]);
    }
    if line.closed && count > 1 {
        length += (line.xs[0] - line.xs[count - 1]).hypot(line.ys[0] - line.ys[count - 1]);
    }
    length
}

/// `is_point_in_stroke`: whether what `pen` strokes along `path` (through `m`, into the pen's
/// space) holds the point (in that space), its edges included.
pub(crate) fn stroke_contains(
    path: &BezPath,
    m: Option<&Matrix>,
    px: f64,
    py: f64,
    pen: &Pen<'_>,
    tolerance: f64,
) -> bool {
    let lines = polylines(path, m.unwrap_or(&IDENTITY), tolerance);
    let holds = |line: &Polyline| polyline_holds(line, px, py, pen.width / 2.0, pen);
    if pen.dash.iter().any(|length| *length > 0.0) {
        let lengths: Vec<f64> = lines.iter().map(polyline_length).collect();
        if dash_count(&lengths, pen.dash) <= MAX_DASHES {
            return some_dash(&lines, pen.dash, pen.dash_offset, &holds);
        }
        if is_line(path) && pen.cap == super::LineCap::Butt {
            return false;
        }
    }
    lines.iter().any(holds)
}
