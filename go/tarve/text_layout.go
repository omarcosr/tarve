package tarve

import (
	"encoding/binary"
	"encoding/json"
	"errors"
	"math"
	"runtime"
	"sort"
	"sync"
	"unicode/utf16"
	"unsafe"

	"github.com/ebitengine/purego"
)

// The text layout API (layoutText in TypeScript): a paragraph, or styled runs over it, shaped and
// broken into lines on the calling goroutine exactly as a Text with the same style and width lays
// it out (Parley, with the fonts the window has: the app's own, and the system text size), for
// editors an app draws itself. Offsets are UTF-16, as the TypeScript API and the DOM count them.
// Nothing of it loads until the first LayoutText.

// TextLayoutRun is a styled range of a layout's text (UTF-16 offsets): what a Text's phrasing
// elements make (weight, size, family, decoration, baseline shift, text transform…). A later run
// over an earlier one wins.
type TextLayoutRun struct {
	Start, End int
	Style      S
}

// TextLayoutOptions are a layout's style (the Text style keys: fontSize, fontWeight, fontFamily,
// fontStyle, lineHeight, letterSpacing, wordSpacing, tabSize, fontVariantNumeric,
// fontFeatureSettings, textAlign, textDirection, whiteSpace, wordBreak, overflowWrap, textIndent,
// textTransform; a Text's defaults where absent: whiteSpace "normal" collapses white space, so an
// editor lays its lines out with "pre" or "pre-wrap"), its runs and the width its lines break at:
// nil or +Inf break only at line breaks (TypeScript's absent width), 0 or less at every chance.
type TextLayoutOptions struct {
	Style S
	Runs  []TextLayoutRun
	Width *float64
}

// TextRect is a box in a layout, px from its top left.
type TextRect struct{ X, Y, Width, Height float64 }

// TextLine is a line of a layout: its text (Start to End, the line break ending it included),
// where it starts and how far it advances, its box (Top to Bottom), its baseline, and the ascent
// and descent of the fonts on it.
type TextLine struct {
	Start, End                                       int
	X, Width, Top, Bottom, Baseline, Ascent, Descent float64
}

// TextPosition is a caret position: an offset, and which side of it the caret is on where it has
// two places ("upstream": the end of the line before a soft wrap, or after the character before a
// direction change; "downstream": the other).
type TextPosition struct {
	Offset   int
	Affinity string
}

// TextHit is the caret position nearest a point and the index of the line under it.
type TextHit struct {
	Offset   int
	Affinity string
	Line     int
}

// TextLayout is a laid-out paragraph (LayoutText). Free it once done with it: its memory is
// native, which Go's garbage collector does not count, so one never freed is let go only once
// collected, which may be long after.
type TextLayout struct {
	handle uint32
	// source is the text as given, text as laid out.
	source  string
	text    string
	options TextLayoutOptions
	width   float64
	height  float64
	rtl     bool
	lines   []TextLine
	// fonts and scale are the app fonts registered and the system text size the summary was
	// read with: either changed, it is read again.
	fonts int64
	scale float64
}

const (
	textLayoutNew = iota
	textLayoutSet
	textLayoutWidth
	textLayoutSummary
	textLayoutHit
	textLayoutCaret
	textLayoutRects
	textLayoutMove
	textLayoutFree
	textLayoutGrapheme
	textLayoutWord
	textLayoutFont
)

// textLayoutLineValues is how many values each line takes in a summary, after its
// [width, height, rtl, lines].
const textLayoutLineValues = 9

var textLayoutNative struct {
	once      sync.Once
	err       error
	call      uintptr
	lastError uintptr
	// One call at a time: the answers share out.
	mu  sync.Mutex
	out []float64
	// appFonts are the app's fonts before its window registered them: the first layout does.
	appFonts [][]byte
	// fontEpoch counts the app fonts registered through layouts.
	fontEpoch int64
}

func textLayoutLibrary() error {
	textLayoutNative.once.Do(func() {
		path, err := LibraryPath()
		if err != nil {
			textLayoutNative.err = err
			return
		}
		handle, err := dlopen(path)
		if err != nil {
			textLayoutNative.err = err
			return
		}
		if textLayoutNative.call, err = dlsym(handle, "tarve_text_layout"); err != nil {
			textLayoutNative.err = err
			return
		}
		if textLayoutNative.lastError, err = dlsym(handle, "tarve_last_error"); err != nil {
			textLayoutNative.err = err
			return
		}
		textLayoutNative.out = make([]float64, 1024)
		textLayoutNative.mu.Lock()
		defer textLayoutNative.mu.Unlock()
		registerTextLayoutFonts(textLayoutNative.appFonts)
		textLayoutNative.appFonts = nil
	})
	return textLayoutNative.err
}

