package tarve

import (
	"os"
	"path/filepath"
	"reflect"
	"strings"
	"testing"
)

func compiledWindow(p Props) S {
	return compileTree(func() Child { return Window(p, Text(nil, "x")) }, false, "auto", nil, true, &Size{400, 300}, nil).Window
}

func TestWindowLimitsAndFeaturesReachTheWindowOptions(t *testing.T) {
	w := compiledWindow(Props{"width": 640, "height": 360, "maxWidth": 1280, "maxHeight": 720, "aspectRatio": 16.0 / 9,
		"clickThrough": true, "contentProtection": true, "allWorkspaces": true, "zoom": 1.5, "zoomShortcuts": true})
	for key, want := range map[string]any{"maxWidth": 1280.0, "maxHeight": 720.0, "aspectRatio": 16.0 / 9, "zoom": 1.5,
		"clickThrough": true, "contentProtection": true, "allWorkspaces": true, "zoomShortcuts": true} {
		if w[key] != want {
			t.Errorf("%s = %v, want %v", key, w[key], want)
		}
	}
	plain := compiledWindow(Props{"width": 640, "height": 360, "zoom": 1})
	for _, key := range []string{"maxWidth", "maxHeight", "aspectRatio", "zoom", "clickThrough", "contentProtection", "allWorkspaces", "zoomShortcuts"} {
		if _, ok := plain[key]; ok {
			t.Errorf("a plain window carries %s = %v", key, plain[key])
		}
	}
	// A maximum below the default minimum lowers that minimum, as in @tarve/core.
	small := compiledWindow(Props{"width": 300, "height": 200, "maxWidth": 250, "maxHeight": 150})
	if small["minWidth"] != 250.0 || small["minHeight"] != 150.0 {
		t.Fatalf("the default minimum went past the maximum: %v x %v", small["minWidth"], small["minHeight"])
	}
}

func TestWindowLimitsOutOfRangePanic(t *testing.T) {
	for _, p := range []Props{
		{"maxWidth": 0}, {"maxHeight": -1}, {"aspectRatio": 0.001}, {"aspectRatio": 101}, {"zoom": 0.2}, {"zoom": 6},
		{"maxWidth": "wide"}, {"minWidth": 500, "maxWidth": 400},
	} {
		func() {
			defer func() {
				if recover() == nil {
					t.Errorf("%v compiled", p)
				}
			}()
			compiledWindow(p)
		}()
	}
}

