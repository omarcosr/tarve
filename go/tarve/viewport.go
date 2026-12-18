package tarve

import (
	"fmt"
	"math"
	"os"
	"regexp"
	"runtime"
	"sort"
	"strings"
	"sync"
	"sync/atomic"
)

// ViewportInfo is the window and system the UI renders for, as @tarve/core viewport():
// the content size and orientation, the pointer (a finger or a mouse), the system text
// size, whether to animate, and what covers the window's edges. Reading it in a view renders
// the view again when it changes.
type ViewportInfo struct {
	Width, Height float64
	// Orientation is "portrait" (height above width) or "landscape".
	Orientation string
	// Pointer is "coarse" for a finger (Android), "fine" for a mouse: CSS pointer.
	Pointer string
	// FontScale is the system text size; the runtime already scales text by it.
	FontScale float64
	// ReducedMotion: the system asks for no animation; the runtime already skips transitions.
	ReducedMotion bool
	// SafeArea is what covers each edge of the window (px): on Android the system bars, the
	// display cutout and the keyboard, each side's largest. The layout keeps the UI inside it,
	// unless SetSystemBars(SystemBarsOptions{EdgeToEdge: …}) lays it out under them, for the app
	// to keep clear of this. Zero on desktops, whose windows nothing covers.
	SafeArea EdgeInsets
	// Insets are the parts of SafeArea.
	Insets ViewportInsets
}

// EdgeInsets is how far something covers each edge of the window, in px.
type EdgeInsets struct{ Top, Right, Bottom, Left float64 }

// ViewportInsets are what covers the window's edges, each part on its own.
type ViewportInsets struct {
	// SystemBars are the status and navigation bars (zero while hidden).
	SystemBars EdgeInsets
	// DisplayCutout is the camera cutout or notch.
	DisplayCutout EdgeInsets
	// Keyboard is the soft keyboard (IME), while it is up.
	Keyboard EdgeInsets
}

// safeArea is what covers the window (Android "safeArea" events); zero until one came.
var safeArea struct {
	area   EdgeInsets
	insets ViewportInsets
}

func edgeInsets(v any) EdgeInsets {
	m, _ := v.(map[string]any)
	side := func(k string) float64 {
		if f, ok := num(m[k]); ok && f > 0 && !math.IsInf(f, 0) {
			return f
		}
		return 0
	}
	return EdgeInsets{Top: side("top"), Right: side("right"), Bottom: side("bottom"), Left: side("left")}
}

// setSafeArea applies a native "safeArea" event; true when it changed.
func setSafeArea(ev map[string]any) bool {
	environmentMu.Lock()
	defer environmentMu.Unlock()
	area := edgeInsets(ev["safeArea"])
	insets := ViewportInsets{SystemBars: edgeInsets(ev["systemBars"]), DisplayCutout: edgeInsets(ev["displayCutout"]), Keyboard: edgeInsets(ev["keyboard"])}
	if area == safeArea.area && insets == safeArea.insets {
		return false
	}
	safeArea.area, safeArea.insets = area, insets
	return true
}

// safeAreaKey changes whenever the safe area does: views that read Viewport() render again.
func safeAreaKey() string {
	environmentMu.Lock()
	defer environmentMu.Unlock()
	return fmt.Sprintf("%v|%v", safeArea.area, safeArea.insets)
}

type viewportEnvironment struct {
	fontScale     float64
	reducedMotion bool
	pointer       string
	// highContrast: the system asks for more contrast; forcedColors is the palette a forced-colours
	// mode (a Windows high contrast theme) imposes, nil while none is.
	highContrast bool
	forcedColors map[string]string
}

// SystemAppearanceInfo is the system's look, as @tarve/core systemAppearance(): the "system"
// Window theme, the accent token and the contrastMore/forcedColors variants follow it.
type SystemAppearanceInfo struct {
	// ColorScheme is the system's "light" or "dark" setting.
	ColorScheme string
	// AccentColor is the system's accent colour (#rrggbb), "" where it has none.
	AccentColor string
	// HighContrast: the system asks for more contrast (the contrastMore variant).
	HighContrast bool
	// ForcedColors is the palette a forced-colours mode imposes, by CSS system colour (canvas,
	// canvasText, highlight, highlightText, buttonFace, buttonText, grayText, linkText); nil while none is.
	ForcedColors map[string]string
}

type systemScheme struct{ colorScheme, accentColor string }

