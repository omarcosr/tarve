package tarve

import (
	"crypto/sha256"
	"encoding/base64"
	"encoding/binary"
	"encoding/hex"
	"errors"
	"fmt"
	"math"
	"net/url"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"sync"
	"time"
	"unsafe"

	"github.com/ebitengine/purego"
)

// <canvas onDraw> and App.Canvas(id).GetContext(): a CanvasContext (HTML's CanvasRenderingContext2D)
// that records its calls as a compact binary list (native/src/canvas.rs documents the format), as
// canvas.ts does. As in HTML, a canvas is a width×height bitmap: native rasterizes each list onto
// it once, with the same rasterizer whatever renderer shows the window, and shows it scaled to the
// canvas's box. A canvas is as sharp as its bitmap: width = CSS width × device pixel ratio.

const (
	canvasMagic                                                       = 0x4c435654 // "TVCL" read little-endian
	canvasVersion                                                     = 3
	canvasHeaderWords                                                 = 5
	canvasClears                                                      = 1
	canvasOpaque                                                      = 2
	opFill, opStroke, opText, opImage, opPixels, opClear, opTransform = 1, 2, 3, 4, 5, 6, 7
	opClip, opUnclip                                                  = 16, 17
	opTextStyle                                                       = 18
	opReveal                                                          = 19
	opComposite                                                       = 48
	opShadow, opFilter                                                = 32, 33
	opTextPaint                                                       = 34
	paintPattern                                                      = 3
	textStyleRTL, textStyleNoKerning, textStyleSpeed                  = 1, 2, 4
	samplingUnsmoothed, samplingDecoded                               = 3, 4
	maxCanvasSide                                                     = 32768
	textStroke, textMaxWidth, textItalic                              = 1, 2, 4
	imageSourceFlag, imageSizeFlag                                    = 1, 2
	hitTolerance                                                      = 0.01
)

var (
	gradientKinds = map[string]uint32{"linear": 1, "radial": 2, "conic": 4}
	smoothing     = map[string]uint32{"low": 0, "medium": 1, "high": 2}
	// composites are globalCompositeOperation values by the index native/src/canvas.rs reads.
	composites = []string{"source-over", "source-in", "source-out", "source-atop", "destination-over", "destination-in", "destination-out",
		"destination-atop", "lighter", "copy", "xor", "multiply", "screen", "overlay", "darken", "lighten", "color-dodge", "color-burn",
		"hard-light", "soft-light", "difference", "exclusion", "hue", "saturation", "color", "luminosity", "clear"}
	lineCaps   = map[string]uint32{"butt": 0, "round": 1, "square": 2}
	lineJoins  = map[string]uint32{"miter": 0, "round": 1, "bevel": 2}
	textAligns = map[string]uint32{"start": 0, "end": 1, "left": 2, "right": 3, "center": 4}
	baselines  = map[string]uint32{"alphabetic": 0, "top": 1, "hanging": 2, "middle": 3, "ideographic": 4, "bottom": 5}
	directions = set("ltr", "rtl", "inherit")
	kernings   = set("auto", "normal", "none")
	// stretches are fontStretch values as shares of the normal width (CSS font-width keywords).
	stretches = map[string]float64{"ultra-condensed": 0.5, "extra-condensed": 0.625, "condensed": 0.75, "semi-condensed": 0.875, "normal": 1,
		"semi-expanded": 1.125, "expanded": 1.25, "extra-expanded": 1.5, "ultra-expanded": 2}
	variantCaps = map[string]uint32{"normal": 0, "small-caps": 1, "all-small-caps": 2, "petite-caps": 3, "all-petite-caps": 4, "unicase": 5, "titling-caps": 6}
	renderings  = set("auto", "optimizeSpeed", "optimizeLegibility", "geometricPrecision")
	// absoluteLengths are CSS px per unit of the absolute lengths.
	absoluteLengths = map[string]float64{"px": 1, "in": 96, "cm": 96 / 2.54, "mm": 96 / 25.4, "q": 96 / 101.6, "pt": 96.0 / 72, "pc": 16}
	repetitions     = map[string]uint32{"repeat": 3, "repeat-x": 1, "repeat-y": 2, "no-repeat": 0}
)

// relativeLengths are the units of CSS <length> beyond the absolute ones: Chromium's canvas
// resolves the font-relative ones against the canvas's font and the others to 0.
var relativeLengths = func() map[string]bool {
	m := set("em", "rem", "ex", "rex", "ch", "rch", "cap", "rcap", "ic", "ric", "lh", "rlh", "cqw", "cqh", "cqi", "cqb", "cqmin", "cqmax")
	for _, prefix := range []string{"", "s", "l", "d"} {
		for _, unit := range []string{"vw", "vh", "vi", "vb", "vmin", "vmax"} {
			m[prefix+unit] = true
		}
	}
	return m
}()

var dimensionToken = regexp.MustCompile(`^([+-]?(?:\d+(?:\.\d+)?|\.\d+)(?:[eE][+-]?\d+)?)([a-zA-Z]+)$`)

var colourCache sync.Map

// rgbaOf is a CSS colour as an RGBA word (R in the low byte, straight alpha); ok is false when it is none.
func rgbaOf(colour string) (value uint32, ok bool) {
	if v, hit := colourCache.Load(colour); hit {
		return v.(uint32), true
	}
	hexValue := func() (h string) {
		defer func() {
			if recover() != nil {
				h = ""
			}
		}()
		return cssColor(colour)
	}()
	if !strings.HasPrefix(hexValue, "#") || len(hexValue) < 7 {
		return 0, false
	}
	rgb, err := strconv.ParseUint(hexValue[1:7], 16, 32)
	if err != nil {
		return 0, false
	}
	alpha := uint64(255)
	if len(hexValue) == 9 {
		if alpha, err = strconv.ParseUint(hexValue[7:9], 16, 32); err != nil {
			return 0, false
		}
	}
	value = uint32((rgb>>16)&255 | rgb&0xff00 | (rgb&255)<<16 | alpha<<24)
	colourCache.Store(colour, value)
	return value, true
}

func withAlpha(rgba uint32, alpha float64) uint32 {
	if alpha == 1 {
		return rgba
	}
	return rgba&0xffffff | uint32(math.RoundToEven(float64(rgba>>24)*alpha))<<24
}

// CanvasGradient is a gradient paint (CreateLinearGradient, CreateRadialGradient, CreateConicGradient).
type CanvasGradient struct {
	kind    string
	coords  []float64
	colours []gradientStop
}

type gradientStop struct {
	offset float64
	rgba   uint32
}

// AddColorStop adds a colour at offset 0–1; stops at equal offsets keep their order.
func (g *CanvasGradient) AddColorStop(offset float64, color string) {
	if !(offset >= 0 && offset <= 1) {
		panic("tarve: addColorStop offset must be between 0 and 1")
	}
	rgba, ok := rgbaOf(color)
	if !ok {
		panic("tarve: addColorStop: invalid colour " + strconv.Quote(color))
	}
	at := len(g.colours)
	for at > 0 && g.colours[at-1].offset > offset {
		at--
	}
	g.colours = slices.Insert(g.colours, at, gradientStop{offset, rgba})
}

// CanvasPattern is CreatePattern's paint: its image tiled (as its repetition says) in the user
// space of the fill or stroke that paints with it, through the matrix SetTransform gives.
type CanvasPattern struct {
	matrix     Matrix
	source     canvasImageSource
	repetition uint32
}

// SetTransform is the matrix from the pattern's space to the user space it paints in; a matrix
// that is not finite is ignored.
func (p *CanvasPattern) SetTransform(m Matrix) {
	if finite(m[:]...) {
		p.matrix = m
	}
}

// ImageData is RGBA pixels, straight alpha, rows top to bottom (CreateImageData, GetImageData, PutImageData).
type ImageData struct {
	Width, Height int
	Data          []byte
}

// NewImageData is width×height transparent pixels, or data (width×height×4 bytes) when given.
func NewImageData(width, height int, data ...[]byte) *ImageData {
	if width <= 0 || height <= 0 {
		panic("tarve: ImageData needs a positive integer width and height")
	}
	if len(data) > 0 {
		if len(data[0]) != width*height*4 {
			panic(fmt.Sprintf("tarve: ImageData: %d bytes for %d×%d", len(data[0]), width, height))
		}
		return &ImageData{width, height, data[0]}
	}
	return &ImageData{width, height, make([]byte, width*height*4)}
}

// ImageRGBA is raw RGBA8 pixels in row-major order, as an image source (DrawImage, CreatePattern).
type ImageRGBA struct {
	RGBA          []byte
	Width, Height int
	Premultiplied bool
}

// TextMetrics is what MeasureText reports, in CSS px from the text's alignment point and baseline.
type TextMetrics struct {
	Width                                             float64
	ActualBoundingBoxLeft, ActualBoundingBoxRight     float64
	ActualBoundingBoxAscent, ActualBoundingBoxDescent float64
	FontBoundingBoxAscent, FontBoundingBoxDescent     float64
	EmHeightAscent, EmHeightDescent                   float64
}

// fontSpec is a font value's parts.
type fontSpec struct {
	size, weight float64
	italic       bool
	family       string
	smallCaps    bool
	stretch      string
}

// cssLength is a CSS length as LetterSpacing and WordSpacing hold it: its number (an f32) and lowercase unit.
type cssLength struct {
	value float64
	unit  string
}

type canvasClip struct {
	words []uint32
	rule  uint32
}

type canvasState struct {
	fillStyle, strokeStyle                    any
	fillPaint, strokePaint                    any
	shadowColor                               string
	shadowRGBA                                uint32
	shadowBlur, shadowOffsetX, shadowOffsetY  float64
	filter                                    string
	filterWords                               []uint32
	lineWidth                                 float64
	lineCap, lineJoin                         string
	miterLimit, globalAlpha                   float64
	font                                      string
	fontSpec                                  fontSpec
	textAlign, textBaseline, direction        string
	letterSpacing, wordSpacing                string
	letterSpacingLength, wordSpacingLength    cssLength
	fontKerning, fontStretch, fontVariantCaps string
	textRendering                             string
	transform                                 Matrix
	lineDash                                  []float64
	lineDashOffset                            float64
	composite                                 int
	imageSmoothingEnabled                     bool
	imageSmoothingQuality                     string
	clip                                      []*canvasClip
}

const defaultCanvasFont = "10px sans-serif"

func defaultCanvasState() canvasState {
	spec, _ := parseFontSpec(defaultCanvasFont)
	return canvasState{fillStyle: "#000000", fillPaint: uint32(0xff000000), strokeStyle: "#000000", strokePaint: uint32(0xff000000),
		lineWidth: 1, lineCap: "butt", lineJoin: "miter", miterLimit: 10, globalAlpha: 1,
		font: defaultCanvasFont, fontSpec: spec, textAlign: "start", textBaseline: "alphabetic",
		direction: "inherit", letterSpacing: "0px", letterSpacingLength: cssLength{0, "px"}, wordSpacing: "0px", wordSpacingLength: cssLength{0, "px"},
		fontKerning: "auto", fontStretch: "normal", fontVariantCaps: "normal", textRendering: "auto",
		transform: identityMatrix, imageSmoothingEnabled: true, imageSmoothingQuality: "low",
		shadowColor: "rgba(0, 0, 0, 0)", filter: "none"}
}

