package tarve

import (
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"reflect"
	"runtime"
	"slices"
	"strconv"
	"strings"
	"sync"
	"testing"
	"time"
)

// liveApp runs view on an answeringBridge (answer may be nil) until the test ends.
func liveApp(t *testing.T, view func() Child, options Options, answer func(map[string]any) string, events ...string) (*App, *answeringBridge) {
	t.Helper()
	if answer == nil {
		answer = func(map[string]any) string { return "" }
	}
	bridge := &answeringBridge{events: make(chan string, 64), answer: answer}
	for _, event := range append([]string{`{"type":"ready"}`}, events...) {
		bridge.events <- event
	}
	a, err := startApp(view, options, bridge)
	if err != nil {
		t.Fatal(err)
	}
	done := make(chan error, 1)
	go func() { done <- a.Run() }()
	t.Cleanup(func() {
		bridge.events <- `{"type":"closed"}`
		select {
		case <-done:
		case <-time.After(5 * time.Second):
			t.Error("Run did not return after closed")
		}
	})
	return a, bridge
}

// onApp runs fn on the app's goroutine and waits for it.
func onApp(t *testing.T, a *App, fn func()) {
	t.Helper()
	done := make(chan struct{})
	a.Post(func() {
		defer close(done)
		fn()
	})
	select {
	case <-done:
	case <-time.After(5 * time.Second):
		t.Fatal("the app goroutine did not run the posted function")
	}
}

// sentOfType are the commands of type kind the app sent, decoded.
func sentOfType(b *answeringBridge, kind string) []map[string]any {
	b.mu.Lock()
	defer b.mu.Unlock()
	var out []map[string]any
	for _, frame := range b.sent {
		var command map[string]any
		if json.Unmarshal([]byte(frame), &command) == nil && command["type"] == kind {
			out = append(out, command)
		}
	}
	return out
}

func decoded(t *testing.T, text string) map[string]any {
	t.Helper()
	var out map[string]any
	if err := json.Unmarshal([]byte(text), &out); err != nil {
		t.Fatal(err)
	}
	return out
}

func number(v float64) *float64 { return &v }

// The window commands carry what app.ts's setBounds, setOpacity, appBar, setFrameOverlay,
// setMaxFps, moveToBackground and show send.
func TestWindowCommandsSendTheTypeScriptWire(t *testing.T) {
	a, bridge := liveApp(t, func() Child { return Window(Props{"title": "t"}) }, Options{}, nil)
	onApp(t, a, func() {
		a.SetBounds(Bounds{X: number(10), Width: number(300), Physical: true})
		a.SetOpacity(2)
		a.AppBar("top", AppBarOptions{Size: number(40)})
		a.AppBar("")
		a.SetFrameOverlay(true)
		a.SetMaxFps(30)
		a.SetMaxFps(DisplayRefresh)
		a.MoveToBackground()
		inactive, active := false, true
		a.Show()
		a.ShowWith(ShowOptions{Activate: &active})
		a.ShowWith(ShowOptions{Activate: &inactive})
	})
	for kind, want := range map[string][]string{
		"windowBounds":  {`{"type":"windowBounds","x":10,"width":300,"physical":true}`},
		"windowOpacity": {`{"type":"windowOpacity","opacity":1}`},
		"appBar":        {`{"type":"appBar","edge":"top","size":40}`, `{"type":"appBar","edge":null}`},
		"frameOverlay":  {`{"type":"frameOverlay","enabled":true}`},
		"frameRate":     {`{"type":"frameRate","maxFps":30}`, `{"type":"frameRate","maxFps":null}`},
		"window":        {`{"type":"window","action":"minimize"}`, `{"type":"window","action":"show"}`, `{"type":"window","action":"show"}`, `{"type":"window","action":"show","activate":false}`},
	} {
		got := sentOfType(bridge, kind)
		if len(got) != len(want) {
			t.Fatalf("%s commands %v, want %v", kind, got, want)
		}
		for i := range want {
			if !reflect.DeepEqual(got[i], decoded(t, want[i])) {
				t.Errorf("%s command %v, want %s", kind, got[i], want[i])
			}
		}
	}
	for name, call := range map[string]func(){
		"SetBounds width": func() { a.SetBounds(Bounds{Width: number(0)}) },
		"SetOpacity NaN":  func() { a.SetOpacity(nan()) },
		"AppBar edge":     func() { a.AppBar("middle") },
		"SetMaxFps 0":     func() { a.SetMaxFps(0) },
	} {
		if !panics(call) {
			t.Errorf("%s did not panic", name)
		}
	}
}

func nan() float64 {
	zero := 0.0
	return zero / zero
}

func panics(fn func()) (panicked bool) {
	defer func() { panicked = recover() != nil }()
	fn()
	return false
}

// fullscreen and windowFocus events reach the listeners and the state readers; a focus change
// says where the focus went; screensChange lists the monitors.
func TestFullscreenFocusAndScreenEvents(t *testing.T) {
	var fullscreen []bool
	var focus []string
	var screens [][]ScreenInfo
	var mu sync.Mutex
	heard := make(chan struct{}, 8)
	a, bridge := liveApp(t, func() Child { return Window(Props{"title": "t"}) }, Options{}, nil)
	onApp(t, a, func() {
		a.OnFullscreenChange(func(on bool) { mu.Lock(); fullscreen = append(fullscreen, on); mu.Unlock(); heard <- struct{}{} })
		a.OnFocusChange(func(focused bool, change WindowFocusChange) {
			mu.Lock()
			focus = append(focus, strings.Join([]string{map[bool]string{true: "in", false: "out"}[focused], change.To, change.PointerTarget}, ":"))
			mu.Unlock()
			heard <- struct{}{}
		})
		a.OnScreensChange(func(list []ScreenInfo) { mu.Lock(); screens = append(screens, list); mu.Unlock(); heard <- struct{}{} })
	})
	bridge.events <- `{"type":"fullscreen","fullscreen":true}`
	bridge.events <- `{"type":"fullscreen","fullscreen":true}`
	bridge.events <- `{"type":"windowFocus","focused":true}`
	bridge.events <- `{"type":"windowFocus","focused":false,"to":"settings","pointerTarget":"save"}`
	bridge.events <- `{"type":"screensChange","screens":[{"name":"A","x":0,"y":0,"width":1920,"height":1080,"workArea":{"x":0,"y":0,"width":1920,"height":1040},"scale":1.5,"primary":true}]}`
	// Events run in order: the screens listener, last, has seen every one before it.
	for range 4 {
		select {
		case <-heard:
		case <-time.After(5 * time.Second):
			t.Fatal("a listener did not hear its event")
		}
	}
	var fullNow, focusedNow bool
	onApp(t, a, func() { fullNow, focusedNow = a.IsFullscreen(), a.IsFocused() })
	mu.Lock()
	defer mu.Unlock()
	if !reflect.DeepEqual(fullscreen, []bool{true}) || !fullNow {
		t.Errorf("fullscreen %v (now %v), want one change to true", fullscreen, fullNow)
	}
	if !reflect.DeepEqual(focus, []string{"in::", "out:settings:save"}) || focusedNow {
		t.Errorf("focus %v (now %v)", focus, focusedNow)
	}
	want := []ScreenInfo{{Name: "A", Width: 1920, Height: 1080, WorkArea: Rect{0, 0, 1920, 1040}, Scale: 1.5, Primary: true}}
	if len(screens) != 1 || !reflect.DeepEqual(screens[0], want) {
		t.Errorf("screens %v, want %v", screens, want)
	}
}

