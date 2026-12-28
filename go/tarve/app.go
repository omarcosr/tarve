package tarve

import (
	"bytes"
	"crypto/rand"
	"crypto/sha256"
	"encoding/base64"
	"encoding/binary"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"net/url"
	"os"
	"path/filepath"
	"regexp"
	"runtime"
	"runtime/debug"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"time"
	"unicode"
)

// ProtocolVersion is @tarve/protocol PROTOCOL_VERSION; NativeABIVersion is NATIVE_ABI_VERSION.
const (
	ProtocolVersion  = 75
	NativeABIVersion = 16
)

// AppIdentity names the app in media controls, notifications and the taskbar (Windows AppUserModelID).
type AppIdentity struct{ ID, Name, Icon string }

// Options mirror @tarve/core AppOptions.
type Options struct {
	Debug, Headless, LowPower bool
	// Renderer is "auto", "gpu" or "cpu"; empty picks cpu for Headless/LowPower, else auto.
	Renderer string
	// CloseBehavior "hide" hides the window on close instead of quitting.
	CloseBehavior string
	// KeepRunning (Windows, Linux; tray apps): closing the window no longer ends the app, which
	// runs until Quit, a stop signal or the session's end. The window goes away with its GPU
	// renderer (hidden on Windows and X11, destroyed on Wayland) and Show or Activate opens it
	// again; OnLastWindowClosed tells when it closed. Elsewhere it is reported as unsupported.
	KeepRunning bool
	AppIdentity *AppIdentity
	// UserAgent is how the app names itself in the User-Agent of the runtime's remote image and
	// media requests, which the runtime follows with "(tarve/<version>)"; fetch, the updater and
	// WebSocket connections don't send it. Empty: the app's "name/version" (RuntimeAppMetadata's
	// Name, else AppIdentity.Name, else RuntimeAppMetadata's AppID). Tile and API servers may ask
	// for one that identifies the app and a contact ("MyMap/1.2 (+https://mymap.example/contact)").
	UserAgent string
	// Icon is the window, taskbar and tray icon (a PNG/ICO path).
	Icon string
	// OnError receives handler panics and native errors; nil logs them.
	OnError func(source string, err error)
	// Dev renders a runtime error (render, handler, listener, hotkey, lifecycle) as an in-window
	// overlay until it is dismissed or Remount runs. Nil follows TARVE_DEV=1.
	Dev *bool
	// FrameOverlay shows the native frame-time graph (also TARVE_FRAME_OVERLAY=1); it never schedules frames.
	FrameOverlay bool
	// MaxFps caps animation frames per second (transitions, spin, keyframes); 0 keeps the default
	// 60 and DisplayRefresh follows the display's refresh rate.
	MaxFps float64
	// MSAA is GPU antialiasing on Windows (D3D11): 0 (default), 2, 4 or 8 samples. TARVE_MSAA overrides it.
	MSAA *int
	// TextRendering is Windows' GPU text: "grayscale" (default) or "cleartype". TARVE_TEXT_RENDERING overrides it.
	TextRendering string
	// KeyboardEvents reports every key press and release to OnEvent as "keyboard" events (DOM key
	// and code, and shortcut/shortcutFallback, the names hotkeys match the press as).
	KeyboardEvents bool
	// PointerEvents reports every mouse press, release and wheel turn to OnEvent as "pointer" events.
	PointerEvents bool
	// NoRenderAfterHandlers (renderAfterHandlers: false): an element handler, hotkey, menu, tray or
	// notification click, thumbnail button, Escape or Back that ran no longer renders the app by
	// itself; renders come from Update, a component's Rerender and the other triggers. An edit of
	// a text field or value control still renders, as do a built-in control's own state (an
	// uncontrolled Select, a Tooltip, the menu bar) and a focus a component asks for. Windows
	// opened with OpenWindow take the opener's.
	NoRenderAfterHandlers bool
	// MemoryTrimDelay (Windows, opt-in) trims the working set after this long without a frame; a
	// negative value never trims. TARVE_TRIM overrides it.
	MemoryTrimDelay *time.Duration
	// FontFaces are font files the app ships (TTF/OTF/WOFF2), usable by family name in fontFamily.
	FontFaces []string
	// RememberWindow keeps the window's size, position and maximized state between runs under
	// this key (<config dir>/window-state.json); "" does not.
	RememberWindow string
	// NoFatalDialog keeps only the crash log when the app ends with an error and has no terminal
	// (FatalError).
	NoFatalDialog bool
	// Protocols are the URL schemes the app opens ("myapp" for myapp://…): what OnOpenUrl reports.
	Protocols []string
	// FileTypes are the file types the app opens: what OnOpenFiles reports.
	FileTypes []FileTypeAssociation
	// Plugins (DefinePlugin): each one's Setup runs once, before the window opens; App.Invoke
	// calls their commands.
	Plugins []*Plugin
}

// DisplayRefresh is the MaxFps (and SetMaxFps) that follows the display's refresh rate.
const DisplayRefresh = -1

// Size is a node's laid-out content size (onSize).
type Size struct{ Width, Height float64 }

// Point is a position: inside the node for onPointerMove, in the window for onContextMenu.
type Point struct{ X, Y float64 }

// FocusWithinEvent is keyboard focus coming into (onFocusEnter) or leaving (onFocusLeave) a
// container's subtree: Target took or lost focus, RelatedTarget is the node on the other side of
// the move (nil for none).
type FocusWithinEvent struct {
	Target        string
	RelatedTarget *string
}

// FocusOptions are Focus's options, as DOM focus() takes them.
type FocusOptions struct {
	// PreventScroll leaves every scroll area where it is.
	PreventScroll bool
}

// PointerEvent is where and how the pointer pressed, released or clicked on a node, as in the
// TypeScript API (onClick, onPointerDown, onPointerUp, onPointerCancel, onDoubleClick).
// X, Y are in the node and WindowX, WindowY in the window (logical px); Button is 0 primary,
// 1 middle, 2 secondary, 3 back, 4 forward; ClickCount the presses in a row within the
// system's double-click time and distance (0 for a click from the keyboard or assistive
// technology, whose PointerType is ""); Pressure 0–1 on a press (0.5 for a mouse button), 0
// otherwise; a pen's TiltX, TiltY and Twist in degrees where the platform reports them.
type PointerEvent struct {
	X, Y, WindowX, WindowY             float64
	Button, ClickCount                 int
	PointerType                        string
	Pressure, TiltX, TiltY, Twist      float64
	CtrlKey, AltKey, ShiftKey, MetaKey bool
}

// WheelEvent is a mouse wheel or touchpad turn over a node (onWheel): DeltaX, DeltaY in px,
// positive right and down. PreventDefault keeps the scroll areas under the pointer from
// scrolling by it.
type WheelEvent struct {
	PointerEvent
	DeltaX, DeltaY float64
	prevented      bool
}

// PreventDefault keeps the turn from scrolling anything.
func (e *WheelEvent) PreventDefault() { e.prevented = true }

// DefaultPrevented reports whether a handler called PreventDefault.
func (e *WheelEvent) DefaultPrevented() bool { return e.prevented }

// ContextMenuEvent is a context menu asked for on a node (onContextMenu, which also takes
// func(Point)): the secondary button, or the Menu key or Shift+F10 while it has focus (with
// nothing focused, on the text the page's selection ends in). X, Y are in the window: the
// pointer, or from the keyboard under a text field's caret, the selection's end or the node's
// centre. PreventDefault keeps the built-in edit menu of a text field or selectable text shut.
type ContextMenuEvent struct {
	X, Y      float64
	prevented bool
}

// PreventDefault keeps the built-in edit menu shut.
func (e *ContextMenuEvent) PreventDefault() { e.prevented = true }

// DefaultPrevented reports whether a handler called PreventDefault.
func (e *ContextMenuEvent) DefaultPrevented() bool { return e.prevented }

func pointerEvent(ev map[string]any) PointerEvent {
	kind, _ := ev["pointerType"].(string)
	return PointerEvent{
		X: fnum(ev["x"]), Y: fnum(ev["y"]), WindowX: fnum(ev["windowX"]), WindowY: fnum(ev["windowY"]),
		Button: int(fnum(ev["button"])), ClickCount: int(fnum(ev["clickCount"])), PointerType: kind,
		Pressure: fnum(ev["pressure"]), TiltX: fnum(ev["tiltX"]), TiltY: fnum(ev["tiltY"]), Twist: fnum(ev["twist"]),
		CtrlKey: ev["ctrlKey"] == true, AltKey: ev["altKey"] == true, ShiftKey: ev["shiftKey"] == true, MetaKey: ev["metaKey"] == true,
	}
}

// UpdateTiming is the Go side of one update: view build + compile, diff, encode and send.
type UpdateTiming struct{ Render, Diff, Encode, Send time.Duration }

type nativeBridge interface {
	// start opens the window from doc, a JSON object; windowIcon (nil for none) goes in as its
	// "windowIcon" byte handle.
	start(doc, windowIcon []byte) error
	send([]byte) error
	wait([]byte) ([]byte, []byte, error)
	join() error
	// putBytes holds a copy of b in native under a handle a command names in place of base64;
	// native has read it once the send naming it returned, so releaseBytes can follow.
	putBytes(b []byte) (uint32, error)
	releaseBytes(handle uint32)
}

type libBridge struct{ lib *library }

func (b libBridge) start(doc, windowIcon []byte) error {
	if err := b.lib.claimMainThread(); err != nil {
		return err
	}
	if windowIcon == nil {
		return b.lib.call(b.lib.start, doc)
	}
	handle, err := b.lib.putBytes(windowIcon)
	if err != nil {
		return err
	}
	defer b.lib.releaseBytes(handle)
	doc = append(strconv.AppendUint(append(doc[:len(doc)-1], `,"windowIcon":`...), uint64(handle), 10), '}')
	return b.lib.call(b.lib.start, doc)
}
func (b libBridge) send(p []byte) error                     { return b.lib.call(b.lib.send, p) }
func (b libBridge) wait(buf []byte) ([]byte, []byte, error) { return b.lib.waitEvent(buf) }
func (b libBridge) join() error                             { return b.lib.joinThread() }
func (b libBridge) putBytes(p []byte) (uint32, error)       { return b.lib.putBytes(p) }
func (b libBridge) releaseBytes(handle uint32)              { b.lib.releaseBytes(handle) }

