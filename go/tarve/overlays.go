package tarve

import (
	"strings"
)

// Overlay components of @tarve/core: Popover, ContextMenu, Combobox, Command, CommandPalette
// (popups.ts), Flyout, Dialog, AlertDialog, Sheet, Drawer, HoverCard and Menubar.

func boundedHeight(count int, rowHeight, maxHeight, extra float64) float64 {
	return math_min(maxHeight, max(0, float64(count)*rowHeight+extra))
}

func zIndexOpen(open bool) int {
	if open {
		return popupZ
	}
	return 0
}

func boolProp(p Props, key string, fallback bool) bool {
	if v, ok := p[key].(bool); ok {
		return v
	}
	return fallback
}

func funcProp[F any](p Props, key string) F {
	f, _ := p[key].(F)
	return f
}

// Popover props: id, open, trigger, label, side ("bottom"), disabled, onOpenChange(bool),
// triggerStyle, contentStyle, style, children (the content).
func Popover(p Props, kids ...Child) *VNode {
	p = props(p, kids)
	id := str(p, "id")
	open := truthy(p["open"])
	disabled := truthy(p["disabled"])
	onOpenChange := funcProp[func(bool)](p, "onOpenChange")
	setOpen := func(next bool) {
		if !disabled && onOpenChange != nil {
			onOpenChange(next)
		}
	}
	ts, _ := p["triggerStyle"].(S)
	var content Child
	if open && !disabled {
		cs, _ := p["contentStyle"].(S)
		content = Column(Props{"id": id + "-content", "portal": true, "dismissOnOutside": true, "onOutsideClick": func() { setOpen(false) },
			"style": popupSurface(orString(p["side"], "bottom"), cs), "children": p["children"]})
	}
	return View(Props{"id": id, "style": merge(S{"position": "relative", "zIndex": zIndexOpen(open)}, styleOf(p)), "children": []Child{
		popupTrigger(p["trigger"], triggerOptions{id: id + "-trigger", disabled: disabled, style: ts,
			fallback: S{"role": "button", "label": triggerLabel(str(p, "label"), p["trigger"]), "expanded": open},
			onClick:  func() { setOpen(!open) }, onEscape: func() { setOpen(false) },
			onKeyDown: func(key string) {
				if key == "Escape" {
					setOpen(false)
				}
			}}),
		content,
	}})
}

// ContextMenu props: id, open, trigger, items ([]DropdownMenuItem), label, side ("bottom"),
// disabled, onOpenChange(bool), onSelect(string), contentStyle, style, children. A secondary click
// (or the Menu key) on the trigger opens it, in place of a text trigger's built-in edit menu.
func ContextMenu(p Props, kids ...Child) *VNode { return jsx(contextMenuType, props(p, kids)) }

// ContextMenu renders where the compiler reaches it: its type-ahead focuses in its scope's app.
var contextMenuType = &controlType{render: contextMenu}

func contextMenu(p Props, at place) Child {
	id := str(p, "id")
	open := truthy(p["open"])
	disabled := truthy(p["disabled"])
	items, _ := p["items"].([]DropdownMenuItem)
	values := make([]string, len(items))
	for i, it := range items {
		values[i] = it.Value
	}
	assertUniqueValues("ContextMenu", values)
	onOpenChange := funcProp[func(bool)](p, "onOpenChange")
	onSelect := funcProp[func(string)](p, "onSelect")
	setOpen := func(next bool) {
		if !disabled && onOpenChange != nil {
			onOpenChange(next)
		}
	}
	closeFn := func() { setOpen(false) }
	label := triggerLabel(str(p, "label"), p["trigger"])
	var content Child
	if open && !disabled {
		cs, _ := p["contentStyle"].(S)
		content = Column(Props{"id": id + "-content", "portal": true, "dismissOnOutside": true, "onOutsideClick": closeFn,
			"style":    popupSurface(orString(p["side"], "bottom"), cs),
			"children": Scroll(Props{"id": id + "-scroll", "gap": 2, "style": S{"height": boundedHeight(len(items), 34, 240, 0)}, "children": menuItems(id, items, onSelect, closeFn)})})
	}
	root := Props{"id": id, "control": S{"role": "navigation", "orientation": "vertical"},
		"style": merge(S{"position": "relative", "zIndex": zIndexOpen(open)}, styleOf(p))}
	if content != nil {
		root["onTypeAhead"] = menuTypeAhead(at.scope, id, items)
	}
	fallback := S{"role": "button", "label": label, "expanded": open}
	root["children"] = []Child{
		popupTrigger(p["trigger"], triggerOptions{id: id + "-trigger", disabled: disabled, rovingGroup: true,
			fallback: fallback, interactive: merge(fallback),
			onContextMenu: func(e *ContextMenuEvent) {
				if disabled {
					return
				}
				e.PreventDefault()
				setOpen(true)
			},
			onEscape: closeFn,
			onKeyDown: func(key string) {
				switch key {
				case "Escape":
					closeFn()
				case "ArrowDown", "ArrowUp", "Home", "End":
					setOpen(true)
				}
			}}),
		p["children"],
		content,
	}
	return View(root)
}

