package tarve

import (
	"encoding/json"
	"reflect"
	"strings"
	"testing"
	"time"
)

// A field's value sent as the app's answer to the user's edits carries native's count of them
// (edits of a change, back as seenEdits), so that native keeps what was typed after the edit the
// app answered (TestTypedAheadNative runs it against the library); a value of the app's own
// carries none and wins, and a library older than the count gets none.

// fieldSends runs view, sends each event in turn and gives, per event, the value and count field id
// went out with in what the app sent after it ("not sent" when it did not go): the count in the
// node (seenEdits) or beside a whole tree (seenEditsById).
func fieldSends(t *testing.T, view func() Child, id string, events ...string) []string {
	t.Helper()
	frames := make(chan map[string]any, 64)
	bridge := &answeringBridge{events: make(chan string, 16), answer: func(command map[string]any) string {
		frames <- command
		return ""
	}}
	bridge.events <- `{"type":"ready"}`
	a, err := startApp(view, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	done := make(chan error, 1)
	go func() { done <- a.Run() }()
	var got []string
	for _, event := range events {
		bridge.events <- event
		sent := ""
		for wait := time.After(time.Second); sent == ""; {
			select {
			case frame := <-frames:
				if node := findNode(frame, id); node != nil {
					out := map[string]any{"value": node["value"]}
					if count, ok := node["seenEdits"]; ok {
						out["seenEdits"] = count
					}
					if byID, ok := frame["seenEditsById"].(map[string]any); ok && byID[id] != nil {
						out["seenEditsById"] = byID[id]
					}
					line, _ := json.Marshal(out)
					sent = string(line)
				}
			case <-wait:
				sent = "not sent"
			}
		}
		got = append(got, sent)
	}
	bridge.events <- `{"type":"closed"}`
	if err := <-done; err != nil {
		t.Fatal(err)
	}
	return got
}

// findNode is the node of that id in a sent command, if any.
func findNode(value any, id string) map[string]any {
	switch v := value.(type) {
	case map[string]any:
		if v["id"] == id && v["kind"] != nil {
			return v
		}
		for _, inner := range v {
			if node := findNode(inner, id); node != nil {
				return node
			}
		}
	case []any:
		for _, inner := range v {
			if node := findNode(inner, id); node != nil {
				return node
			}
		}
	}
	return nil
}

func TestAnAnswerToAnEditCarriesItsCountAndAResetNone(t *testing.T) {
	text := ""
	view := func() Child {
		return Window(Props{"title": "t"},
			Input(Props{"id": "field", "value": text, "onChange": func(next string) { text = strings.ToUpper(next) }}),
			Button(Props{"id": "reset", "onClick": func() { text = "" }}, Text(Props{}, "Reset")))
	}
	got := fieldSends(t, view, "field",
		`{"type":"change","id":"field","value":"abc","edits":3}`,
		`{"type":"change","id":"field","value":"ABCd","edits":4}`,
		`{"type":"click","id":"reset"}`)
	want := []string{`{"seenEdits":3,"value":"ABC"}`, `{"seenEdits":4,"value":"ABCD"}`, `{"value":""}`}
	if !reflect.DeepEqual(got, want) {
		t.Fatalf("got %v, want %v", got, want)
	}
}

func TestARefusalAndTheShownValueSentAgainCarryTheCountSeen(t *testing.T) {
	notes, typed := "", false
	view := func() Child {
		placeholder := "empty"
		if typed {
			placeholder = "typed"
		}
		return Window(Props{"title": "t"},
			Input(Props{"id": "fixed", "value": "fixed", "onChange": func(string) {}}),
			TextArea(Props{"id": "notes", "value": notes, "placeholder": placeholder, "onChange": func(next string) { notes, typed = next, true }}))
	}
	if got := fieldSends(t, view, "fixed", `{"type":"change","id":"fixed","value":"fixedx","edits":1}`); got[0] != `{"seenEdits":1,"value":"fixed"}` {
		t.Fatalf("refused: %v", got)
	}
	if got := fieldSends(t, view, "notes", `{"type":"change","id":"notes","value":"ab","edits":2}`); got[0] != `{"seenEdits":2,"value":"ab"}` {
		t.Fatalf("sent again: %v", got)
	}
}

func TestAChangeFromALibraryWithoutCountsSendsNoneBack(t *testing.T) {
	text := ""
	view := func() Child {
		return Window(Props{"title": "t"}, Input(Props{"id": "field", "value": text, "onChange": func(next string) { text = strings.ToUpper(next) }}))
	}
	if got := fieldSends(t, view, "field", `{"type":"change","id":"field","value":"ab"}`); got[0] != `{"value":"AB"}` {
		t.Fatalf("got %v", got)
	}
}

func TestAWholeTreeGoesAsCompiledTheCountOfTheFieldInItBesideIt(t *testing.T) {
	text, swap := "", false
	view := func() Child {
		var badge Child = View(Props{"id": "badge"})
		if swap {
			badge = Text(Props{"id": "badge"}, "new")
		}
		return Window(Props{"title": "t"}, badge,
			Input(Props{"id": "field", "value": text, "onChange": func(next string) { text, swap = strings.ToUpper(next), true }}),
			Input(Props{"id": "other", "value": "other", "onChange": func(string) {}}))
	}
	if got := fieldSends(t, view, "field", `{"type":"change","id":"field","value":"a","edits":1}`); got[0] != `{"seenEditsById":1,"value":"A"}` {
		t.Fatalf("got %v", got)
	}
}

func TestAFieldsCountGoesWithIt(t *testing.T) {
	text, shown := "", true
	view := func() Child {
		placeholder := "empty"
		if text != "" {
			placeholder = "typed"
		}
		var field Child
		if shown {
			field = Input(Props{"id": "field", "value": text, "placeholder": placeholder, "onChange": func(next string) { text = next }})
		}
		return Window(Props{"title": "t"}, field, Button(Props{"id": "toggle", "onClick": func() { shown = !shown }}, Text(Props{}, "Toggle")))
	}
	got := fieldSends(t, view, "field",
		`{"type":"change","id":"field","value":"a","edits":1}`,
		`{"type":"click","id":"toggle"}`,
		`{"type":"click","id":"toggle"}`)
	want := []string{`{"seenEdits":1,"value":"a"}`, "not sent", `{"value":"a"}`}
	if !reflect.DeepEqual(got, want) {
		t.Fatalf("got %v, want %v", got, want)
	}
}