var (
	environmentMu sync.Mutex
	environment   = viewportEnvironment{fontScale: 1, pointer: defaultPointer()}
	// scheme is the colour scheme and accent colour, once asked for (SystemAppearance).
	scheme *systemScheme
	// appearanceSource asks the system for its look (the app's library); asking also has it report
	// changes from then on.
	appearanceSource func() map[string]any
	// systemColorsUsed: a colour resolved to the accent or a forced colour; their changes restyle.
	systemColorsUsed    bool
	appearanceEpochNow  int64
	appearanceListeners = map[int]func(SystemAppearanceInfo){}
	nextListener        int
	// viewportSize is the size of the render in progress (or the last one).
	viewportSize *Size
	// viewportReads and environmentReads count reads: a render (or a memoized subtree) that
	// saw them change read the viewport.
	viewportReads, environmentReads atomic.Int64
)

func defaultPointer() string {
	if runtime.GOOS == "android" {
		return "coarse"
	}
	return "fine"
}

// initialViewport is the screen the native runtime reported before the first layout
// (Android: TARVE_VIEWPORT, WxH in dp).
func initialViewport() *Size {
	var w, h float64
	if v := os.Getenv("TARVE_VIEWPORT"); v != "" {
		if n, err := fmt.Sscanf(v, "%gx%g", &w, &h); n == 2 && err == nil {
			return &Size{w, h}
		}
	}
	return nil
}

// Viewport is the current window and system. Inside a view, reading it renders the view
// again when they change.
func Viewport() ViewportInfo {
	viewportReads.Add(1)
	environmentReads.Add(1)
	environmentMu.Lock()
	defer environmentMu.Unlock()
	size := Size{1120, 760}
	if viewportSize != nil {
		size = *viewportSize
	} else if s := initialViewport(); s != nil {
		size = *s
	}
	orientation := "landscape"
	if size.Height > size.Width {
		orientation = "portrait"
	}
	return ViewportInfo{Width: size.Width, Height: size.Height, Orientation: orientation, Pointer: environment.pointer,
		FontScale: environment.fontScale, ReducedMotion: environment.reducedMotion, SafeArea: safeArea.area, Insets: safeArea.insets}
}

// readEnvironment is the environment the variants fold against, noting the read.
func readEnvironment() viewportEnvironment {
	environmentReads.Add(1)
	environmentMu.Lock()
	defer environmentMu.Unlock()
	return environment
}

// readContrast is the environment the contrastMore, forcedColors and notForcedColors variants
// fold against. The first read asks the system for its look, as SystemAppearance does: on Linux,
// asking is what has its contrast setting followed at all.
func readContrast() viewportEnvironment {
	environmentReads.Add(1)
	environmentMu.Lock()
	defer environmentMu.Unlock()
	askedScheme()
	return environment
}

// setSystemContrast applies the system's contrast settings as native read them before the window
// opened (tarve_contrast); true when they changed what the view compiles to.
func setSystemContrast(ev map[string]any) bool {
	environmentMu.Lock()
	defer environmentMu.Unlock()
	return contrastChanged(ev)
}

// contrastChanged applies the contrast settings of ev; true, with a new appearance epoch, when
// they changed (environmentMu held).
func contrastChanged(ev map[string]any) bool {
	before := contrastKey()
	applyContrast(ev)
	if contrastKey() == before {
		return false
	}
	appearanceEpochNow++
	return true
}

// environmentKey changes whenever the environment or the system's look does.
func environmentKey() string {
	environmentMu.Lock()
	defer environmentMu.Unlock()
	key := fmt.Sprintf("%v|%v|%s|%s", environment.fontScale, environment.reducedMotion, environment.pointer, contrastKey())
	if scheme != nil {
		key += "|" + scheme.colorScheme + "|" + scheme.accentColor
	}
	return key
}

// setEnvironment applies a native "environment" event; true when the system's look changed
// (emitSystemAppearance).
func setEnvironment(ev map[string]any) bool {
	environmentMu.Lock()
	defer environmentMu.Unlock()
	beforeScheme, beforeContrast := schemeKey(), contrastKey()
	pointer := "fine"
	if ev["pointer"] == "coarse" {
		pointer = "coarse"
	}
	scale := fnum(ev["fontScale"])
	if scale <= 0 {
		scale = 1
	}
	environment = viewportEnvironment{fontScale: scale, reducedMotion: ev["reducedMotion"] == true, pointer: pointer}
	applyContrast(ev)
	return appearanceChanged(beforeScheme, beforeContrast)
}

// applyContrast takes highContrast and forcedColors from an environment event (or the system's answer).
func applyContrast(ev map[string]any) {
	environment.highContrast = ev["highContrast"] == true
	environment.forcedColors = nil
	if forced, ok := ev["forcedColors"].(map[string]any); ok {
		environment.forcedColors = make(map[string]string, len(forced))
		for name, color := range forced {
			if s, ok := color.(string); ok {
				environment.forcedColors[name] = s
			}
		}
	}
}

