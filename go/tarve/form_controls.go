package tarve

import (
	"math"
	"reflect"
	"regexp"
	"strconv"
	"strings"
)

// Form controls of @tarve/core (form-controls.ts, select.ts).

const transparent = "#00000000"

// tintIcon gives an icon without an explicit colour the colour of the text beside it.
func tintIcon(icon Child, color string) Child {
	v, ok := icon.(*VNode)
	if !ok || v == nil || v.Props["color"] != nil {
		return icon
	}
	p := copyProps(v.Props)
	p["color"] = color
	return &VNode{Type: v.Type, Props: p, Key: v.Key, native: v.native, intrinsic: v.intrinsic}
}

// Alert props: title, description, variant ("default", "destructive", "success"), icon, style,
// children and the base props.
func Alert(p Props, kids ...Child) *VNode {
	p = props(p, kids)
	title, description := str(p, "title"), str(p, "description")
	variant := orString(p["variant"], "default")
	icon, children, style := p["icon"], p["children"], styleOf(p)
	without(p, "title", "description", "variant", "icon", "children", "style")
	border, background, foreground := T.Border, T.Card, T.Foreground
	switch variant {
	case "destructive":
		border, foreground = T.Destructive, T.DestructiveText
	case "success":
		border, background, foreground = T.Success, T.SuccessMuted, T.Success
	}
	role := "status"
	if variant == "destructive" {
		role = "alert"
	}
	var label any
	if title != "" {
		label = title
	} else if description != "" {
		label = description
	}
	var titleText, descText Child
	if title != "" {
		titleText = Text(Props{"weight": 600, "color": foreground, "children": title})
	}
	if description != "" {
		color := foreground
		if variant == "default" {
			color = T.MutedForeground
		}
		descText = Text(Props{"size": 13, "color": color, "children": description})
	}
	p["control"], p["gap"], p["align"] = S{"role": role, "label": label}, 10, "start"
	p["style"] = merge(S{"width": "100%", "padding": 14, "radius": RadiusMd, "borderWidth": 1, "borderColor": border, "background": background}, style)
	p["children"] = []Child{tintIcon(icon, foreground), Column(Props{"gap": 3, "flex": 1, "children": []Child{titleText, descText, children}})}
	return Row(p)
}

// AspectRatio props: ratio (> 0), width (320), style, children.
func AspectRatio(p Props, kids ...Child) *VNode {
	p = props(p, kids)
	ratio := numOr(p, "ratio", math.NaN())
	if !finite(ratio) || ratio <= 0 {
		panic("tarve: AspectRatio ratio must be greater than zero")
	}
	width := p["width"]
	if width == nil {
		width = 320
	}
	if w, ok := num(width); ok && (!finite(w) || w <= 0) {
		panic("tarve: AspectRatio width must be greater than zero")
	}
	style := styleOf(p)
	without(p, "ratio", "width", "style")
	p["style"] = merge(S{"position": "relative"}, style, S{"width": width, "height": nil, "aspectRatio": ratio})
	return View(p)
}

// ButtonGroup props: orientation ("horizontal"), gap (0), style, children.
func ButtonGroup(p Props, kids ...Child) *VNode {
	p = props(p, kids)
	orientation := orString(p["orientation"], "horizontal")
	gap := p["gap"]
	if gap == nil {
		gap = 0
	}
	without(p, "orientation")
	p["control"], p["gap"] = S{"role": "group", "orientation": orientation}, gap
	if orientation == "horizontal" {
		return Row(p)
	}
	return Column(p)
}

// Empty props: title, description, icon, action, style, children.
func Empty(p Props, kids ...Child) *VNode {
	p = props(p, kids)
	title, description, icon, action, children, style := p["title"], str(p, "description"), p["icon"], p["action"], p["children"], styleOf(p)
	without(p, "title", "description", "icon", "action", "children", "style")
	var desc Child
	if description != "" {
		desc = Text(Props{"size": 13, "color": T.MutedForeground, "style": S{"textAlign": "center"}, "children": description})
	}
	p["gap"], p["align"] = 10, "center"
	p["style"] = merge(S{"width": "100%", "minHeight": 180, "padding": 24, "justify": "center", "borderWidth": 1, "borderColor": T.Border,
		"radius": RadiusLg, "background": T.Card}, style)
	p["children"] = []Child{icon, Text(Props{"size": 16, "weight": 600, "style": S{"textAlign": "center"}, "children": title}), desc, children, action}
	return Column(p)
}

// labelable are the elements a label can label (HTML "labelable elements").
var labelable = set("button", "input", "meter", "progress", "select", "textarea")

func childList(c Child) []Child {
	var out []Child
	var walk func(Child)
	walk = func(c Child) {
		switch v := c.(type) {
		case nil, bool:
		case []Child:
			for _, x := range v {
				walk(x)
			}
		default:
			out = append(out, c)
		}
	}
	walk(c)
	return out
}

func isLabelable(c Child) bool {
	v, ok := c.(*VNode)
	if !ok || v == nil {
		return false
	}
	t, _ := v.Type.(string)
	return labelable[t]
}

// labelText is a label's children without the controls among them: the text that names its control.
func labelText(children Child) Child {
	items := childList(children)
	for _, item := range items {
		if isLabelable(item) {
			var out []Child
			for _, x := range items {
				if !isLabelable(x) {
					out = append(out, x)
				}
			}
			return out
		}
	}
	return children
}

