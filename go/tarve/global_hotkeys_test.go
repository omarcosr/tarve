package tarve

import (
	"encoding/json"
	"fmt"
	"testing"
	"time"
)

// globalBridge answers globalHotkey commands as native does: a register of taken keys is a
// conflict, every other register holds its keys, and an unregister releases them.
func globalBridge(taken string) *answeringBridge {
	bridge := &answeringBridge{events: make(chan string, 32), answer: func(c map[string]any) string {
		if c["type"] != "globalHotkey" {
			return ""
		}
		id, _ := c["requestId"].(string)
		switch {
		case c["action"] == "register" && c["accelerator"] == taken:
			return `{"type":"globalHotkey","requestId":"` + id + `","supported":true,"registered":false,"code":"conflict","error":"taken"}`
		case c["action"] == "register":
			return `{"type":"globalHotkey","requestId":"` + id + `","supported":true,"registered":true,"trigger":"CTRL+ALT+k"}`
		default:
			return `{"type":"globalHotkey","requestId":"` + id + `","supported":true,"registered":false}`
		}
	}}
	bridge.events <- `{"type":"ready"}`
	return bridge
}

func runGlobal(t *testing.T, bridge *answeringBridge) (*App, func()) {
	t.Helper()
	a, err := startApp(func() Child { return Window(Props{"title": "g"}) }, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	done := make(chan error, 1)
	go func() { done <- a.Run() }()
	<-a.ready
	return a, func() {
		bridge.events <- `{"type":"closed"}`
		if err := <-done; err != nil {
			t.Fatal(err)
		}
	}
}

func globalCommands(bridge *answeringBridge) []map[string]any {
	bridge.mu.Lock()
	defer bridge.mu.Unlock()
	var got []map[string]any
	for _, frame := range bridge.sent {
		var command map[string]any
		if json.Unmarshal([]byte(frame), &command) == nil && command["type"] == "globalHotkey" {
			delete(command, "requestId")
			got = append(got, command)
		}
	}
	return got
}

func pressedNext(t *testing.T, pressed chan string) string {
	t.Helper()
	select {
	case name := <-pressed:
		return name
	case <-time.After(5 * time.Second):
		t.Fatal("no handler ran within 5 s")
		return ""
	}
}

// A registered global hotkey runs its handler on each press until unregistered; keys another app
// holds come back as a conflict, whose presses run nothing.
func TestRegisterGlobalHotkeyRunsItsHandlerOnPressesUntilUnregistered(t *testing.T) {
	bridge := globalBridge("Ctrl+Shift+F12")
	a, closeApp := runGlobal(t, bridge)
	defer closeApp()
	pressed := make(chan string, 8)
	result, err := a.RegisterGlobalHotkey("alt+ctrl+k", func() { pressed <- "k" }, GlobalHotkeyOptions{Description: "Show"})
	if err != nil {
		t.Fatal(err)
	}
	if result != (GlobalHotkeyResult{Accelerator: "Ctrl+Alt+K", Supported: true, Registered: true, Trigger: "CTRL+ALT+k"}) {
		t.Fatalf("result %+v", result)
	}
	// An empty description is none: native names the hotkey by its accelerator.
	refused, err := a.RegisterGlobalHotkey("Ctrl+Shift+F12", func() { pressed <- "f12" }, GlobalHotkeyOptions{})
	if err != nil {
		t.Fatal(err)
	}
	if refused != (GlobalHotkeyResult{Accelerator: "Ctrl+Shift+F12", Supported: true, Code: "conflict", Error: "taken"}) {
		t.Fatalf("refused %+v", refused)
	}
	bridge.events <- `{"type":"globalHotkeyPress","accelerator":"Ctrl+Shift+F12"}`
	bridge.events <- `{"type":"globalHotkeyPress","accelerator":"Ctrl+Alt+K"}`
	if got := pressedNext(t, pressed); got != "k" {
		t.Fatalf("first handler run %q, want k", got)
	}
	if err := a.UnregisterGlobalHotkey("ctrl+alt+k"); err != nil {
		t.Fatal(err)
	}
	if _, err := a.RegisterGlobalHotkey("Ctrl+Alt+L", func() { pressed <- "l" }); err != nil {
		t.Fatal(err)
	}
	bridge.events <- `{"type":"globalHotkeyPress","accelerator":"Ctrl+Alt+K"}`
	bridge.events <- `{"type":"globalHotkeyPress","accelerator":"Ctrl+Alt+L"}`
	if got := pressedNext(t, pressed); got != "l" {
		t.Fatalf("after unregistering K the next handler run is %q, want l", got)
	}
	if err := a.UnregisterAllGlobalHotkeys(); err != nil {
		t.Fatal(err)
	}
	if _, err := a.RegisterGlobalHotkey("Ctrl", func() {}); err == nil {
		t.Fatal("an accelerator without a key is refused")
	}
	want := []map[string]any{
		{"type": "globalHotkey", "action": "register", "accelerator": "Ctrl+Alt+K", "description": "Show"},
		{"type": "globalHotkey", "action": "register", "accelerator": "Ctrl+Shift+F12"},
		{"type": "globalHotkey", "action": "unregister", "accelerator": "Ctrl+Alt+K"},
		{"type": "globalHotkey", "action": "register", "accelerator": "Ctrl+Alt+L"},
		{"type": "globalHotkey", "action": "unregisterAll"},
	}
	got := globalCommands(bridge)
	if len(got) != len(want) {
		t.Fatalf("commands %v, want %v", got, want)
	}
	for i := range want {
		if len(got[i]) != len(want[i]) {
			t.Fatalf("command %d %v, want %v", i, got[i], want[i])
		}
		for key, value := range want[i] {
			if got[i][key] != value {
				t.Fatalf("command %d %v, want %v", i, got[i], want[i])
			}
		}
	}
}

// A hotkey unregistered before its registration is answered keeps no handler, as native ran the
// unregistration after it.
func TestAGlobalHotkeyUnregisteredBeforeItsAnswerKeepsNoHandler(t *testing.T) {
	pressed := make(chan string, 4)
	sent := make(chan struct{}, 1)
	var registerID string
	var bridge *answeringBridge
	answer := func(id string, registered bool) string {
		return fmt.Sprintf(`{"type":"globalHotkey","requestId":%q,"supported":true,"registered":%t}`, id, registered)
	}
	bridge = &answeringBridge{events: make(chan string, 32), answer: func(c map[string]any) string {
		if c["type"] != "globalHotkey" {
			return ""
		}
		id, _ := c["requestId"].(string)
		switch {
		case c["action"] == "register" && c["accelerator"] == "Ctrl+Alt+K":
			// Answered once the app has unregistered it: native runs the register first.
			registerID = id
			sent <- struct{}{}
			return ""
		case c["action"] == "unregister":
			bridge.events <- answer(registerID, true)
			return answer(id, false)
		default:
			return answer(id, c["action"] == "register")
		}
	}}
	bridge.events <- `{"type":"ready"}`
	a, closeApp := runGlobal(t, bridge)
	defer closeApp()
	registered := make(chan GlobalHotkeyResult, 1)
	go func() {
		result, err := a.RegisterGlobalHotkey("Ctrl+Alt+K", func() { pressed <- "k" })
		if err != nil {
			t.Error(err)
		}
		registered <- result
	}()
	select {
	case <-sent:
	case <-time.After(5 * time.Second):
		t.Fatal("the register was not sent within 5 s")
	}
	if err := a.UnregisterGlobalHotkey("Ctrl+Alt+K"); err != nil {
		t.Fatal(err)
	}
	select {
	case result := <-registered:
		if !result.Registered {
			t.Fatalf("result %+v", result)
		}
	case <-time.After(5 * time.Second):
		t.Fatal("the register was not answered within 5 s")
	}
	if _, err := a.RegisterGlobalHotkey("Ctrl+Alt+L", func() { pressed <- "l" }); err != nil {
		t.Fatal(err)
	}
	bridge.events <- `{"type":"globalHotkeyPress","accelerator":"Ctrl+Alt+K"}`
	bridge.events <- `{"type":"globalHotkeyPress","accelerator":"Ctrl+Alt+L"}`
	if got := pressedNext(t, pressed); got != "l" {
		t.Fatalf("handler run %q, want l", got)
	}
}

// Where there are no system-wide hotkeys, registering says so and unregistering is no error.
func TestGlobalHotkeysWhereThereAreNoneAreUnsupported(t *testing.T) {
	bridge := &answeringBridge{events: make(chan string, 32), answer: func(c map[string]any) string {
		if c["type"] != "globalHotkey" {
			return ""
		}
		id, _ := c["requestId"].(string)
		return `{"type":"globalHotkey","requestId":"` + id + `","supported":false,"registered":false,"code":"unsupported","error":"global hotkeys are not supported on macOS"}`
	}}
	bridge.events <- `{"type":"ready"}`
	a, closeApp := runGlobal(t, bridge)
	defer closeApp()
	result, err := a.RegisterGlobalHotkey("Ctrl+K", func() {})
	if err != nil {
		t.Fatal(err)
	}
	if result.Supported || result.Registered || result.Code != "unsupported" {
		t.Fatalf("result %+v", result)
	}
	if err := a.UnregisterAllGlobalHotkeys(); err != nil {
		t.Fatal(err)
	}
}
