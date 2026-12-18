package tarve

import (
	"errors"
	"fmt"
	"math"
	"os"
)

// Native menus: tray icons and their menus, popup (context) menus, the native menu bar and the
// Edit role, as the TypeScript API has them.

// TrayMenuItem is an entry of a tray menu, popup menu or native menu bar. Separator draws a line;
// Items makes a submenu; Accelerator is shown next to the label (the app handles the key). Radio
// names the group of a radio item (consecutive radio items of one group are its choices; Checked
// marks the chosen one). Role makes an Edit item run natively on the focused text field: one of
// "undo", "redo", "cut", "copy", "paste", "delete", "selectAll", or "edit" for a whole Edit
// submenu, with the system's labels and shortcuts unless Label or Accelerator are given; a role
// item needs no ID (in a tray menu it runs in the app's first window). "&" in a label marks its
// access key; "&&" is a literal "&".
type TrayMenuItem struct {
	ID, Label   string
	Accelerator string
	Radio       string
	Role        string
	Separator   bool
	Checked     *bool
	Disabled    bool
	OnSelect    func()
	Items       []TrayMenuItem
}

// MenuItem is an entry of a popup menu or native menu bar (the same as a tray menu entry).
type MenuItem = TrayMenuItem

// TrayPointer is where a press on tray icon Tray was: the screen point in physical px, where the
// system tells it (HasPoint).
type TrayPointer struct {
	Tray     string
	X, Y     float64
	HasPoint bool
}

type TrayOptions struct {
	// ID names the icon: icons of different IDs show side by side, and Tray with an ID already
	// shown replaces that icon. Default "tray".
	ID            string
	Icon, Tooltip string
	Menu          []TrayMenuItem
	OnClick       func()
	OnDoubleClick func()
	// OnClickAt and OnDoubleClickAt are OnClick and OnDoubleClick with where the press was; each
	// handler set runs.
	OnClickAt       func(TrayPointer)
	OnDoubleClickAt func(TrayPointer)
	// OnRightClick runs on a secondary click (or Shift+F10 on the icon); the icon's menu, if it has
	// one, opens with it as it was set. Linux reports the host opening the menu (a right click on an
	// icon with a menu). Change no menu items there: a Linux host showing the menu has them
	// renumbered under it and can lose the click (labels and Checked may change).
	OnRightClick func(TrayPointer)
	OnMenu       func(id string)
	// OnAvailability runs when the system answers whether the icon can be seen, and on every change.
	OnAvailability func(TrayAvailability)
}

// TrayAvailability says whether the tray icon can be seen, as in the TypeScript API:
// Supported is false where the platform has no system tray; Available is false while no
// tray host runs (a Linux desktop without a StatusNotifierItem host, Windows before
// Explorer started), and becomes true when one starts. Reason says why not.
type TrayAvailability struct {
	Supported, Available bool
	Reason               string
}

// TrayIconRect is where a tray icon is on the screen, in physical px. Supported is false where
// the system never tells it (Linux StatusNotifierItem hosts, macOS, Android); Known is false,
// with Reason, when it cannot be known.
type TrayIconRect struct {
	Supported, Known    bool
	X, Y, Width, Height float64
	Reason              string
}

const defaultTrayID = "tray"

// trayIcon is one icon's state; the native icon outlives a replaced TrayHandle.
type trayIcon struct {
	options  TrayOptions
	handlers map[string]func()
	iconSent string
	state    *TrayAvailability
}

// TrayHandle is a tray icon shown by App.TrayIcon.
type TrayHandle struct {
	a    *App
	id   string
	icon *trayIcon
}

var editRoles = map[string]bool{"edit": true, "undo": true, "redo": true, "cut": true, "copy": true, "paste": true, "delete": true, "selectAll": true}

// convertMenu turns menu items into the native form, collecting each OnSelect in handlers and
// calling each (when given) with every selectable item. A tray menu's items need an ID; elsewhere a
// selectable item without one gets menu-<n>, as in the TypeScript API. It refuses an unknown role
// and a duplicate ID.
func convertMenu(items []TrayMenuItem, handlers map[string]func(), seen map[string]bool, kind string, each func(TrayMenuItem)) ([]any, error) {
	generated := 0
	return convertMenuItems(items, handlers, seen, kind, &generated, each)
}