// textOf is the text of child as a control label: its strings and numbers, in order.
func textOf(child Child) string {
	var b strings.Builder
	var collect func(Child)
	collect = func(item Child) {
		switch v := item.(type) {
		case nil, bool:
		case []Child:
			for _, x := range v {
				collect(x)
			}
		case *VNode:
			if v != nil {
				collect(v.Props["children"])
			}
		default:
			if s, ok := jsString(item); ok {
				b.WriteString(s)
			}
		}
	}
	collect(child)
	return b.String()
}

// Label props: required, disabled, onClick, style, children (its text and accessible name).
func Label(p Props, kids ...Child) *VNode {
	p = props(p, kids)
	required, disabled := truthy(p["required"]), truthy(p["disabled"])
	onClick, children, style := p["onClick"], p["children"], styleOf(p)
	without(p, "required", "onClick", "children", "style")
	content := children
	if required {
		list := []Child{}
		if c, ok := children.([]Child); ok {
			list = append(list, c...)
		} else {
			list = append(list, children)
		}
		content = append(list, " *")
	}
	color := T.Foreground
	if disabled {
		color = T.DisabledForeground
	}
	// A control inside the label lies in its text's line.
	label := Text(Props{"size": 13, "weight": 500, "color": color, "children": content})
	var name any
	if text := textOf(labelText(children)); text != "" {
		name = text
	}
	p["control"] = S{"role": "label", "label": name}
	p["children"] = label
	if onClick == nil {
		delete(p, "disabled")
		p["style"] = style
		return View(p)
	}
	p["disabled"], p["onClick"] = trueOrNil(disabled), onClick
	p["style"] = merge(S{"background": transparent}, style)
	return Pressable(p)
}

// formComponents are the controls Field and InputGroup disable with themselves (given lazily:
// E(Input, props…)); a native input or textarea is disabled as it is.
var formComponents = map[uintptr]bool{}

func init() {
	for _, f := range []any{Input, TextArea, Select, NativeSelect, InputGroup, InputOTP, Toggle, ToggleGroup, Checkbox, Switch, RadioGroup, Slider} {
		formComponents[reflect.ValueOf(f).Pointer()] = true
	}
}

func disableFormChild(child Child, disabled bool) Child {
	if !disabled {
		return child
	}
	switch v := child.(type) {
	case []Child:
		out := make([]Child, len(v))
		for i, x := range v {
			out[i] = disableFormChild(x, true)
		}
		return out
	case *VNode:
		if v == nil {
			return child
		}
		disable := false
		switch t := v.Type.(type) {
		case string:
			disable = v.native && (t == "input" || t == "textarea")
		default:
			if rv := reflect.ValueOf(t); rv.Kind() == reflect.Func {
				disable = formComponents[rv.Pointer()]
			}
		}
		p := copyProps(v.Props)
		if disable {
			p["disabled"] = true
		}
		if v.Props["children"] != nil {
			p["children"] = disableFormChild(v.Props["children"], true)
		}
		return &VNode{Type: v.Type, Props: p, Key: v.Key, native: v.native, intrinsic: v.intrinsic}
	}
	return child
}

// Field props: label, description, error, required, disabled (also disables the form controls
// inside, given lazily: E(Input, props…)), id, style, children.
func Field(p Props, kids ...Child) *VNode {
	p = props(p, kids)
	label, labelSet := p["label"].(string)
	description, descSet := p["description"].(string)
	errText, errSet := p["error"].(string)
	required := p["required"] == true
	disabled := truthy(p["disabled"])
	id, children := str(p, "id"), p["children"]
	without(p, "label", "description", "error", "required", "children")
	if id == "" {
		delete(p, "id")
	}
	if labelSet || descSet || errSet || required {
		p["control"] = S{"role": "field", "label": label, "description": description, "required": required}
	} else {
		delete(p, "control")
	}
	sub := func(suffix string) Props {
		if id == "" {
			return Props{}
		}
		return Props{"id": id + suffix}
	}
	var labelNode, descNode, errNode Child
	if label != "" {
		lp := sub("-label")
		lp["required"], lp["disabled"], lp["children"] = trueOrNil(required), p["disabled"], label
		labelNode = Label(lp)
	}
	if description != "" {
		dp := sub("-description")
		dp["size"], dp["color"], dp["children"] = 12, T.MutedForeground, description
		descNode = Text(dp)
	}
	if errText != "" {
		ep := sub("-error")
		ep["control"], ep["size"], ep["color"], ep["children"] = S{"role": "alert", "label": errText}, 12, T.DestructiveText, errText
		errNode = Text(ep)
	}
	p["gap"] = 6
	p["children"] = []Child{labelNode, disableFormChild(children, disabled), descNode, errNode}
	return Column(p)
}

// groupedInput: the group draws the field's border and background; an Input inside it drops its own.
func groupedInput(child Child) Child {
	switch v := child.(type) {
	case []Child:
		out := make([]Child, len(v))
		for i, x := range v {
			out[i] = groupedInput(x)
		}
		return out
	case *VNode:
		if v == nil {
			return child
		}
		isInput := v.native && v.Type == "input"
		if rv := reflect.ValueOf(v.Type); rv.Kind() == reflect.Func && rv.Pointer() == reflect.ValueOf(Input).Pointer() {
			isInput = true
		}
		if !isInput {
			return child
		}
		p := copyProps(v.Props)
		p["style"] = merge(S{"borderWidth": 0, "background": transparent, "padding": S{"left": 0, "right": 0}, "minWidth": 0,
			"focus": S{"outlineWidth": 0}, "focusVisible": S{"outlineWidth": 0}}, styleOf(v.Props))
		return &VNode{Type: v.Type, Props: p, Key: v.Key, native: v.native, intrinsic: v.intrinsic}
	}
	return child
}

