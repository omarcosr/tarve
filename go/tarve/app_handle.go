package tarve

import (
	"errors"
	"math"
	"runtime"
	"runtime/debug"
	"time"
)

// listenerList holds listeners in the order they were added; each add returns its removal.
type listenerList[F any] struct{ entries []*F }

func (l *listenerList[F]) add(f F) func() {
	entry := &f
	l.entries = append(l.entries, entry)
	return func() {
		for i, e := range l.entries {
			if e == entry {
				l.entries = append(l.entries[:i:i], l.entries[i+1:]...)
				return
			}
		}
	}
}

// snapshot is the listeners now: one a listener adds or removes takes effect from the next event.
func (l *listenerList[F]) snapshot() []F {
	out := make([]F, len(l.entries))
	for i, e := range l.entries {
		out[i] = *e
	}
	return out
}

// windowState is what the window's own events report: full screen, focus, its native handle.
type windowState struct {
	fullscreen, focused bool
	handle              string
	fullscreenListeners listenerList[func(bool)]
	focusListeners      listenerList[func(bool, WindowFocusChange)]
}

// Err is the error that ended the app (a native failure: the window failed, its thread panicked or
// the event transport broke); nil while it runs and after a normal close (app.error).
func (a *App) Err() error { return a.fatal }

// LayoutAnswer is LayoutAsync's answer: the boxes, nil once the app has closed.
type LayoutAnswer struct {
	Boxes map[string]LayoutBox
	Err   error
}

// LayoutAsync is Layout without blocking (app.layoutAsync): it renders a queued update and sends
// the request, and the channel gets the boxes once native answers while the app goroutine keeps
// running. Call it on the app goroutine (a handler or a Post-ed func).
func (a *App) LayoutAsync(ids ...string) <-chan LayoutAnswer {
	out := make(chan LayoutAnswer, 1)
	if a.ended || a.closing {
		out <- LayoutAnswer{}
		return out
	}
	a.Flush()
	id := requestID()
	ch := a.req.add(id, a)
	if err := a.bridge.send(appendValue(nil, S{"type": "layout", "ids": ids, "requestId": id})); err != nil {
		a.req.take(id)
		out <- LayoutAnswer{Err: err}
		return out
	}
	go func() {
		ev, err := a.awaitAnswer(id, ch, "layout", timeoutAfter(10*time.Second))
		switch {
		case err != nil && a.closedNow():
			out <- LayoutAnswer{}
		case err != nil:
			out <- LayoutAnswer{Err: err}
		default:
			out <- LayoutAnswer{Boxes: layoutBoxes(ev)}
		}
	}()
	return out
}

func (a *App) closedNow() bool {
	select {
	case <-a.closed:
		return true
	default:
		return false
	}
}

func layoutBoxes(ev map[string]any) map[string]LayoutBox {
	raw, _ := ev["boxes"].(map[string]any)
	boxes := make(map[string]LayoutBox, len(raw))
	for id, v := range raw {
		m, ok := v.(map[string]any)
		if !ok {
			continue
		}
		boxes[id] = LayoutBox{Width: fnum(m["width"]), Height: fnum(m["height"]), X: fnum(m["x"]), Y: fnum(m["y"]),
			BorderWidth: fnum(m["borderWidth"]), BorderHeight: fnum(m["borderHeight"]),
			ScrollX: fnum(m["scrollX"]), ScrollY: fnum(m["scrollY"]), ScrollMaxX: fnum(m["scrollMaxX"]), ScrollMaxY: fnum(m["scrollMaxY"])}
	}
	return boxes
}

// FocusedSelection is the focused text field and its selection in UTF-8 offsets into its value
// (app.textSelection()).
type FocusedSelection struct {
	ID            string
	Anchor, Focus int
}

// TextSelection reads the focused text field and its selection from native; ok is false when
// nothing editable has focus or native did not answer.
func (a *App) TextSelection() (selection FocusedSelection, ok bool) {
	if a.ended || a.closing {
		return FocusedSelection{}, false
	}
	ev, err := a.requestSync(S{"type": "selection"}, time.Second)
	if err != nil {
		a.reportError("bridge", err)
		return FocusedSelection{}, false
	}
	target, isString := ev["target"].(string)
	if !isString {
		return FocusedSelection{}, false
	}
	return FocusedSelection{ID: target, Anchor: int(fnum(ev["anchor"])), Focus: int(fnum(ev["focus"]))}, true
}

