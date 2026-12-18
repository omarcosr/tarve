package tarve

import (
	"math"
	"regexp"
	"sort"
	"strconv"
	"strings"
)

// Paths for <canvas>'s 2D context: the path methods the context's current path and Path2D share,
// and the hit tests IsPointInPath and IsPointInStroke make on them (canvas-path.ts). A path is
// words as the context's list holds them (native/src/canvas.rs): verbs, each followed by its points.

// Matrix is a 2D transform a, b, c, d, e, f as Canvas 2D gives it.
type Matrix [6]float64

var identityMatrix = Matrix{1, 0, 0, 1, 0, 0}

const (
	verbMove, verbLine, verbQuad, verbCubic, verbClose = 0, 1, 2, 3, 4
)

// verbPoints is how many points follow each verb.
var verbPoints = [5]int{1, 1, 2, 3, 0}

// words is a run of 32-bit words, read as u32 or f32.
type words struct{ w []uint32 }

func (l *words) u(v uint32)           { l.w = append(l.w, v) }
func (l *words) f(v float64)          { l.w = append(l.w, math.Float32bits(float32(v))) }
func (l *words) at(i int) float64     { return float64(math.Float32frombits(l.w[i])) }
func (l *words) set(i int, v float64) { l.w[i] = math.Float32bits(float32(v)) }
func (l *words) length() int          { return len(l.w) }

// fillRuleCode is a fill rule as the list writes it: 0 nonzero (also ""), 1 evenodd.
func fillRuleCode(rule string) uint32 {
	switch rule {
	case "", "nonzero":
		return 0
	case "evenodd":
		return 1
	}
	panic(strconv.Quote(rule) + ` is not a fill rule: "nonzero" or "evenodd"`)
}

// invertMatrix is m's inverse; ok is false when it flattens the plane.
func invertMatrix(m Matrix) (Matrix, bool) {
	a, b, c, d, e, f := m[0], m[1], m[2], m[3], m[4], m[5]
	det := a*d - b*c
	if det == 0 || math.IsInf(det, 0) || math.IsNaN(det) {
		return Matrix{}, false
	}
	return Matrix{d / det, -b / det, -c / det, a / det, (c*f - d*e) / det, (b*e - a*f) / det}, true
}

// appendPlaced appends from to out with each point through m.
func appendPlaced(from *words, m Matrix, out *words) *words {
	a, b, c, d, e, f := m[0], m[1], m[2], m[3], m[4], m[5]
	for at := 0; at < len(from.w); {
		verb := from.w[at]
		out.u(verb)
		at++
		for point := verbPoints[verb]; point > 0; point, at = point-1, at+2 {
			x, y := from.at(at), from.at(at+1)
			out.f(a*x + c*y + e)
			out.f(b*x + d*y + f)
		}
	}
	return out
}

func finite(values ...float64) bool {
	for _, v := range values {
		if math.IsNaN(v) || math.IsInf(v, 0) {
			return false
		}
	}
	return true
}

// canvasPath is HTML's CanvasPath: the path methods of the context (its current path, in canvas
// space) and of Path2D (in its own space). Points go through transform (nil: the identity) as
// they are added.
type canvasPath struct {
	path                words
	startX, startY      float64
	currentX, currentY  float64
	hasCurrent, pending bool
	transform           *Matrix
}

func (p *canvasPath) matrix() Matrix {
	if p.transform == nil {
		return identityMatrix
	}
	return *p.transform
}

func (p *canvasPath) MoveTo(x, y float64) {
	if !finite(x, y) {
		return
	}
	m := p.matrix()
	p.startX = m[0]*x + m[2]*y + m[4]
	p.currentX = p.startX
	p.startY = m[1]*x + m[3]*y + m[5]
	p.currentY = p.startY
	p.hasCurrent, p.pending = true, true
}

// verb writes a verb, after the subpath's moveTo when it is pending; the points follow.
func (p *canvasPath) verb(verb uint32) {
	if p.pending {
		p.path.u(verbMove)
		p.path.f(p.startX)
		p.path.f(p.startY)
		p.pending = false
	}
	p.path.u(verb)
}

func (p *canvasPath) LineTo(x, y float64) {
	if !finite(x, y) {
		return
	}
	if !p.hasCurrent {
		p.MoveTo(x, y)
		return
	}
	m := p.matrix()
	px, py := m[0]*x+m[2]*y+m[4], m[1]*x+m[3]*y+m[5]
	p.verb(verbLine)
	p.path.f(px)
	p.path.f(py)
	p.currentX, p.currentY = px, py
}

func (p *canvasPath) ClosePath() {
	if !p.hasCurrent || p.pending {
		return
	}
	p.verb(verbClose)
	// A new subpath starts where this one did.
	p.currentX, p.currentY = p.startX, p.startY
	p.pending = true
}

func (p *canvasPath) QuadraticCurveTo(cx, cy, x, y float64) {
	if !finite(cx, cy, x, y) {
		return
	}
	if !p.hasCurrent {
		p.MoveTo(cx, cy)
	}
	m := p.matrix()
	p.verb(verbQuad)
	p.path.f(m[0]*cx + m[2]*cy + m[4])
	p.path.f(m[1]*cx + m[3]*cy + m[5])
	p.currentX, p.currentY = m[0]*x+m[2]*y+m[4], m[1]*x+m[3]*y+m[5]
	p.path.f(p.currentX)
	p.path.f(p.currentY)
}