// ComboboxOption is one choice of a Combobox; Keywords also match the search.
type ComboboxOption struct {
	Value, Label string
	Keywords     []string
	Disabled     bool
}

func includesQuery(label, value string, keywords []string, query string) bool {
	needle := strings.ToLower(strings.TrimSpace(query))
	if needle == "" {
		return true
	}
	for _, part := range append([]string{label, value}, keywords...) {
		if strings.Contains(strings.ToLower(part), needle) {
			return true
		}
	}
	return false
}

// Combobox props: id, open, query, options ([]ComboboxOption), value, placeholder ("Select an
// option"), searchPlaceholder ("Search..."), emptyText ("No results found."), disabled,
// onOpenChange(bool), onQueryChange(string), onValueChange(string), contentStyle, style.
func Combobox(p Props) *VNode { return jsx(comboboxType, p) }

// Combobox renders where the compiler reaches it: choosing focuses its trigger in its scope's app.
var comboboxType = &controlType{render: combobox}

func combobox(p Props, at place) Child {
	id := str(p, "id")
	open := truthy(p["open"])
	query := str(p, "query")
	options, _ := p["options"].([]ComboboxOption)
	value := str(p, "value")
	placeholder := orDefault(p, "placeholder", "Select an option")
	searchPlaceholder := orDefault(p, "searchPlaceholder", "Search...")
	emptyText := orDefault(p, "emptyText", "No results found.")
	disabled := truthy(p["disabled"])
	values := make([]string, len(options))
	for i, o := range options {
		values[i] = o.Value
	}
	assertUniqueValues("Combobox", values)
	var selected *ComboboxOption
	for i := range options {
		if _, set := p["value"].(string); set && options[i].Value == value {
			selected = &options[i]
			break
		}
	}
	var visible []ComboboxOption
	for _, o := range options {
		if includesQuery(o.Label, o.Value, o.Keywords, query) {
			visible = append(visible, o)
		}
	}
	onOpenChange := funcProp[func(bool)](p, "onOpenChange")
	onQueryChange := funcProp[func(string)](p, "onQueryChange")
	onValueChange := funcProp[func(string)](p, "onValueChange")
	setOpen := func(next bool) {
		if !disabled && onOpenChange != nil {
			onOpenChange(next)
		}
	}
	focus := focusLater(at.scope)
	choose := func(next string) {
		if onValueChange != nil {
			onValueChange(next)
		}
		setOpen(false)
		// The chosen option leaves with the popup: focus goes back to the trigger, as a Select keeps it.
		focus(id + "-trigger")
	}
	shown := placeholder
	color := T.Placeholder
	if selected != nil {
		shown, color = selected.Label, T.Foreground
	}
	var popup Child
	if open && !disabled {
		var results Child
		if len(visible) == 0 {
			results = Text(Props{"id": id + "-empty", "size": 13, "color": T.MutedForeground, "style": S{"padding": 8}, "children": emptyText})
		} else {
			rows := make([]Child, len(visible))
			for i, o := range visible {
				chosen := selected != nil && o.Value == value
				bg := "#00000000"
				if chosen {
					bg = T.Muted
				}
				textColor := T.Foreground
				if o.Disabled {
					textColor = T.DisabledForeground
				}
				var check Child
				if chosen {
					check = Icon(Props{"name": "check", "size": 14})
				}
				row := Props{"id": id + "-option-" + o.Value, "key": o.Value, "rovingGroup": true,
					"control": S{"role": "option", "label": o.Label, "selected": chosen},
					"style": S{"minHeight": 32, "padding": S{"left": 8, "right": 8}, "direction": "row", "align": "center", "justify": "between",
						"radius": RadiusSm, "background": bg, "hover": S{"background": T.Muted}, "focus": S{"background": T.Muted}},
					"children": []Child{Text(Props{"color": textColor, "children": o.Label}), check}}
				if o.Disabled {
					row["disabled"] = true
				} else {
					v := o.Value
					row["onClick"] = func() { choose(v) }
				}
				rows[i] = Pressable(row)
			}
			results = Scroll(Props{"id": id + "-results", "gap": 2, "style": S{"height": boundedHeight(len(visible), 34, 240, 0)}, "children": rows})
		}
		cs, _ := p["contentStyle"].(S)
		input := Props{"id": id + "-input", "value": query, "placeholder": searchPlaceholder, "rovingGroup": true,
			"style": S{"flex": 1, "minWidth": 0, "borderWidth": 0, "background": "#00000000",
				// The search row is the field; a ring around the bare input would cut through its icon.
				"focus": S{"outlineWidth": 0}, "focusVisible": S{"outlineWidth": 0}}}
		if onQueryChange != nil {
			input["onChange"] = onQueryChange
		}
		popup = Column(Props{"id": id + "-content", "portal": true, "dismissOnOutside": true, "onOutsideClick": func() { setOpen(false) },
			// A press on the popup's padding, search icon or empty text leaves focus in the search field.
			"keepFocus": true, "gap": 4,
			"style": popupSurface("bottom", merge(S{"width": "100%", "margin": S{"top": 4}}, cs)),
			"children": []Child{
				Row(Props{"gap": 6, "style": S{"align": "center", "padding": S{"left": 8}, "borderWidth": S{"bottom": 1}, "borderColor": T.Border},
					"children": []Child{Icon(Props{"name": "search", "size": 14, "color": T.MutedForeground}), Input(input)}}),
				results,
			}})
	}
	return View(Props{"id": id, "control": S{"role": "navigation", "orientation": "vertical"}, "onEscape": func() { setOpen(false) },
		"style": merge(S{"position": "relative", "width": 220, "zIndex": zIndexOpen(open)}, styleOf(p)),
		"children": []Child{Pressable(Props{"id": id + "-trigger", "disabled": disabled, "rovingGroup": true,
			"control": S{"role": "select", "label": shown, "expanded": open},
			"onClick": func() { setOpen(!open) }, "onEscape": func() { setOpen(false) },
			"onKeyDown": func(key string) {
				switch key {
				case "Escape":
					setOpen(false)
				case "ArrowDown", "ArrowUp", "Home", "End":
					setOpen(true)
				}
			},
			"style": S{"width": "100%", "height": 38, "direction": "row", "align": "center", "justify": "between", "padding": S{"left": 12, "right": 10},
				"background": T.Input, "borderWidth": 1, "borderColor": T.Border, "radius": RadiusSm, "hover": S{"borderColor": T.MutedForeground},
				"disabled": S{"background": T.Disabled, "foreground": T.DisabledForeground}},
			"children": []Child{Text(Props{"size": 14, "color": color, "children": shown}),
				Icon(Props{"name": "chevron-down", "size": 14, "color": T.MutedForeground}), popup}})}})
}

