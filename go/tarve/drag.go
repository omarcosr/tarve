package tarve

import (
	"encoding/base64"
	"errors"
	"fmt"
	"strconv"
)

// Drag and drop, as in the TypeScript API: a draggable node's drags inside the window
// (draggable, onDragStart, onDragMove, onDragEnd; a drop target's onDragEnter, onDragLeave and
// onDrop), with other apps data drop targets (dataDropTarget, dropEffect, onDataDragEnter,
// onDataDragOver, onDataDragLeave, onDataDrop), the file drop events (onFileDragEnter,
// onFileDragLeave, onFileDrop) and dragging out (App.StartDrag).

// DragPosition is where a drag is (window px): onDragStart's.
type DragPosition struct{ X, Y float64 }

// DragMoveEvent is the pointer while dragging (onDragMove) and the drop target under it, nil for none.
type DragMoveEvent struct {
	X, Y float64
	Over *string
}

// DragEndEvent ends each drag once (onDragEnd): Target is the accepting drop target, nil for none;
// Cancelled when Escape or the window losing focus ended it.
type DragEndEvent struct {
	X, Y      float64
	Target    *string
	Cancelled bool
}

// DropEvent is a drag dropped on a drop target (onDrop): Source is the dragged node's id.
type DropEvent struct {
	X, Y   float64
	Source string
}

// elementDrag is a drag in flight: the pointer's last position, the drop target under it and the
// source's handlers at its start, so a render that removes or re-keys the source mid-drag still
// gets its onDragMove and onDragEnd.
type elementDrag struct {
	x, y     float64
	over     string
	handlers Handlers
}

func optionalID(id string) *string {
	if id == "" {
		return nil
	}
	return &id
}

// elementDragEvent runs the handlers of a pointer drag's dragStart, dragMove, drop or dragCancel
// on its source (and the drop targets it enters, leaves and drops on).
func (a *App) elementDragEvent(kind, source string, ev map[string]any, handlers Handlers, run func(string, string, func())) {
	if a.drags == nil {
		a.drags = map[string]*elementDrag{}
	}
	target := func(id, name string) any { return a.committed.Handlers[id][name] }
	if kind == "dragStart" {
		a.drags[source] = &elementDrag{x: fnum(ev["x"]), y: fnum(ev["y"]), handlers: handlers}
		if f, ok := handlers["onDragStart"].(func(DragPosition)); ok {
			run(kind, source, func() { f(DragPosition{fnum(ev["x"]), fnum(ev["y"])}) })
		}
		return
	}
	state := a.drags[source]
	if state == nil {
		state = &elementDrag{}
	}
	if handlers != nil {
		state.handlers = handlers
	}
	if kind == "dragMove" {
		over, _ := ev["over"].(string)
		was := state.over
		state.x, state.y, state.over = fnum(ev["x"]), fnum(ev["y"]), over
		a.drags[source] = state
		if was != over {
			if f, ok := target(was, "onDragLeave").(func(string)); ok && was != "" {
				run("dragLeave", was, func() { f(source) })
			}
			if f, ok := target(over, "onDragEnter").(func(string)); ok && over != "" {
				run("dragEnter", over, func() { f(source) })
			}
		}
		if f, ok := state.handlers["onDragMove"].(func(DragMoveEvent)); ok {
			e := DragMoveEvent{X: state.x, Y: state.y, Over: optionalID(over)}
			run(kind, source, func() { f(e) })
		}
		return
	}
	delete(a.drags, source)
	dropped, x, y := "", state.x, state.y
	if kind == "drop" {
		dropped, _ = ev["target"].(string)
		x, y = fnum(ev["x"]), fnum(ev["y"])
	}
	if state.over != "" && state.over != dropped {
		if f, ok := target(state.over, "onDragLeave").(func(string)); ok {
			run("dragLeave", state.over, func() { f(source) })
		}
	}
	if f, ok := target(dropped, "onDrop").(func(DropEvent)); ok && dropped != "" {
		run("drop", dropped, func() { f(DropEvent{X: x, Y: y, Source: source}) })
	}
	if f, ok := state.handlers["onDragEnd"].(func(DragEndEvent)); ok {
		e := DragEndEvent{X: x, Y: y, Target: optionalID(dropped), Cancelled: kind == "dragCancel"}
		run("dragEnd", source, func() { f(e) })
	}
}

