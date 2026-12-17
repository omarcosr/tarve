package tarve

import (
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"reflect"
	"sort"
	"strings"
	"testing"
)

var fixtureDark = CreateTheme(DarkTheme, ThemeOverrides{Colors: map[string]string{"primary": "#ff0033"}})

var fixtures = map[string]func() Child{
	"variants": func() Child {
		rows := []Child{}
		for i := 0; i < 4; i++ {
			rows = append(rows, E("div", Props{"key": i, "style": S{"padding": 8, "background": "#111111", "first": S{"padding": S{"top": 20}}, "last": S{"background": "#222222"}, "odd": S{"radius": 4}, "even": S{"radius": S{"topLeft": 9}}}},
				Text(Props{"style": S{"fontSize": 12, "md": S{"fontSize": 16}, "lg": S{"fontSize": 20}, "dark": S{"foreground": "#eeeeee", "hover": S{"foreground": "#ffffff"}}}}, "Row ", i)))
		}
		return Window(Props{"title": "variants", "width": 900, "height": 600, "theme": fixtureDark}, Column(Props{"gap": 4}, rows))
	},
	"inline": func() Child {
		return Window(Props{"title": "inline", "width": 800, "height": 600},
			Text(Props{"size": 15}, "Plain ", E("strong", nil, "bold ", E("em", nil, "both")), " and ", E("a", Props{"href": "https://example.com"}, "a link"), ", ",
				E("code", nil, "code()"), ", x", E("sup", nil, "2"), ", ", E("mark", nil, "marked"), ".", E("br", nil), "Next   line ",
				E("span", Props{"style": S{"color": "#ff0000"}, "onClick": func() {}}, "clickable"), " ", E("small", nil, "small"), " ", E("del", nil, "gone"), " ",
				E("u", nil, "under"), " ", E("abbr", Props{"title": "t"}, "abbr")),
			Text(Props{"style": S{"whiteSpace": "pre-line"}}, "keep\n  lines   here\nsecond"),
			Text(Props{"style": S{"textTransform": "uppercase"}}, "shout this"),
			Text(Props{"style": S{"textTransform": "capitalize"}}, "every word here ", E("strong", nil, "bold one")),
			Text(Props{"style": S{"whiteSpace": "pre"}}, "  pre  kept "),
			View(Props{"style": S{"wordBreak": "keep-all", "overflowWrap": "break-word", "textIndent": 12}},
				Text(nil, "inherits ", E("code", Props{"style": S{"background": "#eeeeee", "padding": S{"left": 4, "right": 4}, "radius": 4,
					"textDecoration": "underline", "textDecorationColor": "#ff0000", "textDecorationThickness": 2, "textUnderlineOffset": 3}}, "chip"))))
	},
	"html": func() Child {
		return Window(Props{"title": "html", "width": 800, "height": 600},
			E("h1", nil, "Title"), E("h3", Props{"style": S{"color": "#333333"}}, "Sub"), E("p", nil, "Paragraph text"),
			E("span", nil, "a span"), E("strong", nil, "loose strong"),
			E("img", Props{"src": "https://example.com/a.png", "style": S{"width": 40, "height": 40, "objectFit": "contain"}}),
			E("img", Props{"src": "https://example.com/spinner.gif", "paused": true, "style": S{"width": 24, "height": 24}}))
	},
	"filters": func() Child {
		return Window(Props{"title": "filters", "width": 800, "height": 600},
			View(Props{"id": "order", "style": S{"filter": "sepia(50%) blur(4px) hue-rotate(0.25turn) drop-shadow(1px 2px 3px rgba(255, 0, 0, 0.5)) opacity(.5)"}}),
			View(Props{"id": "colours", "style": S{"filter": "grayscale() invert(1) brightness(120%) contrast(0.8) saturate(2) hue-rotate(-90deg)", "hover": S{"filter": "grayscale(0)"}}}),
			View(Props{"id": "legacy", "style": S{"filter": "drop-shadow(0 2px 6px #00000080) blur(2px)"}}),
			View(Props{"id": "none", "style": S{"filter": "blur(0) "}}),
			View(Props{"id": "backdrop", "style": S{"backdropFilter": "blur(10px) grayscale(1) brightness(80%)"}}),
			View(Props{"id": "saturate", "style": S{"backdropFilter": "saturate(1.5)"}}),
			View(Props{"id": "current", "style": S{"filter": "drop-shadow(1px 2px) drop-shadow(0 1px 2px CurrentColor)", "focus": S{"filter": "drop-shadow(0 0 4px)"}}}),
			View(Props{"id": "ordered", "style": S{"backdropFilter": "brightness(2) blur(8px) sepia(1)", "hover": S{"backdropFilter": "blur(6px) blur(8px) invert(1)"}}}),
			View(Props{"id": "beforeBlur", "style": S{"backdropFilter": "saturate(2) blur(4px)"}}))
	},
	"glass": func() Child {
		return Window(Props{"title": "glass", "width": 800, "height": 600, "backdrop": "blur"},
			TitleBar(Props{"title": "Glass", "glass": true, "appearance": "dark", "style": S{"radius": 12}}),
			Glass(Props{"variant": "tinted", "tint": "#3366ff40", "radius": 18, "style": S{"padding": 12}}, Text(nil, "inside")),
			Glass(Props{"variant": "clear", "appearance": "dark", "merge": "bar", "shadow": false}, View(Props{"style": S{"width": 10, "height": 10}})))
	},
	"biglist": func() Child {
		rows := make([]Child, 700)
		for i := range rows {
			if i%7 == 3 {
				rows[i] = fmt.Sprintf("loose %d", i)
				continue
			}
			var second Child = "plain"
			if i%11 == 0 {
				second = E("em", nil, "em ", i)
			}
			color := "#222222"
			if i%3 != 0 {
				color = "#111111"
			}
			rows[i] = E("div", Props{"key": i, "style": S{"height": 30, "first": S{"background": "#ff0000"}, "last": S{"background": "#00ff00"}, "even": S{"padding": S{"left": i % 50}}}},
				Text(Props{"style": S{"fontSize": 10 + i%5, "color": color}}, "Row ", i, " ", E("strong", Props{"onClick": func() {}}, "go")),
				Text(nil, second))
		}
		return Window(Props{"title": "big", "width": 800, "height": 600}, Column(nil, rows))
	},
	"controls": func() Child {
		yes, no := true, false
		_ = no
		return Window(Props{"title": "controls", "width": 900, "height": 700},
			Checkbox(Props{"checked": yes, "label": "Check", "onCheckedChange": func(bool) {}}),
			Checkbox(Props{"checked": false, "label": "Off", "disabled": true}),
			Switch(Props{"checked": true, "label": "On"}),
			Switch(Props{"checked": false, "label": "Off", "style": S{"foreground": "#123456"}}),
			RadioGroup(Props{"value": "b", "orientation": "horizontal", "options": []RadioOption{{Value: "a", Label: "A"}, {Value: "b", Label: "B"}, {Value: "c", Label: "C", Disabled: true}}}),
			Card(Props{"title": "Card", "description": "desc", "footer": Text(nil, "foot")}, Text(nil, "body")),
			Badge(Props{"variant": "outline"}, "new"),
			Separator(Props{"orientation": "vertical"}),
			Progress(Props{"value": 30, "max": 120, "label": "Load", "style": S{"foreground": "#00ff00", "radius": 2}}),
			Tabs(Props{"value": "two", "items": []TabItem{{Value: "one", Label: "One", Content: Text(nil, "1")}, {Value: "two", Label: "Two", Content: Text(nil, "2")}}}),
			Accordion(Props{"value": "x", "items": []AccordionItem{{Value: "x", Title: "X", Content: Text(nil, "open")}, {Value: "y", Title: "Y", Content: Text(nil, "closed"), Disabled: true}}}),
			Markdown(Props{"source": "# Hi\n\n- a"}),
			Code(Props{"code": "let a = 1", "language": "ts", "showLineNumbers": true}),
			Diff(Props{"oldText": "a\nb", "newText": "a\nc"}),
			TextArea(Props{"value": "line\r\nnext", "placeholder": "type", "submitOnEnter": true}),
			TextArea(Props{"value": "a long line kept whole", "wrap": "off"}),
			Link(Props{"href": "https://example.com", "style": S{"fontSize": 18}}, "Docs"))
	},
	"bar": func() Child {
		return Window(Props{"title": "bar", "width": 800, "height": 48, "frameless": true, "chrome": "roundSmall",
			"backdrop": S{"material": "acrylic", "keepWhenInactive": true, "tint": "#20202080"}},
			Text(nil, "bar"))
	},
	"keys": func() Child {
		rows := []Child{}
		for _, key := range []any{"fruits", "fruits/c", "fruits/0", "a#1", "50%", 7} {
			label, _ := jsString(key)
			rows = append(rows, Row(Props{"key": key}, Text(nil, label)))
		}
		return Window(Props{"title": "keys", "width": 800, "height": 600}, Column(nil, rows), Column(nil, Text(nil, "single")))
	},
	"interactivity": func() Child {
		return Window(Props{"title": "interactivity", "width": 800, "height": 600},
			Column(Props{"id": "form", "disabled": true, "disableAutoDimming": true, "onFocusEnter": func(FocusWithinEvent) {}, "onFocusLeave": func(FocusWithinEvent) {}},
				Button(Props{"id": "save"}, "Save"),
				View(Props{"id": "aside", "inert": true}, Text(nil, "hidden"))))
	},
	"aria": func() Child {
		return Window(Props{"title": "aria", "width": 800, "height": 600},
			View(Props{"id": "nav", "role": "navigation", "aria-label": "Main"},
				Button(Props{"id": "menu", "aria-expanded": "false", "aria-haspopup": "menu", "aria-controls": "menu-list"}, "Menu")),
			E("div", Props{"id": "status", "role": "status", "aria-live": "polite", "aria-atomic": true, "aria-busy": false}, Text(nil, "Saved")),
			View(Props{"id": "chart", "role": "img", "aria": S{"label": "Sales", "nodes": []S{{"id": "bar-1", "role": "button", "label": "January", "x": 0, "y": 0, "width": 10, "height": 40, "actions": []string{"click"}}}},
				"aria-describedby": "status nav", "aria-level": "2", "onAccessibleAction": func(AccessibleActionEvent) {}}))
	},
	"pointer": func() Child {
		return Window(Props{"title": "pointer", "width": 800, "height": 600},
			Pressable(Props{"id": "pad", "onClick": func(PointerEvent) {}, "onPointerDown": func(PointerEvent) {}, "onDoubleClick": func(PointerEvent) {}}, Text(nil, "pad")),
			View(Props{"id": "canvas", "onWheel": func(*WheelEvent) {}, "onPointerCancel": func(PointerEvent) {}}),
			View(Props{"id": "up", "onPointerUp": func(PointerEvent) {}}))
	},
	"rtl": func() Child {
		return Window(Props{"title": "rtl", "width": 800, "height": 600},
			View(Props{"style": S{"textDirection": "rtl", "textAlign": "start", "padding": 4, "paddingInlineStart": 12, "borderInlineEndWidth": 2, "borderStartStartRadius": 6,
				"rtl": S{"background": "#eeeeee"}, "ltr": S{"background": "#111111"}}},
				Text(Props{"style": S{"textAlign": "match-parent", "marginInlineEnd": 8}}, "שלום"),
				Switch(Props{"checked": true, "label": "On"}),
				Checkbox(Props{"checked": true, "label": "Check"}),
				RadioGroup(Props{"value": "a", "orientation": "horizontal", "options": []RadioOption{{Value: "a", Label: "A"}, {Value: "b", Label: "B"}}}),
				View(Props{"style": S{"textDirection": "ltr", "insetInlineStart": 3}}, Text(nil, "ltr")),
				Text(nil, "a ", E("span", Props{"style": S{"rtl": S{"fontWeight": 700}, "ltr": S{"fontStyle": "italic"}, "paddingInlineStart": 6}}, "b")),
				View(Props{"style": S{"width": 10, "height": 10, "hover": S{"marginInlineEnd": 3, "borderEndEndRadius": 4}}})),
			E("div", Props{"dir": "rtl", "style": S{"display": "flex"}}, E("span", nil, "html")),
			View(Props{"style": S{"marginInlineStart": 5, "ltr": S{"opacity": 0.5}}}))
	},
	"audio": func() Child {
		return Window(Props{"title": "audio", "width": 800, "height": 600},
			Audio(Props{"id": "player", "src": "https://example.com/a.mp3", "controls": true, "muted": true, "ariaLabel": "Song", "style": S{"width": 400}}),
			Audio(Props{"id": "silent", "src": "https://example.com/b.mp3"}))
	},
	"editing": func() Child {
		return Window(Props{"title": "editing", "width": 800, "height": 600},
			Input(Props{"id": "code", "type": "tel", "inputMode": "numeric", "enterKeyHint": "done", "autoCapitalize": "off", "autoCorrect": "off",
				"spellCheck": false, "onSelectionChange": func(TextSelection) {}}),
			Input(Props{"id": "plain", "placeholder": "plain"}),
			TextArea(Props{"id": "note", "enterKeyHint": "send", "autoCapitalize": "sentences", "autoCorrect": true, "spellCheck": "true",
				"onSelectionChange": func(TextSelection) {}}))
	},
	"svgtext": func() Child {
		return Window(Props{"title": "svgtext", "width": 800, "height": 600, "theme": DarkTheme},
			Svg(Props{"id": "label", "size": 40, "viewBox": "0 0 40 20", "fill": "currentColor", "stroke": "none"},
				Path("M0 18 L40 18", "id", "p"),
				SvgElement{Tag: "text", Attrs: []any{"x", 20, "y", 15, "textAnchor", "middle", "fontFamily", "Arial", "letterSpacing", 1},
					Children: []SvgElement{SvgChars("A&B<"), {Tag: "tspan", Attrs: []any{"fontWeight", 700}, Children: []SvgElement{SvgChars("!")}}}},
				SvgElement{Tag: "text", Attrs: []any{"fontSize", 6}, Children: []SvgElement{{Tag: "textPath", Attrs: []any{"href", "#p", "startOffset", "50%"}, Children: []SvgElement{SvgChars("x")}}}}))
	},
	"motion": func() Child {
		tiles := []Child{}
		for _, key := range []string{"a", "b"} {
			tiles = append(tiles, View(Props{"key": key, "id": "tile-" + key, "layout": true,
				"style": S{"height": 40, "transition": S{"layout": S{"easing": S{"type": "spring", "stiffness": 300, "damping": 20}}}}}, Text(nil, key)))
		}
		return Window(Props{"title": "motion", "width": 800, "height": 600},
			Column(nil, tiles, View(Props{"id": "eased", "style": S{"transition": S{
				"width":     S{"duration": 300, "easing": "cubic-bezier(0.34, 1.56, 0.64, 1)"},
				"opacity":   S{"duration": 200, "easing": "steps(4, jump-end)"},
				"transform": S{"easing": S{"type": "spring", "duration": 400, "bounce": 0.2}}}}})))
	},
	"components": func() Child {
		return Window(Props{"title": "components", "width": 800, "height": 600},
			E(fixtureLabeled, Props{"label": "first"}),
			ErrorBoundary(Props{"fallback": func(err error, _ func()) Child { return Text(nil, "failed: ", err.Error()) }},
				Text(nil, "before"), E(fixtureThrower, nil)),
			ErrorBoundary(Props{"fallback": Text(nil, "unused")}, Text(Props{"ref": NewRef[*Element]()}, "kept")))
	},
	"layout": func() Child {
		return Window(Props{"title": "layout", "width": 800, "height": 600},
			Scroll(Props{"id": "pane", "style": S{"height": 120}},
				View(Props{"id": "head", "style": S{"position": "sticky", "top": 0, "background": "#111111"}}, Text(nil, "Head")),
				View(Props{"id": "cells", "style": S{"display": "grid", "columns": 3, "autoFlow": "column dense"}},
					View(Props{"id": "late", "style": S{"order": 2, "visibility": "hidden", "transition": S{"visibility": S{"duration": 200}}}}),
					View(Props{"id": "shown", "style": S{"order": -1, "visibility": "visible"}})),
				View(Props{"id": "foot", "style": S{"position": "sticky", "bottom": 4, "left": 2}})),
			E("div", Props{"id": "lines", "style": S{"display": "flex", "flexWrap": "wrap-reverse"}}),
			E("div", Props{"id": "wrapped", "style": S{"display": "flex", "flexWrap": "wrap"}}),
			E("div", Props{"id": "flow", "style": S{"display": "grid", "gridAutoFlow": "row dense"}}),
			View(Props{"id": "native", "style": S{"wrap": "reverse"}}))
	},
}

