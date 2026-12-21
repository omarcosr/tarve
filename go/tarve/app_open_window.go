package tarve

import (
	"errors"
	"strconv"
)

// OpenWindowOptions are the options of a window opened with OpenWindow: ID names it in native
// events (unique among the app's open windows; default "window-<n>"); the rest are Options of its
// own, the opener's Debug, Renderer, OnError, MaxFps, MSAA, TextRendering, LowPower and
// NoRenderAfterHandlers by default.
type OpenWindowOptions struct {
	ID string
	// RememberWindow keeps this window's bounds between runs under its ID (or Key).
	RememberWindow bool
	Key            string
	Debug          *bool
	Renderer       string
	OnError        func(source string, err error)
	Dev            *bool
	MaxFps         float64
	MSAA           *int
	TextRendering  string
	LowPower       *bool
	KeyboardEvents bool
	PointerEvents  bool
	CloseBehavior  string
	// NoRenderAfterHandlers is Options.NoRenderAfterHandlers; nil takes the opener's.
	NoRenderAfterHandlers *bool
}

// windowBridge carries one more window of an app through the app's native host: its commands go
// as "toWindow", its document as "openWindow", and its events come back through the opener's pump.
type windowBridge struct {
	parent nativeBridge
	id     string
}

func (b windowBridge) start(doc, windowIcon []byte) error {
	if windowIcon != nil {
		handle, err := b.parent.putBytes(windowIcon)
		if err != nil {
			return err
		}
		defer b.parent.releaseBytes(handle)
		doc = append(strconv.AppendUint(append(append([]byte(nil), doc[:len(doc)-1]...), `,"windowIcon":`...), uint64(handle), 10), '}')
	}
	b2 := append([]byte(`{"type":"openWindow","window":`), appendString(nil, b.id)...)
	b2 = append(append(append(b2, `,"document":`...), doc...), '}')
	return b.parent.send(b2)
}

func (b windowBridge) send(command []byte) error {
	out := append([]byte(`{"type":"toWindow","window":`), appendString(nil, b.id)...)
	out = append(append(append(out, `,"command":`...), command...), '}')
	return b.parent.send(out)
}

func (b windowBridge) wait(buf []byte) ([]byte, []byte, error) {
	return buf, nil, errors.New("tarve: a window opened with OpenWindow takes its events from its opener")
}
func (b windowBridge) join() error                       { return nil }
func (b windowBridge) putBytes(p []byte) (uint32, error) { return b.parent.putBytes(p) }
func (b windowBridge) releaseBytes(handle uint32)        { b.parent.releaseBytes(handle) }

// OpenWindow opens another window of the app, rendering view (a Window of its own: title, size,
// position, backdrop…), and returns that window's App: Update, Close, Closed, OnEvent, Inspect…
// act on it alone. It runs on the opener's Run goroutine. The tray, notifications, media session,
// desktop widget and alwaysOnBottom/skipTaskbar stay with the first window; closing the first
// window closes every other one.
func (a *App) OpenWindow(view func() Child, o OpenWindowOptions) (*App, error) {
	root := a
	for root.host != nil {
		root = root.host
	}
	if a.ended || a.closing || root.ended || root.closing {
		return nil, errors.New("tarve: the app has closed")
	}
	id := o.ID
	if id == "" {
		root.windowCount++
		id = "window-" + strconv.Itoa(root.windowCount)
	}
	if root.children[id] != nil {
		return nil, errors.New("tarve: window '" + id + "' is already open")
	}
	options := Options{Debug: a.options.Debug, Renderer: a.options.Renderer, OnError: a.options.OnError, MaxFps: a.options.MaxFps,
		MSAA: a.options.MSAA, TextRendering: a.options.TextRendering, LowPower: a.options.LowPower,
		KeyboardEvents: o.KeyboardEvents, PointerEvents: o.PointerEvents, CloseBehavior: o.CloseBehavior,
		NoRenderAfterHandlers: a.options.NoRenderAfterHandlers}
	if o.NoRenderAfterHandlers != nil {
		options.NoRenderAfterHandlers = *o.NoRenderAfterHandlers
	}
	if o.Debug != nil {
		options.Debug = *o.Debug
	}
	if o.Renderer != "" {
		options.Renderer = o.Renderer
	}
	if o.OnError != nil {
		options.OnError = o.OnError
	}
	if o.Dev != nil {
		options.Dev = o.Dev
	}
	if o.MaxFps != 0 {
		options.MaxFps = o.MaxFps
	}
	if o.MSAA != nil {
		options.MSAA = o.MSAA
	}
	if o.TextRendering != "" {
		options.TextRendering = o.TextRendering
	}
	if o.LowPower != nil {
		options.LowPower = *o.LowPower
	}
	if o.Key != "" {
		options.RememberWindow = o.Key
	} else if o.RememberWindow {
		options.RememberWindow = id
	}
	if root.children == nil {
		root.children = map[string]*App{}
	}
	// Its events come through the opener's Run, on this goroutine, after this returns.
	child, err := startWindow(view, options, windowBridge{parent: root.bridge, id: id}, root, id)
	if err != nil {
		return nil, err
	}
	root.children[id] = child
	return child, nil
}