// App is a running Tarve app. Handlers, posted functions and renders all run on the goroutine
// that calls Run; other goroutines hand work to it with Post.
type App struct {
	bridge  nativeBridge
	view    func() Child
	options Options
	scope   *renderScope

	committed, observed *CompiledTree
	viewport            *Size
	// compiledAppearance is appearanceEpoch() when the committed view compiled: a later one renders it again.
	compiledAppearance int64
	carried            map[*NNode]*NNode
	// edited are the ids where observed differs from committed (typed values, carried inputs).
	edited      map[string]bool
	loadedMedia map[string]*MediaRequest
	identity    S
	// windowIcon is the icon file's bytes until start puts them into native.
	windowIcon []byte
	buf        []byte
	Timings    []UpdateTiming

	queued atomic.Bool
	// compiling: the view is compiling, on the app's goroutine (compileView).
	compiling bool
	// updatesSent counts the update commands renders sent: one answers a held input.
	updatesSent int
	posted      chan func()
	wake        chan struct{}
	events      chan map[string]any
	ended       bool
	closing     bool
	// fatal is the error that ended the app (a native failure); Run returns it.
	fatal error
	// runner is the id of the goroutine in Run, 0 before Run starts.
	runner atomic.Uint64
	// nativeEnded closes when the pump sees native end: a wait for native's answer then returns,
	// even one that holds up the app goroutine.
	nativeEnded chan struct{}

	// req holds the requests waiting for native's answer; a window opened with OpenWindow shares its opener's.
	req *requestTable

	hotkeys     map[string][]*hotkey
	global      globalHotkeys
	trays       map[string]*trayIcon
	mediaAction func(action string, time *float64)
	// drags are the pointer drags in flight, by source id (elementDrag).
	drags map[string]*elementDrag
	// notifyListeners run on every notification click (OnNotificationClick).
	notifyListeners []*func(NotificationClick)
	// thumbnailHandlers are the OnClick of the thumbnail buttons by id; thumbnailListeners run
	// on every click (OnThumbnailButton).
	thumbnailHandlers  map[string]func()
	thumbnailListeners []*func(string)
	listeners          listenerList[func(map[string]any)]
	// lifecycleState is Android's activity's state: tarve_lifecycle's at the start, then the last
	// "lifecycle" event's; empty without either, which Lifecycle reports as "active".
	lifecycleState     string
	lifecycleListeners listenerList[*lifecycleListener]
	// clipboardListeners are Clipboard.OnChange's, in order; native watches while there is one.
	clipboardListeners []clipboardListener
	clipboardNext      int

	// lifecycle holds the quit, session end, last window and relaunch handlers (quit.go).
	lifecycle appLifecycle

	windowChangeListeners []*func(WindowChange)
	windowEventsSent      bool
	// appBarChangeListeners are OnAppBarChange's; native registers the window for them while
	// there is one (appBarEvents).
	appBarChangeListeners []*func(AppBarChange)
	appBarEventsSent      bool
	// zoom is the content zoom, as zoom events report it.
	zoom          float64
	zoomListeners []*func(float64)
	// system is what the app follows of the system's state, and its keep-awake holds.
	system systemState
	// launched holds the open and share events the app was launched with, for listeners added later.
	launched launchedContent

	ready, closed chan struct{}
	readyOnce     sync.Once

	// refList are the "ref" props of the committed tree, in tree order; attachedRefs the ref each
	// node holds, and elements the Element it was given (one per node while it keeps a ref).
	refList      []refEntry
	attachedRefs map[string]any
	elements     map[string]*Element

	// host is the app whose Run drives this window (OpenWindow); nil for the first window.
	host        *App
	windowID    string
	children    map[string]*App
	windowCount int

	window        windowState
	frames        frameCallbacks
	back          []*backEntry
	backOrder     int
	devError      *devError
	opens         *openRequests
	device        *deviceRequests
	notes         notifications
	menus         menuBarController
	perf          performanceMonitor
	jsStats       jsPhases
	autoFocused   map[string]bool
	surfaceMu     sync.Mutex
	surfaces      map[string]uint64
	canvases      map[string]*CanvasContext
	changedCanvas map[string]bool
	canvasFrame   int
	rememberKey   string
	// toastsOff stops the first window's re-render on ShowToast's changes.
	toastsOff func()
	// plugins are the first window's Options.Plugins; other windows use their opener's.
	plugins *pluginHost
}

// CreateApp compiles the first view, opens the native window and starts the event pump.
// Call Run to deliver events.
func CreateApp(view func() Child, options Options) (*App, error) {
	trace("create")
	// Load the library (and start the GPU device) while the first view compiles.
	ch := make(chan loaded, 1)
	go func() {
		path, err := LibraryPath()
		if err != nil {
			ch <- loaded{err: err}
			return
		}
		lib, err := openLibrary(path)
		if err != nil {
			ch <- loaded{err: fmt.Errorf("tarve: load %s: %w", path, err)}
			return
		}
		if v := lib.abiVersion(); v != NativeABIVersion {
			ch <- loaded{err: fmt.Errorf("tarve: native ABI mismatch; expected %d, got %d", NativeABIVersion, v)}
			return
		}
		trace("loaded")
		lib.prewarmRenderer(rendererFor(options))
		ch <- loaded{lib: lib}
	}()
	bridge := &lazyBridge[loaded]{arrive: ch, take: func(v loaded) (*library, error) { return v.lib, v.err }}
	return startApp(view, options, bridge)
}

// loaded is the library the loading goroutine opened, or why it could not.
type loaded struct {
	lib *library
	err error
}

func rendererFor(o Options) string {
	if o.Renderer != "" {
		return o.Renderer
	}
	if o.Headless || o.LowPower {
		return "cpu"
	}
	return "auto"
}

// lazyBridge is a libBridge whose library arrives from the loading goroutine at start (or when
// the first view asks the system for its look).
type lazyBridge[T any] struct {
	arrive chan T
	take   func(T) (*library, error)
	once   sync.Once
	err    error
	libBridge
}

func (b *lazyBridge[T]) load() error {
	b.once.Do(func() { b.lib, b.err = b.take(<-b.arrive) })
	return b.err
}

func (b *lazyBridge[T]) start(doc, windowIcon []byte) error {
	if err := b.load(); err != nil {
		return err
	}
	return b.libBridge.start(doc, windowIcon)
}

// systemAppearance asks the system for its look (tarve_system_appearance); nil when the library
// did not load or has no answer.
func (b *lazyBridge[T]) systemAppearance() map[string]any {
	if b.load() != nil {
		return nil
	}
	return b.lib.systemAppearance()
}

// systemContrast is the system's contrast settings (tarve_contrast); nil when the library did not
// load or the system asks for neither more contrast nor a palette.
func (b *lazyBridge[T]) systemContrast() map[string]any {
	if b.load() != nil {
		return nil
	}
	return b.lib.systemContrast()
}

// lifecycleState is whether the app is in front of the user (tarve_lifecycle); empty when the
// library did not load or has no answer.
func (b *lazyBridge[T]) lifecycleState() string {
	if b.load() != nil {
		return ""
	}
	return b.lib.lifecycleState()
}

func newApp(view func() Child, options Options, bridge nativeBridge) *App {
	a := &App{bridge: bridge, view: view, options: options, scope: newRenderScope(), loadedMedia: map[string]*MediaRequest{}, edited: map[string]bool{},
		posted: make(chan func(), 1024), wake: make(chan struct{}, 1), events: make(chan map[string]any, 1024),
		req: &requestTable{pending: map[string]chan map[string]any{}}, hotkeys: map[string][]*hotkey{}, trays: map[string]*trayIcon{},
		ready: make(chan struct{}), closed: make(chan struct{}), nativeEnded: make(chan struct{}), autoFocused: map[string]bool{}, device: newDeviceRequests()}
	a.rememberKey = options.RememberWindow
	a.scope.app = a
	return a
}

func startApp(view func() Child, options Options, bridge nativeBridge) (*App, error) {
	// An HTTP header value: no line breaks or other control characters (tabs aside).
	if strings.ContainsFunc(options.UserAgent, func(r rune) bool { return r != '\t' && (r < ' ' || r == 0x7f) }) {
		return nil, errors.New("tarve: UserAgent must not hold control characters")
	}
	return startWindow(view, options, bridge, nil, "")
}