// CapturePointer is DOM setPointerCapture: pointer moves report to node id alone (onPointerMove),
// outside its box too, and presses name it, until ReleasePointer.
func (a *App) CapturePointer(id string) {
	if !a.ended {
		a.sendAfterRender(S{"type": "capturePointer", "id": id})
	}
}

// ReleasePointer ends CapturePointer (capturePointer(null)).
func (a *App) ReleasePointer() {
	if !a.ended {
		a.sendAfterRender(S{"type": "capturePointer", "id": jsonNull{}})
	}
}

// IsFullscreen reports whether the window is full screen now: the app's request, F11-style
// system shortcuts or the OS, as its "fullscreen" events report it.
func (a *App) IsFullscreen() bool { return a.window.fullscreen }

// OnFullscreenChange is called when the window enters or leaves full screen, however it happened.
// The returned func removes it.
func (a *App) OnFullscreenChange(listener func(fullscreen bool)) func() {
	return a.window.fullscreenListeners.add(listener)
}

// Lifecycle reports whether the app is in front of the user (app.lifecycle()), as Android's
// activity reports it, from the app's start on: "active" while resumed; "inactive" from its
// creation or start until it resumes (a launch builds its first view "inactive", then turns
// "active") and from its pause (a system dialog such as a permission prompt in front, on the way
// out; on Android 9 and earlier also another app's pane having the focus in multi-window, where
// from Android 10 both panes stay resumed); "background" from its stop (another
// app or the home screen in front, the screen off, also one of the app's own full-screen
// activities such as the WebSignIn page). Always "active" on desktops for now.
func (a *App) Lifecycle() string {
	if a.lifecycleState == "" {
		return "active"
	}
	return a.lifecycleState
}

// lifecycleListener is an OnLifecycleChange listener; heard once it got a state.
type lifecycleListener struct {
	fn             func(string)
	heard, removed bool
}

func (a *App) tellLifecycle(l *lifecycleListener) {
	l.heard = true
	state := a.Lifecycle()
	a.invoke("lifecycle", "", func() { l.fn(state) })
}

// OnLifecycleChange calls listener with Lifecycle on the app's goroutine right after this call
// (Post) and with each change after that (app.onLifecycleChange). The returned func removes it.
func (a *App) OnLifecycleChange(listener func(state string)) func() {
	entry := &lifecycleListener{fn: listener}
	remove := a.lifecycleListeners.add(entry)
	a.Post(func() {
		if !entry.heard && !entry.removed {
			a.tellLifecycle(entry)
		}
	})
	return func() {
		entry.removed = true
		remove()
	}
}

// WindowFocusChange says where the focus went when a window lost it; empty when it went to
// another app or is unknown. To is the app's window that took it ("main" for the first window, else
// its OpenWindow id) and PointerTarget the node of that window the click that took it reaches.
type WindowFocusChange struct {
	To, PointerTarget string
}

// IsFocused reports whether the window is the active one (has the keyboard focus).
func (a *App) IsFocused() bool { return a.window.focused }

// OnFocusChange is called when the window becomes or stops being the active window; on blur,
// change says where the focus went (Windows). The returned func removes it.
func (a *App) OnFocusChange(listener func(focused bool, change WindowFocusChange)) func() {
	return a.window.focusListeners.add(listener)
}

func (a *App) windowFocusEvent(ev map[string]any) {
	focused, _ := ev["focused"].(bool)
	if focused == a.window.focused {
		return
	}
	a.window.focused = focused
	change := WindowFocusChange{}
	change.To, _ = ev["to"].(string)
	change.PointerTarget, _ = ev["pointerTarget"].(string)
	for _, l := range a.window.focusListeners.snapshot() {
		a.invoke("windowFocus", "", func() { l(focused, change) })
	}
}

// NativeHandle is the native window: HWND on Windows, XID on X11 (wl_surface* on Wayland), as a
// decimal string for FFI; "" until Ready.
func (a *App) NativeHandle() string { return a.window.handle }

