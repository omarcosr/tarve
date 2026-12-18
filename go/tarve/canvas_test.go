package tarve

import (
	"math"
	"reflect"
	"strings"
	"testing"
)

// canvas.test.tsx "isPointInPath tests the area the path encloses, in canvas space".
func TestCanvasIsPointInPath(t *testing.T) {
	c := NewCanvasContext(200, 200)
	c.Rect(20, 20, 80, 60)
	c.Rect(40, 35, 40, 30)
	check := func(name string, got, want []bool) {
		t.Helper()
		if !reflect.DeepEqual(got, want) {
			t.Errorf("%s: %v, want %v", name, got, want)
		}
	}
	check("rects", []bool{c.IsPointInPath(30, 30), c.IsPointInPath(60, 50), c.IsPointInPath(60, 50, "evenodd"), c.IsPointInPath(10, 10)}, []bool{true, true, false, false})
	c.Translate(500, 0)
	check("edge under a moved transform", []bool{c.IsPointInPath(100, 50), c.IsPointInPath(100.5, 50)}, []bool{true, false})
	c.SetTransform(1, 0, 0, 1, 0, 0)
	c.BeginPath()
	c.MoveTo(0, 100)
	c.LineTo(40, 100)
	c.LineTo(0, 140)
	check("open subpath", []bool{c.IsPointInPath(10, 110), c.IsPointInPath(30, 130)}, []bool{true, false})
	c.Scale(2, 2)
	c.BeginPath()
	c.Arc(75, 75, 5, 0, math.Pi*2, false)
	check("scaled circle", []bool{c.IsPointInPath(159.9, 150), c.IsPointInPath(160.1, 150), c.IsPointInPath(150, 140.2)}, []bool{true, false, true})
	square := NewPath2D()
	square.Rect(0, 0, 10, 10)
	check("Path2D", []bool{c.IsPointInPath2D(square, 15, 15), c.IsPointInPath2D(square, 25, 5)}, []bool{true, false})
	check("not finite", []bool{c.IsPointInPath(math.NaN(), 0), c.IsPointInPath2D(square, 1, math.Inf(1))}, []bool{false, false})
	c.Scale(0, 1)
	check("singular transform", []bool{c.IsPointInPath2D(square, 0, 0)}, []bool{false})
}

// canvas.test.tsx "isPointInStroke follows the line width, caps, joins, miter limit and dashes,
// in user space".
func TestCanvasIsPointInStroke(t *testing.T) {
	c := NewCanvasContext(200, 200)
	c.MoveTo(20, 105)
	c.LineTo(80, 105)
	c.LineTo(80, 90)
	c.SetLineWidth(6)
	at := func(points ...[2]float64) []bool {
		out := make([]bool, len(points))
		for i, p := range points {
			out[i] = c.IsPointInStroke(p[0], p[1])
		}
		return out
	}
	check := func(name string, got, want []bool) {
		t.Helper()
		if !reflect.DeepEqual(got, want) {
			t.Errorf("%s: %v, want %v", name, got, want)
		}
	}
	check("butt caps and miter", at([2]float64{50, 107}, [2]float64{50, 109}, [2]float64{18, 105}, [2]float64{82.5, 107.5}, [2]float64{84, 106}, [2]float64{80, 88}), []bool{true, false, false, true, false, false})
	c.SetLineCap("square")
	check("square caps", at([2]float64{18, 105}, [2]float64{80, 88}, [2]float64{16, 105}), []bool{true, true, false})
	c.SetLineJoin("round")
	check("round join", at([2]float64{82.5, 107.5}, [2]float64{82, 107}), []bool{false, true})
	c.SetLineJoin("bevel")
	check("bevel join", at([2]float64{82.4, 105.4}, [2]float64{82.6, 107.4}), []bool{true, false})
	c.SetLineJoin("miter")
	c.SetMiterLimit(1.4)
	check("miter limit", at([2]float64{82.5, 107.5}), []bool{false})
	c.BeginPath()
	c.MoveTo(0, 10)
	c.LineTo(100, 10)
	c.SetLineCap("butt")
	c.SetLineWidth(4)
	c.SetLineDash([]float64{10, 10})
	c.SetLineDashOffset(5)
	check("dashes", at([2]float64{2, 11}, [2]float64{10, 11}, [2]float64{20, 11}, [2]float64{30, 11}, [2]float64{40, 11}), []bool{true, false, true, false, true})
	c.SetLineDash(nil)
	c.Scale(2, 2)
	check("user space pen", at([2]float64{50, 13.5}, [2]float64{50, 14.5}), []bool{true, false})
	c.SetTransform(1, 0, 0, 1, 0, 0)
	c.SetLineWidth(2)
	ring := NewPath2D()
	ring.Arc(50, 50, 20, 0, math.Pi*2, false)
	var got []bool
	for _, x := range []float64{70, 70.9, 71.1, 50} {
		got = append(got, c.IsPointInStroke(x, 50, ring))
	}
	check("ring", got, []bool{true, true, false, false})
	check("ring point", []bool{c.IsPointInStroke(50+20*math.Cos(1), 50+20*math.Sin(1), ring)}, []bool{true})
}