func convertMenuItems(items []TrayMenuItem, handlers map[string]func(), seen map[string]bool, kind string, generated *int, each func(TrayMenuItem)) ([]any, error) {
	out := make([]any, len(items))
	for i, it := range items {
		switch {
		case it.Separator:
			out[i] = S{"separator": true}
			continue
		case it.Role != "":
			if !editRoles[it.Role] {
				return nil, fmt.Errorf("tarve: unknown %s menu item role %q", kind, it.Role)
			}
			m := S{"role": it.Role}
			if it.Label != "" {
				m["label"] = it.Label
			}
			if it.Accelerator != "" {
				m["accelerator"] = it.Accelerator
			}
			if it.Disabled {
				m["disabled"] = true
			}
			out[i] = m
			continue
		}
		if it.ID == "" && kind == "tray" {
			return nil, errors.New("tarve: tray menu items need an id")
		}
		if len(it.Items) > 0 {
			submenu, err := convertMenuItems(it.Items, handlers, seen, kind, generated, each)
			if err != nil {
				return nil, err
			}
			m := S{"label": it.Label, "items": submenu}
			if it.Disabled {
				m["disabled"] = true
			}
			out[i] = m
			continue
		}
		if it.ID == "" {
			*generated++
			it.ID = fmt.Sprintf("menu-%d", *generated)
		}
		if seen[it.ID] {
			return nil, errors.New("tarve: duplicate " + kind + " menu id " + it.ID)
		}
		seen[it.ID] = true
		if it.OnSelect != nil {
			handlers[it.ID] = it.OnSelect
		}
		if each != nil {
			each(it)
		}
		m := S{"id": it.ID, "label": it.Label}
		if it.Radio != "" {
			m["radio"] = it.Radio
		}
		if it.Accelerator != "" {
			m["accelerator"] = it.Accelerator
		}
		if it.Checked != nil {
			m["checked"] = *it.Checked
		}
		if it.Disabled {
			m["disabled"] = true
		}
		out[i] = m
	}
	return out, nil
}

func trayCommand(id string, tray any) S {
	command := S{"type": "tray", "tray": tray}
	if id != defaultTrayID {
		command["id"] = id
	}
	return command
}

func (a *App) trayEvent(kind string, ev map[string]any, run func(string, func())) {
	id, _ := ev["tray"].(string)
	if id == "" {
		id = defaultTrayID
	}
	icon := a.trays[id]
	if icon == nil {
		return
	}
	switch kind {
	case "tray":
		at := TrayPointer{Tray: id}
		at.X, at.HasPoint = num(ev["x"])
		at.Y, _ = num(ev["y"])
		var plain func()
		var located func(TrayPointer)
		name := "trayClick"
		switch ev["action"] {
		case "click":
			plain, located = icon.options.OnClick, icon.options.OnClickAt
		case "doubleClick":
			plain, located, name = icon.options.OnDoubleClick, icon.options.OnDoubleClickAt, "trayDoubleClick"
		case "rightClick":
			located, name = icon.options.OnRightClick, "trayRightClick"
		}
		run(name, plain)
		if located != nil {
			run(name, func() { located(at) })
		}
	case "trayAvailability":
		state := TrayAvailability{}
		state.Supported, _ = ev["supported"].(bool)
		state.Available, _ = ev["available"].(bool)
		state.Reason, _ = ev["reason"].(string)
		if icon.state != nil && *icon.state == state {
			return
		}
		icon.state = &state
		if on := icon.options.OnAvailability; on != nil {
			run("trayAvailability", func() { on(state) })
		}
	case "trayMenu":
		item, _ := ev["id"].(string)
		run("trayMenu", icon.handlers[item])
		if on := icon.options.OnMenu; on != nil {
			run("trayMenu", func() { on(item) })
		}
	}
}

