package tarve

import (
	"reflect"
	"strings"
	"testing"
)

func compileDirection(t *testing.T, view func() Child) *CompiledTree {
	t.Helper()
	return compileTree(view, false, "auto", nil, true, &Size{400, 300}, nil)
}

// CSS direction is inherited: every descendant of a right-to-left box is right-to-left (native
// reads a node's own style), until one says ltr; left-to-right nodes carry nothing.
func TestTextDirectionInheritsIntoEveryDescendant(t *testing.T) {
	tree := compileDirection(t, func() Child {
		return Window(Props{"title": "d"},
			View(Props{"id": "rtl", "style": S{"textDirection": "rtl"}},
				Row(Props{"id": "row"}, Text(Props{"id": "text"}, "a")),
				View(Props{"id": "ltr", "style": S{"textDirection": "ltr"}}, Text(Props{"id": "inner"}, "b"))),
			View(Props{"id": "plain"}, Text(Props{"id": "outside"}, "c")))
	})
	want := map[string]any{"rtl": "rtl", "row": "rtl", "text": "rtl", "ltr": "ltr", "inner": nil, "plain": nil, "outside": nil}
	for id, direction := range want {
		if got := tree.Nodes[id].Style["textDirection"]; got != direction {
			t.Errorf("%s: textDirection %v, want %v", id, got, direction)
		}
	}
}

// Logical properties land on the side the node's direction maps them to, and rtl/ltr variants
// apply by it.
func TestLogicalPropertiesFollowDirection(t *testing.T) {
	logical := S{"marginInlineStart": 8, "paddingInlineEnd": 4, "insetInlineStart": 3, "borderInlineStartWidth": 2, "borderStartStartRadius": 5,
		"marginBlockEnd": 6, "rtl": S{"foreground": "#ff0000"}, "ltr": S{"foreground": "#00ff00"}}
	tree := compileDirection(t, func() Child {
		return Window(Props{"title": "d"},
			View(Props{"style": S{"textDirection": "rtl"}}, View(Props{"id": "r", "style": logical})),
			View(Props{"id": "l", "style": logical}))
	})
	r, l := tree.Nodes["r"].Style, tree.Nodes["l"].Style
	check := func(id string, style S, key string, want any) {
		t.Helper()
		if got := style[key]; !reflect.DeepEqual(got, want) {
			t.Errorf("%s: %s %v, want %v", id, key, got, want)
		}
	}
	check("r", r, "margin", S{"right": 8, "bottom": 6})
	check("r", r, "padding", S{"left": 4})
	check("r", r, "right", 3)
	check("r", r, "borderWidth", S{"right": 2})
	check("r", r, "radius", S{"topRight": 5})
	check("r", r, "foreground", "#ff0000")
	check("l", l, "margin", S{"left": 8, "bottom": 6})
	check("l", l, "padding", S{"right": 4})
	check("l", l, "left", 3)
	check("l", l, "radius", S{"topLeft": 5})
	check("l", l, "foreground", "#00ff00")
	for _, key := range []string{"marginInlineStart", "insetInlineStart", "rtl", "ltr"} {
		if r[key] != nil || l[key] != nil {
			t.Errorf("%s reached native", key)
		}
	}
}

// Logical keys in a state style land on their side as the base style's do, left to right too; a
// breakpoint's physical side comes later in the cascade than a base logical one.
func TestLogicalKeysInStateStylesAndVariants(t *testing.T) {
	style := S{"hover": S{"borderEndEndRadius": 24, "borderInlineStartColor": "#ff0000"}, "focus": S{"paddingInlineStart": 16},
		"marginInlineStart": 4, "md": S{"margin": S{"left": 1}}}
	tree := compileDirection(t, func() Child {
		return Window(Props{"title": "d"},
			View(Props{"id": "l", "style": style}),
			View(Props{"style": S{"textDirection": "rtl"}}, View(Props{"id": "r", "style": style})))
	})
	check := func(id, key string, want any) {
		t.Helper()
		if got := tree.Nodes[id].Style[key]; !reflect.DeepEqual(got, want) {
			t.Errorf("%s: %s %v, want %v", id, key, got, want)
		}
	}
	check("l", "hover", S{"radius": S{"bottomRight": 24}, "borderColors": S{"left": "#ff0000"}})
	check("l", "focus", S{"padding": S{"left": 16}})
	check("r", "hover", S{"radius": S{"bottomLeft": 24}, "borderColors": S{"right": "#ff0000"}})
	check("r", "focus", S{"padding": S{"right": 16}})
	// The window is 400 wide: md (768) does not apply, so the logical margin stands.
	check("l", "margin", S{"left": 4})
	wide := compileTree(func() Child {
		return Window(Props{"title": "d"}, View(Props{"id": "l", "style": style}), View(Props{"style": S{"textDirection": "rtl"}}, View(Props{"id": "r", "style": style})))
	}, false, "auto", nil, true, &Size{800, 300}, nil)
	if got := wide.Nodes["l"].Style["margin"]; !reflect.DeepEqual(got, S{"left": 1}) {
		t.Errorf("md margin-left over margin-inline-start: %v, want left 1", got)
	}
	if got := wide.Nodes["r"].Style["margin"]; !reflect.DeepEqual(got, S{"left": 1, "right": 4}) {
		t.Errorf("rtl md margin-left beside margin-inline-start: %v, want left 1 right 4", got)
	}
}

