package tarve

import (
	"crypto/rand"
	"crypto/sha256"
	"encoding/binary"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"net/url"
	"os"
	"path/filepath"
	"regexp"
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
	ProtocolVersion  = 71
	NativeABIVersion = 14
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
	// Icon is the window, taskbar and tray icon (a PNG/ICO path).
	Icon string
	// OnError receives handler panics and native errors; nil logs them.
	OnError func(source string, err error)
}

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
	// updatesSent counts the update commands renders sent: one answers a held input.
	updatesSent int
	posted      chan func()
	wake        chan struct{}
	events      chan map[string]any
	ended       bool
	closing     bool
	// fatal is the error that ended the app (a native failure); Run returns it.
	fatal error

	reqMu   sync.Mutex
	pending map[string]chan map[string]any
	// nativeGone: native quit, and answers no request (failRequests).
	nativeGone bool

	hotkeys      map[string][]*hotkey
	global       globalHotkeys
	trays        map[string]*trayIcon
	menuHandlers map[string]func()
	menuHotkeys  []func()
	mediaAction  func(action string, time *float64)
	notifyClicks map[string]func()
	lastNotify   func()
	notifyCount  int
	// notifyListeners run on every notification click (OnNotificationClick).
	notifyListeners []*func(NotificationClick)
	// thumbnailHandlers are the OnClick of the thumbnail buttons by id; thumbnailListeners run
	// on every click (OnThumbnailButton).
	thumbnailHandlers  map[string]func()
	thumbnailListeners []*func(string)
	listeners          []func(map[string]any)
	// clipboardListeners are Clipboard.OnChange's, in order; native watches while there is one.
	clipboardListeners []clipboardListener
	clipboardNext      int

	// lifecycle holds the quit, session end, last window and relaunch handlers (quit.go).
	lifecycle appLifecycle

	windowChangeListeners []*func(WindowChange)
	windowEventsSent      bool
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
}

