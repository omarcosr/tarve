package tarve

import (
	"reflect"
	"testing"
)

// wordBreak, overflowWrap and textIndent inherit as CSS's do; a run carries its padding,
// radius and decoration colour, thickness and offset.
func TestTextStyleKeysInheritAndRideInRuns(t *testing.T) {
	chip := S{"background": "#eeeeee", "padding": S{"left": 4, "right": 4}, "radius": 4,
		"textDecoration": "underline", "textDecorationColor": "#ff0000", "textDecorationThickness": 2, "textUnderlineOffset": 3}
	tree := compileTree(func() Child {
		return Window(Props{"title": "a"},
			View(Props{"style": S{"wordBreak": "break-all", "overflowWrap": "anywhere", "textIndent": 12}},
				Text(Props{"id": "para"}, "see ", E("code", Props{"style": chip}, "chip"))))
	}, false, "auto", nil, true, &Size{400, 300}, nil)
	para := tree.Nodes["para"]
	for key, want := range map[string]any{"wordBreak": "break-all", "overflowWrap": "anywhere", "textIndent": 12} {
		if got := para.Style[key]; got != want {
			t.Errorf("%s: %v, want %v", key, got, want)
		}
	}
	runs, _ := para.F["runs"].([]any)
	if len(runs) != 1 {
		t.Fatalf("runs: %v", runs)
	}
	style := runs[0].(S)["style"].(S)
	for key, want := range chip {
		if got := style[key]; !reflect.DeepEqual(got, want) {
			t.Errorf("run %s: %v, want %v", key, got, want)
		}
	}
}
