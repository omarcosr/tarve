package tarve

import (
	"strings"
	"testing"
)

var testPalette = map[string]any{
	"canvas": "#000000", "canvasText": "#ffffff", "highlight": "#1aebff", "highlightText": "#000000",
	"buttonFace": "#000000", "buttonText": "#ffffff", "grayText": "#3ff23f", "linkText": "#ffff00",
}

// askingSystem answers every ask with answer and counts the asks; restore puts the defaults back.
func askingSystem(t *testing.T, answer map[string]any) *int {
	asked := 0
	setSystemAppearanceSource(func() map[string]any {
		asked++
		return answer
	})
	t.Cleanup(func() {
		setSystemAppearanceSource(nil)
		setEnvironment(map[string]any{"fontScale": 1.0, "pointer": defaultPointer()})
	})
	return &asked
}

func compiledStyle(view func() Child, id string) S {
	return compileTree(view, false, "auto", nil, true, &Size{400, 300}, nil).Nodes[id].Style
}

func TestAnAppThatReadsNoneOfTheSystemsLookNeverAsksForIt(t *testing.T) {
	asked := askingSystem(t, map[string]any{"colorScheme": "dark", "accentColor": "#ff0000"})
	compiledStyle(func() Child {
		return Window(Props{"title": "a", "theme": DarkTheme}, View(Props{"id": "box", "style": S{"background": T.Primary, "dark": S{"opacity": 0.5}}}))
	}, "box")
	if *asked != 0 {
		t.Fatalf("asked the system %d times", *asked)
	}
}

func TestTheSystemThemeFollowsTheSystemsSetting(t *testing.T) {
	askingSystem(t, map[string]any{"colorScheme": "dark"})
	view := func() Child {
		return Window(Props{"title": "a", "theme": "system"}, View(Props{"id": "box", "style": S{"background": T.Background, "dark": S{"borderColor": "#ff0000"}}}))
	}
	if s := compiledStyle(view, "box"); s["background"] != DarkTheme.Colors["background"] || s["borderColor"] != "#ff0000" || ColorScheme() != "dark" {
		t.Fatalf("dark system: %v, ColorScheme %s", s, ColorScheme())
	}
	if !setSystemAppearance(map[string]any{"colorScheme": "light"}) {
		t.Fatal("a new colour scheme is a change")
	}
	if s := compiledStyle(view, "box"); s["background"] != LightTheme.Colors["background"] || s["borderColor"] != nil || ColorScheme() != "light" {
		t.Fatalf("light system: %v", s)
	}
	pair := SystemThemes{Light: LightTheme, Dark: CreateTheme(DarkTheme, ThemeOverrides{Colors: map[string]string{"background": "#101010"}})}
	setSystemAppearance(map[string]any{"colorScheme": "dark"})
	if s := compiledStyle(func() Child {
		return Window(Props{"title": "a", "theme": pair}, View(Props{"id": "box", "style": S{"background": T.Background}}))
	}, "box"); s["background"] != "#101010" {
		t.Fatalf("pair: %v", s)
	}
}

func TestTheAccentTokenIsTheSystemsAccentColour(t *testing.T) {
	askingSystem(t, map[string]any{"colorScheme": "light", "accentColor": "#FF0000"})
	view := func() Child {
		return Window(Props{"title": "a"}, View(Props{"id": "box", "style": S{"background": T.Accent, "foreground": T.AccentForeground, "borderColor": "AccentColor"}}))
	}
	if s := compiledStyle(view, "box"); s["background"] != "#ff0000" || s["foreground"] != "#ffffff" || s["borderColor"] != "#ff0000" {
		t.Fatalf("accent: %v", s)
	}
	setSystemAppearance(map[string]any{"colorScheme": "light", "accentColor": "#ffd700"})
	if s := compiledStyle(view, "box"); s["background"] != "#ffd700" || s["foreground"] != "#000000" {
		t.Fatalf("changed accent: %v", s)
	}
	setSystemAppearance(map[string]any{"colorScheme": "light"})
	if s := compiledStyle(view, "box"); s["background"] != AccentFallback {
		t.Fatalf("no accent: %v", s)
	}
	brand := CreateTheme(LightTheme, ThemeOverrides{Colors: map[string]string{"accent": "#00aa00"}})
	if s := compiledStyle(func() Child {
		return Window(Props{"title": "a", "theme": brand}, View(Props{"id": "box", "style": S{"background": T.Accent}}))
	}, "box"); s["background"] != "#00aa00" {
		t.Fatalf("a theme's own accent: %v", s)
	}
}