// registerTextLayoutFonts registers fonts as app fonts; called with textLayoutNative.mu held.
func registerTextLayoutFonts(fonts [][]byte) {
	for _, font := range fonts {
		if _, values, err := textLayoutCall(textLayoutFont, 0, font); err == nil && values[0] != 0 {
			textLayoutNative.fontEpoch++
		}
	}
}

// setTextLayoutFonts gives layouts the app's fonts before its window registers them (nil once it
// has): Run's first view lays text out with them too.
func setTextLayoutFonts(fonts [][]byte) {
	textLayoutNative.mu.Lock()
	defer textLayoutNative.mu.Unlock()
	if textLayoutNative.call != 0 {
		registerTextLayoutFonts(fonts)
		return
	}
	textLayoutNative.appFonts = fonts
}

func textLayoutError() error {
	buf := make([]byte, 4096)
	r, _, _ := purego.SyscallN(textLayoutNative.lastError, uintptr(unsafe.Pointer(&buf[0])), uintptr(len(buf)))
	if n := int32(uint32(r)); n > 0 {
		return errors.New(string(buf[:n]))
	}
	return errors.New("tarve: a text layout call failed")
}

// textLayoutCall runs op on handle with input; its result and the values it answered (for op new,
// the handle, and the summary as far as it fit). Called with textLayoutNative.mu held.
func textLayoutCall(op, handle uint32, input []byte) (int32, []float64, error) {
	out := textLayoutNative.out
	invoke := func() int32 {
		var in unsafe.Pointer
		if len(input) > 0 {
			in = unsafe.Pointer(&input[0])
		}
		r, _, _ := purego.SyscallN(textLayoutNative.call, uintptr(op), uintptr(handle), uintptr(in), uintptr(len(input)),
			uintptr(unsafe.Pointer(&out[0])), uintptr(len(out)))
		runtime.KeepAlive(input)
		return int32(uint32(r))
	}
	result := invoke()
	if result < 0 {
		return result, nil, textLayoutError()
	}
	if op == textLayoutNew {
		return result, out, nil
	}
	if int(result) > len(out) {
		textLayoutNative.out = make([]float64, result)
		out = textLayoutNative.out
		if result = invoke(); result < 0 {
			return result, nil, textLayoutError()
		}
	}
	return result, out[:result], nil
}

func textLayoutArgs(values ...float64) []byte {
	input := make([]byte, 8*len(values))
	for i, v := range values {
		binary.LittleEndian.PutUint64(input[i*8:], math.Float64bits(v))
	}
	return input
}

// utf16Byte is the byte offset of UTF-16 offset unit in text (its end past it; a unit inside a
// surrogate pair names its character's start).
func utf16Byte(text string, unit int) int {
	units := 0
	for at, r := range text {
		if units >= unit {
			return at
		}
		units += utf16.RuneLen(r)
		if units > unit {
			return at
		}
	}
	return len(text)
}

// layoutStyledText is text with runs over it laid out as a Text with style lays out its children
// (white space, the text transform of the style and of each run): the text, and its runs in UTF-8
// bytes.
func layoutStyledText(text string, runs []TextLayoutRun, style S) (string, []any) {
	whiteSpace, _ := style["whiteSpace"].(string)
	if whiteSpace == "" {
		whiteSpace = "normal"
	}
	base := pickRun(style)
	if len(runs) == 0 {
		if laid, ok := layoutPlain(text, whiteSpace, style["textTransform"]); ok {
			return laid, nil
		}
		return layoutPieces([]piece{{text: text, style: base}}, whiteSpace, base)
	}
	cuts := map[int]bool{0: true, len(text): true}
	for _, run := range runs {
		cuts[utf16Byte(text, run.Start)] = true
		cuts[utf16Byte(text, run.End)] = true
	}
	points := make([]int, 0, len(cuts))
	for at := range cuts {
		points = append(points, at)
	}
	sort.Ints(points)
	pieces := make([]piece, 0, len(points))
	for i := 0; i+1 < len(points); i++ {
		start, end := points[i], points[i+1]
		pieceStyle := base
		for _, run := range runs {
			if utf16Byte(text, run.Start) <= start && utf16Byte(text, run.End) >= end {
				pieceStyle = merge(pieceStyle, run.Style)
			}
		}
		pieces = append(pieces, piece{text: text[start:end], style: pieceStyle})
	}
	return layoutPieces(pieces, whiteSpace, base)
}

