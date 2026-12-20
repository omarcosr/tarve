package tarve

import (
	"reflect"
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

// NavigateFocus sends navigateFocus with its action, as app.navigateFocus does, and refuses an
// action the protocol has none of.
func TestNavigateFocusSendsTheAction(t *testing.T) {
	a, bridge := liveApp(t, func() Child { return Window(Props{"title": "t"}, Input(Props{"id": "name"})) }, Options{}, nil)
	onApp(t, a, func() {
		a.NavigateFocus(FocusDown)
		a.NavigateFocus(FocusActivate)
		a.Flush()
	})
	var actions []any
	for _, command := range sentOfType(bridge, "navigateFocus") {
		actions = append(actions, command["action"])
	}
	if want := []any{"down", "activate"}; !reflect.DeepEqual(actions, want) {
		t.Fatalf("navigateFocus actions %v, want %v", actions, want)
	}
	defer func() {
		if recover() == nil {
			t.Fatal("NavigateFocus took an unknown action")
		}
	}()
	a.NavigateFocus("sideways")
}

// Escape goes to a focused field's own onEscape before an open overlay's; a field's onEscape is
// never taken for an overlay's close, so an Escape outside it with no overlay goes to OnBack.
func TestEscapeRoutesToTheFocusedFieldThenTheOverlayThenOnBack(t *testing.T) {
	ran := make(chan string, 8)
	overlay := true
	a, bridge := liveApp(t, func() Child {
		kids := []Child{
			Input(Props{"id": "search", "onEscape": func() { ran <- "search" }}),
			Input(Props{"id": "plain"}),
		}
		if overlay {
			kids = append(kids, Pressable(Props{"id": "sheet", "onEscape": func() { ran <- "sheet" }}, Text(nil, "x")))
		}
		return Window(Props{"title": "t"}, kids...)
	}, Options{}, nil)
	onApp(t, a, func() { a.OnBack(func() bool { ran <- "back"; return true }, BackOptions{Escape: true}) })
	var got []string
	escape := func(event string) {
		bridge.events <- event
		got = append(got, receive(t, ran, "escape handler"))
	}
	escape(`{"type":"escape","target":"search"}`)
	escape(`{"type":"escape","target":"plain"}`)
	onApp(t, a, func() {
		overlay = false
		a.Update()
	})
	escape(`{"type":"escape"}`)
	if want := []string{"search", "sheet", "back"}; !reflect.DeepEqual(got, want) {
		t.Fatalf("escape ran %v, want %v", got, want)
	}
}

// An autoFocus control is focused when a commit adds it, the last one when several come at once,
// and not again while it stays in the tree.
func TestAutoFocusFocusesWhatACommitAdds(t *testing.T) {
	more := false
	a, bridge := liveApp(t, func() Child {
		kids := []Child{Input(Props{"id": "name", "autoFocus": true})}
		if more {
			kids = append(kids, Input(Props{"id": "first", "autoFocus": true}), Input(Props{"id": "second", "autoFocus": true}))
		}
		return Window(Props{"title": "t"}, kids...)
	}, Options{}, nil)
	render := func(next bool) {
		onApp(t, a, func() {
			more = next
			a.Update()
			a.Flush()
		})
	}
	render(true)
	render(true)
	render(false)
	render(true)
	var focused []string
	for _, command := range sentOfType(bridge, "focus") {
		focused = append(focused, command["id"].(string))
	}
	if want := []string{"name", "second", "second"}; !reflect.DeepEqual(focused, want) {
		t.Fatalf("focus commands for %v, want %v", focused, want)
	}
}

// A component's focus request from the handler behind a commit wins over the autoFocus control
// that commit adds: one focus command goes, to the requested node (app.ts syncAutoFocus).
func TestAFocusRequestWinsOverTheAutoFocusItsCommitAdds(t *testing.T) {
	show := false
	clicked := make(chan struct{}, 1)
	var app *App
	a, bridge := liveApp(t, func() Child {
		kids := []Child{Input(Props{"id": "other"}), Pressable(Props{"id": "btn", "onClick": func() {
			show = true
			app.Update()
			focusLater(app.scope)("other")
			clicked <- struct{}{}
		}}, Text(nil, "x"))}
		if show {
			kids = append(kids, Input(Props{"id": "name", "autoFocus": true}))
		}
		return Window(Props{"title": "t"}, kids...)
	}, Options{}, nil)
	onApp(t, a, func() { app = a })
	bridge.events <- `{"type":"click","id":"btn"}`
	receive(t, clicked, "click")
	onApp(t, a, func() {})
	var ids []any
	for _, c := range sentOfType(bridge, "focus") {
		ids = append(ids, c["id"])
	}
	if !reflect.DeepEqual(ids, []any{"other"}) {
		t.Fatalf("focus commands for %v, want only [other]", ids)
	}
}

// Two apps running at once each send their components' focus requests to their own window
// (go test -race: no render state is shared between them).
func TestTwoAppsAtOnceFocusTheirOwnNodes(t *testing.T) {
	type running struct {
		app    *App
		bridge *answeringBridge
		prefix string
		done   chan struct{}
	}
	var apps []running
	for _, prefix := range []string{"a", "b"} {
		nodes := []TreeNode{{ID: prefix + "-parent", Label: "P", Children: []TreeNode{{ID: prefix + "-child", Label: "C"}}}}
		done := make(chan struct{}, 1)
		a, bridge := liveApp(t, func() Child {
			return Window(Props{"title": prefix}, TreeView(Props{"id": "tree", "nodes": nodes, "expandedIds": []string{prefix + "-parent"}}),
				Pressable(Props{"id": "done", "onClick": func() { done <- struct{}{} }}, Text(nil, "x")))
		}, Options{}, nil)
		apps = append(apps, running{a, bridge, prefix, done})
	}
	for range 50 {
		for _, r := range apps {
			r.bridge.events <- `{"type":"key","id":"tree-node-` + r.prefix + `-child","key":"ArrowLeft"}`
		}
	}
	for _, r := range apps {
		r.bridge.events <- `{"type":"click","id":"done"}`
		receive(t, r.done, "the last event of app "+r.prefix)
		onApp(t, r.app, func() {})
		focused := sentOfType(r.bridge, "focus")
		if len(focused) == 0 {
			t.Fatalf("app %s sent no focus command", r.prefix)
		}
		for _, c := range focused {
			if c["id"] != "tree-node-"+r.prefix+"-parent" {
				t.Fatalf("app %s focused %v", r.prefix, c["id"])
			}
		}
	}
}

// focusEnter/focusLeave reach a container's onFocusEnter/onFocusLeave with the nodes on either side of
// the move, and Focus with PreventScroll sends it.
func TestFocusWithinEventsAndFocusPreventScroll(t *testing.T) {
	var app *App
	var entered, left []FocusWithinEvent
	view := func() Child {
		return Window(Props{"title": "t"},
			Column(Props{"id": "form",
				"onFocusEnter": func(e FocusWithinEvent) {
					entered = append(entered, e)
					app.Focus("name", FocusOptions{PreventScroll: true})
				},
				"onFocusLeave": func(e FocusWithinEvent) { left = append(left, e) }},
				Input(Props{"id": "name"})),
			Input(Props{"id": "other"}))
	}
	bridge := &recordingBridge{scriptedBridge: scriptedBridge{events: []string{
		`{"type":"ready"}`,
		`{"type":"focusEnter","id":"form","target":"name","relatedTarget":null}`,
		`{"type":"focusLeave","id":"form","target":"name","relatedTarget":"other"}`,
		`{"type":"closed"}`,
	}}}
	a, err := startApp(view, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	app = a
	if err := a.Run(); err != nil {
		t.Fatal(err)
	}
	if len(entered) != 1 || entered[0].Target != "name" || entered[0].RelatedTarget != nil {
		t.Fatalf("onFocusEnter got %+v", entered)
	}
	if len(left) != 1 || left[0].Target != "name" || left[0].RelatedTarget == nil || *left[0].RelatedTarget != "other" {
		t.Fatalf("onFocusLeave got %+v", left)
	}
	sent := false
	for _, frame := range bridge.sent {
		sent = sent || (strings.Contains(frame, `"type":"focus"`) && strings.Contains(frame, `"preventScroll":true`))
	}
	if !sent {
		t.Fatalf("no focus command with preventScroll in %q", bridge.sent)
	}
}