func orDefault(p Props, key, fallback string) string {
	if v, ok := p[key].(string); ok {
		return v
	}
	return fallback
}

// CommandItem is one entry of a Command: Keywords also match the search; Group heads a section.
type CommandItem struct {
	Value, Label string
	Keywords     []string
	Icon, Group  string
	Shortcut     string
	Disabled     bool
}

// Command props: id, query, items ([]CommandItem), value, placeholder ("Type a command or
// search..."), emptyText ("No results found."), onQueryChange(string), onValueChange(string),
// onSelect(string), onEscape(), style.
func Command(p Props) *VNode {
	id := str(p, "id")
	query := str(p, "query")
	items, _ := p["items"].([]CommandItem)
	value, hasValue := p["value"].(string)
	placeholder := orDefault(p, "placeholder", "Type a command or search...")
	emptyText := orDefault(p, "emptyText", "No results found.")
	onQueryChange := funcProp[func(string)](p, "onQueryChange")
	onValueChange := funcProp[func(string)](p, "onValueChange")
	onSelect := funcProp[func(string)](p, "onSelect")
	values := make([]string, len(items))
	for i, it := range items {
		values[i] = it.Value
	}
	assertUniqueValues("Command", values)
	var visible []CommandItem
	var groups []string
	byGroup := map[string][]CommandItem{}
	for _, it := range items {
		if !includesQuery(it.Label, it.Value, it.Keywords, query) {
			continue
		}
		visible = append(visible, it)
		if _, ok := byGroup[it.Group]; !ok {
			groups = append(groups, it.Group)
		}
		byGroup[it.Group] = append(byGroup[it.Group], it)
	}
	choose := func(it CommandItem) {
		if it.Disabled {
			return
		}
		if onValueChange != nil {
			onValueChange(it.Value)
		}
		if onSelect != nil {
			onSelect(it.Value)
		}
	}
	var results []Child
	for _, group := range groups {
		if group != "" {
			results = append(results, Text(Props{"id": id + "-group-" + group, "key": "group-" + group, "size": 12, "weight": 600, "color": T.MutedForeground,
				"style": S{"padding": S{"left": 8, "right": 8, "top": 8, "bottom": 4}}, "children": group}))
		}
		for _, it := range byGroup[group] {
			bg := "#00000000"
			if hasValue && it.Value == value {
				bg = T.Muted
			}
			var icon, shortcut Child
			if it.Icon != "" {
				icon = Icon(Props{"name": it.Icon, "size": 14})
			}
			if it.Shortcut != "" {
				shortcut = Text(Props{"size": 12, "color": T.MutedForeground, "children": it.Shortcut})
			}
			textColor := T.Foreground
			if it.Disabled {
				textColor = T.DisabledForeground
			}
			row := Props{"id": id + "-item-" + it.Value, "key": it.Value, "control": S{"role": "menuitem", "label": it.Label},
				"style": S{"minHeight": 34, "padding": S{"left": 8, "right": 8}, "direction": "row", "align": "center", "justify": "between", "gap": 12,
					"radius": RadiusSm, "background": bg, "hover": S{"background": T.Muted}, "focus": S{"background": T.Muted}},
				"children": []Child{Row(Props{"gap": 8, "children": []Child{icon, Text(Props{"color": textColor, "children": it.Label})}}), shortcut}}
			if it.Disabled {
				row["disabled"] = true
			} else {
				item := it
				row["onClick"] = func() { choose(item) }
			}
			results = append(results, Pressable(row))
		}
	}
	height := 46.0
	if len(visible) > 0 {
		height = boundedHeight(len(visible), 36, 280, float64(len(groups))*32+8)
	}
	var list Child = results
	if len(visible) == 0 {
		list = Text(Props{"id": id + "-empty", "size": 13, "color": T.MutedForeground, "style": S{"padding": 10}, "children": emptyText})
	}
	input := Props{"id": id + "-input", "value": query, "placeholder": placeholder, "rovingGroup": true,
		"style": S{"flex": 1, "minWidth": 0, "borderWidth": 0, "background": "#00000000",
			// The search row is the field; a ring around the bare input would cut through its icon.
			"focus": S{"outlineWidth": 0}, "focusVisible": S{"outlineWidth": 0}}}
	if onQueryChange != nil {
		input["onChange"] = onQueryChange
	}
	root := Props{"id": id, "control": S{"role": "navigation", "orientation": "vertical"},
		"style": merge(S{"minWidth": 260, "background": T.Card, "borderWidth": 1, "borderColor": T.Border, "radius": RadiusMd}, styleOf(p)),
		"children": []Child{
			Row(Props{"gap": 8, "style": S{"align": "center", "padding": S{"left": 10}, "borderWidth": S{"bottom": 1}, "borderColor": T.Border},
				"children": []Child{Icon(Props{"name": "search", "size": 15, "color": T.MutedForeground}), Input(input)}}),
			Scroll(Props{"id": id + "-results", "gap": 2, "style": S{"height": height, "padding": 4}, "children": list}),
		}}
	if f := funcProp[func()](p, "onEscape"); f != nil {
		root["onEscape"] = f
	}
	return Column(root)
}

