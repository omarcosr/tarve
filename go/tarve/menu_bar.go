package tarve

import (
	"cmp"
	"regexp"
	"runtime"
	"strconv"
	"strings"
)

// MenuBarItem is an item of a menu bar (AppMenuBar or App.MenuBar), popup menu (App.PopupMenu) or
// tray menu. Top-level items with Items are the bar's menus ("&File": & marks the Alt access key,
// && a literal &). Accelerator ("Ctrl+S") is shown next to the label; App.MenuBar also registers it
// as a hotkey that runs OnSelect. Separator makes the item a separator line. Radio names the group
// of a radio item, which shows a dot when Checked: consecutive radio items of one group are its
// choices, and the app keeps one of them checked. Role makes it an Edit item that runs on the
// focused text field as its shortcut does (App.EditAction): one of "undo", "redo", "cut", "copy",
// "paste", "delete", "selectAll", or "edit" for an Edit submenu of them all, with the system's
// labels and shortcuts unless Label or Accelerator are given; the field keeps its own shortcuts,
// so no hotkey is registered for them, and a role item needs no ID (in a tray menu it runs in the
// app's first window).
type MenuBarItem struct {
	Separator   bool
	ID, Label   string
	Accelerator string
	Radio       string
	Role        string
	Checked     *bool
	Disabled    bool
	OnSelect    func()
	Items       []MenuBarItem
	// edit is the Edit action of an item expandMenuRoles made of a role.
	edit string
}

// MenuBarOptions is App.MenuBar's options. Native shows the system menu bar instead of the one
// drawn in the theme: a Win32 menu on Windows (a framed window, light only); other systems report
// an error for now.
type MenuBarOptions struct{ Native bool }

const appMenuBarID = "tarve-menubar"

// menuBarController is App.MenuBar's state: the handlers by item id, the hotkeys it registered and
// the items of the drawn bar (nil for none).
type menuBarController struct {
	handlers   map[string]func()
	unregister []func()
	generated  int
	drawn      []MenuBarItem
	native     bool
}

// MenuBar sets the window's menu bar (nil removes it): drawn in the theme at the top of the window
// (after a TitleBar), with Alt access keys, F10 and accelerators, or the system's with Native.
// Choosing an item runs its OnSelect, and so does its Accelerator, registered as a hotkey
// (RegisterHotkey, which panics on one it cannot read) unless the item is disabled or an Edit role.
// It panics on a duplicate id or an unknown role.
func (a *App) MenuBar(items []MenuBarItem, options ...MenuBarOptions) {
	if a.ended {
		return
	}
	var o MenuBarOptions
	if len(options) > 0 {
		o = options[0]
	}
	m := &a.menus
	for _, dispose := range m.unregister {
		dispose()
	}
	m.unregister = nil
	m.handlers = map[string]func(){}
	list := items
	if items != nil && !o.Native {
		// The drawn bar runs Edit roles here; native menus run them on their own.
		list = expandMenuRoles(items, func(action string) { a.EditAction(action) })
	}
	var prepared []MenuBarItem
	if list != nil {
		nextID := func() string {
			m.generated++
			return "menu-" + strconv.Itoa(m.generated)
		}
		prepared = prepareMenu(list, m.handlers, nextID, map[string]bool{}, func(item MenuBarItem) {
			// The field keeps its own shortcuts for an Edit role: no hotkey for it.
			if h := m.handlers[item.ID]; h != nil && item.Accelerator != "" && !item.Disabled && item.edit == "" {
				m.unregister = append(m.unregister, a.RegisterHotkey(item.Accelerator, h))
			}
		})
	}
	if o.Native {
		m.drawn = nil
		m.native = prepared != nil
		var menu any = jsonNull{}
		if prepared != nil {
			menu = nativeMenu(prepared)
		}
		a.sendPublic(S{"type": "menuBar", "menu": menu})
	} else {
		if m.native {
			a.sendPublic(S{"type": "menuBar", "menu": jsonNull{}})
		}
		m.native = false
		m.drawn = prepared
		if prepared != nil {
			// F10 and Alt+<access key> reach the drawn bar, as they reach a system one.
			m.unregister = append(m.unregister, a.addHotkey("F10", &hotkey{run: func() { a.openMenu(-1) }, menuKey: true}))
			used := map[string]bool{}
			for index, item := range prepared {
				if item.Separator || item.Disabled {
					continue
				}
				_, key := accessKey(item.Label)
				if key == "" || used[key] || !accessKeyPattern.MatchString(key) {
					continue
				}
				used[key] = true
				m.unregister = append(m.unregister, a.addHotkey("Alt+"+key, &hotkey{run: func() { a.openMenu(index) }, menuKey: true}))
			}
		}
	}
	a.Update()
}