func TestContrastVariantsAndBuiltInControlsFollowTheContrastSettings(t *testing.T) {
	askingSystem(t, map[string]any{"colorScheme": "light"})
	view := func() Child {
		return Window(Props{"title": "a"},
			View(Props{"id": "box", "style": S{"borderColor": "#cccccc", "contrastMore": S{"borderColor": "#000000"}, "forcedColors": S{"borderColor": "CanvasText"}}}),
			Button(Props{"id": "save"}, "Save"))
	}
	ring := func(tree *CompiledTree) any { return tree.Nodes["save"].Style["focusVisible"].(S)["outlineColor"] }
	compile := func() *CompiledTree { return compileTree(view, false, "auto", nil, true, &Size{400, 300}, nil) }
	plain := compile()
	if plain.Nodes["box"].Style["borderColor"] != "#cccccc" || ring(plain) != LightTheme.Colors["ring"] {
		t.Fatalf("plain: %v ring %v", plain.Nodes["box"].Style, ring(plain))
	}
	setEnvironment(map[string]any{"fontScale": 1.0, "pointer": "fine", "highContrast": true})
	more := compile()
	if more.Nodes["box"].Style["borderColor"] != "#000000" || ring(more) != LightTheme.Colors["foreground"] || !SystemAppearance().HighContrast {
		t.Fatalf("more contrast: %v ring %v", more.Nodes["box"].Style, ring(more))
	}
	setEnvironment(map[string]any{"fontScale": 1.0, "pointer": "fine", "highContrast": true, "forcedColors": testPalette})
	forced := compile()
	if forced.Nodes["box"].Style["borderColor"] != "#ffffff" || ring(forced) != "#1aebff" || SystemAppearance().ForcedColors["canvas"] != "#000000" {
		t.Fatalf("forced colours: %v ring %v", forced.Nodes["box"].Style, ring(forced))
	}
}

func TestTheWindowCarriesAControlsFocusRingForTheScrollAreaNavigateFocusRestsOn(t *testing.T) {
	askingSystem(t, map[string]any{"colorScheme": "light"})
	rings := func(theme *Theme) (stop, control S) {
		tree := compileTree(func() Child {
			return Window(Props{"title": "a", "theme": theme}, Button(Props{"id": "save"}, "Save"))
		}, false, "auto", nil, true, &Size{400, 300}, nil)
		stop, _ = tree.Root.Style["focusVisible"].(S)
		control, _ = tree.Nodes["save"].Style["focusVisible"].(S)
		return stop, control
	}
	same := func(name string, theme *Theme, color string) S {
		stop, control := rings(theme)
		if stop == nil || !sameValue(stop, control) || stop["outlineColor"] != color {
			t.Fatalf("%s: the window's ring %v, a control's %v, want colour %s", name, stop, control, color)
		}
		return stop
	}
	custom := CreateTheme(LightTheme, ThemeOverrides{FocusOutline: map[string]any{"outlineWidth": 3, "outlineStyle": "dashed"}})
	same("light", LightTheme, LightTheme.Colors["ring"])
	same("dark", DarkTheme, DarkTheme.Colors["ring"])
	if stop := same("custom", custom, LightTheme.Colors["ring"]); stop["outlineWidth"] != 3 || stop["outlineStyle"] != "dashed" {
		t.Fatalf("a theme's own outline: %v", stop)
	}
	setEnvironment(map[string]any{"fontScale": 1.0, "pointer": "fine", "highContrast": true})
	same("light, more contrast", LightTheme, LightTheme.Colors["foreground"])
	same("dark, more contrast", DarkTheme, DarkTheme.Colors["foreground"])
	setEnvironment(map[string]any{"fontScale": 1.0, "pointer": "fine", "highContrast": true, "forcedColors": testPalette})
	same("forced colours", LightTheme, "#1aebff")
}

