package tarve

import (
	"strings"
	"testing"
)

type recordingBridge struct {
	scriptedBridge
	sent []string
}

func (b *recordingBridge) send(frame []byte) error {
	b.sent = append(b.sent, string(frame))
	return nil
}

// Protocol 65: focus events reach onFocus, escape names the focused node and still closes the overlay,
// and Blur sends the blur command.
func TestFocusEventsEscapeTargetAndBlur(t *testing.T) {
	var app *App
	var focused, escaped int
	view := func() Child {
		return Window(Props{"title": "t"},
			Input(Props{"id": "field", "onFocus": func() { focused++; app.Blur("field") }}),
			Pressable(Props{"id": "overlay", "onEscape": func() { escaped++ }}, Text(nil, "x")))
	}
	bridge := &recordingBridge{scriptedBridge: scriptedBridge{events: []string{
		`{"type":"ready"}`, `{"type":"focus","id":"field"}`, `{"type":"escape","target":"field"}`, `{"type":"closed"}`,
	}}}
	a, err := startApp(view, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	app = a
	if err := a.Run(); err != nil {
		t.Fatal(err)
	}
	if focused != 1 || escaped != 1 {
		t.Fatalf("onFocus ran %d times, overlay onEscape %d times", focused, escaped)
	}
	blur := false
	for _, frame := range bridge.sent {
		blur = blur || strings.Contains(frame, `"type":"blur","id":"field"`) || strings.Contains(frame, `"id":"field","type":"blur"`)
	}
	if !blur {
		t.Fatalf("no blur command in %q", bridge.sent)
	}
}
