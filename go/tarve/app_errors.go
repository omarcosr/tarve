package tarve

import (
	"errors"
	"fmt"
	"log"
)

// ReportErrorOptions are what OnError hears with an error passed to ReportError.
type ReportErrorOptions struct {
	// Source is "app" (the default, when empty), or "listener" for a callback the app called
	// that failed.
	Source string
	// Event is what failed; it follows the source after a colon.
	Event string
}

// ReportError reports an error the app, or a package it uses, caught but cannot handle, as the
// app's own errors are (app.reportError in TypeScript): OnError hears it as its Source, then
// ":"+Event when given, or without OnError it is logged; a "listener" one puts up the dev error
// overlay as a listener's error does. Any other Source returns an error, and nothing is
// reported.
func (a *App) ReportError(err error, options ...ReportErrorOptions) error {
	var option ReportErrorOptions
	if len(options) > 0 {
		option = options[0]
	}
	source := option.Source
	switch source {
	case "":
		source = "app"
	case "app", "listener":
	default:
		return fmt.Errorf("tarve: ReportError: source must be \"app\" or \"listener\", not %q", source)
	}
	if option.Event != "" {
		source += ":" + option.Event
	}
	a.reportError(source, err)
	return nil
}

func (a *App) reportError(source string, err error) {
	if a.options.OnError != nil {
		a.options.OnError(source, err)
	} else {
		log.Printf("[tarve] %s: %v", source, err)
	}
	// The overlay is app state: an error reported on another goroutine (a listener, a request)
	// puts it up on the app goroutine.
	if !a.devMode() {
		return
	}
	if a.loop().runner.Load() == goroutineID() {
		a.showDevError(source, err)
	} else {
		a.Post(func() { a.showDevError(source, err) })
	}
}

// nativeError reports a native error event; one with "fatal": true ended the app, and Run returns it.
func (a *App) nativeError(ev map[string]any) {
	msg, _ := ev["message"].(string)
	err := errors.New(msg)
	if fatal, _ := ev["fatal"].(bool); fatal && a.fatal == nil {
		a.fatal = err
	}
	a.reportError("native", err)
}