// CommandPalette props: Command's, with open, onOpenChange(bool), onSelect(string),
// closeOnSelect (true), closeOnOverlay (true) and width (520): a Command over the window.
func CommandPalette(p Props) *VNode {
	if !truthy(p["open"]) {
		return Fragment()
	}
	id := str(p, "id")
	onOpenChange := funcProp[func(bool)](p, "onOpenChange")
	onSelect := funcProp[func(string)](p, "onSelect")
	closeOnSelect := boolProp(p, "closeOnSelect", true)
	closeFn := func() {
		if onOpenChange != nil {
			onOpenChange(false)
		}
	}
	commandEscape := funcProp[func()](p, "onEscape")
	command := Props{}
	for k, v := range p {
		switch k {
		case "id", "open", "onOpenChange", "onSelect", "closeOnSelect", "closeOnOverlay", "width":
		default:
			command[k] = v
		}
	}
	command["id"] = id + "-command"
	command["onEscape"] = func() {
		if commandEscape != nil {
			commandEscape()
		}
		closeFn()
	}
	command["onSelect"] = func(value string) {
		if onSelect != nil {
			onSelect(value)
		}
		if closeOnSelect {
			closeFn()
		}
	}
	root := Props{"id": id, "portal": true, "focusable": false, "onEscape": closeFn,
		"style": S{"position": "absolute", "top": 0, "right": 0, "bottom": 0, "left": 0, "zIndex": popupZ, "padding": S{"top": 72, "left": 24, "right": 24},
			"align": "center", "background": T.Overlay, "pointerEvents": "block"},
		"children": Column(Props{"id": id + "-content", "control": S{"role": "group", "label": "Command palette"}, "modal": true,
			"style": S{"width": numOr(p, "width", 520), "maxWidth": "90%", "pointerEvents": "block"}, "children": Command(command)})}
	if boolProp(p, "closeOnOverlay", true) {
		root["onClick"] = closeFn
	}
	return Pressable(root)
}

