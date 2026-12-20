package tarve

import (
	"encoding/json"
	"fmt"
	"math"
	"os"
	"path/filepath"
	"reflect"
	"strings"
	"testing"
	"unicode/utf16"
)

// renderedNodes is the document a renderer sends, by node id.
func renderedNodes(t *testing.T, r *TestRenderer) map[string]map[string]any {
	t.Helper()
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
	return nodes
}

// A TextClient prop reaches the native node as TypeScript's textClient, and makes the View a
// focus target; a View without it carries nothing of it.
func TestTextClientCompiles(t *testing.T) {
	value := "ab"
	length := 90
	r := NewTestRenderer(func() Child {
		return Window(Props{"title": "t"},
			View(Props{"id": "editor", "textClient": TextClient{Caret: &TextRect{X: 4, Y: 2, Width: 1, Height: 18}, Tab: true, Multiline: true,
				Value: &value, ValueOffset: 40, DocumentLength: &length, Selection: &TextClientSelection{Anchor: 40, Focus: 42},
				Lines: []TextClientLine{{Layout: &TextLayout{handle: 7}, X: 4, Y: 2}}}}),
			View(Props{"id": "plain"}))
	})
	nodes := renderedNodes(t, r)
	editor, plain := nodes["editor"], nodes["plain"]
	if editor["focusTarget"] != true {
		t.Fatalf("a text client takes focus: %v", editor)
	}
	want := map[string]any{"caret": map[string]any{"x": 4.0, "y": 2.0, "width": 1.0, "height": 18.0}, "tab": true, "multiline": true,
		"value": "ab", "valueOffset": 40.0, "documentLength": 90.0, "selection": map[string]any{"anchor": 40.0, "focus": 42.0},
		"lines": []any{map[string]any{"layout": 7.0, "x": 4.0, "y": 2.0}}}
	if !reflect.DeepEqual(editor["textClient"], want) {
		t.Fatalf("textClient = %v, want %v", editor["textClient"], want)
	}
	if _, ok := plain["textClient"]; ok {
		t.Fatal("a plain View carries textClient")
	}
	if _, ok := plain["focusTarget"]; ok {
		t.Fatal("a plain View takes focus")
	}
}

