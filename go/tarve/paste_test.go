package tarve

import (
	"encoding/json"
	"reflect"
	"testing"
)

// onPasteText has native report a text field's pastes (reportPaste, as TypeScript sets it), and
// the text pasted, line breaks and tabs kept, reaches it.
func TestPastedTextReachesOnPasteTextOfAFieldThatReportsPastes(t *testing.T) {
	var got []string
	view := func() Child {
		return Window(Props{"title": "t"},
			Input(Props{"id": "tags", "onPasteText": func(text string) { got = append(got, text) }}),
			Input(Props{"id": "plain"}))
	}
	var doc struct {
		Root map[string]any `json:"root"`
	}
	if err := json.Unmarshal(NewTestRenderer(view).Render(), &doc); err != nil {
		t.Fatal(err)
	}
	reports := map[string]any{}
	var walk func(map[string]any)
	walk = func(n map[string]any) {
		if id, _ := n["id"].(string); id == "tags" || id == "plain" {
			reports[id] = n["reportPaste"]
		}
		children, _ := n["children"].([]any)
		for _, child := range children {
			if c, ok := child.(map[string]any); ok {
				walk(c)
			}
		}
	}
	walk(doc.Root)
	if want := map[string]any{"tags": true, "plain": nil}; !reflect.DeepEqual(reports, want) {
		t.Fatalf("reportPaste %v, want %v", reports, want)
	}

	bridge := &recordingBridge{scriptedBridge: scriptedBridge{events: []string{
		`{"type":"ready"}`,
		`{"type":"paste","id":"tags","text":"a\nb\tc"}`,
		`{"type":"paste","id":"tags","files":["a.png"]}`,
		`{"type":"closed"}`,
	}}}
	a, err := startApp(view, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	if err := a.Run(); err != nil {
		t.Fatal(err)
	}
	if want := []string{"a\nb\tc"}; !reflect.DeepEqual(got, want) {
		t.Fatalf("onPasteText got %q, want %q", got, want)
	}
}