func (p *canvasPath) BezierCurveTo(c1x, c1y, c2x, c2y, x, y float64) {
	if !finite(c1x, c1y, c2x, c2y, x, y) {
		return
	}
	if !p.hasCurrent {
		p.MoveTo(c1x, c1y)
	}
	m := p.matrix()
	p.verb(verbCubic)
	p.path.f(m[0]*c1x + m[2]*c1y + m[4])
	p.path.f(m[1]*c1x + m[3]*c1y + m[5])
	p.path.f(m[0]*c2x + m[2]*c2y + m[4])
	p.path.f(m[1]*c2x + m[3]*c2y + m[5])
	p.currentX, p.currentY = m[0]*x+m[2]*y+m[4], m[1]*x+m[3]*y+m[5]
	p.path.f(p.currentX)
	p.path.f(p.currentY)
}

func (p *canvasPath) Rect(x, y, w, h float64) {
	if !finite(x, y, w, h) {
		return
	}
	p.MoveTo(x, y)
	p.LineTo(x+w, y)
	p.LineTo(x+w, y+h)
	p.LineTo(x, y+h)
	p.ClosePath()
}

// RoundRectRadius is a roundRect corner: X and Y differ for an elliptical one.
type RoundRectRadius struct{ X, Y float64 }

// Radius is a circular roundRect corner.
func Radius(r float64) RoundRectRadius { return RoundRectRadius{r, r} }

// quarterBezier is how far a quarter ellipse's Bézier control points sit towards its corner.
var quarterBezier = (4.0 / 3.0) * math.Tan(math.Pi/8)

// RoundRect is a rect with rounded corners: radii (none: 0) as CSS border-radius lists them, 1 to
// 4, scaled down where they would overlap. A negative width or height mirrors the rect, its radii
// with it (the first is at (x, y)), and the way it winds; the next subpath starts at its top left
// corner, as Chromium starts it.
func (p *canvasPath) RoundRect(x, y, w, h float64, radii ...RoundRectRadius) {
	if !finite(x, y, w, h) {
		return
	}
	if len(radii) == 0 {
		radii = []RoundRectRadius{{}}
	}
	if len(radii) > 4 {
		panic("tarve: roundRect takes 1 to 4 radii, not " + strconv.Itoa(len(radii)))
	}
	for _, r := range radii {
		if !finite(r.X, r.Y) {
			return
		}
		if r.X < 0 || r.Y < 0 {
			panic("tarve: roundRect radii must be non-negative")
		}
	}
	first := radii[0]
	second, third, fourth := first, first, first
	if len(radii) > 1 {
		second, fourth = radii[1], radii[1]
	}
	if len(radii) > 2 {
		third = radii[2]
	}
	if len(radii) > 3 {
		fourth = radii[3]
	}
	upperLeft, upperRight, lowerRight, lowerLeft := first, second, third, fourth
	if len(radii) == 2 {
		upperLeft, upperRight, lowerRight, lowerLeft = first, second, first, second
	}
	width, height := math.Abs(w), math.Abs(h)
	// Corner curves must not overlap.
	scale := math.Min(math.Min(width/(upperLeft.X+upperRight.X), height/(upperRight.Y+lowerRight.Y)),
		math.Min(width/(lowerRight.X+lowerLeft.X), height/(upperLeft.Y+lowerLeft.Y)))
	if scale < 1 {
		scaled := func(c RoundRectRadius) RoundRectRadius { return RoundRectRadius{c.X * scale, c.Y * scale} }
		upperLeft, upperRight, lowerRight, lowerLeft = scaled(upperLeft), scaled(upperRight), scaled(lowerRight), scaled(lowerLeft)
	}
	sx, sy := 1.0, 1.0
	if w < 0 {
		sx = -1
	}
	if h < 0 {
		sy = -1
	}
	x1, y1 := x+w, y+h
	// Each corner: its point, where its arc starts and where it ends.
	arcs := [4][6]float64{
		{x1, y, x1 - sx*upperRight.X, y, x1, y + sy*upperRight.Y},
		{x1, y1, x1, y1 - sy*lowerRight.Y, x1 - sx*lowerRight.X, y1},
		{x, y1, x + sx*lowerLeft.X, y1, x, y1 - sy*lowerLeft.Y},
		{x, y, x, y + sy*upperLeft.Y, x + sx*upperLeft.X, y},
	}
	atX, atY := x+sx*upperLeft.X, y
	p.MoveTo(atX, atY)
	for _, arc := range arcs {
		cornerX, cornerY, fromX, fromY, toX, toY := arc[0], arc[1], arc[2], arc[3], arc[4], arc[5]
		if fromX != atX || fromY != atY {
			p.LineTo(fromX, fromY)
		}
		if fromX == toX && fromY == toY {
			atX, atY = toX, toY
			continue
		}
		if (fromX == cornerX && fromY == cornerY) || (toX == cornerX && toY == cornerY) {
			p.LineTo(toX, toY)
		} else {
			// A quarter ellipse, as Ellipse draws one.
			p.BezierCurveTo(fromX+quarterBezier*(cornerX-fromX), fromY+quarterBezier*(cornerY-fromY),
				toX+quarterBezier*(cornerX-toX), toY+quarterBezier*(cornerY-toY), toX, toY)
		}
		atX, atY = toX, toY
	}
	p.ClosePath()
	p.MoveTo(math.Min(x, x1), math.Min(y, y1))
}