// Bounds moves and/or resizes the window (SetBounds): X, Y its outer top-left, Width, Height its
// client size, in logical px (physical screen px with Physical). A nil field keeps its value.
type Bounds struct {
	X, Y, Width, Height *float64
	Physical            bool
}

// SetBounds moves and/or resizes the window after it opened.
func (a *App) SetBounds(bounds Bounds) {
	command := S{"type": "windowBounds"}
	for _, f := range []struct {
		key   string
		value *float64
	}{{"x", bounds.X}, {"y", bounds.Y}, {"width", bounds.Width}, {"height", bounds.Height}} {
		if f.value == nil {
			continue
		}
		v := *f.value
		if math.IsNaN(v) || math.IsInf(v, 0) {
			panic("tarve: SetBounds " + f.key + " must be a finite number")
		}
		if (f.key == "width" || f.key == "height") && v <= 0 {
			panic("tarve: SetBounds " + f.key + " must be positive")
		}
		command[f.key] = v
	}
	if bounds.Physical {
		command["physical"] = true
	}
	if !a.ended {
		a.sendPublic(command)
	}
}

// SetOpacity sets the whole window's opacity, 0–1 (Windows and X11).
func (a *App) SetOpacity(opacity float64) {
	if math.IsNaN(opacity) || math.IsInf(opacity, 0) {
		panic("tarve: SetOpacity takes a number from 0 to 1")
	}
	if !a.ended {
		a.sendPublic(S{"type": "windowOpacity", "opacity": math.Min(1, math.Max(0, opacity))})
	}
}

// AppBarOptions are AppBar's: Size (logical px, default 48) and Overlap (how far past the
// reserved strip the window reaches, default 0).
type AppBarOptions struct {
	Size, Overlap *float64
}

// AppBar docks the window to a screen edge ("top", "bottom", "left" or "right") as a Windows
// AppBar, reserving that space; "" gives the space back and releases the AppBar, which stays
// registered with the shell, reserving nothing, while OnAppBarChange listeners are registered
// (released on close too).
func (a *App) AppBar(edge string, options ...AppBarOptions) {
	var e any = jsonNull{}
	switch edge {
	case "top", "bottom", "left", "right":
		e = edge
	case "":
	default:
		panic(`tarve: AppBar edge must be "top", "bottom", "left", "right" or ""`)
	}
	command := S{"type": "appBar", "edge": e}
	if len(options) > 0 {
		if s := options[0].Size; s != nil {
			if !(*s > 0) || math.IsInf(*s, 0) {
				panic("tarve: AppBar size must be a positive number")
			}
			command["size"] = *s
		}
		if o := options[0].Overlap; o != nil {
			if !(*o >= 0) || math.IsInf(*o, 0) {
				panic("tarve: AppBar overlap must be a number of 0 or more")
			}
			command["overlap"] = *o
		}
	}
	if !a.ended {
		a.sendPublic(command)
	}
}

// AppBarChange is what the shell told the window's AppBar (OnAppBarChange): Change is
// "fullscreenOpen" or "fullscreenClose" (a full-screen app opened or closed), "taskbarState" (the
// taskbar's auto-hide or always-on-top state changed), "position" (the taskbar or another AppBar
// moved; a docked bar has docked again by then), "arrangeStart" or "arrangeEnd" (the user is about
// to cascade, tile or minimize every window, or did).
type AppBarChange struct {
	Change string
}

// OnAppBarChange calls listener with what the shell tells AppBars (Windows). The shell tells only
// AppBars: while a listener is registered, a window AppBar has not docked registers as an AppBar
// that reserves no space (AppBar("") keeps that registration), let go as the last listener goes or
// the window closes. Without Explorer's taskbar (the app started before it, Explorer restarting) an
// error says so, and the window registers once the taskbar starts. Elsewhere it is never called: Linux, macOS and Android report an error as a
// listener registers. The returned func removes the listener.
func (a *App) OnAppBarChange(listener func(AppBarChange)) func() {
	entry := &listener
	a.appBarChangeListeners = append(a.appBarChangeListeners, entry)
	a.syncAppBarEvents()
	return func() {
		for i, l := range a.appBarChangeListeners {
			if l == entry {
				a.appBarChangeListeners = append(a.appBarChangeListeners[:i:i], a.appBarChangeListeners[i+1:]...)
				a.syncAppBarEvents()
				break
			}
		}
	}
}