// forcedKey is a forced palette as a comparable string.
func forcedKey(forced map[string]string) string {
	if forced == nil {
		return ""
	}
	var b strings.Builder
	for _, name := range []string{"canvas", "canvasText", "highlight", "highlightText", "buttonFace", "buttonText", "grayText", "linkText"} {
		b.WriteString(forced[name])
		b.WriteByte(',')
	}
	return b.String()
}

func contrastKey() string {
	return fmt.Sprintf("%v|%s", environment.highContrast, forcedKey(environment.forcedColors))
}

func schemeKey() string {
	if scheme == nil {
		return ""
	}
	return scheme.colorScheme + "|" + scheme.accentColor
}

// appearanceChanged is whether the look changed since the keys before. A contrast change restyles
// every window (its theme adapts), a change of the accent those whose colours resolved to system colours.
func appearanceChanged(beforeScheme, beforeContrast string) bool {
	contrast := beforeContrast != contrastKey()
	if !contrast && beforeScheme == schemeKey() {
		return false
	}
	if contrast || systemColorsUsed {
		appearanceEpochNow++
	}
	return true
}

var hexAccent = regexp.MustCompile(`^#[0-9a-fA-F]{6}$`)

func schemeOf(ev map[string]any) *systemScheme {
	s := &systemScheme{colorScheme: "light"}
	if ev["colorScheme"] == "dark" {
		s.colorScheme = "dark"
	}
	if accent, ok := ev["accentColor"].(string); ok && hexAccent.MatchString(accent) {
		s.accentColor = strings.ToLower(accent)
	}
	return s
}

// askedScheme is the colour scheme and accent colour, asked for the first time they are needed
// (environmentMu held).
func askedScheme() *systemScheme {
	if scheme != nil {
		return scheme
	}
	var answer map[string]any
	if appearanceSource != nil {
		answer = appearanceSource()
	}
	scheme = schemeOf(answer)
	// The contrast the window's environment event would bring later, now.
	if _, ok := answer["highContrast"].(bool); ok {
		contrastChanged(answer)
	}
	return scheme
}

func appearanceNow() SystemAppearanceInfo {
	s := askedScheme()
	return SystemAppearanceInfo{ColorScheme: s.colorScheme, AccentColor: s.accentColor, HighContrast: environment.highContrast, ForcedColors: environment.forcedColors}
}

// SystemAppearance is the system's look: its light or dark setting, accent colour and contrast.
// Asked for the first time it is read (an app that never reads it asks nothing). Inside a view,
// reading it renders the view again when it changes; OnSystemAppearanceChange reports the
// changes elsewhere. On Linux the contrast setting comes from the XDG desktop portal, asked only
// once the app uses the system's look ("system" themes, the accent token, system colours, the
// contrast variants): until then the built-in focus rings and borders do not adapt to it.
func SystemAppearance() SystemAppearanceInfo {
	environmentReads.Add(1)
	environmentMu.Lock()
	defer environmentMu.Unlock()
	return appearanceNow()
}

// OnSystemAppearanceChange calls fn on the app's goroutine whenever the system's look changes:
// the light or dark setting, the accent colour, more contrast or a forced palette, as the system
// reports them (no polling). It returns the unsubscribe function.
func OnSystemAppearanceChange(fn func(SystemAppearanceInfo)) func() {
	environmentMu.Lock()
	defer environmentMu.Unlock()
	// Asking has the system report changes from now on.
	askedScheme()
	id := nextListener
	nextListener++
	appearanceListeners[id] = fn
	return func() {
		environmentMu.Lock()
		delete(appearanceListeners, id)
		environmentMu.Unlock()
	}
}

// setSystemAppearance applies a native "systemAppearance" event; true when the look changed.
func setSystemAppearance(ev map[string]any) bool {
	environmentMu.Lock()
	defer environmentMu.Unlock()
	beforeScheme, beforeContrast := schemeKey(), contrastKey()
	scheme = schemeOf(ev)
	return appearanceChanged(beforeScheme, beforeContrast)
}

// emitSystemAppearance calls the OnSystemAppearanceChange listeners after the look changed.
func emitSystemAppearance(report func(error)) {
	environmentMu.Lock()
	if len(appearanceListeners) == 0 {
		environmentMu.Unlock()
		return
	}
	appearance := appearanceNow()
	ids := make([]int, 0, len(appearanceListeners))
	for id := range appearanceListeners {
		ids = append(ids, id)
	}
	sort.Ints(ids)
	listeners := make([]func(SystemAppearanceInfo), len(ids))
	for i, id := range ids {
		listeners[i] = appearanceListeners[id]
	}
	environmentMu.Unlock()
	for _, fn := range listeners {
		func() {
			defer func() {
				if r := recover(); r != nil {
					report(fmt.Errorf("%v", r))
				}
			}()
			fn(appearance)
		}()
	}
}