// Tray shows a system tray icon (Windows, Linux), as TrayIcon does, for apps that need no handle.
func (a *App) Tray(options TrayOptions) {
	a.TrayIcon(options)
}

// TrayIcon shows a system tray icon (Windows, Linux): another icon for a new options.ID, a
// replacement of the icon with that ID (default "tray") otherwise.
func (a *App) TrayIcon(options TrayOptions) *TrayHandle {
	id := options.ID
	if id == "" {
		id = defaultTrayID
	}
	options.ID = id
	icon := &trayIcon{options: options}
	if previous := a.trays[id]; previous != nil {
		// The native icon is updated in place: it keeps the icon sent and the system's answer.
		icon.state, icon.iconSent = previous.state, previous.iconSent
	}
	if !a.applyTray(id, icon) {
		return &TrayHandle{a: a, id: id}
	}
	a.trays[id] = icon
	// A replacing tray has no new answer coming (the native icon is updated in place).
	if icon.state != nil && options.OnAvailability != nil {
		options.OnAvailability(*icon.state)
	}
	return &TrayHandle{a: a, id: id, icon: icon}
}

func (a *App) applyTray(id string, icon *trayIcon) bool {
	handlers := map[string]func(){}
	menu, err := convertMenu(icon.options.Menu, handlers, map[string]bool{}, "tray", nil)
	if err != nil {
		panic(err.Error())
	}
	tray := S{"menu": menu}
	icon.handlers = handlers
	path := icon.options.Icon
	if path == "" {
		path = a.options.Icon
		if path == "" && a.options.AppIdentity != nil {
			path = a.options.AppIdentity.Icon
		}
	}
	var iconHandle uint32
	if path != "" && path != icon.iconSent {
		if bytes, err := os.ReadFile(nativeAssetPath(path)); err == nil {
			if len(bytes) == 0 {
				tray["iconData"] = ""
			} else if iconHandle, err = a.bridge.putBytes(bytes); err != nil {
				a.reportError("bridge", err)
				return false
			} else {
				tray["iconData"] = iconHandle
			}
			icon.iconSent = path
		}
	}
	if icon.options.Tooltip != "" {
		tray["tooltip"] = icon.options.Tooltip
	}
	a.sendPublic(trayCommand(id, tray))
	if iconHandle != 0 {
		a.bridge.releaseBytes(iconHandle)
	}
	return true
}

// TrayAvailability is the system's last answer for the default tray icon; nil until it answered.
func (a *App) TrayAvailability() *TrayAvailability {
	if icon := a.trays[defaultTrayID]; icon != nil {
		return icon.state
	}
	return nil
}

// RemoveTray removes the default tray icon ("tray").
func (a *App) RemoveTray() {
	if a.trays[defaultTrayID] == nil {
		return
	}
	delete(a.trays, defaultTrayID)
	a.sendPublic(trayCommand(defaultTrayID, nil))
}

func (h *TrayHandle) current() *trayIcon {
	if h.icon == nil || h.a.trays[h.id] != h.icon {
		return nil
	}
	return h.icon
}

// ID is the icon's id.
func (h *TrayHandle) ID() string { return h.id }

// Update replaces the icon's options (its ID stays); the shell icon is modified in place.
func (h *TrayHandle) Update(options TrayOptions) {
	icon := h.current()
	if icon == nil {
		return
	}
	options.ID = h.id
	icon.options = options
	h.a.applyTray(h.id, icon)
}

// Remove removes the icon; a handle another Tray call replaced does nothing.
func (h *TrayHandle) Remove() {
	if h.current() == nil {
		return
	}
	delete(h.a.trays, h.id)
	h.a.sendPublic(trayCommand(h.id, nil))
}

// Availability is the system's last answer for this icon; nil until it answered.
func (h *TrayHandle) Availability() *TrayAvailability {
	if icon := h.current(); icon != nil {
		return icon.state
	}
	return nil
}