// An onDraw context has no bitmap: GetImageData says to draw through App.Canvas.
func TestCanvasGetImageDataNeedsAMountedCanvas(t *testing.T) {
	c := NewCanvasContext(10, 10)
	if _, err := c.GetImageData(0, 0, 1, 1); err == nil || !strings.Contains(err.Error(), "App.Canvas(id)") {
		t.Fatalf("GetImageData on an onDraw context: %v", err)
	}
}

// The state starts at the HTML canvas defaults, reads back what canvas.ts's setters keep (the
// value as given), ignores what HTML ignores, and is saved, restored and reset.
func TestCanvasStateDefaultsSettersSaveAndReset(t *testing.T) {
	c := NewCanvasContext(10, 10)
	state := func() map[string]any {
		return map[string]any{"fillStyle": c.FillStyle(), "strokeStyle": c.StrokeStyle(), "lineWidth": c.LineWidth(), "lineCap": c.LineCap(),
			"lineJoin": c.LineJoin(), "miterLimit": c.MiterLimit(), "globalAlpha": c.GlobalAlpha(), "font": c.Font(), "textAlign": c.TextAlign(),
			"textBaseline": c.TextBaseline(), "direction": c.Direction(), "letterSpacing": c.LetterSpacing(), "wordSpacing": c.WordSpacing(),
			"fontKerning": c.FontKerning(), "fontStretch": c.FontStretch(), "fontVariantCaps": c.FontVariantCaps(), "textRendering": c.TextRendering(),
			"lineDashOffset": c.LineDashOffset(), "shadowColor": c.ShadowColor(), "shadowBlur": c.ShadowBlur(), "shadowOffsetX": c.ShadowOffsetX(),
			"shadowOffsetY": c.ShadowOffsetY(), "filter": c.Filter(), "globalCompositeOperation": c.GlobalCompositeOperation(),
			"imageSmoothingEnabled": c.ImageSmoothingEnabled(), "imageSmoothingQuality": c.ImageSmoothingQuality(), "lineDash": len(c.GetLineDash()),
			"transform": c.GetTransform()}
	}
	defaults := map[string]any{"fillStyle": "#000000", "strokeStyle": "#000000", "lineWidth": 1.0, "lineCap": "butt", "lineJoin": "miter",
		"miterLimit": 10.0, "globalAlpha": 1.0, "font": "10px sans-serif", "textAlign": "start", "textBaseline": "alphabetic", "direction": "inherit",
		"letterSpacing": "0px", "wordSpacing": "0px", "fontKerning": "auto", "fontStretch": "normal", "fontVariantCaps": "normal",
		"textRendering": "auto", "lineDashOffset": 0.0, "shadowColor": "rgba(0, 0, 0, 0)", "shadowBlur": 0.0, "shadowOffsetX": 0.0,
		"shadowOffsetY": 0.0, "filter": "none", "globalCompositeOperation": "source-over", "imageSmoothingEnabled": true,
		"imageSmoothingQuality": "low", "lineDash": 0, "transform": Matrix{1, 0, 0, 1, 0, 0}}
	check := func(when string, want map[string]any) {
		t.Helper()
		got := state()
		for k, v := range want {
			if !reflect.DeepEqual(got[k], v) {
				t.Errorf("%s: %s = %v, want %v", when, k, got[k], v)
			}
		}
	}
	check("new", defaults)
	ignored := func() {
		c.SetFillStyle(42)
		c.SetLineWidth(-1)
		c.SetLineCap("pointy")
		c.SetMiterLimit(0)
		c.SetGlobalAlpha(1.5)
		c.SetFont("bogus")
		c.SetTextAlign("middle")
		c.SetDirection("up")
		c.SetLetterSpacing("wide")
		c.SetLineDashOffset(math.NaN())
		c.SetShadowColor("nonsense")
		c.SetShadowBlur(-2)
		c.SetFilter("wobble(2)")
		c.SetGlobalCompositeOperation("glue")
		c.SetImageSmoothingQuality("best")
		c.SetLineDash([]float64{1, -1})
		c.SetTransform(math.NaN(), 0, 0, 1, 0, 0)
	}
	ignored()
	check("ignored values", defaults)
	c.SetFillStyle("red")
	c.SetLineWidth(2.5)
	c.SetLineCap("round")
	c.SetLineJoin("bevel")
	c.SetMiterLimit(4)
	c.SetGlobalAlpha(0.25)
	c.SetFont("small-caps condensed 12px serif")
	c.SetTextAlign("center")
	c.SetTextBaseline("middle")
	c.SetDirection("rtl")
	c.SetLetterSpacing("2px")
	c.SetWordSpacing("1.5px")
	c.SetFontKerning("none")
	c.SetTextRendering("optimizeSpeed")
	c.SetLineDashOffset(3)
	c.SetShadowColor("blue")
	c.SetShadowBlur(4)
	c.SetShadowOffsetX(-2)
	c.SetShadowOffsetY(5)
	c.SetFilter("blur(2px)")
	c.SetGlobalCompositeOperation("multiply")
	c.SetImageSmoothingEnabled(false)
	c.SetImageSmoothingQuality("high")
	c.SetLineDash([]float64{5})
	c.Translate(10, 20)
	c.Scale(2, 2)
	set := map[string]any{"fillStyle": "red", "lineWidth": 2.5, "lineCap": "round", "lineJoin": "bevel", "miterLimit": 4.0, "globalAlpha": 0.25,
		"font": "small-caps condensed 12px serif", "fontVariantCaps": "small-caps", "fontStretch": "condensed", "textAlign": "center",
		"textBaseline": "middle", "direction": "rtl", "letterSpacing": "2px", "wordSpacing": "1.5px", "fontKerning": "none",
		"textRendering": "optimizeSpeed", "lineDashOffset": 3.0, "shadowColor": "blue", "shadowBlur": 4.0, "shadowOffsetX": -2.0, "shadowOffsetY": 5.0,
		"filter": "blur(2px)", "globalCompositeOperation": "multiply", "imageSmoothingEnabled": false, "imageSmoothingQuality": "high",
		"lineDash": 2, "transform": Matrix{2, 0, 0, 2, 10, 20}}
	check("set", set)
	if dash := c.GetLineDash(); !reflect.DeepEqual(dash, []float64{5, 5}) {
		t.Errorf("an odd dash list is not repeated: %v", dash)
	}
	c.SetFontStretch("expanded")
	c.SetFontVariantCaps("all-small-caps")
	check("font keywords", map[string]any{"fontStretch": "expanded", "fontVariantCaps": "all-small-caps", "font": "small-caps condensed 12px serif"})
	c.Save()
	c.SetLineWidth(9)
	c.ResetTransform()
	check("changed after save", map[string]any{"lineWidth": 9.0, "transform": Matrix{1, 0, 0, 1, 0, 0}})
	c.Restore()
	check("restored", map[string]any{"lineWidth": 2.5, "transform": Matrix{2, 0, 0, 2, 10, 20}})
	c.Restore()
	check("restore without save", map[string]any{"lineWidth": 2.5})
	c.SetTransform(1, 0, 0, 1, 3, 4)
	c.Transform(2, 0, 0, 2, 1, 1)
	check("transform", map[string]any{"transform": Matrix{2, 0, 0, 2, 4, 5}})
	c.Reset()
	check("reset", defaults)
	if c.IsContextLost() {
		t.Error("a context reported lost")
	}
	attributes := NewCanvasContext(1, 1, CanvasContextSettings{Opaque: true, WillReadFrequently: true, ColorSpace: "display-p3"}).GetContextAttributes()
	if attributes != (CanvasContextAttributes{Alpha: false, ColorSpace: "srgb", ColorType: "unorm8", WillReadFrequently: true}) {
		t.Errorf("attributes %+v", attributes)
	}
	if !panics(func() { NewCanvasContext(1, 1, CanvasContextSettings{ColorSpace: "rec2020"}) }) {
		t.Error("an unknown colorSpace did not panic")
	}
}

