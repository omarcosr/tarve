package tarve

import (
	"slices"
	"strings"
	"testing"
)

// renderRun runs the view view makes for app until native closes it after events, and returns
// the times the view rendered after ready and what the app sent.
func renderRun(t *testing.T, options Options, view func(app **App, renders *int) func() Child, events ...string) (int, []string) {
	t.Helper()
	var app *App
	renders := 0
	bridge := &recordingBridge{scriptedBridge: scriptedBridge{events: append(append([]string{`{"type":"ready"}`}, events...), `{"type":"closed"}`)}}
	a, err := startApp(view(&app, &renders), options, bridge)
	if err != nil {
		t.Fatal(err)
	}
	app = a
	started := renders
	if err := a.Run(); err != nil {
		t.Fatal(err)
	}
	return renders - started, bridge.sent
}

func noRender() Options { return Options{NoRenderAfterHandlers: true} }

func hoverIcon(_ **App, renders *int) func() Child {
	return func() Child {
		*renders++
		return Window(Props{"title": "t"}, Pressable(Props{"id": "icon", "onHover": func(bool) {}, "onClick": func() {}}, Text(nil, "icon")))
	}
}

// renderAfterHandlers: false: a hover or click whose handler changed nothing runs the view no more.
func TestNoRenderAfterHandlersSkipsAHandlerThatChangedNothing(t *testing.T) {
	events := []string{`{"type":"hover","id":"icon","entered":true}`, `{"type":"hover","id":"icon","entered":false}`, `{"type":"click","id":"icon"}`}
	if renders, sent := renderRun(t, noRender(), hoverIcon, events...); renders != 0 || len(sent) != 1 || sent[0] != emptyPatchFrame {
		t.Fatalf("with NoRenderAfterHandlers: %d renders, sent %q; want none and the ready answer alone", renders, sent)
	}
	if renders, _ := renderRun(t, Options{}, hoverIcon, events...); renders != 3 {
		t.Fatalf("by default: %d renders, want one per handler", renders)
	}
}

// What a handler changes and says so with Update renders once.
func TestNoRenderAfterHandlersRendersAnUpdateOnce(t *testing.T) {
	count := 0
	view := func(app **App, renders *int) func() Child {
		return func() Child {
			*renders++
			return Window(Props{"title": "t"}, Pressable(Props{"id": "add", "onClick": func() { count += 2; (*app).Update(); (*app).Update() }},
				Text(nil, "count "+strings.Repeat("I", count))))
		}
	}
	renders, sent := renderRun(t, noRender(), view, `{"type":"click","id":"add"}`)
	if renders != 1 || !strings.Contains(strings.Join(sent, "\n"), "count II") {
		t.Fatalf("%d renders, sent %q; want one render showing the count", renders, sent)
	}
}

// A text field's edit still renders: the controlled field shows what its handler kept.
func TestNoRenderAfterHandlersKeepsControlledInputs(t *testing.T) {
	text := "a"
	view := func(_ **App, renders *int) func() Child {
		return func() Child {
			*renders++
			return Window(Props{"title": "t"}, Input(Props{"id": "field", "value": text, "onChange": func(value string) { text = strings.ToUpper(value) }}))
		}
	}
	_, sent := renderRun(t, noRender(), view, `{"type":"change","id":"field","value":"ab"}`)
	if text != "AB" || !strings.Contains(strings.Join(sent, "\n"), `"AB"`) {
		t.Fatalf("text %q, sent %q; want the field set to the value its handler kept", text, sent)
	}
}

// A built-in control's own state (an uncontrolled Select) and a focus a component asks for still render.
func TestNoRenderAfterHandlersRendersBuiltInStateAndFocusRequests(t *testing.T) {
	selectView := func(_ **App, renders *int) func() Child {
		return func() Child {
			*renders++
			return Window(Props{"title": "t"}, Select(Props{"id": "fruit", "options": []SelectOption{{Value: "apple", Label: "Apple"}, {Value: "pear", Label: "Pear"}}}))
		}
	}
	if renders, sent := renderRun(t, noRender(), selectView, `{"type":"click","id":"fruit-trigger"}`); renders != 1 || !strings.Contains(strings.Join(sent, "\n"), "Pear") {
		t.Fatalf("Select: %d renders, sent %q; want it open", renders, sent)
	}
	focusView := func(app **App, renders *int) func() Child {
		return func() Child {
			*renders++
			return Window(Props{"title": "t"},
				Pressable(Props{"id": "first", "onClick": func() { focusLater((*app).scope)("second") }}, Text(nil, "first")),
				Pressable(Props{"id": "second", "focusable": true}, Text(nil, "second")))
		}
	}
	if _, sent := renderRun(t, noRender(), focusView, `{"type":"click","id":"first"}`); !strings.Contains(strings.Join(sent, "\n"), `{"id":"second","type":"focus"}`) {
		t.Fatalf("focus request: sent %q", sent)
	}
}