// Ellipse adds an arc of an ellipse as cubic Béziers in user space, so any transform maps it exactly.
func (p *canvasPath) Ellipse(x, y, rx, ry, rotation, start, end float64, ccw bool) {
	if !finite(x, y, rx, ry, rotation, start, end) {
		return
	}
	if rx < 0 || ry < 0 {
		panic("tarve: ellipse radii must be non-negative")
	}
	sweep := end - start
	full := math.Pi * 2
	if !ccw && sweep < 0 {
		sweep = math.Mod(sweep, full) + full
	}
	if ccw && sweep > 0 {
		sweep = math.Mod(sweep, full) - full
	}
	if math.Abs(end-start) >= full {
		sweep = full
		if ccw {
			sweep = -full
		}
	}
	cosR, sinR := math.Cos(rotation), math.Sin(rotation)
	firstX := x + math.Cos(start)*rx*cosR - math.Sin(start)*ry*sinR
	firstY := y + math.Cos(start)*rx*sinR + math.Sin(start)*ry*cosR
	if !p.hasCurrent {
		p.MoveTo(firstX, firstY)
	} else {
		m := p.matrix()
		px, py := m[0]*firstX+m[2]*firstY+m[4], m[1]*firstX+m[3]*firstY+m[5]
		if math.Abs(px-p.currentX) > 1e-6 || math.Abs(py-p.currentY) > 1e-6 {
			p.LineTo(firstX, firstY)
		}
	}
	segments := math.Max(1, math.Ceil(math.Abs(sweep)/(math.Pi/2)-1e-9))
	step := sweep / segments
	k := (4.0 / 3.0) * math.Tan(step/4)
	cos0, sin0 := math.Cos(start), math.Sin(start)
	for i := 0; i < int(segments); i++ {
		t1 := start + step*float64(i+1)
		cos1, sin1 := math.Cos(t1), math.Sin(t1)
		// Points and derivatives of the unrotated ellipse, then rotated about its centre.
		p0x, p0y, d0x, d0y := cos0*rx, sin0*ry, -sin0*rx, cos0*ry
		p1x, p1y, d1x, d1y := cos1*rx, sin1*ry, -sin1*rx, cos1*ry
		ax, ay, bx, by := p0x+k*d0x, p0y+k*d0y, p1x-k*d1x, p1y-k*d1y
		p.BezierCurveTo(x+ax*cosR-ay*sinR, y+ax*sinR+ay*cosR,
			x+bx*cosR-by*sinR, y+bx*sinR+by*cosR,
			x+p1x*cosR-p1y*sinR, y+p1x*sinR+p1y*cosR)
		cos0, sin0 = cos1, sin1
	}
}

func (p *canvasPath) Arc(x, y, r, start, end float64, ccw bool) {
	p.Ellipse(x, y, r, r, 0, start, end, ccw)
}

func (p *canvasPath) ArcTo(x1, y1, x2, y2, r float64) {
	if !finite(x1, y1, x2, y2, r) {
		return
	}
	if r < 0 {
		panic("tarve: arcTo radius must be non-negative")
	}
	if !p.hasCurrent {
		p.MoveTo(x1, y1)
	}
	m := p.matrix()
	a, b, c, d, e, f := m[0], m[1], m[2], m[3], m[4], m[5]
	det := a*d - b*c
	cx, cy := p.currentX, p.currentY
	x0, y0 := (d*(cx-e)-c*(cy-f))/det, (-b*(cx-e)+a*(cy-f))/det
	l1, l2 := math.Hypot(x0-x1, y0-y1), math.Hypot(x2-x1, y2-y1)
	if r == 0 || l1 == 0 || l2 == 0 {
		p.LineTo(x1, y1)
		return
	}
	u1x, u1y, u2x, u2y := (x0-x1)/l1, (y0-y1)/l1, (x2-x1)/l2, (y2-y1)/l2
	cross := u1x*u2y - u1y*u2x
	if math.Abs(cross) < 1e-9 {
		p.LineTo(x1, y1)
		return
	}
	angle := math.Acos(math.Max(-1, math.Min(1, u1x*u2x+u1y*u2y)))
	tangent := r / math.Tan(angle/2)
	t1x, t1y := x1+u1x*tangent, y1+u1y*tangent
	bisX, bisY := u1x+u2x, u1y+u2y
	length := math.Hypot(bisX, bisY)
	distance := r / math.Sin(angle/2)
	centerX, centerY := x1+bisX/length*distance, y1+bisY/length*distance
	t2x, t2y := x1+u2x*tangent, y1+u2y*tangent
	start := math.Atan2(t1y-centerY, t1x-centerX)
	end := math.Atan2(t2y-centerY, t2x-centerX)
	// The corner arc is always the short way round.
	sweep := end - start
	for sweep > math.Pi {
		sweep -= 2 * math.Pi
	}
	for sweep < -math.Pi {
		sweep += 2 * math.Pi
	}
	p.LineTo(t1x, t1y)
	p.Arc(centerX, centerY, r, start, start+sweep, sweep < 0)
}

// Path2D is HTML's Path2D: a path apart from any context, in its own space. Fill, Stroke, Clip,
// IsPointInPath and IsPointInStroke take it through their context's transform.
type Path2D struct{ canvasPath }

// NewPath2D is an empty path, or what SVG path data (a d attribute) draws, up to its first error.
func NewPath2D(svg ...string) *Path2D {
	p := &Path2D{}
	if len(svg) > 0 {
		drawSvgPath(p, svg[0])
	}
	return p
}