// OnLifecycleChange hears Lifecycle at once, then each change of Android's activity once (Home:
// pause, stop; back: start, resume); a listener removed before its first call or later hears no
// more, and one added just before a change hears that state alone.
func TestLifecycleChanges(t *testing.T) {
	var states []string
	var mu sync.Mutex
	// The witness is added last, so it hears each state after the listeners under test.
	witness := make(chan string, 8)
	a, bridge := liveApp(t, func() Child { return Window(Props{"title": "t"}) }, Options{}, nil)
	var before, after string
	var stop func()
	record := func(state string) {
		mu.Lock()
		states = append(states, state+" (now "+a.Lifecycle()+")")
		mu.Unlock()
	}
	onApp(t, a, func() {
		before = a.Lifecycle()
		stop = a.OnLifecycleChange(record)
		a.OnLifecycleChange(func(state string) { record("removed: " + state) })()
		a.OnLifecycleChange(func(state string) { witness <- state })
	})
	heard := func(want string) {
		t.Helper()
		select {
		case state := <-witness:
			if state != want {
				t.Fatalf("heard %q, want %q", state, want)
			}
		case <-time.After(5 * time.Second):
			t.Fatalf("no %q heard", want)
		}
	}
	heard("active")
	for _, state := range []string{"inactive", "inactive", "background", "inactive", "active"} {
		bridge.events <- `{"type":"lifecycle","state":"` + state + `"}`
	}
	for _, state := range []string{"inactive", "background", "inactive", "active"} {
		heard(state)
	}
	late := make(chan string, 4)
	onApp(t, a, func() {
		a.OnLifecycleChange(func(state string) { late <- state })
		// This change comes before the new listener's first call.
		a.dispatchNativeEvent(map[string]any{"type": "lifecycle", "state": "inactive"})
	})
	heard("inactive")
	onApp(t, a, stop)
	bridge.events <- `{"type":"lifecycle","state":"background"}`
	heard("background")
	onApp(t, a, func() { after = a.Lifecycle() })
	close(late)
	var lateStates []string
	for state := range late {
		lateStates = append(lateStates, state)
	}
	mu.Lock()
	defer mu.Unlock()
	want := []string{"active (now active)", "inactive (now inactive)", "background (now background)", "inactive (now inactive)", "active (now active)", "inactive (now inactive)"}
	if before != "active" || !reflect.DeepEqual(states, want) || !reflect.DeepEqual(lateStates, []string{"inactive", "background"}) || after != "background" {
		t.Errorf("before %q, heard %v, late listener %v, after %q", before, states, lateStates, after)
	}
}

// startedBehindBridge is an answeringBridge whose activity is in state at the start
// (tarve_lifecycle).
type startedBehindBridge struct {
	*answeringBridge
	state string
}

func (b startedBehindBridge) lifecycleState() string { return b.state }