// CreateApp compiles the first view, opens the native window and starts the event pump.
// Call Run to deliver events.
func CreateApp(view func() Child, options Options) (*App, error) {
	trace("create")
	// Load the library (and start the GPU device) while the first view compiles.
	type loaded struct {
		lib *library
		err error
	}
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

func newApp(view func() Child, options Options, bridge nativeBridge) *App {
	return &App{bridge: bridge, view: view, options: options, scope: newRenderScope(), loadedMedia: map[string]*MediaRequest{}, edited: map[string]bool{},
		posted: make(chan func(), 1024), wake: make(chan struct{}, 1), events: make(chan map[string]any, 1024),
		pending: map[string]chan map[string]any{}, hotkeys: map[string][]*hotkey{}, trays: map[string]*trayIcon{}, menuHandlers: map[string]func(){},
		ready: make(chan struct{}), closed: make(chan struct{})}
}

func startApp(view func() Child, options Options, bridge nativeBridge) (*App, error) {
	a := newApp(view, options, bridge)
	// The system's look is asked for through this app's library, when something first reads it.
	if asker, ok := bridge.(interface{ systemAppearance() map[string]any }); ok {
		setSystemAppearanceSource(asker.systemAppearance)
	} else {
		setSystemAppearanceSource(nil)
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
	if asker, ok := bridge.(interface{ systemContrast() map[string]any }); ok {
		if contrast := asker.systemContrast(); contrast != nil && setSystemContrast(contrast) {
			if tree, err = a.compileView(); err != nil {
				return nil, err
			}
		}
	}
	a.committed, a.observed = tree, tree
	a.zoom = 1
	if zoom, ok := num(tree.Window["zoom"]); ok {
		a.zoom = zoom
	}
	doc := a.encodeDocument(tree)
	trace("encoded")
	err = bridge.start(doc, a.windowIcon)
	a.windowIcon = nil
	if err != nil {
		a.endLifecycle()
		return nil, err
	}
	trace("started")
	go a.pump()
	a.syncMedia()
	a.commitLifecycle(tree.refs)
	return a, nil
}

func (a *App) renderer() string { return rendererFor(a.options) }

func (a *App) compileView() (tree *CompiledTree, err error) {
	defer func() {
		if r := recover(); r != nil {
			err = fmt.Errorf("%v\n%s", r, debug.Stack())
		}
	}()
	activeApp = a
	appearance := appearanceEpoch()
	tree = compileTree(a.view, a.options.Debug, a.renderer(), a.scope, !a.options.Headless, a.viewport, a.committed)
	a.compiledAppearance = appearance
	// It asked the system for its look for the first time, and that changed what the theme resolves to.
	if appearanceEpoch() != appearance {
		a.Update()
	}
	if a.options.CloseBehavior == "hide" {
		tree.Root.set("closeIntercept", true)
	}
	if a.options.KeepRunning {
		tree.Document["keepRunning"] = true
	}
	for k, v := range a.identityDocument() {
		tree.Document[k] = v
	}
	if a.options.LowPower {
		tree.Document["msaa"], tree.Document["lowPower"] = 0, true
	}
	return tree, nil
}

var activeApp *App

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
	return a.identity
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
			a.failRequests()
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
			a.reqMu.Lock()
			ch := a.pending[id]
			delete(a.pending, id)
			a.reqMu.Unlock()
			if ch != nil {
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
		closed := ev["type"] == "closed" && ev["window"] == nil
		if closed {
			// Here, not on Run's goroutine: a handler waiting there for an answer would hold it.
			a.failRequests()
		}
		a.events <- ev
		if closed {
			close(a.events)
			return
		}
	}
}

// failRequests fails the requests waiting for an answer, and every later one: native quit.
func (a *App) failRequests() {
	a.reqMu.Lock()
	defer a.reqMu.Unlock()
	a.nativeGone = true
	for id, ch := range a.pending {
		close(ch)
		delete(a.pending, id)
	}
}

// Post runs fn on the app's goroutine (the one in Run). Safe from any goroutine.
func (a *App) Post(fn func()) {
	select {
	case a.posted <- fn:
	default:
		go func() { a.posted <- fn }()
	}
}

// Update schedules a render after the current handler, as app.update() does. Safe from any goroutine.
func (a *App) Update() {
	if a.queued.CompareAndSwap(false, true) {
		select {
		case a.wake <- struct{}{}:
		default:
		}
	}
}

// Run delivers events, posted functions and renders until the app quits, then joins the native thread
// (and starts the program again after Relaunch). It returns the error that ended the app (a native
// failure, a relaunch that could not start), nil after a normal close. Meanwhile Ctrl+C and SIGTERM
// ask to quit as Quit does (OnQuitRequest may keep the app), and a second one exits at once.
func (a *App) Run() error {
	defer a.quitOnSignal()()
	for !a.ended {
		select {
		case ev, ok := <-a.events:
			if !ok {
				a.finishClosed()
				continue
			}
			sent := a.updatesSent
			a.dispatchNativeEvent(ev)
			if a.queued.Load() {
				a.renderQueued()
			}
			if ev["held"] == true {
				a.answerHeldInput(sent)
			}
		case fn := <-a.posted:
			a.invoke("posted", "", fn)
		case <-a.wake:
		}
		if a.queued.Load() {
			a.renderQueued()
		}
	}
	return errors.Join(a.fatal, a.bridge.join(), a.relaunchAfterRun())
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

func encodeMutations(muts []mutation, b []byte) []byte {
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
			b = appendNode(b, m.node, false)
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
		case "create", "patch":
			b = append(b, `,"node":`...)
			b = appendNode(b, m.node, false)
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
		a.buf = append(b, '}')
		return a.buf
	}
	if len(muts) == 0 {
		return nil
	}
	a.buf = encodeMutations(muts, a.buf[:0])
	return a.buf
}

// nativeShadow is the tree native will hold: an input without a value keeps the one it had.
func (a *App) nativeShadow(tree, previous *CompiledTree) *CompiledTree {
	a.edited = map[string]bool{}
	shadow := &CompiledTree{Document: tree.Document, Root: tree.Root, Window: tree.Window, Handlers: tree.Handlers, HandlerOrder: tree.HandlerOrder, Nodes: tree.Nodes, Media: tree.Media}
	a.carried = map[*NNode]*NNode{}
	if previous == nil {
		return shadow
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
	a.queued.Store(false)
	if a.ended || a.closing || a.committed == nil {
		return
	}
	var t UpdateTiming
	t0 := time.Now()
	next, err := a.compileView()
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
	a.syncMedia()
	a.Timings = append(a.Timings, t)
	if len(a.Timings) > 600 {
		a.Timings = a.Timings[len(a.Timings)-600:]
	}
	a.commitLifecycle(next.refs)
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
	a.ended, a.closing = true, true
	a.endLifecycle()
	// A relaunch closes it once it started the program again (relaunchAfterRun).
	if a.lifecycle.relaunching == nil {
		close(a.closed)
	}
}

func fnum(v any) float64 { f, _ := num(v); return f }

func (a *App) dispatchNativeEvent(ev map[string]any) {
	activeApp = a
	kind, _ := ev["type"].(string)
	if _, ok := ev["window"]; ok {
		return
	}
	switch kind {
	case "ready":
		a.readyOnce.Do(func() {
			close(a.ready)
			a.sendInternal(emptyPatch)
		})
	case "error":
		a.nativeError(ev)
	case "closed":
		a.finishClosed()
	case "escape":
		if a.committed != nil {
			for i := len(a.committed.HandlerOrder) - 1; i >= 0; i-- {
				id := a.committed.HandlerOrder[i]
				if h, ok := a.committed.Handlers[id]["onEscape"].(func()); ok {
					if a.invoke("escape", id, h) {
						a.Update()
					}
					break
				}
			}
		}
	case "closeRequest":
		a.closeRequest()
	case "lastWindowClosed":
		a.lastWindowClosed()
	case "sessionEnd":
		reason, _ := ev["reason"].(string)
		expired, _ := ev["expired"].(chan struct{})
		a.sessionEnd(reason, expired)
	case "windowChange", "zoom":
		a.windowEvent(kind, ev)
	case "clipboardChange":
		a.clipboardChanged(ev)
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
			// Each notification runs its own onClick; a click without an id (the Windows tray balloon) the newest.
			handler := a.lastNotify
			if id, ok := ev["id"].(string); ok {
				handler = a.notifyClicks[id]
				delete(a.notifyClicks, id)
			}
			run("notificationClick", handler)
			click := NotificationClick{}
			click.ID, _ = ev["id"].(string)
			click.Args, _ = ev["args"].(string)
			for _, listener := range append([]*func(NotificationClick){}, a.notifyListeners...) {
				l := *listener
				run("notificationClick", func() { l(click) })
			}
		}
		if ran {
			a.Update()
		}
	case "thumbnailButton":
		if a.thumbnailButtonEvent(ev) {
			a.Update()
		}
	case "menu":
		id, _ := ev["id"].(string)
		if h := a.menuHandlers[id]; h != nil && a.invoke("menu", id, h) {
			a.Update()
		}
	case "power", "battery", "network", "memoryPressure", "locale", "screensChange":
		a.systemEvent(ev)
	case "open", "shareReceived":
		a.launchedEvent(ev)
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
		if h := applyMediaEvent(ev, request); h != nil {
			id, _ := ev["id"].(string)
			a.invoke("media", id, h)
		}
		a.Update()
	case "shortcut":
		name, _ := ev["shortcut"].(string)
		if fallback, ok := ev["fallback"].(string); ok && len(a.hotkeys[name]) == 0 {
			name = fallback
		}
		modal := ev["modal"] == true
		succeeded := false
		for _, h := range append([]*hotkey{}, a.hotkeys[name]...) {
			if modal && !h.whileModal {
				continue
			}
			if a.invoke("hotkey", name, h.run) {
				succeeded = true
			}
		}
		if succeeded {
			a.Update()
		}
	case "globalHotkeyPress":
		name, _ := ev["accelerator"].(string)
		if h := a.global.handler(name); h != nil && a.invoke("hotkey", name, h) {
			a.Update()
		}
	}
	if a.viewportEvent(kind, ev) {
		a.Update()
	}
	if id, ok := ev["id"].(string); ok && !a.ended && a.committed != nil && kind != "keyboard" && kind != "pointer" {
		a.elementEvent(kind, id, ev)
	}
	for _, l := range a.listeners {
		l := l
		a.invoke("listener", "", func() { l(ev) })
	}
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
			a.Update()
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
	id := requestID()
	ch := make(chan map[string]any, 1)
	a.reqMu.Lock()
	if a.nativeGone {
		a.reqMu.Unlock()
		return nil, errors.New("tarve: native window closed")
	}
	a.pending[id] = ch
	a.reqMu.Unlock()
	command = merge(command, S{"requestId": id})
	if err := a.bridge.send(appendValue(nil, command)); err != nil {
		return nil, err
	}
	return func(timeout time.Duration) (map[string]any, error) {
		var timer <-chan time.Time
		if timeout > 0 {
			t := time.NewTimer(timeout)
			defer t.Stop()
			timer = t.C
		}
		select {
		case ev, ok := <-ch:
			if !ok {
				return nil, errors.New("tarve: native window closed")
			}
			return ev, nil
		case <-timer:
			a.reqMu.Lock()
			delete(a.pending, id)
			a.reqMu.Unlock()
			return nil, fmt.Errorf("tarve: native request timed out: %v", command["type"])
		}
	}, nil
}

// Inspect returns the native snapshot (frames, fps, nodes…).
func (a *App) Inspect() (map[string]any, error) {
	ev, err := a.Request(S{"type": "inspect"}, 10*time.Second)
	if err != nil {
		return nil, err
	}
	s, _ := ev["snapshot"].(map[string]any)
	return s, nil
}

// Stats returns native phase percentiles and memory.
func (a *App) Stats(reset bool) (map[string]any, error) {
	ev, err := a.Request(S{"type": "stats", "reset": reset}, 10*time.Second)
	if err != nil {
		return nil, err
	}
	s, _ := ev["stats"].(map[string]any)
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
	ev, err := f.app.Request(S{"type": "selection", "id": f.ID}, time.Second)
	if err != nil {
		return TextSelection{}, false
	}
	if _, ok := ev["start"].(float64); !ok {
		return TextSelection{}, false
	}
	direction, _ := ev["direction"].(string)
	return TextSelection{Start: int(fnum(ev["start"])), End: int(fnum(ev["end"])), Direction: direction}, true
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

// OnEvent adds a listener for every native event.
func (a *App) OnEvent(listener func(map[string]any)) { a.listeners = append(a.listeners, listener) }

// Debug sends a diagnostic input/resize command (Options.Debug).
func (a *App) Debug(command S) { a.sendPublic(command) }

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

type hotkey struct {
	run        func()
	whileModal bool
}

// RegisterHotkey runs handler on the shortcut, instead of the key's own action (a scroll, a
// click), not while a modal is open unless options say WhileModal; the returned func removes it.
// On a non-Latin layout a key also means the US key at its place.
func (a *App) RegisterHotkey(shortcut string, handler func(), options ...HotkeyOptions) func() {
	name := NormalizeHotkey(shortcut)
	entry := &hotkey{run: handler}
	for _, o := range options {
		entry.whileModal = entry.whileModal || o.WhileModal
	}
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

// nativeHotkeyState is what native knows of a shortcut's hotkeys: whether it has any, and whether
// one of them runs while a modal is open.
type nativeHotkeyState struct{ registered, whileModal bool }

func (a *App) nativeHotkey(name string) nativeHotkeyState {
	state := nativeHotkeyState{registered: len(a.hotkeys[name]) > 0}
	for _, h := range a.hotkeys[name] {
		state.whileModal = state.whileModal || h.whileModal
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
	a.sendPublic(command)
}