func TestAWindowsOwnFocusRingIsKeptAsAControlsIsTheThemeFillingOnlyWhatItLeavesOut(t *testing.T) {
	askingSystem(t, map[string]any{"colorScheme": "light"})
	red := S{"outlineColor": "#ff0000", "outlineWidth": 4}
	tree := compileTree(func() Child {
		return Window(Props{"title": "a", "theme": LightTheme, "style": S{"focusVisible": red}}, Button(Props{"id": "save", "style": S{"focusVisible": red}}, "Save"))
	}, false, "auto", nil, true, &Size{400, 300}, nil)
	stop, _ := tree.Root.Style["focusVisible"].(S)
	control, _ := tree.Nodes["save"].Style["focusVisible"].(S)
	if want := merge(LightTheme.FocusOutline, red); !sameValue(stop, control) || !sameValue(stop, want) {
		t.Fatalf("the window's ring %v, a control's %v, want %v", stop, control, want)
	}
}

func TestNotForcedColorsStylesApplyWheneverNoPaletteIsForced(t *testing.T) {
	askingSystem(t, map[string]any{"colorScheme": "light"})
	view := func() Child {
		return Window(Props{"title": "a"}, View(Props{"id": "box", "style": S{"borderColor": "#cccccc", "notForcedColors": S{"borderColor": "#000000"}}}))
	}
	if s := compiledStyle(view, "box"); s["borderColor"] != "#000000" {
		t.Fatalf("no palette forced: %v", s)
	}
	setEnvironment(map[string]any{"fontScale": 1.0, "pointer": "fine", "highContrast": true, "forcedColors": testPalette})
	if s := compiledStyle(view, "box"); s["borderColor"] != "#cccccc" {
		t.Fatalf("a forced palette: %v", s)
	}
}

func TestASystemColoursNameIsAColourUnderAColourKeyOnly(t *testing.T) {
	asked := askingSystem(t, map[string]any{"colorScheme": "light", "accentColor": "#ff0000"})
	s := compiledStyle(func() Child {
		return Window(Props{"title": "a"}, View(Props{"id": "box", "style": S{"fontFamily": "Canvas", "gridColumn": "highlight"}}))
	}, "box")
	if s["fontFamily"] != "Canvas" || s["gridColumn"] != "highlight" || *asked != 0 {
		t.Fatalf("non-colour keys: %v, asked the system %d times", s, *asked)
	}
	if s := compiledStyle(func() Child {
		return Window(Props{"title": "a"}, View(Props{"id": "box", "style": S{"borderColor": "AccentColor"}}))
	}, "box"); s["borderColor"] != "#ff0000" {
		t.Fatalf("a colour key: %v", s)
	}
}

func TestABuiltInFieldsSelectionTurnsTheInactiveSelectionColour(t *testing.T) {
	tree := compileTree(func() Child {
		return Window(Props{"title": "a", "theme": DarkTheme}, Input(Props{"id": "plain"}), Input(Props{"id": "own", "style": S{"selectionColor": "#ff0000"}}))
	}, false, "auto", nil, true, &Size{400, 300}, nil)
	plain, own := tree.Nodes["plain"].Style, tree.Nodes["own"].Style
	inactive, _ := plain["inactive"].(S)
	if plain["selectionColor"] != "#1e3a5f" || inactive["selectionColor"] != "#393939" {
		t.Fatalf("a field's theme selection: %v", plain)
	}
	if own["selectionColor"] != "#ff0000" || own["inactive"] != nil {
		t.Fatalf("a caller's selection colour: %v", own)
	}
}

// contrastBridge answers tarve_contrast with contrast, counts the asks for the system's look, and
// keeps the document the window opens from.
type contrastBridge struct {
	bytesBridge
	contrast map[string]any
	asked    int
}

func (b *contrastBridge) systemContrast() map[string]any { return b.contrast }

func (b *contrastBridge) systemAppearance() map[string]any {
	b.asked++
	return map[string]any{"colorScheme": "light"}
}

// startCounting starts view on bridge, counting its renders.
func startCounting(t *testing.T, bridge *contrastBridge) (renders int) {
	askingSystem(t, nil)
	view := func() Child {
		renders++
		return Window(Props{"title": "t"}, View(Props{"id": "box", "style": S{"background": T.Background}}))
	}
	if _, err := startApp(view, Options{}, bridge); err != nil {
		t.Fatal(err)
	}
	return renders
}