// A render that changes the window's props sends the commands taking the open window there, once.
func TestChangedWindowPropsSendTheirCommands(t *testing.T) {
	props := Props{"title": "t"}
	bridge := &lifecycleBridge{events: make(chan string, 16)}
	a, err := startApp(func() Child { return Window(props, Text(nil, "x")) }, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	done := make(chan error)
	go func() { done <- a.Run() }()
	step := func(fn func()) {
		ran := make(chan struct{})
		a.Post(func() { fn(); a.Update(); close(ran) })
		<-ran
		ran = make(chan struct{})
		a.Post(func() { close(ran) })
		<-ran
	}
	step(func() {
		props = Props{"title": "t", "maxWidth": 900, "aspectRatio": 2, "clickThrough": true, "zoom": 2}
	})
	step(func() {})
	step(func() { props = Props{"title": "t", "clickThrough": true, "zoom": 2} })
	if got, want := bridge.commands("windowLimits"), []map[string]any{
		{"type": "windowLimits", "maxWidth": 900.0, "aspectRatio": 2.0}, {"type": "windowLimits"},
	}; !reflect.DeepEqual(got, want) {
		t.Errorf("windowLimits: %v, want %v", got, want)
	}
	if got, want := bridge.commands("windowFeatures"), []map[string]any{
		{"type": "windowFeatures", "clickThrough": true, "contentProtection": false, "allWorkspaces": false, "zoomShortcuts": false},
	}; !reflect.DeepEqual(got, want) {
		t.Errorf("windowFeatures: %v, want %v", got, want)
	}
	if got, want := bridge.commands("windowZoom"), []map[string]any{{"type": "windowZoom", "zoom": 2.0}}; !reflect.DeepEqual(got, want) {
		t.Errorf("windowZoom: %v, want %v", got, want)
	}
	bridge.events <- `{"type":"closed"}`
	if err := <-done; err != nil {
		t.Fatal(err)
	}
}

// windowChange events reach OnWindowChange listeners, and native reports them only while one listens.
func TestWindowChangesAndZoomReachTheirListeners(t *testing.T) {
	bridge := &lifecycleBridge{events: make(chan string, 16)}
	a, err := startApp(func() Child { return Window(Props{"title": "t", "zoom": 1.25}, Text(nil, "x")) }, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	done := make(chan error)
	go func() { done <- a.Run() }()
	onApp := func(fn func()) {
		ran := make(chan struct{})
		a.Post(func() { fn(); close(ran) })
		<-ran
	}
	changes := make(chan WindowChange, 4)
	zooms := make(chan float64, 4)
	var stop func()
	onApp(func() {
		if a.Zoom() != 1.25 {
			t.Errorf("Zoom() before any event = %v, want the Window's 1.25", a.Zoom())
		}
		stop = a.OnWindowChange(func(c WindowChange) { changes <- c })
		a.OnZoomChange(func(z float64) { zooms <- z })
	})
	bridge.events <- `{"type":"windowChange","change":"move","x":-20,"y":40}`
	bridge.events <- `{"type":"windowChange","change":"minimize"}`
	bridge.events <- `{"type":"zoom","zoom":1.5}`
	if c := <-changes; c != (WindowChange{Change: "move", X: -20, Y: 40}) {
		t.Errorf("first change %+v", c)
	}
	if c := <-changes; c != (WindowChange{Change: "minimize"}) {
		t.Errorf("second change %+v", c)
	}
	if z := <-zooms; z != 1.5 {
		t.Errorf("zoom listener got %v", z)
	}
	onApp(func() {
		if a.Zoom() != 1.5 {
			t.Errorf("Zoom() = %v after a zoom event of 1.5", a.Zoom())
		}
		stop()
	})
	if got, want := bridge.commands("windowEvents"), []map[string]any{
		{"type": "windowEvents", "enabled": true}, {"type": "windowEvents", "enabled": false},
	}; !reflect.DeepEqual(got, want) {
		t.Errorf("windowEvents: %v, want %v", got, want)
	}
	bridge.events <- `{"type":"closed"}`
	if err := <-done; err != nil {
		t.Fatal(err)
	}
}

func TestSetIconSendsTheFileAsBytesAndSetZoomChecksItsRange(t *testing.T) {
	path := filepath.Join(t.TempDir(), "icon.png")
	if err := os.WriteFile(path, []byte("\x89PNG\r\n\x1a\nbytes"), 0o600); err != nil {
		t.Fatal(err)
	}
	bridge := &bytesBridge{}
	a, err := startApp(func() Child { return Window(Props{"title": "t"}, Text(nil, "x")) }, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	if err := a.SetIcon(path); err != nil {
		t.Fatal(err)
	}
	if len(bridge.put) != 1 || string(bridge.put[0]) != "\x89PNG\r\n\x1a\nbytes" {
		t.Fatalf("the icon's bytes went to native as %q", bridge.put)
	}
	if last := bridge.sent[len(bridge.sent)-1]; !strings.Contains(last, `"type":"windowIcon"`) || !strings.Contains(last, `"icon":1`) {
		t.Fatalf("windowIcon command: %s", last)
	}
	if err := a.SetIcon(filepath.Join(t.TempDir(), "missing.png")); err == nil {
		t.Fatal("SetIcon of a missing file returned no error")
	}
	empty := filepath.Join(t.TempDir(), "empty.png")
	if err := os.WriteFile(empty, nil, 0o600); err != nil {
		t.Fatal(err)
	}
	sent := len(bridge.sent)
	if err := a.SetIcon(empty); err == nil {
		t.Fatal("SetIcon of an empty file returned no error")
	}
	if len(bridge.put) != 1 || len(bridge.sent) != sent {
		t.Fatalf("an empty icon reached native: %d byte puts, %d new commands", len(bridge.put), len(bridge.sent)-sent)
	}
	defer func() {
		if recover() == nil {
			t.Fatal("SetZoom(10) did not panic")
		}
	}()
	a.SetZoom(10)
}