// Resize truncates to whole pixels and starts the state over, as HTML's width and height do;
// ParseCanvasFont reads a font value as canvas.ts parseCanvasFont does.
func TestCanvasResizeAndParseCanvasFont(t *testing.T) {
	c := NewCanvasContext(10.7, 5.2)
	if c.Width() != 10 || c.Height() != 5 {
		t.Fatalf("size %d×%d, want 10×5", c.Width(), c.Height())
	}
	c.SetLineWidth(4)
	c.Translate(1, 1)
	c.Resize(3, 4)
	if c.Width() != 3 || c.Height() != 4 || c.LineWidth() != 1 || c.GetTransform() != (Matrix{1, 0, 0, 1, 0, 0}) {
		t.Fatalf("after Resize: %d×%d, lineWidth %v, transform %v", c.Width(), c.Height(), c.LineWidth(), c.GetTransform())
	}
	if !panics(func() { c.Resize(-1, 1) }) {
		t.Error("a negative size did not panic")
	}
	for font, want := range map[string]CanvasFont{
		`italic bold 12px "Open Sans", serif`: {FontStyle: "italic", FontWeight: 700, FontSize: 12, FontFamily: "Open Sans"},
		"16px serif":                          {FontSize: 16, FontFamily: "serif"},
		"bogus":                               {FontSize: 10, FontFamily: "sans-serif"},
	} {
		if got := ParseCanvasFont(font); got != want {
			t.Errorf("ParseCanvasFont(%q) = %+v, want %+v", font, got, want)
		}
	}
}