// startWindow opens the first window (host nil) or one more window of host's app (OpenWindow).
func startWindow(view func() Child, options Options, bridge nativeBridge, host *App, id string) (*App, error) {
	a := newApp(view, options, bridge)
	if host != nil {
		a.host, a.windowID, a.req = host, id, host.req
		a.scope.styles = host.scope.styles
	} else {
		// The system's look is asked for through this app's library, when something first reads it.
		if asker, ok := bridge.(interface{ systemAppearance() map[string]any }); ok {
			setSystemAppearanceSource(asker.systemAppearance)
		} else {
			setSystemAppearanceSource(nil)
		}
		nameApp(options.AppIdentity)
	}
	a.opens = newOpenRequests(a)
	if host == nil && len(options.Plugins) > 0 {
		plugins, err := newPluginHost(a, options.Plugins)
		if err != nil {
			a.endLifecycle()
			return nil, err
		}
		a.plugins = plugins
	}
	// The app's fonts, which text layouts made by the first view (before its window registers
	// them) lay out with as well. One that cannot be read fails the start, as it did.
	fonts, fontErr := a.fontFaces()
	if fontErr == nil && len(fonts) > 0 && host == nil {
		setTextLayoutFonts(fonts)
	}
	tree, err := a.compileView()
	if err != nil {
		a.endLifecycle()
		return nil, err
	}
	trace("compiled")
	// The library loads, and reads the system's contrast settings, while the first view compiles:
	// under more contrast or a forced palette the view compiles again, rather than the window's
	// first "environment" event correcting its first frame.
	if asker, ok := bridge.(interface{ systemContrast() map[string]any }); ok && host == nil {
		if contrast := asker.systemContrast(); contrast != nil && setSystemContrast(contrast) {
			if tree, err = a.compileView(); err != nil {
				return nil, err
			}
		}
	}
	// Whether the app is in front of the user: one started behind another app (Home during its
	// boot) is not "active" until a "lifecycle" event says so.
	if asker, ok := bridge.(interface{ lifecycleState() string }); ok && host == nil {
		a.lifecycleState = asker.lifecycleState()
	}
	if a.rememberKey != "" {
		tree.Window = applySavedState(tree.Window, windowStateStore().get(a.rememberKey))
		tree.Document["window"] = tree.Window
	}
	a.committed, a.observed = tree, tree
	a.zoom = 1
	if zoom, ok := num(tree.Window["zoom"]); ok {
		a.zoom = zoom
	}
	doc := a.encodeDocument(tree)
	trace("encoded")
	err = fontErr
	if err == nil {
		err = startBridge(bridge, doc, a.windowIcon, fonts)
		// Native registered them as it started.
		if len(fonts) > 0 {
			setTextLayoutFonts(nil)
		}
	}
	a.windowIcon = nil
	if err != nil {
		a.endLifecycle()
		return nil, err
	}
	trace("started")
	if host == nil {
		go a.pump()
		a.toastsOff = onToastsChange(a.Update)
	}
	a.syncMedia("")
	a.commitLifecycle(tree.refs)
	return a, nil
}

// fontFaces reads Options.FontFaces.
func (a *App) fontFaces() ([][]byte, error) {
	var fonts [][]byte
	for _, path := range a.options.FontFaces {
		bytes, err := os.ReadFile(nativeAssetPath(path))
		if err != nil {
			return nil, fmt.Errorf("tarve: font face %s: %w", path, err)
		}
		fonts = append(fonts, bytes)
	}
	return fonts, nil
}

// startBridge opens the window from doc, with the app's fonts put into native as byte handles
// (the document's "fonts"), released once start has read them.
func startBridge(bridge nativeBridge, doc, windowIcon []byte, fonts [][]byte) error {
	if len(fonts) == 0 {
		return bridge.start(doc, windowIcon)
	}
	handles := make([]uint32, 0, len(fonts))
	defer func() {
		for _, h := range handles {
			bridge.releaseBytes(h)
		}
	}()
	b := append(append([]byte(nil), doc[:len(doc)-1]...), `,"fonts":[`...)
	for i, font := range fonts {
		h, err := bridge.putBytes(font)
		if err != nil {
			return err
		}
		handles = append(handles, h)
		if i > 0 {
			b = append(b, ',')
		}
		b = strconv.AppendUint(b, uint64(h), 10)
	}
	return bridge.start(append(b, "]}"...), windowIcon)
}

func (a *App) renderer() string { return rendererFor(a.options) }

func (a *App) compileView() (tree *CompiledTree, err error) {
	a.compiling = true
	defer func() {
		a.compiling = false
		if r := recover(); r != nil {
			err = fmt.Errorf("%v\n%s", r, debug.Stack())
		}
	}()
	if overlay := a.devOverlayTree(); overlay != nil {
		return overlay, nil
	}
	appearance := appearanceEpoch()
	// The drawn menu bar and the toasts go into the Window where the compiler reaches it, whatever
	// kind of component the view's root is.
	a.scope.windowChildren = nil
	bar := a.menus.drawnBar(a)
	var toasts []ToastItem
	var toastPosition string
	if a.host == nil {
		toasts, toastPosition = shownToasts()
	}
	if bar != nil || len(toasts) > 0 {
		a.scope.windowChildren = func(children []Child) []Child {
			if bar != nil {
				children = withMenuBar(children, bar)
			}
			if len(toasts) > 0 {
				children = append(children, Toaster(Props{"id": ToasterID, "toasts": toasts, "position": toastPosition, "onDismiss": DismissToast}))
			}
			return children
		}
	}
	tree = compileTree(a.view, a.options.Debug, a.renderer(), a.scope, !a.options.Headless, a.viewport, a.committed)
	a.compiledAppearance = appearance
	// It asked the system for its look for the first time, and that changed what the theme resolves to.
	if appearanceEpoch() != appearance {
		a.Update()
	}
	a.decorateDocument(tree)
	return tree, nil
}

// decorateDocument adds the app's options to a compiled tree's document, as createApp does.
func (a *App) decorateDocument(tree *CompiledTree) {
	if a.options.CloseBehavior == "hide" {
		tree.Root.set("closeIntercept", true)
	}
	if a.options.KeepRunning {
		tree.Document["keepRunning"] = true
	}
	// Android Back closes the app unless the app intercepts it: it does while an overlay can close or OnBack listens.
	if androidBack && tree.Root.F["closeIntercept"] != true && (len(a.back) > 0 || topEscape(tree) != "") {
		tree.Root.set("closeIntercept", true)
	}
	for k, v := range a.identityDocument() {
		tree.Document[k] = v
	}
	if a.options.MSAA != nil {
		tree.Document["msaa"] = *a.options.MSAA
	} else if a.options.LowPower {
		tree.Document["msaa"] = 0
	}
	if a.options.TextRendering != "" {
		tree.Document["textRendering"] = a.options.TextRendering
	}
	if a.options.KeyboardEvents {
		tree.Document["keyboardEvents"] = true
	}
	if a.options.PointerEvents {
		tree.Document["pointerEvents"] = true
	}
	if d := a.options.MemoryTrimDelay; d != nil {
		if *d < 0 {
			tree.Document["memoryTrimDelay"] = -1
		} else {
			tree.Document["memoryTrimDelay"] = float64(*d) / float64(time.Millisecond)
		}
	}
	if a.options.LowPower {
		tree.Document["lowPower"] = true
	}
}

func (a *App) identityDocument() S {
	if a.identity != nil {
		return a.identity
	}
	a.identity = S{}
	icon := a.options.Icon
	if icon == "" && a.options.AppIdentity != nil {
		icon = a.options.AppIdentity.Icon
	}
	if icon != "" {
		if bytes, err := os.ReadFile(nativeAssetPath(icon)); err == nil {
			a.windowIcon = bytes
		}
	}
	if id := a.options.AppIdentity; id != nil {
		identity := S{"id": id.ID, "name": id.Name}
		if id.Icon != "" {
			if shell := iconFileForShell(id.Icon); shell != "" {
				identity["icon"] = shell
			}
		}
		a.identity["appIdentity"] = identity
	}
	agent := a.options.UserAgent
	if agent == "" {
		metadata := RuntimeAppMetadata()
		name := metadata.Name
		if name == "" && a.options.AppIdentity != nil {
			name = a.options.AppIdentity.Name
		}
		if name == "" {
			name = metadata.AppID
		}
		agent = userAgentProduct(name, metadata.Version)
	}
	if agent != "" {
		a.identity["userAgent"] = agent
	}
	return a.identity
}

var nonToken = regexp.MustCompile("[^A-Za-z0-9!#$%&'*+.^_`|~-]+")

// userAgentProduct is how an app names itself in a User-Agent by default: "name/version" as HTTP
// product tokens (other characters become "-"), or "" without a name (@tarve/core's userAgentProduct).
func userAgentProduct(name, version string) string {
	token := func(text string) string { return strings.Trim(nonToken.ReplaceAllString(text, "-"), "-") }
	product, release := token(name), token(version)
	if product != "" && release != "" {
		return product + "/" + release
	}
	return product
}

func iconFileForShell(icon string) string {
	path := nativeAssetPath(icon)
	if strings.HasSuffix(strings.ToLower(path), ".ico") {
		return path
	}
	bytes, err := os.ReadFile(path)
	if err != nil {
		return ""
	}
	var ico []byte
	if len(bytes) >= 6 && bytes[0] == 0 && bytes[1] == 0 && bytes[2] == 1 && bytes[3] == 0 {
		ico = bytes
	} else if len(bytes) >= 24 && string(bytes[1:4]) == "PNG" {
		size := min(256, max(binary.BigEndian.Uint32(bytes[16:]), binary.BigEndian.Uint32(bytes[20:])))
		header := make([]byte, 22)
		binary.LittleEndian.PutUint16(header[2:], 1)
		binary.LittleEndian.PutUint16(header[4:], 1)
		if size < 256 {
			header[6], header[7] = byte(size), byte(size)
		}
		binary.LittleEndian.PutUint16(header[10:], 1)
		binary.LittleEndian.PutUint16(header[12:], 32)
		binary.LittleEndian.PutUint32(header[14:], uint32(len(bytes)))
		binary.LittleEndian.PutUint32(header[18:], 22)
		ico = append(header, bytes...)
	} else {
		return ""
	}
	base := os.Getenv("LOCALAPPDATA")
	if base == "" {
		if home, err := os.UserHomeDir(); err == nil {
			base = filepath.Join(home, ".cache")
		} else {
			base = os.TempDir()
		}
	}
	dir := filepath.Join(base, "tarve", "icons")
	sum := sha256.Sum256(ico)
	out := filepath.Join(dir, hex.EncodeToString(sum[:])[:32]+".ico")
	if _, err := os.Stat(out); err != nil {
		os.MkdirAll(dir, 0o755)
		os.WriteFile(out, ico, 0o644)
	}
	return out
}

func (a *App) encodeDocument(t *CompiledTree) []byte {
	b := append(a.buf[:0], '{')
	for i, k := range sortedKeys(t.Document) {
		if i > 0 {
			b = append(b, ',')
		}
		b = appendString(b, k)
		b = append(b, ':')
		b = appendValue(b, t.Document[k])
	}
	a.buf = append(b, '}')
	return a.buf
}