// Copy is a copy of the path (new Path2D(path)).
func (p *Path2D) Copy() *Path2D {
	c := &Path2D{}
	appendPlaced(&p.path, identityMatrix, &c.path)
	c.startX, c.startY, c.currentX, c.currentY = p.startX, p.startY, p.currentX, p.currentY
	c.hasCurrent, c.pending = p.hasCurrent, p.pending
	return c
}

// AddPath adds path's subpaths, through transform (the identity when omitted); a new subpath
// starts at its last point.
func (p *Path2D) AddPath(path *Path2D, transform ...Matrix) {
	if path == nil {
		panic("tarve: addPath takes a Path2D")
	}
	m := identityMatrix
	if len(transform) > 0 {
		m = transform[0]
	}
	if !path.hasCurrent || !finite(m[:]...) {
		return
	}
	x, y := path.currentX, path.currentY
	appendPlaced(&path.path, m, &p.path)
	p.startX = m[0]*x + m[2]*y + m[4]
	p.currentX = p.startX
	p.startY = m[1]*x + m[3]*y + m[5]
	p.currentY = p.startY
	p.hasCurrent, p.pending = true, true
}

var svgNumber = regexp.MustCompile(`^[+-]?(?:\d+(?:\.\d+)?|\.\d+)(?:[eE][+-]?\d+)?`)

// drawSvgPath draws SVG path data on path up to its first error, as SVG renders a path that has one.
func drawSvgPath(path *Path2D, data string) {
	at := 0
	space := func() {
		for at < len(data) && strings.IndexByte(" \t\n\r\f", data[at]) >= 0 {
			at++
		}
	}
	separator := func() {
		space()
		if at < len(data) && data[at] == ',' {
			at++
			space()
		}
	}
	number := func() (float64, bool) {
		match := svgNumber.FindString(data[at:])
		if match == "" {
			return 0, false
		}
		at += len(match)
		separator()
		v, _ := strconv.ParseFloat(match, 64)
		return v, true
	}
	flag := func() (float64, bool) {
		if at >= len(data) || (data[at] != '0' && data[at] != '1') {
			return 0, false
		}
		v := float64(data[at] - '0')
		at++
		separator()
		return v, true
	}
	numbers := func(count int) ([]float64, bool) {
		out := make([]float64, 0, count)
		for range count {
			v, ok := number()
			if !ok {
				return nil, false
			}
			out = append(out, v)
		}
		return out, true
	}
	var x, y, startX, startY, controlX, controlY float64
	command, previous := byte(0), byte(0)
	space()
	for at < len(data) {
		next := data[at]
		switch {
		case strings.IndexByte("MmZzLlHhVvCcSsQqTtAa", next) >= 0:
			command = next
			at++
			space()
		case command == 0 || command == 'Z' || command == 'z' || strings.IndexByte("0123456789+-.", next) < 0:
			return
		case command == 'M':
			command = 'L'
		case command == 'm':
			command = 'l'
		}
		upper := command &^ 0x20
		if previous == 0 && upper != 'M' {
			return
		}
		var ox, oy float64
		if command != upper {
			ox, oy = x, y
		}
		switch upper {
		case 'M':
			v, ok := numbers(2)
			if !ok {
				return
			}
			x, y = ox+v[0], oy+v[1]
			startX, startY = x, y
			path.MoveTo(x, y)
		case 'Z':
			path.ClosePath()
			x, y = startX, startY
		case 'L', 'H', 'V':
			count := 1
			if upper == 'L' {
				count = 2
			}
			v, ok := numbers(count)
			if !ok {
				return
			}
			switch upper {
			case 'L':
				x, y = ox+v[0], oy+v[1]
			case 'H':
				x = ox + v[0]
			default:
				y = oy + v[0]
			}
			path.LineTo(x, y)
		case 'C', 'S':
			count := 4
			if upper == 'C' {
				count = 6
			}
			v, ok := numbers(count)
			if !ok {
				return
			}
			c1x, c1y := x, y
			rest := v
			if upper == 'C' {
				c1x, c1y, rest = ox+v[0], oy+v[1], v[2:]
			} else if previous == 'C' || previous == 'S' {
				c1x, c1y = 2*x-controlX, 2*y-controlY
			}
			controlX, controlY = ox+rest[0], oy+rest[1]
			endX, endY := ox+rest[2], oy+rest[3]
			path.BezierCurveTo(c1x, c1y, controlX, controlY, endX, endY)
			x, y = endX, endY
		case 'Q', 'T':
			count := 2
			if upper == 'Q' {
				count = 4
			}
			v, ok := numbers(count)
			if !ok {
				return
			}
			rest := v
			switch {
			case upper == 'Q':
				controlX, controlY, rest = ox+v[0], oy+v[1], v[2:]
			case previous == 'Q' || previous == 'T':
				controlX, controlY = 2*x-controlX, 2*y-controlY
			default:
				controlX, controlY = x, y
			}
			endX, endY := ox+rest[0], oy+rest[1]
			path.QuadraticCurveTo(controlX, controlY, endX, endY)
			x, y = endX, endY
		case 'A':
			radii, ok := numbers(3)
			if !ok {
				return
			}
			large, ok := flag()
			if !ok {
				return
			}
			sweep, ok := flag()
			if !ok {
				return
			}
			end, ok := numbers(2)
			if !ok {
				return
			}
			endX, endY := ox+end[0], oy+end[1]
			svgArc(path, x, y, radii[0], radii[1], radii[2], large, sweep, endX, endY)
			x, y = endX, endY
		}
		previous = upper
	}
}

