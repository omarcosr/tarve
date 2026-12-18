package tarve

import (
	"errors"
	"fmt"
	"sync"
	"time"
)

// GlobalHotkeyOptions is RegisterGlobalHotkey's options. Description says what the hotkey does: a
// Wayland desktop shows it in the dialog where the user confirms its keys (default: the accelerator).
type GlobalHotkeyOptions struct {
	Description string
}

// GlobalHotkeyResult is RegisterGlobalHotkey's answer, as @tarve/core's GlobalHotkeyResult.
type GlobalHotkeyResult struct {
	// Accelerator is the canonical form (NormalizeHotkey), as UnregisterGlobalHotkey takes it.
	Accelerator string
	// Supported is false where there are no system-wide hotkeys: macOS, Android, a session without a
	// display, a Wayland desktop whose portal has no GlobalShortcuts.
	Supported bool
	// Registered: the hotkey holds its keys, and its handler runs on each press.
	Registered bool
	// Code says why it is not registered: "unsupported", "conflict" (another app holds the keys, or
	// this app registered it already), "denied" (turned down in the Wayland portal's dialog),
	// "invalid" or "failed"; Error says it in words.
	Code, Error string
	// Trigger: on Wayland, the keys the desktop bound it to, as the desktop names them.
	Trigger string
}

// globalHotkeys is the app's global hotkey handlers, one per accelerator, kept once native answers
// that the hotkey holds its keys. Native runs the commands in the order they are sent, which is the
// order of the table's changes, so a register followed by an unregister of the same accelerator,
// before the first answer, ends unregistered: its handler is not kept. Calls come from any
// goroutine; presses run on the app's.
type globalHotkeys struct {
	mu           sync.Mutex
	handlers     map[string]func()
	unregistered map[string]int
	all          int
}

type globalEpoch struct{ all, one int }

// keep holds handler for name unless name was unregistered since at.
func (g *globalHotkeys) keep(name string, at globalEpoch, handler func()) {
	g.mu.Lock()
	defer g.mu.Unlock()
	if (globalEpoch{g.all, g.unregistered[name]}) != at {
		return
	}
	if g.handlers == nil {
		g.handlers = map[string]func(){}
	}
	g.handlers[name] = handler
}

func (g *globalHotkeys) drop(name string) {
	delete(g.handlers, name)
	if g.unregistered == nil {
		g.unregistered = map[string]int{}
	}
	g.unregistered[name]++
}

func (g *globalHotkeys) dropAll() {
	g.handlers = nil
	g.all++
}

// sendGlobal makes change to the handler table and sends command, both under the table's lock: the
// commands reach native in the order of the changes. It returns name's epoch then, and the wait for
// the answer.
func (a *App) sendGlobal(name string, change func(*globalHotkeys), command S) (globalEpoch, func(time.Duration) (map[string]any, error), error) {
	g := &a.global
	g.mu.Lock()
	defer g.mu.Unlock()
	if change != nil {
		change(g)
	}
	wait, err := a.sendRequest(command)
	return globalEpoch{g.all, g.unregistered[name]}, wait, err
}

func (g *globalHotkeys) handler(name string) func() {
	g.mu.Lock()
	defer g.mu.Unlock()
	return g.handlers[name]
}

// normalizeAccelerator is NormalizeHotkey with its panic as an error.
func normalizeAccelerator(accelerator string) (name string, err error) {
	defer func() {
		if r := recover(); r != nil {
			err = fmt.Errorf("%v", r)
		}
	}()
	return NormalizeHotkey(accelerator), nil
}

// RegisterGlobalHotkey runs handler on accelerator system-wide: whichever app has focus, and while
// the app's windows are hidden. It returns once the system answers: Registered, else Code and Error
// say why (a conflict with another app is not an error of the call). The key is the one the active
// layout types the accelerator's character with, as for RegisterHotkey. On Wayland the desktop asks
// the user to confirm the keys first, so the call waits for the user: call it from a goroutine.
// Windows and Linux (X11, and Wayland where the portal has GlobalShortcuts); macOS and Android answer
// Supported false.
func (a *App) RegisterGlobalHotkey(accelerator string, handler func(), options ...GlobalHotkeyOptions) (GlobalHotkeyResult, error) {
	name, err := normalizeAccelerator(accelerator)
	if err != nil {
		return GlobalHotkeyResult{}, err
	}
	if handler == nil {
		return GlobalHotkeyResult{}, errors.New("tarve: RegisterGlobalHotkey needs a handler")
	}
	command := S{"type": "globalHotkey", "action": "register", "accelerator": name}
	for _, o := range options {
		if o.Description != "" {
			command["description"] = o.Description
		}
	}
	at, wait, err := a.sendGlobal(name, nil, command)
	if err != nil {
		return GlobalHotkeyResult{}, err
	}
	// On Wayland the answer waits for the user's dialog: no timeout.
	ev, err := wait(0)
	if err != nil {
		return GlobalHotkeyResult{}, err
	}
	result := GlobalHotkeyResult{Accelerator: name}
	result.Supported, _ = ev["supported"].(bool)
	result.Registered, _ = ev["registered"].(bool)
	result.Code, _ = ev["code"].(string)
	result.Error, _ = ev["error"].(string)
	result.Trigger, _ = ev["trigger"].(string)
	if result.Registered {
		a.global.keep(name, at, handler)
	}
	return result, nil
}

// UnregisterGlobalHotkey lets the keys of a global hotkey go: its handler runs no more.
func (a *App) UnregisterGlobalHotkey(accelerator string) error {
	name, err := normalizeAccelerator(accelerator)
	if err != nil {
		return err
	}
	drop := func(g *globalHotkeys) { g.drop(name) }
	return a.unregisterGlobal(name, drop, S{"type": "globalHotkey", "action": "unregister", "accelerator": name})
}

// UnregisterAllGlobalHotkeys lets every global hotkey of the app go.
func (a *App) UnregisterAllGlobalHotkeys() error {
	return a.unregisterGlobal("", (*globalHotkeys).dropAll, S{"type": "globalHotkey", "action": "unregisterAll"})
}

func (a *App) unregisterGlobal(name string, change func(*globalHotkeys), command S) error {
	_, wait, err := a.sendGlobal(name, change, command)
	if err != nil {
		return err
	}
	// Native answers an unregister at once: it never waits for a dialog.
	ev, err := wait(10 * time.Second)
	if err != nil {
		return err
	}
	// Where there are none, there is nothing to unregister.
	if message, _ := ev["error"].(string); message != "" && ev["supported"] == true {
		return fmt.Errorf("tarve: %v: %s", command["action"], message)
	}
	return nil
}