func (a *App) pump() {
	buf := make([]byte, 64<<10)
	// expired is the session end's SessionEnd.Expired: a handler holds Run's goroutine meanwhile.
	var expired chan struct{}
	for {
		var data []byte
		var err error
		buf, data, err = a.bridge.wait(buf)
		if err != nil {
			close(a.nativeEnded)
			a.events <- map[string]any{"type": "error", "message": err.Error(), "fatal": true}
			a.events <- map[string]any{"type": "closed"}
			close(a.events)
			return
		}
		var ev map[string]any
		if json.Unmarshal(data, &ev) != nil {
			continue
		}
		if id, ok := ev["requestId"].(string); ok {
			if ch := a.req.take(id); ch != nil {
				ch <- ev
				continue
			}
		}
		switch ev["type"] {
		case "sessionEnd":
			expired = make(chan struct{})
			ev["expired"] = expired
		case "sessionEndExpired":
			if expired != nil {
				close(expired)
				expired = nil
			}
		}
		ended := ev["type"] == "closed" && ev["window"] == nil
		if ended {
			// Here, not on Run's goroutine: a handler waiting there for an answer would hold it.
			close(a.nativeEnded)
		}
		a.events <- ev
		if ended {
			close(a.events)
			return
		}
	}
}

// loop is the app whose Run delivers this window's events, posts and renders.
func (a *App) loop() *App {
	if a.host != nil {
		return a.host
	}
	return a
}

// Post runs fn on the app's goroutine (the one in Run). Safe from any goroutine.
func (a *App) Post(fn func()) {
	posted := a.loop().posted
	select {
	case posted <- fn:
	default:
		go func() { posted <- fn }()
	}
}

// Update schedules a render after the current handler, as app.update() does. Safe from any goroutine.
func (a *App) Update() {
	if a.queued.CompareAndSwap(false, true) {
		select {
		case a.loop().wake <- struct{}{}:
		default:
		}
	}
}

// handlerRenders reports whether app code a native event ran (a handler, a hotkey) renders after
// it: always, unless NoRenderAfterHandlers, under which a built-in control's own change or a
// focus request does.
func (a *App) handlerRenders() bool {
	return !a.options.NoRenderAfterHandlers || a.scope.renderRequested()
}

func (a *App) handlerRan() {
	if a.handlerRenders() {
		a.Update()
	}
}

// Flush renders a queued Update now instead of after the current handler (app.flush()); called
// while the view renders, it leaves the update to render right after that render.
func (a *App) Flush() {
	if a.queued.Load() {
		a.renderQueued()
	}
}

// renderPending renders the queued updates of this window and of those it opened.
func (a *App) renderPending() {
	if a.queued.Load() {
		a.renderQueued()
	}
	for _, id := range sortedKeys(a.children) {
		if child := a.children[id]; child != nil && child.queued.Load() {
			child.renderQueued()
		}
	}
}

// Run delivers events, posted functions and renders until the app quits, then joins the native thread
// (and starts the program again after Relaunch). It returns the error that ended the app (a native
// failure, a relaunch that could not start), nil after a normal close. Meanwhile Ctrl+C and SIGTERM
// ask to quit as Quit does (OnQuitRequest may keep the app), and a second one exits at once. A window
// opened with OpenWindow runs in its opener's Run. On macOS the window runs on the main thread: call
// CreateApp and Run from the main goroutine (main), and handlers run on a goroutine of Run's own.
func (a *App) Run() error {
	if a.host != nil {
		return errors.New("tarve: a window opened with OpenWindow runs in its opener's Run")
	}
	if lib := nativeLibrary(a.bridge); lib != nil {
		return runOnMainThread(lib, a.run)
	}
	return a.run()
}

func (a *App) run() error {
	a.runner.Store(goroutineID())
	defer a.quitOnSignal()()
	for !a.ended {
		select {
		case ev, ok := <-a.events:
			if !ok {
				a.finishClosed()
				continue
			}
			target := a
			if id, ok := ev["window"].(string); ok && a.children[id] != nil {
				target = a.children[id]
			}
			sent := target.updatesSent
			a.dispatchNativeEvent(ev)
			a.renderPending()
			if ev["held"] == true {
				target.answerHeldInput(sent)
			}
		case fn := <-a.posted:
			a.invoke("posted", "", fn)
		case <-a.wake:
		}
		a.renderPending()
	}
	err := errors.Join(a.fatal, a.bridge.join(), a.relaunchAfterRun())
	if a.fatal != nil {
		a.reportFatal(a.fatal)
	}
	return err
}

// emptyPatch answers a held input that changed nothing (answerHeldInput); sent once at ready, it
// tells native that this host answers every held input.
var emptyPatch = S{"type": "patch", "nodes": []any{}}

// answerHeldInput ends native's hold after a click's release or a key (`held` on the input's last
// event) once its handlers' render ran: an update the render sent answered it; else an empty patch does.
func (a *App) answerHeldInput(sent int) {
	if a.ended || a.closing || a.updatesSent != sent {
		return
	}
	a.sendInternal(emptyPatch)
}

func (a *App) Ready() <-chan struct{} { return a.ready }

// Closed closes once the app closed and its components' OnCleanup ran; after Relaunch, once the
// program started again, after Cleanup. An OnCleanup or Cleanup that waits for it never returns.
func (a *App) Closed() <-chan struct{} { return a.closed }

func (a *App) invoke(event, target string, fn func()) (ok bool) {
	defer func() {
		if r := recover(); r != nil {
			ok = false
			a.reportError("event-handler:"+event, fmt.Errorf("%v (target %q)\n%s", r, target, debug.Stack()))
		}
	}()
	fn()
	return true
}

func (a *App) sendInternal(command S) bool {
	if a.ended {
		return false
	}
	if err := a.bridge.send(appendValue(nil, command)); err != nil {
		a.reportError("bridge", err)
		return false
	}
	return true
}

func (a *App) sendPublic(command S) {
	if a.ended {
		return
	}
	if err := a.bridge.send(appendValue(nil, command)); err != nil {
		a.reportError("bridge", err)
	}
}

func encodeMutations(muts []mutation, b []byte, shadow *CompiledTree) []byte {
	allPatch := true
	for _, m := range muts {
		if m.kind != "patch" {
			allPatch = false
			break
		}
	}
	if allPatch {
		b = append(b, `{"type":"patch","nodes":[`...)
		for i, m := range muts {
			if i > 0 {
				b = append(b, ',')
			}
			b = appendNodeSeen(b, m.node, false, shadow)
		}
		return append(b, "]}"...)
	}
	b = append(b, `{"type":"mutate","mutations":[`...)
	for i, m := range muts {
		if i > 0 {
			b = append(b, ',')
		}
		b = append(b, `{"type":`...)
		b = appendString(b, m.kind)
		switch m.kind {
		case "create":
			b = append(b, `,"node":`...)
			b = appendNode(b, m.node, false)
		case "patch":
			b = append(b, `,"node":`...)
			b = appendNodeSeen(b, m.node, false, shadow)
		case "children":
			b = append(b, `,"id":`...)
			b = appendString(b, m.id)
			b = append(b, `,"children":`...)
			b = appendValue(b, m.children)
		case "remove":
			b = append(b, `,"id":`...)
			b = appendString(b, m.id)
		}
		b = append(b, '}')
	}
	return append(b, "]}"...)
}

// reconciliationCommand encodes what turns previous into next; nil when nothing changed.
func (a *App) reconciliationCommand(previous, next *CompiledTree) []byte {
	var muts []mutation
	ok := false
	if next.base != nil && next.base == a.committed && previous == a.observed {
		muts, ok = a.fastDiff(previous, next)
	} else {
		muts, ok = diffTreeMutations(previous, next, a.carried)
	}
	if !ok {
		b := append(a.buf[:0], `{"type":"update","root":`...)
		b = appendNode(b, next.Root, true)
		b = previous.appendSeenByID(b, next)
		a.buf = append(b, '}')
		return a.buf
	}
	if len(muts) == 0 {
		return nil
	}
	a.buf = encodeMutations(muts, a.buf[:0], previous)
	return a.buf
}

// editCount is a field's count of the user's edits at a change and the gen of the shadow it reached.
type editCount struct {
	edits float64
	gen   uint64
}

// answerEdit notes a field's change that came with native's count of the user's edits: the values
// sent next answer it.
func (t *CompiledTree) answerEdit(id string, edits float64) {
	if t.counts == nil {
		t.counts = map[string]editCount{}
	}
	t.counts[id] = editCount{edits, t.gen}
}

// appendSeenByID appends a whole tree's "seenEditsById": the counts its fields go with (seenEdits),
// looked up field by field beside the tree as compiled; nothing when none goes with one.
func (t *CompiledTree) appendSeenByID(b []byte, next *CompiledTree) []byte {
	first := true
	for id := range t.counts {
		n := next.Nodes[id]
		if n == nil {
			continue
		}
		count, ok := t.seenEdits(n)
		if !ok {
			continue
		}
		if first {
			b = append(b, `,"seenEditsById":{`...)
			first = false
		} else {
			b = append(b, ',')
		}
		b = appendString(b, id)
		b = append(b, ':')
		b = appendNumber(b, count)
	}
	if !first {
		b = append(b, '}')
	}
	return b
}

// seenEdits is the count of the user's edits a field's node goes to native with from the shadow t:
// when its value answers a change, or is the one native shows sent again, so that native keeps
// what the user typed since (native/src/tree.rs reconcile_node). A value of the app's own goes
// without one and wins.
func (t *CompiledTree) seenEdits(n *NNode) (float64, bool) {
	count, ok := t.counts[n.ID]
	if !ok {
		return 0, false
	}
	value := n.F["value"]
	if value == nil {
		return 0, false
	}
	if old := t.Nodes[n.ID]; count.gen != t.gen && (old == nil || !sameValue(old.F["value"], value)) {
		return 0, false
	}
	return count.edits, true
}