// Typing, the IME's composition and editing commands reach the client's handlers as TypeScript's do.
func TestTextClientEvents(t *testing.T) {
	var seen []any
	view := func() Child {
		return Window(Props{"title": "t"}, View(Props{"id": "editor", "textClient": TextClient{},
			"onTextInput":   func(e TextInputEvent) { seen = append(seen, e) },
			"onComposition": func(e CompositionEvent) { seen = append(seen, e) },
			"onTextCommand": func(e TextCommandEvent) { seen = append(seen, e) }}))
	}
	bridge := &answeringBridge{events: make(chan string, 16), answer: func(map[string]any) string { return "" }}
	for _, event := range []string{
		`{"type":"ready"}`,
		`{"type":"composition","id":"editor","text":"にほ","cursor":[1,2]}`,
		`{"type":"composition","id":"editor","text":"","cursor":null}`,
		`{"type":"textInput","id":"editor","text":"日本"}`,
		`{"type":"textCommand","id":"editor","command":"moveWordLeft","extend":true}`,
		`{"type":"textCommand","id":"editor","command":"paste","extend":false,"text":"x\ny"}`,
		`{"type":"textCommand","id":"editor","command":"setSelection","extend":false,"anchor":1,"focus":3}`,
		`{"type":"composition","id":"editor","text":"the","cursor":[3,3],"range":[10,13]}`,
		`{"type":"textInput","id":"editor","text":"then","range":[10,13]}`,
		`{"type":"closed"}`,
	} {
		bridge.events <- event
	}
	a, err := startApp(view, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	if err := a.Run(); err != nil {
		t.Fatal(err)
	}
	want := []any{
		CompositionEvent{Text: "にほ", Cursor: &CompositionCursor{Start: 1, End: 2}},
		CompositionEvent{Text: ""},
		TextInputEvent{Text: "日本"},
		TextCommandEvent{Command: "moveWordLeft", Extend: true},
		TextCommandEvent{Command: "paste", Text: "x\ny"},
		TextCommandEvent{Command: "setSelection", Selection: &TextClientSelection{Anchor: 1, Focus: 3}},
		CompositionEvent{Text: "the", Cursor: &CompositionCursor{Start: 3, End: 3}, Range: &TextRange{Start: 10, End: 13}},
		TextInputEvent{Text: "then", Range: &TextRange{Start: 10, End: 13}},
	}
	if !reflect.DeepEqual(seen, want) {
		t.Fatalf("handlers got %#v", seen)
	}
}

// A client with Keys "raw" carries TypeScript's keys: "raw", and each key going down and up
// reaches OnTextKey as it came, as TypeScript's onTextKey gets it.
func TestTextClientTakesRawKeys(t *testing.T) {
	raw := TextClient{Keys: "raw"}
	nodes := renderedNodes(t, NewTestRenderer(func() Child {
		return Window(Props{"title": "t"}, View(Props{"id": "term", "textClient": raw}))
	}))
	if want := map[string]any{"keys": "raw"}; !reflect.DeepEqual(nodes["term"]["textClient"], want) {
		t.Fatalf("textClient = %v, want %v", nodes["term"]["textClient"], want)
	}
	var seen []TextKeyEvent
	bridge := &recordingBridge{scriptedBridge: scriptedBridge{events: []string{
		`{"type":"ready"}`,
		`{"type":"textKey","id":"term","phase":"down","key":"a","code":"KeyA","text":"a","repeat":false,"ctrlKey":false,"altKey":false,"shiftKey":false,"metaKey":false}`,
		`{"type":"textKey","id":"term","phase":"up","key":"F5","code":"F5","repeat":true,"ctrlKey":true,"altKey":true,"shiftKey":true,"metaKey":true}`,
		`{"type":"closed"}`,
	}}}
	a, err := startApp(func() Child {
		return Window(Props{"title": "t"}, View(Props{"id": "term", "textClient": raw, "onTextKey": func(e TextKeyEvent) { seen = append(seen, e) }}))
	}, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	if err := a.Run(); err != nil {
		t.Fatal(err)
	}
	want := []TextKeyEvent{
		{Phase: "down", Key: "a", Code: "KeyA", Text: "a"},
		{Phase: "up", Key: "F5", Code: "F5", Repeat: true, CtrlKey: true, AltKey: true, ShiftKey: true, MetaKey: true},
	}
	if !reflect.DeepEqual(seen, want) {
		t.Fatalf("OnTextKey got %+v", seen)
	}
}

// While a text client takes raw keys (a shortcut event with rawKeys), the drawn menu bar's F10
// and Alt access keys open nothing, and native hears they are menu keys; the app's hotkeys and
// the bar's accelerators still run, as TypeScript's do.
func TestRawKeysLeaveTheMenuBarsKeysToTheClient(t *testing.T) {
	var ran []string
	bridge := &recordingBridge{scriptedBridge: scriptedBridge{events: []string{
		`{"type":"ready"}`,
		`{"type":"shortcut","shortcut":"F10","rawKeys":true}`,
		`{"type":"shortcut","shortcut":"Alt+F","rawKeys":true}`,
		`{"type":"shortcut","shortcut":"Ctrl+S","rawKeys":true}`,
		`{"type":"shortcut","shortcut":"Ctrl+K","rawKeys":true}`,
		`{"type":"closed"}`,
	}}}
	a, err := startApp(func() Child {
		return Window(Props{"title": "t"}, View(Props{"id": "term", "textClient": TextClient{Keys: "raw"}}))
	}, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	a.RegisterHotkey("Ctrl+K", func() { ran = append(ran, "hotkey") })
	a.MenuBar([]MenuBarItem{{Label: "&File", Items: []MenuBarItem{{ID: "save", Label: "&Save", Accelerator: "Ctrl+S", OnSelect: func() { ran = append(ran, "save") }}}}})
	if err := a.Run(); err != nil {
		t.Fatal(err)
	}
	if want := []string{"save", "hotkey"}; !reflect.DeepEqual(ran, want) {
		t.Fatalf("ran %v, want %v", ran, want)
	}
	if focus := framesOfType(t, bridge.sent, "focus"); len(focus) != 0 {
		t.Fatalf("a menu opened: %v", focus)
	}
	want := []map[string]any{
		{"type": "hotkey", "shortcut": "Ctrl+K", "registered": true},
		{"type": "hotkey", "shortcut": "Ctrl+S", "registered": true},
		{"type": "hotkey", "shortcut": "F10", "registered": true, "menuKey": true},
		{"type": "hotkey", "shortcut": "Alt+F", "registered": true, "menuKey": true},
	}
	if hotkeys := framesOfType(t, bridge.sent, "hotkey"); !reflect.DeepEqual(hotkeys, want) {
		t.Fatalf("hotkeys %v, want %v", hotkeys, want)
	}
}

// CommitComposition and CancelComposition send TypeScript's endComposition.
func TestCompositionCommitAndCancel(t *testing.T) {
	var sent []map[string]any
	bridge := &answeringBridge{events: make(chan string, 8), answer: func(c map[string]any) string {
		if c["type"] == "endComposition" {
			sent = append(sent, c)
		}
		return ""
	}}
	bridge.events <- `{"type":"ready"}`
	a, err := startApp(func() Child {
		return Window(Props{"title": "t"}, View(Props{"id": "editor", "textClient": TextClient{}}))
	}, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	a.CommitComposition()
	a.CancelComposition()
	bridge.events <- `{"type":"closed"}`
	if err := a.Run(); err != nil {
		t.Fatal(err)
	}
	want := []map[string]any{{"type": "endComposition", "commit": true}, {"type": "endComposition", "commit": false}}
	if !reflect.DeepEqual(sent, want) {
		t.Fatalf("sent %v", sent)
	}
}

// LayoutText lays text out as TypeScript's layoutText does: lines in UTF-16 offsets, carets,
// hits, selection boxes, visual moves and widths that break again.
func TestLayoutText(t *testing.T) {
	if _, err := LibraryPath(); err != nil {
		t.Skip("needs the native library: " + err.Error())
	}
	style := S{"fontSize": 16, "lineHeight": 1.5, "fontFamily": "sans-serif", "whiteSpace": "pre-wrap"}
	text := "é😀 alpha beta gamma delta\nzeta"
	l, err := LayoutText(text, TextLayoutOptions{Style: style, Width: number(80)})
	if err != nil {
		t.Fatal(err)
	}
	lines := l.Lines()
	if len(lines) < 3 || lines[0].Start != 0 || lines[len(lines)-1].End != len(utf16.Encode([]rune(text))) {
		t.Fatalf("lines %+v", lines)
	}
	for i := 1; i < len(lines); i++ {
		if lines[i].Start != lines[i-1].End || lines[i].Top != lines[i-1].Bottom {
			t.Fatalf("lines do not follow on: %+v", lines)
		}
	}
	if l.CaretRect(3, "").X <= l.CaretRect(1, "").X || l.CaretRect(2, "") != l.CaretRect(1, "") {
		t.Fatal("carets after é and 😀, in UTF-16 offsets")
	}
	caret := l.CaretRect(3, "")
	if hit := l.HitTest(caret.X+0.2, caret.Y+caret.Height/2); hit.Offset != 3 || hit.Line != 0 {
		t.Fatalf("hit %+v", hit)
	}
	wrap := lines[0].End
	if l.CaretRect(wrap, "upstream").Y >= l.CaretRect(wrap, "downstream").Y {
		t.Fatal("a soft wrap's two caret places")
	}
	if rects := l.SelectionRects(2, wrap+2); len(rects) != 2 {
		t.Fatalf("a selection over the wrap: %+v", rects)
	}
	l.SetWidth(nil)
	if len(l.Lines()) != 2 {
		t.Fatalf("unwrapped: %+v", l.Lines())
	}
	// A width of 0 or less breaks at every chance, as TypeScript's does.
	for _, width := range []float64{0, -5} {
		l.SetWidth(number(width))
		if len(l.Lines()) < 5 {
			t.Fatalf("width %v: %d lines", width, len(l.Lines()))
		}
	}
	l.SetWidth(nil)
	l.SetText("abc אבג def", nil)
	position, back := TextPosition{Affinity: "downstream"}, false
	for range 22 {
		next := l.MoveVisually(position, "right", "character")
		back = back || next.Offset < position.Offset
		position = next
	}
	if !back || position.Offset != 11 {
		t.Fatalf("a visual walk through the Hebrew run ends at %+v (went back: %v)", position, back)
	}
	l.Free()
	defer func() {
		if recover() == nil {
			t.Fatal("a freed layout takes no call")
		}
	}()
	l.CaretRect(0, "")
}

// layoutOrSkip is LayoutText, skipping the test without the native library.
func layoutOrSkip(t *testing.T, text string, options TextLayoutOptions) *TextLayout {
	t.Helper()
	if _, err := LibraryPath(); err != nil {
		t.Skip("needs the native library: " + err.Error())
	}
	l, err := LayoutText(text, options)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(l.Free)
	return l
}

// A layout lays its text out as a Text of its style does: white space collapsed (the compiled
// Text's text), text transformed by its style and its runs.
func TestLayoutTextLaysOutAsATextDoes(t *testing.T) {
	probe := "a  b\tc\nd "
	nodes := renderedNodes(t, NewTestRenderer(func() Child {
		return Window(Props{"title": "t"},
			Text(Props{"id": "plain", "style": S{"fontSize": 16}}, probe),
			Text(Props{"id": "shout", "style": S{"fontSize": 16, "textTransform": "uppercase"}}, "one ", E("span", Props{"style": S{"textTransform": "capitalize"}}, "two three")))
	}))
	l := layoutOrSkip(t, probe, TextLayoutOptions{Style: S{"fontSize": 16}})
	if l.Text() != nodes["plain"]["text"] || len(l.Lines()) != 1 {
		t.Fatalf("laid out %q in %d lines, a Text shows %q", l.Text(), len(l.Lines()), nodes["plain"]["text"])
	}
	kept := layoutOrSkip(t, l.Text(), TextLayoutOptions{Style: S{"fontSize": 16, "whiteSpace": "pre"}})
	if l.Width() != kept.Width() {
		t.Fatalf("width %v, the collapsed text's %v", l.Width(), kept.Width())
	}
	shout := layoutOrSkip(t, "one two three", TextLayoutOptions{Style: S{"fontSize": 16, "textTransform": "uppercase"},
		Runs: []TextLayoutRun{{Start: 4, End: 13, Style: S{"textTransform": "capitalize"}}}})
	if shout.Text() != nodes["shout"]["text"] {
		t.Fatalf("transformed %q, a Text shows %q", shout.Text(), nodes["shout"]["text"])
	}
}

// A layout of more lines than the first answer holds asks for its summary again.
func TestLayoutTextReadsALongSummaryAgain(t *testing.T) {
	var b strings.Builder
	for i := range 1000 {
		if i > 0 {
			b.WriteByte('\n')
		}
		fmt.Fprintf(&b, "line %d", i)
	}
	text := b.String()
	l := layoutOrSkip(t, text, TextLayoutOptions{Style: S{"fontSize": 16, "whiteSpace": "pre"}})
	lines := l.Lines()
	if len(lines) != 1000 {
		t.Fatalf("%d lines", len(lines))
	}
	if last := lines[999]; last.Start != strings.LastIndex(text, "\n")+1 || last.End != len(text) || last.Top <= lines[998].Top {
		t.Fatalf("last line %+v", last)
	}
}

// Graphemes and words come from the layout, and tabs reach their stops.
func TestLayoutTextBoundariesAndTabStops(t *testing.T) {
	text := "e\u0301👍🏽 hello, world"
	l := layoutOrSkip(t, text, TextLayoutOptions{Style: S{"fontSize": 16, "whiteSpace": "pre"}})
	units := len(utf16.Encode([]rune(text)))
	if l.NextGrapheme(0) != 2 || l.NextGrapheme(2) != 6 || l.PreviousGrapheme(6) != 2 || l.PreviousGrapheme(4) != 2 || l.PreviousGrapheme(0) != 0 || l.NextGrapheme(units) != units {
		t.Fatal("grapheme boundaries")
	}
	hello := units - len("hello, world")
	if start, end := l.WordAt(hello + 2); start != hello || end != hello+5 {
		t.Fatalf("word %d-%d", start, end)
	}
	if start, end := l.WordAt(units); start != units-len("world") || end != units {
		t.Fatalf("last word %d-%d", start, end)
	}
	xOf := func(text string) float64 {
		// Stops every 8 spaces (the default tabSize): further than "abc".
		tabbed := layoutOrSkip(t, text, TextLayoutOptions{Style: S{"fontSize": 16, "whiteSpace": "pre"}})
		return tabbed.CaretRect(strings.Index(text, "X"), "").X
	}
	if short, long := xOf("a\tX"), xOf("abc\tX"); math.Abs(short-long) > 0.01 {
		t.Fatalf("tab stops %v and %v", short, long)
	}
}

// The app's fonts lay out its first view's layouts, and one made before follows them.
func TestLayoutsFollowTheAppsFonts(t *testing.T) {
	inter, err := filepath.Abs(filepath.Join("..", "..", "packages", "headless", "fonts", "InterVariable.ttf"))
	if _, statErr := os.Stat(inter); err != nil || statErr != nil {
		t.Skip("no Inter to register")
	}
	style := S{"fontSize": 16, "whiteSpace": "pre", "fontFamily": "Inter Variable"}
	before := layoutOrSkip(t, "Wide words", TextLayoutOptions{Style: style})
	fallback := before.Width()
	first := 0.0
	bridge := &answeringBridge{events: make(chan string, 4), answer: func(map[string]any) string { return "" }}
	bridge.events <- `{"type":"ready"}`
	bridge.events <- `{"type":"closed"}`
	a, err := startApp(func() Child {
		if first == 0 {
			l, err := LayoutText("Wide words", TextLayoutOptions{Style: style})
			if err != nil {
				t.Error(err)
			} else {
				first = l.Width()
				l.Free()
			}
		}
		return Window(Props{"title": "t"})
	}, Options{FontFaces: []string{inter}}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	if err := a.Run(); err != nil {
		t.Fatal(err)
	}
	if first == fallback {
		t.Fatalf("the first view laid out in the fallback font (%v)", fallback)
	}
	if before.Width() != first {
		t.Fatalf("the layout made before is %v, the first view's %v", before.Width(), first)
	}
}