var flyoutPlacements = func() map[string]bool {
	out := map[string]bool{}
	for _, side := range []string{"top", "right", "bottom", "left"} {
		out[side], out[side+"-start"], out[side+"-end"] = true, true, true
	}
	return out
}()

// flyoutPosition: side alone aligns the flyout's start edge with the anchor's; -end aligns the
// end edges (inline edges follow textDirection).
func flyoutPosition(placement string, gap float64) S {
	side, align, _ := strings.Cut(placement, "-")
	if align != "end" {
		return popupPositionAt(side, gap)
	}
	switch side {
	case "top":
		return S{"bottom": "100%", "insetInlineEnd": 0, "margin": S{"bottom": gap}}
	case "right":
		return S{"bottom": 0, "left": "100%", "margin": S{"left": gap}}
	case "left":
		return S{"bottom": 0, "right": "100%", "margin": S{"right": gap}}
	}
	return S{"top": "100%", "insetInlineEnd": 0, "margin": S{"top": gap}}
}

// Flyout props: id, open, anchor, onOpenChange(bool), placement ("bottom-start"; "top", "right",
// "bottom", "left", each with -start or -end), offset (6), label, disabled, lightDismiss (true),
// anchorStyle, contentStyle, style, children: an anchored, unstyled popup (Popover without the card).
func Flyout(p Props, kids ...Child) *VNode {
	p = props(p, kids)
	id := str(p, "id")
	open := truthy(p["open"])
	placement := orString(p["placement"], "bottom-start")
	if !flyoutPlacements[placement] {
		panic("tarve: unsupported Flyout placement: " + placement)
	}
	disabled := truthy(p["disabled"])
	onOpenChange := funcProp[func(bool)](p, "onOpenChange")
	setOpen := func(next bool) {
		if !disabled && next != open && onOpenChange != nil {
			onOpenChange(next)
		}
	}
	shown := open && !disabled
	label := triggerLabel(str(p, "label"), p["anchor"])
	as, _ := p["anchorStyle"].(S)
	var content Child
	if shown {
		cs, _ := p["contentStyle"].(S)
		cp := Props{"id": id + "-content", "portal": true,
			"style": merge(S{"position": "absolute", "zIndex": popupZ + 1, "pointerEvents": "block",
				"positionTryFallbacks": "flip-block, flip-inline, flip-block flip-inline"}, flyoutPosition(placement, numOr(p, "offset", 6)), cs),
			"children": p["children"]}
		if boolProp(p, "lightDismiss", true) {
			cp["dismissOnOutside"], cp["onOutsideClick"] = true, func() { setOpen(false) }
		}
		content = Column(cp)
	}
	control := S{"role": "button", "label": label, "expanded": shown}
	return View(Props{"id": id, "style": merge(S{"position": "relative", "zIndex": zIndexOpen(shown)}, styleOf(p)), "children": []Child{
		popupTrigger(p["anchor"], triggerOptions{id: id + "-anchor", disabled: disabled, style: as, fallback: control, interactive: merge(control),
			onClick: func() { setOpen(!open) }, onEscape: func() { setOpen(false) },
			onKeyDown: func(key string) {
				if key == "Escape" {
					setOpen(false)
				}
			}}),
		content,
	}})
}

// Dialog is Modal.
func Dialog(p Props, kids ...Child) *VNode { return Modal(p, kids...) }

// AlertDialog props: open, title, description, cancelLabel ("Cancel"), actionLabel ("Continue"),
// actionVariant ("default"), actionDisabled, closeOnEscape (false), onCancel(), onAction(),
// onOpenChange(bool), id, style, children: a Modal that only its buttons close.
func AlertDialog(p Props, kids ...Child) *VNode {
	p = props(p, kids)
	id := str(p, "id")
	onOpenChange := funcProp[func(bool)](p, "onOpenChange")
	closeFn := func() {
		if onOpenChange != nil {
			onOpenChange(false)
		}
	}
	onCancel := funcProp[func()](p, "onCancel")
	onAction := funcProp[func()](p, "onAction")
	cancel := Props{"variant": "outline", "onClick": func() {
		if onCancel != nil {
			onCancel()
		}
		closeFn()
	}, "children": orDefault(p, "cancelLabel", "Cancel")}
	action := Props{"variant": orString(p["actionVariant"], "default"), "disabled": p["actionDisabled"], "onClick": func() {
		if onAction != nil {
			onAction()
		}
		closeFn()
	}, "children": orDefault(p, "actionLabel", "Continue")}
	if id != "" {
		cancel["id"], action["id"] = id+"-cancel", id+"-action"
	}
	modal := Props{}
	for k, v := range p {
		switch k {
		case "title", "description", "cancelLabel", "actionLabel", "actionVariant", "actionDisabled", "closeOnEscape", "onCancel", "onAction", "children", "style", "id":
		default:
			modal[k] = v
		}
	}
	if id != "" {
		modal["id"] = id
	}
	modal["title"], modal["description"] = p["title"], p["description"]
	modal["footer"] = []Child{Button(cancel), Button(action)}
	modal["closeOnOverlay"], modal["closeOnEscape"], modal["showClose"] = false, boolProp(p, "closeOnEscape", false), false
	modal["style"], modal["children"] = p["style"], p["children"]
	return Modal(modal)
}

