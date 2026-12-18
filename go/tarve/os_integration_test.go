package tarve

import (
	"encoding/json"
	"os"
	"path/filepath"
	"reflect"
	"runtime"
	"strings"
	"testing"
)

// sentCommands decodes the frames a recordingBridge got, keeping those of the given types.
func sentCommands(t *testing.T, frames []string, types ...string) []map[string]any {
	t.Helper()
	var out []map[string]any
	for _, frame := range frames {
		var command map[string]any
		if json.Unmarshal([]byte(frame), &command) != nil {
			continue
		}
		for _, kind := range types {
			if command["type"] == kind {
				out = append(out, command)
			}
		}
	}
	return out
}

func TestTaskbarMethodsSendTheirCommandsAndReportSupport(t *testing.T) {
	bridge := &recordingBridge{scriptedBridge: scriptedBridge{events: []string{`{"type":"ready"}`, `{"type":"closed"}`}}}
	a, err := startApp(func() Child { return Window(Props{"title": "t"}) }, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	want := runtime.GOOS == "windows" || runtime.GOOS == "linux"
	results := []bool{}
	check := func(ok bool, err error) {
		t.Helper()
		if err != nil {
			t.Fatal(err)
		}
		results = append(results, ok)
	}
	check(a.SetTaskbarProgress(0.25, ""))
	check(a.SetTaskbarProgress(1.5, ProgressPaused))
	results = append(results, a.ClearTaskbarProgress())
	check(a.SetBadge(3, "3 unread"))
	check(a.SetBadge(0, ""))
	check(a.RequestAttention(AttentionCritical))
	check(a.RequestAttention(AttentionNone))
	for _, ok := range results {
		if ok != want {
			t.Fatalf("supported = %v on %s, want %v", ok, runtime.GOOS, want)
		}
	}
	if _, err := a.SetTaskbarProgress(0.5, "busy"); err == nil {
		t.Fatal("an unknown progress state is accepted")
	}
	if _, err := a.SetBadge(-1, ""); err == nil {
		t.Fatal("a negative badge is accepted")
	}
	if _, err := a.RequestAttention("loud"); err == nil {
		t.Fatal("an unknown attention kind is accepted")
	}
	if err := a.Run(); err != nil {
		t.Fatal(err)
	}
	got := sentCommands(t, bridge.sent, "taskbarProgress", "taskbarBadge", "requestAttention")
	expected := []map[string]any{
		{"type": "taskbarProgress", "state": "normal", "value": 0.25},
		{"type": "taskbarProgress", "state": "paused", "value": 1.0},
		{"type": "taskbarProgress", "state": "none"},
		{"type": "taskbarBadge", "count": 3.0, "description": "3 unread"},
		{"type": "taskbarBadge"},
		{"type": "requestAttention", "kind": "critical"},
		{"type": "requestAttention"},
	}
	if !reflect.DeepEqual(got, expected) {
		t.Fatalf("sent %v, want %v", got, expected)
	}
}

func TestMessageBoxSendsItsOptionsAndReturnsTheAnswer(t *testing.T) {
	// Native answers each messageBox with its button 1 and the checkbox checked.
	bridge := &answeringBridge{events: make(chan string, 8), answer: func(c map[string]any) string {
		if c["type"] != "messageBox" {
			return ""
		}
		answer, _ := json.Marshal(map[string]any{"type": "messageBox", "requestId": c["requestId"], "supported": true, "button": 1, "checked": true})
		return string(answer)
	}}
	bridge.events <- `{"type":"ready"}`
	a, err := startApp(func() Child { return Window(Props{"title": "t"}) }, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	cancel := 2
	options := MessageBoxOptions{Title: "Save", Message: "Save changes?", Buttons: []string{"Save", "Don't save", "Cancel"},
		CancelID: &cancel, Kind: "question", Checkbox: &MessageBoxCheckbox{Label: "Always"}}
	type outcome struct {
		result MessageBoxResult
		err    error
	}
	done := make(chan outcome, 1)
	go func() {
		result, err := a.MessageBox(options)
		done <- outcome{result, err}
		bridge.events <- `{"type":"closed"}`
	}()
	if err := a.Run(); err != nil {
		t.Fatal(err)
	}
	got := <-done
	if got.err != nil || got.result != (MessageBoxResult{Button: 1, Checked: true, Supported: true}) {
		t.Fatalf("MessageBox returned %+v, %v", got.result, got.err)
	}
	bridge.mu.Lock()
	sent := sentCommands(t, bridge.sent, "messageBox")
	bridge.mu.Unlock()
	if len(sent) != 1 {
		t.Fatalf("sent %v", sent)
	}
	delete(sent[0], "requestId")
	expected := map[string]any{"type": "messageBox", "title": "Save", "message": "Save changes?", "buttons": []any{"Save", "Don't save", "Cancel"},
		"defaultId": 0.0, "cancelId": 2.0, "kind": "question", "checkbox": map[string]any{"label": "Always", "checked": false}}
	if !reflect.DeepEqual(sent[0], expected) {
		t.Fatalf("sent %v, want %v", sent[0], expected)
	}
	for _, invalid := range []MessageBoxOptions{{}, {Message: "x", Buttons: []string{""}}, {Message: "x", DefaultID: 1}, {Message: "x", Kind: "fancy"}} {
		if _, err := invalid.wire(); err == nil {
			t.Fatalf("%+v is accepted", invalid)
		}
	}
}

func TestNotificationOptionsAndClicksFromAnEarlierRun(t *testing.T) {
	bridge := &recordingBridge{scriptedBridge: scriptedBridge{events: []string{
		`{"type":"ready"}`,
		`{"type":"notificationClick","id":"m0","args":"room=3"}`,
		`{"type":"notificationClick","id":"m1","args":"room=7"}`,
		`{"type":"closed"}`,
	}}}
	a, err := startApp(func() Child { return Window(Props{"title": "t"}) }, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	image, _ := filepath.Abs("a.png")
	clicked := 0
	if result := a.NotifyWith(NotifyOptions{Title: "Chat", Body: "Hi", ID: "m1", Image: image, Silent: true, Tag: "chat", Group: "inbox", Args: "room=7", OnClick: func() { clicked++ }}); !result.Supported {
		t.Fatal("a notification with options is not supported")
	}
	if message := panicMessage(func() { a.NotifyWith(NotifyOptions{Title: "x", Image: "relative.png"}) }); message != "tarve: notify image must be an absolute path" {
		t.Fatalf("a relative image: %q", message)
	}
	// Tags count UTF-16 units, as native does: 32 astral characters fit, 33 do not.
	if message := panicMessage(func() { a.NotifyWith(NotifyOptions{Title: "x", Tag: strings.Repeat("😀", 33)}) }); message != "tarve: notify tag must be 1-64 characters" {
		t.Fatalf("a 66-unit tag: %q", message)
	}
	if message := panicMessage(func() { a.NotifyWith(NotifyOptions{Title: "x", Group: strings.Repeat("g", 65)}) }); message != "tarve: notify group must be 1-64 characters" {
		t.Fatalf("a 65-unit group: %q", message)
	}
	if result := a.NotifyWith(NotifyOptions{Title: "x", ID: "m2", Tag: strings.Repeat("😀", 32)}); !result.Supported {
		t.Fatal("a 64-unit tag is refused")
	}
	var clicks []NotificationClick
	a.OnNotificationClick(func(click NotificationClick) { clicks = append(clicks, click) })
	if err := a.Run(); err != nil {
		t.Fatal(err)
	}
	if clicked != 1 || !reflect.DeepEqual(clicks, []NotificationClick{{ID: "m0", Args: "room=3"}, {ID: "m1", Args: "room=7"}}) {
		t.Fatalf("onClick ran %d times, listeners got %+v", clicked, clicks)
	}
	sent := sentCommands(t, bridge.sent, "notify")
	expected := map[string]any{"type": "notify", "title": "Chat", "body": "Hi", "id": "m1", "image": image, "silent": true, "tag": "chat", "group": "inbox", "args": "room=7"}
	if runtime.GOOS == "windows" {
		exe, _ := os.Executable()
		expected["launch"] = []any{exe}
	}
	if len(sent) != 2 || !reflect.DeepEqual(sent[0], expected) {
		t.Fatalf("sent %v, want %v", sent, expected)
	}
}
