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

func TestJumpListSendsTheAppCommandLineAndReturnsTheRemovedItems(t *testing.T) {
	// Native answers each jumpList with the user having removed the Alpha project and turned off
	// recently opened items.
	bridge := &answeringBridge{events: make(chan string, 8), answer: func(c map[string]any) string {
		if c["type"] != "jumpList" {
			return ""
		}
		answer, _ := json.Marshal(map[string]any{"type": "jumpList", "requestId": c["requestId"], "supported": true, "categoriesHidden": true,
			"removed": []any{map[string]any{"title": "Alpha", "args": []any{"--project", "alpha"}}}})
		return string(answer)
	}}
	bridge.events <- `{"type":"ready"}`
	a, err := startApp(func() Child { return Window(Props{"title": "t"}) }, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	alpha := JumpListTask{Title: "Alpha", Args: []string{"--project", "alpha"}, Description: "Open Alpha"}
	list := &JumpList{
		Tasks:      []JumpListTask{{Title: "New window", Args: []string{"--new"}}, {Separator: true}, {Title: "Settings", Icon: `C:\icons.dll`, IconIndex: 3}},
		Categories: []JumpListCategory{{Title: "Projects", Items: []JumpListTask{alpha}}},
		Recent:     true,
	}
	type outcome struct {
		result JumpListResult
		err    error
	}
	done := make(chan outcome, 1)
	go func() {
		result, err := a.SetJumpList(list)
		done <- outcome{result, err}
		bridge.events <- `{"type":"closed"}`
	}()
	if err := a.Run(); err != nil {
		t.Fatal(err)
	}
	got := <-done
	if got.err != nil || !reflect.DeepEqual(got.result, JumpListResult{Supported: true, Removed: []JumpListTask{alpha}, CategoriesHidden: true}) {
		t.Fatalf("SetJumpList returned %+v, %v", got.result, got.err)
	}
	bridge.mu.Lock()
	sent := sentCommands(t, bridge.sent, "jumpList")
	bridge.mu.Unlock()
	if len(sent) != 1 {
		t.Fatalf("sent %v", sent)
	}
	delete(sent[0], "requestId")
	exe, _ := os.Executable()
	expected := map[string]any{"type": "jumpList", "launch": []any{exe},
		"tasks": []any{
			map[string]any{"title": "New window", "args": []any{"--new"}},
			map[string]any{"separator": true},
			map[string]any{"title": "Settings", "args": []any{}, "icon": `C:\icons.dll`, "iconIndex": 3.0},
		},
		"categories": []any{map[string]any{"title": "Projects", "items": []any{
			map[string]any{"title": "Alpha", "args": []any{"--project", "alpha"}, "description": "Open Alpha"},
		}}},
		"known": []any{"recent"},
	}
	if !reflect.DeepEqual(sent[0], expected) {
		t.Fatalf("sent %v, want %v", sent[0], expected)
	}
	for _, invalid := range []*JumpList{
		{Tasks: []JumpListTask{{}}},
		{Categories: []JumpListCategory{{Items: []JumpListTask{{Title: "x"}}}}},
		{Categories: []JumpListCategory{{Title: "c", Items: []JumpListTask{{Separator: true}}}}},
	} {
		if _, err := invalid.wire(); err == nil {
			t.Fatalf("%+v is accepted", invalid)
		}
	}
	if empty, err := (*JumpList)(nil).wire(); err != nil || len(empty["tasks"].([]any)) != 0 {
		t.Fatalf("a nil list wires to %v, %v", empty, err)
	}
}

func TestThumbnailButtonsSendTheirIconsAndRunTheirClicks(t *testing.T) {
	png := []byte{0x89, 'P', 'N', 'G', 0, 1, 2, 3}
	icon := filepath.Join(t.TempDir(), "play.png")
	if err := os.WriteFile(icon, png, 0o644); err != nil {
		t.Fatal(err)
	}
	bridge := &bytesBridge{recordingBridge: recordingBridge{scriptedBridge: scriptedBridge{events: []string{
		`{"type":"ready"}`,
		`{"type":"thumbnailButton","id":"play"}`,
		`{"type":"thumbnailButton","id":"next"}`,
		`{"type":"closed"}`,
	}}}}
	a, err := startApp(func() Child { return Window(Props{"title": "t"}) }, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	var clicks []string
	a.OnThumbnailButton(func(id string) { clicks = append(clicks, "listener "+id) })
	supported, err := a.SetThumbnailButtons([]ThumbnailButton{
		{ID: "play", Tooltip: "Play", Icon: icon, DismissOnClick: true, OnClick: func() { clicks = append(clicks, "play") }},
		{ID: "next", Disabled: true, Hidden: true, NoBackground: true},
	})
	if err != nil || supported != (runtime.GOOS == "windows") {
		t.Fatalf("SetThumbnailButtons = %v, %v on %s", supported, err, runtime.GOOS)
	}
	if err := a.Run(); err != nil {
		t.Fatal(err)
	}
	if !reflect.DeepEqual(clicks, []string{"play", "listener play", "listener next"}) {
		t.Fatalf("clicks ran %v", clicks)
	}
	sent := sentCommands(t, bridge.sent, "thumbnailButtons")
	if runtime.GOOS != "windows" {
		if len(sent) != 0 || len(bridge.put) != 0 {
			t.Fatalf("sent %v and put %d icons where there is no thumbnail toolbar", sent, len(bridge.put))
		}
		return
	}
	expected := map[string]any{"type": "thumbnailButtons", "buttons": []any{
		map[string]any{"id": "play", "tooltip": "Play", "iconData": 1.0, "dismissOnClick": true},
		map[string]any{"id": "next", "disabled": true, "hidden": true, "noBackground": true},
	}}
	if len(sent) != 1 || !reflect.DeepEqual(sent[0], expected) {
		t.Fatalf("sent %v, want %v", sent, expected)
	}
	if len(bridge.put) != 1 || string(bridge.put[0]) != string(png) || !reflect.DeepEqual(bridge.released, []uint32{1}) {
		t.Fatalf("put %v, released %v: want the icon's bytes under handle 1, released after the send", bridge.put, bridge.released)
	}
}

func TestThumbnailButtonsAreCheckedBeforeSending(t *testing.T) {
	bridge := &recordingBridge{scriptedBridge: scriptedBridge{events: []string{`{"type":"ready"}`, `{"type":"closed"}`}}}
	a, err := startApp(func() Child { return Window(Props{"title": "t"}) }, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	eight := make([]ThumbnailButton, 8)
	for i := range eight {
		eight[i].ID = string(rune('a' + i))
	}
	long := make([]rune, 260)
	for i := range long {
		long[i] = 'x'
	}
	// 130 characters, 260 UTF-16 units: too long, as native and @tarve/core count it.
	emoji := strings.Repeat("😀", 130)
	for _, invalid := range [][]ThumbnailButton{eight, {{ID: "a"}, {ID: "a"}}, {{}}, {{ID: "a", Tooltip: string(long)}}, {{ID: "a", Tooltip: emoji}}} {
		if _, err := a.SetThumbnailButtons(invalid); err == nil {
			t.Fatalf("%d buttons %+v are accepted", len(invalid), invalid[0])
		}
	}
	if err := a.Run(); err != nil {
		t.Fatal(err)
	}
	if sent := sentCommands(t, bridge.sent, "thumbnailButtons"); len(sent) != 0 {
		t.Fatalf("sent %v", sent)
	}
}