// nativeShadow is the tree native will hold: an input without a value keeps the one it had.
func (a *App) nativeShadow(tree, previous *CompiledTree) *CompiledTree {
	a.edited = map[string]bool{}
	shadow := &CompiledTree{Document: tree.Document, Root: tree.Root, Window: tree.Window, Handlers: tree.Handlers, HandlerOrder: tree.HandlerOrder, Nodes: tree.Nodes, Media: tree.Media}
	a.carried = map[*NNode]*NNode{}
	if previous == nil {
		return shadow
	}
	shadow.gen = previous.gen + 1
	// The counts go on to the shadow that replaces previous, less the fields that went.
	shadow.counts = previous.counts
	for id := range shadow.counts {
		if n := tree.Nodes[id]; n == nil || (n.Kind != "input" && n.Kind != "textarea") {
			delete(shadow.counts, id)
		}
	}
	for id, n := range tree.Nodes {
		if (n.Kind == "input" || n.Kind == "textarea") && n.F["value"] == nil {
			if old := previous.Nodes[id]; old != nil && old.Kind == n.Kind && old.F["value"] != nil {
				c := *n
				c.F = merge(n.F, S{"value": old.F["value"]})
				a.carried[&c] = n
				a.edited[id] = true
				shadow.own()[id] = &c
			}
		}
	}
	return shadow
}

func (t *CompiledTree) own() map[string]*NNode {
	if !t.ownNodes {
		nodes := make(map[string]*NNode, len(t.Nodes))
		for k, v := range t.Nodes {
			nodes[k] = v
		}
		t.Nodes, t.ownNodes = nodes, true
	}
	return t.Nodes
}

func (a *App) editShadow(id string, changes S) {
	n := a.observed.Nodes[id]
	if n == nil {
		return
	}
	a.edited[id] = true
	c := *n
	c.F = merge(n.F, changes)
	a.observed.own()[id] = &c
}

func (a *App) restoreCommitted() {
	if a.ended || a.closing || a.committed == nil || a.observed == nil {
		return
	}
	command := a.reconciliationCommand(a.observed, a.committed)
	restored := a.nativeShadow(a.committed, a.observed)
	if command == nil {
		return
	}
	if err := a.bridge.send(command); err != nil {
		a.reportError("bridge", err)
		return
	}
	a.observed = restored
}

func (a *App) renderQueued() {
	// Asked for while the view compiles (Flush, a request after the render or Layout from the view,
	// a component or its first effect), the render waits for that one: the update stays queued
	// and Run renders it next, and the call goes on with the window as it is.
	if a.compiling {
		return
	}
	a.queued.Store(false)
	// The focus request of the handler behind this render: applied only if it commits, so a
	// render that fails does not leave it for a later, unrelated commit.
	requested := a.scope.takeFocusRequest()
	if a.ended || a.closing || a.committed == nil {
		return
	}
	var t UpdateTiming
	t0 := time.Now()
	next, err := a.compileView()
	// One a component made as it rendered (a grid whose edited row went) wins; a render that fails
	// drops it too.
	if rendered := a.scope.takeFocusRequest(); rendered != "" {
		requested = rendered
	}
	t1 := time.Now()
	t.Render = t1.Sub(t0)
	if err != nil {
		a.abandonLifecycle()
		a.reportError("render", err)
		a.restoreCommitted()
		return
	}
	if a.committed.Window["decorations"] != next.Window["decorations"] {
		a.abandonLifecycle()
		a.reportError("render", errors.New("adding or removing TitleBar after the native window has been created is not supported"))
		a.restoreCommitted()
		return
	}
	command := a.reconciliationCommand(a.observed, next)
	// The diff is done: drop the link to the previous tree, or every tree would keep the last alive.
	next.base, next.fresh, next.freshSet = nil, nil, nil
	tShadow := time.Now()
	rendered := a.observed
	nextObserved := a.nativeShadow(next, a.observed)
	t2 := time.Now()
	t.Diff = t2.Sub(t1)
	if command != nil {
		if err := a.bridge.send(command); err != nil {
			a.abandonLifecycle()
			a.reportError("bridge", err)
			a.restoreCommitted()
			return
		}
		a.updatesSent++
	}
	t.Send = time.Since(t2)
	level := func(w S) any {
		if l, ok := w["level"]; ok {
			return l
		}
		return "normal"
	}
	if level(a.committed.Window) != level(next.Window) {
		a.sendInternal(S{"type": "windowLevel", "level": level(next.Window)})
	}
	if a.committed.Window["title"] != next.Window["title"] {
		a.sendInternal(S{"type": "windowTitle", "title": next.Window["title"]})
	}
	for _, command := range windowOptionCommands(a.committed.Window, next.Window) {
		a.sendInternal(command)
	}
	scheme := func(w S) any {
		if s, ok := w["colorScheme"]; ok {
			return s
		}
		return "light"
	}
	if scheme(a.committed.Window) != scheme(next.Window) {
		a.sendInternal(S{"type": "windowColorScheme", "colorScheme": scheme(next.Window)})
	}
	backdrop := func(w S) any {
		if b, ok := w["backdrop"]; ok {
			return b
		}
		return "none"
	}
	if backdrop(a.committed.Window) != backdrop(next.Window) || a.committed.Window["backdropTint"] != next.Window["backdropTint"] ||
		truthy(a.committed.Window["backdropKeepInactive"]) != truthy(next.Window["backdropKeepInactive"]) {
		command := S{"type": "windowBackdrop", "backdrop": backdrop(next.Window)}
		if tint, ok := next.Window["backdropTint"]; ok {
			command["tint"] = tint
		}
		if truthy(next.Window["backdropKeepInactive"]) {
			command["keepInactive"] = true
		}
		a.sendInternal(command)
	}
	a.committed, a.observed = next, nextObserved
	if len(a.canvases) > 0 {
		a.canvasesRendered(rendered, nextObserved, command)
	}
	a.syncMedia(requested)
	a.Timings = append(a.Timings, t)
	if len(a.Timings) > 600 {
		a.Timings = a.Timings[len(a.Timings)-600:]
	}
	a.jsStats.mu.Lock()
	a.jsStats.render.push(t.Render)
	a.jsStats.diff.push(tShadow.Sub(t1))
	a.jsStats.shadow.push(t2.Sub(tShadow))
	a.jsStats.send.push(t.Send)
	a.jsStats.update.push(time.Since(t0))
	a.jsStats.mu.Unlock()
	if !next.devOverlay {
		a.commitLifecycle(next.refs)
	}
}

var schemeURL = regexp.MustCompile(`(?i)^[a-z][a-z0-9+.-]+://`)

func resolveMediaPath(src string) string {
	path := src
	if strings.HasPrefix(src, "file://") {
		if u, err := url.Parse(src); err == nil {
			path = u.Path
			if len(path) > 2 && path[0] == '/' && path[2] == ':' {
				path = path[1:]
			}
		}
	}
	if schemeURL.MatchString(path) || strings.HasPrefix(path, "data:") {
		return path
	}
	if filepath.IsAbs(path) {
		return nativeAssetPath(path)
	}
	return path
}

func (a *App) finishClosed() {
	if a.ended {
		return
	}
	// The app's other windows close with it.
	for _, id := range sortedKeys(a.children) {
		a.children[id].finishClosed()
	}
	a.ended, a.closing = true, true
	a.req.closeAll(a)
	if a.host != nil {
		delete(a.host.children, a.windowID)
	}
	if a.rememberKey != "" {
		windowStateStore().flush()
	}
	if a.toastsOff != nil {
		a.toastsOff()
	}
	a.opens.dispose()
	if a.host == nil {
		appClosedInstances()
	}
	if a.plugins != nil {
		a.plugins.finish()
	}
	a.device.dispose(a)
	a.notes.dispose()
	a.perf.dispose()
	a.endLifecycle()
	// A relaunch closes it once it started the program again (relaunchAfterRun).
	if a.lifecycle.relaunching == nil {
		close(a.closed)
	}
}

// requestTable holds the requests waiting for native's answer, by requestId, with the window that asked.
type requestTable struct {
	mu      sync.Mutex
	pending map[string]chan map[string]any
	owners  map[string]*App
}

func (t *requestTable) add(id string, owner *App) chan map[string]any {
	ch := make(chan map[string]any, 1)
	t.mu.Lock()
	t.pending[id] = ch
	if t.owners == nil {
		t.owners = map[string]*App{}
	}
	t.owners[id] = owner
	t.mu.Unlock()
	return ch
}

func (t *requestTable) take(id string) chan map[string]any {
	t.mu.Lock()
	defer t.mu.Unlock()
	ch := t.pending[id]
	delete(t.pending, id)
	delete(t.owners, id)
	return ch
}

// closeAll ends the waits of owner's requests (all of them for the first window): the window closed.
func (t *requestTable) closeAll(owner *App) {
	t.mu.Lock()
	defer t.mu.Unlock()
	for id, ch := range t.pending {
		if owner.host == nil || t.owners[id] == owner {
			close(ch)
			delete(t.pending, id)
			delete(t.owners, id)
		}
	}
}

func fnum(v any) float64 { f, _ := num(v); return f }