var fixtureLabeled = NewComponent(func(props Props) Component {
	return func(Props) Child { return Text(nil, props["label"]) }
})

func fixtureThrower(Props) Child { panic(errors.New("boom")) }

func diffJSON(path string, a, b any, out *[]string) {
	if len(*out) > 20 {
		return
	}
	switch x := a.(type) {
	case map[string]any:
		y, ok := b.(map[string]any)
		if !ok {
			*out = append(*out, fmt.Sprintf("%s: ts %v go %v", path, a, b))
			return
		}
		keys := map[string]bool{}
		for k := range x {
			keys[k] = true
		}
		for k := range y {
			keys[k] = true
		}
		list := []string{}
		for k := range keys {
			list = append(list, k)
		}
		sort.Strings(list)
		for _, k := range list {
			diffJSON(path+"."+k, x[k], y[k], out)
		}
	case []any:
		y, ok := b.([]any)
		if !ok || len(x) != len(y) {
			*out = append(*out, fmt.Sprintf("%s: ts %v go %v", path, a, b))
			return
		}
		for i := range x {
			diffJSON(fmt.Sprintf("%s[%d]", path, i), x[i], y[i], out)
		}
	default:
		if !reflect.DeepEqual(a, b) {
			*out = append(*out, fmt.Sprintf("%s: ts %v go %v", path, a, b))
		}
	}
}

