package tarve

import (
	"fmt"
	"os"
)

// syncMedia loads the committed tree's media and focuses what it should: requested is the focus
// request of the handler behind the commit or of a component as it rendered ("" for none).
func (a *App) syncMedia(requested string) {
	if a.ended || a.committed == nil {
		return
	}
	wanted := a.committed.Media
	for id := range a.loadedMedia {
		if r := wanted[id]; r == nil || r.Src == "" {
			delete(a.loadedMedia, id)
			a.sendInternal(S{"type": "media", "id": id, "action": "unload"})
		}
	}
	for _, id := range sortedKeys(wanted) {
		r := wanted[id]
		if r.Src == "" {
			continue
		}
		prev := a.loadedMedia[id]
		src := resolveMediaPath(r.Src)
		if prev == nil || resolveMediaPath(prev.Src) != src || prev.Video != r.Video {
			c := S{"type": "media", "id": id, "action": "load", "src": src, "loop": r.Loop, "muted": r.Muted, "volume": r.Volume}
			if r.Video {
				c["kind"] = "video"
			}
			a.sendInternal(c)
			if r.Rate != 1 {
				a.sendInternal(S{"type": "media", "id": id, "action": "rate", "rate": r.Rate})
			}
			if r.AutoPlay {
				a.sendInternal(S{"type": "media", "id": id, "action": "play"})
			}
		} else {
			if prev.Loop != r.Loop || prev.Muted != r.Muted || prev.Volume != r.Volume {
				a.sendInternal(S{"type": "media", "id": id, "action": "set", "loop": r.Loop, "muted": r.Muted, "volume": r.Volume})
			}
			if prev.Rate != r.Rate {
				a.sendInternal(S{"type": "media", "id": id, "action": "rate", "rate": r.Rate})
			}
		}
		a.loadedMedia[id] = r
	}
	a.syncAutoFocus(requested)
}

// syncAutoFocus focuses the autoFocus control a commit added (app.ts syncAutoFocus), the last in
// document order when several came at once, as a browser does; each is focused once while its
// node stays in the tree. A component's focus request, made by the handler behind the commit or
// as it rendered, comes after them: one focus command goes, to it.
func (a *App) syncAutoFocus(requested string) {
	for id := range a.autoFocused {
		if a.committed.Nodes[id] == nil {
			delete(a.autoFocused, id)
		}
	}
	last := ""
	for _, id := range a.committed.AutoFocus {
		if !a.autoFocused[id] {
			a.autoFocused[id] = true
			last = id
		}
	}
	if requested != "" && a.committed.Nodes[requested] != nil {
		last = requested
	}
	if last != "" {
		a.sendInternal(S{"type": "focus", "id": last})
	}
}

// ShowOptions are ShowWith's options.
type ShowOptions struct {
	// Activate false shows the window, restoring it if minimized, without taking the
	// foreground: the app in use keeps the keyboard and a drag in progress in another window
	// goes on. Windows does that; on macOS showing the window still makes it the key window,
	// and on X11 restoring a minimized window asks the window manager to activate it.
	// Nil or true: the window activates when shown, unless its activation says otherwise.
	Activate *bool
}

// Show shows the window and restores it if minimized (app.show in TypeScript).
func (a *App) Show() { a.ShowWith(ShowOptions{}) }

// ShowWith is Show with options (app.show(options) in TypeScript).
func (a *App) ShowWith(options ShowOptions) {
	command := S{"type": "window", "action": "show"}
	if options.Activate != nil && !*options.Activate {
		command["activate"] = false
	}
	a.sendPublic(command)
}

func (a *App) Hide()     { a.sendPublic(S{"type": "window", "action": "hide"}) }
func (a *App) Minimize() { a.sendPublic(S{"type": "window", "action": "minimize"}) }
func (a *App) Activate() { a.sendPublic(S{"type": "window", "action": "activate"}) }

// SetMaximized maximizes (true) or restores (false) the window.
func (a *App) SetMaximized(maximized bool) {
	action := "unmaximize"
	if maximized {
		action = "maximize"
	}
	a.sendPublic(S{"type": "window", "action": action})
}

// SetFullscreen switches borderless full screen on (true) or off (false).
func (a *App) SetFullscreen(fullscreen bool) {
	action := "exitFullscreen"
	if fullscreen {
		action = "fullscreen"
	}
	a.sendPublic(S{"type": "window", "action": action})
}

// ToggleFullscreen switches borderless full screen.
func (a *App) ToggleFullscreen() { a.sendPublic(S{"type": "window", "action": "toggleFullscreen"}) }