var accessKeyPattern = regexp.MustCompile(`^[A-Z0-9]$`)

// openMenu opens top-level menu index of the drawn bar and focuses its first item; -1 focuses the bar.
func (a *App) openMenu(index int) {
	state := menuBarStateIn(a.scope, appMenuBarID)
	if index < 0 {
		// A menu that was open closes, under NoRenderAfterHandlers too.
		if state.open != -1 || state.sub != -1 {
			state.open, state.sub = -1, -1
			a.Update()
		}
		a.Focus(appMenuBarID + "-menu-0")
		return
	}
	state.open, state.sub = index, -1
	// Rendered first: the focus goes to an item of the menu this opens.
	a.Update()
	first := -1
	if index < len(a.menus.drawn) {
		for i, item := range a.menus.drawn[index].Items {
			if !item.Separator && !item.Disabled {
				first = i
				break
			}
		}
	}
	if first >= 0 {
		a.Focus(appMenuBarID + "-item-" + strconv.Itoa(index) + "-" + strconv.Itoa(first))
	} else {
		a.Focus(appMenuBarID + "-menu-" + strconv.Itoa(index))
	}
}

// drawnBar is the AppMenuBar App.MenuBar draws, or nil.
func (m *menuBarController) drawnBar(a *App) *VNode {
	if m.drawn == nil {
		return nil
	}
	return AppMenuBar(Props{"id": appMenuBarID, "items": m.drawn, "onSelect": func(id string) {
		a.dispatchNativeEvent(map[string]any{"type": "menu", "id": id})
	}})
}

// prepareMenu is items with their ids filled in (nextID for those without), each OnSelect moved to
// handlers and each called with every selectable item; Edit role items stay as they are
// (app/menu-bar.ts prepareMenu). It panics on a duplicate id or an unknown role.
func prepareMenu(items []MenuBarItem, handlers map[string]func(), nextID func() string, seen map[string]bool, each func(MenuBarItem)) []MenuBarItem {
	out := make([]MenuBarItem, len(items))
	for i, item := range items {
		switch {
		case item.Separator:
		case item.Role != "":
			if !editRoles[item.Role] {
				panic(`tarve: unknown menu item role "` + item.Role + `"`)
			}
		case len(item.Items) > 0:
			item.OnSelect = nil
			item.Items = prepareMenu(item.Items, handlers, nextID, seen, each)
		default:
			if item.ID == "" {
				item.ID = nextID()
			}
			if seen[item.ID] {
				panic(`tarve: duplicate menu id "` + item.ID + `"`)
			}
			seen[item.ID] = true
			if item.OnSelect != nil {
				handlers[item.ID] = item.OnSelect
			}
			each(item)
			item.OnSelect = nil
		}
		out[i] = item
	}
	return out
}