// CanvasContextSettings are GetContext's options (HTML's CanvasRenderingContext2DSettings). Opaque
// (alpha: false) makes the bitmap opaque black where nothing drew; ColorSpace is "srgb" or
// "display-p3" and ColorType "unorm8" or "float16" (Tarve's canvases are 8-bit sRGB whatever is asked).
type CanvasContextSettings struct {
	Opaque, Desynchronized, WillReadFrequently bool
	ColorSpace, ColorType                      string
}

// CanvasContextAttributes is what GetContextAttributes reports.
type CanvasContextAttributes struct {
	Alpha                              bool
	ColorSpace, ColorType              string
	Desynchronized, WillReadFrequently bool
}

func contextAttributes(settings []CanvasContextSettings) CanvasContextAttributes {
	var s CanvasContextSettings
	if len(settings) > 0 {
		s = settings[0]
	}
	if s.ColorSpace != "" && s.ColorSpace != "srgb" && s.ColorSpace != "display-p3" {
		panic("tarve: getContext: " + strconv.Quote(s.ColorSpace) + " is not a colorSpace")
	}
	if s.ColorType != "" && s.ColorType != "unorm8" && s.ColorType != "float16" {
		panic("tarve: getContext: " + strconv.Quote(s.ColorType) + " is not a colorType")
	}
	return CanvasContextAttributes{Alpha: !s.Opaque, ColorSpace: "srgb", ColorType: "unorm8", Desynchronized: s.Desynchronized, WillReadFrequently: s.WillReadFrequently}
}

// canvasImageSource is a DrawImage or CreatePattern source: key tells it apart among a list's
// images, image is what native draws; canvas names a mounted canvas, drawn as its bitmap is when
// the list is.
type canvasImageSource struct {
	key     string
	image   S
	canvas  string
	decoded bool
}

// CanvasContext is the 2D context (HTML's CanvasRenderingContext2D). Its current path is in canvas
// space: points go through the transform as they are added. It is used on the app's goroutine.
type CanvasContext struct {
	canvasPath
	st    canvasState
	stack []canvasState
	list  words
	// listTransform, listClip, listComposite, listTextStyle, listShadow and listFilter are what
	// the list's last TRANSFORM, CLIP/UNCLIP, COMPOSITE, TEXT_STYLE, SHADOW and FILTER ops set.
	listTransform Matrix
	listClip      []*canvasClip
	listComposite int
	listTextStyle [4]float64
	listShadow    [4]float64
	listFilter    []uint32
	placedPath    words
	images        []S
	imageIndex    map[string]int
	changed       bool
	onChange      func()
	committed     *takenList
	width, height int
	canvasID      string
	host          *App
	attributes    CanvasContextAttributes
}

// takenList is the last clearing list taken, and its images: the same again draws the same pixels.
type takenList struct {
	bytes  []uint32
	images []S
}

var plainTextStyle = [4]float64{0, 0, 0, 1}

// NewCanvasContext is a context for a width×height bitmap that no app shows: what a <canvas>
// onDraw receives.
func NewCanvasContext(width, height float64, settings ...CanvasContextSettings) *CanvasContext {
	c := &CanvasContext{attributes: contextAttributes(settings), imageIndex: map[string]int{}}
	c.canvasPath.transform = &c.st.transform
	c.Resize(width, height)
	return c
}

// Width and Height are the bitmap's size in pixels.
func (c *CanvasContext) Width() int  { return c.width }
func (c *CanvasContext) Height() int { return c.height }

// Canvas is the mounted canvas the context draws (HTML's ctx.canvas), as App.Canvas gives it; ok
// is false for an onDraw context.
func (c *CanvasContext) Canvas() (CanvasController, bool) {
	if c.host == nil {
		return CanvasController{}, false
	}
	return CanvasController{app: c.host, ID: c.canvasID}, true
}

// Resize gives the canvas a new width and height (whole pixels, as HTML truncates them): as in
// HTML, the bitmap starts empty and the state (styles, transform, path, saved states) starts over.
func (c *CanvasContext) Resize(width, height float64) {
	width, height = math.Trunc(width), math.Trunc(height)
	if !(width >= 0 && height >= 0 && width <= maxCanvasSide && height <= maxCanvasSide) {
		panic(fmt.Sprintf("tarve: invalid canvas size %v×%v", width, height))
	}
	c.width, c.height = int(width), int(height)
	c.st = defaultCanvasState()
	c.stack = nil
	c.BeginPath()
	// An opaque canvas's bitmap starts over opaque black (once it has one: attach).
	c.restart(!c.attributes.Alpha)
	if !c.attributes.Alpha && c.host != nil {
		c.markChanged()
	}
}

// Reset is HTML's reset(): the bitmap clears (to opaque black on an opaque canvas), and the state,
// saved states and path start over.
func (c *CanvasContext) Reset() {
	c.st = defaultCanvasState()
	c.stack = nil
	c.BeginPath()
	c.restart(true)
	c.markChanged()
}

// GetContextAttributes is the settings the context was made with.
func (c *CanvasContext) GetContextAttributes() CanvasContextAttributes { return c.attributes }

// IsContextLost is always false: a Tarve canvas's bitmap lives in memory and is never lost.
func (c *CanvasContext) IsContextLost() bool { return false }

// ScrollPathIntoView is HTML's scrollPathIntoView: the scroll areas around the canvas scroll to
// show the box around the path (the current one, or path under the transform), once native draws
// the calls before it.
func (c *CanvasContext) ScrollPathIntoView(path ...*Path2D) {
	w := &c.path
	if len(path) > 0 && path[0] != nil {
		w = c.placed(path[0])
	}
	box, ok := pathBounds(w, hitTolerance)
	if !ok || !finite(box[:]...) {
		return
	}
	c.markChanged()
	c.list.u(opReveal)
	for _, v := range box {
		c.list.f(v)
	}
}

// attach makes the context draw the mounted canvas id of app (App.Canvas).
func (c *CanvasContext) attach(id string, app *App) {
	c.canvasID, c.host = id, app
	// An opaque canvas's bitmap is opaque black from the start.
	if !c.attributes.Alpha {
		c.markChanged()
	}
}

func paintOf(value any) (any, bool) {
	switch v := value.(type) {
	case *CanvasGradient:
		return v, v != nil
	case *CanvasPattern:
		return v, v != nil
	case string:
		rgba, ok := rgbaOf(v)
		return rgba, ok
	}
	return nil, false
}

// FillStyle and StrokeStyle are a CSS colour string, a *CanvasGradient or a *CanvasPattern; a
// value that is none of them is ignored, as in HTML.
func (c *CanvasContext) FillStyle() any { return c.st.fillStyle }
func (c *CanvasContext) SetFillStyle(v any) {
	if paint, ok := paintOf(v); ok {
		c.st.fillStyle, c.st.fillPaint = v, paint
	}
}
func (c *CanvasContext) StrokeStyle() any { return c.st.strokeStyle }
func (c *CanvasContext) SetStrokeStyle(v any) {
	if paint, ok := paintOf(v); ok {
		c.st.strokeStyle, c.st.strokePaint = v, paint
	}
}
func (c *CanvasContext) LineWidth() float64 { return c.st.lineWidth }
func (c *CanvasContext) SetLineWidth(v float64) {
	if v > 0 && finite(v) {
		c.st.lineWidth = v
	}
}
func (c *CanvasContext) LineCap() string { return c.st.lineCap }
func (c *CanvasContext) SetLineCap(v string) {
	if _, ok := lineCaps[v]; ok {
		c.st.lineCap = v
	}
}
func (c *CanvasContext) LineJoin() string { return c.st.lineJoin }
func (c *CanvasContext) SetLineJoin(v string) {
	if _, ok := lineJoins[v]; ok {
		c.st.lineJoin = v
	}
}
func (c *CanvasContext) MiterLimit() float64 { return c.st.miterLimit }
func (c *CanvasContext) SetMiterLimit(v float64) {
	if v > 0 && finite(v) {
		c.st.miterLimit = v
	}
}
func (c *CanvasContext) GlobalAlpha() float64 { return c.st.globalAlpha }
func (c *CanvasContext) SetGlobalAlpha(v float64) {
	if v >= 0 && v <= 1 {
		c.st.globalAlpha = v
	}
}

// Font is the CSS font shorthand; as in Chromium it sets FontVariantCaps and FontStretch too.
func (c *CanvasContext) Font() string { return c.st.font }
func (c *CanvasContext) SetFont(v string) {
	spec, ok := parseFontSpec(v)
	if !ok {
		return
	}
	c.st.font, c.st.fontSpec = v, spec
	c.st.fontVariantCaps = "normal"
	if spec.smallCaps {
		c.st.fontVariantCaps = "small-caps"
	}
	c.st.fontStretch = spec.stretch
}
func (c *CanvasContext) TextAlign() string { return c.st.textAlign }
func (c *CanvasContext) SetTextAlign(v string) {
	if _, ok := textAligns[v]; ok {
		c.st.textAlign = v
	}
}
func (c *CanvasContext) TextBaseline() string { return c.st.textBaseline }
func (c *CanvasContext) SetTextBaseline(v string) {
	if _, ok := baselines[v]; ok {
		c.st.textBaseline = v
	}
}

// Direction is the text's paragraph direction ("ltr", "rtl", "inherit" = ltr).
func (c *CanvasContext) Direction() string { return c.st.direction }
func (c *CanvasContext) SetDirection(v string) {
	if directions[v] {
		c.st.direction = v
	}
}

// LetterSpacing and WordSpacing are CSS lengths (one dimension token, as Chromium takes it).
func (c *CanvasContext) LetterSpacing() string { return c.st.letterSpacing }
func (c *CanvasContext) SetLetterSpacing(v string) {
	if length, ok := parseCSSLength(v); ok {
		c.st.letterSpacing, c.st.letterSpacingLength = serializeLength(length), length
	}
}
func (c *CanvasContext) WordSpacing() string { return c.st.wordSpacing }
func (c *CanvasContext) SetWordSpacing(v string) {
	if length, ok := parseCSSLength(v); ok {
		c.st.wordSpacing, c.st.wordSpacingLength = serializeLength(length), length
	}
}
func (c *CanvasContext) FontKerning() string { return c.st.fontKerning }
func (c *CanvasContext) SetFontKerning(v string) {
	if kernings[v] {
		c.st.fontKerning = v
	}
}
func (c *CanvasContext) FontStretch() string { return c.st.fontStretch }
func (c *CanvasContext) SetFontStretch(v string) {
	if _, ok := stretches[v]; ok {
		c.st.fontStretch = v
	}
}
func (c *CanvasContext) FontVariantCaps() string { return c.st.fontVariantCaps }
func (c *CanvasContext) SetFontVariantCaps(v string) {
	if _, ok := variantCaps[v]; ok {
		c.st.fontVariantCaps = v
	}
}
func (c *CanvasContext) TextRendering() string { return c.st.textRendering }
func (c *CanvasContext) SetTextRendering(v string) {
	if renderings[v] {
		c.st.textRendering = v
	}
}
func (c *CanvasContext) LineDashOffset() float64 { return c.st.lineDashOffset }
func (c *CanvasContext) SetLineDashOffset(v float64) {
	if finite(v) {
		c.st.lineDashOffset = v
	}
}