func (a *App) syncAppBarEvents() {
	wanted := len(a.appBarChangeListeners) > 0 && !a.ended
	if wanted == a.appBarEventsSent {
		return
	}
	a.appBarEventsSent = wanted
	a.sendInternal(S{"type": "appBarEvents", "enabled": wanted})
}

// appBarEvent runs the listeners of an appBarChange event.
func (a *App) appBarEvent(ev map[string]any) {
	change := AppBarChange{}
	change.Change, _ = ev["change"].(string)
	for _, l := range append([]*func(AppBarChange){}, a.appBarChangeListeners...) {
		a.invoke("appBarChange", "", func() { (*l)(change) })
	}
}

// TaskbarState is the taskbar's state (Windows). AlwaysOnTop is what the shell answers: since
// Windows 7 the taskbar is always on top, and Explorer neither reports nor takes it (false).
// Supported is false off Windows; Error says the shell did not answer (no taskbar, or Explorer
// hung), the state then false.
type TaskbarState struct {
	Supported, AutoHide, AlwaysOnTop bool
	Error                            string
}

// TaskbarStateChange is what SetTaskbarState sets; a nil field keeps its value.
type TaskbarStateChange struct {
	AutoHide, AlwaysOnTop *bool
}

// TaskbarState reads the taskbar's auto-hide and always-on-top state (ABM_GETSTATE) from
// Explorer's taskbar, even when the app hosts a Shell_TrayWnd of its own. Explorer takes 90–500 ms
// to answer while it is busy: native asks it on a thread of its own, and this blocks until it
// answers, so call it from a goroutine.
func (a *App) TaskbarState() (TaskbarState, error) {
	return a.taskbarState(TaskbarStateChange{})
}

// SetTaskbarState sets the taskbar's auto-hide and always-on-top state (ABM_SETSTATE) and returns
// the state read back, as TaskbarState reaches it; nothing is set when the taskbar already is so.
// It changes no window's z-order. It blocks until Explorer answers: call it from a goroutine.
func (a *App) SetTaskbarState(change TaskbarStateChange) (TaskbarState, error) {
	return a.taskbarState(change)
}

func (a *App) taskbarState(change TaskbarStateChange) (TaskbarState, error) {
	command := S{"type": "taskbarState"}
	if change.AutoHide != nil {
		command["autoHide"] = *change.AutoHide
	}
	if change.AlwaysOnTop != nil {
		command["alwaysOnTop"] = *change.AlwaysOnTop
	}
	// Native always answers: once the shell has, or each of its messages' 10 s bound passed.
	ev, err := a.Request(command, 0)
	if err != nil {
		return TaskbarState{}, err
	}
	if ev["type"] != "taskbarState" {
		err := errors.New("tarve: unexpected native response")
		a.reportError("request:taskbarState", err)
		return TaskbarState{}, err
	}
	state := TaskbarState{Supported: ev["supported"] == true, AutoHide: ev["autoHide"] == true, AlwaysOnTop: ev["alwaysOnTop"] == true}
	state.Error, _ = ev["error"].(string)
	return state, nil
}

// Rect is a rectangle in screen px.
type Rect struct{ X, Y, Width, Height float64 }

// ScreenInfo is a monitor (@tarve/protocol ScreenInfo), in physical screen px; WorkArea leaves out
// the taskbar and docked AppBars, Scale is device pixels per logical px.
type ScreenInfo struct {
	Name                string
	X, Y, Width, Height float64
	WorkArea            Rect
	Scale               float64
	Primary             bool
}

func screenList(v any) []ScreenInfo {
	list, _ := v.([]any)
	out := make([]ScreenInfo, 0, len(list))
	for _, item := range list {
		m, _ := item.(map[string]any)
		s := ScreenInfo{X: fnum(m["x"]), Y: fnum(m["y"]), Width: fnum(m["width"]), Height: fnum(m["height"]), Scale: fnum(m["scale"]), Primary: m["primary"] == true}
		s.Name, _ = m["name"].(string)
		if work, ok := m["workArea"].(map[string]any); ok {
			s.WorkArea = Rect{fnum(work["x"]), fnum(work["y"]), fnum(work["width"]), fnum(work["height"])}
		}
		out = append(out, s)
	}
	return out
}