// menuEditRoles are the Edit role's actions with their labels and shortcuts, in menu order. Redo is
// Ctrl+Y on Windows and Ctrl+Shift+Z elsewhere, as text fields there take it.
func menuEditRoles() [][3]string {
	redo := "Ctrl+Shift+Z"
	if runtime.GOOS == "windows" {
		redo = "Ctrl+Y"
	}
	return [][3]string{{"undo", "Undo", "Ctrl+Z"}, {"redo", "Redo", redo}, {"cut", "Cut", "Ctrl+X"}, {"copy", "Copy", "Ctrl+C"},
		{"paste", "Paste", "Ctrl+V"}, {"delete", "Delete", "Del"}, {"selectAll", "Select All", "Ctrl+A"}}
}

// expandMenuRoles is items with their Edit roles as plain items (the ones native menus show) whose
// OnSelect calls run (menu-bar.ts expandMenuRoles). It panics on an unknown role.
func expandMenuRoles(items []MenuBarItem, run func(action string)) []MenuBarItem {
	out := make([]MenuBarItem, len(items))
	for i, item := range items {
		if item.Role == "" {
			if !item.Separator && item.Radio == "" && item.Items != nil {
				item.Items = expandMenuRoles(item.Items, run)
			}
			out[i] = item
			continue
		}
		if !editRoles[item.Role] {
			panic(`tarve: unknown menu item role "` + item.Role + `"`)
		}
		entry := func(role [3]string, given MenuBarItem) MenuBarItem {
			action := role[0]
			return MenuBarItem{Label: cmp.Or(given.Label, role[1]), Accelerator: cmp.Or(given.Accelerator, role[2]), Disabled: given.Disabled,
				OnSelect: func() { run(action) }, edit: action}
		}
		if item.Role != "edit" {
			for _, role := range menuEditRoles() {
				if role[0] == item.Role {
					out[i] = entry(role, item)
				}
			}
			continue
		}
		var submenu []MenuBarItem
		for _, role := range menuEditRoles() {
			if role[0] == "cut" || role[0] == "selectAll" {
				submenu = append(submenu, MenuBarItem{Separator: true})
			}
			submenu = append(submenu, entry(role, MenuBarItem{}))
		}
		out[i] = MenuBarItem{Label: cmp.Or(item.Label, "&Edit"), Disabled: item.Disabled, Items: submenu}
	}
	return out
}

// nativeMenu is prepared menu items as native menus take them (app/menu-bar.ts toNative).
func nativeMenu(list []MenuBarItem) []any {
	out := make([]any, len(list))
	for i, item := range list {
		var entry S
		switch {
		case item.Separator:
			out[i] = S{"separator": true}
			continue
		case item.Role != "":
			entry = S{"role": item.Role}
			if item.Label != "" {
				entry["label"] = item.Label
			}
			if item.Accelerator != "" {
				entry["accelerator"] = item.Accelerator
			}
		case len(item.Items) > 0:
			entry = S{"label": item.Label, "items": nativeMenu(item.Items)}
		default:
			entry = S{"id": item.ID, "label": item.Label}
			if item.Radio != "" {
				entry["radio"] = item.Radio
			}
			if item.Accelerator != "" {
				entry["accelerator"] = item.Accelerator
			}
			if item.Checked != nil {
				entry["checked"] = *item.Checked
			}
		}
		if item.Disabled {
			entry["disabled"] = true
		}
		out[i] = entry
	}
	return out
}

// withMenuBar is a Window's children with the app's drawn menu bar at the top, after a TitleBar.
func withMenuBar(children []Child, bar *VNode) []Child {
	at := 0
	for i, child := range children {
		if v, ok := child.(*VNode); ok && v.Type == "titlebar" {
			at = i + 1
			break
		}
	}
	return append(children[:at:at], append([]Child{bar}, children[at:]...)...)
}

// menuBarState is which menu (and submenu) of a menu bar is open, per render scope; -1 for none.
type menuBarState struct{ open, sub int }

func menuBarStateIn(scope *renderScope, id string) *menuBarState {
	return scopedState(scope, "tarve.menuBar:"+id, func() *menuBarState { return &menuBarState{open: -1, sub: -1} })
}

