package tarve

import (
	"encoding/json"
	"reflect"
	"slices"
	"sync"
	"testing"
)

// answeringBridge records what the app sends and answers requests as native would.
type answeringBridge struct {
	mu     sync.Mutex
	sent   []string
	events chan string
	answer func(command map[string]any) string
}

func (b *answeringBridge) start(_, _ []byte) error         { return nil }
func (b *answeringBridge) join() error                     { return nil }
func (b *answeringBridge) putBytes([]byte) (uint32, error) { return 1, nil }
func (b *answeringBridge) releaseBytes(uint32)             {}
func (b *answeringBridge) wait(buf []byte) ([]byte, []byte, error) {
	return buf, []byte(<-b.events), nil
}
func (b *answeringBridge) send(frame []byte) error {
	b.mu.Lock()
	b.sent = append(b.sent, string(frame))
	b.mu.Unlock()
	var command map[string]any
	if json.Unmarshal(frame, &command) == nil {
		if event := b.answer(command); event != "" {
			b.events <- event
		}
	}
	return nil
}

// A selectionChange reaches onSelectionChange; TextField reads the field's selection from native
// and sends the selection and replacement commands TypeScript's textField sends.
func TestTextFieldSelectionAndEditingCommands(t *testing.T) {
	var app *App
	var changes []TextSelection
	var read TextSelection
	var readOK, otherOK bool
	view := func() Child {
		return Window(Props{"title": "t"},
			Input(Props{"id": "field", "onSelectionChange": func(s TextSelection) {
				changes = append(changes, s)
				field := app.TextField("field")
				read, readOK = field.Selection()
				_, otherOK = app.TextField("other").Selection()
				field.SetSelectionRange(0, 2, "forward")
				field.SetSelectionRange(3, 3, "none")
				field.Select()
				field.SetRangeText("x", 1, 2, "select")
				field.ReplaceSelection("y", "")
				field.InsertText("z")
				app.bridge.(*answeringBridge).events <- `{"type":"closed"}`
			}}),
			Input(Props{"id": "other"}))
	}
	bridge := &answeringBridge{events: make(chan string, 8), answer: func(c map[string]any) string {
		if c["type"] != "selection" {
			return ""
		}
		id, _ := c["requestId"].(string)
		if c["id"] == "field" {
			return `{"type":"selection","requestId":"` + id + `","target":"field","anchor":4,"focus":1,"start":1,"end":3,"direction":"backward"}`
		}
		return `{"type":"selection","requestId":"` + id + `","target":null,"anchor":0,"focus":0}`
	}}
	bridge.events <- `{"type":"ready"}`
	bridge.events <- `{"type":"selectionChange","id":"field","start":1,"end":3,"direction":"backward"}`
	a, err := startApp(view, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	app = a
	if err := a.Run(); err != nil {
		t.Fatal(err)
	}
	want := TextSelection{Start: 1, End: 3, Direction: "backward"}
	if !reflect.DeepEqual(changes, []TextSelection{want}) {
		t.Fatalf("onSelectionChange got %+v", changes)
	}
	if !readOK || read != want {
		t.Fatalf("Selection() = %+v, %v", read, readOK)
	}
	if otherOK {
		t.Fatal("a field without focus has no selection")
	}
	for _, command := range []string{
		`{"direction":"forward","end":2,"id":"field","start":0,"type":"setSelection"}`,
		`{"end":3,"id":"field","start":3,"type":"setSelection"}`,
		`{"end":2147483647,"id":"field","start":0,"type":"setSelection"}`,
		`{"end":2,"id":"field","selectMode":"select","start":1,"text":"x","type":"replaceText"}`,
		`{"id":"field","text":"y","type":"replaceText"}`,
		`{"id":"field","selectMode":"end","text":"z","type":"replaceText"}`,
	} {
		if !slices.Contains(bridge.sent, command) {
			t.Fatalf("sent %q, want %s", bridge.sent, command)
		}
	}
}

// The keyboard hints reach the native node as TypeScript sends them; a plain field carries none.
func TestTextFieldHintsCompile(t *testing.T) {
	r := NewTestRenderer(func() Child {
		return Window(Props{"title": "t"},
			Input(Props{"id": "pin", "inputMode": "numeric", "enterKeyHint": "go", "autoCapitalize": "none", "autoCorrect": "off", "spellCheck": "true",
				"onSelectionChange": func(TextSelection) {}}),
			Input(Props{"id": "plain"}))
	})
	var doc struct {
		Root map[string]any `json:"root"`
	}
	if err := json.Unmarshal(r.Render(), &doc); err != nil {
		t.Fatal(err)
	}
	nodes := map[string]map[string]any{}
	var walk func(map[string]any)
	walk = func(n map[string]any) {
		id, _ := n["id"].(string)
		nodes[id] = n
		children, _ := n["children"].([]any)
		for _, child := range children {
			if c, ok := child.(map[string]any); ok {
				walk(c)
			}
		}
	}
	walk(doc.Root)
	pin, plain := nodes["pin"], nodes["plain"]
	if pin == nil || plain == nil {
		t.Fatalf("no fields in %v", doc.Root)
	}
	for key, want := range map[string]any{"inputMode": "numeric", "enterKeyHint": "go", "autoCapitalize": "none", "autoCorrect": false,
		"spellCheck": true, "reportSelection": true} {
		if pin[key] != want {
			t.Fatalf("%s = %v, want %v", key, pin[key], want)
		}
	}
	for _, key := range []string{"inputMode", "enterKeyHint", "autoCapitalize", "autoCorrect", "spellCheck", "reportSelection"} {
		if _, ok := plain[key]; ok {
			t.Fatalf("a plain field carries %s", key)
		}
	}
}
