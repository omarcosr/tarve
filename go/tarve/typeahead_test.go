package tarve

import (
	"fmt"
	"strings"
	"testing"
	"time"
)

// focusGateBridge holds its last event, closed, until the focus on last is sent (5 s at most): a
// focus that follows a render reaches native in a later turn of the event loop.
type focusGateBridge struct {
	recordingBridge
	last string
	seen chan struct{}
}

func (b *focusGateBridge) send(frame []byte) error {
	if strings.Contains(string(frame), `"type":"focus"`) && strings.Contains(string(frame), `"id":"`+b.last+`"`) {
		select {
		case <-b.seen:
		default:
			close(b.seen)
		}
	}
	return b.recordingBridge.send(frame)
}

func (b *focusGateBridge) wait(buf []byte) ([]byte, []byte, error) {
	if len(b.events) == 1 {
		select {
		case <-b.seen:
		case <-time.After(5 * time.Second):
		}
	}
	return b.recordingBridge.wait(buf)
}

// TypeAheadMatch finds what the TypeScript typeAheadMatch finds: the next item a string starts,
// ignoring case and diacritics, one character cycling, a longer string staying, wrapping, skipping
// items without a name.
func TestTypeAheadMatchFollowsTheAPG(t *testing.T) {
	names := []string{"Apple", "Émile", "banana", "Eel", "eagle", "Cherry"}
	label := func(i int) string { return names[i] }
	cases := []struct {
		query string
		from  int
		want  int
	}{
		{"b", -1, 2}, {"EMI", -1, 1}, {"ÉEL", 0, 3}, {"x", 0, -1},
		{"e", 1, 3}, {"ee", 3, 4}, {"eee", 4, 1},
		{"ea", 4, 4}, {"ch", 4, 5}, {"ap", 5, 0},
		{"e\u0301mi", -1, 1},
	}
	for _, c := range cases {
		if got := TypeAheadMatch(c.query, len(names), label, c.from); got != c.want {
			t.Errorf("TypeAheadMatch(%q, from %d) = %d, want %d", c.query, c.from, got, c.want)
		}
	}
	skip := func(i int) string {
		if i == 1 {
			return ""
		}
		return names[i]
	}
	if got := TypeAheadMatch("e", len(names), skip, 0); got != 3 {
		t.Errorf("a disabled item is skipped: got %d", got)
	}
	if got := TypeAheadMatch("a", 0, label, -1); got != -1 {
		t.Errorf("no items: got %d", got)
	}
}

// Names fold as the TypeScript foldName folds them (the expected folds are its output), letters
// newer than Go's own Unicode tables included.
func TestFoldNameFollowsJavaScript(t *testing.T) {
	cases := []struct{ name, want string }{
		{"\uA7DC", "\u019B"}, {"\uA7DD", "\u0277"}, {"\uAB6C", "\uAB4B"}, {"\U0001DF4A", "\U0001DF4B"},
		{"ΟΔΟΣ", "οδοσ"}, {"Émile", "emile"}, {"\u1100\u1161", "\uAC00"},
	}
	for _, c := range cases {
		if got := string(foldName(c.name, false)); got != c.want {
			t.Errorf("foldName(%q) = %q, want %q", c.name, got, c.want)
		}
	}
}