func (a *App) dispatchNativeEvent(ev map[string]any) {
	kind, _ := ev["type"].(string)
	// Events of the app's other windows go to their own App.
	if id, ok := ev["window"].(string); ok {
		if child := a.children[id]; child != nil {
			own := make(map[string]any, len(ev))
			for k, v := range ev {
				if k != "window" {
					own[k] = v
				}
			}
			child.dispatchNativeEvent(own)
		}
		return
	}
	if a.perf.counting.Load() {
		a.perf.count(kind)
	}
	switch kind {
	case "frame":
		now := time.Since(processStart)
		// A frame stepped by a clock of its own (a headless app's) carries its time.
		if ms, ok := num(ev["time"]); ok {
			now = time.Duration(ms * float64(time.Millisecond))
		}
		a.runFrameCallbacks(now)
	case "ready":
		if handle, ok := ev["handle"].(string); ok && handle != "" {
			a.window.handle = handle
		}
		a.readyOnce.Do(func() {
			close(a.ready)
			// Tells native this app answers every held input; the windows it opens share the native host.
			if a.host == nil {
				a.sendInternal(emptyPatch)
			}
			if a.options.MaxFps != 0 {
				a.sendInternal(S{"type": "frameRate", "maxFps": maxFpsValue(a.options.MaxFps)})
			}
			if a.options.FrameOverlay || os.Getenv("TARVE_FRAME_OVERLAY") == "1" {
				a.sendInternal(S{"type": "frameOverlay", "enabled": true})
			}
			if a.plugins != nil {
				a.plugins.started()
			}
		})
	case "windowFocus":
		a.windowFocusEvent(ev)
	case "fullscreen":
		if on, _ := ev["fullscreen"].(bool); on != a.window.fullscreen {
			a.window.fullscreen = on
			for _, l := range a.window.fullscreenListeners.snapshot() {
				a.invoke("fullscreen", "", func() { l(on) })
			}
		}
	case "windowState":
		if a.rememberKey != "" {
			windowStateStore().set(a.rememberKey, savedWindowState{X: fnum(ev["x"]), Y: fnum(ev["y"]), Width: fnum(ev["width"]), Height: fnum(ev["height"]),
				Maximized: ev["maximized"] == true, Physical: ev["physical"] == true})
		}
	case "background":
		if !a.ended {
			a.collectInBackground()
		}
	case "error":
		a.nativeError(ev)
	case "closed":
		a.finishClosed()
	case "escape":
		a.escape(ev)
	case "closeRequest":
		if !a.androidBack() {
			a.closeRequest()
		}
	case "lastWindowClosed":
		a.lastWindowClosed()
	case "sessionEnd":
		reason, _ := ev["reason"].(string)
		expired, _ := ev["expired"].(chan struct{})
		a.sessionEnd(reason, expired)
	case "windowChange", "zoom":
		a.windowEvent(kind, ev)
	case "appBarChange":
		a.appBarEvent(ev)
	case "clipboardChange":
		a.clipboardChanged(ev)
	case "menu":
		id, _ := ev["id"].(string)
		if h := a.menus.handlers[id]; h != nil && !a.ended && a.invoke("menu", id, h) {
			a.handlerRan()
		}
	case "surface":
		a.trackSurface(ev)
	case "pluginEvent":
		if h := a.pluginHost(); h != nil {
			channel, _ := ev["channel"].(string)
			encoded, _ := ev["data"].(string)
			data, err := base64.StdEncoding.DecodeString(encoded)
			if err != nil {
				a.reportError("plugin:event:"+channel, err)
				break
			}
			h.event(channel, data)
		}
	case "position":
		a.device.position(a, ev)
	case "speech":
		a.device.speech(a, ev)
	case "open":
		if a.opens.deliverEvent(ev) {
			a.Update()
		}
	case "tray", "trayMenu", "trayAvailability", "notificationClick":
		ran := false
		run := func(name string, fn func()) {
			if fn != nil && a.invoke(name, "", fn) {
				ran = true
			}
		}
		if kind != "notificationClick" {
			a.trayEvent(kind, ev, run)
		} else {
			id, _ := ev["id"].(string)
			run("notificationClick", a.notes.click(id, ev["id"] != nil))
			click := NotificationClick{}
			click.ID, _ = ev["id"].(string)
			click.Args, _ = ev["args"].(string)
			for _, listener := range append([]*func(NotificationClick){}, a.notifyListeners...) {
				l := *listener
				run("notificationClick", func() { l(click) })
			}
		}
		if ran {
			a.handlerRan()
		}
	case "thumbnailButton":
		if a.thumbnailButtonEvent(ev) {
			a.handlerRan()
		}
	case "power", "battery", "network", "memoryPressure", "locale", "screensChange":
		a.systemEvent(ev)
	case "shareReceived":
		a.launchedEvent(ev)
	case "lifecycle":
		if state, _ := ev["state"].(string); state != a.Lifecycle() && !a.ended {
			a.lifecycleState = state
			for _, l := range a.lifecycleListeners.snapshot() {
				a.tellLifecycle(l)
			}
		}
	case "systemMedia":
		if a.mediaAction != nil {
			action, _ := ev["action"].(string)
			var t *float64
			if f, ok := num(ev["time"]); ok {
				t = &f
			}
			a.invoke("systemMedia:"+action, "", func() { a.mediaAction(action, t) })
		}
	case "media":
		var request *MediaRequest
		if a.committed != nil {
			id, _ := ev["id"].(string)
			request = a.committed.Media[id]
		}
		if h := applyMediaEvent(a.scope, ev, request); h != nil {
			id, _ := ev["id"].(string)
			a.invoke("media", id, h)
		}
		a.Update()
	case "shortcut":
		name, _ := ev["shortcut"].(string)
		if fallback, ok := ev["fallback"].(string); ok && len(a.hotkeys[name]) == 0 {
			name = fallback
		}
		modal, rawKeys := ev["modal"] == true, ev["rawKeys"] == true
		succeeded := false
		for _, h := range append([]*hotkey{}, a.hotkeys[name]...) {
			if (modal && !h.whileModal) || (rawKeys && h.menuKey) {
				continue
			}
			if a.invoke("hotkey", name, h.run) {
				succeeded = true
			}
		}
		if succeeded {
			a.handlerRan()
		}
	case "globalHotkeyPress":
		name, _ := ev["accelerator"].(string)
		if h := a.global.handler(name); h != nil && a.invoke("hotkey", name, h) {
			a.handlerRan()
		}
	}
	if a.viewportEvent(kind, ev) {
		a.Update()
	}
	if id, ok := ev["id"].(string); ok && !a.ended && a.committed != nil && kind != "keyboard" && kind != "pointer" && kind != "notificationClick" {
		a.elementEvent(kind, id, ev)
	}
	for _, l := range a.listeners.snapshot() {
		a.invoke("listener", "", func() { l(ev) })
	}
}

// maxFpsValue is the frameRate command's maxFps: a rate, or null for DisplayRefresh.
func maxFpsValue(fps float64) any {
	if fps == DisplayRefresh {
		return jsonNull{}
	}
	return fps
}

func (a *App) closeRequest() {
	if a.ended || a.committed == nil {
		return
	}
	root := a.committed.Root.ID
	h, _ := a.committed.Handlers[root]["onCloseRequest"].(func(*CloseRequest))
	if h == nil {
		if a.options.CloseBehavior == "hide" {
			a.sendInternal(S{"type": "window", "action": "hide"})
			a.sendInternal(S{"type": "cancelCloseRequest"})
		} else if a.sendInternal(S{"type": "close"}) {
			a.noteCloseSent()
		}
		return
	}
	req := &CloseRequest{}
	closesBefore := a.lifecycle.closesSent
	ok := a.invoke("closeRequest", root, func() { h(req) })
	// The handler closed the window itself (Close): no second decision.
	decided := a.closing || a.lifecycle.closesSent != closesBefore
	if !ok {
		if !decided {
			a.sendInternal(S{"type": "cancelCloseRequest"})
		}
	} else if !decided && req.defaultPrevented {
		if a.sendInternal(S{"type": "cancelCloseRequest"}) {
			a.handlerRan()
		}
	} else if !decided && a.sendInternal(S{"type": "close"}) {
		a.noteCloseSent()
	}
}

func requestID() string {
	var b [16]byte
	rand.Read(b[:])
	return hex.EncodeToString(b[:])
}

// Request sends a command with a fresh requestId and waits for the answer (timeout 0 waits forever).
func (a *App) Request(command S, timeout time.Duration) (map[string]any, error) {
	wait, err := a.sendRequest(command)
	if err != nil {
		return nil, err
	}
	return wait(timeout)
}

// sendRequest sends a command with a fresh requestId; wait returns its answer (timeout 0 waits
// forever).
func (a *App) sendRequest(command S) (wait func(timeout time.Duration) (map[string]any, error), err error) {
	if a.ended {
		return nil, errors.New("tarve: native window is closed")
	}
	if err := a.requestBeforeRun(); err != nil {
		return nil, err
	}
	id := requestID()
	ch := a.req.add(id, a)
	command = merge(command, S{"requestId": id})
	if err := a.bridge.send(appendValue(nil, command)); err != nil {
		a.req.take(id)
		return nil, err
	}
	return func(timeout time.Duration) (map[string]any, error) {
		return a.awaitAnswer(id, ch, command["type"], timeoutAfter(timeout))
	}, nil
}

// timeoutAfter is the channel a wait of timeout ends on; nil, which never fires, for 0.
func timeoutAfter(timeout time.Duration) <-chan time.Time {
	if timeout <= 0 {
		return nil
	}
	return time.After(timeout)
}

// awaitAnswer waits for the answer to request id until timer fires (nil: forever).
func (a *App) awaitAnswer(id string, ch chan map[string]any, kind any, timer <-chan time.Time) (map[string]any, error) {
	select {
	case ev, ok := <-ch:
		if !ok {
			return nil, errors.New("tarve: native window closed")
		}
		return ev, nil
	case <-a.loop().nativeEnded:
		// An answer native sent before it ended is still taken.
		select {
		case ev, ok := <-ch:
			if ok {
				return ev, nil
			}
		default:
		}
		a.req.take(id)
		return nil, errors.New("tarve: native window closed")
	case <-timer:
		a.req.take(id)
		return nil, fmt.Errorf("tarve: native request timed out: %v", kind)
	}
}

// requestSync is a synchronous native request (Layout, TextSelection, a TextField's Selection,
// GetImageData), timed for Performance's SyncRequests; one native did not answer counts as timed out.
func (a *App) requestSync(command S, timeout time.Duration) (map[string]any, error) {
	started := time.Now()
	ev, err := a.Request(command, timeout)
	a.perf.timeSync(started, err == nil)
	return ev, err
}

// goroutineID is the calling goroutine's id, from its stack trace's header ("goroutine 7 [running]:").
func goroutineID() uint64 {
	var buf [64]byte
	header := bytes.TrimPrefix(buf[:runtime.Stack(buf[:], false)], []byte("goroutine "))
	if end := bytes.IndexByte(header, ' '); end > 0 {
		header = header[:end]
	}
	id, _ := strconv.ParseUint(string(header), 10, 64)
	return id
}