// A held input whose handler changed nothing is answered with an empty patch; a hotkey renders no more.
func TestNoRenderAfterHandlersAnswersHeldInputsAndSkipsHotkeys(t *testing.T) {
	if renders, sent := renderRun(t, noRender(), hoverIcon, `{"type":"click","id":"icon","held":true}`); renders != 0 || len(sent) != 2 || sent[1] != emptyPatchFrame {
		t.Fatalf("held click: %d renders, sent %q; want an empty patch", renders, sent)
	}
	pressed, renders := 0, 0
	bridge := &recordingBridge{scriptedBridge: scriptedBridge{events: []string{`{"type":"ready"}`, `{"type":"shortcut","shortcut":"Ctrl+K"}`, `{"type":"closed"}`}}}
	a, err := startApp(func() Child { renders++; return Window(Props{"title": "t"}, Text(nil, "x")) }, noRender(), bridge)
	if err != nil {
		t.Fatal(err)
	}
	a.RegisterHotkey("Ctrl+K", func() { pressed++ })
	started := renders
	if err := a.Run(); err != nil {
		t.Fatal(err)
	}
	if pressed != 1 || renders != started {
		t.Fatalf("hotkey: pressed %d, %d renders; want it run without a render", pressed, renders-started)
	}
}

// F10 closes the drawn menu bar's open menu, which a click on it then opens again.
func TestNoRenderAfterHandlersClosesTheMenuBarOnF10(t *testing.T) {
	menu := appMenuBarID + "-content-0"
	click := `{"type":"click","id":"` + appMenuBarID + `-menu-0"}`
	bridge := &recordingBridge{scriptedBridge: scriptedBridge{events: []string{`{"type":"ready"}`, click, `{"type":"shortcut","shortcut":"F10"}`, click, `{"type":"closed"}`}}}
	a, err := startApp(func() Child { return Window(Props{"title": "t"}, Text(nil, "x")) }, noRender(), bridge)
	if err != nil {
		t.Fatal(err)
	}
	a.MenuBar([]MenuBarItem{{Label: "&File", Items: []MenuBarItem{{ID: "open", Label: "&Open"}}}})
	if err := a.Run(); err != nil {
		t.Fatal(err)
	}
	// Whether each frame naming the menu shows it (else removes it).
	var shown []bool
	for _, frame := range bridge.sent {
		if strings.Contains(frame, `"`+menu+`"`) {
			shown = append(shown, !strings.Contains(frame, `{"type":"remove","id":"`+menu+`"}`))
		}
	}
	if !slices.Equal(shown, []bool{true, false, true}) {
		t.Fatalf("the menu shown %v by click, F10, click; want open, closed, open", shown)
	}
}

// A window opened with OpenWindow takes the opener's NoRenderAfterHandlers unless its own options
// say: a hover whose handler changed nothing renders the first window no more, the second again.
func TestOpenWindowTakesNoRenderAfterHandlers(t *testing.T) {
	a, bridge := liveApp(t, func() Child { return Window(Props{"title": "main"}) }, noRender(), nil)
	hovered := make(chan string, 2)
	// Read and written on the app's goroutine only.
	renders := map[string]int{}
	view := func(id string) func() Child {
		return func() Child {
			renders[id]++
			return Window(Props{"title": id}, Pressable(Props{"id": "tip", "onHover": func(bool) { hovered <- id }}, Text(nil, "tip")))
		}
	}
	no := false
	onApp(t, a, func() {
		if _, err := a.OpenWindow(view("inherited"), OpenWindowOptions{ID: "inherited"}); err != nil {
			t.Error(err)
		}
		if _, err := a.OpenWindow(view("own"), OpenWindowOptions{ID: "own", NoRenderAfterHandlers: &no}); err != nil {
			t.Error(err)
		}
	})
	after := map[string]int{}
	for _, id := range []string{"inherited", "own"} {
		var before int
		onApp(t, a, func() { before = renders[id] })
		bridge.events <- `{"type":"hover","id":"tip","entered":true,"window":"` + id + `"}`
		receive(t, hovered, id+" hover")
		// Posted after the handler ran: it runs once the event's render did.
		onApp(t, a, func() { after[id] = renders[id] - before })
	}
	if after["inherited"] != 0 || after["own"] != 1 {
		t.Fatalf("renders after a hover %v; want none in the window taking the opener's, one in the other", after)
	}
}
