package tarve

import (
	"fmt"
	"reflect"
	"slices"
	"strings"
	"testing"
)

// Element pointer events reach their handlers with the pointer's details, a click from the
// keyboard has no pointer, and each wheel turn is answered: consumed when its handler called
// PreventDefault.
func TestPointerHandlersGetDetailsAndWheelTurnsAreAnswered(t *testing.T) {
	type call struct {
		kind  string
		event PointerEvent
	}
	var calls []call
	var wheels []float64
	record := func(kind string) func(PointerEvent) {
		return func(e PointerEvent) { calls = append(calls, call{kind, e}) }
	}
	view := func() Child {
		return Window(Props{"title": "t"},
			Pressable(Props{"id": "pad", "onClick": record("click"), "onPointerDown": record("down"), "onPointerUp": record("up"),
				"onPointerCancel": record("cancel"), "onDoubleClick": record("double")}, Text(nil, "pad")),
			View(Props{"id": "canvas", "onWheel": func(e *WheelEvent) {
				wheels = append(wheels, e.DeltaY)
				if e.DeltaY > 0 {
					e.PreventDefault()
				}
			}}))
	}
	detail := `"x":4,"y":5,"windowX":104,"windowY":205,"button":2,"clickCount":2,"pointerType":"pen","pressure":0.25,"tiltX":10,"tiltY":-5,"twist":90,"ctrlKey":true,"altKey":false,"shiftKey":true,"metaKey":false`
	bridge := &recordingBridge{scriptedBridge: scriptedBridge{events: []string{
		`{"type":"ready"}`,
		`{"type":"pointerDown","id":"pad",` + detail + `}`,
		`{"type":"pointerUp","id":"pad",` + detail + `}`,
		`{"type":"click","id":"pad",` + detail + `}`,
		`{"type":"doubleClick","id":"pad",` + detail + `}`,
		`{"type":"pointerCancel","id":"pad",` + detail + `}`,
		`{"type":"click","id":"pad"}`,
		`{"type":"wheel","id":"canvas","seq":1,"deltaX":0,"deltaY":40,` + detail + `}`,
		`{"type":"wheel","id":"canvas","seq":2,"deltaX":0,"deltaY":-40,` + detail + `}`,
		`{"type":"closed"}`,
	}}}
	a, err := startApp(view, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	if err := a.Run(); err != nil {
		t.Fatal(err)
	}
	pen := PointerEvent{X: 4, Y: 5, WindowX: 104, WindowY: 205, Button: 2, ClickCount: 2, PointerType: "pen",
		Pressure: 0.25, TiltX: 10, TiltY: -5, Twist: 90, CtrlKey: true, ShiftKey: true}
	want := []call{{"down", pen}, {"up", pen}, {"click", pen}, {"double", pen}, {"cancel", pen}, {"click", PointerEvent{}}}
	if !reflect.DeepEqual(calls, want) {
		t.Fatalf("calls %+v, want %+v", calls, want)
	}
	if !reflect.DeepEqual(wheels, []float64{40, -40}) {
		t.Fatalf("wheels %v, want [40 -40]", wheels)
	}
	for _, answer := range []string{`{"consumed":true,"seq":1,"type":"wheelResult"}`, `{"consumed":false,"seq":2,"type":"wheelResult"}`} {
		if !slices.Contains(bridge.sent, answer) {
			t.Fatalf("sent %q, want %s", bridge.sent, answer)
		}
	}
}

// A context event holding the built-in edit menu (its seq) is answered: prevented when the
// handler called PreventDefault. onContextMenu also takes func(Point), and a node with it
// asks native to hold the menu (pointerHandlers bit 8).
func TestContextMenuEventsAreAnsweredAndHandlersCanPreventTheEditMenu(t *testing.T) {
	var seen []string
	view := func() Child {
		return Window(Props{"title": "t"},
			Input(Props{"id": "own", "onContextMenu": func(e *ContextMenuEvent) {
				seen = append(seen, fmt.Sprintf("own %v,%v", e.X, e.Y))
				e.PreventDefault()
			}}),
			Input(Props{"id": "log", "onContextMenu": func(p Point) { seen = append(seen, fmt.Sprintf("log %v,%v", p.X, p.Y)) }}))
	}
	bridge := &recordingBridge{scriptedBridge: scriptedBridge{events: []string{
		`{"type":"ready"}`,
		`{"type":"context","id":"own","x":12,"y":30,"seq":1}`,
		`{"type":"context","id":"log","x":5,"y":6,"seq":2}`,
		`{"type":"context","id":"log","x":7,"y":8}`,
		`{"type":"closed"}`,
	}}}
	a, err := startApp(view, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	if err := a.Run(); err != nil {
		t.Fatal(err)
	}
	if want := []string{"own 12,30", "log 5,6", "log 7,8"}; !reflect.DeepEqual(seen, want) {
		t.Fatalf("seen %v, want %v", seen, want)
	}
	var answers []string
	for _, sent := range bridge.sent {
		if strings.Contains(sent, `"contextResult"`) {
			answers = append(answers, sent)
		}
	}
	if want := []string{`{"prevented":true,"seq":1,"type":"contextResult"}`, `{"prevented":false,"seq":2,"type":"contextResult"}`}; !reflect.DeepEqual(answers, want) {
		t.Fatalf("answers %q, want %q", answers, want)
	}
	doc := string(RenderDocument(view))
	if strings.Count(doc, `"pointerHandlers":8`) != 2 {
		t.Fatalf("both fields should carry the contextMenu bit: %s", doc)
	}
}

// A zero-argument onClick still runs on a click that carries the pointer's details.
func TestZeroArgumentOnClickStillRuns(t *testing.T) {
	clicks := 0
	view := func() Child {
		return Window(Props{"title": "t"}, Pressable(Props{"id": "pad", "onClick": func() { clicks++ }}, Text(nil, "pad")))
	}
	bridge := &recordingBridge{scriptedBridge: scriptedBridge{events: []string{
		`{"type":"ready"}`, `{"type":"click","id":"pad","clickCount":1,"pointerType":"mouse"}`, `{"type":"closed"}`,
	}}}
	a, err := startApp(view, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	if err := a.Run(); err != nil {
		t.Fatal(err)
	}
	if clicks != 1 {
		t.Fatalf("clicks = %d, want 1", clicks)
	}
}