// Rect asks where the icon is on the screen, to anchor a panel window to it: Windows asks the
// shell; Linux tray hosts never tell (anchor to OnClick's point there). It waits for native's
// answer: call it from a goroutine.
func (h *TrayHandle) Rect() (TrayIconRect, error) {
	command := S{"type": "trayRect"}
	if h.id != defaultTrayID {
		command["id"] = h.id
	}
	ev, err := h.a.Request(command, 0)
	if err != nil {
		return TrayIconRect{}, err
	}
	rect := TrayIconRect{}
	rect.Supported, _ = ev["supported"].(bool)
	if reason, ok := ev["error"].(string); ok {
		rect.Reason = reason
		return rect, nil
	}
	var hasX, hasY, hasW, hasH bool
	rect.X, hasX = num(ev["x"])
	rect.Y, hasY = num(ev["y"])
	rect.Width, hasW = num(ev["width"])
	rect.Height, hasH = num(ev["height"])
	rect.Known = hasX && hasY && hasW && hasH
	if !rect.Known {
		rect.Reason = "the system gave no rectangle"
	}
	return rect, nil
}

// PopupMenu shows items as a context menu at (x, y) in logical window px, or at the pointer when at
// is nil, and returns once it closes with the id of the item chosen ("" when dismissed or for an
// Edit role item, which ran on the field), after posting the item's OnSelect to the app's
// goroutine. Windows shows its own popup menu; Linux draws it in the window. It returns an error
// where there is neither (macOS, Android), while another popup menu of the window is open, on Linux
// while the window is hidden or minimized, and for a point that is not finite or a menu Tray would
// refuse. It waits for the user: call it from a goroutine.
func (a *App) PopupMenu(items []MenuItem, at *Point) (string, error) {
	if at != nil && (math.IsNaN(at.X) || math.IsInf(at.X, 0) || math.IsNaN(at.Y) || math.IsInf(at.Y, 0)) {
		return "", errors.New("tarve: PopupMenu x and y must be finite numbers")
	}
	handlers := map[string]func(){}
	menu, err := convertMenu(items, handlers, map[string]bool{}, "popup", nil)
	if err != nil {
		return "", err
	}
	command := S{"type": "popupMenu", "menu": menu}
	if at != nil {
		command["x"], command["y"] = at.X, at.Y
	}
	ev, err := a.Request(command, 0)
	if err != nil {
		return "", err
	}
	if message, ok := ev["error"].(string); ok {
		return "", errors.New(message)
	}
	id, _ := ev["id"].(string)
	if handler := handlers[id]; handler != nil {
		a.Post(func() {
			if a.invoke("popupMenu", id, handler) {
				a.Update()
			}
		})
	}
	return id, nil
}

// MenuBar replaces the window's native menu bar (a Win32 menu on Windows, framed windows only;
// other systems report an error); nil removes it. Top-level items with Items are its menus.
// Choosing an item runs its OnSelect, and so does its Accelerator, registered as a hotkey
// (RegisterHotkey, which panics on one it cannot read) unless the item is disabled.
func (a *App) MenuBar(items []MenuItem) {
	for _, remove := range a.menuHotkeys {
		remove()
	}
	a.menuHotkeys = nil
	a.menuHandlers = map[string]func(){}
	if items == nil {
		a.sendPublic(S{"type": "menuBar", "menu": nil})
		return
	}
	menu, err := convertMenu(items, a.menuHandlers, map[string]bool{}, "menu bar", func(it TrayMenuItem) {
		if it.OnSelect != nil && it.Accelerator != "" && !it.Disabled {
			a.menuHotkeys = append(a.menuHotkeys, a.RegisterHotkey(it.Accelerator, it.OnSelect))
		}
	})
	if err != nil {
		panic(err.Error())
	}
	a.sendPublic(S{"type": "menuBar", "menu": menu})
}

// EditAction runs action ("undo", "redo", "cut", "copy", "paste", "delete", "selectAll") on the
// focused text field as its shortcut does: what Edit menu items and toolbar buttons do. While no
// field has focus it acts on the field focus last left for another node or window, with the
// selection that field had.
func (a *App) EditAction(action string) error {
	if !editRoles[action] || action == "edit" {
		return fmt.Errorf("tarve: unknown edit action %q", action)
	}
	a.sendPublic(S{"type": "editAction", "action": action})
	return nil
}
