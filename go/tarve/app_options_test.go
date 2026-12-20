package tarve

import (
	"bytes"
	"encoding/json"
	"os"
	"path/filepath"
	"reflect"
	"strings"
	"testing"
	"time"
)

// documentBridge plays native from fixed events and records the document the window opens with
// and the bytes put into native.
type documentBridge struct {
	scriptedBridge
	document map[string]any
	put      [][]byte
	released []uint32
}

func (b *documentBridge) start(doc, _ []byte) error { return json.Unmarshal(doc, &b.document) }
func (b *documentBridge) putBytes(data []byte) (uint32, error) {
	b.put = append(b.put, bytes.Clone(data))
	return uint32(40 + len(b.put)), nil
}
func (b *documentBridge) releaseBytes(handle uint32) { b.released = append(b.released, handle) }

// runOnBridge opens view with options on bridge and runs it until native closes it.
func runOnBridge(t *testing.T, view func() Child, options Options, bridge *documentBridge, before func(*App)) {
	t.Helper()
	bridge.events = append([]string{`{"type":"ready"}`}, append(bridge.events, `{"type":"closed"}`)...)
	a, err := startApp(view, options, bridge)
	if err != nil {
		t.Fatal(err)
	}
	if before != nil {
		before(a)
	}
	if err := a.Run(); err != nil {
		t.Fatal(err)
	}
}

func plainWindow() Child { return Window(Props{"title": "t"}) }

// KeyboardEvents, PointerEvents and MemoryTrimDelay go into the document as createApp puts
// keyboardEvents, pointerEvents and memoryTrimDelay (ms; -1 never trims).
func TestKeyboardPointerAndMemoryTrimOptionsReachTheDocument(t *testing.T) {
	trim, never := 2500*time.Millisecond, -time.Second
	for _, c := range []struct {
		options Options
		want    map[string]any
	}{
		{Options{}, map[string]any{}},
		{Options{KeyboardEvents: true, PointerEvents: true, MemoryTrimDelay: &trim}, map[string]any{"keyboardEvents": true, "pointerEvents": true, "memoryTrimDelay": 2500.0}},
		{Options{MemoryTrimDelay: &never}, map[string]any{"memoryTrimDelay": -1.0}},
	} {
		bridge := &documentBridge{}
		runOnBridge(t, plainWindow, c.options, bridge, nil)
		for _, key := range []string{"keyboardEvents", "pointerEvents", "memoryTrimDelay"} {
			if got, want := bridge.document[key], c.want[key]; got != want {
				t.Errorf("%+v: document %s = %v, want %v", c.options, key, got, want)
			}
		}
	}
}

// UserAgent goes into the document as createApp's userAgent; without it, the app's name (else its
// app id) as an HTTP product token. One with a line break is refused.
func TestUserAgentReachesTheDocument(t *testing.T) {
	for _, c := range []struct {
		options Options
		want    any
	}{
		{Options{UserAgent: "MyMap/1.2 (+https://mymap.example/contact)"}, "MyMap/1.2 (+https://mymap.example/contact)"},
		{Options{AppIdentity: &AppIdentity{ID: "Acme.Notes", Name: "Acme Notes"}}, "Acme-Notes"},
		{Options{}, nil},
	} {
		bridge := &documentBridge{}
		runOnBridge(t, plainWindow, c.options, bridge, nil)
		if got := bridge.document["userAgent"]; got != c.want {
			t.Errorf("%+v: document userAgent = %v, want %v", c.options, got, c.want)
		}
	}
	t.Setenv("TARVE_APP_METADATA", `{"appId":"dev.notes","version":"1.2.3"}`)
	bridge := &documentBridge{}
	runOnBridge(t, plainWindow, Options{}, bridge, nil)
	if got := bridge.document["userAgent"]; got != "dev.notes/1.2.3" {
		t.Errorf("metadata with an app id and no name: document userAgent = %v, want dev.notes/1.2.3", got)
	}
	if got := userAgentProduct("Café ☕", "2.0 beta"); got != "Caf/2.0-beta" {
		t.Errorf("userAgentProduct = %q, want Caf/2.0-beta", got)
	}
	if _, err := startApp(plainWindow, Options{UserAgent: "a\r\nX-Injected: 1"}, &documentBridge{}); err == nil {
		t.Fatal("a UserAgent with a line break was taken")
	}
}