// FileDropEvent is files dropped on a node from the system (onFileDrop): the paths and where (window px).
type FileDropEvent struct {
	Paths []string
	X, Y  float64
}

// DataDragEnterEvent is a drag from another app entering a data drop target (onDataDragEnter):
// where (window px), what it carries ("text", "urls", "files", "image") and the effects its
// source allows ("copy", "move", "link").
type DataDragEnterEvent struct {
	X, Y           float64
	Types, Effects []string
}

// DroppedImage is an image dropped from another app: straight RGBA rows.
type DroppedImage struct {
	Width, Height int
	RGBA          []byte
}

// DataDropEvent is what another app dropped on a data drop target (onDataDrop), where (window
// px) and the effect it took. Text is nil when the drop carried none; Image likewise.
type DataDropEvent struct {
	X, Y        float64
	Effect      string
	Text        *string
	URLs, Paths []string
	Image       *DroppedImage
}

// DragData is what App.StartDrag drags out (and Debug's simulated drags in carry): text, URLs,
// file paths and an image's encoded bytes (PNG, JPEG, WebP).
type DragData struct {
	Text  *string
	URLs  []string
	Paths []string
	Image []byte
}

// DragOutOptions: DragImage is the picture under the pointer (encoded bytes; the element as it
// shows when nil); Effects what the target may do ("copy", "move", "link"; all when empty).
type DragOutOptions struct {
	DragImage []byte
	Effects   []string
}

// DragOutResult is how a drag out ended: the effect the target took ("none": dropped nowhere,
// refused, cancelled, or the press had ended); Supported is false where the platform has no
// drag out (Linux).
type DragOutResult struct {
	Effect    string
	Supported bool
}

var dragImageCount int

func encodedImage(bytes []byte) S {
	dragImageCount++
	return S{"kind": "encoded", "key": "drag:" + strconv.Itoa(dragImageCount), "data": base64.StdEncoding.EncodeToString(bytes)}
}

func (d DragData) wire() S {
	s := S{}
	if d.Text != nil {
		s["text"] = *d.Text
	}
	if len(d.URLs) > 0 {
		s["urls"] = stringList(d.URLs)
	}
	if len(d.Paths) > 0 {
		s["paths"] = stringList(d.Paths)
	}
	if len(d.Image) > 0 {
		s["image"] = encodedImage(d.Image)
	}
	return s
}

func stringList(items []string) []any {
	out := make([]any, len(items))
	for i, item := range items {
		out[i] = item
	}
	return out
}

func checkEffects(effects []string) error {
	for _, effect := range effects {
		if effect != "copy" && effect != "move" && effect != "link" {
			return fmt.Errorf("tarve: drag effect %q is not copy, move or link", effect)
		}
	}
	return nil
}

