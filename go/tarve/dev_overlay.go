package tarve

import (
	"os"
	"strings"
)

// devError is the runtime error the dev overlay shows (Options.Dev).
type devError struct {
	source string
	err    error
	// broken: the overlay itself failed to compile or diff; it is not shown again.
	broken bool
}

// devErrorDismissID is the overlay's dismiss button (@tarve/core DEV_ERROR_DISMISS_ID).
const devErrorDismissID = "__tarve-dev-error-dismiss"

func (a *App) devMode() bool {
	if a.options.Dev != nil {
		return *a.options.Dev
	}
	return os.Getenv("TARVE_DEV") == "1"
}

// devOverlaySource: errors of these sources replace the view with the overlay in dev mode.
func devOverlaySource(source string) bool {
	kind, _, _ := strings.Cut(source, ":")
	switch kind {
	case "render", "event-handler", "listener", "hotkey", "lifecycle", "process":
		return true
	}
	return false
}

// showDevError puts the overlay up for an error reported while the app runs.
func (a *App) showDevError(source string, err error) {
	if !a.devMode() || a.committed == nil || a.ended || a.devOverlayBroken() {
		return
	}
	if source == "render" && a.devError != nil {
		// The overlay itself failed to diff or commit; showing it again would loop.
		a.devError.broken = true
		return
	}
	if !devOverlaySource(source) {
		return
	}
	a.devError = &devError{source: source, err: err}
	a.Update()
}

func (a *App) devOverlayBroken() bool { return a.devError != nil && a.devError.broken }

// devOverlayTree compiles the overlay in place of the view while a dev error is shown.
func (a *App) devOverlayTree() *CompiledTree {
	shown := a.devError
	if shown == nil || shown.broken || a.committed == nil {
		return nil
	}
	window := a.committed.Window
	scope := newRenderScope()
	scope.styles = a.scope.styles
	tree := compileTree(func() Child {
		return devErrorOverlay(shown, func() { a.devError = nil; a.Update() }, window["decorations"])
	},
		a.options.Debug, a.renderer(), scope, !a.options.Headless, nil, nil)
	tree.Window = window
	tree.Document["window"] = window
	tree.devOverlay = true
	a.decorateDocument(tree)
	return tree
}

// devErrorOverlay is the development error screen rendered in place of the app's view.
func devErrorOverlay(shown *devError, dismiss func(), decorations any) Child {
	source, event, _ := strings.Cut(shown.source, ":")
	origin := source
	if event != "" {
		origin += " · " + event
	}
	message := shown.err.Error()
	first, stack, _ := strings.Cut(message, "\n")
	lines := strings.Split(stack, "\n")
	if len(lines) > 12 {
		lines = lines[:12]
	}
	for i := range lines {
		lines[i] = strings.TrimSpace(lines[i])
	}
	stack = strings.TrimSpace(strings.Join(lines, "\n"))
	var closeRow Child
	// Undecorated apps lose their custom TitleBar while the overlay is up; keep the window movable and closable.
	if decorations == false {
		closeRow = E("div", Props{"dragRegion": true, "style": S{"flexDirection": "row", "justify": "end"}},
			E("div", Props{"windowAction": "close", "focusable": true, "padding": 4}, E("span", Props{"size": 12, "color": "#fecaca"}, "Close window")))
	}
	var trace Child
	if stack != "" {
		trace = Scroll(Props{"flex": 1}, E("span", Props{"size": 12, "color": "#fecaca"}, stack))
	}
	return Window(Props{"title": "Tarve — runtime error", "style": S{"background": "#1f1315", "padding": 24, "gap": 12}},
		closeRow,
		E("span", Props{"size": 12, "weight": 600, "color": "#fca5a5"}, "Runtime error ("+origin+")"),
		E("span", Props{"size": 18, "weight": 600, "color": "#fef2f2"}, "Error: "+first),
		trace,
		E("span", Props{"size": 12, "color": "#d4d4d8"}, "Fix the code and save to remount, or dismiss to render the app again."),
		E("div", Props{"style": S{"flexDirection": "row"}}, E("button", Props{"id": devErrorDismissID, "variant": "secondary", "onClick": dismiss}, "Dismiss")))
}