// ShadowColor, ShadowBlur and ShadowOffsetX/Y are the shadow fills, strokes, texts and images
// cast, in canvas pixels whatever the transform.
func (c *CanvasContext) ShadowColor() string { return c.st.shadowColor }
func (c *CanvasContext) SetShadowColor(v string) {
	if rgba, ok := rgbaOf(v); ok {
		c.st.shadowColor, c.st.shadowRGBA = v, rgba
	}
}
func (c *CanvasContext) ShadowBlur() float64 { return c.st.shadowBlur }
func (c *CanvasContext) SetShadowBlur(v float64) {
	if v >= 0 && finite(v) {
		c.st.shadowBlur = v
	}
}
func (c *CanvasContext) ShadowOffsetX() float64 { return c.st.shadowOffsetX }
func (c *CanvasContext) SetShadowOffsetX(v float64) {
	if finite(v) {
		c.st.shadowOffsetX = v
	}
}
func (c *CanvasContext) ShadowOffsetY() float64 { return c.st.shadowOffsetY }
func (c *CanvasContext) SetShadowOffsetY(v float64) {
	if finite(v) {
		c.st.shadowOffsetY = v
	}
}

// Filter is CSS filter functions (blur, brightness, contrast, drop-shadow, grayscale, hue-rotate,
// invert, opacity, saturate, sepia) or "none"; a value that is not a filter is ignored.
func (c *CanvasContext) Filter() string { return c.st.filter }
func (c *CanvasContext) SetFilter(v string) {
	if w, ok := filterWords(v); ok {
		c.st.filter, c.st.filterWords = v, w
	}
}

// GlobalCompositeOperation is how drawings combine with the bitmap ("source-over"…).
func (c *CanvasContext) GlobalCompositeOperation() string { return composites[c.st.composite] }
func (c *CanvasContext) SetGlobalCompositeOperation(v string) {
	if v == "normal" {
		c.st.composite = 0
	} else if mode := slices.Index(composites, v); mode >= 0 {
		c.st.composite = mode
	}
}
func (c *CanvasContext) ImageSmoothingEnabled() bool     { return c.st.imageSmoothingEnabled }
func (c *CanvasContext) SetImageSmoothingEnabled(v bool) { c.st.imageSmoothingEnabled = v }
func (c *CanvasContext) ImageSmoothingQuality() string   { return c.st.imageSmoothingQuality }
func (c *CanvasContext) SetImageSmoothingQuality(v string) {
	if _, ok := smoothing[v]; ok {
		c.st.imageSmoothingQuality = v
	}
}

// SetLineDash sets the dash pattern; a list with a negative or non-finite length is ignored.
func (c *CanvasContext) SetLineDash(segments []float64) {
	for _, v := range segments {
		if !(v >= 0 && finite(v)) {
			return
		}
	}
	dash := append([]float64(nil), segments...)
	if len(segments)%2 == 1 {
		dash = append(dash, segments...)
	}
	c.st.lineDash = dash
}
func (c *CanvasContext) GetLineDash() []float64 { return append([]float64(nil), c.st.lineDash...) }

func (c *CanvasContext) Save() {
	s := c.st
	s.lineDash = append([]float64(nil), c.st.lineDash...)
	c.stack = append(c.stack, s)
}
func (c *CanvasContext) Restore() {
	if n := len(c.stack); n > 0 {
		c.st = c.stack[n-1]
		c.stack = c.stack[:n-1]
	}
}

func (c *CanvasContext) SetTransform(a, b, cc, d, e, f float64) {
	if finite(a, b, cc, d, e, f) {
		c.st.transform = Matrix{a, b, cc, d, e, f}
	}
}
func (c *CanvasContext) ResetTransform() { c.st.transform = identityMatrix }
func (c *CanvasContext) Transform(a, b, cc, d, e, f float64) {
	if !finite(a, b, cc, d, e, f) {
		return
	}
	m := c.st.transform
	c.st.transform = Matrix{m[0]*a + m[2]*b, m[1]*a + m[3]*b, m[0]*cc + m[2]*d, m[1]*cc + m[3]*d, m[0]*e + m[2]*f + m[4], m[1]*e + m[3]*f + m[5]}
}
func (c *CanvasContext) Translate(x, y float64) { c.Transform(1, 0, 0, 1, x, y) }
func (c *CanvasContext) Scale(x, y float64)     { c.Transform(x, 0, 0, y, 0, 0) }
func (c *CanvasContext) Rotate(angle float64) {
	cos, sin := math.Cos(angle), math.Sin(angle)
	c.Transform(cos, sin, -sin, cos, 0, 0)
}
func (c *CanvasContext) GetTransform() Matrix { return c.st.transform }

// BeginPath starts a new current path.
func (c *CanvasContext) BeginPath() {
	c.path.w = c.path.w[:0]
	c.hasCurrent, c.pending = false, false
}

func (c *CanvasContext) CreateLinearGradient(x0, y0, x1, y1 float64) *CanvasGradient {
	if !finite(x0, y0, x1, y1) {
		panic("tarve: createLinearGradient takes finite numbers")
	}
	return &CanvasGradient{kind: "linear", coords: []float64{x0, y0, x1, y1}}
}
func (c *CanvasContext) CreateRadialGradient(x0, y0, r0, x1, y1, r1 float64) *CanvasGradient {
	if !finite(x0, y0, r0, x1, y1, r1) {
		panic("tarve: createRadialGradient takes finite numbers")
	}
	if r0 < 0 || r1 < 0 {
		panic("tarve: createRadialGradient radii must be non-negative")
	}
	return &CanvasGradient{kind: "radial", coords: []float64{x0, y0, r0, x1, y1, r1}}
}

// CreateConicGradient is a gradient whose stops sweep clockwise around (x, y) from startAngle.
func (c *CanvasContext) CreateConicGradient(startAngle, x, y float64) *CanvasGradient {
	if !finite(startAngle, x, y) {
		panic("tarve: createConicGradient takes finite numbers")
	}
	return &CanvasGradient{kind: "conic", coords: []float64{startAngle, x, y}}
}

// CreatePattern is a paint that tiles image (any DrawImage source): "repeat" (or ""), "repeat-x",
// "repeat-y" or "no-repeat". A mounted canvas is read back as it is now.
func (c *CanvasContext) CreatePattern(image any, repetition string) *CanvasPattern {
	source := c.imageSource(image)
	if repetition == "" {
		repetition = "repeat"
	}
	repeat, ok := repetitions[repetition]
	if !ok {
		panic("tarve: createPattern: invalid repetition " + strconv.Quote(repetition))
	}
	if source.canvas != "" && c.host != nil {
		source = c.canvasPixels(source.canvas)
	}
	return &CanvasPattern{matrix: identityMatrix, source: source, repetition: repeat}
}

func (c *CanvasContext) markChanged() {
	if c.changed {
		return
	}
	c.changed = true
	if c.onChange != nil {
		c.onChange()
	}
}

func (c *CanvasContext) syncTransform() {
	if c.st.transform == c.listTransform {
		return
	}
	c.markChanged()
	c.list.u(opTransform)
	for _, v := range c.st.transform {
		c.list.f(v)
	}
	c.listTransform = c.st.transform
}

func (c *CanvasContext) syncComposite() {
	if c.st.composite == c.listComposite {
		return
	}
	c.markChanged()
	c.list.u(opComposite | uint32(c.st.composite)<<8)
	c.listComposite = c.st.composite
}

func (c *CanvasContext) syncEffects() {
	s := &c.st
	shows := s.shadowRGBA>>24 != 0 && (s.shadowBlur > 0 || s.shadowOffsetX != 0 || s.shadowOffsetY != 0)
	shadow := [4]float64{}
	if shows {
		shadow = [4]float64{float64(s.shadowRGBA), s.shadowBlur, s.shadowOffsetX, s.shadowOffsetY}
	}
	if shadow != c.listShadow {
		c.markChanged()
		c.list.u(opShadow)
		c.list.u(uint32(shadow[0]))
		c.list.f(shadow[1])
		c.list.f(shadow[2])
		c.list.f(shadow[3])
		c.listShadow = shadow
	}
	if !sameWords(s.filterWords, c.listFilter) {
		c.markChanged()
		c.list.u(opFilter)
		if s.filterWords != nil {
			c.list.w = append(c.list.w, s.filterWords...)
		} else {
			c.list.u(0)
		}
		c.listFilter = s.filterWords
	}
}

// sameWords is identity of two parsed filters (filterWords caches them by value, as canvas.ts does).
func sameWords(a, b []uint32) bool {
	if a == nil || b == nil {
		return a == nil && b == nil
	}
	return len(a) == len(b) && &a[0] == &b[0]
}

func (c *CanvasContext) sampling(source canvasImageSource) uint32 {
	mode := uint32(samplingUnsmoothed)
	if c.st.imageSmoothingEnabled {
		mode = smoothing[c.st.imageSmoothingQuality]
	}
	if source.decoded {
		mode |= samplingDecoded
	}
	return mode
}

func (c *CanvasContext) writePaint(paint any) {
	alpha := c.st.globalAlpha
	switch p := paint.(type) {
	case uint32:
		c.list.u(0)
		c.list.u(withAlpha(p, alpha))
	case *CanvasPattern:
		c.list.u(paintPattern)
		c.list.u(uint32(c.imageIndexOf(p.source)))
		c.list.u(p.repetition | c.sampling(p.source)<<8)
		for _, v := range p.matrix {
			c.list.f(v)
		}
		c.list.f(alpha)
	case *CanvasGradient:
		c.list.u(gradientKinds[p.kind])
		for _, v := range p.coords {
			c.list.f(v)
		}
		c.list.f(alpha)
		c.list.u(uint32(len(p.colours)))
		for _, stop := range p.colours {
			c.list.f(stop.offset)
			c.list.u(stop.rgba)
		}
	}
}

func (c *CanvasContext) writePath(w *words) {
	c.list.u(uint32(len(w.w)))
	c.list.w = append(c.list.w, w.w...)
}