// InputGroup props: prefix, suffix, disabled, style, children (an Input, given lazily: E(Input, props…)).
func InputGroup(p Props, kids ...Child) *VNode {
	p = props(p, kids)
	prefix, suffix, disabled, children, style := p["prefix"], p["suffix"], truthy(p["disabled"]), p["children"], styleOf(p)
	without(p, "prefix", "suffix", "children", "style")
	background := T.Input
	if disabled {
		background = T.Disabled
	}
	p["control"], p["gap"] = S{"role": "group"}, 8
	p["style"] = merge(S{"width": "100%", "minHeight": 38, "padding": S{"left": 10, "right": 10}, "borderWidth": 1, "borderColor": T.Border,
		"radius": RadiusSm, "background": background,
		// Presses on the prefix, suffix or padding reach the field, and the group shows its focus.
		"pointerEvents": "delegate", "focus": S{"borderColor": T.Ring},
		"focusVisible": S{"borderColor": T.Ring, "outlineColor": T.Ring, "outlineWidth": 2, "outlineOffset": 2, "outlineStyle": "solid"}}, style)
	p["children"] = []Child{prefix, View(Props{"flex": 1, "children": disableFormChild(groupedInput(children), disabled)}), suffix}
	return Row(p)
}

var digitPattern = regexp.MustCompile(`^[0-9]$`)

// InputOTP props: value, length (6, 1–32), disabled, mask, pattern (*regexp.Regexp, one character:
// ^[0-9]$), onValueChange(string), slotWidth (36), id, style.
func InputOTP(p Props) *VNode {
	p = copyProps(p)
	value := str(p, "value")
	length := int(numOr(p, "length", 6))
	if float64(length) != numOr(p, "length", 6) || length < 1 || length > 32 {
		panic("tarve: InputOTP length must be between 1 and 32")
	}
	pattern := digitPattern
	if re, ok := p["pattern"].(*regexp.Regexp); ok {
		pattern = re
	} else if p["pattern"] != nil {
		panic("tarve: InputOTP pattern must be a *regexp.Regexp")
	}
	slotWidth := numOr(p, "slotWidth", 36)
	if !finite(slotWidth) || slotWidth <= 0 {
		panic("tarve: InputOTP slotWidth must be greater than zero")
	}
	normalized := []rune(value)
	if len(normalized) > length {
		panic("tarve: InputOTP value cannot be longer than length")
	}
	for _, r := range normalized {
		if !pattern.MatchString(string(r)) {
			panic("tarve: InputOTP value must match pattern")
		}
	}
	disabled, mask := p["disabled"], p["mask"] == true
	onValueChange, _ := p["onValueChange"].(func(string))
	id, style := str(p, "id"), styleOf(p)
	without(p, "value", "length", "mask", "pattern", "onValueChange", "slotWidth", "style")
	if id == "" {
		delete(p, "id")
	}
	const slotGap, slotHeight = 8.0, 42.0
	total := float64(length)*slotWidth + float64(length-1)*slotGap
	update := func(input string) {
		var accepted []rune
		for _, r := range input {
			if len(accepted) < length && pattern.MatchString(string(r)) {
				accepted = append(accepted, r)
			}
		}
		if onValueChange != nil {
			onValueChange(string(accepted))
		}
	}
	input := Props{"disabled": disabled, "value": value, "onChange": update,
		"style": S{"position": "absolute", "top": 0, "left": 0, "width": total, "minWidth": total, "height": slotHeight,
			"padding": 0, "borderWidth": 0, "background": transparent, "foreground": transparent,
			"caretColor": transparent, "selectionColor": transparent, "focus": S{"outlineWidth": 0, "outlineOffset": 0}}}
	if id != "" {
		input["id"] = id + "-input"
	}
	slots := make([]Child, length)
	for index := range slots {
		border, char := T.Border, ""
		if index < len(normalized) {
			border, char = T.RingSoft, string(normalized[index])
			if mask {
				char = "•"
			}
		}
		background, color := T.Input, T.Foreground
		if truthy(disabled) {
			background, color = T.Disabled, T.DisabledForeground
		}
		sp := Props{"key": index, "style": S{"width": slotWidth, "minWidth": slotWidth, "height": slotHeight, "align": "center", "justify": "center",
			"borderWidth": 1, "borderColor": border, "radius": RadiusSm, "background": background},
			"children": Text(Props{"size": 16, "weight": 500, "color": color, "children": char})}
		if id != "" {
			sp["id"] = id + "-slot-" + strconv.Itoa(index)
			sp["control"] = S{"role": "otpSlot", "group": id + "-input", "value": index, "max": length - 1}
		}
		slots[index] = View(sp)
	}
	p["disabled"] = disabled
	p["style"] = merge(S{"position": "relative", "width": total, "height": slotHeight}, style)
	p["children"] = []Child{Input(input), Row(Props{"gap": slotGap, "style": S{"width": total, "height": slotHeight}, "children": slots})}
	return View(p)
}