// requestAfterRender is Request after the render Update queued, as TypeScript's inspect, stats,
// capture and advanceMotion await it. On the app goroutine (a handler or a posted func) the render
// runs there and the answer comes in without it; from another goroutine the app goroutine renders
// and sends. Before Run there is no render to wait for; on macOS one from the main goroutine fails
// at once there (requestBeforeRun), as native answers only once Run gave it that goroutine's
// thread, and one from another goroutine is answered once Run started. It returns once native answers, the
// timeout (0: none) passes, the app's goroutine busy included, or the app closes; at once with an
// error when the app's goroutine waits for this one (two apps' views asking each other).
func (a *App) requestAfterRender(command S, timeout time.Duration) (map[string]any, error) {
	if a.ended {
		return nil, errors.New("tarve: native window is closed")
	}
	loop, me := a.loop(), goroutineID()
	runner := loop.runner.Load()
	if runner == 0 || runner == me {
		if runner != 0 {
			a.renderPending()
		}
		return a.Request(command, timeout)
	}
	timer := timeoutAfter(timeout)
	wait := crossWaits.begin(me, runner)
	if wait == 0 {
		return nil, fmt.Errorf("tarve: native request %v would never return: the app's goroutine is waiting for this one", command["type"])
	}
	id := requestID()
	ch := a.req.add(id, a)
	command = merge(command, S{"requestId": id})
	sent := make(chan error, 1)
	var abandoned atomic.Bool
	a.Post(func() {
		if abandoned.Load() {
			return
		}
		a.renderPending()
		err := errors.New("tarve: native window is closed")
		if !a.ended {
			err = a.bridge.send(appendValue(nil, command))
		}
		// From here this goroutine waits for native, not for the app's: the app may ask it.
		crossWaits.end(me, wait)
		sent <- err
	})
	var err error
	select {
	case err = <-sent:
	case <-a.closed:
		err = errors.New("tarve: native window closed")
	case <-loop.nativeEnded:
		// awaitAnswer takes an answer native sent before it ended.
	case <-timer:
		err = fmt.Errorf("tarve: native request timed out: %v", command["type"])
	}
	crossWaits.end(me, wait)
	if err != nil {
		abandoned.Store(true)
		a.req.take(id)
		return nil, err
	}
	return a.awaitAnswer(id, ch, command["type"], timer)
}

// crossWaits are the goroutines waiting in requestAfterRender for another app's goroutine, each
// with the goroutine it waits for, until that one sent the request: a wait that would close a
// cycle fails instead.
var crossWaits = waitGraph{on: map[uint64]waitEdge{}}

type waitGraph struct {
	mu   sync.Mutex
	on   map[uint64]waitEdge
	last uint64
}

// waitEdge is a goroutine's wait: the goroutine it waits for, and the wait's token.
type waitEdge struct{ other, token uint64 }

// begin records that me waits for other and returns the wait's token; 0 when other waits for me,
// directly or through others.
func (g *waitGraph) begin(me, other uint64) uint64 {
	g.mu.Lock()
	defer g.mu.Unlock()
	for w := other; w != 0; w = g.on[w].other {
		if w == me {
			return 0
		}
	}
	g.last++
	g.on[me] = waitEdge{other, g.last}
	return g.last
}

// end ends me's wait token; a later wait of me stays.
func (g *waitGraph) end(me, token uint64) {
	g.mu.Lock()
	if g.on[me].token == token {
		delete(g.on, me)
	}
	g.mu.Unlock()
}

// Inspect returns the native snapshot (frames, fps, nodes…), after a queued render.
func (a *App) Inspect() (map[string]any, error) {
	ev, err := a.requestAfterRender(S{"type": "inspect"}, 10*time.Second)
	if err != nil {
		return nil, err
	}
	s, _ := ev["snapshot"].(map[string]any)
	return s, nil
}

// FileDialogFilter and FileDialogOptions mirror @tarve/protocol.
type FileDialogFilter struct {
	Name       string
	Extensions []string
}

type FileDialogOptions struct {
	Title, Directory, FileName string
	Filters                    []FileDialogFilter
}

func (o FileDialogOptions) wire() S {
	s := S{}
	if o.Title != "" {
		s["title"] = o.Title
	}
	if o.Directory != "" {
		s["directory"] = o.Directory
	}
	if o.FileName != "" {
		s["fileName"] = o.FileName
	}
	if len(o.Filters) > 0 {
		list := make([]any, len(o.Filters))
		for i, f := range o.Filters {
			list[i] = S{"name": f.Name, "extensions": f.Extensions}
		}
		s["filters"] = list
	}
	return s
}

func (a *App) fileDialog(mode string, o FileDialogOptions) ([]string, error) {
	ev, err := a.Request(S{"type": "fileDialog", "mode": mode, "options": o.wire()}, 0)
	if err != nil {
		return nil, err
	}
	if msg, _ := ev["error"].(string); msg != "" {
		return nil, errors.New(msg)
	}
	list, _ := ev["paths"].([]any)
	paths := make([]string, 0, len(list))
	for _, p := range list {
		if s, ok := p.(string); ok {
			paths = append(paths, s)
		}
	}
	return paths, nil
}

func firstPath(paths []string, err error) (string, error) {
	if err != nil || len(paths) == 0 {
		return "", err
	}
	return paths[0], nil
}

// The file dialogs block until the user answers: call them from a goroutine, then Post the result.
func (a *App) OpenFileDialog(o FileDialogOptions) (string, error) {
	return firstPath(a.fileDialog("openFile", o))
}
func (a *App) OpenFilesDialog(o FileDialogOptions) ([]string, error) {
	return a.fileDialog("openFiles", o)
}
func (a *App) OpenFolderDialog(o FileDialogOptions) (string, error) {
	return firstPath(a.fileDialog("openFolder", o))
}
func (a *App) SaveFileDialog(o FileDialogOptions) (string, error) {
	return firstPath(a.fileDialog("saveFile", o))
}

func (a *App) sendAfterRender(command S) {
	if a.queued.Load() {
		a.Post(func() { a.sendPublic(command) })
		return
	}
	a.sendPublic(command)
}

// Close closes the window without asking its onCloseRequest: the app with it, unless
// Options.KeepRunning. It does not ask OnQuitRequest.
func (a *App) Close() {
	if a.ended || a.closing {
		return
	}
	a.sendPublic(S{"type": "close"})
	a.noteCloseSent()
}

// Focus gives node id keyboard focus; its scroll ancestors scroll to show it with room for its focus
// ring, unless PreventScroll.
func (a *App) Focus(id string, options ...FocusOptions) {
	c := S{"type": "focus", "id": id}
	if len(options) > 0 && options[0].PreventScroll {
		c["preventScroll"] = true
	}
	a.sendAfterRender(c)
}

// Blur clears keyboard focus (DOM blur()); given an id, only when that node has it.
func (a *App) Blur(id ...string) {
	c := S{"type": "blur"}
	if len(id) > 0 {
		c["id"] = id[0]
	}
	a.sendAfterRender(c)
}

// CommitComposition ends the IME's composition where it shows (a text client gets onComposition
// with empty text, then onTextInput with what it showed; a field takes it as typed), as focus
// leaving does: before an editor's own change (a find and replace, a save) touches the text.
func (a *App) CommitComposition() {
	a.sendAfterRender(S{"type": "endComposition", "commit": true})
}

// CancelComposition drops the IME's composition (a text client gets onComposition with empty
// text; a field shows what it had).
func (a *App) CancelComposition() {
	a.sendAfterRender(S{"type": "endComposition", "commit": false})
}

// FocusNavigation is an action of NavigateFocus.
type FocusNavigation string

const (
	FocusUp       FocusNavigation = "up"
	FocusDown     FocusNavigation = "down"
	FocusLeft     FocusNavigation = "left"
	FocusRight    FocusNavigation = "right"
	FocusNext     FocusNavigation = "next"
	FocusPrevious FocusNavigation = "previous"
	FocusActivate FocusNavigation = "activate"
	FocusCancel   FocusNavigation = "cancel"
)

// NavigateFocus drives keyboard focus without a keyboard (a gamepad's D-pad, a TV remote), as
// app.navigateFocus in TypeScript: FocusUp, FocusDown, FocusLeft and FocusRight go to an open
// menu or Select as its arrow key, move a focused control only along its own axis and up to its
// end (a slider a step, a text caret a character), move focus in a group (radio buttons, tabs, a
// toggle group, a date grid, a tree, a navigation menu) to the nearest member that way on screen,
// without wrapping, open a tree item on right and close it on left, never reach OnKeyDown, and
// otherwise move focus to the nearest node that takes it that way on screen (from the window's
// top left or bottom right when none has focus), scrolling the area around it while it shows
// none that way yet and resting on a scroll area that shows no control;
// FocusNext and FocusPrevious go along the Tab order, and FocusActivate and FocusCancel press
// Enter and Escape (activate opens a Select). The focus ring shows. It panics on another action.
func (a *App) NavigateFocus(action FocusNavigation) {
	switch action {
	case FocusUp, FocusDown, FocusLeft, FocusRight, FocusNext, FocusPrevious, FocusActivate, FocusCancel:
	default:
		panic("tarve: NavigateFocus: unknown action " + string(action))
	}
	a.sendAfterRender(S{"type": "navigateFocus", "action": string(action)})
}

// TextSelection is where a text field's selection is (DOM selectionStart, selectionEnd,
// selectionDirection): UTF-16 offsets into its value, as the TypeScript API and the DOM count
// them (utf16.Encode([]rune(value)) indexes them). Direction is "forward", "backward" or "none".
type TextSelection struct {
	Start, End int
	Direction  string
}

// TextField is the DOM editing API of an Input or TextArea (app.textField in TypeScript). Only
// the focused field holds a selection: Selection reports none for another field, and
// SetSelectionRange focuses the field first.
type TextField struct {
	app *App
	ID  string
}