func (c *CanvasContext) fillPath(w *words, rule uint32) {
	paint := c.st.fillPaint
	if len(w.w) == 0 {
		return
	}
	// An opaque fill over the whole canvas hides every pixel under it (and its shadow): the list
	// starts over from a cleared bitmap, as for a full ClearRect. A filter may show them.
	if rgba, solid := paint.(uint32); solid && c.st.composite == 0 && len(c.st.clip) == 0 && c.st.filterWords == nil &&
		len(c.list.w) > canvasHeaderWords && withAlpha(rgba, c.st.globalAlpha)>>24 == 255 {
		if quad, ok := convexQuad(w); ok && c.holdsCanvas(quad[:]) {
			c.restart(true)
		}
	}
	if _, solid := paint.(uint32); !solid {
		c.syncTransform()
	}
	c.syncComposite()
	c.syncClip()
	c.syncEffects()
	c.markChanged()
	c.list.u(opFill | rule<<8)
	c.writePaint(paint)
	c.writePath(w)
}

func (c *CanvasContext) strokePath(w *words) {
	s := &c.st
	if len(w.w) == 0 {
		return
	}
	c.syncTransform()
	c.syncComposite()
	c.syncClip()
	c.syncEffects()
	c.markChanged()
	c.list.u(opStroke | lineCaps[s.lineCap]<<8 | lineJoins[s.lineJoin]<<16)
	c.writePaint(s.strokePaint)
	c.list.f(s.lineWidth)
	c.list.f(s.miterLimit)
	c.list.f(s.lineDashOffset)
	c.list.u(uint32(len(s.lineDash)))
	for _, d := range s.lineDash {
		c.list.f(d)
	}
	c.writePath(w)
}

// Fill fills the current path with rule ("nonzero" when empty).
func (c *CanvasContext) Fill(rule ...string) { c.fillPath(&c.path, fillRuleCode(first(rule))) }

// FillPath fills path through the transform.
func (c *CanvasContext) FillPath(path *Path2D, rule ...string) {
	c.fillPath(c.placed(path), fillRuleCode(first(rule)))
}

// Stroke strokes the current path, or path through the transform.
func (c *CanvasContext) Stroke(path ...*Path2D) {
	if len(path) > 0 && path[0] != nil {
		c.strokePath(c.placed(path[0]))
		return
	}
	c.strokePath(&c.path)
}

// Clip narrows the clip region to where the current path (or path through the transform) and the
// clip so far both hold; Save and Restore keep and give it back.
func (c *CanvasContext) Clip(rule ...string) { c.clip(&c.path, fillRuleCode(first(rule))) }

// ClipPath narrows the clip region to path through the transform.
func (c *CanvasContext) ClipPath(path *Path2D, rule ...string) {
	c.clip(c.placed(path), fillRuleCode(first(rule)))
}

func (c *CanvasContext) clip(w *words, rule uint32) {
	if _, ok := invertMatrix(c.st.transform); !ok {
		return
	}
	c.st.clip = append(slices.Clip(c.st.clip), &canvasClip{words: append([]uint32(nil), w.w...), rule: rule})
}

// IsPointInPath is whether the point (canvas space) is in the area the current path encloses under
// rule; open subpaths count as closed and a point on the path is in it.
func (c *CanvasContext) IsPointInPath(x, y float64, rule ...string) bool {
	r := fillRuleCode(first(rule))
	if _, ok := c.userPoint(x, y); !ok {
		return false
	}
	return fillContains(&c.path, identityMatrix, fround(x), fround(y), r)
}

// IsPointInPath2D is IsPointInPath of path, which stays in user space while the point goes there.
func (c *CanvasContext) IsPointInPath2D(path *Path2D, x, y float64, rule ...string) bool {
	r := fillRuleCode(first(rule))
	user, ok := c.userPoint(x, y)
	if !ok {
		return false
	}
	return fillContains(&path.path, identityMatrix, user[0], user[1], r)
}

// IsPointInStroke is whether the point (canvas space) is in what Stroke would paint of the current
// path (or path) with the line style now.
func (c *CanvasContext) IsPointInStroke(x, y float64, path ...*Path2D) bool {
	user, ok := c.userPoint(x, y)
	if !ok {
		return false
	}
	s := &c.st
	m := s.transform
	p := pen{width: s.lineWidth, cap: s.lineCap, join: s.lineJoin, miterLimit: s.miterLimit, dash: s.lineDash, dashOffset: s.lineDashOffset}
	tolerance := hitTolerance / math.Max(math.Hypot(m[0], m[1]), math.Hypot(m[2], m[3]))
	if len(path) > 0 && path[0] != nil {
		return strokeContains(&path[0].path, identityMatrix, user[0], user[1], p, tolerance)
	}
	// The pen is in user space: the current path goes back there.
	toUser, _ := invertMatrix(m)
	return strokeContains(&c.path, toUser, user[0], user[1], p, tolerance)
}

func (c *CanvasContext) userPoint(x, y float64) ([2]float64, bool) {
	if !finite(x, y) {
		return [2]float64{}, false
	}
	inv, ok := invertMatrix(c.st.transform)
	if !ok {
		return [2]float64{}, false
	}
	px, py := fround(x), fround(y)
	return [2]float64{inv[0]*px + inv[2]*py + inv[4], inv[1]*px + inv[3]*py + inv[5]}, true
}

func (c *CanvasContext) placed(path *Path2D) *words {
	if path == nil {
		panic("tarve: the path is not a Path2D")
	}
	c.placedPath.w = c.placedPath.w[:0]
	return appendPlaced(&path.path, c.st.transform, &c.placedPath)
}

func (c *CanvasContext) syncClip() {
	now, held := c.st.clip, c.listClip
	kept := 0
	for kept < len(now) && kept < len(held) && now[kept] == held[kept] {
		kept++
	}
	if kept == len(now) && kept == len(held) {
		return
	}
	if len(held) > kept {
		c.markChanged()
		c.list.u(opUnclip)
		c.list.u(uint32(len(held) - kept))
	}
	for _, clip := range now[kept:] {
		c.markChanged()
		c.list.u(opClip | clip.rule<<8)
		c.list.u(uint32(len(clip.words)))
		c.list.w = append(c.list.w, clip.words...)
	}
	c.listClip = now
}

func (c *CanvasContext) rectWords(x, y, w, h float64) (*words, bool) {
	if !finite(x, y, w, h) {
		return nil, false
	}
	m := c.st.transform
	x1, y1 := x+w, y+h
	r := &words{}
	r.u(verbMove)
	r.f(m[0]*x + m[2]*y + m[4])
	r.f(m[1]*x + m[3]*y + m[5])
	r.u(verbLine)
	r.f(m[0]*x1 + m[2]*y + m[4])
	r.f(m[1]*x1 + m[3]*y + m[5])
	r.u(verbLine)
	r.f(m[0]*x1 + m[2]*y1 + m[4])
	r.f(m[1]*x1 + m[3]*y1 + m[5])
	r.u(verbLine)
	r.f(m[0]*x + m[2]*y1 + m[4])
	r.f(m[1]*x + m[3]*y1 + m[5])
	r.u(verbClose)
	return r, true
}

func (c *CanvasContext) FillRect(x, y, w, h float64) {
	if w == 0 || h == 0 {
		return
	}
	if r, ok := c.rectWords(x, y, w, h); ok {
		c.fillPath(r, 0)
	}
}

func (c *CanvasContext) StrokeRect(x, y, w, h float64) {
	if r, ok := c.rectWords(x, y, w, h); ok {
		c.strokePath(r)
	}
}

// ClearRect clears the bitmap's pixels in the rectangle (in any transform) to transparent black.
func (c *CanvasContext) ClearRect(x, y, w, h float64) {
	if !finite(x, y, w, h) || w == 0 || h == 0 {
		return
	}
	m := c.st.transform
	quad := [8]float64{x, y, x + w, y, x + w, y + h, x, y + h}
	for i := 0; i < 8; i += 2 {
		px, py := quad[i], quad[i+1]
		quad[i] = m[0]*px + m[2]*py + m[4]
		quad[i+1] = m[1]*px + m[3]*py + m[5]
	}
	// A transform that flattens the plane clears nothing.
	if !(math.Abs((quad[2]-quad[0])*(quad[7]-quad[1])-(quad[3]-quad[1])*(quad[6]-quad[0])) > 1e-12) {
		return
	}
	// All of it: what the list held is cleared too, so it starts over from a cleared bitmap.
	if len(c.st.clip) == 0 && c.holdsCanvas(quad[:]) {
		c.restart(true)
		c.markChanged()
		return
	}
	c.syncClip()
	c.markChanged()
	c.list.u(opClear)
	for _, v := range quad {
		c.list.f(v)
	}
}

func (c *CanvasContext) holdsCanvas(quad []float64) bool {
	const eps = 1e-6
	w, h := float64(c.width), float64(c.height)
	return quadHolds(quad, eps, eps, 0) && quadHolds(quad, w-eps, eps, 0) && quadHolds(quad, w-eps, h-eps, 0) && quadHolds(quad, eps, h-eps, 0)
}

// restart empties the list: its header (clears: the list starts by clearing the bitmap), the
// identity transform, no images.
func (c *CanvasContext) restart(clears bool) {
	flags := uint32(0)
	if clears {
		flags |= canvasClears
	}
	if !c.attributes.Alpha {
		flags |= canvasOpaque
	}
	c.list.w = append(c.list.w[:0], canvasMagic, canvasVersion, uint32(c.width), uint32(c.height), flags)
	c.listTransform = identityMatrix
	c.listClip = nil
	c.listTextStyle = plainTextStyle
	c.listComposite = 0
	c.listShadow = [4]float64{}
	c.listFilter = nil
	c.images = nil
	clear(c.imageIndex)
}

func (c *CanvasContext) text(text string, x, y float64, maxWidth *float64, stroke bool) {
	if !finite(x, y) || (maxWidth != nil && !(*maxWidth > 0 && finite(*maxWidth))) {
		return
	}
	s := &c.st
	style := s.fillPaint
	if stroke {
		style = s.strokePaint
	}
	// Text takes a gradient's first stop; a pattern paints the glyphs (TEXT_PAINT).
	colour := uint32(0xff000000)
	switch p := style.(type) {
	case uint32:
		colour = p
	case *CanvasGradient:
		colour = 0
		if len(p.colours) > 0 {
			colour = p.colours[0].rgba
		}
	}
	content := strings.Map(func(r rune) rune {
		if r == '\t' || r == '\n' || r == '\f' || r == '\r' {
			return ' '
		}
		return r
	}, text)
	if content == "" {
		return
	}
	c.syncTransform()
	c.syncComposite()
	c.syncClip()
	c.syncEffects()
	if p, ok := style.(*CanvasPattern); ok {
		c.markChanged()
		c.list.u(opTextPaint)
		c.writePaint(p)
	}
	c.syncTextStyle()
	font := s.fontSpec
	flags := uint32(0)
	if stroke {
		flags |= textStroke
	}
	if maxWidth != nil {
		flags |= textMaxWidth
	}
	if font.italic {
		flags |= textItalic
	}
	c.markChanged()
	c.list.u(opText | textAligns[s.textAlign]<<8 | baselines[s.textBaseline]<<16 | flags<<24)
	c.list.u(withAlpha(colour, s.globalAlpha))
	c.list.f(x)
	c.list.f(y)
	c.list.f(font.size)
	c.list.f(font.weight)
	if maxWidth != nil {
		c.list.f(*maxWidth)
	} else {
		c.list.f(0)
	}
	c.list.f(s.lineWidth)
	c.writeString(font.family)
	c.writeString(content)
}