func TestTheFirstViewCompilesAgainstTheSystemsForcedPalette(t *testing.T) {
	bridge := &contrastBridge{contrast: map[string]any{"highContrast": true, "forcedColors": testPalette}}
	startCounting(t, bridge)
	if !strings.Contains(bridge.doc, `"background":"#000000"`) || strings.Contains(bridge.doc, LightTheme.Colors["background"]) {
		t.Fatalf("the first document is not in the forced palette: %s", bridge.doc)
	}
}

func TestWithNoContrastSettingOnTheFirstViewCompilesOnceAndAsksNothing(t *testing.T) {
	bridge := &contrastBridge{}
	renders := startCounting(t, bridge)
	if renders != 1 || bridge.asked != 0 || !strings.Contains(bridge.doc, LightTheme.Colors["background"]) {
		t.Fatalf("%d renders, %d asks for the system's look, document %s", renders, bridge.asked, bridge.doc)
	}
}

func TestContrastStylesAskForTheSystemsLook(t *testing.T) {
	asked := askingSystem(t, map[string]any{"colorScheme": "light", "highContrast": true})
	s := compiledStyle(func() Child {
		return Window(Props{"title": "a"}, View(Props{"id": "box", "style": S{"borderColor": "#cccccc", "contrastMore": S{"borderColor": "#000000"}}}))
	}, "box")
	if s["borderColor"] != "#000000" || *asked != 1 {
		t.Fatalf("contrast-more: %v, asked the system %d times", s, *asked)
	}
}

func TestAThemeWithoutAnInactiveSelectionTakesItsSelectionsGrey(t *testing.T) {
	field := func(theme *Theme) any {
		tree := compileTree(func() Child {
			return Window(Props{"title": "a", "theme": theme}, Input(Props{"id": "field"}))
		}, false, "auto", nil, true, &Size{400, 300}, nil)
		inactive, _ := tree.Nodes["field"].Style["inactive"].(S)
		return inactive["selectionColor"]
	}
	older := CreateTheme(LightTheme, ThemeOverrides{})
	delete(older.Colors, "selectionInactive")
	// #dbeafe's relative luminance is #e8e8e8's, the built-in light theme's.
	if got := field(older); got != "#e8e8e8" {
		t.Fatalf("a theme written before selectionInactive: %v", got)
	}
	// Red's relative luminance, 0.2126, is #7f7f7f's.
	if got := field(CreateTheme(LightTheme, ThemeOverrides{Colors: map[string]string{"selection": "#ff0000"}})); got != "#7f7f7f" {
		t.Fatalf("a new selection: %v", got)
	}
	if got := field(CreateTheme(LightTheme, ThemeOverrides{Colors: map[string]string{"selection": "#ff0000", "selectionInactive": "#123456"}})); got != "#123456" {
		t.Fatalf("a theme's own inactive selection: %v", got)
	}
	// A token's colour, however the theme writes it. #3b82f6's relative luminance, 0.2355, is
	// #858585's (rgb() keeps its alpha); blue's, 0.0722, #4c4c4c's.
	for primary, grey := range map[string]string{"#3B82F6": "#858585", "rgb(59 130 246)": "#858585ff", "blue": "#4c4c4c"} {
		theme := CreateTheme(LightTheme, ThemeOverrides{Colors: map[string]string{"primary": primary, "selection": T.Primary}})
		if got := field(theme); got != grey {
			t.Fatalf("a selection through a token of %s: %v", primary, got)
		}
	}
}

func TestAnElementsInactiveStyleTakesCSSNames(t *testing.T) {
	s := compiledStyle(func() Child {
		return Window(Props{"title": "a"}, E("div", Props{"id": "box", "style": S{"inactive": S{"backgroundColor": "#eeeeee", "color": "#555555"}}}))
	}, "box")
	inactive, _ := s["inactive"].(S)
	if inactive["background"] != "#eeeeee" || inactive["foreground"] != "#555555" || inactive["backgroundColor"] != nil {
		t.Fatalf("inactive: %v", s["inactive"])
	}
}

func TestAnElementsGroupHoverAndFocusWithinStylesTakeCSSNames(t *testing.T) {
	s := compiledStyle(func() Child {
		return Window(Props{"title": "a"}, E("div", Props{"id": "box", "style": S{
			"groupHover":  S{"backgroundColor": "#eeeeee", "color": "#555555"},
			"focusWithin": S{"backgroundColor": "#dddddd", "color": "#444444"},
		}}))
	}, "box")
	for state, want := range map[string][2]string{"groupHover": {"#eeeeee", "#555555"}, "focusWithin": {"#dddddd", "#444444"}} {
		got, _ := s[state].(S)
		if got["background"] != want[0] || got["foreground"] != want[1] || got["backgroundColor"] != nil || got["color"] != nil {
			t.Fatalf("%s: %v", state, s[state])
		}
	}
}