// spec is the spec native lays out: the text as a Text lays it out, with its runs in UTF-8 bytes.
func (l *TextLayout) spec() []byte {
	text, runs := layoutStyledText(l.source, l.options.Runs, l.options.Style)
	l.text = text
	if runs == nil {
		runs = []any{}
	}
	style := l.options.Style
	if style == nil {
		style = S{}
	}
	spec := S{"style": style, "runs": runs}
	if width := l.options.Width; width != nil && !math.IsInf(*width, 1) && !math.IsNaN(*width) {
		spec["width"] = *width
	}
	encoded, _ := json.Marshal(spec)
	input := make([]byte, 4, 4+len(encoded)+len(text))
	binary.LittleEndian.PutUint32(input, uint32(len(encoded)))
	input = append(input, encoded...)
	return append(input, text...)
}

// LayoutText lays text out as a Text with options' style, runs and width would be: its lines,
// baselines, hit testing, carets and selection boxes. The error says why the native library could
// not lay it out. Free the layout once done with it.
func LayoutText(text string, options TextLayoutOptions) (*TextLayout, error) {
	if err := textLayoutLibrary(); err != nil {
		return nil, err
	}
	textLayoutNative.mu.Lock()
	defer textLayoutNative.mu.Unlock()
	l := &TextLayout{source: text, options: options}
	handle, values, err := textLayoutCall(textLayoutNew, 0, l.spec())
	if err != nil {
		return nil, err
	}
	l.handle = uint32(handle)
	if 4+int(values[3])*textLayoutLineValues > len(values) {
		if _, values, err = textLayoutCall(textLayoutSummary, l.handle, nil); err != nil {
			return nil, err
		}
	}
	l.read(values)
	runtime.SetFinalizer(l, (*TextLayout).Free)
	return l, nil
}

// read takes a summary; called with textLayoutNative.mu held.
func (l *TextLayout) read(values []float64) {
	l.width, l.height, l.rtl = values[0], values[1], values[2] != 0
	count := int(values[3])
	l.lines = make([]TextLine, count)
	for i := range count {
		v := values[4+i*textLayoutLineValues:]
		l.lines[i] = TextLine{Start: int(v[0]), End: int(v[1]), X: v[2], Width: v[3], Top: v[4], Bottom: v[5], Baseline: v[6], Ascent: v[7], Descent: v[8]}
	}
	l.fonts = textLayoutNative.fontEpoch
	l.scale = readEnvironment().fontScale
}

// current reads the summary again once the app registered fonts or the system text size changed
// (native shapes again with them). Read in a view, a text size change renders it again.
func (l *TextLayout) current() {
	scale := readEnvironment().fontScale
	textLayoutNative.mu.Lock()
	defer textLayoutNative.mu.Unlock()
	if l.handle == 0 || (l.fonts == textLayoutNative.fontEpoch && l.scale == scale) {
		return
	}
	if _, values, err := textLayoutCall(textLayoutSummary, l.handle, nil); err == nil {
		l.read(values)
	}
}

// ask runs op on the layout; a freed layout, or a call native refused, panics as TypeScript throws.
func (l *TextLayout) ask(op uint32, input []byte) []float64 {
	if l.handle == 0 {
		panic("tarve: this text layout was freed")
	}
	textLayoutNative.mu.Lock()
	defer textLayoutNative.mu.Unlock()
	_, values, err := textLayoutCall(op, l.handle, input)
	if err != nil {
		panic("tarve: " + err.Error())
	}
	return values
}

// Text is the text as laid out, which offsets count in: white space collapsed (unless whiteSpace
// keeps it) and textTransform applied, as a Text shows it.
func (l *TextLayout) Text() string { return l.text }

// Width is the widest line's advance, unrounded.
func (l *TextLayout) Width() float64 { l.current(); return l.width }

// Height is from the first line's top to the last line's bottom, rounded up as a Text's box is.
func (l *TextLayout) Height() float64 { l.current(); return l.height }

// RTL tells whether its paragraph runs right to left (its textDirection, else its first strong character).
func (l *TextLayout) RTL() bool { l.current(); return l.rtl }

// Lines are its lines, top to bottom.
func (l *TextLayout) Lines() []TextLine { l.current(); return l.lines }

// update runs op with input and reads the summary it answers.
func (l *TextLayout) update(op uint32, input func() []byte) {
	if l.handle == 0 {
		panic("tarve: this text layout was freed")
	}
	textLayoutNative.mu.Lock()
	defer textLayoutNative.mu.Unlock()
	_, values, err := textLayoutCall(op, l.handle, input())
	if err != nil {
		panic("tarve: " + err.Error())
	}
	l.read(values)
}