// Item props: title, description, leading, trailing, disabled, selected (*bool or bool), onClick, style.
func Item(p Props) *VNode {
	p = copyProps(p)
	title, description, leading, trailing := p["title"], str(p, "description"), p["leading"], p["trailing"]
	disabled := truthy(p["disabled"])
	selected, hasSelected := p["selected"].(bool)
	onClick, style := p["onClick"], styleOf(p)
	without(p, "title", "description", "leading", "trailing", "selected", "onClick", "style")
	color := T.Foreground
	if disabled {
		color = T.DisabledForeground
	}
	var desc Child
	if description != "" {
		desc = Text(Props{"size": 12, "color": T.MutedForeground, "children": description})
	}
	body := Row(Props{"gap": 10, "style": S{"width": "100%"}, "children": []Child{leading,
		Column(Props{"gap": 2, "flex": 1, "children": []Child{Text(Props{"weight": 500, "color": color, "children": title}), desc}}), trailing}})
	background := transparent
	if selected {
		background = T.Muted
	}
	itemStyle := merge(S{"width": "100%", "minHeight": 44, "padding": S{"left": 10, "right": 10, "top": 8, "bottom": 8}, "background": background}, style)
	p["children"] = body
	if onClick == nil {
		delete(p, "disabled")
		p["style"] = itemStyle
		return View(p)
	}
	if hasSelected {
		p["control"] = S{"role": "option", "label": title, "selected": selected}
	} else {
		p["control"] = S{"role": "button", "label": title}
	}
	p["disabled"], p["onClick"] = trueOrNil(disabled), onClick
	p["style"] = merge(itemStyle, S{"hover": S{"background": T.Muted}})
	return Pressable(p)
}

// Kbd props: style, children (the key's label).
func Kbd(p Props, kids ...Child) *VNode {
	p = props(p, kids)
	children, style := p["children"], styleOf(p)
	p["style"] = merge(S{"minHeight": 22, "padding": S{"left": 6, "right": 6, "top": 2, "bottom": 2}, "borderWidth": 1, "borderColor": T.Border,
		"radius": 4, "background": T.Muted, "shrink": 0}, style)
	p["children"] = Text(Props{"size": 11, "weight": 600, "children": children})
	return View(p)
}

// pressedGlass is the pressed fill of glass toggles: the glass's tint, or the theme's primary.
func pressedGlass(g ControlGlass) (background, foreground string) {
	if g.Tint != "" {
		return g.Tint, "#ffffff"
	}
	return T.Primary + "/88", T.PrimaryForeground
}

// glassLabel is a glass toggle or toggle group item's label in the glass's ink.
func glassLabel(content Child, ink string) Child {
	if _, ok := jsString(content); ok {
		return Text(Props{"weight": 600, "color": ink, "style": S{"transition": S{"foreground": S{"duration": 260, "easing": "easeOut"}}}, "children": content})
	}
	return content
}

// Toggle props: pressed, label, disabled, variant ("default", "outline"), size ("sm", "default",
// "lg"), onPressedChange(bool), glass (true, a variant or ControlGlass), style, children.
func Toggle(p Props, kids ...Child) *VNode {
	p = props(p, kids)
	pressed, label, disabled := p["pressed"] == true, p["label"], truthy(p["disabled"])
	variant, size := orString(p["variant"], "default"), orString(p["size"], "default")
	onPressedChange, _ := p["onPressedChange"].(func(bool))
	glass, hasGlass := resolveGlass(p["glass"])
	children, style := p["children"], styleOf(p)
	without(p, "pressed", "label", "variant", "size", "onPressedChange", "glass", "children", "style")
	height := map[string]float64{"sm": 32, "default": 36, "lg": 40}[size]
	p["disabled"] = trueOrNil(disabled)
	p["control"] = S{"role": "toggle", "label": label, "checked": pressed}
	p["onClick"] = func() {
		if onPressedChange != nil {
			onPressedChange(!pressed)
		}
	}
	if hasGlass {
		plain := glass
		plain.Tint = ""
		// Off, plain glass: the tint is what pressing fills it with.
		s := merge(glassControl(plain, height/2, true, true), S{"height": height, "minWidth": height, "padding": S{"left": 12, "right": 12},
			"direction": "row", "gap": 6, "align": "center", "justify": "center", "disabled": S{"opacity": 0.45}})
		ink := glassInk(glass)
		if pressed {
			background, foreground := pressedGlass(glass)
			s = merge(s, S{"background": background, "foreground": foreground, "hover": S{"transform": "scale(1.02)"}})
			ink = foreground
		}
		p["style"] = merge(s, style)
		p["children"] = glassLabel(children, ink)
		return Pressable(p)
	}
	background := transparent
	if pressed {
		background = T.Secondary
	}
	borderWidth := 0
	if variant == "outline" {
		borderWidth = 1
	}
	p["style"] = merge(S{"height": height, "minWidth": height, "padding": S{"left": 10, "right": 10}, "align": "center", "justify": "center",
		"background": background, "borderWidth": borderWidth, "borderColor": T.Border, "hover": S{"background": T.Muted},
		"disabled": S{"background": T.Disabled, "foreground": T.DisabledForeground}}, style)
	if _, ok := jsString(children); ok {
		color := T.Foreground
		if disabled {
			color = T.DisabledForeground
		}
		children = Text(Props{"weight": 500, "color": color, "children": children})
	}
	p["children"] = children
	return Pressable(p)
}