// svgArc is an SVG arc from (x1, y1) to (x2, y2), through its centre (SVG's arc implementation notes).
func svgArc(path *Path2D, x1, y1, rx, ry, degrees, large, sweep, x2, y2 float64) {
	if x1 == x2 && y1 == y2 {
		return
	}
	rx, ry = math.Abs(rx), math.Abs(ry)
	if rx == 0 || ry == 0 {
		path.LineTo(x2, y2)
		return
	}
	angle := degrees * math.Pi / 180
	cos, sin := math.Cos(angle), math.Sin(angle)
	dx, dy := (x1-x2)/2, (y1-y2)/2
	x1p, y1p := cos*dx+sin*dy, -sin*dx+cos*dy
	// Radii too small to reach the end grow until they just do.
	reach := (x1p*x1p)/(rx*rx) + (y1p*y1p)/(ry*ry)
	if reach > 1 {
		rx *= math.Sqrt(reach)
		ry *= math.Sqrt(reach)
	}
	rx2, ry2 := rx*rx, ry*ry
	across := rx2*y1p*y1p + ry2*x1p*x1p
	sign := 1.0
	if large == sweep {
		sign = -1
	}
	coef := sign * math.Sqrt(math.Max(0, (rx2*ry2-across)/across))
	cxp, cyp := coef*rx*y1p/ry, -coef*ry*x1p/rx
	cx, cy := cos*cxp-sin*cyp+(x1+x2)/2, sin*cxp+cos*cyp+(y1+y2)/2
	start := math.Atan2((y1p-cyp)/ry, (x1p-cxp)/rx)
	turn := math.Atan2((-y1p-cyp)/ry, (-x1p-cxp)/rx) - start
	if sweep == 0 && turn > 0 {
		turn -= 2 * math.Pi
	} else if sweep != 0 && turn < 0 {
		turn += 2 * math.Pi
	}
	path.Ellipse(cx, cy, rx, ry, angle, start, start+turn, sweep == 0)
}

// subpath is a subpath's segments, each its points from where it starts (x, y pairs).
type subpath struct {
	segments [][]float64
	closed   bool
}

// subpathsOf are the subpaths of w, each point through m.
func subpathsOf(w *words, m Matrix) []subpath {
	a, b, c, d, e, f := m[0], m[1], m[2], m[3], m[4], m[5]
	var out []*subpath
	var current *subpath
	var x, y float64
	for at := 0; at < len(w.w); {
		verb := w.w[at]
		at++
		if verb == verbClose {
			if current != nil {
				current.closed = true
			}
			current = nil
			continue
		}
		points := []float64{x, y}
		for point := verbPoints[verb]; point > 0; point, at = point-1, at+2 {
			px, py := w.at(at), w.at(at+1)
			points = append(points, a*px+c*py+e, b*px+d*py+f)
		}
		x, y = points[len(points)-2], points[len(points)-1]
		if verb == verbMove {
			current = &subpath{}
			out = append(out, current)
		} else if current != nil {
			current.segments = append(current.segments, points)
		}
	}
	list := make([]subpath, 0, len(out))
	for _, s := range out {
		if len(s.segments) > 0 {
			list = append(list, *s)
		}
	}
	return list
}

// bezierAt is a Bézier's x (axis 0) or y (1) at t: a line, quadratic or cubic by its point count.
func bezierAt(p []float64, axis int, t float64) float64 {
	u := 1 - t
	switch len(p) {
	case 4:
		return u*p[axis] + t*p[2+axis]
	case 6:
		return u*u*p[axis] + 2*u*t*p[2+axis] + t*t*p[4+axis]
	}
	return u*u*u*p[axis] + 3*u*u*t*p[2+axis] + 3*u*t*t*p[4+axis] + t*t*t*p[6+axis]
}

// unitRoots are the roots of a t² + b t + c in (0, 1), in order.
func unitRoots(a, b, c float64) []float64 {
	var roots []float64
	if a == 0 {
		if b != 0 {
			roots = []float64{-c / b}
		}
	} else {
		disc := b*b - 4*a*c
		if disc < 0 {
			return nil
		}
		sign := 1.0
		if b < 0 {
			sign = -1
		}
		q := -0.5 * (b + sign*math.Sqrt(disc))
		if q != 0 {
			roots = []float64{q / a, c / q}
		}
	}
	out := roots[:0]
	for _, t := range roots {
		if t > 0 && t < 1 {
			out = append(out, t)
		}
	}
	sort.Float64s(out)
	return out
}

// yTurns is where a curve's y turns back: the ends of its pieces along which y only rises or only falls.
func yTurns(p []float64) []float64 {
	if len(p) == 6 {
		bend := p[1] - 2*p[3] + p[5]
		if bend == 0 {
			return nil
		}
		if t := (p[1] - p[3]) / bend; t > 0 && t < 1 {
			return []float64{t}
		}
		return nil
	}
	y0, y1, y2, y3 := p[1], p[3], p[5], p[7]
	return unitRoots(-y0+3*y1-3*y2+y3, 2*(y0-2*y1+y2), y1-y0)
}

type windHit struct {
	winding int
	on      bool
}