// StartDrag drags data out of element id to other apps (Explorer, Finder, a browser) as a system
// drag, while the primary button that pressed is held, and returns once the drag ends with the
// effect the target took: on "move", remove what was moved. Windows and macOS. It blocks until
// the user drops: call it from a goroutine started in onPointerDown or onDragStart, then Post
// the result.
func (a *App) StartDrag(id string, data DragData, options DragOutOptions) (DragOutResult, error) {
	if id == "" {
		return DragOutResult{}, errors.New("tarve: StartDrag needs an element id")
	}
	wire := data.wire()
	if len(wire) == 0 {
		return DragOutResult{}, errors.New("tarve: StartDrag needs text, URLs, paths or an image")
	}
	if err := checkEffects(options.Effects); err != nil {
		return DragOutResult{}, err
	}
	command := S{"type": "startDrag", "id": id, "data": wire}
	if len(options.DragImage) > 0 {
		command["dragImage"] = encodedImage(options.DragImage)
	}
	if len(options.Effects) > 0 {
		command["effects"] = stringList(options.Effects)
	}
	ev, err := a.Request(command, 0)
	if err != nil {
		return DragOutResult{}, err
	}
	effect, _ := ev["effect"].(string)
	supported, _ := ev["supported"].(bool)
	result := DragOutResult{Effect: effect, Supported: supported}
	if message, _ := ev["error"].(string); message != "" {
		return result, errors.New(message)
	}
	return result, nil
}

// SystemDragInput is the Debug command for a drag from another app over the window, as the
// system would report it: action "dragOver" carrying data at x, y (window px), "drop" there,
// or "dragLeave"; effects are what its source allows (all when empty).
func SystemDragInput(action string, x, y float64, data DragData, effects []string) S {
	command := S{"type": "input", "action": action, "x": x, "y": y, "data": data.wire()}
	if len(effects) > 0 {
		command["effects"] = stringList(effects)
	}
	return command
}

func stringItems(v any) []string {
	list, _ := v.([]any)
	out := make([]string, 0, len(list))
	for _, item := range list {
		if s, ok := item.(string); ok {
			out = append(out, s)
		}
	}
	return out
}

func dataDropEvent(ev map[string]any) DataDropEvent {
	e := DataDropEvent{X: fnum(ev["x"]), Y: fnum(ev["y"])}
	e.Effect, _ = ev["effect"].(string)
	if text, ok := ev["text"].(string); ok {
		e.Text = &text
	}
	if ev["urls"] != nil {
		e.URLs = stringItems(ev["urls"])
	}
	if ev["paths"] != nil {
		e.Paths = stringItems(ev["paths"])
	}
	if image, ok := ev["image"].(map[string]any); ok {
		encoded, _ := image["rgba"].(string)
		if rgba, err := base64.StdEncoding.DecodeString(encoded); err == nil {
			e.Image = &DroppedImage{Width: int(fnum(image["width"])), Height: int(fnum(image["height"])), RGBA: rgba}
		}
	}
	return e
}

// dragEvent runs the drop handler of a file or data drag event.
func dragEvent(kind string, ev map[string]any, h func(string) any, run func(string, func())) {
	switch kind {
	case "fileDragEnter":
		if f, ok := h("onFileDragEnter").(func([]string)); ok {
			run(kind, func() { f(stringItems(ev["paths"])) })
		}
	case "fileDragLeave":
		if f, ok := h("onFileDragLeave").(func()); ok {
			run(kind, f)
		}
	case "fileDrop":
		if f, ok := h("onFileDrop").(func(FileDropEvent)); ok {
			run(kind, func() { f(FileDropEvent{Paths: stringItems(ev["paths"]), X: fnum(ev["x"]), Y: fnum(ev["y"])}) })
		}
	case "dataDragEnter":
		if f, ok := h("onDataDragEnter").(func(DataDragEnterEvent)); ok {
			e := DataDragEnterEvent{X: fnum(ev["x"]), Y: fnum(ev["y"]), Types: stringItems(ev["types"]), Effects: stringItems(ev["effects"])}
			run(kind, func() { f(e) })
		}
	case "dataDragOver":
		if f, ok := h("onDataDragOver").(func(Point)); ok {
			run(kind, func() { f(Point{fnum(ev["x"]), fnum(ev["y"])}) })
		}
	case "dataDragLeave":
		if f, ok := h("onDataDragLeave").(func()); ok {
			run(kind, f)
		}
	case "dataDrop":
		if f, ok := h("onDataDrop").(func(DataDropEvent)); ok {
			e := dataDropEvent(ev)
			run(kind, func() { f(e) })
		}
	}
}