// accessKey is the label without its access-key marker, and the access key ("" for none).
func accessKey(label string) (text, key string) {
	var b strings.Builder
	runes := []rune(label)
	for i := 0; i < len(runes); i++ {
		if runes[i] != '&' || i+1 >= len(runes) {
			b.WriteRune(runes[i])
			continue
		}
		next := runes[i+1]
		i++
		if next == '&' {
			b.WriteRune('&')
			continue
		}
		if key == "" {
			key = strings.ToUpper(string(next))
		}
		b.WriteRune(next)
	}
	return b.String(), key
}

// AppMenuBar is a menu bar drawn by the app, in the theme: the same on every system, in a framed
// or frameless window, or inside a TitleBar. Arrow keys move along the bar and through a menu,
// Enter/Space choose, Escape closes; menus open on click and follow the pointer while one is open,
// like a system menu bar. App.MenuBar places one at the top of the window (after a TitleBar) and
// adds Alt access keys, F10 and accelerators.
// Props: id ("menubar"), items ([]MenuBarItem), onSelect (func(id string), after an item's own
// OnSelect, with its id: menu-<n> when it has none), style, and the base props.
func AppMenuBar(p Props) *VNode { return jsx(appMenuBarType, p) }

// AppMenuBar renders where the compiler reaches it, so it has its own direction.
var appMenuBarType = &controlType{render: appMenuBar}

