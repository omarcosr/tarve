package tarve

import (
	"encoding/base64"
	"errors"
	"fmt"
	"time"
)

// Clipboard is the system clipboard, as app.clipboard in TypeScript. Each write replaces what
// the clipboard held; each read reports when it holds none of that kind. Text works on Windows,
// Linux, macOS and Android; HTML, images, files, Sensitive and OnChange on Windows and Linux (X11,
// and Wayland through XWayland), and they return an error (OnChange: Supported false) on macOS
// and Android. The calls block until native answers (an X11 clipboard owner may take seconds):
// from a handler that must stay responsive, call them in a goroutine and Post the result.
type Clipboard struct{ app *App }

// Clipboard returns the system clipboard.
func (a *App) Clipboard() Clipboard { return Clipboard{app: a} }

// ClipboardImage is an image on the clipboard: straight (not premultiplied) RGBA rows.
type ClipboardImage struct {
	Width, Height int
	RGBA          []byte
}

// ClipboardOptions: Sensitive keeps a write (a password, a token) out of clipboard history,
// cloud sync and clipboard managers (Windows: ExcludeClipboardContentFromMonitorProcessing, and
// CanIncludeInClipboardHistory and CanUploadToCloudClipboard set to 0; Linux:
// x-kde-passwordManagerHint). It is an error on macOS and Android.
type ClipboardOptions struct {
	Sensitive bool
}

// ClipboardChange is what OnChange listeners get: a change, or (Supported false) why watching
// could not start or stopped, after which it has stopped.
type ClipboardChange struct {
	Supported bool
	Error     string
}

type clipboardListener struct {
	id     int
	listen func(ClipboardChange)
}

func (c Clipboard) request(action, format string, fields S) (map[string]any, error) {
	ev, err := c.app.Request(merge(fields, S{"type": "clipboard", "action": action, "format": format}), 10*time.Second)
	if err != nil {
		return nil, err
	}
	if ev["type"] != "clipboard" {
		return nil, errors.New("tarve: unexpected native clipboard response")
	}
	message, _ := ev["error"].(string)
	if supported, _ := ev["supported"].(bool); !supported || message != "" {
		if message == "" {
			message = "not supported"
		}
		return nil, fmt.Errorf("tarve: clipboard %s %s: %s", action, format, message)
	}
	return ev, nil
}

func (c Clipboard) write(format string, fields S, options []ClipboardOptions) error {
	if len(options) > 0 && options[0].Sensitive {
		fields["sensitive"] = true
	}
	_, err := c.request("write", format, fields)
	return err
}

// ReadText returns the clipboard's text; ok is false when it holds none.
func (c Clipboard) ReadText() (text string, ok bool, err error) {
	ev, err := c.request("read", "text", nil)
	if err != nil {
		return "", false, err
	}
	text, ok = ev["text"].(string)
	return text, ok, nil
}

// WriteText puts text on the clipboard.
func (c Clipboard) WriteText(text string, options ...ClipboardOptions) error {
	return c.write("text", S{"text": text}, options)
}

// ReadHTML returns the HTML fragment a copy carried (Windows CF_HTML without its header, Linux
// text/html); ok is false when the clipboard holds none.
func (c Clipboard) ReadHTML() (html string, ok bool, err error) {
	ev, err := c.request("read", "html", nil)
	if err != nil {
		return "", false, err
	}
	html, ok = ev["html"].(string)
	return html, ok, nil
}

// WriteHTML puts HTML on the clipboard (Windows CF_HTML, Linux text/html) with text as its
// plain-text alternative; with text "" apps without HTML paste find no text.
func (c Clipboard) WriteHTML(html, text string, options ...ClipboardOptions) error {
	fields := S{"html": html}
	if text != "" {
		fields["text"] = text
	}
	return c.write("html", fields, options)
}

// ReadImage returns the clipboard's image (Windows PNG, else the bitmap; Linux image/png); nil
// when it holds none.
func (c Clipboard) ReadImage() (*ClipboardImage, error) {
	ev, err := c.request("read", "image", nil)
	if err != nil {
		return nil, err
	}
	image, ok := ev["image"].(map[string]any)
	if !ok {
		return nil, nil
	}
	encoded, _ := image["rgba"].(string)
	rgba, err := base64.StdEncoding.DecodeString(encoded)
	if err != nil {
		return nil, fmt.Errorf("tarve: clipboard image: %w", err)
	}
	return &ClipboardImage{Width: int(fnum(image["width"])), Height: int(fnum(image["height"])), RGBA: rgba}, nil
}

// The largest image WriteImage and WriteEncodedImage take, as TypeScript's: pixels a side, and
// bytes of RGBA or of an encoded image.
const (
	maxClipboardImageDimension = 16384
	maxClipboardImageBytes     = 64 << 20
)