// Screens lists every monitor and the pointer's screen position (nil where unknown, e.g. Wayland).
// It blocks until native answers: call it from a goroutine.
func (a *App) Screens() ([]ScreenInfo, *Point, error) {
	ev, err := a.Request(S{"type": "screens"}, 10*time.Second)
	if err != nil {
		return nil, nil, err
	}
	if ev["type"] != "screens" {
		err := errors.New("tarve: unexpected native response")
		a.reportError("request:screens", err)
		return nil, nil, err
	}
	var cursor *Point
	if c, ok := ev["cursor"].(map[string]any); ok {
		cursor = &Point{X: fnum(c["x"]), Y: fnum(c["y"])}
	}
	return screenList(ev["screens"]), cursor, nil
}

// Screen is the monitor the window is on (most of it); nil where unknown (Wayland, no window yet).
// It blocks until native answers: call it from a goroutine.
func (a *App) Screen() (*ScreenInfo, error) {
	ev, err := a.Request(S{"type": "screens"}, 10*time.Second)
	if err != nil {
		return nil, err
	}
	if ev["type"] != "screens" {
		err := errors.New("tarve: unexpected native response")
		a.reportError("request:screens", err)
		return nil, err
	}
	index, ok := num(ev["windowScreen"])
	screens := screenList(ev["screens"])
	if !ok || index < 0 || int(index) >= len(screens) {
		return nil, nil
	}
	return &screens[int(index)], nil
}

// MoveToBackground sends the app to the background (Android: the task goes behind the launcher),
// else minimizes the window.
func (a *App) MoveToBackground() {
	if !a.ended {
		a.sendPublic(S{"type": "window", "action": "minimize"})
	}
}

// SetFrameOverlay shows or hides the native frame-time graph.
func (a *App) SetFrameOverlay(enabled bool) {
	if !a.ended {
		a.sendPublic(S{"type": "frameOverlay", "enabled": enabled})
	}
}

// SetMaxFps caps animation frames per second; DisplayRefresh follows the display's refresh rate.
// Motion keeps its speed.
func (a *App) SetMaxFps(fps float64) {
	if fps != DisplayRefresh && !(fps > 0 && !math.IsInf(fps, 0)) {
		panic("tarve: SetMaxFps expects a positive number or DisplayRefresh")
	}
	if !a.ended {
		a.sendPublic(S{"type": "frameRate", "maxFps": maxFpsValue(fps)})
	}
}

// Capture writes the rendered window to a PNG at path (Options.Debug), after a queued render. It
// blocks until native answers or the app closes, also in a handler.
func (a *App) Capture(path string) error {
	if !a.options.Debug {
		return errors.New("tarve: enable Options.Debug to capture the rendered scene")
	}
	ev, err := a.requestAfterRender(S{"type": "capture", "path": path}, 0)
	if err != nil {
		return err
	}
	if ev["type"] != "captured" {
		err := errors.New("tarve: unexpected native capture response")
		a.reportError("request:capture", err)
		return err
	}
	if msg, _ := ev["error"].(string); msg != "" {
		err := errors.New(msg)
		a.reportError("request:capture", err)
		return err
	}
	return nil
}

// AdvanceMotion advances the native deterministic motion clock (Options.Debug), after a queued
// render. It blocks until native answers or the app closes, also in a handler.
func (a *App) AdvanceMotion(d time.Duration) error {
	if !a.options.Debug {
		return errors.New("tarve: enable Options.Debug to advance native motion")
	}
	ms := float64(d) / float64(time.Millisecond)
	if ms < 0 || ms > 60000 {
		return errors.New("tarve: AdvanceMotion takes 0 to 60 s")
	}
	ev, err := a.requestAfterRender(S{"type": "motionAdvance", "milliseconds": ms}, 0)
	if err != nil {
		return err
	}
	if ev["type"] != "motionAdvanced" {
		err := errors.New("tarve: unexpected native motion response")
		a.reportError("request:motionAdvance", err)
		return err
	}
	if msg, _ := ev["error"].(string); msg != "" {
		err := errors.New(msg)
		a.reportError("request:motionAdvance", err)
		return err
	}
	return nil
}