// TestFixtureParity compiles each fixture in Go and in TypeScript (go/parity/fixtures.tsx).
func TestFixtureParity(t *testing.T) {
	type scenario struct {
		Name  string         `json:"name"`
		State map[string]any `json:"state"`
	}
	var scenarios []scenario
	for _, name := range []string{"variants", "inline", "html", "filters", "glass", "bar", "audio", "pointer", "biglist", "controls", "keys", "interactivity", "editing", "svgtext", "motion", "rtl", "components", "aria", "layout"} {
		scenarios = append(scenarios, scenario{Name: name, State: map[string]any{}})
	}
	for _, w := range []float64{600, 800, 1100, 1600} {
		scenarios = append(scenarios, scenario{Name: fmt.Sprintf("variants:%v", w), State: map[string]any{"viewport": map[string]any{"width": w, "height": 500}}})
	}
	file := filepath.Join(t.TempDir(), "s.json")
	data, _ := json.Marshal(scenarios)
	os.WriteFile(file, data, 0o644)
	root, _ := filepath.Abs("../..")
	bun, err := exec.LookPath("bun")
	if err != nil {
		t.Skipf("bun unavailable: %v", err)
	}
	cmd := exec.Command(bun, filepath.Join("go", "parity", "dump.tsx"), "fixtures", file)
	cmd.Dir = root
	cmd.Stderr = os.Stderr
	raw, err := cmd.Output()
	if err != nil {
		t.Fatalf("the TypeScript side failed: %v", err)
	}
	var want []struct{ Document any }
	if err := json.Unmarshal(raw, &want); err != nil {
		t.Fatal(err)
	}
	for i, sc := range scenarios {
		t.Run(sc.Name, func(t *testing.T) {
			r := NewTestRenderer(fixtures[strings.Split(sc.Name, ":")[0]])
			if v, ok := sc.State["viewport"].(map[string]any); ok {
				r.Viewport = &Size{fnum(v["width"]), fnum(v["height"])}
			}
			var got any
			json.Unmarshal(r.Render(), &got)
			var out []string
			diffJSON("", want[i].Document, got, &out)
			if len(out) > 0 {
				t.Errorf("differences:\n%s", strings.Join(out, "\n"))
			}
		})
	}
}