// WriteImage puts pixels on the clipboard, offered as PNG (and a bitmap on Windows). It takes
// images of at most 16384 pixels a side and 64 MiB of RGBA.
func (c Clipboard) WriteImage(image ClipboardImage, options ...ClipboardOptions) error {
	if image.Width <= 0 || image.Height <= 0 || image.Width > maxClipboardImageDimension || image.Height > maxClipboardImageDimension {
		return fmt.Errorf("tarve: WriteImage needs a Width and Height of 1 to %d pixels", maxClipboardImageDimension)
	}
	if image.Width*image.Height*4 > maxClipboardImageBytes {
		return fmt.Errorf("tarve: WriteImage takes at most %d bytes of RGBA", maxClipboardImageBytes)
	}
	if len(image.RGBA) != image.Width*image.Height*4 {
		return errors.New("tarve: WriteImage needs Width×Height×4 bytes of RGBA")
	}
	source := S{"kind": "rgba", "key": "clipboard", "width": image.Width, "height": image.Height,
		"data": base64.StdEncoding.EncodeToString(image.RGBA)}
	return c.write("image", S{"image": source}, options)
}

// WriteEncodedImage puts an encoded image (PNG, JPEG, WebP…) of at most 64 MiB on the clipboard
// as WriteImage does.
func (c Clipboard) WriteEncodedImage(data []byte, options ...ClipboardOptions) error {
	if len(data) == 0 {
		return errors.New("tarve: WriteEncodedImage needs image bytes")
	}
	if len(data) > maxClipboardImageBytes {
		return fmt.Errorf("tarve: WriteEncodedImage takes at most %d bytes", maxClipboardImageBytes)
	}
	source := S{"kind": "encoded", "key": "clipboard", "data": base64.StdEncoding.EncodeToString(data)}
	return c.write("image", S{"image": source}, options)
}

// ReadFiles returns the copied files and folders (Windows CF_HDROP, Linux text/uri-list or
// x-special/gnome-copied-files); nil when the clipboard holds none.
func (c Clipboard) ReadFiles() ([]string, error) {
	ev, err := c.request("read", "files", nil)
	if err != nil {
		return nil, err
	}
	if ev["files"] == nil {
		return nil, nil
	}
	return stringItems(ev["files"]), nil
}

// WriteFiles puts files and folders on the clipboard for a file manager to paste (CF_HDROP;
// text/uri-list and x-special/gnome-copied-files). Each must exist.
func (c Clipboard) WriteFiles(paths []string, options ...ClipboardOptions) error {
	if len(paths) == 0 {
		return errors.New("tarve: WriteFiles needs at least one path")
	}
	for _, path := range paths {
		if path == "" {
			return errors.New("tarve: WriteFiles takes no empty path")
		}
	}
	return c.write("files", S{"files": stringList(paths)}, options)
}

// OnChange calls listener on the app's goroutine each time the clipboard's content changes, by
// a copy in any app (this one included), until the returned function is called; a render
// follows. Watching costs nothing while no listener is added. Where it cannot watch, or once
// watching stops (its X11 connection broke), each listener gets ClipboardChange{Supported:
// false, Error: …} once and is removed; OnChange again starts watching anew. Each call adds a
// listener, the same function too. Call it on the app's goroutine.
func (c Clipboard) OnChange(listener func(ClipboardChange)) func() {
	if listener == nil {
		panic("tarve: Clipboard.OnChange needs a listener")
	}
	a := c.app
	a.clipboardNext++
	id := a.clipboardNext
	first := len(a.clipboardListeners) == 0
	a.clipboardListeners = append(a.clipboardListeners, clipboardListener{id: id, listen: listener})
	if first {
		a.sendPublic(S{"type": "clipboardWatch", "watching": true})
	}
	return func() {
		for i, l := range a.clipboardListeners {
			if l.id == id {
				a.clipboardListeners = append(a.clipboardListeners[:i:i], a.clipboardListeners[i+1:]...)
				if len(a.clipboardListeners) == 0 {
					a.sendPublic(S{"type": "clipboardWatch", "watching": false})
				}
				return
			}
		}
	}
}

// clipboardChanged runs the OnChange listeners for a clipboardChange event. One that says watching
// could not start, or stopped, ends the listeners: native watches nothing, and the next OnChange
// asks again.
func (a *App) clipboardChanged(ev map[string]any) {
	change := ClipboardChange{}
	change.Supported, _ = ev["supported"].(bool)
	if !change.Supported {
		change.Error, _ = ev["error"].(string)
		if change.Error == "" {
			change.Error = "watching the clipboard is not supported"
		}
	}
	listeners := a.clipboardListeners
	if !change.Supported {
		a.clipboardListeners = nil
	}
	ran := false
	for _, l := range listeners {
		l := l
		if a.invoke("clipboardChange", "", func() { l.listen(change) }) {
			ran = true
		}
	}
	if ran {
		a.Update()
	}
}
