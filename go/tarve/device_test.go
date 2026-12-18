package tarve

import (
	"encoding/base64"
	"encoding/json"
	"reflect"
	"testing"
	"time"
)

// startAnswering starts an app on a bridge that answers each command with answer's event (the
// command's requestId filled in) and returns it with the bridge.
func startAnswering(t *testing.T, view func() Child, answer func(command map[string]any) map[string]any) (*App, *answeringBridge) {
	t.Helper()
	bridge := &answeringBridge{events: make(chan string, 64), answer: func(c map[string]any) string {
		event := answer(c)
		if event == nil {
			return ""
		}
		event["requestId"] = c["requestId"]
		data, _ := json.Marshal(event)
		return string(data)
	}}
	bridge.events <- `{"type":"ready"}`
	a, err := startApp(view, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	go a.Run()
	<-a.ready
	t.Cleanup(func() { bridge.events <- `{"type":"closed"}` })
	return a, bridge
}

func lastSent(b *answeringBridge, kind string) map[string]any {
	b.mu.Lock()
	defer b.mu.Unlock()
	for i := len(b.sent) - 1; i >= 0; i-- {
		var command map[string]any
		if json.Unmarshal([]byte(b.sent[i]), &command) == nil && command["type"] == kind {
			return command
		}
	}
	return nil
}

// Vibrate, HapticFeedback, the orientation lock and the system bars send what TypeScript sends
// and return what native answered; a desktop's answer is Supported false with why.
func TestPhoneServicesSendTheirRequestsAndReturnTheAnswer(t *testing.T) {
	a, bridge := startAnswering(t, func() Child { return Window(Props{"title": "p"}) }, func(c map[string]any) map[string]any {
		switch c["type"] {
		case "vibrate":
			return map[string]any{"type": "vibrate", "supported": false, "error": "vibrate is available on Android only"}
		case "hapticFeedback":
			return map[string]any{"type": "hapticFeedback", "supported": true, "performed": true}
		case "orientation", "systemBars":
			return map[string]any{"type": c["type"], "supported": true}
		}
		return nil
	})
	result, err := a.Vibrate(200, 100, 200)
	if err != nil || result != (DeviceResult{Supported: false, Error: "vibrate is available on Android only"}) {
		t.Fatalf("vibrate %+v %v", result, err)
	}
	if got := lastSent(bridge, "vibrate")["pattern"]; !reflect.DeepEqual(got, []any{200.0, 100.0, 200.0}) {
		t.Fatalf("pattern %v", got)
	}
	if _, err := a.Vibrate(-1); err == nil {
		t.Fatal("a negative pattern is refused")
	}
	haptic, err := a.HapticFeedback("confirm")
	if err != nil || haptic != (HapticFeedbackResult{DeviceResult: DeviceResult{Supported: true}, Performed: true}) || lastSent(bridge, "hapticFeedback")["feedback"] != "confirm" {
		t.Fatalf("haptic %+v %v", haptic, err)
	}
	if _, err := a.HapticFeedback("buzz"); err == nil {
		t.Fatal("an unknown haptic is refused")
	}
	if r, err := a.LockOrientation("landscape"); err != nil || !r.Supported || lastSent(bridge, "orientation")["lock"] != "landscape" {
		t.Fatalf("lock %+v %v", r, err)
	}
	if _, err := a.UnlockOrientation(); err != nil {
		t.Fatal(err)
	}
	if _, has := lastSent(bridge, "orientation")["lock"]; has {
		t.Fatal("unlocking sends no lock")
	}
	if _, err := a.LockOrientation("sideways"); err == nil {
		t.Fatal("an unknown lock is refused")
	}
	hidden, on := false, true
	if r, err := a.SetSystemBars(SystemBarsOptions{StatusBar: &hidden, NavigationBar: &hidden, Behavior: "immersiveSticky", Icons: "light", EdgeToEdge: &on}); err != nil || !r.Supported {
		t.Fatalf("bars %+v %v", r, err)
	}
	sent := lastSent(bridge, "systemBars")
	delete(sent, "requestId")
	if want := map[string]any{"type": "systemBars", "statusBar": false, "navigationBar": false, "behavior": "immersiveSticky", "icons": "light", "edgeToEdge": true}; !reflect.DeepEqual(sent, want) {
		t.Fatalf("sent %v", sent)
	}
	if _, err := a.SetSystemBars(SystemBarsOptions{Icons: "blue"}); err == nil {
		t.Fatal("unknown icons are refused")
	}
}

// PickMedia returns the content URIs picked, and ReadContent their bytes.
func TestPickMediaReturnsContentURIsThatReadContentReads(t *testing.T) {
	uri := "content://media/picker/0/com.android.providers.media.photopicker/media/31"
	a, bridge := startAnswering(t, func() Child { return Window(Props{"title": "p"}) }, func(c map[string]any) map[string]any {
		switch c["type"] {
		case "pickMedia":
			return map[string]any{"type": "pickMedia", "supported": true, "uris": []any{uri}}
		case "readContent":
			return map[string]any{"type": "readContent", "supported": true, "data": base64.StdEncoding.EncodeToString([]byte("JPEG"))}
		}
		return nil
	})
	picked, err := a.PickMedia(PickMediaOptions{Media: "image", Multiple: true, Max: 3})
	if err != nil || !picked.Supported || !reflect.DeepEqual(picked.URIs, []string{uri}) {
		t.Fatalf("picked %+v %v", picked, err)
	}
	sent := lastSent(bridge, "pickMedia")
	if sent["media"] != "image" || sent["multiple"] != true || sent["max"] != 3.0 {
		t.Fatalf("sent %v", sent)
	}
	if _, err := a.PickMedia(PickMediaOptions{MimeType: "application/pdf"}); err == nil {
		t.Fatal("a non-media type is refused")
	}
	read, err := a.ReadContent(uri)
	if err != nil || string(read.Data) != "JPEG" || lastSent(bridge, "readContent")["uri"] != uri {
		t.Fatalf("read %+v %v", read, err)
	}
	if _, err := a.ReadContent("/sdcard/a.jpg"); err == nil {
		t.Fatal("a path is not a content URI")
	}
}

// Links, files and shared content reach their listeners; the launch's own also reach listeners
// added later, once.
func TestOpenAndShareEventsReachTheirListenersAndTheLaunchIsReplayed(t *testing.T) {
	a, bridge := startAnswering(t, func() Child { return Window(Props{"title": "p"}) }, func(map[string]any) map[string]any { return nil })
	type opened struct {
		url     string
		initial bool
	}
	got := make(chan any, 16)
	a.OnOpenUrl(func(url string, e OpenEvent) { got <- opened{url, e.Initial} })
	next := func() any {
		select {
		case v := <-got:
			return v
		case <-time.After(5 * time.Second):
			t.Fatal("no event")
			return nil
		}
	}
	bridge.events <- `{"type":"open","urls":["https://example.com/items/7"],"files":[],"initial":true}`
	if v := next(); v != (opened{"https://example.com/items/7", true}) {
		t.Fatalf("first %v", v)
	}
	type shared struct {
		content SharedContent
		event   ShareReceivedEvent
	}
	stopFirst := a.OnShareReceived(func(_ SharedContent, e ShareReceivedEvent) { got <- e })
	bridge.events <- `{"type":"shareReceived","mimeType":"text/plain","text":"hello","subject":"Hi","files":[],"initial":true}`
	if v := next(); v != (ShareReceivedEvent{Initial: true}) {
		t.Fatalf("share %v", v)
	}
	stopFirst()
	// Added after the launch's link and share came: each once.
	a.OnOpenUrl(func(url string, _ OpenEvent) { got <- "late " + url })
	stop := a.OnShareReceived(func(content SharedContent, e ShareReceivedEvent) { got <- shared{content, e} })
	seen := []any{next(), next()}
	if !reflect.DeepEqual(seen, []any{"late https://example.com/items/7", shared{SharedContent{MimeType: "text/plain", Text: "hello", Subject: "Hi", Files: []string{}}, ShareReceivedEvent{Initial: true}}}) {
		t.Fatalf("replayed %v", seen)
	}
	bridge.events <- `{"type":"shareReceived","mimeType":"image/*","files":["/c/b.jpg"],"initial":false}`
	if v := next(); !reflect.DeepEqual(v, shared{SharedContent{MimeType: "image/*", Files: []string{"/c/b.jpg"}}, ShareReceivedEvent{}}) {
		t.Fatalf("share while running %v", v)
	}
	type openedFiles struct {
		files   []string
		initial bool
	}
	a.OnOpenFiles(func(files []string, e OpenEvent) { got <- openedFiles{files, e.Initial} })
	bridge.events <- `{"type":"open","urls":[],"files":["/data/cache/opened/1/a.note"],"initial":false}`
	if v := next(); !reflect.DeepEqual(v, openedFiles{[]string{"/data/cache/opened/1/a.note"}, false}) {
		t.Fatalf("files %v", v)
	}
	stop()
	bridge.events <- `{"type":"shareReceived","mimeType":"image/*","files":["/c/a.jpg"],"initial":false}`
	bridge.events <- `{"type":"open","urls":["myapp://x"],"files":[],"initial":false}`
	if v, w := next(), next(); v != (opened{"myapp://x", false}) || w != "late myapp://x" {
		t.Fatalf("after stop %v %v", v, w)
	}
}

// A safeArea event reaches Viewport() and renders again a view that read it; an all-zero one
// at launch (what Android sends before anything covers the window) renders nothing again.
func TestSafeAreaEventsReachViewportAndRenderAgain(t *testing.T) {
	defer setSafeArea(map[string]any{})
	renders := make(chan ViewportInfo, 8)
	_, bridge := startAnswering(t, func() Child {
		renders <- Viewport()
		return Window(Props{"title": "s"})
	}, func(map[string]any) map[string]any { return nil })
	next := func() ViewportInfo {
		select {
		case seen := <-renders:
			return seen
		case <-time.After(5 * time.Second):
			t.Fatal("the view did not render")
			return ViewportInfo{}
		}
	}
	if first := next(); first.SafeArea != (EdgeInsets{}) {
		t.Fatalf("first render's safe area %+v", first.SafeArea)
	}
	zero := `{"top":0,"right":0,"bottom":0,"left":0}`
	bridge.events <- `{"type":"safeArea","safeArea":` + zero + `,"systemBars":` + zero + `,"displayCutout":` + zero + `,"keyboard":` + zero + `}`
	bridge.events <- `{"type":"safeArea","safeArea":{"top":30,"right":0,"bottom":320,"left":0},"systemBars":{"top":24,"right":0,"bottom":16,"left":0},"displayCutout":{"top":30,"right":0,"bottom":0,"left":0},"keyboard":{"top":0,"right":0,"bottom":320,"left":0}}`
	// Events are handled in order: a render for the zero event would come first.
	seen := next()
	if seen.SafeArea != (EdgeInsets{Top: 30, Bottom: 320}) || seen.Insets.Keyboard.Bottom != 320 || seen.Insets.SystemBars.Top != 24 {
		t.Fatalf("the render after the events: safe area %+v insets %+v", seen.SafeArea, seen.Insets)
	}
}
