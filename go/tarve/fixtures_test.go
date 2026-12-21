package tarve

import (
	"encoding/json"
	"errors"
	"fmt"
	"math"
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
				View(Props{"style": S{"width": 10, "height": 10, "hover": S{"marginInlineEnd": 3, "borderEndEndRadius": 4}}}),
				View(Props{"style": S{"width": 10, "height": 10, "groupActive": S{"marginInlineEnd": 3, "borderEndEndRadius": 4}}})),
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
	"textclient": func() Child {
		value, length := "one\ntwo", 120
		return Window(Props{"title": "textclient", "width": 800, "height": 600},
			Column(Props{"id": "editor", "textClient": TextClient{Caret: &TextRect{X: 12, Y: 20, Width: 1, Height: 18}, Tab: true, Multiline: true,
				Value: &value, ValueOffset: 30, DocumentLength: &length, Selection: &TextClientSelection{Anchor: 34, Focus: 37}},
				"onTextInput": func(TextInputEvent) {}, "onComposition": func(CompositionEvent) {}, "onTextCommand": func(TextCommandEvent) {},
				"style": S{"width": 400, "height": 200}},
				Text(Props{"style": S{"whiteSpace": "pre", "fontFamily": "monospace"}}, "one"),
				Text(Props{"style": S{"whiteSpace": "pre", "fontFamily": "monospace"}}, "two")),
			View(Props{"id": "viewer", "textClient": TextClient{ReadOnly: true}}))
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
	"forms": func() Child {
		return Window(Props{"title": "forms", "width": 800, "height": 600},
			Alert(Props{"title": "Saved", "description": "All good", "variant": "success", "icon": E(Icon, Props{"name": "check"})}, "more"),
			Alert(Props{"description": "Broken", "variant": "destructive"}),
			AspectRatio(Props{"ratio": 16.0 / 9, "width": 200}, Text(nil, "wide")),
			ButtonGroup(Props{"orientation": "vertical", "gap": 2}, Button(nil, "A"), Button(nil, "B")),
			Empty(Props{"title": "Nothing", "description": "Add one", "action": Button(nil, "Add")}),
			Label(Props{"required": true}, "Name"),
			Label(Props{"onClick": func() {}, "disabled": true}, "Click"),
			Field(Props{"id": "email", "label": "Email", "description": "We never share it", "error": "Required", "required": true, "disabled": true},
				E(Input, Props{"id": "email-input", "placeholder": "you@example.com"}),
				E(Checkbox, Props{"checked": true, "label": "Remember"})),
			InputGroup(Props{"prefix": Text(nil, "@"), "suffix": Text(nil, ".com")}, E(Input, Props{"id": "handle"})),
			InputOTP(Props{"id": "otp", "value": "12", "length": 4, "mask": true, "onValueChange": func(string) {}}),
			Item(Props{"title": "Row", "description": "Detail", "selected": true, "onClick": func() {}}),
			Item(Props{"title": "Static", "leading": Text(nil, "L")}),
			Kbd(nil, "Ctrl"),
			Toggle(Props{"pressed": true, "label": "Bold", "variant": "outline", "size": "sm"}, "B"),
			Toggle(Props{"pressed": false, "label": "Glass", "glass": ControlGlass{Variant: "clear", Appearance: "dark"}}, "G"),
			ToggleGroup(Props{"id": "align", "value": "left", "items": []ToggleGroupItem{{Value: "left", Label: "Left"}, {Value: "right", Label: "Right", Disabled: true}}}),
			ToggleGroup(Props{"id": "styles", "type": "multiple", "value": []string{"b"}, "items": []ToggleGroupItem{{Value: "b", Label: "Bold"}, {Value: "i", Label: "Italic"}}}),
			ToggleGroup(Props{"id": "tabs", "value": "two", "glass": true, "items": []ToggleGroupItem{{Value: "one", Label: "One"}, {Value: "two", Label: "Two"}}}),
			Typography(Props{"variant": "h2"}, "Heading"),
			Typography(Props{"variant": "code"}, "x()"),
			Typography(Props{"variant": "lead"}, "Lead"),
			Direction(Props{"dir": "rtl", "orientation": "vertical"}, Text(nil, "rtl")),
			Select(Props{"id": "fruit", "value": "b", "open": true, "options": []SelectOption{{Value: "a", Label: "Apple"}, {Value: "b", Label: "Banana", Disabled: true}}, "aria-describedby": "hint"}),
			Select(Props{"id": "glassy", "open": true, "glass": "clear", "options": []SelectOption{{Value: "a", Label: "Apple"}}}),
			NativeSelect(Props{"id": "plain", "options": []SelectOption{{Value: "a", Label: "Apple"}}, "disabled": true}),
			Button(Props{"id": "gb", "glass": true}, "Go"),
			Button(Props{"glass": ControlGlass{Appearance: "dark"}, "variant": "destructive", "size": "sm"}, "Delete ", Text(nil, "now")),
			Button(Props{"glass": true, "variant": "ghost", "style": S{"fontWeight": 700}}, "Ghost"),
			Input(Props{"id": "gi", "glass": ControlGlass{Tint: "#ff000080"}, "placeholder": "Search"}),
			Switch(Props{"id": "gs", "checked": true, "glass": true, "label": "Wi-Fi"}),
			Switch(Props{"glass": "clear", "label": "Off", "style": S{"textDirection": "rtl"}}))
	},
	"menus": func() Child {
		return Window(Props{"title": "menus", "width": 800, "height": 600},
			AppMenuBar(Props{"id": "bar", "items": []MenuBarItem{
				{Label: "&File", Items: []MenuBarItem{{ID: "new", Label: "&New", Accelerator: "Ctrl+N"}, {Separator: true}, {Label: "Recent", Items: []MenuBarItem{{Label: "a.txt"}}}}},
				{Label: "&Help", Disabled: true}, {Label: "About"}}}),
			Toaster(Props{"id": "toasts", "position": "top-left", "onDismiss": func(string) {}, "toasts": []ToastItem{
				{ID: "t1", Title: "Hello", Description: "World", Variant: "success", Action: &ToastAction{Label: "Undo", OnClick: func() {}}}, {ID: "t2", Title: "Plain"}}}),
			Toast(Props{"id": "lone", "title": "Lone", "variant": "destructive"}))
	},
	"canvas": func() Child {
		return Window(Props{"title": "canvas", "width": 800, "height": 600},
			Canvas(Props{"id": "paint", "width": 64, "height": 32, "ariaLabel": "Chart", "aria-describedby": "d", "style": S{"width": 128}, "onDraw": func(ctx *CanvasContext) {
				ctx.SetFillStyle("#ff0000")
				ctx.FillRect(2, 2, 10, 10)
				ctx.SetStrokeStyle("rgba(0, 0, 255, 0.5)")
				ctx.SetLineWidth(3)
				ctx.SetLineDash([]float64{4, 2, 1})
				ctx.BeginPath()
				ctx.MoveTo(1, 1)
				ctx.QuadraticCurveTo(10, 30, 20, 4)
				ctx.BezierCurveTo(30, 0, 40, 30, 50, 10)
				ctx.Arc(40, 16, 6, 0, math.Pi*1.5, true)
				ctx.ClosePath()
				ctx.Stroke()
				gradient := ctx.CreateLinearGradient(0, 0, 64, 0)
				gradient.AddColorStop(1, "white")
				gradient.AddColorStop(0, "#00ff0080")
				ctx.SetFillStyle(gradient)
				ctx.Save()
				ctx.Translate(5, 5)
				ctx.Rotate(0.5)
				ctx.SetGlobalAlpha(0.5)
				ctx.SetGlobalCompositeOperation("multiply")
				ctx.SetShadowColor("black")
				ctx.SetShadowBlur(4)
				ctx.SetFilter("blur(2px) drop-shadow(1px 2px 3px red) opacity(50%)")
				ctx.RoundRect(0, 0, 20, 10, Radius(4), RoundRectRadius{2, 3})
				ctx.Fill("evenodd")
				ctx.Restore()
				ctx.Rect(30, 2, 8, 8)
				ctx.Clip()
				ctx.SetFont("italic bold 12px Georgia, serif")
				ctx.SetTextAlign("center")
				ctx.SetTextBaseline("middle")
				ctx.SetLetterSpacing("2px")
				ctx.SetDirection("rtl")
				ctx.FillText("Hi\tthere", 32, 16, 40)
				ctx.ClearRect(60, 0, 2, 2)
				ctx.FillPath(NewPath2D("M0 0 h10 v10 Z m20 20 a5 5 0 1 1 10 0"))
				ctx.DrawImage("https://example.com/a.png", 1, 2, 3, 4)
				ctx.PutImageData(NewImageData(1, 1, []byte{1, 2, 3, 4}), 0, 0)
			}}),
			Canvas(Props{"id": "paint2", "width": 48, "height": 24, "onDraw": func(ctx *CanvasContext) {
				ctx.Reset()
				ctx.SetLineCap("round")
				ctx.SetLineJoin("bevel")
				ctx.SetMiterLimit(4)
				ctx.SetLineDashOffset(1.5)
				ctx.SetLineDash([]float64{3, 1})
				ctx.SetShadowOffsetX(2)
				ctx.SetShadowOffsetY(-1)
				ctx.SetShadowColor("#00000080")
				ctx.SetImageSmoothingEnabled(false)
				ctx.SetImageSmoothingQuality("high")
				ctx.SetTransform(2, 0, 0, 2, 1, 1)
				ctx.Transform(1, 0.5, 0, 1, 0, 0)
				radial := ctx.CreateRadialGradient(10, 10, 1, 12, 12, 8)
				radial.AddColorStop(0, "red")
				radial.AddColorStop(1, "blue")
				ctx.SetStrokeStyle(radial)
				ctx.StrokeRect(1, 1, 8, 6)
				ctx.ResetTransform()
				ctx.BeginPath()
				ctx.MoveTo(2, 2)
				ctx.ArcTo(20, 2, 20, 20, 5)
				ctx.Ellipse(30, 12, 6, 3, 0.3, 0, math.Pi, false)
				ctx.Stroke()
				ctx.ScrollPathIntoView()
				conic := ctx.CreateConicGradient(0.5, 24, 12)
				conic.AddColorStop(0, "yellow")
				conic.AddColorStop(1, "green")
				ctx.SetFillStyle(conic)
				shape := NewPath2D()
				shape.Rect(0, 0, 4, 4)
				moved := NewPath2D()
				moved.AddPath(shape, Matrix{1, 0, 0, 1, 10, 10})
				ctx.FillPath(moved)
				pattern := ctx.CreatePattern("https://example.com/tile.png", "repeat-x")
				pattern.SetTransform(Matrix{0.5, 0, 0, 0.5, 0, 0})
				ctx.SetFillStyle(pattern)
				ctx.FillRect(0, 16, 48, 8)
				ctx.ClipPath(shape, "evenodd")
				ctx.SetFont("16px serif")
				ctx.SetWordSpacing("3px")
				ctx.SetFontKerning("none")
				ctx.SetFontStretch("condensed")
				ctx.SetFontVariantCaps("small-caps")
				ctx.SetTextRendering("geometricPrecision")
				ctx.StrokeText("a b", 4, 20)
				ctx.PutImageData(ctx.CreateImageData(2, 1), 40, 0)
			}}),
			Canvas(nil))
	},
	"scene": func() Child {
		return Window(Props{"title": "scene", "width": 800, "height": 600},
			Scene(Props{"id": "world", "background": "#101010", "style": S{"width": 300, "height": 200}},
				Camera(Props{"position": []float64{0, 1, 5}, "fov": 50}),
				Light(Props{"type": "directional", "rotation": []float64{-45, 0, 0}, "intensity": 2}),
				Group(Props{"id": "g", "position": []float64{1, 0, 0}},
					Mesh(Props{"id": "box", "geometry": S{"type": "box"}, "material": S{"color": "#ff0000"}, "onClick": func(ScenePointerEvent) {}})),
				Model(Props{"id": "duck", "src": "https://example.com/duck.glb", "position": []float64{0, 0, -1}, "vertices": "verts", "onLoad": func(ModelLoadEvent) {}}),
				Instances(Props{"id": "stars", "geometry": S{"type": "box"}, "instances": []float64{0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 0, 0, 0, 0.5}, "billboard": true, "onClick": func(ScenePointerEvent) {}}),
				GpuBuffer(Props{"name": "verts", "data": []uint32{1, 2, 3}}),
				GpuTexture(Props{"name": "field", "size": []int{8, 8}, "format": "r32float"}),
				Compute(Props{"code": "@compute @workgroup_size(1) fn main() {}", "workgroups": []int{1, 1, 1}})),
			Surface(Props{"id": "frames", "frames": true, "style": S{"width": 100, "height": 100}}))
	},
	"display": func() Child {
		type person struct {
			Name string
			Age  int
		}
		return Window(Props{"title": "display", "width": 800, "height": 600},
			Skeleton(Props{"width": 120}),
			Spinner(Props{"size": 24, "label": "Busy"}),
			Avatar(Props{"id": "ava", "fallback": "AB", "size": 30}),
			Avatar(Props{"src": "https://example.com/a.png"}),
			Breadcrumb(Props{"id": "crumbs", "separator": "›", "items": []BreadcrumbItem{{Label: "Home", OnClick: func() {}}, {Label: "Docs", Disabled: true, OnClick: func() {}}, {Label: "Page"}}}),
			Breadcrumb(Props{"items": []BreadcrumbItem{{Label: "A"}, {Label: "B"}}, "separator": Icon(Props{"name": "chevron-right"}), "style": S{"textDirection": "rtl"}}),
			Pagination(Props{"id": "pages", "page": 5, "pageCount": 10, "onPageChange": func(int) {}}),
			Calendar(Props{"id": "cal", "month": "2024-02", "value": "2024-02-29", "min": "2024-02-03", "weekStartsOn": 1, "isDateDisabled": func(date string) bool { return strings.HasSuffix(date, "10") }}),
			Calendar(Props{"id": "span", "month": "2024-04", "rangeStart": "2024-03-28", "rangeEnd": "2024-04-03", "min": "2024-04-02", "autoFocus": true}),
			DatePicker(Props{"id": "picker", "open": true, "month": "2024-03", "value": "2024-03-05"}),
			Collapsible(Props{"id": "more", "open": true, "trigger": Text(nil, "More")}, Text(nil, "Hidden")),
			Table(Props{"id": "people", "columns": []TableColumn{{Key: "name", Header: "Name", Field: "Name"}, {Key: "age", Header: "Age", Field: "Age", Width: 60, Align: "end"}},
				"data": []person{{"Ann", 31}, {"Bo", 0}}, "rowKey": func(row any, _ int) any { return row.(person).Name }, "onRowClick": func(any, int) {}}),
			DataTable(Props{"columns": []TableColumn{{Key: "x", Header: "X"}}, "data": []any{}}))
	},
	"advanced": func() Child {
		return Window(Props{"title": "advanced", "width": 800, "height": 600},
			Carousel(Props{"id": "slides", "index": 1, "loop": true, "items": []CarouselItem{{Value: "a", Content: Text(nil, "A")}, {Value: "b", Content: Text(nil, "B"), Label: "Second"}}}),
			Chart(Props{"id": "bars", "data": []ChartDatum{{Label: "Mon", Value: 3}, {Label: "Tue", Value: 0, Color: "#ff0000"}}, "max": 4}),
			NavigationMenu(Props{"id": "nav", "value": "docs", "openValue": "learn", "items": []NavigationMenuItem{{Value: "home", Label: "Home"},
				{Value: "learn", Label: "Learn", Links: []NavigationMenuLink{{Value: "docs", Label: "Docs", Description: "Read"}, {Value: "api", Label: "API", Disabled: true}}}}}),
			Resizable(Props{"id": "split", "size": 30, "first": Text(nil, "Left"), "second": Text(nil, "Right"), "onSizeChange": func(float64) {}}),
			Sidebar(Props{"id": "side", "value": "inbox", "header": Text(nil, "Mail"), "items": []SidebarItem{{Value: "inbox", Label: "Inbox", Icon: "check", Badge: Text(nil, "3")}, {Value: "sent", Label: "sent"}}}),
			Sidebar(Props{"id": "narrow", "collapsed": true, "items": []SidebarItem{{Value: "inbox", Label: "Inbox"}}}),
			Questionnaire(Props{"id": "quiz", "current": 1, "values": map[string]any{"name": "Ann", "color": []string{"red"}}, "questions": []QuestionnaireQuestion{
				{ID: "name", Title: "Name", Type: "text"},
				{ID: "color", Title: "Colors", Description: "Pick", Type: "multiple", Required: true, Options: []RadioOption{{Value: "red", Label: "Red"}, {Value: "blue", Label: "Blue"}}}}}),
			Questionnaire(Props{"id": "pick", "current": 0, "values": map[string]any{}, "questions": []QuestionnaireQuestion{{ID: "one", Title: "One", Type: "single", Options: []RadioOption{{Value: "a", Label: "A"}}}}}))
	},
	"chat": func() Child {
		return Window(Props{"title": "chat", "width": 800, "height": 600},
			Attachment(Props{"id": "file", "name": "a.pdf", "size": "2 MB", "status": "uploading", "progress": 40, "onRemove": func() {}}),
			Attachment(Props{"name": "b.pdf", "status": "error"}),
			Bubble(Props{"side": "outgoing"}, "Hi ", Text(Props{"color": "#ff0000"}, "red")),
			Marker(Props{"label": "Today"}),
			Message(Props{"id": "m1", "side": "outgoing", "author": "ann lee", "timestamp": "9:00", "actions": Button(nil, "Reply")}, "Hello"),
			Message(Props{"avatarSrc": "https://example.com/a.png", "bubbleVariant": "secondary"}, Column(nil, Text(nil, "Nested"))),
			MessageScroller(Props{"height": 200, "gap": 4}, Text(nil, "Line")))
	},
	"desktop": func() Child {
		rows := []map[string]any{{"id": 1, "name": "alpha", "size": 3}, {"id": 2, "name": "beta", "size": 10}, {"id": 3, "name": "Gamma", "size": 2}}
		return Window(Props{"title": "desktop", "width": 800, "height": 600},
			TreeView(Props{"id": "tree", "expandedIds": []string{"root"}, "selectedId": "leaf", "nodes": []TreeNode{
				{ID: "root", Label: "Root", Icon: "check", Children: []TreeNode{{ID: "leaf", Label: "Leaf"}, {ID: "off", Label: "Off", Disabled: true}}},
				{ID: "closed", Label: "Closed", Children: []TreeNode{{ID: "inner", Label: "Inner"}}}}}),
			TreeView(Props{"id": "multi", "selectionMode": "multiple", "selectedIds": []string{"a"}, "nodes": []TreeNode{{ID: "a", Label: "A"}}, "style": S{"textDirection": "rtl"}}),
			DataGrid(Props{"id": "grid", "height": 200, "rowHeight": 30, "sort": &DataGridSort{Column: "name", Direction: "desc"}, "selectionMode": "multiple",
				"selectedKeys": []any{2}, "rowKey": func(row any, _ int) any { return row.(map[string]any)["id"] },
				"columns": []DataGridColumn{{Key: "name", Header: "Name", Sortable: true}, {Key: "size", Header: "Size", Align: "end", Width: 80}},
				"rows":    rows, "filter": "a"}),
			DataGrid(Props{"columns": []DataGridColumn{{Key: "x", Header: "X"}}, "rows": []any{}, "rowKey": func(_ any, index int) any { return index }}))
	},
	"dataGrid": func() Child {
		rows := []map[string]any{{"id": 1, "name": "alpha", "size": 3}, {"id": 2, "name": "beta", "size": 10}, {"id": 3, "name": "Gamma", "size": 2}}
		rowKey := func(row any, _ int) any { return row.(map[string]any)["id"] }
		return Window(Props{"title": "data grid", "width": 800, "height": 600},
			DataGrid(Props{"id": "wide", "height": 160, "rowHeight": 30, "rowKey": rowKey, "rows": rows, "selectionMode": "single", "selectedKeys": []any{2},
				"sort": &DataGridSort{Column: "name", Direction: "asc"},
				"columns": []DataGridColumn{
					{Key: "size", Header: "Size", Width: 70, Frozen: "end", Align: "end"},
					{Key: "name", Header: "Name", Width: 120, Frozen: "start", Sortable: true, Resizable: true, MinWidth: 60, MaxWidth: 300},
					{Key: "id", Header: "Id", Reorderable: true},
					{Key: "note", Header: "Note", Width: 200, Resizable: true, Reorderable: true}}}),
			DataGrid(Props{"id": "edit", "height": 160, "rowHeight": 30, "rowKey": rowKey, "rows": rows, "selectionMode": "multiple", "selectedKeys": []any{1},
				"style":   S{"textDirection": "rtl"},
				"columns": []DataGridColumn{{Key: "name", Header: "Name", Editable: true, Frozen: "start", Width: 100}, {Key: "size", Header: "Size", Sortable: true}}}),
			DataGrid(Props{"height": 120, "rowKey": rowKey, "rows": []any{}, "columns": []DataGridColumn{{Key: "name", Header: "Name", Width: 90, Resizable: true}}}))
	},
	"misc": func() Child {
		return Window(Props{"title": "misc", "width": 800, "height": 600},
			Portal(Props{"id": "layer"}, Text(nil, "Over")),
			ScrollArea(Props{"id": "area", "style": S{"height": 50}}, Text(nil, "Scrolled")),
			List(Props{"id": "list", "gap": 3, "items": []string{"x", "y"}, "renderItem": func(item any, _ int) Child { return Text(nil, item) }, "keyForItem": func(item any, _ int) any { return item }}),
			Overflow(Props{"id": "tools", "items": []string{"a", "b"}, "gap": 4, "max": 300, "renderItem": func(item any, _ int) Child { return Text(nil, item) },
				"renderOverflow": func(hidden []any) Child { return Text(nil, len(hidden)) }}),
			E(AnimatePresence, Props{"id": "fade", "present": true, "enter": S{"opacity": 0}, "exit": S{"opacity": 0}}, View(Props{"id": "fading", "style": S{"opacity": 1}})))
	},
	"overlays": func() Child {
		return Window(Props{"title": "overlays", "width": 800, "height": 600},
			Popover(Props{"id": "pop", "open": true, "trigger": Button(nil, "Open"), "side": "top"}, Text(nil, "Body")),
			ContextMenu(Props{"id": "ctx", "open": true, "trigger": Text(nil, "Area"), "items": []DropdownMenuItem{{Value: "copy", Label: "Copy", Shortcut: "Ctrl+C"}, {Value: "cut", Label: "Cut", Disabled: true}}}),
			Combobox(Props{"id": "combo", "open": true, "query": "ap", "options": []ComboboxOption{{Value: "apple", Label: "Apple"}, {Value: "pear", Label: "Pear", Keywords: []string{"fruit"}}}}),
			Command(Props{"id": "cmd", "query": "", "items": []CommandItem{{Value: "new", Label: "New", Group: "File", Shortcut: "Ctrl+N"}, {Value: "quit", Label: "Quit"}}}),
			Flyout(Props{"id": "fly", "open": true, "placement": "right-end", "anchor": Button(nil, "Anchor")}, Text(nil, "Flown")),
			AlertDialog(Props{"open": true, "title": "Delete?", "description": "It goes for good"}),
			Sheet(Props{"open": true, "side": "left", "title": "Panel", "description": "Side"}, Text(nil, "Sheet body")),
			Dialog(Props{"open": true, "title": "Rename", "description": "New name"}, Text(nil, "Dialog body")),
			Drawer(Props{"open": true, "title": "Drawer"}, Text(nil, "Drawer body")),
			CommandPalette(Props{"id": "palette", "open": true, "query": "n", "items": []CommandItem{{Value: "new", Label: "New"}, {Value: "near", Label: "Near", Group: "Go"}}}),
			HoverCard(Props{"id": "hover", "open": true, "trigger": Text(nil, "Name")}, Text(nil, "Card")),
			Menubar(Props{"id": "mb", "openMenu": "edit", "menus": []MenubarMenu{{Value: "file", Label: "File", Items: []MenubarItem{{Value: "open", Label: "Open"}}},
				{Value: "edit", Label: "Edit", Items: []MenubarItem{{Value: "undo", Label: "Undo", Shortcut: "Ctrl+Z", Checked: &fixtureTrue}}}}}))
	},
}

var fixtureTrue = true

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
	for _, name := range []string{"variants", "inline", "html", "filters", "glass", "bar", "audio", "pointer", "biglist", "controls", "keys", "interactivity", "editing", "textclient", "svgtext", "motion", "rtl", "components", "aria", "layout", "forms", "menus", "canvas", "scene", "overlays", "display", "advanced", "chat", "desktop", "dataGrid", "misc"} {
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