// ToggleGroupItem is one item of a ToggleGroup; Content replaces the label shown.
type ToggleGroupItem struct {
	Value, Label string
	Content      Child
	Disabled     bool
}

// ToggleGroup props: type ("single" or "multiple"), value (string, or []string for multiple),
// items ([]ToggleGroupItem), disabled, onValueChange (func(string) for single, func([]string) for
// multiple), glass (one capsule holding the items), id, style.
func ToggleGroup(p Props) *VNode { return jsx(toggleGroupType, p) }

// ToggleGroup renders where the compiler reaches it: a glass one keeps where its lens was in its
// scope, as it renders.
var toggleGroupType = &controlType{render: toggleGroup, serial: func(p Props) bool {
	_, glass := resolveGlass(p["glass"])
	return glass
}}

func toggleGroup(p Props, here place) Child {
	p = copyProps(p)
	kind := orString(p["type"], "single")
	items, _ := p["items"].([]ToggleGroupItem)
	disabled := truthy(p["disabled"])
	id, style := str(p, "id"), styleOf(p)
	values := make([]string, len(items))
	for i, item := range items {
		values[i] = item.Value
	}
	assertUniqueValues("ToggleGroup item", values)
	var selected []string
	switch v := p["value"].(type) {
	case string:
		if kind == "multiple" {
			panic("tarve: ToggleGroup multiple value must be an array")
		}
		if v != "" {
			selected = []string{v}
		}
	case []string:
		if kind == "single" {
			panic("tarve: ToggleGroup single value must be a string")
		}
		selected = v
	default:
		if kind == "multiple" {
			panic("tarve: ToggleGroup multiple value must be an array")
		}
	}
	seen := map[string]bool{}
	for _, s := range selected {
		if !containsString(values, s) {
			panic("tarve: ToggleGroup value must reference an existing item")
		}
		if seen[s] {
			panic("tarve: ToggleGroup selected values must be unique")
		}
		seen[s] = true
	}
	onSingle, _ := p["onValueChange"].(func(string))
	onMultiple, _ := p["onValueChange"].(func([]string))
	choose := func(item ToggleGroupItem) {
		if kind == "single" {
			if onSingle != nil {
				if seen[item.Value] {
					onSingle("")
				} else {
					onSingle(item.Value)
				}
			}
			return
		}
		if onMultiple == nil {
			return
		}
		if seen[item.Value] {
			var next []string
			for _, s := range selected {
				if s != item.Value {
					next = append(next, s)
				}
			}
			onMultiple(next)
		} else {
			onMultiple(append(append([]string(nil), selected...), item.Value))
		}
	}
	glass, hasGlass := resolveGlass(p["glass"])
	without(p, "type", "value", "items", "disabled", "onValueChange", "glass", "style")
	if id == "" {
		delete(p, "id")
	}
	if kind == "single" {
		p["control"] = S{"role": "radiogroup", "orientation": "horizontal"}
	} else {
		p["control"] = S{"role": "togglegroup", "orientation": "horizontal"}
	}
	content := func(item ToggleGroupItem) Child {
		if item.Content != nil {
			return item.Content
		}
		return item.Label
	}
	if hasGlass {
		plain := glass
		plain.Tint = ""
		ink := glassInk(plain)
		// As the iOS 26 tab bar: the chosen item is lifted into a drop of glass and takes the accent.
		accent := glass.Tint
		if accent == "" {
			accent = "#007aff"
			if glass.Appearance == "dark" {
				accent = "#0a84ff"
			}
		}
		at := -1
		for i, item := range items {
			if seen[item.Value] {
				at = i
				break
			}
		}
		sliding := kind == "single"
		surface := glassControl(plain, 20, true, false)
		insideVeil, _ := surface["background"].(string)
		insideBlur := fnum(surface["glass"].(S)["blur"])
		// On a change the lens is laid out in its new cell and starts from where the old one was.
		lenses := scopedState(here.scope, "tarve.glassLensPositions", func() map[string]int { return map[string]int{} })
		key := id
		if key == "" {
			key = strings.Join(values, "|")
		}
		from, ok := lenses[key]
		if !ok {
			from = at
		}
		if at >= 0 {
			lenses[key] = at
		}
		step := 0
		if at >= 0 {
			step = from - at
		}
		height := 40.0
		if h, ok := style["height"].(float64); ok {
			height = h
		} else if h, ok := style["height"].(int); ok {
			height = float64(h)
		}
		pill := (height - 8) / 2
		var lens Child
		if sliding && at >= 0 {
			veil := "#ffffff59"
			if glass.Appearance == "dark" {
				veil = "#ffffff17"
			}
			ls := merge(S{"gridColumn": strconv.Itoa(at + 1), "gridRow": "1", "radius": pill}, glassLens(glass.Appearance, true),
				S{"background": over(veil, insideVeil), "pointerEvents": "none", "transition": S{"transform": S{"duration": 620, "easing": "spring"}}})
			lp := Props{"key": "lens-" + strconv.Itoa(at), "style": ls}
			if id != "" {
				lp["id"] = id + "-lens-" + strconv.Itoa(at)
			}
			if step != 0 {
				origin := 0
				if step > 0 {
					origin = 1
				}
				lp["motionFrom"] = S{"transform": S{"xPercent": float64(step * 100), "scaleX": 1 + math.Min(0.24, 0.12*math.Abs(float64(step))), "originX": origin}}
			}
			lens = View(lp)
		}
		children := []Child{lens}
		for index, item := range items {
			pressed := seen[item.Value]
			inactive := disabled || item.Disabled
			control := S{"role": "toggle", "label": item.Label, "checked": pressed}
			if kind == "single" {
				control = S{"role": "radio", "label": item.Label, "checked": pressed}
			}
			s := S{"position": "relative", "gridColumn": strconv.Itoa(index + 1), "gridRow": "1", "padding": S{"left": 16, "right": 16}, "radius": pill,
				"direction": "row", "gap": 6, "align": "center", "justify": "center"}
			if pressed && !sliding {
				s = merge(s, glassLens(glass.Appearance, true))
			} else {
				s["background"] = "#00000000"
			}
			s = merge(s, S{"group": !pressed && !inactive,
				"transition": S{"background": S{"duration": 220, "easing": "easeOut"}, "transform": S{"duration": 480, "easing": "spring"}},
				"active":     S{"transform": "scale(0.94)"}, "disabled": S{"opacity": 0.4}})
			var hover Child
			if !pressed && !inactive {
				hover = hoverLens(glass, pill, insideVeil, insideBlur)
			}
			labelInk := ink
			if pressed {
				labelInk = accent
			}
			ip := Props{"key": item.Value, "disabled": trueOrNil(inactive), "control": control, "onClick": func() { choose(item) }, "style": s,
				"children": []Child{hover, glassLabel(content(item), labelInk)}}
			if id != "" {
				ip["id"] = id + "-item-" + item.Value
			}
			children = append(children, Pressable(ip))
		}
		p["style"] = merge(surface, S{"position": "relative", "display": "grid", "columns": "repeat(" + strconv.Itoa(len(items)) + ", 1fr)",
			"rows": formatNumber(height-8) + "px", "padding": 4, "align": "stretch", "shrink": 0}, style, S{"height": height, "radius": height / 2})
		p["children"] = children
		return Row(p)
	}
	children := make([]Child, len(items))
	for i, item := range items {
		pressed := seen[item.Value]
		inactive := disabled || item.Disabled
		var itemID any
		if id != "" {
			itemID = id + "-item-" + item.Value
		}
		if kind == "multiple" {
			children[i] = Toggle(Props{"key": item.Value, "id": itemID, "pressed": pressed, "label": item.Label, "disabled": trueOrNil(inactive),
				"onPressedChange": func(bool) { choose(item) }, "children": content(item)})
			continue
		}
		var label Child = content(item)
		if _, ok := jsString(label); ok {
			color := T.Foreground
			if inactive {
				color = T.DisabledForeground
			}
			label = Text(Props{"weight": 500, "color": color, "children": label})
		}
		background := transparent
		if pressed {
			background = T.Secondary
		}
		children[i] = Pressable(Props{"key": item.Value, "id": itemID, "disabled": trueOrNil(inactive),
			"control": S{"role": "radio", "label": item.Label, "checked": pressed}, "onClick": func() { choose(item) },
			"style": S{"height": 36, "minWidth": 36, "padding": S{"left": 10, "right": 10}, "align": "center", "justify": "center",
				"background": background, "borderWidth": 0, "borderColor": T.Border, "hover": S{"background": T.Muted},
				"disabled": S{"background": T.Disabled, "foreground": T.DisabledForeground}},
			"children": label})
	}
	p["gap"], p["style"], p["children"] = 2, style, children
	return Row(p)
}