// App.Canvas(id).GetContext is the mounted canvas's one context, sized by it; its drawing goes to
// native as a canvas command after the next frame. An empty bitmap's file is "data:," and nil.
func TestMountedCanvasContextCommitsOnTheFrame(t *testing.T) {
	committed := make(chan map[string]any, 4)
	answer := func(c map[string]any) string {
		if c["type"] == "canvas" {
			committed <- c
		}
		return ""
	}
	a, bridge := liveApp(t, func() Child {
		return Window(Props{"title": "t"}, Canvas(Props{"id": "board", "width": 16, "height": 8}), Canvas(Props{"id": "empty", "width": 0, "height": 0}))
	}, Options{}, answer)
	var ctx, again *CanvasContext
	var controller CanvasController
	var mounted bool
	onApp(t, a, func() {
		a.Flush()
		ctx = a.Canvas("board").GetContext()
		again = a.Canvas("board").GetContext()
		controller, mounted = ctx.Canvas()
		ctx.FillRect(0, 0, 4, 4)
	})
	if ctx != again || ctx.Width() != 16 || ctx.Height() != 8 || !mounted || controller.ID != "board" {
		t.Fatalf("context %p/%p %d×%d, canvas %+v %v", ctx, again, ctx.Width(), ctx.Height(), controller, mounted)
	}
	bridge.events <- `{"type":"frame"}`
	if got := receive(t, committed, "canvas command"); got["id"] != "board" || got["canvas"] == nil {
		t.Fatalf("canvas command %v", got)
	}
	var url string
	var urlErr error
	blobs := make(chan []byte, 1)
	onApp(t, a, func() {
		url, urlErr = a.Canvas("empty").ToDataURL("image/png")
		a.Canvas("empty").ToBlob(func(file []byte, _ string) { blobs <- file }, "")
	})
	if url != "data:," || urlErr != nil {
		t.Fatalf("ToDataURL of an empty bitmap = %q, %v", url, urlErr)
	}
	if file := receive(t, blobs, "blob"); file != nil {
		t.Fatalf("ToBlob of an empty bitmap = %v", file)
	}
	onApp(t, a, func() {
		if !panics(func() { a.Canvas("missing").GetContext() }) {
			t.Error("GetContext of an unmounted canvas did not panic")
		}
	})
}

// overflow.ts overflowVisibleCount: everything when it all fits (or the room is unknown), else the
// leading items that fit beside the overflow control; unknown sizes count as 0.
func TestOverflowVisibleCount(t *testing.T) {
	for _, c := range []struct {
		sizes                []float64
		available, gap, more float64
		want                 int
	}{
		{[]float64{10, 10, 10}, 40, 5, 20, 3},
		{[]float64{10, 10, 10}, 39, 5, 20, 1},
		{[]float64{10, math.NaN(), 10}, 21, 0, 0, 3},
		{[]float64{10, 10}, math.NaN(), 0, 0, 2},
		{[]float64{30}, 10, 0, 5, 0},
	} {
		if got := OverflowVisibleCount(c.sizes, c.available, c.gap, c.more); got != c.want {
			t.Errorf("OverflowVisibleCount(%v, %v, %v, %v) = %d, want %d", c.sizes, c.available, c.gap, c.more, got, c.want)
		}
	}
}