func appMenuBar(p Props, at place) Child {
	p = copyProps(p)
	id := orString(p["id"], "menubar")
	items, _ := p["items"].([]MenuBarItem)
	items = expandMenuRoles(items, func(action string) {
		if app := at.scope.app; app != nil {
			app.EditAction(action)
		}
	})
	onSelect, _ := p["onSelect"].(func(string))
	style := styleOf(p)
	delete(p, "items")
	delete(p, "onSelect")
	delete(p, "style")
	state := menuBarStateIn(at.scope, id)
	// Right-to-left, the bar runs from the right, menus hang from their item's right edge,
	// submenus open to the left and Left/Right swap.
	direction := at.direction(style["textDirection"])
	rtl := direction == "rtl"
	focus := focusLater(at.scope)
	scope := at.scope
	show := func(open, sub int) {
		if state.open == open && state.sub == sub {
			return
		}
		state.open, state.sub = open, sub
		scope.requestRender()
	}
	closeMenus := func() { show(-1, -1) }
	var tops []int
	for i, item := range items {
		if !item.Separator {
			tops = append(tops, i)
		}
	}
	idx := strconv.Itoa
	openAt := func(position int, focusFirst bool) {
		if len(tops) == 0 {
			return
		}
		next := tops[((position%len(tops))+len(tops))%len(tops)]
		item := items[next]
		if len(item.Items) == 0 {
			closeMenus()
			focus(id + "-menu-" + idx(next))
			return
		}
		show(next, -1)
		if !focusFirst {
			focus(id + "-menu-" + idx(next))
			return
		}
		for i, sub := range item.Items {
			if !sub.Separator && !sub.Disabled {
				focus(id + "-item-" + idx(next) + "-" + idx(i))
				break
			}
		}
	}
	choose := func(item MenuBarItem, fallback string) {
		closeMenus()
		if item.OnSelect != nil {
			item.OnSelect()
		}
		if onSelect != nil {
			if item.ID != "" {
				onSelect(item.ID)
			} else {
				onSelect(fallback)
			}
		}
	}
	itemStyle := S{"minHeight": 30, "padding": S{"left": 8, "right": 10}, "direction": "row", "align": "center", "justify": "between", "gap": 24,
		"radius": RadiusSm, "background": "#00000000", "hover": S{"background": T.Muted}, "focus": S{"background": T.Muted},
		"disabled": S{"foreground": T.DisabledForeground}}
	var popup func(popupID string, at S, list []MenuBarItem, path string, top int, nested, portal bool) *VNode
	menuEntries := func(list []MenuBarItem, path string, top int, nested bool) []Child {
		out := make([]Child, len(list))
		position := -1
		for i, t := range tops {
			if t == top {
				position = i
			}
		}
		for index, item := range list {
			if item.Separator {
				out[index] = View(Props{"key": "sep-" + idx(index), "style": S{"height": 1, "margin": S{"top": 4, "bottom": 4, "left": 6, "right": 6}, "background": T.Border}})
				continue
			}
			itemID := id + "-item-" + path + "-" + idx(index)
			label, _ := accessKey(item.Label)
			submenu := len(item.Items) > 0
			subOpen := submenu && !nested && state.sub == index
			control := S{"role": "menuitem", "label": label}
			if item.Checked != nil {
				control["checked"] = *item.Checked
			}
			if submenu {
				control["expanded"] = subOpen
			}
			press := Props{"id": itemID, "disabled": trueOrNil(item.Disabled), "control": control, "style": itemStyle,
				"onHover": func(entered bool) {
					if entered && !nested {
						if submenu {
							show(state.open, index)
						} else {
							show(state.open, -1)
						}
					}
				},
				"onKeyDown": func(pressed string) {
					key := logicalArrow(pressed, direction)
					switch {
					case key == "ArrowRight" && submenu && !nested:
						show(state.open, index)
					case key == "ArrowLeft" && nested:
						show(state.open, -1)
						parts := strings.Split(path, "-")
						focus(id + "-item-" + idx(top) + "-" + parts[len(parts)-1])
					case key == "ArrowRight":
						openAt(position+1, true)
					case key == "ArrowLeft":
						openAt(position-1, true)
					}
				}}
			if !item.Disabled {
				press["onClick"] = func() {
					if submenu {
						show(state.open, index)
						return
					}
					choose(item, itemID)
				}
			}
			var mark Child = View(Props{"style": S{"width": 14}})
			if item.Checked != nil && *item.Checked && item.Radio != "" {
				mark = View(Props{"style": S{"width": 14, "height": 14, "align": "center", "justify": "center"},
					"children": View(Props{"style": S{"width": 6, "height": 6, "radius": 3, "background": T.Foreground}})})
			} else if item.Checked != nil && *item.Checked {
				mark = Icon(Props{"name": "check", "size": 14})
			}
			color := T.Foreground
			if item.Disabled {
				color = T.DisabledForeground
			}
			var trailing Child
			if submenu {
				chevron := "chevron-right"
				if rtl {
					chevron = "chevron-left"
				}
				trailing = Icon(Props{"name": chevron, "size": 13, "color": T.MutedForeground})
			} else if item.Accelerator != "" {
				trailing = Text(Props{"size": 12, "color": T.MutedForeground, "children": item.Accelerator})
			}
			press["children"] = []Child{
				Row(Props{"gap": 8, "style": S{"align": "center"}, "children": []Child{mark, Text(Props{"size": 13, "color": color, "children": label})}}),
				trailing,
			}
			var sub Child
			if subOpen {
				at := S{"top": -5, "left": "100%"}
				if rtl {
					at = S{"top": -5, "right": "100%"}
				}
				sub = popup(id+"-submenu-"+idx(top)+"-"+idx(index), at, item.Items, path+"-"+idx(index), top, true, false)
			}
			out[index] = View(Props{"key": "item-" + idx(index), "style": S{"position": "relative"}, "children": []Child{Pressable(press), sub}})
		}
		return out
	}
	// The menu's surface: a portal over the window (a submenu is drawn inside its menu's).
	popup = func(popupID string, at S, list []MenuBarItem, path string, top int, nested, portal bool) *VNode {
		return Column(Props{"id": popupID, "portal": portal, "control": S{"role": "navigation", "orientation": "vertical"},
			// Typing moves focus to the next item the text names.
			"onTypeAhead": func(e TypeAheadEvent) {
				var shown []int
				for i, item := range list {
					if !item.Separator {
						shown = append(shown, i)
					}
				}
				from := -1
				for i, index := range shown {
					if id+"-item-"+path+"-"+idx(index) == e.Target {
						from = i
					}
				}
				next := TypeAheadMatch(e.Query, len(shown), func(i int) string {
					if list[shown[i]].Disabled {
						return ""
					}
					text, _ := accessKey(list[shown[i]].Label)
					return text
				}, from)
				if next >= 0 {
					focus(id + "-item-" + path + "-" + idx(shown[next]))
				}
			},
			"style": merge(S{"position": "absolute"}, at, S{"zIndex": popupZ + 1, "minWidth": 200, "padding": 4, "background": T.Card,
				"borderWidth": 1, "borderColor": T.Border, "radius": RadiusMd, "pointerEvents": "block",
				"shadow": S{"x": 0, "y": 6, "blur": 18, "color": "#0000002e"}}),
			"children": menuEntries(list, path, top, nested)})
	}
	z := 0
	if state.open >= 0 {
		z = popupZ
	}
	bar := make([]Child, len(tops))
	for position, index := range tops {
		item := items[index]
		open := state.open == index
		label, _ := accessKey(item.Label)
		menu := len(item.Items) > 0
		control := S{"role": "menuitem", "label": label}
		if menu {
			control = S{"role": "button", "label": label, "expanded": open}
		}
		background := "#00000000"
		if open {
			background = T.Muted
		}
		color := T.Foreground
		if item.Disabled {
			color = T.DisabledForeground
		}
		press := Props{"id": id + "-menu-" + idx(index), "rovingGroup": true, "disabled": trueOrNil(item.Disabled), "control": control,
			"onHover": func(entered bool) {
				if entered && state.open >= 0 && state.open != index && menu {
					show(index, -1)
				}
			},
			"onKeyDown": func(pressed string) {
				key := logicalArrow(pressed, direction)
				if menu && (key == "ArrowDown" || key == "Enter" || key == "Space") {
					openAt(position, true)
				} else if state.open >= 0 && (key == "ArrowRight" || key == "ArrowLeft") {
					step := -1
					if key == "ArrowRight" {
						step = 1
					}
					openAt(position+step, true)
				}
			},
			"style": S{"height": 26, "padding": S{"left": 9, "right": 9}, "align": "center", "justify": "center", "radius": RadiusSm,
				"background": background, "hover": S{"background": T.Muted}, "focus": S{"background": T.Muted},
				"disabled": S{"foreground": T.DisabledForeground}},
			"children": Text(Props{"size": 13, "color": color, "children": label})}
		if !item.Disabled {
			press["onClick"] = func() {
				if !menu {
					choose(item, id+"-menu-"+idx(index))
					return
				}
				if open {
					closeMenus()
				} else {
					show(index, -1)
				}
			}
		}
		var content Child
		if open && menu {
			side, at := S{"left": 0}, S{"top": 2, "left": 0}
			if rtl {
				side, at = S{"right": 0}, S{"top": 2, "right": 0}
			}
			content = View(Props{"id": id + "-content-" + idx(index), "portal": true, "dismissOnOutside": true, "onOutsideClick": closeMenus,
				"onEscape": func() {
					closeMenus()
					focus(id + "-menu-" + idx(index))
				},
				"style":    merge(S{"position": "absolute", "top": "100%"}, side, S{"zIndex": popupZ + 1, "positionTryFallbacks": "flip-block, flip-inline, flip-block flip-inline"}),
				"children": popup(id+"-popup-"+idx(index), at, item.Items, idx(index), index, false, true)})
		}
		bar[position] = View(Props{"key": "menu-" + idx(index), "style": S{"position": "relative"}, "children": []Child{Pressable(press), content}})
	}
	p["id"] = id
	p["control"] = S{"role": "navigation", "orientation": "horizontal"}
	p["style"] = merge(S{"height": 30, "padding": S{"left": 4, "right": 4}, "gap": 1, "align": "center", "shrink": 0, "position": "relative", "zIndex": z}, style)
	p["children"] = bar
	return Row(p)
}
