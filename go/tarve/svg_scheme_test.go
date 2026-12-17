package tarve

import (
	"strings"
	"testing"
)

// The window's colour scheme is its theme's: a dark theme opens dark, and a theme change sends
// windowColorScheme so SVGs using prefers-color-scheme follow.
func TestWindowColorSchemeFollowsTheTheme(t *testing.T) {
	theme := LightTheme
	view := func() Child {
		return Window(Props{"title": "t", "theme": theme},
			Pressable(Props{"id": "dark", "onClick": func() { theme = DarkTheme }}, Text(nil, "dark")),
			Pressable(Props{"id": "light", "onClick": func() { theme = LightTheme }}, Text(nil, "light")))
	}
	bridge := &recordingBridge{scriptedBridge: scriptedBridge{events: []string{
		`{"type":"ready"}`, `{"type":"click","id":"dark"}`, `{"type":"click","id":"light"}`, `{"type":"closed"}`,
	}}}
	a, err := startApp(view, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	if _, set := a.committed.Window["colorScheme"]; set {
		t.Fatalf("a light theme opens light: %v", a.committed.Window["colorScheme"])
	}
	if err := a.Run(); err != nil {
		t.Fatal(err)
	}
	var schemes []string
	for _, frame := range bridge.sent {
		if strings.Contains(frame, `"type":"windowColorScheme"`) {
			schemes = append(schemes, frame)
		}
	}
	if len(schemes) != 2 || !strings.Contains(schemes[0], `"colorScheme":"dark"`) || !strings.Contains(schemes[1], `"colorScheme":"light"`) {
		t.Fatalf("scheme commands %q, want dark then light", schemes)
	}
	dark := NewTestRenderer(func() Child { return Window(Props{"title": "t", "theme": DarkTheme}) })
	if !strings.Contains(string(dark.Render()), `"colorScheme":"dark"`) {
		t.Fatal("a dark theme opens dark")
	}
}