// HTML dir is the element's direction; text-align: match-parent resolves start/end against it.
func TestDirAttributeAndMatchParent(t *testing.T) {
	tree := compileDirection(t, func() Child {
		return Window(Props{"title": "d"},
			E("div", Props{"id": "box", "dir": "rtl", "style": S{"textAlign": "start"}},
				Text(Props{"id": "match", "style": S{"textAlign": "match-parent"}}, "a")))
	})
	if got := tree.Nodes["box"].Style["textDirection"]; got != "rtl" {
		t.Errorf("box: textDirection %v, want rtl", got)
	}
	if got := tree.Nodes["match"].Style["textAlign"]; got != "right" {
		t.Errorf("match: textAlign %v, want right", got)
	}
}

// A glass Switch takes the direction of its own place: a right-to-left subtree after it, holding
// a component, does not flip it on the next render.
func TestGlassSwitchKeepsItsDirectionAcrossRenders(t *testing.T) {
	inner := Component(func(Props) Child { return Text(nil, "x") })
	view := func() Child {
		return Window(Props{"title": "t"},
			Switch(Props{"id": "sw", "glass": true, "checked": false, "label": "L"}),
			View(Props{"style": S{"textDirection": "rtl"}}, E(inner, Props{})))
	}
	knob := func(tree *CompiledTree) string {
		for id, n := range tree.Nodes {
			if strings.HasPrefix(id, "sw") && n != nil && n.Style["position"] == "absolute" {
				if n.Style["left"] != nil {
					return "left"
				}
				if n.Style["right"] != nil {
					return "right"
				}
			}
		}
		return "none"
	}
	scope := newRenderScope()
	first := compileTree(view, false, "cpu", scope, true, nil, nil)
	second := compileTree(view, false, "cpu", scope, true, nil, first)
	if knob(first) != "left" || knob(second) != "left" {
		t.Fatalf("knob side: first %s, second %s, want left both times", knob(first), knob(second))
	}
}

// A control rendered by a NewComponent or a Memo takes the path and direction of its own place,
// as one a function component renders does.
func TestControlsInOwnedAndMemoComponentsTakeTheirPlace(t *testing.T) {
	nodes := []TreeNode{{ID: "a", Label: "A"}}
	owned := NewComponent(func(Props) Component {
		return func(Props) Child { return TreeView(Props{"nodes": nodes}) }
	})
	memo := NewMemo(func(Props) Child { return TreeView(Props{"nodes": nodes}) }, nil)
	tree := compileDirection(t, func() Child {
		return Window(Props{"title": "t"},
			View(Props{"id": "rtl", "style": S{"textDirection": "rtl"}}, E(owned, Props{})),
			View(Props{"id": "ltr"}, E(memo, Props{})))
	})
	for parent, want := range map[string]string{"rtl": "right", "ltr": "left"} {
		view := tree.Nodes[parent].Children[0]
		row := tree.Nodes[view.ID+"-node-a"]
		if row == nil {
			t.Fatalf("%s: no row %s-node-a under its TreeView", parent, view.ID)
		}
		padding, _ := row.Style["padding"].(map[string]any)
		if padding[want] != 6.0 && padding[want] != 6 {
			t.Errorf("%s: row padding %v, want the indent on the %s", parent, padding, want)
		}
	}
}

// A right-to-left switch starts its thumb at the track's right edge, as a browser mirrors it.
func TestSwitchThumbMirrors(t *testing.T) {
	thumb := func(direction string) S {
		tree := compileDirection(t, func() Child {
			return Window(Props{"title": "d"}, View(Props{"style": S{"textDirection": direction}}, Switch(Props{"id": "s", "label": "Wi-Fi", "checked": true})))
		})
		return tree.Nodes["s"].Children[0].Children[0].Style
	}
	if rtl := thumb("rtl"); rtl["right"] != 18 || rtl["left"] != nil {
		t.Errorf("rtl thumb: right %v left %v, want right 18", rtl["right"], rtl["left"])
	}
	if ltr := thumb("ltr"); ltr["left"] != 18 || ltr["right"] != nil {
		t.Errorf("ltr thumb: left %v right %v, want left 18", ltr["left"], ltr["right"])
	}
}