func sheetPlacement(side string, size any) S {
	switch side {
	case "left":
		return S{"top": 0, "bottom": 0, "left": 0, "width": size, "height": "100%"}
	case "right":
		return S{"top": 0, "bottom": 0, "right": 0, "width": size, "height": "100%"}
	case "top":
		return S{"top": 0, "left": 0, "right": 0, "width": "100%", "height": size}
	}
	return S{"bottom": 0, "left": 0, "right": 0, "width": "100%", "height": size}
}

// Sheet props: open, side ("right"; "left", "top", "bottom"), size (400), title, description,
// footer, closeOnOverlay (true), closeOnEscape (true), showClose (true), onOpenChange(bool), id,
// style, children: a panel along an edge of the window, over an overlay.
func Sheet(p Props, kids ...Child) *VNode {
	p = props(p, kids)
	if !truthy(p["open"]) {
		return Fragment()
	}
	id := str(p, "id")
	onOpenChange := funcProp[func(bool)](p, "onOpenChange")
	closeFn := func() {
		if onOpenChange != nil {
			onOpenChange(false)
		}
	}
	showClose := boolProp(p, "showClose", true)
	title, description := str(p, "title"), str(p, "description")
	var header Child
	if title != "" || description != "" {
		var t, d Child
		if title != "" {
			t = Text(Props{"size": 18, "weight": 600, "children": title})
		}
		if description != "" {
			d = Text(Props{"size": 13, "color": T.MutedForeground, "children": description})
		}
		right := 0
		if showClose {
			right = 28
		}
		header = Column(Props{"gap": 5, "style": S{"padding": S{"right": right}}, "children": []Child{t, d}})
	}
	var closeButton Child
	if showClose {
		bp := Props{"control": S{"role": "button", "label": "Close sheet"}, "onClick": closeFn,
			"style": S{"position": "absolute", "top": 14, "right": 14, "width": 30, "height": 30, "radius": RadiusSm, "align": "center", "justify": "center",
				"background": "#00000000", "hover": S{"background": T.Muted}},
			"children": Icon(Props{"name": "x", "size": 16, "color": T.MutedForeground})}
		if id != "" {
			bp["id"] = id + "-close"
		}
		closeButton = Pressable(bp)
	}
	var footer Child
	if truthy(p["footer"]) {
		footer = Row(Props{"gap": 8, "justify": "end", "children": p["footer"]})
	}
	size := p["size"]
	if size == nil {
		size = 400
	}
	panel := Props{"modal": true, "gap": 18,
		"style": merge(S{"position": "absolute"}, sheetPlacement(orString(p["side"], "right"), size),
			S{"padding": 24, "background": T.Card, "borderWidth": 1, "borderColor": T.Border, "pointerEvents": "block"}, styleOf(p)),
		"children": []Child{header, closeButton, p["children"], footer}}
	if id != "" {
		panel["id"] = id + "-content"
	}
	if title != "" || description != "" {
		panel["control"] = S{"role": "group", "label": title, "description": description}
	}
	outer := Props{}
	for k, v := range p {
		switch k {
		case "open", "side", "size", "title", "description", "footer", "closeOnOverlay", "closeOnEscape", "showClose", "onOpenChange", "children", "style", "id":
		default:
			outer[k] = v
		}
	}
	if id != "" {
		outer["id"] = id
	}
	outer["portal"], outer["focusable"] = true, false
	if boolProp(p, "closeOnOverlay", true) {
		outer["onClick"] = closeFn
	}
	if boolProp(p, "closeOnEscape", true) {
		outer["onEscape"] = closeFn
	}
	outer["style"] = S{"position": "absolute", "top": 0, "right": 0, "bottom": 0, "left": 0, "background": T.Overlay, "pointerEvents": "block"}
	outer["children"] = Column(panel)
	return Pressable(outer)
}