// wind adds how segment p winds around the point (crossing the ray from it towards +x), or notes the point on it.
func wind(hit *windHit, p []float64, px, py float64) {
	last := len(p) - 2
	if (p[0] == px && p[1] == py) || (p[last] == px && p[last+1] == py) {
		hit.on = true
		return
	}
	ends := []float64{0}
	if len(p) > 4 {
		ends = append(ends, yTurns(p)...)
	}
	ends = append(ends, 1)
	for index := 0; index+1 < len(ends); index++ {
		from, to := ends[index], ends[index+1]
		y0, y1 := p[1], p[last+1]
		if from != 0 {
			y0 = bezierAt(p, 1, from)
		}
		if to != 1 {
			y1 = bezierAt(p, 1, to)
		}
		if y0 == y1 {
			if len(p) == 4 && py == y0 && (px-p[0])*(px-p[2]) <= 0 {
				hit.on = true
			}
			continue
		}
		// Half open, so that a crossing where two segments meet counts once.
		if y0 < y1 {
			if !(y0 <= py && py < y1) {
				continue
			}
		} else if !(y1 <= py && py < y0) {
			continue
		}
		var x float64
		if len(p) == 4 {
			x = p[0] + (py-p[1])*(p[2]-p[0])/(p[3]-p[1])
		} else {
			low, high := from, to
			for step := 0; step < 60 && low < high; step++ {
				mid := (low + high) / 2
				if (bezierAt(p, 1, mid) < py) == (y0 < y1) {
					low = mid
				} else {
					high = mid
				}
			}
			x = bezierAt(p, 0, (low+high)/2)
		}
		if x == px {
			hit.on = true
		} else if x > px {
			if y0 < y1 {
				hit.winding++
			} else {
				hit.winding--
			}
		}
	}
}

// fillContains is IsPointInPath: whether the area w (through m) encloses holds the point under the
// rule, each open subpath closed for it; a point on the path is in it.
func fillContains(w *words, m Matrix, px, py float64, rule uint32) bool {
	hit := &windHit{}
	for _, s := range subpathsOf(w, m) {
		for _, segment := range s.segments {
			wind(hit, segment, px, py)
		}
		first, last := s.segments[0], s.segments[len(s.segments)-1]
		wind(hit, []float64{last[len(last)-2], last[len(last)-1], first[0], first[1]}, px, py)
	}
	if rule == 1 {
		return hit.on || hit.winding%2 != 0
	}
	return hit.on || hit.winding != 0
}

// pen is what strokes a path: the line style, in the space the path is stroked in.
type pen struct {
	width      float64
	cap, join  string
	miterLimit float64
	dash       []float64
	dashOffset float64
}

// polyline is a subpath flattened: its points, whether each is one of the path's (it joins as the
// pen does; a point inside a curve joins round), and for a dash of no length, the way the path went
// there. An open one that starts or ends on a curve keeps the curve's own way there.
type polyline struct {
	xs, ys            []float64
	corner            []bool
	closed            bool
	direction         *[2]float64
	leaving, arriving *[2]float64
}

func segmentTangent(p []float64, end bool) *[2]float64 {
	last := len(p) - 2
	for at := 2; at <= last; at += 2 {
		var dx, dy float64
		if end {
			dx, dy = p[last]-p[last-at], p[last+1]-p[last-at+1]
		} else {
			dx, dy = p[at]-p[0], p[at+1]-p[1]
		}
		if length := math.Hypot(dx, dy); length > 0 {
			return &[2]float64{dx / length, dy / length}
		}
	}
	return nil
}

// maxFlattenSteps is the most steps a curve flattens into, which bounds a hit test's time.
const maxFlattenSteps = 4096

func (line *polyline) add(x, y float64, corner bool) {
	last := len(line.xs) - 1
	if last >= 0 && line.xs[last] == x && line.ys[last] == y {
		line.corner[last] = line.corner[last] || corner
		return
	}
	line.xs = append(line.xs, x)
	line.ys = append(line.ys, y)
	line.corner = append(line.corner, corner)
}

// polylinesOf are the subpaths of w (through m) as polylines within tolerance of their curves.
func polylinesOf(w *words, m Matrix, tolerance float64) []*polyline {
	subs := subpathsOf(w, m)
	out := make([]*polyline, len(subs))
	for i, s := range subs {
		line := &polyline{closed: s.closed}
		line.add(s.segments[0][0], s.segments[0][1], true)
		for _, p := range s.segments {
			if len(p) > 4 {
				// Wang's formula: steps after which each chord is within tolerance of the curve.
				bend := 0.0
				for at := 0; at+4 < len(p); at += 2 {
					bend = math.Max(bend, math.Hypot(p[at]-2*p[at+2]+p[at+4], p[at+1]-2*p[at+3]+p[at+5]))
				}
				factor := 0.75
				if len(p) == 6 {
					factor = 0.25
				}
				steps := int(math.Min(maxFlattenSteps, math.Max(1, math.Ceil(math.Sqrt(factor*bend/tolerance)))))
				for step := 1; step < steps; step++ {
					t := float64(step) / float64(steps)
					line.add(bezierAt(p, 0, t), bezierAt(p, 1, t), false)
				}
			}
			line.add(p[len(p)-2], p[len(p)-1], true)
		}
		last := len(line.xs) - 1
		if s.closed && last > 0 && line.xs[last] == line.xs[0] && line.ys[last] == line.ys[0] {
			line.xs, line.ys, line.corner = line.xs[:last], line.ys[:last], line.corner[:last]
		}
		if !s.closed {
			line.leaving = segmentTangent(s.segments[0], false)
			line.arriving = segmentTangent(s.segments[len(s.segments)-1], true)
		}
		out[i] = line
	}
	return out
}