// SetText lays out another text with runs over it, in the same style and width.
func (l *TextLayout) SetText(text string, runs []TextLayoutRun) {
	l.source, l.options.Runs = text, runs
	l.update(textLayoutSet, l.spec)
}

// SetStyle lays the text out in another style.
func (l *TextLayout) SetStyle(style S) {
	l.options.Style = style
	l.update(textLayoutSet, l.spec)
}

// SetWidth breaks the lines again at width (nil or +Inf: only at line breaks; 0 or less: at
// every chance), shaping nothing again.
func (l *TextLayout) SetWidth(width *float64) {
	l.options.Width = width
	at := math.NaN()
	if width != nil {
		at = *width
	}
	l.update(textLayoutWidth, func() []byte { return textLayoutArgs(at) })
}

func affinityName(upstream float64) string {
	if upstream != 0 {
		return "upstream"
	}
	return "downstream"
}

func affinityValue(affinity string) float64 {
	if affinity == "upstream" {
		return 1
	}
	return 0
}

// HitTest is the caret position nearest the point (x, y), and the line it is on.
func (l *TextLayout) HitTest(x, y float64) TextHit {
	v := l.ask(textLayoutHit, textLayoutArgs(x, y))
	return TextHit{Offset: int(v[0]), Affinity: affinityName(v[1]), Line: int(v[2])}
}

// CaretRect is the caret's box at offset ("upstream" or "downstream", the default when empty), a
// line's height, 1px wide; inside a surrogate pair, at its character's start.
func (l *TextLayout) CaretRect(offset int, affinity string) TextRect {
	v := l.ask(textLayoutCaret, textLayoutArgs(float64(offset), affinityValue(affinity)))
	return TextRect{X: v[0], Y: v[1], Width: v[2], Height: v[3]}
}

// SelectionRects are the boxes a selection of start to end paints: one per line part, a
// right-to-left run's apart.
func (l *TextLayout) SelectionRects(start, end int) []TextRect {
	v := l.ask(textLayoutRects, textLayoutArgs(float64(start), float64(end)))
	rects := make([]TextRect, 0, len(v)/4)
	for i := 0; i+3 < len(v); i += 4 {
		rects = append(rects, TextRect{X: v[i], Y: v[i+1], Width: v[i+2], Height: v[i+3]})
	}
	return rects
}

// MoveVisually is the caret one character (unit "character", or "word") left or right (direction
// "left" or "right") on screen of position: through right-to-left runs as they show.
func (l *TextLayout) MoveVisually(position TextPosition, direction, unit string) TextPosition {
	right, word := 0.0, 0.0
	if direction == "right" {
		right = 1
	}
	if unit == "word" {
		word = 1
	}
	v := l.ask(textLayoutMove, textLayoutArgs(float64(position.Offset), affinityValue(position.Affinity), right, word))
	return TextPosition{Offset: int(v[0]), Affinity: affinityName(v[1])}
}

// NextGrapheme is the offset after the grapheme (what a caret steps over whole: é as e and an
// accent, a flag, a family emoji) at offset: the text's length at its end.
func (l *TextLayout) NextGrapheme(offset int) int {
	return int(l.ask(textLayoutGrapheme, textLayoutArgs(float64(offset), 1))[0])
}

// PreviousGrapheme is the offset before the grapheme that ends at (or holds) offset: 0 at the start.
func (l *TextLayout) PreviousGrapheme(offset int) int {
	return int(l.ask(textLayoutGrapheme, textLayoutArgs(float64(offset), 0))[0])
}

// WordAt is the word around offset (or the run of spaces or punctuation there), as Unicode cuts
// words: what a double click selects. At the end, the word before it.
func (l *TextLayout) WordAt(offset int) (start, end int) {
	v := l.ask(textLayoutWord, textLayoutArgs(float64(offset)))
	return int(v[0]), int(v[1])
}

// textLayoutHandle is layout l's native handle (a text client's Lines), 0 once freed.
func textLayoutHandle(l *TextLayout) uint32 {
	if l == nil {
		return 0
	}
	return l.handle
}

// Free lets go of the layout at once; calls on it panic after.
func (l *TextLayout) Free() {
	if l.handle == 0 {
		return
	}
	runtime.SetFinalizer(l, nil)
	textLayoutNative.mu.Lock()
	defer textLayoutNative.mu.Unlock()
	textLayoutCall(textLayoutFree, l.handle, nil)
	l.handle = 0
}