// keyboard and pointer events go to OnEvent listeners, which see the key and button.
func TestKeyboardAndPointerEventsReachOnEvent(t *testing.T) {
	var heard []map[string]any
	bridge := &documentBridge{scriptedBridge: scriptedBridge{events: []string{
		`{"type":"keyboard","key":"a","state":"down"}`, `{"type":"pointer","button":2,"state":"up"}`,
	}}}
	runOnBridge(t, plainWindow, Options{KeyboardEvents: true, PointerEvents: true}, bridge, func(a *App) {
		a.OnEvent(func(ev map[string]any) {
			if ev["type"] == "keyboard" || ev["type"] == "pointer" {
				heard = append(heard, ev)
			}
		})
	})
	want := []map[string]any{{"type": "keyboard", "key": "a", "state": "down"}, {"type": "pointer", "button": 2.0, "state": "up"}}
	if !reflect.DeepEqual(heard, want) {
		t.Fatalf("OnEvent heard %v, want %v", heard, want)
	}
}

// FontFaces go into native as byte handles the document's fonts name, released once the window
// opened; a missing file fails startApp with its path before a window opens.
func TestFontFacesGoIntoNativeAsBytes(t *testing.T) {
	dir := t.TempDir()
	regular, bold := filepath.Join(dir, "Brand.ttf"), filepath.Join(dir, "Brand-Bold.otf")
	os.WriteFile(regular, []byte("regular font"), 0o644)
	os.WriteFile(bold, []byte("bold font"), 0o644)
	bridge := &documentBridge{}
	runOnBridge(t, plainWindow, Options{FontFaces: []string{regular, bold}}, bridge, nil)
	if !reflect.DeepEqual(bridge.document["fonts"], []any{41.0, 42.0}) {
		t.Errorf("document fonts %v, want the handles [41 42]", bridge.document["fonts"])
	}
	if len(bridge.put) != 2 || string(bridge.put[0]) != "regular font" || string(bridge.put[1]) != "bold font" {
		t.Errorf("bytes put into native %q, want the two files in order", bridge.put)
	}
	if !reflect.DeepEqual(bridge.released, []uint32{41, 42}) {
		t.Errorf("released handles %v, want [41 42]", bridge.released)
	}
	missing := filepath.Join(dir, "Missing.ttf")
	failed := &documentBridge{}
	if _, err := startApp(plainWindow, Options{FontFaces: []string{missing}}, failed); err == nil || !strings.Contains(err.Error(), missing) {
		t.Fatalf("a missing font face: error %v, want one naming %s", err, missing)
	}
	if failed.document != nil {
		t.Fatalf("a window opened without its font face: %v", failed.document)
	}
}

// RememberWindow opens the window with the state saved under its key (size kept within the
// minimum, position, maximized) and asks native to report it; the state native reports is saved
// when the window closes.
func TestRememberWindowRestoresAndSavesTheWindowState(t *testing.T) {
	store := windowStateStore()
	store.mu.Lock()
	previousPath, previousStates := store.path, store.states
	store.path, store.states = filepath.Join(t.TempDir(), "window-state.json"), nil
	store.mu.Unlock()
	t.Cleanup(func() {
		store.mu.Lock()
		store.path, store.states = previousPath, previousStates
		store.mu.Unlock()
	})
	saved := `{"main":{"x":10,"y":20,"width":200,"height":900,"maximized":true},"other":{"x":1,"y":2,"width":300,"height":300,"maximized":false}}`
	if err := os.WriteFile(store.path, []byte(saved), 0o644); err != nil {
		t.Fatal(err)
	}
	bridge := &documentBridge{scriptedBridge: scriptedBridge{events: []string{
		`{"type":"windowState","x":30,"y":40,"width":640,"height":480,"maximized":false}`,
	}}}
	view := func() Child {
		return Window(Props{"title": "t", "width": 800, "height": 600, "minWidth": 400, "minHeight": 300})
	}
	runOnBridge(t, view, Options{RememberWindow: "main"}, bridge, nil)
	window, _ := bridge.document["window"].(map[string]any)
	for key, want := range map[string]any{"width": 400.0, "height": 900.0, "position": map[string]any{"x": 10.0, "y": 20.0}, "maximized": true, "reportWindowState": true} {
		if !reflect.DeepEqual(window[key], want) {
			t.Errorf("opened with window %s = %v, want %v", key, window[key], want)
		}
	}
	data, err := os.ReadFile(store.path)
	if err != nil {
		t.Fatal(err)
	}
	var states map[string]map[string]any
	if err := json.Unmarshal(data, &states); err != nil {
		t.Fatal(err)
	}
	if want := map[string]any{"x": 30.0, "y": 40.0, "width": 640.0, "height": 480.0, "maximized": false}; !reflect.DeepEqual(states["main"], want) {
		t.Errorf("saved main %v, want %v", states["main"], want)
	}
	if states["other"]["width"] != 300.0 {
		t.Errorf("another window's state was not kept: %v", states["other"])
	}
}