// pathBounds is the box (x0, y0, x1, y1) around w's segments, curves within tolerance; ok false when it has none.
func pathBounds(w *words, tolerance float64) (box [4]float64, ok bool) {
	x0, y0, x1, y1 := math.Inf(1), math.Inf(1), math.Inf(-1), math.Inf(-1)
	for _, line := range polylinesOf(w, identityMatrix, tolerance) {
		for at := range line.xs {
			x0, x1 = math.Min(x0, line.xs[at]), math.Max(x1, line.xs[at])
			y0, y1 = math.Min(y0, line.ys[at]), math.Max(y1, line.ys[at])
		}
	}
	return [4]float64{x0, y0, x1, y1}, x0 <= x1
}

// maxDashes: past this many dashes Skia gives up dashing a path and strokes it undashed, a lone
// butt-capped line excepted, which shows nothing.
const maxDashes = 1_000_000

func fround(v float64) float64 { return float64(float32(v)) }

// dashCount is how many dashes dash cuts subpaths lengths long into, as Skia counts them (in f32).
func dashCount(lengths []float64, dash []float64) float64 {
	period := 0.0
	for _, length := range dash {
		period = fround(period + fround(length))
	}
	pairs := float64(len(dash) >> 1)
	count := 0.0
	for _, length := range lengths {
		count = fround(count + fround(fround(fround(length)*pairs)/period))
	}
	return count
}

func isLineWords(w *words) bool {
	return len(w.w) == 6 && w.w[0] == verbMove && w.w[3] == verbLine
}

// someDash is whether a dash of lines (dash lengths from offset along each, cut as Skia cuts them)
// passes test. The dashes are built one at a time in one polyline, which test must not keep.
func someDash(lines []*polyline, dash []float64, offset float64, test func(*polyline) bool) bool {
	period := 0.0
	for _, length := range dash {
		period += length
	}
	piece := &polyline{}
	begin := func(x, y float64, corner bool, direction, leaving *[2]float64) {
		piece.xs, piece.ys, piece.corner = append(piece.xs[:0], x), append(piece.ys[:0], y), append(piece.corner[:0], corner)
		piece.direction, piece.leaving, piece.arriving = direction, leaving, nil
	}
	for _, line := range lines {
		xs, ys, corner, closed := line.xs, line.ys, line.corner, line.closed
		count := len(xs)
		segments := count - 1
		if closed {
			segments = count
		}
		if segments < 1 {
			continue
		}
		phase := math.Mod(math.Mod(offset, period)+period, period)
		index := 0
		for phase >= dash[index] {
			phase -= dash[index]
			index = (index + 1) % len(dash)
		}
		left, on := dash[index]-phase, index%2 == 0
		startsOn := on
		// A closed subpath's last dash runs on into its first, across where it starts: the first waits for it.
		var first *polyline
		if on {
			begin(xs[0], ys[0], true, nil, line.leaving)
		}
		for from := 0; from < segments; from++ {
			to := (from + 1) % count
			ax, ay, bx, by := xs[from], ys[from], xs[to], ys[to]
			length := math.Hypot(bx-ax, by-ay)
			done := 0.0
			for length-done > left {
				done += left
				x, y := ax+(bx-ax)*done/length, ay+(by-ay)*done/length
				if on {
					piece.add(x, y, false)
					if closed && startsOn && first == nil {
						first = &polyline{xs: append([]float64(nil), piece.xs...), ys: append([]float64(nil), piece.ys...),
							corner: append([]bool(nil), piece.corner...), leaving: piece.leaving}
					} else if test(piece) {
						return true
					}
				} else {
					begin(x, y, false, &[2]float64{(bx - ax) / length, (by - ay) / length}, nil)
				}
				index = (index + 1) % len(dash)
				left = dash[index]
				on = !on
			}
			left -= length - done
			if on {
				piece.add(bx, by, corner[to])
			}
		}
		if on && closed && startsOn {
			if first == nil {
				if test(line) {
					return true
				}
				continue
			}
			for at := 1; at < len(first.xs); at++ {
				piece.add(first.xs[at], first.ys[at], first.corner[at])
			}
		} else if first != nil && test(first) {
			return true
		}
		if on {
			piece.arriving = line.arriving
			if test(piece) {
				return true
			}
		}
	}
	return false
}

func sign(v float64) float64 {
	switch {
	case v > 0:
		return 1
	case v < 0:
		return -1
	}
	return v
}

// convexHolds is whether the convex polygon (x, y pairs) holds the point, its edges included.
func convexHolds(polygon []float64, px, py float64) bool {
	s := 0.0
	n := len(polygon)
	for at := 0; at < n; at += 2 {
		ax, ay, bx, by := polygon[at], polygon[at+1], polygon[(at+2)%n], polygon[(at+3)%n]
		side := sign((bx-ax)*(py-ay) - (by-ay)*(px-ax))
		if side == 0 {
			continue
		}
		if s == 0 {
			s = side
		} else if side != s {
			return false
		}
	}
	return true
}

func segmentHolds(ax, ay, bx, by, px, py, half float64) bool {
	dx, dy := bx-ax, by-ay
	length2 := dx*dx + dy*dy
	t := ((px-ax)*dx + (py-ay)*dy) / length2
	return t >= 0 && t <= 1 && math.Abs(dx*(py-ay)-dy*(px-ax)) <= half*math.Sqrt(length2)
}