// writeString writes a string: its UTF-8 length, then its bytes padded with zeros to a word.
func (c *CanvasContext) writeString(text string) {
	c.list.u(uint32(len(text)))
	b := []byte(text)
	for len(b)%4 != 0 {
		b = append(b, 0)
	}
	for i := 0; i < len(b); i += 4 {
		c.list.u(binary.LittleEndian.Uint32(b[i:]))
	}
}

// textStyle is the text state as a TEXT_STYLE op sets it, spacing resolved in the current font.
func (c *CanvasContext) textStyle() [4]float64 {
	s := &c.st
	flags := uint32(0)
	if s.direction == "rtl" {
		flags |= textStyleRTL
	}
	if s.fontKerning == "none" {
		flags |= textStyleNoKerning
	}
	if s.textRendering == "optimizeSpeed" {
		flags |= textStyleSpeed
	}
	return [4]float64{float64(flags | variantCaps[s.fontVariantCaps]<<8), lengthPx(s.letterSpacingLength, s.fontSpec),
		lengthPx(s.wordSpacingLength, s.fontSpec), stretches[s.fontStretch]}
}

func (c *CanvasContext) syncTextStyle() {
	style := c.textStyle()
	if style == c.listTextStyle {
		return
	}
	c.markChanged()
	c.list.u(opTextStyle | uint32(style[0])<<8)
	c.list.f(style[1])
	c.list.f(style[2])
	c.list.f(style[3])
	c.listTextStyle = style
}

// FillText and StrokeText draw text at (x, y); maxWidth (when given, positive) narrows it to fit.
func (c *CanvasContext) FillText(text string, x, y float64, maxWidth ...float64) {
	c.text(text, x, y, firstFloat(maxWidth), false)
}
func (c *CanvasContext) StrokeText(text string, x, y float64, maxWidth ...float64) {
	c.text(text, x, y, firstFloat(maxWidth), true)
}

// MeasureText is the text's advance and ink box in the current font, text state, TextAlign and
// TextBaseline, shaped natively (it needs the native library).
func (c *CanvasContext) MeasureText(text string) TextMetrics {
	s := &c.st
	content := strings.Map(func(r rune) rune {
		if r == '\t' || r == '\n' || r == '\f' || r == '\r' {
			return ' '
		}
		return r
	}, text)
	m := measureNative(s.fontSpec, content, c.textStyle())
	width, left, right, inkAscent, inkDescent, ascent, descent := m[0], m[1], m[2], m[3], m[4], m[5], m[6]
	rtl, align := s.direction == "rtl", s.textAlign
	alignX := 0.0
	switch {
	case align == "right" || (align == "end" && !rtl) || (align == "start" && rtl):
		alignX = -width
	case align == "center":
		alignX = -width / 2
	}
	shift := baselineShift(s.textBaseline, ascent, descent, s.fontSpec.size)
	emAscent, emDescent := emBox(ascent, descent, s.fontSpec.size)
	return TextMetrics{Width: width, ActualBoundingBoxLeft: -(alignX + left), ActualBoundingBoxRight: alignX + right,
		ActualBoundingBoxAscent: inkAscent + shift, ActualBoundingBoxDescent: inkDescent - shift,
		FontBoundingBoxAscent: ascent + shift, FontBoundingBoxDescent: descent - shift,
		EmHeightAscent: emAscent + shift, EmHeightDescent: emDescent - shift}
}

// DrawImage draws image at (dx, dy): args are dx, dy; dx, dy, dw, dh; or sx, sy, sw, sh, dx, dy,
// dw, dh. image is a path or URL (string), an encoded image file ([]byte), ImageRGBA, or a mounted
// canvas (CanvasController or its *CanvasContext), drawn from its bitmap as it is now.
func (c *CanvasContext) DrawImage(image any, args ...float64) {
	if len(args) != 2 && len(args) != 4 && len(args) != 8 {
		panic("tarve: drawImage takes 3, 5 or 9 arguments")
	}
	if !finite(args...) {
		return
	}
	source := c.imageSource(image)
	canvas := source.canvas
	// A canvas is drawn as its bitmap is now: its calls so far go first, and so do this list's.
	if canvas != "" && c.host != nil {
		c.host.commitCanvas(canvas)
	}
	index := c.imageIndexOf(source)
	c.syncTransform()
	c.syncComposite()
	c.syncClip()
	c.syncEffects()
	flags := uint32(0)
	switch len(args) {
	case 8:
		flags = imageSourceFlag | imageSizeFlag
	case 4:
		flags = imageSizeFlag
	}
	c.markChanged()
	c.list.u(opImage | flags<<8 | c.sampling(source)<<16)
	c.list.u(uint32(index))
	c.list.f(c.st.globalAlpha)
	dest := args
	if len(args) == 8 {
		dest = args[4:]
	}
	c.list.f(dest[0])
	c.list.f(dest[1])
	for i := 2; i < 4; i++ {
		if i < len(dest) {
			c.list.f(dest[i])
		} else {
			c.list.f(0)
		}
	}
	for i := 0; i < 4; i++ {
		if len(args) == 8 {
			c.list.f(args[i])
		} else {
			c.list.f(0)
		}
	}
	// Drawn before the source draws again.
	if canvas != "" && c.canvasID != "" && c.host != nil {
		c.host.commitCanvas(c.canvasID)
	}
}

// CreateImageData is width×height transparent pixels.
func (c *CanvasContext) CreateImageData(width, height int) *ImageData {
	if width < 0 {
		width = -width
	}
	if height < 0 {
		height = -height
	}
	return NewImageData(width, height)
}

// PutImageData replaces the pixels under imageData (or its dirty rect x, y, width, height),
// untransformed and unblended.
func (c *CanvasContext) PutImageData(imageData *ImageData, dx, dy float64, dirty ...float64) {
	dirtyX, dirtyY, dirtyW, dirtyH := 0.0, 0.0, float64(imageData.Width), float64(imageData.Height)
	if len(dirty) == 4 {
		dirtyX, dirtyY, dirtyW, dirtyH = dirty[0], dirty[1], dirty[2], dirty[3]
	} else if len(dirty) != 0 {
		panic("tarve: putImageData takes a dirty rect of 4 numbers")
	}
	if !finite(dx, dy, dirtyX, dirtyY, dirtyW, dirtyH) {
		return
	}
	ix, iy := int(math.Trunc(dx)), int(math.Trunc(dy))
	x0, y0 := int(math.Trunc(dirtyX)), int(math.Trunc(dirtyY))
	x1, y1 := x0+int(math.Trunc(dirtyW)), y0+int(math.Trunc(dirtyH))
	if x1 < x0 {
		x0, x1 = x1, x0
	}
	if y1 < y0 {
		y0, y1 = y1, y0
	}
	x0, y0 = max(x0, 0, -ix), max(y0, 0, -iy)
	x1, y1 = min(x1, imageData.Width, c.width-ix), min(y1, imageData.Height, c.height-iy)
	if x1 <= x0 || y1 <= y0 {
		return
	}
	width, height := x1-x0, y1-y0
	c.markChanged()
	c.list.u(opPixels)
	c.list.u(uint32(int32(ix + x0)))
	c.list.u(uint32(int32(iy + y0)))
	c.list.u(uint32(width))
	c.list.u(uint32(height))
	for row := 0; row < height; row++ {
		from := ((y0+row)*imageData.Width + x0) * 4
		for i := 0; i < width*4; i += 4 {
			c.list.u(binary.LittleEndian.Uint32(imageData.Data[from+i:]))
		}
	}
}

// GetImageData is the bitmap's pixels in the rect (a negative width or height reaches left or up),
// straight alpha, transparent black outside the bitmap; the calls made so far are drawn first. A
// mounted canvas's context has a bitmap to read; an onDraw context has none.
func (c *CanvasContext) GetImageData(sx, sy, sw, sh float64) (*ImageData, error) {
	if !finite(sx, sy, sw, sh) {
		panic("tarve: getImageData takes finite numbers")
	}
	x, y, width, height := int(math.Trunc(sx)), int(math.Trunc(sy)), int(math.Trunc(sw)), int(math.Trunc(sh))
	if width == 0 || height == 0 {
		panic("tarve: getImageData: the width and height must not be zero")
	}
	if width < 0 {
		x, width = x+width, -width
	}
	if height < 0 {
		y, height = y+height, -height
	}
	if width > maxCanvasSide || height > maxCanvasSide {
		panic(fmt.Sprintf("tarve: getImageData: %d×%d is too large", width, height))
	}
	if c.host == nil {
		return nil, errors.New(`tarve: getImageData reads a mounted canvas: draw through App.Canvas(id).GetContext()`)
	}
	rgba, err := c.host.readCanvas(c.canvasID, x, y, width, height)
	if err != nil {
		return nil, err
	}
	return &ImageData{Width: width, Height: height, Data: rgba}, nil
}

func (c *CanvasContext) listBytes() []byte {
	b := make([]byte, len(c.list.w)*4)
	for i, w := range c.list.w {
		binary.LittleEndian.PutUint32(b[i*4:], w)
	}
	return b
}

// payload is the calls so far as a node's canvas prop.
func (c *CanvasContext) payload() S {
	return canvasList(base64.StdEncoding.EncodeToString(c.listBytes()), c.images)
}

func canvasList(list any, images []S) S {
	out := S{"list": list}
	if len(images) > 0 {
		items := make([]any, len(images))
		for i, image := range images {
			items[i] = image
		}
		out["images"] = items
	}
	return out
}

// takeChange is the calls since the last take, to draw on the bitmap (its bytes and images), or
// ok false when there are none, or when they clear it and draw what the last list taken did (a
// static canvas redrawn each frame sends nothing). The next call starts a new list.
func (c *CanvasContext) takeChange() (list []byte, images []S, ok bool) {
	if !c.changed {
		return nil, nil, false
	}
	c.changed = false
	clears := c.list.w[4]&canvasClears != 0
	last := c.committed
	if !(clears && last != nil && slices.Equal(last.bytes, c.list.w) && sameValue(imagesAny(last.images), imagesAny(c.images))) {
		// Only a list that clears the bitmap draws the same pixels again from the same calls.
		c.committed = nil
		if clears {
			c.committed = &takenList{bytes: slices.Clone(c.list.w), images: c.images}
		}
		list, images, ok = c.listBytes(), c.images, true
	}
	c.images = nil
	c.restart(false)
	return list, images, ok
}