func TestAnElementsGroupActiveStyleResolvesAsItsOtherStatesDo(t *testing.T) {
	s := compiledStyle(func() Child {
		return Window(Props{"title": "a"}, E("div", Props{"id": "box", "style": S{"background": "var(--primary)",
			"groupActive": S{"backgroundColor": "#eeeeee", "color": "#555555", "borderColor": "var(--primary)"}}}))
	}, "box")
	active, _ := s["groupActive"].(S)
	if active["background"] != "#eeeeee" || active["foreground"] != "#555555" || active["backgroundColor"] != nil ||
		s["background"] == "var(--primary)" || active["borderColor"] != s["background"] {
		t.Fatalf("groupActive: %v, background: %v", s["groupActive"], s["background"])
	}
}

func TestSystemAppearanceListenersHearChanges(t *testing.T) {
	askingSystem(t, map[string]any{"colorScheme": "light"})
	var seen []SystemAppearanceInfo
	stop := OnSystemAppearanceChange(func(a SystemAppearanceInfo) { seen = append(seen, a) })
	defer stop()
	if setSystemAppearance(map[string]any{"colorScheme": "light"}) {
		t.Fatal("the same look is no change")
	}
	if setSystemAppearance(map[string]any{"colorScheme": "dark", "accentColor": "#123456"}) {
		emitSystemAppearance(func(err error) { t.Fatal(err) })
	}
	if len(seen) != 1 || seen[0].ColorScheme != "dark" || seen[0].AccentColor != "#123456" {
		t.Fatalf("seen %+v", seen)
	}
}

func TestAMemoRendersAgainOnlyWhenItsInputsChangeUnderEveryTheme(t *testing.T) {
	askingSystem(t, map[string]any{"colorScheme": "light", "accentColor": "#ff0000"})
	type input struct {
		theme *Theme
		text  string
	}
	// memoRenders renders a Window holding a Memo once per input and counts the Memo's renders.
	memoRenders := func(inputs ...input) int {
		renders := 0
		label := NewMemo(func(p Props) Child { renders++; return Text(Props{"id": "label"}, p["text"]) }, nil)
		var now input
		r := NewTestRenderer(func() Child {
			return Window(Props{"title": "t", "theme": now.theme}, E(label, Props{"text": now.text}))
		})
		for _, now = range inputs {
			r.Render()
		}
		return renders
	}
	for _, c := range []struct {
		name  string
		theme *Theme
		look  func()
	}{
		{"light", LightTheme, nil},
		{"dark", DarkTheme, nil},
		{"more contrast", DarkTheme, func() { setEnvironment(map[string]any{"fontScale": 1.0, "pointer": "fine", "highContrast": true}) }},
		{"forced palette", LightTheme, func() {
			setEnvironment(map[string]any{"fontScale": 1.0, "pointer": "fine", "highContrast": true, "forcedColors": testPalette})
		}},
		{"system colours read", LightTheme, func() {
			setEnvironment(map[string]any{"fontScale": 1.0, "pointer": "fine"})
			compiledStyle(func() Child {
				return Window(Props{"title": "a"}, View(Props{"id": "box", "style": S{"borderColor": "AccentColor"}}))
			}, "box")
			setSystemAppearance(map[string]any{"colorScheme": "light", "accentColor": "#00ff00"})
		}},
	} {
		t.Run(c.name, func(t *testing.T) {
			if c.look != nil {
				c.look()
			}
			if n := memoRenders(input{c.theme, "a"}, input{c.theme, "a"}, input{c.theme, "a"}, input{c.theme, "b"}, input{c.theme, "b"}); n != 2 {
				t.Fatalf("5 renders with 2 different props rendered the Memo %d times", n)
			}
		})
	}
	if n := memoRenders(input{LightTheme, "a"}, input{DarkTheme, "a"}, input{DarkTheme, "a"}); n != 2 {
		t.Fatalf("3 renders under 2 themes rendered the Memo %d times", n)
	}
}
