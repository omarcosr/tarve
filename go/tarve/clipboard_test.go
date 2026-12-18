package tarve

import (
	"encoding/base64"
	"encoding/json"
	"reflect"
	"strings"
	"testing"
	"time"
)

// clipboardSentOfType are the commands of one type the app sent, in order.
func clipboardSentOfType(b *answeringBridge, kind string) []map[string]any {
	b.mu.Lock()
	defer b.mu.Unlock()
	var out []map[string]any
	for _, frame := range b.sent {
		var command map[string]any
		if json.Unmarshal([]byte(frame), &command) == nil && command["type"] == kind {
			delete(command, "requestId")
			out = append(out, command)
		}
	}
	return out
}

// Clipboard sends the requests TypeScript's app.clipboard sends and returns what native answered:
// each kind read and written, sensitive writes marked, and native's refusals as errors.
func TestClipboardWritesAndReadsEachKind(t *testing.T) {
	rgba := []byte{1, 2, 3, 4}
	bridge := &answeringBridge{events: make(chan string, 16), answer: func(c map[string]any) string {
		if c["type"] != "clipboard" {
			return ""
		}
		answer := map[string]any{"type": "clipboard", "requestId": c["requestId"], "supported": true}
		if c["action"] == "read" {
			switch c["format"] {
			case "text":
				answer["text"] = "plain"
			case "html":
				answer["html"] = "<b>hi</b>"
			case "image":
				answer["image"] = map[string]any{"width": 1, "height": 1, "rgba": base64.StdEncoding.EncodeToString(rgba)}
			case "files":
				// The clipboard holds no files.
			}
		} else if files, _ := c["files"].([]any); len(files) > 0 && files[0] == "/gone" {
			answer["error"] = "cannot copy /gone: not found"
		} else if c["format"] == "html" && c["sensitive"] == true {
			answer["supported"] = false
			answer["error"] = "sensitive clipboard writes are not supported on macOS"
		}
		frame, _ := json.Marshal(answer)
		return string(frame)
	}}
	bridge.events <- `{"type":"ready"}`
	a, err := startApp(func() Child { return Window(Props{"title": "c"}) }, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	go a.Run()
	<-a.ready
	clipboard := a.Clipboard()

	if err := clipboard.WriteText("pw", ClipboardOptions{Sensitive: true}); err != nil {
		t.Fatal(err)
	}
	if err := clipboard.WriteHTML("<b>hi</b>", "hi"); err != nil {
		t.Fatal(err)
	}
	if err := clipboard.WriteHTML("<i>x</i>", ""); err != nil {
		t.Fatal(err)
	}
	if err := clipboard.WriteImage(ClipboardImage{Width: 1, Height: 1, RGBA: rgba}); err != nil {
		t.Fatal(err)
	}
	if err := clipboard.WriteEncodedImage([]byte{0x89, 'P', 'N', 'G'}); err != nil {
		t.Fatal(err)
	}
	if err := clipboard.WriteFiles([]string{"/a/one.txt", "/a/two"}, ClipboardOptions{Sensitive: true}); err != nil {
		t.Fatal(err)
	}
	want := []map[string]any{
		{"type": "clipboard", "action": "write", "format": "text", "text": "pw", "sensitive": true},
		{"type": "clipboard", "action": "write", "format": "html", "html": "<b>hi</b>", "text": "hi"},
		{"type": "clipboard", "action": "write", "format": "html", "html": "<i>x</i>"},
		{"type": "clipboard", "action": "write", "format": "image", "image": map[string]any{"kind": "rgba", "key": "clipboard",
			"width": 1.0, "height": 1.0, "data": base64.StdEncoding.EncodeToString(rgba)}},
		{"type": "clipboard", "action": "write", "format": "image", "image": map[string]any{"kind": "encoded", "key": "clipboard",
			"data": base64.StdEncoding.EncodeToString([]byte{0x89, 'P', 'N', 'G'})}},
		{"type": "clipboard", "action": "write", "format": "files", "files": []any{"/a/one.txt", "/a/two"}, "sensitive": true},
	}
	if got := clipboardSentOfType(bridge, "clipboard"); !reflect.DeepEqual(got, want) {
		t.Fatalf("sent %v\nwant %v", got, want)
	}

	if text, ok, err := clipboard.ReadText(); err != nil || !ok || text != "plain" {
		t.Fatalf("ReadText %q %v %v", text, ok, err)
	}
	if html, ok, err := clipboard.ReadHTML(); err != nil || !ok || html != "<b>hi</b>" {
		t.Fatalf("ReadHTML %q %v %v", html, ok, err)
	}
	if image, err := clipboard.ReadImage(); err != nil || !reflect.DeepEqual(image, &ClipboardImage{Width: 1, Height: 1, RGBA: rgba}) {
		t.Fatalf("ReadImage %+v %v", image, err)
	}
	if files, err := clipboard.ReadFiles(); err != nil || files != nil {
		t.Fatalf("ReadFiles %v %v", files, err)
	}
	reads := clipboardSentOfType(bridge, "clipboard")[len(want):]
	for i, format := range []string{"text", "html", "image", "files"} {
		if !reflect.DeepEqual(reads[i], map[string]any{"type": "clipboard", "action": "read", "format": format}) {
			t.Fatalf("read %d sent %v", i, reads[i])
		}
	}

	if err := clipboard.WriteFiles([]string{"/gone"}); err == nil || !strings.Contains(err.Error(), "cannot copy /gone") {
		t.Fatalf("a missing file: %v", err)
	}
	if err := clipboard.WriteHTML("<b>pw</b>", "", ClipboardOptions{Sensitive: true}); err == nil ||
		!strings.Contains(err.Error(), "not supported on macOS") {
		t.Fatalf("a refused write: %v", err)
	}
	if err := clipboard.WriteImage(ClipboardImage{Width: 2, Height: 1, RGBA: rgba}); err == nil {
		t.Fatal("pixels that do not fill the image are refused")
	}
	// TypeScript's limits: 16384 pixels a side, 64 MiB of RGBA or encoded bytes; nothing is sent.
	sent := len(clipboardSentOfType(bridge, "clipboard"))
	if err := clipboard.WriteImage(ClipboardImage{Width: 16385, Height: 1, RGBA: make([]byte, 16385*4)}); err == nil ||
		!strings.Contains(err.Error(), "1 to 16384 pixels") {
		t.Fatalf("an image wider than 16384 pixels: %v", err)
	}
	if err := clipboard.WriteImage(ClipboardImage{Width: 4096, Height: 4097}); err == nil ||
		!strings.Contains(err.Error(), "at most 67108864 bytes") {
		t.Fatalf("an image of more than 64 MiB: %v", err)
	}
	if err := clipboard.WriteEncodedImage(make([]byte, 64<<20+1)); err == nil ||
		!strings.Contains(err.Error(), "at most 67108864 bytes") {
		t.Fatalf("an encoded image of more than 64 MiB: %v", err)
	}
	if now := len(clipboardSentOfType(bridge, "clipboard")); now != sent {
		t.Fatalf("refused images were sent: %d requests, %d before", now, sent)
	}
	if err := clipboard.WriteFiles(nil); err == nil {
		t.Fatal("no paths are refused")
	}
}

// OnChange keeps native's clipboardWatch on while a listener is added; every listener hears each
// change, and when watching cannot start each hears why once and the next OnChange asks again.
func TestClipboardOnChangeWatchesWhileAListenerIsAdded(t *testing.T) {
	watches := 0
	bridge := &answeringBridge{events: make(chan string, 16), answer: func(c map[string]any) string {
		if c["type"] != "clipboardWatch" || c["watching"] != true {
			return ""
		}
		watches++
		switch watches {
		case 1:
			return `{"type":"clipboardChange","supported":true}`
		case 2:
			return `{"type":"clipboardChange","supported":false,"error":"no X11 display"}`
		}
		return ""
	}}
	bridge.events <- `{"type":"ready"}`
	a, err := startApp(func() Child { return Window(Props{"title": "c"}) }, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	go a.Run()
	<-a.ready
	heard := make(chan string, 8)
	onApp := func(fn func()) {
		done := make(chan struct{})
		a.Post(func() { fn(); close(done) })
		<-done
	}
	wait := func() string {
		select {
		case name := <-heard:
			return name
		case <-time.After(5 * time.Second):
			t.Fatal("no change arrived")
			return ""
		}
	}
	var stopFirst, stopSecond, stopFailed func()
	onApp(func() {
		stopFirst = a.Clipboard().OnChange(func(c ClipboardChange) { heard <- "first" })
		stopSecond = a.Clipboard().OnChange(func(c ClipboardChange) { heard <- "second" })
	})
	if first, second := wait(), wait(); first != "first" || second != "second" {
		t.Fatalf("heard %s, %s", first, second)
	}
	onApp(func() {
		stopFirst()
		stopSecond()
		stopSecond()
		stopFailed = a.Clipboard().OnChange(func(c ClipboardChange) {
			heard <- c.Error
		})
	})
	if why := wait(); why != "no X11 display" {
		t.Fatalf("heard %q", why)
	}
	onApp(func() {
		stopFailed()
		a.Clipboard().OnChange(func(ClipboardChange) {})
	})
	got := clipboardSentOfType(bridge, "clipboardWatch")
	want := []map[string]any{
		{"type": "clipboardWatch", "watching": true},
		{"type": "clipboardWatch", "watching": false},
		{"type": "clipboardWatch", "watching": true},
		{"type": "clipboardWatch", "watching": true},
	}
	if !reflect.DeepEqual(got, want) {
		t.Fatalf("sent %v\nwant %v", got, want)
	}
}
