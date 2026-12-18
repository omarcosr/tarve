package tarve

import (
	"encoding/json"
	"math"
	"os"
	"path/filepath"
	"reflect"
	"strings"
	"testing"
	"time"
)

func framesOfType(t *testing.T, frames []string, kind string) []map[string]any {
	t.Helper()
	var out []map[string]any
	for _, frame := range frames {
		var command map[string]any
		if json.Unmarshal([]byte(frame), &command) == nil && command["type"] == kind {
			out = append(out, command)
		}
	}
	return out
}

// within is what ch gives, failing the test after 5 s instead of blocking until go test's timeout.
func within[T any](t *testing.T, what string, ch chan T) T {
	t.Helper()
	select {
	case v := <-ch:
		return v
	case <-time.After(5 * time.Second):
		t.Fatalf("%s: nothing after 5 s", what)
	}
	var zero T
	return zero
}

// answered runs call, which waits for native's answer, failing the test when none comes in 5 s.
func answered[T any](t *testing.T, what string, call func() (T, error)) (T, error) {
	t.Helper()
	type result struct {
		value T
		err   error
	}
	done := make(chan result, 1)
	go func() {
		value, err := call()
		done <- result{value, err}
	}()
	r := within(t, what, done)
	return r.value, r.err
}

func panicMessage(f func()) (message string) {
	defer func() { message, _ = recover().(string) }()
	f()
	return ""
}