// setSystemAppearanceSource installs how the system is asked for its look; what was asked before is forgotten.
func setSystemAppearanceSource(source func() map[string]any) {
	environmentMu.Lock()
	defer environmentMu.Unlock()
	appearanceSource = source
	scheme = nil
}

// readSystemColors is the accent colour and forced palette CSS system colours resolve to; from
// then on their changes restyle (appearanceEpoch).
func readSystemColors() (string, map[string]string) {
	environmentMu.Lock()
	defer environmentMu.Unlock()
	systemColorsUsed = true
	return askedScheme().accentColor, environment.forcedColors
}

// currentContrast is the contrast settings the window theme adapts to (contrasted).
func currentContrast() (bool, map[string]string) {
	environmentMu.Lock()
	defer environmentMu.Unlock()
	return environment.highContrast, environment.forcedColors
}

// appearanceEpoch is bumped whenever what the window theme resolves to may have changed: the
// contrast settings, or the accent colour and forced palette once a colour resolved to them.
func appearanceEpoch() int64 {
	environmentMu.Lock()
	defer environmentMu.Unlock()
	return appearanceEpochNow
}

func setViewportSize(size Size) {
	environmentMu.Lock()
	defer environmentMu.Unlock()
	viewportSize = &size
}

// startViewport sets the size the render compares with (the window's laid-out size once
// known, else the screen the runtime reported) and returns what the render then read: the
// size (Viewport()), and the environment key when it read the environment.
func (c *compiler) startViewport(viewport *Size) func() (bool, string) {
	if viewport == nil {
		viewport = initialViewport()
	}
	if viewport != nil {
		c.width, c.height = viewport.Width, viewport.Height
		setViewportSize(*viewport)
	}
	sizeReads, envReads := viewportReads.Load(), environmentReads.Load()
	return func() (bool, string) {
		readsSize := viewportReads.Load() != sizeReads
		if readsSize {
			c.usesViewport = true
		}
		if environmentReads.Load() == envReads {
			return readsSize, ""
		}
		return readsSize, environmentKey()
	}
}

// viewportWidth is the width breakpoints compare with: the window's laid-out width once known.
func (c *compiler) viewportWidth() float64 {
	if c.width >= 0 {
		return c.width
	}
	if w, ok := num(c.window["width"]); ok {
		return w
	}
	return 1120
}

// viewportHeight is the height portrait/landscape compare with.
func (c *compiler) viewportHeight() float64 {
	if c.height >= 0 {
		return c.height
	}
	if h, ok := num(c.window["height"]); ok {
		return h
	}
	return 760
}

// viewportKey is what a memoized subtree that read the viewport was styled for: the
// breakpoints passed, the orientation and the environment; the exact size when it read Viewport().
func (c *compiler) viewportKey(exact bool) string {
	w, h := c.viewportWidth(), c.viewportHeight()
	orientation := "l"
	if h > w {
		orientation = "p"
	}
	key := fmt.Sprintf("%d|%s|%s", breakpointOf(w), orientation, environmentKey())
	if exact {
		key += fmt.Sprintf("|%vx%v|%s", w, h, safeAreaKey())
	}
	return key
}

// viewportEvent applies "environment", "systemAppearance" and "safeArea" events and the root's
// "size" events; true when the committed view read what changed and renders again.
func (a *App) viewportEvent(kind string, ev map[string]any) bool {
	if kind == "safeArea" {
		return setSafeArea(ev) && !a.ended && a.committed != nil && a.committed.SafeArea != "" && a.committed.SafeArea != safeAreaKey()
	}
	if kind == "environment" || kind == "systemAppearance" {
		var changed bool
		if kind == "environment" {
			changed = setEnvironment(ev)
		} else {
			changed = setSystemAppearance(ev)
		}
		if changed {
			emitSystemAppearance(func(err error) { a.reportError("listener", err) })
		}
		return !a.ended && a.committed != nil && (a.committed.Environment != "" && a.committed.Environment != environmentKey() ||
			a.compiledAppearance != appearanceEpoch())
	}
	id, ok := ev["id"].(string)
	if !ok || kind != "size" || a.ended || a.committed == nil || id != a.committed.Root.ID {
		return false
	}
	w, h := fnum(ev["width"]), fnum(ev["height"])
	crossed := a.committed.UsesViewport && (a.viewport == nil || a.viewport.Width != w || (a.viewport.Height > a.viewport.Width) != (h > w)) ||
		a.committed.ReadsViewportSize && (a.viewport == nil || a.viewport.Height != h)
	a.viewport = &Size{w, h}
	return crossed
}