// TextField returns the editing API of the Input or TextArea with this id.
func (a *App) TextField(id string) TextField {
	if id == "" {
		panic("tarve: TextField requires a field id")
	}
	return TextField{app: a, ID: id}
}

// maxTextOffset is the largest offset sent: native clamps it to the value's end.
const maxTextOffset = 0x7fffffff

func textOffset(value int, name string) int {
	if value < 0 {
		panic("tarve: " + name + " must be a nonnegative integer")
	}
	return min(value, maxTextOffset)
}

// Selection reads the field's selection from native; ok is false while it does not have focus.
func (f TextField) Selection() (selection TextSelection, ok bool) {
	ev, err := f.app.requestSync(S{"type": "selection", "id": f.ID}, time.Second)
	if err != nil {
		return TextSelection{}, false
	}
	if _, ok := ev["start"].(float64); !ok {
		return TextSelection{}, false
	}
	direction, _ := ev["direction"].(string)
	return TextSelection{Start: int(fnum(ev["start"])), End: int(fnum(ev["end"])), Direction: direction}, true
}

// SelectionStart is DOM selectionStart, read from native; ok is false while the field does not have focus.
func (f TextField) SelectionStart() (start int, ok bool) {
	s, ok := f.Selection()
	return s.Start, ok
}

// SelectionEnd is DOM selectionEnd; equal to SelectionStart at a caret.
func (f TextField) SelectionEnd() (end int, ok bool) {
	s, ok := f.Selection()
	return s.End, ok
}

// SelectionDirection is DOM selectionDirection: "backward" when the caret is at the start, "none" at a caret.
func (f TextField) SelectionDirection() (direction string, ok bool) {
	s, ok := f.Selection()
	return s.Direction, ok
}

// SetSelectionRange selects start..end (clamped; a start past the end starts there), the caret
// at the end direction ("forward", "backward" or "none") names; start == end places the caret.
// The field takes focus first.
func (f TextField) SetSelectionRange(start, end int, direction string) {
	c := S{"type": "setSelection", "id": f.ID, "start": textOffset(start, "start"), "end": textOffset(end, "end")}
	if direction != "" && direction != "none" {
		c["direction"] = direction
	}
	f.app.sendAfterRender(c)
}

// Select selects the whole value (DOM select()), focusing the field.
func (f TextField) Select() {
	f.app.sendAfterRender(S{"type": "setSelection", "id": f.ID, "start": 0, "end": maxTextOffset})
}

// SetRangeText replaces start..end with text (DOM setRangeText): typed as a paste is, one undo
// step and onChange with the new value, cut to maxLength; a read-only field, or a number field it
// would make invalid, keeps its value. selectMode ("select", "start", "end", or "preserve" when
// empty) places the selection after it.
func (f TextField) SetRangeText(text string, start, end int, selectMode string) {
	start, end = textOffset(start, "start"), textOffset(end, "end")
	if start > end {
		panic("tarve: SetRangeText start must not be after end")
	}
	f.replace(S{"type": "replaceText", "id": f.ID, "text": text, "start": start, "end": end}, selectMode)
}

// ReplaceSelection replaces the selection with text (DOM setRangeText(text)); a field without
// focus has its caret at the end.
func (f TextField) ReplaceSelection(text string, selectMode string) {
	f.replace(S{"type": "replaceText", "id": f.ID, "text": text}, selectMode)
}

// InsertText replaces the selection with text, the caret after it (execCommand("insertText")).
func (f TextField) InsertText(text string) {
	f.ReplaceSelection(text, "end")
}

func (f TextField) replace(c S, selectMode string) {
	if selectMode != "" && selectMode != "preserve" {
		c["selectMode"] = selectMode
	}
	f.app.sendAfterRender(c)
}

// ScrollToItem scrolls a VirtualList to item index (offset px from its top).
func (a *App) ScrollToItem(id string, index int, offset float64, smooth bool) {
	c := S{"type": "scrollToItem", "id": id, "index": index}
	if offset != 0 {
		c["offset"] = offset
	}
	if smooth {
		c["smooth"] = true
	}
	a.sendAfterRender(c)
}

// Media drives the <audio> element with this id.
func (a *App) Media(id string) MediaController { return MediaController{app: a, id: id} }

// OnEvent adds a listener for every native event; the returned func removes it.
func (a *App) OnEvent(listener func(map[string]any)) func() { return a.listeners.add(listener) }

// Debug sends a diagnostic input/resize command; it needs Options.Debug.
func (a *App) Debug(command S) {
	if !a.options.Debug {
		panic("tarve: enable Options.Debug to use diagnostic input/resize")
	}
	a.sendPublic(command)
}

var modifierAliases = map[string]string{"ctrl": "Ctrl", "control": "Ctrl", "alt": "Alt", "option": "Alt", "shift": "Shift",
	"meta": "Meta", "cmd": "Meta", "command": "Meta", "super": "Meta", "win": "Meta", "windows": "Meta"}
var namedKeys = map[string]string{"esc": "Escape", "escape": "Escape", "return": "Enter", "enter": "Enter", "space": "Space", "spacebar": "Space",
	"del": "Delete", "delete": "Delete", "backspace": "Backspace", "tab": "Tab", "home": "Home", "end": "End", "pageup": "PageUp", "pagedown": "PageDown",
	"up": "ArrowUp", "arrowup": "ArrowUp", "down": "ArrowDown", "arrowdown": "ArrowDown", "left": "ArrowLeft", "arrowleft": "ArrowLeft",
	"right": "ArrowRight", "arrowright": "ArrowRight", "insert": "Insert"}
var functionKey = regexp.MustCompile(`(?i)^f([1-9]|1\d|2[0-4])$`)

// upperKey is a key character in upper case, as native names keys: unicode.ToUpper, but a title-case
// letter is no key's upper case (ᾳ's upper case is the two characters ΑΙ), so ᾳ stays ᾳ.
func upperKey(r rune) rune {
	if upper := unicode.ToUpper(r); !unicode.IsTitle(upper) || upper == r {
		return upper
	}
	return r
}

// NormalizeHotkey is @tarve/core normalizeHotkey: "ctrl+s" → "Ctrl+S".
func NormalizeHotkey(shortcut string) string {
	mods := map[string]bool{}
	key := ""
	for _, raw := range strings.Split(shortcut, "+") {
		part := strings.TrimSpace(raw)
		if part == "" {
			panic("tarve: invalid hotkey: " + shortcut)
		}
		if m, ok := modifierAliases[strings.ToLower(part)]; ok {
			if mods[m] {
				panic("tarve: duplicate hotkey modifier: " + m)
			}
			mods[m] = true
			continue
		}
		if key != "" {
			panic("tarve: hotkey must contain exactly one key: " + shortcut)
		}
		if n, ok := namedKeys[strings.ToLower(part)]; ok {
			key = n
		} else if functionKey.MatchString(part) {
			key = strings.ToUpper(part)
		} else if r := []rune(part); len(r) == 1 {
			key = string(upperKey(r[0]))
		} else {
			panic("tarve: unsupported hotkey key: " + part)
		}
	}
	if key == "" {
		panic("tarve: hotkey must contain a key: " + shortcut)
	}
	var out []string
	for _, m := range []string{"Ctrl", "Alt", "Shift", "Meta"} {
		if mods[m] {
			out = append(out, m)
		}
	}
	return strings.Join(append(out, key), "+")
}

// HotkeyOptions is registerHotkey's options. WhileModal also runs the hotkey while a modal is open
// (a CommandPalette's own toggle); other hotkeys wait for it to close.
type HotkeyOptions struct {
	WhileModal bool
}

// hotkey is a registered hotkey: menuKey opens the menu bar (F10, an Alt access key), so a text
// client taking raw keys gets the key instead.
type hotkey struct {
	run                 func()
	whileModal, menuKey bool
}

// RegisterHotkey runs handler on the shortcut, instead of the key's own action (a scroll, a
// click), not while a modal is open unless options say WhileModal; the returned func removes it.
// On a non-Latin layout a key also means the US key at its place.
func (a *App) RegisterHotkey(shortcut string, handler func(), options ...HotkeyOptions) func() {
	entry := &hotkey{run: handler}
	for _, o := range options {
		entry.whileModal = entry.whileModal || o.WhileModal
	}
	return a.addHotkey(shortcut, entry)
}

// addHotkey runs entry on the shortcut; the returned func removes it.
func (a *App) addHotkey(shortcut string, entry *hotkey) func() {
	name := NormalizeHotkey(shortcut)
	was := a.nativeHotkey(name)
	a.hotkeys[name] = append(a.hotkeys[name], entry)
	a.tellNativeHotkey(name, was)
	return func() {
		list := a.hotkeys[name]
		for i, h := range list {
			if h == entry {
				was := a.nativeHotkey(name)
				a.hotkeys[name] = append(list[:i:i], list[i+1:]...)
				a.tellNativeHotkey(name, was)
				break
			}
		}
	}
}

// nativeHotkeyState is what native knows of a shortcut's hotkeys: whether it has any, whether
// one of them runs while a modal is open, and whether they all open the menu bar.
type nativeHotkeyState struct{ registered, whileModal, menuKey bool }

func (a *App) nativeHotkey(name string) nativeHotkeyState {
	state := nativeHotkeyState{registered: len(a.hotkeys[name]) > 0}
	state.menuKey = state.registered
	for _, h := range a.hotkeys[name] {
		state.whileModal = state.whileModal || h.whileModal
		state.menuKey = state.menuKey && h.menuKey
	}
	return state
}

// tellNativeHotkey sends the shortcut's hotkeys to native when they changed from was: a key with a
// hotkey runs nothing else (a scroll, a click, Escape's close of a modal).
func (a *App) tellNativeHotkey(name string, was nativeHotkeyState) {
	now := a.nativeHotkey(name)
	if now == was {
		return
	}
	command := S{"type": "hotkey", "shortcut": name, "registered": now.registered}
	if now.whileModal {
		command["whileModal"] = true
	}
	if now.menuKey {
		command["menuKey"] = true
	}
	a.sendPublic(command)
}