// In a Turkish or Azerbaijani locale I is the capital of ı and İ that of i, as JavaScript's
// toLocaleLowerCase has them; elsewhere I is the capital of i.
func TestTypeAheadFollowsTheLocalesCase(t *testing.T) {
	names := []string{"Irmak", "ılık", "İstanbul", "ikinci"}
	label := func(i int) string { return names[i] }
	cases := []struct {
		query  string
		from   int
		turkic bool
		want   int
	}{
		{"ı", -1, true, 0}, {"ı", 0, true, 1}, {"I", 1, true, 0}, {"i", -1, true, 2}, {"İ", 2, true, 3},
		{"ı", -1, false, 1}, {"ı", 1, false, 1}, {"I", -1, false, 0}, {"i", 0, false, 2}, {"İ", 2, false, 3},
	}
	for _, c := range cases {
		if got := typeAheadMatch(c.query, len(names), label, c.from, c.turkic); got != c.want {
			t.Errorf("typeAheadMatch(%q, from %d, turkic %v) = %d, want %d", c.query, c.from, c.turkic, got, c.want)
		}
	}
	for tag, want := range map[string]bool{"tr-TR": true, "tr_TR.UTF-8": true, "az-Latn-AZ": true, "en-US": false, "C": false, "": false} {
		if got := turkicLocale(tag); got != want {
			t.Errorf("turkicLocale(%q) = %v, want %v", tag, got, want)
		}
	}
}

// Typing in an open DropdownMenu or a VirtualList with typeAheadLabel focuses the next item it
// names, the list mounting one it had not before the focus goes to it; a closed menu takes no typing.
func TestTypeAheadFocusesTheItemAMenuOrListNames(t *testing.T) {
	items := []DropdownMenuItem{{Value: "copy", Label: "Copy"}, {Value: "cut", Label: "Cut", Disabled: true}, {Value: "close", Label: "Close"}}
	names := make([]string, 50)
	for i := range names {
		names[i] = fmt.Sprintf("item %d", i)
	}
	names[40] = "Zebra"
	offset := 0.0
	view := func() Child {
		return Window(Props{"title": "t"},
			DropdownMenu(Props{"id": "m", "open": true, "trigger": Text(nil, "Edit"), "items": items}),
			VirtualList(Props{"id": "v", "count": len(names), "itemHeight": 40, "height": 80, "offset": offset, "overscan": 0,
				"onScroll":       func(next, _ float64, _ ScrollInfo) { offset = next },
				"typeAheadLabel": func(i int) string { return names[i] },
				"itemFocusId":    func(i int) string { return "v-" + names[i] },
				"renderItem":     func(i int) Child { return Pressable(Props{"id": "v-" + names[i]}, Text(nil, names[i])) }}))
	}
	bridge := &focusGateBridge{recordingBridge: recordingBridge{scriptedBridge: scriptedBridge{events: []string{
		`{"type":"ready"}`,
		`{"type":"typeAhead","id":"m","query":"c","target":"m-item-copy"}`,
		`{"type":"typeAhead","id":"m","query":"c","target":"m-item-close"}`,
		`{"type":"typeAhead","id":"v","query":"z","target":"v-item 0"}`,
		`{"type":"closed"}`,
	}}}, last: "v-Zebra", seen: make(chan struct{})}
	a, err := startApp(view, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	if err := a.Run(); err != nil {
		t.Fatal(err)
	}
	var focused []string
	zebra := -1
	for i, frame := range bridge.sent {
		if zebra < 0 && strings.Contains(frame, `"v-Zebra"`) && !strings.Contains(frame, `"type":"focus"`) {
			zebra = i
		}
		for _, id := range []string{"m-item-close", "m-item-copy", "v-Zebra"} {
			if strings.Contains(frame, `"type":"focus"`) && strings.Contains(frame, `"id":"`+id+`"`) {
				focused = append(focused, id)
				if id == "v-Zebra" && (zebra < 0 || zebra > i) {
					t.Fatalf("v-Zebra focused before it was sent: %q", bridge.sent)
				}
			}
		}
	}
	if strings.Join(focused, ",") != "m-item-close,m-item-copy,v-Zebra" {
		t.Fatalf("focused %v; sent %q", focused, bridge.sent)
	}
	closed := compileTree(func() Child {
		return Window(Props{"title": "t"}, DropdownMenu(Props{"id": "m", "trigger": Text(nil, "Edit"), "items": items}))
	}, false, "auto", nil, true, &Size{400, 300}, nil)
	if closed.Nodes["m"].F["reportTypeAhead"] != nil {
		t.Fatal("a closed menu takes typing")
	}
}