func imagesAny(images []S) []any {
	out := make([]any, len(images))
	for i, image := range images {
		out[i] = image
	}
	return out
}

// forgetTaken: native drew another list on the bitmap (a render sent the element's own), so the
// next clearing list goes even if it is the one taken last.
func (c *CanvasContext) forgetTaken() { c.committed = nil }

// imageSource is a DrawImage or CreatePattern source as a list names it.
func (c *CanvasContext) imageSource(image any) canvasImageSource {
	switch v := image.(type) {
	case CanvasController:
		return canvasImageSource{key: "canvas:" + v.ID, canvas: v.ID, image: S{"canvas": v.ID}}
	case *CanvasContext:
		if v == nil || v.canvasID == "" {
			panic("tarve: drawImage draws a mounted canvas: its App.Canvas(id) or that context")
		}
		return canvasImageSource{key: "canvas:" + v.canvasID, canvas: v.canvasID, image: S{"canvas": v.canvasID}}
	case string:
		if v == "" {
			panic("tarve: Image src must not be empty")
		}
		if strings.HasPrefix(v, "data:") {
			return encodedSource(dataURLBytes(v))
		}
		return canvasImageSource{key: "path:" + v, image: S{"path": nativeAssetPath(v)}, decoded: true}
	case []byte:
		return encodedSource(v, "")
	case ImageRGBA:
		if v.Width <= 0 || v.Height <= 0 || len(v.RGBA) != v.Width*v.Height*4 {
			panic(fmt.Sprintf("tarve: RGBA image requires exactly %d bytes for %dx%d", v.Width*v.Height*4, v.Width, v.Height))
		}
		suffix := "s"
		if v.Premultiplied {
			suffix = "p"
		}
		key := contentKey("rgba", v.RGBA) + ":" + strconv.Itoa(v.Width) + "x" + strconv.Itoa(v.Height) + ":" + suffix
		image := S{"kind": "rgba", "key": key, "data": base64.StdEncoding.EncodeToString(v.RGBA), "width": v.Width, "height": v.Height}
		if v.Premultiplied {
			image["premultiplied"] = true
		}
		return canvasImageSource{key: key, image: S{"image": image}}
	}
	panic(fmt.Sprintf("tarve: %T is not a canvas image source", image))
}

func encodedSource(bytes []byte, mediaType string) canvasImageSource {
	if len(bytes) == 0 {
		panic("tarve: image bytes must not be empty")
	}
	key := contentKey("encoded", bytes)
	if mediaType != "" {
		key += ":" + mediaType
	}
	image := S{"kind": "encoded", "key": key, "data": base64.StdEncoding.EncodeToString(bytes)}
	if mediaType != "" {
		image["mediaType"] = mediaType
	}
	return canvasImageSource{key: key, image: S{"image": image}, decoded: true}
}

func contentKey(prefix string, bytes []byte) string {
	sum := sha256.Sum256(bytes)
	return prefix + ":" + hex.EncodeToString(sum[:])[:32]
}

// dataURLBytes is a data: URL's bytes and media type.
func dataURLBytes(value string) ([]byte, string) {
	comma := strings.IndexByte(value, ',')
	if comma < 5 {
		panic("tarve: invalid image data URL")
	}
	parts := strings.Split(value[5:comma], ";")
	payload := value[comma+1:]
	isBase64 := false
	for _, part := range parts[1:] {
		isBase64 = isBase64 || strings.EqualFold(part, "base64")
	}
	if isBase64 {
		b, err := base64.StdEncoding.DecodeString(strings.Join(strings.Fields(payload), ""))
		if err != nil {
			panic("tarve: invalid image data URL: " + err.Error())
		}
		return b, parts[0]
	}
	decoded, err := url.PathUnescape(payload)
	if err != nil {
		panic("tarve: invalid image data URL: " + err.Error())
	}
	return []byte(decoded), parts[0]
}

// canvasPixels is the mounted canvas id as an image of its pixels now, read back from its app.
func (c *CanvasContext) canvasPixels(id string) canvasImageSource {
	context := c.host.Canvas(id).GetContext()
	if context.width == 0 || context.height == 0 {
		panic("tarve: the image is an empty canvas")
	}
	rgba, err := c.host.readCanvas(id, 0, 0, context.width, context.height)
	if err != nil {
		panic(err)
	}
	return c.imageSource(ImageRGBA{RGBA: rgba, Width: context.width, Height: context.height})
}

// imageIndexOf is the index of source in the list's images: each source is named once per list.
func (c *CanvasContext) imageIndexOf(source canvasImageSource) int {
	if index, ok := c.imageIndex[source.key]; ok {
		return index
	}
	c.images = append(c.images, source.image)
	index := len(c.images) - 1
	c.imageIndex[source.key] = index
	return index
}

func first(values []string) string {
	if len(values) > 0 {
		return values[0]
	}
	return ""
}

func firstFloat(values []float64) *float64 {
	if len(values) > 0 {
		return &values[0]
	}
	return nil
}

func quadHolds(quad []float64, px, py, tolerance float64) bool {
	s := 0.0
	for i := 0; i < 8; i += 2 {
		ax, ay, bx, by := quad[i], quad[i+1], quad[(i+2)%8], quad[(i+3)%8]
		length := math.Hypot(bx-ax, by-ay)
		if length == 0 {
			continue
		}
		side := ((bx-ax)*(py-ay) - (by-ay)*(px-ax)) / length
		if math.Abs(side) <= tolerance {
			continue
		}
		if s == 0 {
			s = sign(side)
		} else if sign(side) != s {
			return false
		}
	}
	return true
}

// convexQuad is the corners of a path that is one convex quad (moveTo, three lineTo, closePath).
func convexQuad(w *words) ([8]float64, bool) {
	u := w.w
	if len(u) != 13 || u[0] != verbMove || u[3] != verbLine || u[6] != verbLine || u[9] != verbLine || u[12] != verbClose {
		return [8]float64{}, false
	}
	quad := [8]float64{w.at(1), w.at(2), w.at(4), w.at(5), w.at(7), w.at(8), w.at(10), w.at(11)}
	s := 0.0
	for i := 0; i < 8; i += 2 {
		ax, ay := quad[(i+2)%8]-quad[i], quad[(i+3)%8]-quad[i+1]
		bx, by := quad[(i+4)%8]-quad[(i+2)%8], quad[(i+5)%8]-quad[(i+3)%8]
		turn := sign(ax*by - ay*bx)
		if turn == 0 || (s != 0 && turn != s) {
			return quad, false
		}
		s = turn
	}
	return quad, true
}

var fontPattern = regexp.MustCompile(`(?i)^\s*((?:[a-z0-9-]+\s+)*?)([\d.]+)px(?:/[\d.]+\w*)?\s+(.+?)\s*$`)
var fontWeightNumber = regexp.MustCompile(`^[1-9]00$`)
var fontCache sync.Map

// parseFontSpec is the font a font value sets, with its whole family list; ok false when it is not one.
func parseFontSpec(font string) (fontSpec, bool) {
	if v, ok := fontCache.Load(font); ok {
		spec, _ := v.(*fontSpec)
		if spec == nil {
			return fontSpec{}, false
		}
		return *spec, true
	}
	spec, weight, ok := fontParts(font)
	if ok && spec.size > 0 && spec.size <= 10_000 {
		spec.weight = 400
		if weight > 0 {
			spec.weight = weight
		}
		fontCache.Store(font, &spec)
		return spec, true
	}
	fontCache.Store(font, (*fontSpec)(nil))
	return fontSpec{}, false
}

func fontParts(font string) (spec fontSpec, weight float64, ok bool) {
	m := fontPattern.FindStringSubmatch(font)
	if m == nil {
		return spec, 0, false
	}
	size, _ := strconv.ParseFloat(m[2], 64)
	spec = fontSpec{size: size, family: m[3], stretch: "normal"}
	words := strings.Fields(m[1])
	if len(words) > 4 {
		return spec, 0, false
	}
	seen := map[string]bool{}
	for _, word := range words {
		word = strings.ToLower(word)
		var kind string
		switch {
		case word == "normal":
			continue
		case word == "italic" || word == "oblique":
			kind, spec.italic = "style", true
		case word == "small-caps":
			kind, spec.smallCaps = "variant", true
		case word == "bold" || word == "bolder" || word == "lighter" || fontWeightNumber.MatchString(word):
			kind = "weight"
			switch word {
			case "bold", "bolder":
				weight = 700
			case "lighter":
				weight = 300
			default:
				weight, _ = strconv.ParseFloat(word, 64)
			}
		default:
			if _, stretch := stretches[word]; !stretch {
				return spec, 0, false
			}
			kind, spec.stretch = "stretch", word
		}
		if seen[kind] {
			return spec, 0, false
		}
		seen[kind] = true
	}
	return spec, weight, true
}

// CanvasFont is a canvas font value's parts as a style takes them (parseCanvasFont).
type CanvasFont struct {
	FontStyle  string
	FontWeight float64
	FontSize   float64
	FontFamily string
}

// ParseCanvasFont is a canvas font value as a style's fontStyle, fontWeight, fontSize and first
// fontFamily; 10px sans-serif when it is not a font.
func ParseCanvasFont(font string) CanvasFont {
	spec, weight, ok := fontParts(font)
	if !ok {
		return CanvasFont{FontSize: 10, FontFamily: "sans-serif"}
	}
	out := CanvasFont{FontWeight: weight, FontSize: spec.size}
	if spec.italic {
		out.FontStyle = "italic"
	}
	family := strings.NewReplacer(`"`, "", "'", "").Replace(spec.family)
	out.FontFamily = strings.TrimSpace(strings.Split(family, ",")[0])
	return out
}

// parseCSSLength is a LetterSpacing or WordSpacing value: one CSS dimension token with a length unit.
func parseCSSLength(text string) (cssLength, bool) {
	m := dimensionToken.FindStringSubmatch(text)
	if m == nil {
		return cssLength{}, false
	}
	unit := strings.ToLower(m[2])
	if _, abs := absoluteLengths[unit]; !abs && !relativeLengths[unit] {
		return cssLength{}, false
	}
	v, err := strconv.ParseFloat(m[1], 64)
	value := fround(v)
	if err != nil || !finite(value) {
		return cssLength{}, false
	}
	return cssLength{value, unit}, true
}

// serializeLength is a length as Chromium serializes it: six significant digits, trailing zeros dropped.
func serializeLength(l cssLength) string {
	if l.value == 0 {
		return "0" + l.unit
	}
	return jsToPrecision6(l.value) + l.unit
}

