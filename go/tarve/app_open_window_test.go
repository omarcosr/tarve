package tarve

import (
	"encoding/json"
	"reflect"
	"strings"
	"testing"
	"time"
)

// OpenWindow sends app.ts's openWindow with the window's document; its commands go as toWindow,
// its events come back by window id, its Run refuses, and the first window's close closes it.
func TestOpenWindowRoutesCommandsAndEvents(t *testing.T) {
	clicked := make(chan string, 2)
	a, bridge := liveApp(t, func() Child { return Window(Props{"title": "main"}) }, Options{}, nil)
	var child *App
	var err, again error
	onApp(t, a, func() {
		child, err = a.OpenWindow(func() Child {
			return Window(Props{"title": "Settings", "width": 300}, Pressable(Props{"id": "ok", "onClick": func() { clicked <- "ok" }}, Text(nil, "OK")))
		}, OpenWindowOptions{ID: "settings"})
		_, again = a.OpenWindow(func() Child { return Window(Props{"title": "x"}) }, OpenWindowOptions{ID: "settings"})
	})
	if err != nil {
		t.Fatal(err)
	}
	if again == nil || !strings.Contains(again.Error(), "window 'settings' is already open") {
		t.Fatalf("a second window with the same id: %v", again)
	}
	open := sentOfType(bridge, "openWindow")
	if len(open) != 1 || open[0]["window"] != "settings" {
		t.Fatalf("openWindow commands %v", open)
	}
	if window, _ := open[0]["document"].(map[string]any)["window"].(map[string]any); window["title"] != "Settings" || window["width"] != 300.0 {
		t.Fatalf("openWindow document window %v", window)
	}
	onApp(t, a, func() { child.Close() })
	closing := sentOfType(bridge, "toWindow")
	if len(closing) == 0 || !reflect.DeepEqual(closing[len(closing)-1], map[string]any{"type": "toWindow", "window": "settings", "command": map[string]any{"type": "close"}}) {
		t.Fatalf("toWindow commands %v", closing)
	}
	bridge.events <- `{"type":"click","id":"ok","window":"settings"}`
	select {
	case got := <-clicked:
		if got != "ok" {
			t.Fatal(got)
		}
	case <-time.After(5 * time.Second):
		t.Fatal("the child window's click did not reach its handler")
	}
	if err := child.Run(); err == nil {
		t.Fatal("a child window's Run did not refuse")
	}
	bridge.events <- `{"type":"closed"}`
	select {
	case <-child.Closed():
	case <-time.After(5 * time.Second):
		t.Fatal("closing the first window did not close the child")
	}
}

// A window opened from a dev-mode app is not in dev mode unless its own options say so (app.ts
// openWindow): a handler's panic shows the error overlay in the second window only.
func TestOpenWindowTakesDevFromItsOwnOptions(t *testing.T) {
	t.Setenv("TARVE_DEV", "")
	dev := true
	a, bridge := liveApp(t, func() Child { return Window(Props{"title": "main"}) }, Options{Dev: &dev, OnError: func(string, error) {}}, nil)
	clicked := make(chan struct{}, 2)
	view := func() Child {
		return Window(Props{"title": "w"}, Pressable(Props{"id": "boom", "onClick": func() { clicked <- struct{}{}; panic("boom") }}, Text(nil, "x")))
	}
	var plain, devWindow *App
	onApp(t, a, func() {
		var err error
		if plain, err = a.OpenWindow(view, OpenWindowOptions{ID: "plain"}); err != nil {
			t.Error(err)
		}
		if devWindow, err = a.OpenWindow(view, OpenWindowOptions{ID: "dev", Dev: &dev}); err != nil {
			t.Error(err)
		}
	})
	if plain == nil || devWindow == nil {
		t.FailNow()
	}
	for _, id := range []string{"plain", "dev"} {
		bridge.events <- `{"type":"click","id":"boom","window":"` + id + `"}`
		receive(t, clicked, id+" click")
	}
	var plainOverlay, devOverlay bool
	onApp(t, a, func() {})
	onApp(t, a, func() {
		plainOverlay = plain.committed.Nodes[devErrorDismissID] != nil
		devOverlay = devWindow.committed.Nodes[devErrorDismissID] != nil
	})
	if plainOverlay || !devOverlay {
		t.Fatalf("error overlay in the plain window %v, in the dev window %v; want only the dev one", plainOverlay, devOverlay)
	}
}

