package tarve

import (
	"strings"
	"testing"
)

const emptyPatchFrame = `{"nodes":[],"type":"patch"}`

// Native holds its frame after a held input until the host answers: a render's update does, and
// an input whose handlers changed nothing gets an empty patch. One empty patch at ready says the host answers.
func TestHeldInputIsAnswered(t *testing.T) {
	count := 0
	view := func() Child {
		return Window(Props{"title": "t"},
			Pressable(Props{"id": "same", "onClick": func() {}}, Text(nil, "same")),
			Pressable(Props{"id": "more", "onClick": func() { count++ }}, Text(nil, strings.Repeat("x", count+1))))
	}
	bridge := &recordingBridge{scriptedBridge: scriptedBridge{events: []string{
		`{"type":"ready"}`,
		`{"type":"click","id":"same","held":true}`,
		`{"type":"click","id":"more","held":true}`,
		`{"type":"click","id":"same"}`,
		`{"type":"closed"}`,
	}}}
	a, err := startApp(view, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	if err := a.Run(); err != nil {
		t.Fatal(err)
	}
	// Ready, the unchanged held click, then the changed one's update alone; the click not held sends nothing.
	sent := bridge.sent
	if len(sent) != 3 || sent[0] != emptyPatchFrame || sent[1] != emptyPatchFrame || !strings.Contains(sent[2], `"xx"`) {
		t.Fatalf("sent %q, want an empty patch at ready, one for the unchanged held click, then the update", sent)
	}
}