// jsToPrecision6 is JavaScript's toPrecision(6), with trailing zeros dropped from a fixed result.
func jsToPrecision6(v float64) string {
	e := int(math.Floor(math.Log10(math.Abs(v))))
	rounded, _ := strconv.ParseFloat(strconv.FormatFloat(v, 'e', 5, 64), 64)
	if rounded != 0 {
		e = int(math.Floor(math.Log10(math.Abs(rounded))))
	}
	if e < -6 || e >= 6 {
		s := strconv.FormatFloat(v, 'e', 5, 64)
		mantissa, exponent, _ := strings.Cut(s, "e")
		n, _ := strconv.Atoi(exponent)
		if n >= 0 {
			return mantissa + "e+" + strconv.Itoa(n)
		}
		return mantissa + "e-" + strconv.Itoa(-n)
	}
	s := strconv.FormatFloat(v, 'f', max(0, 5-e), 64)
	if strings.Contains(s, ".") {
		s = strings.TrimRight(strings.TrimRight(s, "0"), ".")
	}
	return s
}

// lengthPx is a length in CSS px, font-relative units in font, as the text it spaces draws.
func lengthPx(l cssLength, font fontSpec) float64 {
	if l.value == 0 {
		return 0
	}
	var px float64
	switch l.unit {
	case "em", "rem", "ic", "ric":
		px = l.value * font.size
	case "ex", "rex":
		px = l.value * measureNative(font, "x", plainTextStyle)[3]
	case "ch", "rch":
		px = l.value * measureNative(font, "0", plainTextStyle)[0]
	case "cap", "rcap":
		px = l.value * measureNative(font, "H", plainTextStyle)[3]
	default:
		if unit, ok := absoluteLengths[l.unit]; ok {
			px = l.value * unit
		}
	}
	px = fround(px)
	if !finite(px) {
		return 0
	}
	return px
}

func emBox(ascent, descent, size float64) (float64, float64) {
	extent := ascent + descent
	if extent > 0 {
		return size * ascent / extent, size * descent / extent
	}
	return size, 0
}

func baselineShift(baseline string, ascent, descent, size float64) float64 {
	emAscent, emDescent := emBox(ascent, descent, size)
	switch baseline {
	case "top":
		return -emAscent
	case "hanging":
		return -ascent * 0.8
	case "middle":
		return -(emAscent - emDescent) / 2
	case "ideographic":
		return descent
	case "bottom":
		return emDescent
	}
	return 0
}

var filterCache sync.Map

type parsedFilter struct {
	words []uint32
	ok    bool
}

const filterBlur, filterHueRotate, filterDropShadow = 1, 5, 10

var (
	filterAmounts = map[string]uint32{"brightness": 2, "contrast": 3, "grayscale": 4, "invert": 6, "opacity": 7, "saturate": 8, "sepia": 9}
	filterLengths = map[string]float64{"px": 1, "in": 96, "cm": 96 / 2.54, "mm": 96 / 25.4, "q": 96 / 101.6, "pt": 4.0 / 3, "pc": 16}
	filterAngles  = map[string]float64{"deg": 1, "rad": 180 / math.Pi, "grad": 0.9, "turn": 360}
	filterNumber  = regexp.MustCompile(`(?i)^([+-]?(?:\d+\.?\d*|\.\d+)(?:e[+-]?\d+)?)([a-z%]*)$`)
	filterOpen    = regexp.MustCompile(`(?i)^([a-z-]+)\(`)
)

func filterDimension(token string, units map[string]float64) (float64, bool) {
	m := filterNumber.FindStringSubmatch(token)
	if m == nil {
		return 0, false
	}
	value, _ := strconv.ParseFloat(m[1], 64)
	unit := strings.ToLower(m[2])
	if unit == "" {
		return 0, value == 0
	}
	scale, ok := units[unit]
	return value * scale, ok
}

// filterTokens is s split at the spaces outside parentheses.
func filterTokens(s string) []string {
	var out []string
	depth, start := 0, -1
	for i := 0; i <= len(s); i++ {
		if i == len(s) || (depth == 0 && strings.IndexByte(" \t\n\r\f", s[i]) >= 0) {
			if start >= 0 {
				out = append(out, s[start:i])
			}
			start = -1
			continue
		}
		if start < 0 {
			start = i
		}
		if s[i] == '(' {
			depth++
		} else if s[i] == ')' {
			depth--
		}
	}
	return out
}

// filterWords is a filter value as a FILTER op's payload (a function count, then each function's
// kind and numbers): nil when it filters nothing ("none"), ok false when it is not a filter.
func filterWords(value string) ([]uint32, bool) {
	if v, hit := filterCache.Load(value); hit {
		p := v.(*parsedFilter)
		return p.words, p.ok
	}
	var w words
	count := 0
	rest := strings.TrimSpace(value)
	valid := rest != ""
	if strings.EqualFold(rest, "none") {
		rest = ""
	}
	for valid && rest != "" {
		open := filterOpen.FindStringSubmatch(rest)
		end := -1
		start := len(rest)
		if open != nil {
			start = len(open[0])
		}
		for i, depth := start, 1; i < len(rest); i++ {
			if rest[i] == '(' {
				depth++
			} else if rest[i] == ')' {
				if depth--; depth == 0 {
					end = i
					break
				}
			}
		}
		if open == nil || end < 0 {
			valid = false
			break
		}
		name, args := strings.ToLower(open[1]), filterTokens(rest[len(open[0]):end])
		rest = strings.TrimLeft(rest[end+1:], " \t\n\r\f")
		switch {
		case name == "url":
			continue
		case name == "blur" || name == "hue-rotate":
			units := filterAngles
			if name == "blur" {
				units = filterLengths
			}
			amount, ok := 0.0, true
			if len(args) > 0 {
				amount, ok = filterDimension(args[0], units)
			}
			if len(args) > 1 || !ok || (name == "blur" && amount < 0) {
				valid = false
			} else {
				code := uint32(filterHueRotate)
				if name == "blur" {
					code = filterBlur
				}
				w.u(code)
				w.f(amount)
			}
		case filterAmounts[name] != 0:
			amount := 1.0
			if len(args) == 1 {
				m := filterNumber.FindStringSubmatch(args[0])
				amount = math.NaN()
				if m != nil && (m[2] == "" || m[2] == "%") {
					amount, _ = strconv.ParseFloat(m[1], 64)
					if m[2] == "%" {
						amount /= 100
					}
				}
			}
			if len(args) > 1 || !(amount >= 0) {
				valid = false
			} else {
				w.u(filterAmounts[name])
				w.f(amount)
			}
		case name == "drop-shadow":
			// <color>? && <length>{2,3}: the colour before or after the lengths; black without one.
			var lengths []float64
			colourAt, colours := -1, 0
			for i, token := range args {
				if v, ok := filterDimension(token, filterLengths); ok {
					lengths = append(lengths, v)
				} else {
					colours++
					if colourAt < 0 {
						colourAt = i
					}
				}
			}
			rgba, ok := uint32(0xff000000), true
			if colourAt >= 0 {
				rgba, ok = rgbaOf(args[colourAt])
			}
			blur := 0.0
			if len(lengths) == 3 {
				blur = lengths[2]
			}
			if colours > 1 || (colourAt >= 0 && colourAt != 0 && colourAt != len(args)-1) || !ok || len(lengths) < 2 || len(lengths) > 3 || blur < 0 {
				valid = false
			} else {
				w.u(filterDropShadow)
				w.f(lengths[0])
				w.f(lengths[1])
				w.f(blur)
				w.u(rgba)
			}
		default:
			valid = false
		}
		if !valid {
			break
		}
		count++
	}
	parsed := &parsedFilter{ok: valid}
	if valid && count > 0 {
		parsed.words = append([]uint32{uint32(count)}, w.w...)
	}
	filterCache.Store(value, parsed)
	return parsed.words, parsed.ok
}

// canvasNative holds the native library's canvas entry points, opened on first use apart from any
// app (canvas text measuring and file encoding), as canvas.ts opens its own.
var canvasNative struct {
	once                        sync.Once
	err                         error
	measure, encoded, lastError uintptr
	encode                      func(rgba unsafe.Pointer, length, width, height uint32, kind unsafe.Pointer, kindLength uint32, quality float64) int32
}

func canvasLibrary() error {
	canvasNative.once.Do(func() {
		path, err := LibraryPath()
		if err != nil {
			canvasNative.err = err
			return
		}
		handle, err := dlopen(path)
		if err != nil {
			canvasNative.err = err
			return
		}
		if canvasNative.measure, err = dlsym(handle, "tarve_canvas_measure_text"); err != nil {
			canvasNative.err = err
			return
		}
		if canvasNative.lastError, err = dlsym(handle, "tarve_last_error"); err != nil {
			canvasNative.err = err
			return
		}
		encode, err := dlsym(handle, "tarve_canvas_encode")
		if err == nil {
			canvasNative.encoded, err = dlsym(handle, "tarve_canvas_encoded")
		}
		if err != nil {
			canvasNative.err = err
			return
		}
		purego.RegisterFunc(&canvasNative.encode, encode)
	})
	return canvasNative.err
}

func canvasNativeError() error {
	buf := make([]byte, 4096)
	r, _, _ := purego.SyscallN(canvasNative.lastError, uintptr(unsafe.Pointer(&buf[0])), uintptr(len(buf)))
	if n := int32(uint32(r)); n > 0 {
		return errors.New(string(buf[:n]))
	}
	return errors.New("tarve: native canvas call failed")
}

var measureCache sync.Map

// measureNative is raw metrics from native: advance, ink left/right, ink ascent/descent, font
// ascent/descent.
func measureNative(font fontSpec, text string, style [4]float64) [7]float64 {
	italic := 0
	if font.italic {
		italic = 1
	}
	key := fmt.Sprintf("%v|%v|%d|%v|%s|%s", font.size, font.weight, italic, style, font.family, text)
	if v, ok := measureCache.Load(key); ok {
		return v.([7]float64)
	}
	if err := canvasLibrary(); err != nil {
		panic("tarve: measureText needs the native library: " + err.Error())
	}
	family, body := []byte(font.family), []byte(text)
	padded := (len(family) + 3) &^ 3
	input := make([]byte, 32+padded+len(body))
	le := binary.LittleEndian
	le.PutUint32(input[0:], math.Float32bits(float32(font.size)))
	le.PutUint32(input[4:], math.Float32bits(float32(font.weight)))
	le.PutUint32(input[8:], uint32(italic))
	le.PutUint32(input[12:], uint32(style[0]))
	le.PutUint32(input[16:], math.Float32bits(float32(style[1])))
	le.PutUint32(input[20:], math.Float32bits(float32(style[2])))
	le.PutUint32(input[24:], math.Float32bits(float32(style[3])))
	le.PutUint32(input[28:], uint32(len(family)))
	copy(input[32:], family)
	copy(input[32+padded:], body)
	out := make([]byte, 28)
	r, _, _ := purego.SyscallN(canvasNative.measure, uintptr(unsafe.Pointer(&input[0])), uintptr(len(input)), uintptr(unsafe.Pointer(&out[0])))
	if int32(uint32(r)) != 0 {
		panic("tarve: measureText failed for font " + strconv.Quote(font.family))
	}
	var metrics [7]float64
	for i := range metrics {
		metrics[i] = float64(math.Float32frombits(le.Uint32(out[i*4:])))
	}
	measureCache.Store(key, metrics)
	return metrics
}