func containsString(list []string, s string) bool {
	for _, x := range list {
		if x == s {
			return true
		}
	}
	return false
}

var typographyVariants = map[string]S{
	"h1":    {"fontSize": 32, "fontWeight": 700, "lineHeight": 1.15},
	"h2":    {"fontSize": 26, "fontWeight": 650, "lineHeight": 1.2},
	"h3":    {"fontSize": 22, "fontWeight": 600, "lineHeight": 1.25},
	"h4":    {"fontSize": 18, "fontWeight": 600, "lineHeight": 1.3},
	"p":     {"fontSize": 14, "fontWeight": 400, "lineHeight": 1.6},
	"large": {"fontSize": 16, "fontWeight": 600},
	"small": {"fontSize": 12, "fontWeight": 500},
}

// Typography props: variant ("h1"–"h4", "p", "lead", "large", "small", "muted", "code",
// "blockquote"), style, children.
func Typography(p Props, kids ...Child) *VNode {
	p = props(p, kids)
	variant := orString(p["variant"], "p")
	style := styleOf(p)
	without(p, "variant", "style")
	selected := typographyVariants[variant]
	switch variant {
	case "lead":
		selected = S{"fontSize": 18, "fontWeight": 400, "foreground": T.MutedForeground}
	case "muted":
		selected = S{"fontSize": 13, "fontWeight": 400, "foreground": T.MutedForeground}
	case "code":
		selected = S{"fontSize": 12, "fontWeight": 500, "fontFamily": "monospace", "background": T.Muted}
	case "blockquote":
		selected = S{"fontSize": 14, "fontWeight": 400, "foreground": T.MutedForeground, "borderWidth": S{"left": 3}, "borderColor": T.Border,
			"padding": S{"left": 12}}
	}
	p["size"], p["weight"], p["color"] = selected["fontSize"], selected["fontWeight"], selected["foreground"]
	if variant == "code" {
		p["style"] = merge(S{"padding": S{"left": 6, "right": 6, "top": 3, "bottom": 3}, "radius": 4}, selected, style)
	} else {
		p["style"] = merge(selected, style)
	}
	return Text(p)
}