func joinHolds(hx, hy, vx, vy, jx, jy, px, py, half float64, join string, miterLimit float64) bool {
	if join == "round" {
		return math.Hypot(px-vx, py-vy) <= half
	}
	inLength, outLength := math.Hypot(vx-hx, vy-hy), math.Hypot(jx-vx, jy-vy)
	ux, uy, wx, wy := (vx-hx)/inLength, (vy-hy)/inLength, (jx-vx)/outLength, (jy-vy)/outLength
	cross, dot := ux*wy-uy*wx, ux*wx+uy*wy
	if cross == 0 {
		return false
	}
	// The corners of the two lines' ends on the outside of the turn.
	side := -half
	if cross > 0 {
		side = half
	}
	ax, ay, bx, by := vx+uy*side, vy-ux*side, vx+wy*side, vy-wx*side
	if join == "miter" && math.Sqrt((1+dot)/2)*miterLimit >= 1 {
		tipX, tipY := vx+(uy+wy)*side/(1+dot), vy-(ux+wx)*side/(1+dot)
		return convexHolds([]float64{vx, vy, ax, ay, tipX, tipY, bx, by}, px, py)
	}
	return convexHolds([]float64{vx, vy, ax, ay, bx, by}, px, py)
}

func capHolds(vx, vy, dx, dy, px, py, half float64, cap string, both bool) bool {
	switch cap {
	case "round":
		return math.Hypot(px-vx, py-vy) <= half
	case "butt":
		return false
	}
	length := math.Hypot(dx, dy)
	ux, uy := dx/length, dy/length
	along, across := (px-vx)*ux+(py-vy)*uy, (py-vy)*ux-(px-vx)*uy
	low := 0.0
	if both {
		low = -half
	}
	return along <= half && along >= low && math.Abs(across) <= half
}

func polylineHolds(line *polyline, px, py, half float64, p pen) bool {
	xs, ys, corner, closed := line.xs, line.ys, line.corner, line.closed
	count := len(xs)
	if count == 1 {
		// A subpath of no length: its caps alone, square ones along the way it went (else upright).
		d := [2]float64{1, 0}
		if line.direction != nil {
			d = *line.direction
		}
		return capHolds(xs[0], ys[0], d[0], d[1], px, py, half, p.cap, true)
	}
	segments := count - 1
	if closed {
		segments = count
	}
	for from := 0; from < segments; from++ {
		to := (from + 1) % count
		if segmentHolds(xs[from], ys[from], xs[to], ys[to], px, py, half) {
			return true
		}
	}
	start, end := 1, count-1
	if closed {
		start, end = 0, count
	}
	for at := start; at < end; at++ {
		before, after := (at+count-1)%count, (at+1)%count
		join := "round"
		if corner[at] {
			join = p.join
		}
		if joinHolds(xs[before], ys[before], xs[at], ys[at], xs[after], ys[after], px, py, half, join, p.miterLimit) {
			return true
		}
	}
	if closed {
		return false
	}
	last := count - 1
	var arriving *[2]float64
	if line.arriving != nil {
		arriving = &[2]float64{-line.arriving[0], -line.arriving[1]}
	}
	return endHolds(xs[0], ys[0], xs[1]-xs[0], ys[1]-ys[0], line.leaving, px, py, half, p.cap) ||
		endHolds(xs[last], ys[last], xs[last-1]-xs[last], ys[last-1]-ys[last], arriving, px, py, half, p.cap)
}

func endHolds(vx, vy, cx, cy float64, inward *[2]float64, px, py, half float64, cap string) bool {
	ix, iy := cx, cy
	if inward != nil {
		ix, iy = inward[0], inward[1]
	}
	if capHolds(vx, vy, -ix, -iy, px, py, half, cap, false) {
		return true
	}
	dx, dy := px-vx, py-vy
	return inward != nil && math.Hypot(dx, dy) <= half && dx*ix+dy*iy >= 0 && dx*cx+dy*cy <= 0
}

// strokeContains is IsPointInStroke: whether what p strokes along w (through m, into the pen's
// space) holds the point (in that space), its edges included; curves flattened within tolerance.
func strokeContains(w *words, m Matrix, px, py float64, p pen, tolerance float64) bool {
	lines := polylinesOf(w, m, tolerance)
	holds := func(line *polyline) bool { return polylineHolds(line, px, py, p.width/2, p) }
	dashed := false
	for _, length := range p.dash {
		dashed = dashed || length > 0
	}
	if dashed {
		lengths := make([]float64, len(lines))
		for i, line := range lines {
			lengths[i] = polylineLength(line)
		}
		if dashCount(lengths, p.dash) <= maxDashes {
			return someDash(lines, p.dash, p.dashOffset, holds)
		}
		if isLineWords(w) && p.cap == "butt" {
			return false
		}
	}
	for _, line := range lines {
		if holds(line) {
			return true
		}
	}
	return false
}

func polylineLength(line *polyline) float64 {
	length := 0.0
	count := len(line.xs)
	for at := 1; at < count; at++ {
		length += math.Hypot(line.xs[at]-line.xs[at-1], line.ys[at]-line.ys[at-1])
	}
	if line.closed && count > 1 {
		length += math.Hypot(line.xs[0]-line.xs[count-1], line.ys[0]-line.ys[count-1])
	}
	return length
}