// Remount replaces the view in the same native window, resetting component state (instances
// clean up, refs clear) and any dev error overlay.
func (a *App) Remount(view func() Child) {
	if a.ended || a.closing {
		return
	}
	a.view = view
	a.endLifecycle()
	styles := a.scope.styles
	a.scope = newRenderScope()
	a.scope.app, a.scope.styles = a, styles
	a.devError = nil
	a.Update()
}

// frameCallbacks are RequestAnimationFrame's callbacks for the next "frame" event, in the order
// they were requested.
type frameCallbacks struct {
	next    []frameCallback
	running []frameCallback
	last    int
	sent    bool
}

type frameCallback struct {
	handle int
	run    func(time.Duration)
}

var processStart = time.Now()

// RequestAnimationFrame calls callback once, as this window's next frame starts (the browser's
// requestAnimationFrame): on the display's vsync, with the time (since the process started, or the
// frame event's own time from a clock that steps it) all of that frame's callbacks share. Changes made in it are drawn in the frame after; request again from
// the callback to animate. No frames come while the window is hidden or minimized. It returns the
// handle CancelAnimationFrame takes.
func (a *App) RequestAnimationFrame(callback func(time.Duration)) int {
	if callback == nil {
		panic("tarve: RequestAnimationFrame expects a function")
	}
	a.frames.last++
	handle := a.frames.last
	if a.ended {
		return handle
	}
	a.frames.next = append(a.frames.next, frameCallback{handle, callback})
	if a.frames.running == nil {
		a.syncFrameCallbacks()
	}
	return handle
}

// CancelAnimationFrame cancels a RequestAnimationFrame callback that has not run yet.
func (a *App) CancelAnimationFrame(handle int) {
	for i, c := range a.frames.running {
		if c.handle == handle {
			a.frames.running[i].run = nil
		}
	}
	for i, c := range a.frames.next {
		if c.handle == handle {
			a.frames.next = append(a.frames.next[:i:i], a.frames.next[i+1:]...)
			if a.frames.running == nil {
				a.syncFrameCallbacks()
			}
			return
		}
	}
}

// syncFrameCallbacks tells native whether to emit "frame" every frame: while callbacks wait.
func (a *App) syncFrameCallbacks() {
	wanted := len(a.frames.next) > 0 && !a.ended
	if wanted == a.frames.sent {
		return
	}
	a.frames.sent = wanted
	a.sendInternal(S{"type": "frameCallbacks", "enabled": wanted})
}

func (a *App) runFrameCallbacks(now time.Duration) {
	if len(a.frames.next) == 0 {
		return
	}
	due := a.frames.next
	a.frames.next = nil
	a.frames.running = due
	for i := range due {
		run := a.frames.running[i].run
		if run == nil {
			continue
		}
		a.frames.running[i].run = nil
		a.invoke("frame", "", func() { run(now) })
	}
	a.frames.running = nil
	if len(a.changedCanvas) > 0 {
		a.commitCanvases()
	}
	a.syncFrameCallbacks()
}

// backEntry is an OnBack listener.
type backEntry struct {
	handler  func() bool
	priority float64
	order    int
	escape   bool
}

// BackOptions are OnBack's: Priority orders listeners (highest first, default 0, then the latest
// added); Escape also runs the listener for an Escape no open overlay or focused control took.
type BackOptions struct {
	Priority float64
	Escape   bool
}

var androidBack = runtime.GOOS == "android"