// Direction is a box with HTML dir (textDirection): "rtl" mirrors everything inside as a browser
// does, while logical and focus order stay; without dir it keeps the direction it inherits.
// Props: dir, orientation ("horizontal"), gap (0), style, children.
func Direction(p Props, kids ...Child) *VNode {
	p = props(p, kids)
	dir, orientation := str(p, "dir"), orString(p["orientation"], "horizontal")
	gap := p["gap"]
	if gap == nil {
		gap = 0
	}
	style := styleOf(p)
	without(p, "dir", "orientation")
	p["gap"] = gap
	if dir != "" {
		p["style"] = merge(style, S{"textDirection": dir})
	}
	if orientation == "horizontal" {
		return Row(p)
	}
	return Column(p)
}

// SelectOption is one option of a Select.
type SelectOption struct {
	Value, Label string
	Disabled     bool
}

// Select props: id, value, options ([]SelectOption), placeholder ("Select an option"), disabled,
// open (controlled), onOpenChange(bool), onValueChange(string), glass (a capsule trigger and a
// glass list), style, and the aria props (the trigger's).
func Select(p Props) *VNode { return jsx(selectType, p) }

// Select renders where the compiler reaches it, so it has its own direction.
var selectType = &controlType{render: selectControl}

func selectControl(p Props, at place) Child {
	id := str(p, "id")
	value := str(p, "value")
	options, _ := p["options"].([]SelectOption)
	placeholder := orString(p["placeholder"], "Select an option")
	disabled := truthy(p["disabled"])
	openProp, controlled := p["open"].(bool)
	onOpenChange, _ := p["onOpenChange"].(func(bool))
	onValueChange, _ := p["onValueChange"].(func(string))
	style := styleOf(p)
	glass, hasGlass := resolveGlass(p["glass"])
	surface := glass
	surface.Tint = ""
	ink, soft := T.Foreground, T.MutedForeground
	if hasGlass {
		ink, soft = glassInk(surface), glassWash(surface, 55)
	}
	values := make([]string, len(options))
	for i, o := range options {
		values[i] = o.Value
	}
	assertUniqueValues("Select option", values)
	openSelects := scopedState(at.scope, "tarve.openSelects", func() map[string]bool { return map[string]bool{} })
	expanded := openSelects[id]
	if controlled {
		expanded = openProp
	}
	var enabled []SelectOption
	var selected *SelectOption
	for i, o := range options {
		if !o.Disabled {
			enabled = append(enabled, o)
		}
		if o.Value == value && selected == nil {
			selected = &options[i]
		}
	}
	popupHeight := math.Min(240, math.Max(40, float64(len(options))*34+8))
	// The caret is at the end: on the left right-to-left, and the padding with it.
	rtl := at.direction(style["textDirection"]) == "rtl"
	pad := func(label, caret float64) S {
		if rtl {
			return S{"left": caret, "right": label}
		}
		return S{"left": label, "right": caret}
	}
	setOpen := func(next bool) {
		if !controlled && next != openSelects[id] {
			if next {
				openSelects[id] = true
			} else {
				delete(openSelects, id)
			}
			at.scope.requestRender()
		}
		if onOpenChange != nil {
			onOpenChange(next)
		}
	}
	change := func(next string) {
		if onValueChange != nil {
			onValueChange(next)
		}
	}
	choose := func(next string) {
		setOpen(false)
		change(next)
	}
	move := func(direction int) {
		if len(enabled) == 0 {
			return
		}
		current := -1
		for i, o := range enabled {
			if o.Value == value {
				current = i
				break
			}
		}
		next := (current + direction + len(enabled)) % len(enabled)
		if current < 0 {
			next = 0
			if direction < 0 {
				next = len(enabled) - 1
			}
		}
		change(enabled[next].Value)
	}
	edge := func(end bool) {
		if len(enabled) > 0 {
			if end {
				change(enabled[len(enabled)-1].Value)
			} else {
				change(enabled[0].Value)
			}
		}
	}
	label := placeholder
	if selected != nil {
		label = selected.Label
	}
	trigger := Props{"id": id + "-trigger", "disabled": disabled, "focusable": true,
		"control": S{"role": "select", "label": label, "expanded": expanded},
		"onClick": func() { setOpen(!expanded) },
		"onBlur":  func() { setOpen(false) },
		"onKeyDown": func(key string) {
			switch key {
			case "ArrowDown":
				move(1)
			case "ArrowUp":
				move(-1)
			case "Home":
				edge(false)
			case "End":
				edge(true)
			case "Escape":
				setOpen(false)
			}
		},
		// Typing picks the next option it names, open or closed, as the arrows do.
		"onTypeAhead": func(e TypeAheadEvent) {
			from := -1
			for i, o := range options {
				if o.Value == value {
					from = i
					break
				}
			}
			index := TypeAheadMatch(e.Query, len(options), func(i int) string {
				if options[i].Disabled {
					return ""
				}
				return options[i].Label
			}, from)
			if index >= 0 && options[index].Value != value {
				change(options[index].Value)
			}
		}}
	// Its role and ARIA attributes are the trigger's, the combobox a user reaches.
	for k, v := range p {
		if k == "onAccessibleAction" || k == "role" || k == "aria" || (k != "ariaLabel" && ariaAttributes[k].key != "") {
			trigger[k] = v
		}
	}
	if hasGlass {
		trigger["style"] = merge(glassControl(surface, 19, true, false), S{"width": "100%", "height": 38, "direction": "row", "align": "center",
			"justify": "between", "padding": pad(16, 12), "disabled": S{"opacity": 0.45}})
	} else {
		trigger["style"] = S{"width": "100%", "height": 38, "direction": "row", "align": "center", "justify": "between",
			"padding": pad(12, 10), "background": T.Input, "borderWidth": 1, "borderColor": T.Border, "radius": RadiusSm,
			"hover":    S{"borderColor": T.MutedForeground},
			"disabled": S{"background": T.Disabled, "foreground": T.DisabledForeground}}
	}
	textColor := T.Placeholder
	if selected != nil {
		textColor = ink
	} else if hasGlass {
		textColor = soft
	}
	var weight any
	if hasGlass {
		weight = 500
	}
	chevron := "chevron-down"
	if expanded && hasGlass {
		chevron = "chevron-up"
	}
	var popup Child
	if expanded && !disabled {
		rows := make([]Child, len(options))
		for i, o := range options {
			o := o
			if hasGlass {
				rows[i] = glassOption(o, o.Value == value, surface, ink, func() { choose(o.Value) }, id+"-option-"+o.Value, pad(8, 12))
				continue
			}
			color := ink
			if o.Disabled {
				color = T.DisabledForeground
			}
			var check Child
			if o.Value == value {
				check = Icon(Props{"name": "check", "size": 14, "color": ink})
			}
			rows[i] = Pressable(Props{"key": o.Value, "id": id + "-option-" + o.Value, "disabled": trueOrNil(o.Disabled), "focusable": false,
				"control": S{"role": "option", "label": o.Label, "selected": o.Value == value},
				"onClick": func() { choose(o.Value) },
				"style": S{"minHeight": 32, "padding": S{"left": 8, "right": 8}, "radius": RadiusSm, "direction": "row", "align": "center",
					"justify": "between", "shrink": 0, "hover": S{"background": T.Muted}},
				"children": Row(Props{"gap": 8, "children": []Child{Text(Props{"color": color, "children": o.Label}), check}})})
		}
		var popupStyle S
		if hasGlass {
			popupStyle = merge(glassPopup(surface, 18), S{"position": "absolute", "top": 44, "left": 0, "width": "100%", "height": popupHeight,
				"padding": 5, "gap": 1, "pointerEvents": "block", "positionTryFallbacks": "flip-block"})
		} else {
			popupStyle = S{"position": "absolute", "top": 42, "left": 0, "width": "100%", "height": popupHeight, "padding": 4,
				"background": T.Card, "borderWidth": 1, "borderColor": T.Border, "radius": RadiusMd, "pointerEvents": "block",
				"positionTryFallbacks": "flip-block"}
		}
		popup = Scroll(Props{"id": id + "-popup", "portal": true, "dismissOnOutside": true, "onOutsideClick": func() { setOpen(false) },
			"style": popupStyle, "children": Column(Props{"gap": 2, "style": S{"width": "100%"}, "children": rows})})
	}
	trigger["children"] = []Child{Text(Props{"size": 14, "weight": weight, "color": textColor, "children": label}),
		Icon(Props{"name": chevron, "size": 14, "color": soft}), popup}
	z := 0
	if expanded {
		z = 100
	}
	return Column(Props{"id": id, "style": merge(S{"position": "relative", "width": 220, "height": 38, "shrink": 0, "zIndex": z}, style),
		"children": []Child{Pressable(trigger)}})
}