// RequestAnimationFrame turns native's frame events on while callbacks wait (frameCallbacks, as
// app.ts sends it) and runs each callback once; CancelAnimationFrame drops one.
func TestAnimationFrameCallbacks(t *testing.T) {
	ran := make(chan string, 4)
	a, bridge := liveApp(t, func() Child { return Window(Props{"title": "t"}) }, Options{}, nil)
	onApp(t, a, func() {
		a.RequestAnimationFrame(func(time.Duration) { ran <- "kept" })
		a.CancelAnimationFrame(a.RequestAnimationFrame(func(time.Duration) { ran <- "cancelled" }))
	})
	bridge.events <- `{"type":"frame","frames":1}`
	bridge.events <- `{"type":"frame","frames":1}`
	select {
	case got := <-ran:
		if got != "kept" {
			t.Fatalf("ran %s", got)
		}
	case <-time.After(5 * time.Second):
		t.Fatal("the frame callback did not run")
	}
	onApp(t, a, func() {})
	select {
	case got := <-ran:
		t.Fatalf("a second callback ran: %s", got)
	default:
	}
	toggles := sentOfType(bridge, "frameCallbacks")
	want := []map[string]any{{"type": "frameCallbacks", "enabled": true}, {"type": "frameCallbacks", "enabled": false}}
	if !reflect.DeepEqual(toggles, want) {
		t.Fatalf("frameCallbacks %v, want %v", toggles, want)
	}
}

// A frame event with a time (a stepped clock's) gives the callbacks that time, not the process's.
func TestAnimationFrameCallbacksTakeTheFrameTime(t *testing.T) {
	times := make(chan time.Duration, 1)
	a, bridge := liveApp(t, func() Child { return Window(Props{"title": "t"}) }, Options{}, nil)
	onApp(t, a, func() { a.RequestAnimationFrame(func(at time.Duration) { times <- at }) })
	bridge.events <- `{"type":"frame","frames":1,"time":1250.5}`
	select {
	case got := <-times:
		if want := 1250500 * time.Microsecond; got != want {
			t.Fatalf("frame time %v, want %v", got, want)
		}
	case <-time.After(5 * time.Second):
		t.Fatal("the frame callback did not run")
	}
}

// An Escape no overlay or focused control takes runs the OnBack listeners marked Escape, highest
// priority first, until one returns true; a removed one stops.
func TestOnBackEscapeListenersRunByPriority(t *testing.T) {
	order := make(chan string, 8)
	a, bridge := liveApp(t, func() Child { return Window(Props{"title": "t"}) }, Options{}, nil)
	onApp(t, a, func() {
		a.OnBack(func() bool { order <- "low"; return true }, BackOptions{Escape: true})
		a.OnBack(func() bool { order <- "high"; return false }, BackOptions{Priority: 2, Escape: true})
		a.OnBack(func() bool { order <- "back only"; return true }, BackOptions{Priority: 5})
		remove := a.OnBack(func() bool { order <- "removed"; return true }, BackOptions{Priority: 9, Escape: true})
		remove()
	})
	bridge.events <- `{"type":"escape"}`
	var got []string
	for range 2 {
		select {
		case name := <-order:
			got = append(got, name)
		case <-time.After(5 * time.Second):
			t.Fatalf("back listeners ran %v", got)
		}
	}
	if !reflect.DeepEqual(got, []string{"high", "low"}) {
		t.Fatalf("back listeners ran %v, want high then low", got)
	}
}

// Stats is the stats request app.ts sends, with the host's own phase timings alongside.
func TestStatsRequestsNativeStats(t *testing.T) {
	var asked map[string]any
	answer := func(c map[string]any) string {
		if c["type"] != "stats" {
			return ""
		}
		asked = withoutRequestID(c)
		raw, _ := json.Marshal(map[string]any{"type": "stats", "requestId": c["requestId"], "frames": 3})
		return string(raw)
	}
	a, _ := liveApp(t, func() Child { return Window(Props{"title": "t"}) }, Options{}, answer)
	if _, err := a.Stats(true); err != nil {
		t.Fatal(err)
	}
	if !reflect.DeepEqual(asked, map[string]any{"type": "stats", "reset": true}) {
		t.Fatalf("stats request %v", asked)
	}
}
