package tarve

import (
	"encoding/json"
	"reflect"
	"testing"
)

// Native runs no default action (a scroll, a click) for a key with a hotkey: it learns each
// shortcut as its first hotkey comes and its last goes.
func TestRegisterHotkeyTellsNativeWhenAShortcutGainsAndLosesItsHotkeys(t *testing.T) {
	bridge := &recordingBridge{scriptedBridge: scriptedBridge{events: []string{`{"type":"ready"}`, `{"type":"closed"}`}}}
	a, err := startApp(func() Child { return Window(Props{"title": "t"}) }, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	ran := 0
	first := a.RegisterHotkey("space", func() { ran++ })
	second := a.RegisterHotkey("Space", func() { ran += 2 })
	first()
	first()
	second()
	if err := a.Run(); err != nil {
		t.Fatal(err)
	}
	want := []map[string]any{
		{"type": "hotkey", "shortcut": "Space", "registered": true},
		{"type": "hotkey", "shortcut": "Space", "registered": false},
	}
	if got := hotkeyCommands(bridge); !reflect.DeepEqual(got, want) {
		t.Fatalf("hotkey commands %v, want %v", got, want)
	}
}

// Native leaves Escape to close a modal unless one of its hotkeys runs while a modal is open: it
// learns that as the shortcut's first such hotkey comes and its last goes.
func TestRegisterHotkeyTellsNativeWhenAShortcutGainsAndLosesItsWhileModalHotkeys(t *testing.T) {
	bridge := &recordingBridge{scriptedBridge: scriptedBridge{events: []string{`{"type":"ready"}`, `{"type":"closed"}`}}}
	a, err := startApp(func() Child { return Window(Props{"title": "t"}) }, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	plain := a.RegisterHotkey("Escape", func() {})
	palette := a.RegisterHotkey("Escape", func() {}, HotkeyOptions{WhileModal: true})
	other := a.RegisterHotkey("escape", func() {}, HotkeyOptions{WhileModal: true})
	palette()
	other()
	plain()
	if err := a.Run(); err != nil {
		t.Fatal(err)
	}
	want := []map[string]any{
		{"type": "hotkey", "shortcut": "Escape", "registered": true},
		{"type": "hotkey", "shortcut": "Escape", "registered": true, "whileModal": true},
		{"type": "hotkey", "shortcut": "Escape", "registered": true},
		{"type": "hotkey", "shortcut": "Escape", "registered": false},
	}
	if got := hotkeyCommands(bridge); !reflect.DeepEqual(got, want) {
		t.Fatalf("hotkey commands %v, want %v", got, want)
	}
}

func hotkeyCommands(bridge *recordingBridge) []map[string]any {
	var got []map[string]any
	for _, frame := range bridge.sent {
		var command map[string]any
		if json.Unmarshal([]byte(frame), &command) == nil && command["type"] == "hotkey" {
			got = append(got, command)
		}
	}
	return got
}