// Drawer is a Sheet from the bottom by default (side "bottom", size 320).
func Drawer(p Props, kids ...Child) *VNode {
	p = props(p, kids)
	if p["side"] == nil {
		p["side"] = "bottom"
	}
	if p["size"] == nil {
		p["size"] = 320
	}
	if size, ok := num(p["size"]); ok && !(size > 0) {
		panic("tarve: Drawer size must be greater than zero")
	}
	return Sheet(p)
}

// HoverCard props: open, trigger, side ("bottom"), width (280), onOpenChange(bool), id, style,
// children: a card shown while its trigger is hovered (the app keeps open).
func HoverCard(p Props, kids ...Child) *VNode {
	return jsx(hoverCardType, props(p, kids))
}

// HoverCard renders where the compiler reaches it, so it has its own direction.
var hoverCardType = &controlType{render: hoverCard}

func hoverCardPlacement(side string, rtl bool) S {
	start := S{"left": 0}
	if rtl {
		start = S{"right": 0}
	}
	switch side {
	case "top":
		return merge(S{"bottom": "100%"}, start)
	case "right":
		return S{"left": "100%", "top": 0}
	case "left":
		return S{"right": "100%", "top": 0}
	}
	return merge(S{"top": "100%"}, start)
}

func hoverCardTrigger(trigger Child, onHover func(bool), id string) Child {
	if v, ok := interactiveTrigger(trigger); ok {
		p := copyProps(v.Props)
		if id != "" && v.Props["id"] == nil {
			p["id"] = id + "-trigger"
		}
		previous, _ := v.Props["onHover"].(func(bool))
		p["onHover"] = func(hovered bool) {
			if previous != nil {
				previous(hovered)
			}
			onHover(hovered)
		}
		return &VNode{Type: v.Type, Props: p, Key: v.Key, native: v.native}
	}
	tp := Props{"focusable": false, "onHover": onHover, "style": S{"background": "#00000000"}, "children": trigger}
	if id != "" {
		tp["id"] = id + "-trigger"
	}
	return Pressable(tp)
}

func hoverCard(p Props, at place) Child {
	id := str(p, "id")
	onOpenChange := funcProp[func(bool)](p, "onOpenChange")
	setHovered := func(hovered bool) {
		if onOpenChange != nil {
			onOpenChange(hovered)
		}
	}
	style := styleOf(p)
	var content Child
	if truthy(p["open"]) {
		width := p["width"]
		if width == nil {
			width = 280
		}
		cp := Props{"portal": true, "style": merge(S{"position": "absolute"}, hoverCardPlacement(orString(p["side"], "bottom"), at.direction(style["textDirection"]) == "rtl"),
			S{"width": width, "padding": 16, "background": T.Card, "borderWidth": 1, "borderColor": T.Border, "radius": RadiusMd, "zIndex": 100}, style),
			"children": p["children"]}
		if id != "" {
			cp["id"] = id + "-content"
		}
		content = Column(cp)
	}
	root := Props{}
	for k, v := range p {
		switch k {
		case "open", "trigger", "side", "width", "onOpenChange", "children", "style", "id":
		default:
			root[k] = v
		}
	}
	if id != "" {
		root["id"] = id
	}
	root["style"] = S{"position": "relative"}
	root["children"] = []Child{hoverCardTrigger(p["trigger"], setHovered, id), content}
	return View(root)
}

// MenubarItem is an entry of a Menubar menu.
type MenubarItem struct {
	Value, Label, Shortcut string
	Disabled               bool
	Checked                *bool
	OnSelect               func()
}

// MenubarMenu is a top-level menu of a Menubar.
type MenubarMenu struct {
	Value, Label string
	Disabled     bool
	Items        []MenubarItem
}

// Menubar props: menus ([]MenubarMenu), openMenu (the open menu's value), onOpenMenuChange(func(*string)),
// onSelect(func(menu, item string)), id, style: a row of menus the app keeps open (shadcn's Menubar).
func Menubar(p Props) *VNode { return jsx(menubarType, props(p, nil)) }

// Menubar renders where the compiler reaches it, so it has its own path and direction.
var menubarType = &controlType{render: menubar}