// OnBack listens for back navigation (Android's Back button or gesture). The topmost open Modal,
// Sheet, Popover or CommandPalette closes first, on its own; then listeners run, highest Priority
// first, until one returns true. When none does, Android goes on to the Window's onCloseRequest (or
// closes). With Escape the listener also runs for an Escape no open overlay or focused control took
// (desktops). The returned func removes the listener.
func (a *App) OnBack(handler func() bool, options ...BackOptions) func() {
	if handler == nil {
		panic("tarve: OnBack needs a function")
	}
	entry := &backEntry{handler: handler, order: a.backOrder}
	a.backOrder++
	if len(options) > 0 {
		if math.IsNaN(options[0].Priority) || math.IsInf(options[0].Priority, 0) {
			panic("tarve: OnBack priority must be a finite number")
		}
		entry.priority, entry.escape = options[0].Priority, options[0].Escape
	}
	a.back = append(a.back, entry)
	if len(a.back) == 1 {
		a.Update()
	}
	return func() {
		for i, e := range a.back {
			if e == entry {
				a.back = append(a.back[:i:i], a.back[i+1:]...)
				if len(a.back) == 0 {
					a.Update()
				}
				return
			}
		}
	}
}

// runBackHandlers runs OnBack listeners until one returns true.
func (a *App) runBackHandlers(fromEscape bool) bool {
	ordered := make([]*backEntry, 0, len(a.back))
	for _, e := range a.back {
		if !fromEscape || e.escape {
			ordered = append(ordered, e)
		}
	}
	for i := 1; i < len(ordered); i++ {
		for j := i; j > 0 && backBefore(ordered[j], ordered[j-1]); j-- {
			ordered[j], ordered[j-1] = ordered[j-1], ordered[j]
		}
	}
	for _, e := range ordered {
		taken := false
		if !a.invoke("back", "", func() { taken = e.handler() }) {
			taken = true
		}
		if taken {
			a.handlerRan()
			return true
		}
	}
	return false
}

func backBefore(x, y *backEntry) bool {
	if x.priority != y.priority {
		return x.priority > y.priority
	}
	return x.order > y.order
}

// focusEscape: a node whose onEscape means "Escape while I have focus" (a text field, a focus
// target), not an overlay's close.
func focusEscape(tree *CompiledTree, id string) bool {
	n := tree.Nodes[id]
	return n != nil && (n.Kind == "input" || n.Kind == "textarea" || n.F["focusTarget"] == true)
}

// topEscape is the topmost open overlay's onEscape owner (Modal, Sheet, Popover, CommandPalette).
func topEscape(tree *CompiledTree) string {
	for i := len(tree.HandlerOrder) - 1; i >= 0; i-- {
		id := tree.HandlerOrder[i]
		if _, ok := tree.Handlers[id]["onEscape"].(func()); ok && !focusEscape(tree, id) {
			return id
		}
	}
	return ""
}

// escape: a focused field's (or focus target's) own onEscape takes it first; else the topmost
// overlay's; else OnBack listeners with Escape.
func (a *App) escape(ev map[string]any) {
	if a.ended || a.committed == nil {
		return
	}
	id := ""
	if target, ok := ev["target"].(string); ok && focusEscape(a.committed, target) {
		if _, ok := a.committed.Handlers[target]["onEscape"].(func()); ok {
			id = target
		}
	}
	if id == "" {
		id = topEscape(a.committed)
	}
	if id == "" {
		a.runBackHandlers(true)
		return
	}
	if a.invoke("escape", id, a.committed.Handlers[id]["onEscape"].(func())) {
		a.handlerRan()
	}
}

// androidBack handles Android's Back (a close request there): the topmost overlay closes, else an
// OnBack listener takes it; true when one did, and the close request is cancelled.
func (a *App) androidBack() bool {
	if !androidBack || a.ended || a.committed == nil {
		return false
	}
	taken := false
	if id := topEscape(a.committed); id != "" {
		taken = true
		if a.invoke("back", id, a.committed.Handlers[id]["onEscape"].(func())) {
			a.handlerRan()
		}
	} else {
		taken = a.runBackHandlers(false)
	}
	if taken {
		a.sendInternal(S{"type": "cancelCloseRequest"})
	}
	return taken
}

// collectInBackground: nothing of the app can be seen any more (background); a full collection
// gives the heap back to the system, then native frees its own pages (releaseMemory).
// Several background events before it runs share one collection.
func (a *App) collectInBackground() {
	loop := a.loop()
	if loop.perf.collecting {
		return
	}
	loop.perf.collecting = true
	a.Post(func() {
		loop.perf.collecting = false
		debug.FreeOSMemory()
		a.sendInternal(S{"type": "releaseMemory"})
	})
}