// windowOptionCommands are the commands that take the window from the Window props of previous
// to those of next: its limits, its features and its zoom, each when it changed.
func windowOptionCommands(previous, next S) []S {
	var commands []S
	if previous["maxWidth"] != next["maxWidth"] || previous["maxHeight"] != next["maxHeight"] || previous["aspectRatio"] != next["aspectRatio"] {
		command := S{"type": "windowLimits"}
		for _, key := range []string{"maxWidth", "maxHeight", "aspectRatio"} {
			if v, ok := next[key]; ok {
				command[key] = v
			}
		}
		commands = append(commands, command)
	}
	features := []string{"clickThrough", "contentProtection", "allWorkspaces", "zoomShortcuts"}
	for _, key := range features {
		if truthy(previous[key]) != truthy(next[key]) {
			command := S{"type": "windowFeatures"}
			for _, key := range features {
				command[key] = truthy(next[key])
			}
			commands = append(commands, command)
			break
		}
	}
	zoom := func(w S) float64 {
		if z, ok := num(w["zoom"]); ok {
			return z
		}
		return 1
	}
	if zoom(previous) != zoom(next) {
		commands = append(commands, S{"type": "windowZoom", "zoom": zoom(next)})
	}
	return commands
}

// WindowChange is a change the window went through (OnWindowChange): Change is "minimize",
// "restore" (from minimized), "maximize", "unmaximize" (from maximized), "show", "hide" or "move";
// for "move", X and Y are its outer top-left in physical screen px.
type WindowChange struct {
	Change string
	X, Y   float64
}

// OnWindowChange calls listener as the window is minimized, restored, maximized, unmaximized,
// shown, hidden or moved, however that happened, once per change; native reports them only while
// a listener is registered. Windows and X11 report all of them; Wayland tells a window neither
// that it is minimized nor where it is, so there minimize, restore and move never come and the app
// gets an error saying so. macOS and Android report none: the app gets an "unsupported" error as a
// listener registers. The returned func removes the listener.
func (a *App) OnWindowChange(listener func(WindowChange)) func() {
	entry := &listener
	a.windowChangeListeners = append(a.windowChangeListeners, entry)
	a.syncWindowEvents()
	return func() {
		for i, l := range a.windowChangeListeners {
			if l == entry {
				a.windowChangeListeners = append(a.windowChangeListeners[:i:i], a.windowChangeListeners[i+1:]...)
				a.syncWindowEvents()
				break
			}
		}
	}
}

func (a *App) syncWindowEvents() {
	wanted := len(a.windowChangeListeners) > 0 && !a.ended
	if wanted == a.windowEventsSent {
		return
	}
	a.windowEventsSent = wanted
	a.sendInternal(S{"type": "windowEvents", "enabled": wanted})
}

// SetIcon makes the PNG, ICO, JPEG or WebP file at path the window's own icon from now on.
// Windows (title bar and taskbar) and X11; Wayland takes the icon from the app's desktop entry, so
// there the app gets an error, and macOS and Android report it "unsupported". An empty file
// returns an error.
func (a *App) SetIcon(path string) error {
	bytes, err := os.ReadFile(nativeAssetPath(path))
	if err != nil {
		return err
	}
	if len(bytes) == 0 {
		return fmt.Errorf("tarve: SetIcon: %s is empty", path)
	}
	if a.ended {
		return nil
	}
	handle, err := a.bridge.putBytes(bytes)
	if err != nil {
		return err
	}
	defer a.bridge.releaseBytes(handle)
	a.sendPublic(S{"type": "windowIcon", "icon": handle})
	return nil
}

// SetZoom sets the content zoom (0.25–5): layout and text are laid out and drawn this much larger;
// the window keeps its size.
func (a *App) SetZoom(zoom float64) {
	if !(zoom >= 0.25 && zoom <= 5) {
		panic("tarve: SetZoom takes a number from 0.25 to 5")
	}
	a.sendPublic(S{"type": "windowZoom", "zoom": zoom})
}

// Zoom is the content zoom now (1: none), as zoom events report it.
func (a *App) Zoom() float64 { return a.zoom }

// OnZoomChange calls listener when the content zoom changes (SetZoom, the zoom prop or the zoom
// keys of zoomShortcuts). The returned func removes it.
func (a *App) OnZoomChange(listener func(float64)) func() {
	entry := &listener
	a.zoomListeners = append(a.zoomListeners, entry)
	return func() {
		for i, l := range a.zoomListeners {
			if l == entry {
				a.zoomListeners = append(a.zoomListeners[:i:i], a.zoomListeners[i+1:]...)
				break
			}
		}
	}
}

// windowEvent runs the listeners of a windowChange or zoom event.
func (a *App) windowEvent(kind string, ev map[string]any) {
	switch kind {
	case "windowChange":
		change := WindowChange{}
		change.Change, _ = ev["change"].(string)
		change.X, _ = num(ev["x"])
		change.Y, _ = num(ev["y"])
		for _, l := range append([]*func(WindowChange){}, a.windowChangeListeners...) {
			a.invoke("windowChange", "", func() { (*l)(change) })
		}
	case "zoom":
		zoom, ok := num(ev["zoom"])
		if !ok || zoom == a.zoom {
			return
		}
		a.zoom = zoom
		for _, l := range append([]*func(float64){}, a.zoomListeners...) {
			a.invoke("zoom", "", func() { (*l)(zoom) })
		}
	}
}