func menubar(p Props, at place) Child {
	menus, _ := p["menus"].([]MenubarMenu)
	values := make([]string, len(menus))
	for i, m := range menus {
		values[i] = m.Value
	}
	assertUniqueValues("Menubar menu", values)
	id := str(p, "id")
	base := id
	if base == "" {
		base = at.path
	}
	openMenu, isOpen := p["openMenu"].(string)
	onOpenMenuChange := funcProp[func(*string)](p, "onOpenMenuChange")
	setOpen := func(value *string) {
		if onOpenMenuChange != nil {
			onOpenMenuChange(value)
		}
	}
	onSelect := funcProp[func(string, string)](p, "onSelect")
	style := styleOf(p)
	// A menu opens under its trigger's inline start: its right edge right to left.
	start := "left"
	if at.direction(style["textDirection"]) == "rtl" {
		start = "right"
	}
	focus := focusLater(at.scope)
	children := make([]Child, len(menus))
	for i, menu := range menus {
		menu := menu
		expanded := isOpen && openMenu == menu.Value
		itemID := func(it MenubarItem) string { return base + "-item-" + menu.Value + "-" + it.Value }
		bg := "#00000000"
		if expanded {
			bg = T.Muted
		}
		trigger := Props{"disabled": trueOrNil(menu.Disabled), "control": S{"role": "button", "label": menu.Label, "expanded": expanded},
			"onClick": func() {
				if expanded {
					setOpen(nil)
				} else {
					v := menu.Value
					setOpen(&v)
				}
			},
			"style":    S{"height": 30, "padding": S{"left": 10, "right": 10}, "align": "center", "justify": "center", "background": bg, "hover": S{"background": T.Muted}},
			"children": Text(Props{"size": 13, "weight": 500, "children": menu.Label})}
		if id != "" {
			trigger["id"] = id + "-menu-" + menu.Value
		}
		var content Child
		if expanded {
			rows := make([]Child, len(menu.Items))
			for j, it := range menu.Items {
				it := it
				var mark Child = View(Props{"style": S{"width": 13}})
				if it.Checked != nil && *it.Checked {
					mark = Icon(Props{"name": "check", "size": 13})
				}
				color := T.Foreground
				if it.Disabled {
					color = T.DisabledForeground
				}
				var shortcut Child
				if it.Shortcut != "" {
					shortcut = Text(Props{"size": 12, "color": T.MutedForeground, "children": it.Shortcut})
				}
				control := S{"role": "menuitem", "label": it.Label}
				if it.Checked != nil {
					control["checked"] = *it.Checked
				}
				rows[j] = Pressable(Props{"id": itemID(it), "key": it.Value, "disabled": trueOrNil(it.Disabled), "control": control,
					"onClick": func() {
						if it.OnSelect != nil {
							it.OnSelect()
						}
						if onSelect != nil {
							onSelect(menu.Value, it.Value)
						}
						setOpen(nil)
					},
					"style": S{"direction": "row", "minHeight": 32, "padding": S{"left": 8, "right": 8}, "align": "center", "justify": "between",
						"background": "#00000000", "hover": S{"background": T.Muted}},
					"children": []Child{Row(Props{"gap": 7, "children": []Child{mark, Text(Props{"size": 13, "color": color, "children": it.Label})}}), shortcut}})
			}
			cp := Props{"portal": true, "dismissOnOutside": true, "onOutsideClick": func() { setOpen(nil) },
				"style": S{"position": "absolute", "top": "100%", start: 0, "minWidth": 180, "padding": 4, "background": T.Card, "borderWidth": 1,
					"borderColor": T.Border, "radius": RadiusMd, "zIndex": 100, "positionTryFallbacks": "flip-block, flip-inline, flip-block flip-inline"},
				"children": rows}
			if id != "" {
				cp["id"] = id + "-content-" + menu.Value
			}
			content = Column(cp)
		}
		wrapper := Props{"key": menu.Value, "style": S{"position": "relative"}, "children": []Child{Pressable(trigger), content}}
		if expanded {
			// An open menu's type-ahead: focus goes to the next item the text names.
			wrapper["onTypeAhead"] = func(e TypeAheadEvent) {
				from := -1
				for j, it := range menu.Items {
					if itemID(it) == e.Target {
						from = j
						break
					}
				}
				next := TypeAheadMatch(e.Query, len(menu.Items), func(j int) string {
					if menu.Items[j].Disabled {
						return ""
					}
					return menu.Items[j].Label
				}, from)
				if next >= 0 {
					focus(itemID(menu.Items[next]))
				}
			}
		}
		children[i] = View(wrapper)
	}
	root := Props{}
	for k, v := range p {
		switch k {
		case "menus", "openMenu", "onOpenMenuChange", "onSelect", "style", "id":
		default:
			root[k] = v
		}
	}
	if id != "" {
		root["id"] = id
	}
	root["gap"] = 2
	root["style"] = merge(S{"position": "relative", "padding": 3, "background": T.Card, "borderWidth": 1, "borderColor": T.Border, "radius": RadiusSm}, style)
	root["children"] = children
	return Row(root)
}