// An app started behind another one (Home during its boot) is "background" from its start:
// Lifecycle and OnLifecycleChange's first call say so, not "active" first, and the state native
// sends again once the app started is no change.
func TestLifecycleStartsAsTheActivityIs(t *testing.T) {
	bridge := startedBehindBridge{&answeringBridge{events: make(chan string, 8), answer: func(map[string]any) string { return "" }}, "background"}
	bridge.events <- `{"type":"ready"}`
	a, err := startApp(func() Child { return Window(Props{"title": "t"}) }, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	done := make(chan error, 1)
	go func() { done <- a.Run() }()
	t.Cleanup(func() {
		bridge.events <- `{"type":"closed"}`
		select {
		case <-done:
		case <-time.After(5 * time.Second):
			t.Error("Run did not return after closed")
		}
	})
	heard := make(chan string, 4)
	var first string
	onApp(t, a, func() {
		first = a.Lifecycle()
		a.OnLifecycleChange(func(state string) { heard <- state })
	})
	next := func() string {
		t.Helper()
		select {
		case state := <-heard:
			return state
		case <-time.After(5 * time.Second):
			t.Fatal("the listener heard nothing")
			return ""
		}
	}
	if state := next(); first != "background" || state != "background" {
		t.Fatalf("Lifecycle() %q, first call %q, want background", first, state)
	}
	bridge.events <- `{"type":"lifecycle","state":"background"}`
	bridge.events <- `{"type":"lifecycle","state":"active"}`
	if state := next(); state != "active" {
		t.Fatalf("heard %q after the start's state, want active", state)
	}
}

// Screens and Screen ask native with a "screens" request: every monitor and the pointer, and the
// window's monitor by windowScreen.
func TestScreensAndScreenReadNativesAnswer(t *testing.T) {
	answer := func(c map[string]any) string {
		if c["type"] != "screens" {
			return ""
		}
		return `{"type":"screens","requestId":"` + c["requestId"].(string) + `","screens":[{"name":"A","x":0,"y":0,"width":800,"height":600,"workArea":{"x":0,"y":0,"width":800,"height":560},"scale":1,"primary":true},{"name":"B","x":800,"y":0,"width":1024,"height":768,"workArea":{"x":800,"y":0,"width":1024,"height":768},"scale":2,"primary":false}],"cursor":{"x":5,"y":6},"windowScreen":1}`
	}
	a, _ := liveApp(t, func() Child { return Window(Props{"title": "t"}) }, Options{}, answer)
	list, cursor, err := a.Screens()
	if err != nil || len(list) != 2 || list[1].Name != "B" || list[1].Scale != 2 || cursor == nil || *cursor != (Point{X: 5, Y: 6}) {
		t.Fatalf("Screens() = %v, %v, %v", list, cursor, err)
	}
	screen, err := a.Screen()
	if err != nil || screen == nil || screen.Name != "B" {
		t.Fatalf("Screen() = %v, %v", screen, err)
	}
}

// TaskbarState and SetTaskbarState ask native with a taskbarState request, as app.ts does: a
// change carries only the fields given, and native's error comes back in the state.
func TestTaskbarStateAsksNative(t *testing.T) {
	answer := func(c map[string]any) string {
		if c["type"] != "taskbarState" {
			return ""
		}
		id := c["requestId"].(string)
		if _, set := c["autoHide"]; set {
			return `{"type":"taskbarState","requestId":"` + id + `","supported":true,"autoHide":false,"alwaysOnTop":false,"error":"no shell"}`
		}
		return `{"type":"taskbarState","requestId":"` + id + `","supported":true,"autoHide":true,"alwaysOnTop":false}`
	}
	a, bridge := liveApp(t, func() Child { return Window(Props{"title": "t"}) }, Options{}, answer)
	state, err := a.TaskbarState()
	if err != nil || state != (TaskbarState{Supported: true, AutoHide: true}) {
		t.Fatalf("TaskbarState() = %+v, %v", state, err)
	}
	off := false
	state, err = a.SetTaskbarState(TaskbarStateChange{AutoHide: &off})
	if err != nil || state != (TaskbarState{Supported: true, Error: "no shell"}) {
		t.Fatalf("SetTaskbarState() = %+v, %v", state, err)
	}
	sent := sentOfType(bridge, "taskbarState")
	for _, command := range sent {
		delete(command, "requestId")
	}
	if want := []map[string]any{{"type": "taskbarState"}, {"type": "taskbarState", "autoHide": false}}; !reflect.DeepEqual(sent, want) {
		t.Errorf("taskbarState commands %v, want %v", sent, want)
	}
}

// appBarChange events reach OnAppBarChange listeners, and native registers the window for them
// only while one listens.
func TestAppBarChangesReachTheirListeners(t *testing.T) {
	a, bridge := liveApp(t, func() Child { return Window(Props{"title": "t"}) }, Options{}, nil)
	changes := make(chan AppBarChange, 4)
	var stop func()
	onApp(t, a, func() { stop = a.OnAppBarChange(func(c AppBarChange) { changes <- c }) })
	bridge.events <- `{"type":"appBarChange","change":"fullscreenOpen"}`
	bridge.events <- `{"type":"appBarChange","change":"taskbarState"}`
	for _, want := range []string{"fullscreenOpen", "taskbarState"} {
		select {
		case c := <-changes:
			if c != (AppBarChange{Change: want}) {
				t.Errorf("change %+v, want %s", c, want)
			}
		case <-time.After(5 * time.Second):
			t.Fatal("the listener did not hear its event")
		}
	}
	onApp(t, a, stop)
	if got, want := sentOfType(bridge, "appBarEvents"), []map[string]any{
		{"type": "appBarEvents", "enabled": true}, {"type": "appBarEvents", "enabled": false},
	}; !reflect.DeepEqual(got, want) {
		t.Errorf("appBarEvents: %v, want %v", got, want)
	}
}

// TextField's SelectionStart, SelectionEnd and SelectionDirection read the focused field's
// selection; another field has none.
func TestTextFieldSelectionReaders(t *testing.T) {
	answer := func(c map[string]any) string {
		if c["type"] != "selection" {
			return ""
		}
		id := c["requestId"].(string)
		if c["id"] == "field" {
			return `{"type":"selection","requestId":"` + id + `","target":"field","anchor":4,"focus":1,"start":1,"end":4,"direction":"backward"}`
		}
		return `{"type":"selection","requestId":"` + id + `","target":null,"anchor":0,"focus":0}`
	}
	a, _ := liveApp(t, func() Child {
		return Window(Props{"title": "t"}, Input(Props{"id": "field"}), Input(Props{"id": "other"}))
	}, Options{}, answer)
	field := a.TextField("field")
	start, okStart := field.SelectionStart()
	end, okEnd := field.SelectionEnd()
	direction, okDirection := field.SelectionDirection()
	if start != 1 || end != 4 || direction != "backward" || !okStart || !okEnd || !okDirection {
		t.Fatalf("selection %d %d %q (%v %v %v)", start, end, direction, okStart, okEnd, okDirection)
	}
	if _, ok := a.TextField("other").SelectionStart(); ok {
		t.Fatal("a field without focus reported a selection")
	}
}

// Show is a handler as it is: a menu item's OnSelect shows the window.
func TestShowIsAHandler(t *testing.T) {
	a, bridge := liveApp(t, func() Child { return Window(Props{"title": "t"}) }, Options{}, nil)
	onApp(t, a, func() {
		a.MenuBar([]MenuBarItem{{ID: "show", Label: "Show", OnSelect: a.Show}}, MenuBarOptions{Native: true})
	})
	want := decoded(t, `{"type":"window","action":"show"}`)
	bridge.events <- `{"type":"menu","id":"show"}`
	eventually(t, a, "the menu item showed the window", func() bool {
		sent := sentOfType(bridge, "window")
		return len(sent) == 1 && reflect.DeepEqual(sent[0], want)
	})
}

// A native menu bar is the menuBar command app/menu-bar.ts sends; its items' clicks come back as
// menu events that run OnSelect. A drawn one renders an AppMenuBar at the top of the window.
func TestMenuBarNativeCommandAndDrawnBar(t *testing.T) {
	saved := make(chan struct{}, 2)
	checked := true
	a, bridge := liveApp(t, func() Child { return Window(Props{"title": "t"}, Text(nil, "body")) }, Options{}, nil)
	items := []MenuBarItem{{Label: "&File", Items: []MenuBarItem{
		{ID: "save", Label: "&Save", Accelerator: "Ctrl+S", OnSelect: func() { saved <- struct{}{} }},
		{Separator: true},
		{ID: "wrap", Label: "Wrap", Checked: &checked, Disabled: true},
	}}}
	onApp(t, a, func() { a.MenuBar(items, MenuBarOptions{Native: true}) })
	got := sentOfType(bridge, "menuBar")
	want := decoded(t, `{"type":"menuBar","menu":[{"label":"&File","items":[{"id":"save","label":"&Save","accelerator":"Ctrl+S"},{"separator":true},{"id":"wrap","label":"Wrap","disabled":true,"checked":true}]}]}`)
	if len(got) != 1 || !reflect.DeepEqual(got[0], want) {
		t.Fatalf("menuBar commands %v, want %v", got, want)
	}
	bridge.events <- `{"type":"menu","id":"save"}`
	select {
	case <-saved:
	case <-time.After(5 * time.Second):
		t.Fatal("the menu event did not run OnSelect")
	}
	var drawn, removed bool
	onApp(t, a, func() {
		a.MenuBar(items)
		a.Flush()
		drawn = a.committed.Nodes[appMenuBarID] != nil
		a.MenuBar(nil)
		a.Flush()
		removed = a.committed.Nodes[appMenuBarID] == nil
	})
	if got := sentOfType(bridge, "menuBar"); len(got) != 2 || got[1]["menu"] != nil {
		t.Errorf("switching to the drawn bar did not remove the native one: %v", got)
	}
	if !drawn || !removed {
		t.Errorf("drawn bar rendered %v, removed %v", drawn, removed)
	}
}

// ShowToast draws a Toaster over every open app's window; a toast replaces the one with its id,
// dismisses itself after its duration, and DismissToast removes it.
func TestShowToastRendersAndDismisses(t *testing.T) {
	a, _ := liveApp(t, func() Child { return Window(Props{"title": "t"}) }, Options{}, nil)
	first := ShowToast("Saving", ToastOptions{ID: "progress", Persistent: true})
	ShowToast("Saved", ToastOptions{ID: "progress", Tone: "ok", Persistent: true})
	if toasts := ActiveToasts(); len(toasts) != 1 || toasts[0].Title != "Saved" || toasts[0].Variant != "success" {
		t.Fatalf("toasts %+v, want the replaced one", toasts)
	}
	var shown, gone bool
	onApp(t, a, func() {
		a.Flush()
		shown = a.committed.Nodes[ToasterID] != nil
	})
	first.Dismiss()
	onApp(t, a, func() {
		a.Flush()
		gone = a.committed.Nodes[ToasterID] == nil
	})
	if !shown || !gone {
		t.Fatalf("toaster shown %v, gone after dismiss %v", shown, gone)
	}
	changed := make(chan struct{}, 4)
	off := onToastsChange(func() { changed <- struct{}{} })
	defer off()
	short := time.Millisecond
	ShowToast("Brief", ToastOptions{Duration: &short})
	for range 2 {
		select {
		case <-changed:
		case <-time.After(5 * time.Second):
			t.Fatal("the toast did not dismiss itself")
		}
	}
	if toasts := ActiveToasts(); len(toasts) != 0 {
		t.Fatalf("toasts %+v after the duration", toasts)
	}
	if !panics(func() { ShowToast("x", ToastOptions{Tone: "loud"}) }) {
		t.Fatal("an unknown tone did not panic")
	}
}

// Plugins: Setup's commands answer App.Invoke, OnReady runs after ready and OnClosed at close,
// native pluginEvents reach the channel's listeners, and a failed setup names itself on Invoke.
func TestPluginsCommandsLifecycleAndEvents(t *testing.T) {
	var mu sync.Mutex
	var order []string
	var events [][]byte
	var reported []string
	note := func(s string) { mu.Lock(); order = append(order, s); mu.Unlock() }
	plugin := DefinePlugin(Plugin{Name: "math-plugin", Version: "1.2.3", Namespace: "math", Setup: func(ctx *PluginContext) (map[string]PluginCommand, error) {
		if ctx.Namespace != "math" || ctx.APIVersion != PluginAPIVersion || ctx.App == nil {
			return nil, errors.New("bad context")
		}
		ctx.OnReady(func() error { note("ready"); return nil })
		ctx.OnClosed(func() error { note("closed"); return nil })
		ctx.Events("math.tick").On(func(data []byte) { mu.Lock(); events = append(events, data); mu.Unlock() })
		ctx.RegisterCommand("twice", func(args ...any) (any, error) { return args[0].(int) * 2, nil })
		return map[string]PluginCommand{"add": func(args ...any) (any, error) { return args[0].(int) + args[1].(int), nil }}, nil
	}})
	broken := DefinePlugin(Plugin{Name: "broken", Version: "0.1.0", Setup: func(*PluginContext) (map[string]PluginCommand, error) {
		return nil, errors.New("no device")
	}})
	options := Options{Plugins: []*Plugin{plugin, broken}, OnError: func(source string, err error) {
		mu.Lock()
		reported = append(reported, source+": "+err.Error())
		mu.Unlock()
	}}
	bridge := &answeringBridge{events: make(chan string, 8), answer: func(map[string]any) string { return "" }}
	bridge.events <- `{"type":"ready"}`
	a, err := startApp(func() Child { return Window(Props{"title": "t"}) }, options, bridge)
	if err != nil {
		t.Fatal(err)
	}
	done := make(chan error, 1)
	go func() { done <- a.Run() }()
	onApp(t, a, func() {
		if sum, err := a.Invoke("math.add", 2, 3); sum != 5 || err != nil {
			t.Errorf("math.add = %v, %v", sum, err)
		}
		if twice, err := plugin.Client(a, "twice", 4); twice != 8 || err != nil {
			t.Errorf("math.twice = %v, %v", twice, err)
		}
		if _, err := a.Invoke("broken.go"); err == nil || !strings.Contains(err.Error(), "plugin broken failed to set up: no device") {
			t.Errorf("broken.go error %v", err)
		}
		if _, err := a.Invoke("math.nope"); err == nil || !strings.Contains(err.Error(), "unknown plugin command: math.nope (registered: math.add, math.twice)") {
			t.Errorf("math.nope error %v", err)
		}
	})
	bridge.events <- `{"type":"pluginEvent","channel":"math.tick","data":"AQI="}`
	bridge.events <- `{"type":"closed"}`
	select {
	case <-done:
	case <-time.After(5 * time.Second):
		t.Fatal("Run did not return")
	}
	mu.Lock()
	defer mu.Unlock()
	if !reflect.DeepEqual(order, []string{"ready", "closed"}) {
		t.Errorf("lifecycle %v", order)
	}
	if !reflect.DeepEqual(events, [][]byte{{1, 2}}) {
		t.Errorf("events %v", events)
	}
	if !reflect.DeepEqual(reported, []string{"plugin:broken:setup: no device"}) {
		t.Errorf("reported %v", reported)
	}
	if _, err := a.Invoke("math.add", 1, 1); err == nil {
		t.Error("a command answered after the app closed")
	}
}

// An app without plugins rejects Invoke; DefinePlugin and Options.Plugins refuse what
// definePlugin and createApp refuse.
func TestPluginDefinitionAndInstallErrors(t *testing.T) {
	a, _ := liveApp(t, func() Child { return Window(Props{"title": "t"}) }, Options{}, nil)
	if _, err := a.Invoke("x.y"); err == nil || !strings.Contains(err.Error(), "the app has no plugins") {
		t.Errorf("Invoke without plugins: %v", err)
	}
	setup := func(*PluginContext) (map[string]PluginCommand, error) { return nil, nil }
	for name, p := range map[string]Plugin{
		"no name":     {Version: "1.0.0", Setup: setup},
		"bad version": {Name: "p", Version: "1.0", Setup: setup},
		"no setup":    {Name: "p", Version: "1.0.0"},
		"namespace":   {Name: "p", Version: "1.0.0", Namespace: "-x", Setup: setup},
	} {
		if !panics(func() { DefinePlugin(p) }) {
			t.Errorf("DefinePlugin with %s did not panic", name)
		}
	}
	twice := []*Plugin{DefinePlugin(Plugin{Name: "p", Version: "1.0.0", Setup: setup}), DefinePlugin(Plugin{Name: "p", Version: "1.0.0", Namespace: "q", Setup: setup})}
	future := []*Plugin{DefinePlugin(Plugin{Name: "f", Version: "1.0.0", TarvePluginAPI: PluginAPIVersion + 1, Setup: setup})}
	for name, plugins := range map[string][]*Plugin{"installed twice": twice, "needs Tarve plugin API": future} {
		if _, err := startApp(func() Child { return Window(Props{"title": "t"}) }, Options{Plugins: plugins}, &scriptedBridge{}); err == nil || !strings.Contains(err.Error(), name) {
			t.Errorf("Options.Plugins %s: %v", name, err)
		}
	}
}

// The crash log and the fatal dialog's text are fatal.ts's; a packaged app writes the log under
// its config directory, once per process.
func TestFatalReportLogAndDialogText(t *testing.T) {
	now := time.Date(2024, 5, 6, 7, 8, 9, 10_000_000, time.UTC)
	err := errors.Join(errors.New("window failed"))
	report := crashReport(err, AppMetadata{Name: "Notes", Version: "1.0.0", AppID: "dev.notes"}, now)
	for _, line := range []string{"time: 2024-05-06T07:08:09.010Z", "app: Notes 1.0.0 (dev.notes)", "platform: " + nodePlatform() + "-" + nodeArch(), "error:\nwindow failed\n"} {
		if !strings.Contains(report, line) {
			t.Errorf("crash report lacks %q:\n%s", line, report)
		}
	}
	title, message := fatalDialogText(errors.New(" boom "), AppMetadata{}, "/tmp/crash.log")
	if title != "The app stopped because of an error" || message != "boom\n\nDetails were saved to:\n/tmp/crash.log" {
		t.Errorf("dialog %q %q", title, message)
	}
	fatalReported.done = false
	config := t.TempDir()
	t.Setenv("APPDATA", config)
	t.Setenv("XDG_CONFIG_HOME", config)
	t.Setenv("HOME", config)
	t.Setenv("TARVE_APP_METADATA", `{"name":"Notes","appId":"dev.notes","packaged":true}`)
	log := ReportFatalError(errors.New("gpu lost"), false)
	if log == "" || !strings.HasPrefix(log, config) || filepath.Base(filepath.Dir(log)) != "logs" {
		t.Fatalf("log %q, want one under %s", log, config)
	}
	written, readErr := os.ReadFile(log)
	if readErr != nil || !strings.Contains(string(written), "error:\ngpu lost") {
		t.Fatalf("log %q: %v", written, readErr)
	}
	if again := ReportFatalError(errors.New("second"), false); again != "" {
		t.Fatalf("a second report wrote %q", again)
	}
}

// CapturePointer and ReleasePointer send app.ts's capturePointer with the node id, then null.
func TestCaptureAndReleasePointer(t *testing.T) {
	a, bridge := liveApp(t, func() Child { return Window(Props{"title": "t"}, View(Props{"id": "knob"})) }, Options{}, nil)
	onApp(t, a, func() {
		a.CapturePointer("knob")
		a.ReleasePointer()
	})
	onApp(t, a, func() {})
	want := []map[string]any{{"type": "capturePointer", "id": "knob"}, {"type": "capturePointer", "id": nil}}
	if got := sentOfType(bridge, "capturePointer"); !reflect.DeepEqual(got, want) {
		t.Fatalf("capturePointer commands %v, want %v", got, want)
	}
}

// LayoutAsync sends the layout request and returns at once; the channel gets native's boxes.
func TestLayoutAsyncAnswersOnItsChannel(t *testing.T) {
	answer := func(c map[string]any) string {
		if c["type"] != "layout" {
			return ""
		}
		return reply(c, map[string]any{"boxes": map[string]any{"box": map[string]any{"width": 10, "height": 20, "x": 1, "y": 2, "borderWidth": 12, "borderHeight": 22}}})
	}
	a, bridge := liveApp(t, func() Child { return Window(Props{"title": "t"}, View(Props{"id": "box"})) }, Options{}, answer)
	var answers <-chan LayoutAnswer
	onApp(t, a, func() { answers = a.LayoutAsync("box") })
	got := receive(t, answers, "layout answer")
	if got.Err != nil || !reflect.DeepEqual(got.Boxes, map[string]LayoutBox{"box": {Width: 10, Height: 20, X: 1, Y: 2, BorderWidth: 12, BorderHeight: 22}}) {
		t.Fatalf("LayoutAsync answer %+v", got)
	}
	if sent := sentOfType(bridge, "layout"); len(sent) != 1 || !reflect.DeepEqual(withoutRequestID(sent[0]), map[string]any{"type": "layout", "ids": []any{"box"}}) {
		t.Fatalf("layout requests %v", sent)
	}
}

// NativeHandle is "" until ready, then the handle the ready event names.
func TestNativeHandleComesWithReady(t *testing.T) {
	bridge := &answeringBridge{events: make(chan string, 8), answer: func(map[string]any) string { return "" }}
	bridge.events <- `{"type":"ready","handle":"4242"}`
	a, err := startApp(func() Child { return Window(Props{"title": "t"}) }, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	if handle := a.NativeHandle(); handle != "" {
		t.Fatalf("NativeHandle() before ready = %q", handle)
	}
	done := make(chan error, 1)
	go func() { done <- a.Run() }()
	t.Cleanup(func() {
		bridge.events <- `{"type":"closed"}`
		receive(t, done, "Run to return")
	})
	receive(t, a.Ready(), "ready")
	var handle string
	onApp(t, a, func() { handle = a.NativeHandle() })
	if handle != "4242" {
		t.Fatalf("NativeHandle() = %q, want 4242", handle)
	}
}

// AdvanceMotion needs Options.Debug, sends motionAdvance in ms and fails with native's error or
// outside 0 to 60 s.
func TestAdvanceMotionNeedsDebugAndSendsMilliseconds(t *testing.T) {
	plain, _ := liveApp(t, func() Child { return Window(Props{"title": "t"}) }, Options{}, nil)
	if err := plain.AdvanceMotion(time.Second); err == nil || !strings.Contains(err.Error(), "Options.Debug") {
		t.Fatalf("AdvanceMotion without Debug: %v", err)
	}
	asked := make(chan map[string]any, 4)
	answer := func(c map[string]any) string {
		if c["type"] != "motionAdvance" {
			return ""
		}
		asked <- withoutRequestID(c)
		out := map[string]any{"type": "motionAdvanced", "requestId": c["requestId"]}
		if c["milliseconds"] == 50.0 {
			out["error"] = "no motion clock"
		}
		raw, _ := json.Marshal(out)
		return string(raw)
	}
	a, _ := liveApp(t, func() Child { return Window(Props{"title": "t"}) }, Options{Debug: true}, answer)
	if err := a.AdvanceMotion(16500 * time.Microsecond); err != nil {
		t.Fatal(err)
	}
	if got := receive(t, asked, "motionAdvance"); !reflect.DeepEqual(got, map[string]any{"type": "motionAdvance", "milliseconds": 16.5}) {
		t.Fatalf("motionAdvance %v", got)
	}
	if err := a.AdvanceMotion(50 * time.Millisecond); err == nil || err.Error() != "no motion clock" {
		t.Fatalf("AdvanceMotion with a native error: %v", err)
	}
	<-asked
	if err := a.AdvanceMotion(61 * time.Second); err == nil {
		t.Fatal("AdvanceMotion past 60 s succeeded")
	}
	if len(asked) != 0 {
		t.Fatalf("an out-of-range advance asked native: %v", <-asked)
	}
}

// Remount renders the view again from scratch: the instances end (unmount, cleanup) and set up anew.
func TestRemountResetsComponentInstances(t *testing.T) {
	var log []string
	item := logged(&log)
	view := func() Child { return Window(Props{"title": "t"}, E(item, Props{"name": "a"})) }
	a, _ := liveApp(t, view, Options{}, nil)
	var before, after []string
	onApp(t, a, func() { a.Flush() })
	onApp(t, a, func() {
		before, log = slices.Clone(log), nil
		a.Update()
		a.Flush()
	})
	onApp(t, a, func() {
		if len(log) != 0 {
			t.Errorf("an update re-ran the instance: %v", log)
		}
		a.Remount(view)
		a.Flush()
	})
	onApp(t, a, func() { after = slices.Clone(log) })
	if !reflect.DeepEqual(before, []string{"setup a", "mount a"}) {
		t.Fatalf("first render %v", before)
	}
	if !reflect.DeepEqual(after, []string{"unmount a", "cleanup a", "setup a", "mount a"}) {
		t.Fatalf("remount %v", after)
	}
}

// Capture needs Options.Debug, sends capture with the path and fails with native's error.
func TestCaptureNeedsDebugAndSendsThePath(t *testing.T) {
	plain, _ := liveApp(t, func() Child { return Window(Props{"title": "t"}) }, Options{}, nil)
	if err := plain.Capture("shot.png"); err == nil || !strings.Contains(err.Error(), "Options.Debug") {
		t.Fatalf("Capture without Debug: %v", err)
	}
	asked := make(chan map[string]any, 4)
	answer := func(c map[string]any) string {
		if c["type"] != "capture" {
			return ""
		}
		asked <- withoutRequestID(c)
		out := map[string]any{"type": "captured", "requestId": c["requestId"]}
		if c["path"] == "readonly.png" {
			out["error"] = "access denied"
		}
		raw, _ := json.Marshal(out)
		return string(raw)
	}
	a, _ := liveApp(t, func() Child { return Window(Props{"title": "t"}) }, Options{Debug: true}, answer)
	if err := a.Capture("shot.png"); err != nil {
		t.Fatal(err)
	}
	if got := receive(t, asked, "capture"); !reflect.DeepEqual(got, map[string]any{"type": "capture", "path": "shot.png"}) {
		t.Fatalf("capture %v", got)
	}
	if err := a.Capture("readonly.png"); err == nil || err.Error() != "access denied" {
		t.Fatalf("Capture with a native error: %v", err)
	}
}

// A surface's Attach and Detach send surface.ts's commands; Present and the GL side report not
// ready before the surface's ready event gives a frames handle.
func TestSurfaceAttachDetachAndNotReady(t *testing.T) {
	a, bridge := liveApp(t, func() Child { return Window(Props{"title": "t"}, Surface(Props{"id": "player"})) }, Options{}, nil)
	surface := a.Surface("player")
	onApp(t, a, func() {
		surface.Attach(0x1234)
		surface.Detach()
	})
	want := []map[string]any{{"type": "surface", "id": "player", "action": "attach", "swapChain": "4660"}, {"type": "surface", "id": "player", "action": "detach"}}
	if got := sentOfType(bridge, "surface"); !reflect.DeepEqual(got, want) {
		t.Fatalf("surface commands %v, want %v", got, want)
	}
	if shown, err := surface.Present(make([]byte, 16), 2, 2); shown || err != nil {
		t.Errorf("Present before ready = %v, %v", shown, err)
	}
	if target := surface.Target(); target != 0 {
		t.Errorf("Target before ready = %#x", target)
	}
	gl := surface.GL()
	if _, ok := gl.Begin(); ok || gl.End() || gl.MakeCurrent() || gl.ProcAddress() != 0 {
		t.Error("the GL side of a surface that is not ready answered")
	}
}

// The frame a surface's producer asked for reaches onSurface and renders nothing, as a frame
// callback; its other events render, as element events do.
func TestASurfaceFrameEventRendersNothing(t *testing.T) {
	var seen []string
	renders := make(chan []string, 8)
	_, bridge := startAnswering(t, func() Child {
		renders <- append([]string(nil), seen...)
		return Window(Props{"title": "s"}, Surface(Props{"id": "anim", "frames": true, "onSurface": func(e SurfaceEvent) { seen = append(seen, e.Type) }}))
	}, func(map[string]any) map[string]any { return nil })
	next := func() []string {
		select {
		case got := <-renders:
			return got
		case <-time.After(5 * time.Second):
			t.Fatal("the view did not render")
			return nil
		}
	}
	next()
	bridge.events <- `{"type":"surface","id":"anim","event":"frame","width":20,"height":20,"scale":1}`
	bridge.events <- `{"type":"surface","id":"anim","event":"resize","width":30,"height":20,"scale":1}`
	// Events are handled in order: a render for the frame would come first.
	if got := next(); !reflect.DeepEqual(got, []string{"frame", "resize"}) {
		t.Fatalf("the first render after the events saw %v", got)
	}
}

// RuntimeAppMetadata reads TARVE_APP_METADATA (nothing when it is not JSON); AppConfigDirectory is
// window-state.ts's per-OS folder with the characters a file name cannot hold replaced.
func TestRuntimeAppMetadataAndAppConfigDirectory(t *testing.T) {
	t.Setenv("TARVE_APP_METADATA", `{"name":"Notes","appId":"dev.notes","version":"1.2.3","packaged":true}`)
	if got := RuntimeAppMetadata(); got != (AppMetadata{Name: "Notes", AppID: "dev.notes", Version: "1.2.3", Packaged: true}) {
		t.Errorf("RuntimeAppMetadata() = %+v", got)
	}
	t.Setenv("TARVE_APP_METADATA", "{not json")
	if got := RuntimeAppMetadata(); got != (AppMetadata{}) {
		t.Errorf("RuntimeAppMetadata() of bad JSON = %+v", got)
	}
	config := t.TempDir()
	t.Setenv("APPDATA", config)
	t.Setenv("XDG_CONFIG_HOME", config)
	t.Setenv("HOME", config)
	base := config
	if runtime.GOOS == "darwin" {
		base = filepath.Join(config, "Library", "Application Support")
	}
	if got, want := AppConfigDirectory("My:App/1"), filepath.Join(base, "My_App_1"); got != want {
		t.Errorf("AppConfigDirectory() = %q, want %q", got, want)
	}
}

// Capture and AdvanceMotion in a handler hold up the app goroutine only until native answers or
// ends: with no answer, both return once the app closes.
func TestCaptureAndAdvanceMotionInAHandlerReturnWhenTheAppCloses(t *testing.T) {
	asked := make(chan struct{}, 1)
	answer := func(c map[string]any) string {
		if c["type"] == "capture" {
			asked <- struct{}{}
		}
		return ""
	}
	a, bridge := liveApp(t, func() Child { return Window(Props{"title": "t"}) }, Options{Debug: true}, answer)
	errs := make(chan error, 2)
	a.Post(func() {
		errs <- a.Capture("shot.png")
		errs <- a.AdvanceMotion(16 * time.Millisecond)
	})
	receive(t, asked, "capture command")
	bridge.events <- `{"type":"closed"}`
	for _, name := range []string{"Capture", "AdvanceMotion"} {
		if err := receive(t, errs, name+"'s return"); err == nil || !strings.Contains(err.Error(), "closed") {
			t.Errorf("%s after the app closed: %v", name, err)
		}
	}
	receive(t, a.Closed(), "the app's close")
}

// A panicking onTransitionEnd still renders what it changed first: an exit that finished leaves
// the screen, where other handlers' panics restore the committed tree.
func TestAPanickingTransitionEndStillRenders(t *testing.T) {
	leaving := true
	ended := make(chan struct{}, 1)
	a, bridge := liveApp(t, func() Child {
		var kids []Child
		if leaving {
			kids = append(kids, View(Props{"id": "leaving", "onTransitionEnd": func(string) {
				leaving = false
				ended <- struct{}{}
				panic("boom")
			}}))
		}
		return Window(Props{"title": "t"}, kids...)
	}, Options{OnError: func(string, error) {}}, nil)
	bridge.events <- `{"type":"motionComplete","id":"leaving","property":"opacity"}`
	receive(t, ended, "onTransitionEnd")
	var gone bool
	onApp(t, a, func() { gone = a.committed.Nodes["leaving"] == nil })
	if !gone {
		t.Fatal("the node whose onTransitionEnd panicked after removing it is still rendered")
	}
}

// AnimatePresence keeps its child until native reports the end of the exit that shows: not the end
// of an earlier exit, nor of the entrance before it.
func TestAnimatePresenceWaitsForTheExitThatShows(t *testing.T) {
	present := true
	heard := make(chan struct{}, 4)
	a, bridge := liveApp(t, func() Child {
		return Window(Props{"title": "t"}, E(AnimatePresence, Props{"id": "p", "present": present, "exit": S{"opacity": 0}},
			View(Props{"id": "box", "style": S{"opacity": 1}, "onTransitionEnd": func(string) { heard <- struct{}{} }})))
	}, Options{}, nil)
	show := func(shown bool) (key int) {
		onApp(t, a, func() {
			present = shown
			a.Update()
			a.Flush()
			if wait, ok := a.committed.Nodes["box"].F["motionWait"].(S); ok {
				if !reflect.DeepEqual(wait["properties"], []string{"opacity"}) {
					t.Errorf("the exit waits for %v", wait["properties"])
				}
				key = wait["key"].(int)
			}
		})
		return key
	}
	mounted := func() (box bool) {
		onApp(t, a, func() { a.Flush(); box = a.committed.Nodes["box"] != nil })
		return box
	}
	settled := func(key int) string {
		return `{"type":"motionSettled","id":"box","key":` + strconv.Itoa(key) + `}`
	}
	first := show(false)
	show(true)
	second := show(false)
	if first == second {
		t.Fatalf("both exits have the key %d", first)
	}
	bridge.events <- settled(first)
	bridge.events <- `{"type":"motionComplete","id":"box","property":"opacity"}`
	receive(t, heard, "onTransitionEnd")
	if !mounted() {
		t.Fatal("the box left with the end of an earlier exit")
	}
	bridge.events <- settled(second)
	for deadline := time.Now().Add(5 * time.Second); mounted(); {
		if time.Now().After(deadline) {
			t.Fatal("the box stayed after its exit ended")
		}
	}
}

// A component child that hands only onTransitionEnd and style on to its node leaves once its
// properties ended.
func TestAnimatePresenceOfAComponentThatHandsOnlyTransitionEndOn(t *testing.T) {
	present := true
	ended := make(chan string, 4)
	card := func(p Props) Child {
		return View(Props{"id": "box", "style": p["style"], "onTransitionEnd": p["onTransitionEnd"]})
	}
	a, bridge := liveApp(t, func() Child {
		return Window(Props{"title": "t"}, E(AnimatePresence, Props{"id": "p", "present": present, "exit": S{"opacity": 0, "width": 10}},
			E(card, Props{"style": S{"opacity": 1, "width": 40}, "onTransitionEnd": func(property string) { ended <- property }})))
	}, Options{}, nil)
	onApp(t, a, func() { present = false; a.Update(); a.Flush() })
	for _, step := range []struct {
		property string
		there    bool
	}{{"opacity", true}, {"width", false}} {
		bridge.events <- `{"type":"motionComplete","id":"box","property":"` + step.property + `"}`
		if got := receive(t, ended, "onTransitionEnd"); got != step.property {
			t.Fatalf("heard %s, want %s", got, step.property)
		}
		onApp(t, a, func() {
			a.Flush()
			if there := a.committed.Nodes["box"] != nil; there != step.there {
				t.Errorf("after %s ended the box is there: %v", step.property, there)
			}
		})
	}
}

// The drawn menu bar and the toasts reach the Window of a view whose root is a NewComponent, a
// Memo or a func(Props) *VNode, as for a plain component.
func TestMenuBarAndToastsReachEveryKindOfRoot(t *testing.T) {
	window := func() *VNode { return Window(Props{"title": "t"}, Text(nil, "body")) }
	owned := NewComponent(func(Props) Component { return func(Props) Child { return window() } })
	memo := NewMemo(func(Props) Child { return window() }, nil)
	roots := map[string]func() Child{
		"NewComponent":       func() Child { return E(owned, Props{}) },
		"Memo":               func() Child { return E(memo, Props{}) },
		"func(Props) *VNode": func() Child { return E(func(Props) *VNode { return window() }, Props{}) },
	}
	toast := ShowToast("Saved", ToastOptions{Persistent: true})
	t.Cleanup(toast.Dismiss)
	for name, view := range roots {
		a, _ := liveApp(t, view, Options{}, nil)
		var bar, toaster bool
		onApp(t, a, func() {
			a.MenuBar([]MenuBarItem{{Label: "File", Items: []MenuBarItem{{ID: "quit", Label: "Quit"}}}})
			a.Flush()
			bar, toaster = a.committed.Nodes[appMenuBarID] != nil, a.committed.Nodes[ToasterID] != nil
		})
		if !bar || !toaster {
			t.Errorf("%s root: menu bar drawn %v, toaster %v", name, bar, toaster)
		}
	}
}

// ReportError hands an error to OnError as the app's own: source "app", or "listener" when given,
// then the event after a colon.
func TestReportErrorReachesOnError(t *testing.T) {
	reported := make(chan string, 3)
	a, _ := liveApp(t, func() Child { return Window(Props{"title": "t"}) }, Options{OnError: func(source string, err error) {
		reported <- source + ": " + err.Error()
	}}, nil)
	for _, err := range []error{
		a.ReportError(errors.New("disk full"), ReportErrorOptions{Event: "update-ui:saveSettings"}),
		a.ReportError(errors.New("a listener broke"), ReportErrorOptions{Source: "listener", Event: "updates"}),
		a.ReportError(errors.New("plain"), ReportErrorOptions{Source: "app"}),
	} {
		if err != nil {
			t.Fatalf("ReportError returned %v", err)
		}
	}
	got := []string{receive(t, reported, "a report"), receive(t, reported, "a report"), receive(t, reported, "a report")}
	want := []string{"app:update-ui:saveSettings: disk full", "listener:updates: a listener broke", "app: plain"}
	if !slices.Equal(got, want) {
		t.Fatalf("OnError heard %q, want %q", got, want)
	}
}

// ReportError with any other source returns an error and reports nothing: OnError does not hear
// it, and in dev mode the overlay that is up still shows the next real error.
func TestReportErrorRefusesOtherSources(t *testing.T) {
	dev := true
	failure := ""
	var heard sync.Mutex
	var reported []string
	a, _ := liveApp(t, func() Child {
		if failure != "" {
			panic(failure)
		}
		return Window(Props{"title": "t"})
	}, Options{Dev: &dev, OnError: func(source string, err error) {
		heard.Lock()
		defer heard.Unlock()
		reported = append(reported, source+": "+err.Error())
	}}, nil)
	// shown is the error the overlay shows, "" while none is up.
	shown := func() string {
		var message string
		onApp(t, a, func() {})
		onApp(t, a, func() {
			a.Flush()
			for _, node := range a.committed.Nodes {
				if text, _ := node.F["text"].(string); strings.HasPrefix(text, "Error: ") {
					message = strings.TrimPrefix(text, "Error: ")
				}
			}
		})
		return message
	}
	onApp(t, a, func() {
		failure = "a render bug"
		a.Update()
	})
	if got := shown(); got != "a render bug" {
		t.Fatalf("the overlay shows %q, want the render panic", got)
	}
	onApp(t, a, func() {
		for _, source := range []string{"render", "native", "process", "startup", "event-handler"} {
			if err := a.ReportError(errors.New("claims to be "+source), ReportErrorOptions{Source: source}); err == nil {
				t.Errorf("ReportError with source %q returned no error", source)
			}
		}
		if err := a.ReportError(errors.New("a listener broke"), ReportErrorOptions{Source: "listener"}); err != nil {
			t.Errorf("ReportError with source \"listener\" returned %v", err)
		}
	})
	if got := shown(); got != "a listener broke" {
		t.Fatalf("after the refused reports the overlay shows %q, want the listener's error", got)
	}
	heard.Lock()
	defer heard.Unlock()
	for _, report := range reported {
		if strings.Contains(report, "claims to be") {
			t.Fatalf("OnError heard %q", report)
		}
	}
}

// In dev mode an error reported on another goroutine (a listener's, a request's) puts the error
// overlay up through the app goroutine.
func TestDevErrorFromAnotherGoroutineShowsTheOverlay(t *testing.T) {
	dev := true
	a, _ := liveApp(t, func() Child { return Window(Props{"title": "t"}) }, Options{Dev: &dev, OnError: func(string, error) {}}, nil)
	reported := make(chan struct{})
	go func() {
		a.reportError("listener:performance", errors.New("boom"))
		close(reported)
	}()
	receive(t, reported, "the report")
	var shown bool
	onApp(t, a, func() {})
	onApp(t, a, func() {
		a.Flush()
		shown = a.committed.Nodes[devErrorDismissID] != nil
	})
	if !shown {
		t.Fatal("the dev error overlay did not show")
	}
}

// SetToastPosition moves the shown toasts' Toaster to another corner of the window.
func TestSetToastPositionMovesTheToaster(t *testing.T) {
	a, _ := liveApp(t, func() Child { return Window(Props{"title": "t"}) }, Options{}, nil)
	t.Cleanup(func() { SetToastPosition("bottom-right") })
	toast := ShowToast("Moved", ToastOptions{Persistent: true})
	t.Cleanup(toast.Dismiss)
	changed := make(chan struct{}, 4)
	off := onToastsChange(func() { changed <- struct{}{} })
	defer off()
	SetToastPosition("top-left")
	receive(t, changed, "toasts change")
	var style S
	onApp(t, a, func() {
		a.Flush()
		if node := a.committed.Nodes[ToasterID]; node != nil {
			style = node.Style
		}
	})
	if fnum(style["top"]) != 16 || fnum(style["left"]) != 16 || style["bottom"] != nil || style["right"] != nil {
		t.Fatalf("toaster style %v, want top-left", style)
	}
}