// canvasFileTypes are the file types ToDataURL and ToBlob write: any other is written as PNG, as HTML allows.
var canvasFileTypes = set("image/png", "image/jpeg", "image/webp")

// encodeCanvasFile is the bitmap's pixels as the file type and quality ask for (quality 0–1, NaN for none).
func encodeCanvasFile(rgba []byte, width, height int, fileType string, quality float64) ([]byte, error) {
	if err := canvasLibrary(); err != nil {
		return nil, err
	}
	kind := []byte(fileType)
	length := canvasNative.encode(unsafe.Pointer(&rgba[0]), uint32(len(rgba)), uint32(width), uint32(height), unsafe.Pointer(&kind[0]), uint32(len(kind)), quality)
	if length < 0 {
		return nil, canvasNativeError()
	}
	file := make([]byte, length)
	var p uintptr
	if length > 0 {
		p = uintptr(unsafe.Pointer(&file[0]))
	}
	r, _, _ := purego.SyscallN(canvasNative.encoded, p, uintptr(length))
	if int32(uint32(r)) != 0 {
		return nil, canvasNativeError()
	}
	return file, nil
}

// CanvasController is App.Canvas(id): draws into a mounted <canvas> without rendering.
type CanvasController struct {
	app *App
	ID  string
}

// Canvas is the mounted <canvas> with this id, to draw into without rendering.
func (a *App) Canvas(id string) CanvasController { return CanvasController{app: a, ID: id} }

// GetContext is the canvas's persistent context. As in HTML the canvas is a width×height bitmap
// that each call draws on once: the calls made in a frame go to it together, at the app's
// RequestAnimationFrame timing, and nothing re-renders. The bitmap keeps what was drawn until
// ClearRect clears it. A new width or height on the element resizes the same context, empty and
// with its state reset; the canvas mounted again gets a new context. The first call's settings make it.
func (c CanvasController) GetContext(settings ...CanvasContextSettings) *CanvasContext {
	a := c.app
	var size *[2]int
	if a.observed != nil {
		if node := a.observed.Nodes[c.ID]; node != nil && node.Kind == "canvas" {
			size = canvasListSize(node.F["canvas"])
		}
	}
	if size == nil {
		panic(`tarve: App.Canvas: no <canvas> with id "` + c.ID + `" is mounted`)
	}
	if a.canvases == nil {
		a.canvases, a.changedCanvas = map[string]*CanvasContext{}, map[string]bool{}
	}
	context := a.canvases[c.ID]
	if context == nil {
		context = NewCanvasContext(float64(size[0]), float64(size[1]), settings...)
		id := c.ID
		context.onChange = func() { a.canvasChanged(id) }
		context.attach(id, a)
		a.canvases[id] = context
	} else if context.width != size[0] || context.height != size[1] {
		context.Resize(float64(size[0]), float64(size[1]))
	}
	return context
}

// ToDataURL is the bitmap, its calls so far drawn first, as a data: URL of a PNG file, or of
// fileType "image/jpeg" or "image/webp" (any other type is PNG, as HTML allows); "data:," for a
// bitmap of no pixels. A JPEG shows the bitmap over opaque black at quality 0–1 (0.92 when none
// is given in that range); a WebP is lossless whatever quality asks.
func (c CanvasController) ToDataURL(fileType string, quality ...float64) (string, error) {
	file, kind, err := c.file(fileType, quality)
	if err != nil || file == nil {
		return "data:,", err
	}
	return "data:" + kind + ";base64," + base64.StdEncoding.EncodeToString(file), nil
}

// ToBlob is HTML's toBlob: the bitmap as it is now, as the file ToDataURL writes, handed to
// callback in a later task on the app's goroutine; nil for a bitmap of no pixels or one that could
// not be encoded.
func (c CanvasController) ToBlob(callback func(file []byte, mediaType string), fileType string, quality ...float64) {
	if callback == nil {
		panic("tarve: toBlob takes a callback")
	}
	file, kind, err := c.file(fileType, quality)
	if err != nil {
		file, kind = nil, ""
	}
	c.app.Post(func() { callback(file, kind) })
}

func (c CanvasController) file(fileType string, quality []float64) ([]byte, string, error) {
	context := c.GetContext()
	if context.width == 0 || context.height == 0 {
		return nil, "", nil
	}
	kind := strings.ToLower(fileType)
	if kind == "" || !canvasFileTypes[kind] {
		kind = "image/png"
	}
	level := math.NaN()
	if len(quality) > 0 && quality[0] >= 0 && quality[0] <= 1 {
		level = quality[0]
	}
	data, err := context.GetImageData(0, 0, float64(context.width), float64(context.height))
	if err != nil {
		return nil, "", err
	}
	file, err := encodeCanvasFile(data.Data, context.width, context.height, kind, level)
	return file, kind, err
}

// canvasListSize is the bitmap size a canvas prop's list holds (App.Canvas sizes its context by it).
func canvasListSize(canvas any) *[2]int {
	m, _ := canvas.(S)
	encoded, _ := m["list"].(string)
	if len(encoded) > 24 {
		encoded = encoded[:24]
	}
	bytes, err := base64.StdEncoding.DecodeString(encoded)
	if err != nil || len(bytes) < 16 || binary.LittleEndian.Uint32(bytes) != canvasMagic {
		return nil
	}
	return &[2]int{int(binary.LittleEndian.Uint32(bytes[8:])), int(binary.LittleEndian.Uint32(bytes[12:]))}
}

func (a *App) canvasChanged(id string) {
	a.changedCanvas[id] = true
	// Drawn in a frame callback: sent once the frame's callbacks ran; else after the next frame's.
	if a.frames.running == nil && a.canvasFrame == 0 && !a.ended {
		a.canvasFrame = a.RequestAnimationFrame(func(time.Duration) { a.canvasFrame = 0 })
	}
}

// commitCanvases sends each changed canvas's calls once the frame's callbacks ran: one command per
// canvas per frame.
func (a *App) commitCanvases() {
	for _, id := range sortedKeys(a.changedCanvas) {
		a.commitCanvas(id)
	}
	clear(a.changedCanvas)
}

// commitCanvas sends the canvas id's calls so far, if any, its list by byte handle.
func (a *App) commitCanvas(id string) {
	delete(a.changedCanvas, id)
	context := a.canvases[id]
	if node := a.observed.Nodes[id]; node == nil || node.Kind != "canvas" {
		delete(a.canvases, id)
		return
	}
	if context == nil {
		return
	}
	list, images, ok := context.takeChange()
	if !ok || a.ended {
		return
	}
	handle, err := a.bridge.putBytes(list)
	if err != nil {
		a.reportError("bridge", err)
		return
	}
	a.sendPublic(S{"type": "canvas", "id": id, "canvas": canvasList(handle, images)})
	a.bridge.releaseBytes(handle)
}

// readCanvas is GetImageData: the canvas's calls so far go first, then native answers with its
// pixels. Called on the app's goroutine, it waits for native's answer.
func (a *App) readCanvas(id string, x, y, width, height int) ([]byte, error) {
	if a.ended || a.closing {
		return nil, errors.New("tarve: getImageData needs a running app")
	}
	if a.queued.Load() {
		a.renderQueued()
	}
	a.commitCanvas(id)
	ev, err := a.requestSync(S{"type": "canvasRead", "id": id, "x": x, "y": y, "width": width, "height": height}, 5*time.Second)
	if err != nil {
		return nil, err
	}
	if ev["type"] != "canvasPixels" {
		return nil, fmt.Errorf(`tarve: getImageData: canvas %q did not answer`, id)
	}
	if msg, ok := ev["error"].(string); ok {
		return nil, errors.New("tarve: getImageData: " + msg)
	}
	rgba, ok := eventBytes(ev["rgba"])
	if !ok {
		return nil, errors.New("tarve: getImageData: no pixels")
	}
	return rgba, nil
}

// canvasesRendered: a render sent native a <canvas>'s own list (an onDraw drawing, or the whole
// tree), so its context's next drawing goes even if it is the one sent last. An unmounted canvas's
// context is dropped: mounted again, the canvas gets a new one.
func (a *App) canvasesRendered(previous, next *CompiledTree, command []byte) {
	whole := strings.HasPrefix(string(command), `{"type":"update"`)
	for id, context := range a.canvases {
		old, node := previous.Nodes[id], next.Nodes[id]
		if node == nil || node.Kind != "canvas" {
			delete(a.canvases, id)
			continue
		}
		if whole || old == nil || !sameValue(old.F["canvas"], node.F["canvas"]) {
			context.forgetTaken()
		}
		// A new width or height: the context the app holds draws at the new size, from empty.
		if size := canvasListSize(node.F["canvas"]); size != nil && (size[0] != context.width || size[1] != context.height) {
			context.Resize(float64(size[0]), float64(size[1]))
		}
	}
}

// Canvas props: width (300), height (150) — the bitmap's pixels, shown scaled to the CSS box
// (style width and height, the bitmap size by default) — onDraw (func(*CanvasContext)), id,
// ariaLabel, style and the aria props. For a sharp canvas on a high-DPI screen, make the bitmap the
// box times the window's device pixel ratio and draw under a Scale of it.
func Canvas(p Props) *VNode { return jsx("canvas", p) }

// expandCanvas is <canvas width height onDraw>: its drawing is the whole bitmap.
func expandCanvas(p Props, key string) *VNode {
	width, height := numOr(p, "width", 300), numOr(p, "height", 150)
	context := NewCanvasContext(width, height)
	// The element's drawing is the whole bitmap: a render with another one replaces it.
	context.ClearRect(0, 0, width, height)
	if draw, ok := p["onDraw"].(func(*CanvasContext)); ok {
		draw(context)
	}
	id := str(p, "id")
	if id == "" {
		id = key
	}
	native := Props{"id": id, "canvas": context.payload()}
	if truthy(p["ariaLabel"]) {
		native["control"] = S{"role": "group", "label": p["ariaLabel"]}
	}
	for k, v := range p {
		if k == "onAccessibleAction" || k == "role" || k == "aria" || (k != "ariaLabel" && ariaAttributes[k].key != "") {
			native[k] = v
		}
	}
	native["style"] = merge(S{"width": width, "height": height, "shrink": 0, "position": "relative", "overflow": "hidden"}, canonicalizeIntrinsicStyle(styleOf(p)))
	return nativeJsx("canvas", native)
}