// Two tray icons show side by side; each event (left, double and right click with the screen point,
// a menu choice, availability) reaches the handlers of the icon it names, and a removed icon hears
// nothing.
func TestTrayIconsAreSeparateAndRouteTheirOwnEvents(t *testing.T) {
	var log []string
	bridge := &recordingBridge{scriptedBridge: scriptedBridge{events: []string{
		`{"type":"ready"}`,
		`{"type":"tray","action":"click","tray":"player","x":10,"y":20}`,
		`{"type":"tray","action":"rightClick"}`,
		`{"type":"tray","action":"doubleClick","tray":"player"}`,
		`{"type":"tray","action":"click","tray":"extra"}`,
		`{"type":"trayMenu","id":"quit"}`,
		`{"type":"trayMenu","id":"next","tray":"player"}`,
		`{"type":"trayAvailability","tray":"player","supported":true,"available":false,"reason":"no host"}`,
		`{"type":"closed"}`,
	}}}
	view := func() Child { return Window(Props{"title": "t"}, Text(nil, "hi")) }
	a, err := startApp(view, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	point := func(name string) func(TrayPointer) {
		return func(p TrayPointer) {
			if p.HasPoint {
				log = append(log, name+" "+p.Tray+" "+jsonString(p.X)+","+jsonString(p.Y))
			} else {
				log = append(log, name+" "+p.Tray)
			}
		}
	}
	main := a.TrayIcon(TrayOptions{
		OnRightClick: point("right"),
		Menu:         []TrayMenuItem{{ID: "quit", Label: "Quit", OnSelect: func() { log = append(log, "quit") }}},
	})
	player := a.TrayIcon(TrayOptions{
		ID: "player", OnClick: func() { log = append(log, "plain click") }, OnClickAt: point("click"), OnDoubleClickAt: point("double"),
		OnMenu:         func(id string) { log = append(log, "menu "+id) },
		OnAvailability: func(s TrayAvailability) { log = append(log, "available "+jsonString(s.Available)+" "+s.Reason) },
		Menu:           []TrayMenuItem{{ID: "next", Label: "Next"}, {Role: "edit"}},
	})
	a.TrayIcon(TrayOptions{ID: "extra", OnClick: func() { log = append(log, "extra click") }}).Remove()
	removed := framesOfType(t, bridge.sent, "tray")
	if last := removed[len(removed)-1]; last["id"] != "extra" || last["tray"] != nil {
		t.Fatalf("removing the extra icon sends %v", last)
	}
	if err := a.Run(); err != nil {
		t.Fatal(err)
	}
	want := []string{"plain click", "click player 10,20", "right tray", "double player", "quit", "menu next", "available false no host"}
	if !reflect.DeepEqual(log, want) {
		t.Fatalf("log %q\nwant %q", log, want)
	}
	trays := framesOfType(t, bridge.sent, "tray")
	if trays[0]["id"] != nil || trays[1]["id"] != "player" {
		t.Fatalf("tray commands %v: the default icon goes without an id, the other with its own", trays)
	}
	menu := trays[1]["tray"].(map[string]any)["menu"].([]any)
	if !reflect.DeepEqual(menu[1], map[string]any{"role": "edit"}) {
		t.Fatalf("the Edit role goes to native as a role: %v", menu)
	}
	if player.Availability() == nil || player.Availability().Reason != "no host" || main.Availability() != nil {
		t.Fatalf("availability is per icon: player %v, main %v", player.Availability(), main.Availability())
	}
}

// Code written for the first tray API compiles and runs as it did: Tray takes the options and
// returns nothing, OnClick and OnDoubleClick take no argument; a Tray call that keeps the icon does
// not read or send it again.
func TestTrayKeepsItsShapeAndSendsTheIconOnlyWhenItChanges(t *testing.T) {
	png := []byte{0x89, 'P', 'N', 'G', 0, 1, 2, 3}
	icon := filepath.Join(t.TempDir(), "icon.png")
	if err := os.WriteFile(icon, png, 0o644); err != nil {
		t.Fatal(err)
	}
	bridge := &bytesBridge{recordingBridge: recordingBridge{scriptedBridge: scriptedBridge{events: []string{
		`{"type":"ready"}`, `{"type":"tray","action":"click","x":1,"y":2}`, `{"type":"tray","action":"doubleClick"}`, `{"type":"closed"}`,
	}}}}
	a, err := startApp(func() Child { return Window(Props{"title": "t"}, Text(nil, "hi")) }, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	shown := 0
	toggle := func() { shown++ }
	var show func(TrayOptions) = a.Tray
	show(TrayOptions{Icon: icon, Tooltip: "a", OnClick: toggle, OnDoubleClick: toggle})
	show(TrayOptions{Icon: icon, Tooltip: "b", OnClick: toggle, OnDoubleClick: toggle})
	if err := a.Run(); err != nil {
		t.Fatal(err)
	}
	if shown != 2 {
		t.Fatalf("OnClick and OnDoubleClick ran %d times, want 2", shown)
	}
	trays := framesOfType(t, bridge.sent, "tray")
	if len(bridge.put) != 1 || trays[0]["tray"].(map[string]any)["iconData"] == nil {
		t.Fatalf("the first Tray sends the icon once: put %d, %v", len(bridge.put), trays[0])
	}
	if second := trays[1]["tray"].(map[string]any); second["iconData"] != nil || second["tooltip"] != "b" {
		t.Fatalf("a Tray with the same icon sends no icon: %v", second)
	}
}

func jsonString(v any) string {
	b, _ := json.Marshal(v)
	return string(b)
}

// Radio groups, accelerators and Edit roles go to native as the TypeScript API sends them (an empty
// role label is the system's); an unknown role and a duplicate id are refused.
func TestMenuItemsCarryRadioGroupsAcceleratorsAndRoles(t *testing.T) {
	yes := true
	handlers := map[string]func(){}
	menu, err := convertMenu([]TrayMenuItem{
		{ID: "s", Label: "Small", Radio: "size"},
		{ID: "l", Label: "Large", Radio: "size", Checked: &yes},
		{ID: "save", Label: "&Save", Accelerator: "Ctrl+S", OnSelect: func() {}},
		{Separator: true},
		{Role: "copy", Label: "Copy text"},
		{Role: "paste", Label: ""},
	}, handlers, map[string]bool{}, "popup", nil)
	if err != nil {
		t.Fatal(err)
	}
	want := []any{
		S{"id": "s", "label": "Small", "radio": "size"},
		S{"id": "l", "label": "Large", "radio": "size", "checked": true},
		S{"id": "save", "label": "&Save", "accelerator": "Ctrl+S"},
		S{"separator": true},
		S{"role": "copy", "label": "Copy text"},
		S{"role": "paste"},
	}
	if !reflect.DeepEqual(menu, want) {
		t.Fatalf("menu %v\nwant %v", menu, want)
	}
	if handlers["save"] == nil || len(handlers) != 1 {
		t.Fatalf("handlers %v", handlers)
	}
	if _, err := convertMenu([]TrayMenuItem{{Role: "print"}}, map[string]func(){}, map[string]bool{}, "popup", nil); err == nil || err.Error() != `tarve: unknown popup menu item role "print"` {
		t.Fatalf("an unknown role: %v", err)
	}
	nested := []TrayMenuItem{{ID: "a", Label: "A"}, {Label: "More", Items: []TrayMenuItem{{ID: "a", Label: "A again"}}}}
	if _, err := convertMenu(nested, map[string]func(){}, map[string]bool{}, "popup", nil); err == nil || err.Error() != "tarve: duplicate popup menu id a" {
		t.Fatalf("a duplicate id in a submenu: %v", err)
	}
}

// PopupMenu sends the menu where it opens and returns the item chosen, running its OnSelect on the
// app's goroutine; a dismissed menu returns "" and native's error comes back as one, as do a point
// that is not finite and a duplicate id, which send nothing.
func TestPopupMenuReturnsTheChosenItemAndRunsItsHandler(t *testing.T) {
	answers := []string{`"id":"open","supported":true`, `"id":null,"supported":true`, `"id":null,"supported":false,"error":"popup menus are not supported on macos"`}
	bridge := &answeringBridge{events: make(chan string, 8), answer: func(c map[string]any) string {
		if c["type"] != "popupMenu" {
			return ""
		}
		id, _ := c["requestId"].(string)
		next := answers[0]
		answers = answers[1:]
		return `{"type":"popupMenu","requestId":"` + id + `",` + next + `}`
	}}
	bridge.events <- `{"type":"ready"}`
	a, err := startApp(func() Child { return Window(Props{"title": "p"}, Text(nil, "hi")) }, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	go a.Run()
	within(t, "ready", a.ready)
	opened := make(chan struct{})
	items := []MenuItem{{ID: "open", Label: "Open", OnSelect: func() { close(opened) }}, {Role: "edit"}}
	popup := func(items []MenuItem, at *Point) (string, error) {
		return answered(t, "PopupMenu's answer", func() (string, error) { return a.PopupMenu(items, at) })
	}
	if id, err := popup(items, &Point{X: 12, Y: 34}); err != nil || id != "open" {
		t.Fatalf("PopupMenu = %q, %v", id, err)
	}
	within(t, "the chosen item's OnSelect", opened)
	if id, err := popup(items, nil); err != nil || id != "" {
		t.Fatalf("a dismissed menu = %q, %v", id, err)
	}
	if _, err := popup(items, nil); err == nil || err.Error() != "popup menus are not supported on macos" {
		t.Fatalf("an unsupported platform's answer = %v", err)
	}
	if _, err := popup(items, &Point{X: math.NaN(), Y: 1}); err == nil || !strings.Contains(err.Error(), "finite") {
		t.Fatalf("a point that is not finite = %v", err)
	}
	if _, err := popup([]MenuItem{{ID: "a", Label: "A"}, {ID: "a", Label: "B"}}, nil); err == nil || err.Error() != "tarve: duplicate popup menu id a" {
		t.Fatalf("a duplicate id = %v", err)
	}
	bridge.mu.Lock()
	sent := framesOfType(t, bridge.sent, "popupMenu")
	bridge.mu.Unlock()
	if len(sent) != 3 {
		t.Fatalf("%d popup menus sent, want the 3 answered", len(sent))
	}
	if sent[0]["x"] != 12.0 || sent[0]["y"] != 34.0 {
		t.Fatalf("the first menu opens at its point: %v", sent[0])
	}
	if _, ok := sent[1]["x"]; ok {
		t.Fatalf("a menu without a point opens at the pointer: %v", sent[1])
	}
}

// Rect answers the icon's screen rectangle, or why there is none.
func TestTrayRectAnswersTheRectangleOrWhyNot(t *testing.T) {
	bridge := &answeringBridge{events: make(chan string, 8), answer: func(c map[string]any) string {
		if c["type"] != "trayRect" {
			return ""
		}
		id, _ := c["requestId"].(string)
		if c["id"] == "player" {
			return `{"type":"trayRect","requestId":"` + id + `","tray":"player","supported":false,"error":"no rect here"}`
		}
		return `{"type":"trayRect","requestId":"` + id + `","tray":"tray","supported":true,"x":1800,"y":1040,"width":24,"height":40}`
	}}
	bridge.events <- `{"type":"ready"}`
	a, err := startApp(func() Child { return Window(Props{"title": "p"}, Text(nil, "hi")) }, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	main := a.TrayIcon(TrayOptions{Tooltip: "main"})
	player := a.TrayIcon(TrayOptions{ID: "player"})
	go a.Run()
	within(t, "ready", a.ready)
	rect, err := answered(t, "the main icon's rect", main.Rect)
	if err != nil || rect != (TrayIconRect{Supported: true, Known: true, X: 1800, Y: 1040, Width: 24, Height: 40}) {
		t.Fatalf("rect %+v, %v", rect, err)
	}
	rect, err = answered(t, "the player icon's rect", player.Rect)
	if err != nil || rect != (TrayIconRect{Reason: "no rect here"}) {
		t.Fatalf("unsupported rect %+v, %v", rect, err)
	}
}

// The native menu bar (MenuBarOptions{Native: true}) runs an item's OnSelect on its menu event and
// on its accelerator, as the TypeScript menuBar does: a disabled item's accelerator does nothing, a
// replaced bar's hotkeys go, and an accelerator that is not a shortcut or a duplicate id is refused.
// EditAction sends the action and refuses an unknown one.
func TestMenuBarItemsRunAndEditActionsGoToNative(t *testing.T) {
	ran := 0
	bridge := &recordingBridge{scriptedBridge: scriptedBridge{events: []string{
		`{"type":"ready"}`, `{"type":"menu","id":"save"}`, `{"type":"shortcut","shortcut":"Ctrl+S"}`, `{"type":"shortcut","shortcut":"Ctrl+D"}`, `{"type":"closed"}`,
	}}}
	a, err := startApp(func() Child { return Window(Props{"title": "m"}, Text(nil, "hi")) }, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	bar := []MenuBarItem{{Label: "&File", Items: []MenuBarItem{
		{ID: "save", Label: "&Save", Accelerator: "ctrl+s", OnSelect: func() { ran++ }},
		{ID: "off", Label: "Off", Accelerator: "Ctrl+D", Disabled: true, OnSelect: func() { ran += 100 }},
		{Label: "Close"},
	}}, {Role: "edit"}}
	native := MenuBarOptions{Native: true}
	a.MenuBar(bar, native)
	a.MenuBar(bar, native)
	if err := a.EditAction("paste"); err != nil {
		t.Fatal(err)
	}
	if a.EditAction("edit") == nil || a.EditAction("print") == nil {
		t.Fatal("only edit actions are taken")
	}
	if err := a.Run(); err != nil {
		t.Fatal(err)
	}
	if ran != 2 {
		t.Fatalf("Save ran %d times (or Off ran), want once from the menu and once from Ctrl+S", ran)
	}
	edits := framesOfType(t, bridge.sent, "editAction")
	if len(edits) != 1 || edits[0]["action"] != "paste" {
		t.Fatalf("edit actions sent %v", edits)
	}
	bars := framesOfType(t, bridge.sent, "menuBar")
	menu := bars[0]["menu"].([]any)
	file := menu[0].(map[string]any)["items"].([]any)
	if !reflect.DeepEqual(menu[1], map[string]any{"role": "edit"}) || file[2].(map[string]any)["id"] != "menu-1" {
		t.Fatalf("menu bar %v: the Edit role goes as a role, an item without an id gets menu-1", menu)
	}
	// An app that has not ended refuses them (once it has, MenuBar does nothing, as app.menuBar).
	b, err := startApp(func() Child { return Window(Props{"title": "m"}) }, Options{}, &recordingBridge{})
	if err != nil {
		t.Fatal(err)
	}
	if message := panicMessage(func() {
		b.MenuBar([]MenuBarItem{{ID: "x", Label: "X", Accelerator: "Ctrl+", OnSelect: func() {}}}, native)
	}); message != "tarve: invalid hotkey: Ctrl+" {
		t.Fatalf("an accelerator that is not a shortcut: %q", message)
	}
	if message := panicMessage(func() { b.MenuBar([]MenuBarItem{{ID: "a", Label: "A"}, {ID: "a", Label: "B"}}, native) }); message != `tarve: duplicate menu id "a"` {
		t.Fatalf("a duplicate id: %q", message)
	}
}

// A drawn menu bar shows an Edit role as an Edit menu whose items run the edit action on the
// focused field from their menu event, without hotkeys of their own, as the TypeScript menuBar
// draws it; the bar's other accelerators stay hotkeys.
func TestDrawnMenuBarRunsEditRolesWithoutTheirHotkeys(t *testing.T) {
	quit := 0
	bridge := &recordingBridge{scriptedBridge: scriptedBridge{events: []string{
		// menu-5 is Paste: Undo, Redo, Cut, Copy and Paste get menu-1… in order.
		`{"type":"ready"}`, `{"type":"menu","id":"menu-5"}`, `{"type":"shortcut","shortcut":"Ctrl+V"}`, `{"type":"shortcut","shortcut":"Ctrl+Q"}`, `{"type":"closed"}`,
	}}}
	a, err := startApp(func() Child { return Window(Props{"title": "m"}) }, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	a.MenuBar([]MenuBarItem{{Label: "&File", Items: []MenuBarItem{{ID: "quit", Label: "Quit", Accelerator: "Ctrl+Q", OnSelect: func() { quit++ }}}}, {Role: "edit"}})
	if err := a.Run(); err != nil {
		t.Fatal(err)
	}
	edits := framesOfType(t, bridge.sent, "editAction")
	if quit != 1 || len(edits) != 1 || edits[0]["action"] != "paste" {
		t.Fatalf("Quit ran %d times, edit actions %v; want Quit once and one paste", quit, edits)
	}
	if bars := framesOfType(t, bridge.sent, "menuBar"); len(bars) != 0 {
		t.Fatalf("a drawn bar sent %v", bars)
	}
}