// glassOption is an option of a glass select: the check in a leading column and, under the
// pointer, a drop of glass concentric with the popup.
func glassOption(o SelectOption, chosen bool, surface ControlGlass, ink string, onClick func(), id string, padding S) *VNode {
	s := S{"position": "relative", "minHeight": 30, "padding": padding, "radius": 13, "direction": "row", "align": "center", "gap": 6, "shrink": 0,
		"background": "#00000000", "group": !o.Disabled, "transition": S{"transform": S{"duration": 420, "easing": "spring"}}}
	if !o.Disabled {
		s["active"] = S{"transform": "scale(0.97)"}
	}
	var hover, check Child
	if !o.Disabled {
		hover = hoverLens(surface, 13, popupVeil(surface), popupBlur)
	}
	if chosen {
		check = Icon(Props{"name": "check", "size": 14, "strokeWidth": 2.5, "color": ink})
	}
	color := ink
	if o.Disabled {
		color = glassWash(surface, 35)
	}
	return Pressable(Props{"key": o.Value, "id": id, "disabled": trueOrNil(o.Disabled), "focusable": false,
		"control": S{"role": "option", "label": o.Label, "selected": chosen}, "onClick": onClick, "style": s,
		"children": []Child{hover, View(Props{"style": S{"width": 16, "height": 16, "shrink": 0, "align": "center", "justify": "center"}, "children": check}),
			Text(Props{"size": 14, "color": color, "children": o.Label})}})
}

// NativeSelect is Select (props alike).
func NativeSelect(p Props) *VNode { return Select(p) }
