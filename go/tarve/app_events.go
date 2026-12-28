package tarve

import (
	"errors"
	"fmt"
	"math"
	"os"
	"time"
)

// Element events, the incremental diff, system media, notifications and startup tracing (tray
// icons and menus are in menus.go).

// pointerEventProps names the handler prop of each element pointer event.
var pointerEventProps = map[string]string{"pointerDown": "onPointerDown", "pointerUp": "onPointerUp", "pointerCancel": "onPointerCancel", "doubleClick": "onDoubleClick"}

func (a *App) elementEvent(kind, id string, ev map[string]any) {
	handlers := a.committed.Handlers[id]
	if handlers != nil {
		a.scope.invalidate(id)
	}
	optimistic := false
	if kind == "change" {
		if n := a.observed.Nodes[id]; n != nil && (n.Kind == "input" || n.Kind == "textarea") {
			a.editShadow(id, S{"value": ev["value"]})
			if edits, ok := num(ev["edits"]); ok {
				a.observed.answerEdit(id, edits)
			}
			optimistic = true
		}
	}
	if kind == "valueChange" {
		if n := a.observed.Nodes[id]; n != nil && n.F["control"] != nil {
			c, _ := asMap(n.F["control"])
			a.editShadow(id, S{"control": merge(c, S{"value": ev["value"]})})
			optimistic = true
		}
	}
	handled, succeeded := false, true
	run := func(name string, fn func()) {
		handled = true
		if !a.invoke(name, id, fn) {
			succeeded = false
		}
	}
	h := func(name string) any { return handlers[name] }
	str := func(k string) string { s, _ := ev[k].(string); return s }
	switch kind {
	case "click":
		switch f := h("onClick").(type) {
		case func():
			run(kind, f)
		case func(PointerEvent):
			run(kind, func() { f(pointerEvent(ev)) })
		case func(*int):
			// A scene entity's: a hit <instances> names its copy.
			var index *int
			if i, ok := num(ev["index"]); ok {
				n := int(i)
				index = &n
			}
			run(kind, func() { f(index) })
		}
	case "pointerDown", "pointerUp", "pointerCancel", "doubleClick":
		if f, ok := h(pointerEventProps[kind]).(func(PointerEvent)); ok {
			run(kind, func() { f(pointerEvent(ev)) })
		}
	case "wheel":
		wheel := WheelEvent{PointerEvent: pointerEvent(ev), DeltaX: fnum(ev["deltaX"]), DeltaY: fnum(ev["deltaY"])}
		if f, ok := h("onWheel").(func(*WheelEvent)); ok {
			run(kind, func() { f(&wheel) })
		}
		// Native holds the turn until each of its wheel events is answered.
		a.sendInternal(S{"type": "wheelResult", "seq": ev["seq"], "consumed": wheel.prevented})
	case "context":
		context := ContextMenuEvent{X: fnum(ev["x"]), Y: fnum(ev["y"])}
		switch f := h("onContextMenu").(type) {
		case func(*ContextMenuEvent):
			run(kind, func() { f(&context) })
		case func(Point):
			run(kind, func() { f(Point{context.X, context.Y}) })
		}
		// A seq holds the built-in edit menu until the handler had its say.
		if seq, ok := ev["seq"]; ok {
			a.sendInternal(S{"type": "contextResult", "seq": seq, "prevented": context.prevented})
		}
	case "outside":
		if f, ok := h("onOutsideClick").(func()); ok {
			run(kind, f)
		}
	case "markdownLink":
		if f, ok := h("onMarkdownLink").(func(string)); ok {
			run(kind, func() { f(str("href")) })
		}
	case "diffToggleFile":
		if f, ok := h("onToggleFile").(func(string)); ok {
			run(kind, func() { f(str("path")) })
		}
	case "diffShowMore":
		if f, ok := h("onShowMore").(func(int, string)); ok {
			run(kind, func() { f(int(fnum(ev["hidden"])), str("path")) })
		}
	case "submit":
		if f, ok := h("onSubmit").(func(string)); ok {
			run(kind, func() { f(str("value")) })
		} else if f, ok := h("onSubmit").(func()); ok {
			run(kind, f)
		}
	case "change":
		if f, ok := h("onChange").(func(string)); ok {
			run(kind, func() { f(str("value")) })
		}
	case "valueChange":
		if f, ok := h("onValueChange").(func(float64)); ok {
			run(kind, func() { f(fnum(ev["value"])) })
		}
	case "scroll":
		source := str("source")
		if source == "" {
			source = "user"
		}
		info := ScrollInfo{Source: source}
		switch f := h("onScroll").(type) {
		case func(float64, float64, ScrollInfo):
			run(kind, func() { f(fnum(ev["offset"]), fnum(ev["max"]), info) })
		case func(float64):
			run(kind, func() { f(fnum(ev["offset"])) })
		}
	case "virtualListLayout":
		if f, ok := h("onVirtualListLayout").(func([]VirtualListMeasurement)); ok {
			var items []VirtualListMeasurement
			list, _ := ev["items"].([]any)
			for _, it := range list {
				m, _ := it.(map[string]any)
				k, _ := m["key"].(string)
				items = append(items, VirtualListMeasurement{Key: k, Height: fnum(m["height"])})
			}
			run(kind, func() { f(items) })
		}
	case "size":
		switch f := h("onSize").(type) {
		case func(Size):
			run(kind, func() { f(Size{fnum(ev["width"]), fnum(ev["height"])}) })
		case func(SizeEvent):
			// The border box is the content box when native names none.
			border := Size{fnum(ev["width"]), fnum(ev["height"])}
			if w, ok := num(ev["borderWidth"]); ok {
				border.Width = w
			}
			if h, ok := num(ev["borderHeight"]); ok {
				border.Height = h
			}
			run(kind, func() { f(SizeEvent{Width: fnum(ev["width"]), Height: fnum(ev["height"]), BorderBox: border}) })
		}
	case "motionComplete":
		property := str("property")
		switch f := h("onTransitionEnd").(type) {
		case func(TransitionEndEvent):
			run(kind, func() { f(TransitionEndEvent{Property: property}) })
		case func(string):
			run(kind, func() { f(property) })
		}
	case "motionSettled":
		if f, ok := h("onMotionSettled").(func(int)); ok {
			run(kind, func() { f(int(fnum(ev["key"]))) })
		}
	case "pointerMove":
		if f, ok := h("onPointerMove").(func(Point)); ok {
			run(kind, func() { f(Point{fnum(ev["x"]), fnum(ev["y"])}) })
		}
	case "pointerLeave":
		if f, ok := h("onPointerLeave").(func()); ok {
			run(kind, f)
		}
	case "virtualListScrollToItem":
		if f, ok := h("onVirtualListScrollToItem").(func(int, float64, bool)); ok {
			index := fnum(ev["index"])
			if index == math.Trunc(index) {
				run(kind, func() { f(int(index), fnum(ev["offset"]), ev["smooth"] == true) })
			}
		}
	case "virtualListFocus":
		if f, ok := h("onVirtualListFocus").(func(*string)); ok {
			var key *string
			if s, ok := ev["key"].(string); ok {
				key = &s
			}
			run(kind, func() { f(key) })
		}
	case "hover":
		switch f := h("onHover").(type) {
		case func(bool):
			run(kind, func() { f(ev["entered"] == true) })
		case func(bool, *int):
			var index *int
			if i, ok := num(ev["index"]); ok {
				n := int(i)
				index = &n
			}
			run(kind, func() { f(ev["entered"] == true, index) })
		}
	case "longPress":
		if f, ok := h("onLongPress").(func()); ok {
			run(kind, f)
		}
	case "pinch":
		if f, ok := h("onPinch").(func(PinchEvent)); ok {
			e := PinchEvent{Phase: str("phase"), Scale: fnum(ev["scale"]), X: fnum(ev["x"]), Y: fnum(ev["y"])}
			run(kind, func() { f(e) })
		}
	case "surface":
		if f, ok := h("onSurface").(func(SurfaceEvent)); ok {
			e := surfaceEvent(ev)
			run(kind, func() { f(e) })
		}
	case "scene":
		if ev["event"] == "loaded" {
			if f, ok := h("onSceneLoad").(func(ModelLoadEvent)); ok {
				e := ModelLoadEvent{Clips: stringItems(ev["clips"]), Vertices: int(fnum(ev["vertices"])), Triangles: int(fnum(ev["triangles"]))}
				run("sceneLoad", func() { f(e) })
			}
		} else if f, ok := h("onSceneError").(func(ModelErrorEvent)); ok {
			e := ModelErrorEvent{Message: str("message")}
			run("sceneError", func() { f(e) })
		}
	case "key":
		if f, ok := h("onKeyDown").(func(string)); ok {
			run(kind, func() { f(str("key")) })
		}
	case "paste":
		if text, ok := ev["text"].(string); ok {
			if f, ok := h("onPasteText").(func(string)); ok {
				run(kind, func() { f(text) })
			}
		}
	case "selectionChange":
		if f, ok := h("onSelectionChange").(func(TextSelection)); ok {
			selection := TextSelection{Start: int(fnum(ev["start"])), End: int(fnum(ev["end"])), Direction: str("direction")}
			run(kind, func() { f(selection) })
		}
	case "textInput", "composition", "textCommand", "textKey":
		textClientEvent(kind, ev, h, run)
	case "blur":
		if f, ok := h("onBlur").(func()); ok {
			run(kind, f)
		}
	case "focus":
		if f, ok := h("onFocus").(func()); ok {
			run(kind, f)
		}
	case "focusEnter", "focusLeave":
		name := "onFocusEnter"
		if kind == "focusLeave" {
			name = "onFocusLeave"
		}
		if f, ok := h(name).(func(FocusWithinEvent)); ok {
			e := FocusWithinEvent{Target: str("target")}
			if s, ok := ev["relatedTarget"].(string); ok {
				e.RelatedTarget = &s
			}
			run(kind, func() { f(e) })
		}
	case "fileDragEnter", "fileDragLeave", "fileDrop", "dataDragEnter", "dataDragOver", "dataDragLeave", "dataDrop":
		dragEvent(kind, ev, h, run)
	case "dragStart", "dragMove", "drop", "dragCancel":
		a.elementDragEvent(kind, id, ev, handlers, func(name, target string, fn func()) {
			if target != id {
				a.scope.invalidate(target)
			}
			handled = true
			if !a.invoke(name, target, fn) {
				succeeded = false
			}
		})
	case "typeAhead":
		if f, ok := h("onTypeAhead").(func(TypeAheadEvent)); ok {
			e := TypeAheadEvent{Query: str("query"), Target: str("target")}
			run(kind, func() { f(e) })
		}
	case "accessibleAction":
		if f, ok := h("onAccessibleAction").(func(AccessibleActionEvent)); ok {
			e := AccessibleActionEvent{Node: str("node"), Action: str("action"), Value: ev["value"]}
			run(kind, func() { f(e) })
		}
	case "imageError":
		if f, ok := h("onError").(func(src, message string)); ok {
			run(kind, func() { f(str("src"), str("message")) })
		} else {
			// No handler: the failure is the app's, as before nodes heard it.
			a.reportError("native", fmt.Errorf("Image '%s': %s", str("src"), str("message")))
		}
	case "imageLoad":
		if f, ok := h("onLoad").(func(ImageLoadEvent)); ok {
			e := ImageLoadEvent{Src: str("src"), Width: int(fnum(ev["width"])), Height: int(fnum(ev["height"]))}
			run(kind, func() { f(e) })
		}
	}
	switch {
	case !succeeded && kind == "motionComplete":
		// A notification, not a native edit to undo: what the handler changed before it panicked
		// still renders.
		a.Update()
	case !succeeded:
		a.restoreCommitted()
	// A producer's frame is its clock, as a frame callback is: it renders nothing by itself. An
	// edit renders under NoRenderAfterHandlers too: a controlled field shows what its handler kept.
	case handled && !(kind == "surface" && ev["event"] == "frame") && a.handlerRenders() || optimistic:
		a.Update()
	}
}

// SystemMediaSession is what the system media controls show; nil hides them.
type SystemMediaSession struct {
	Title, Artist, Album, Artwork string
	Playing                       bool
	Duration                      float64
	Position                      float64
	CanSeek, CanNext, CanPrevious bool
	OnAction                      func(action string, time *float64)
}

func (a *App) SystemMedia(session *SystemMediaSession) {
	if session == nil {
		a.mediaAction = nil
		a.sendPublic(S{"type": "systemMedia", "session": nil})
		return
	}
	a.mediaAction = session.OnAction
	s := S{"title": session.Title, "artist": session.Artist, "album": session.Album, "playing": session.Playing,
		"position": session.Position, "canSeek": session.CanSeek, "canNext": session.CanNext, "canPrevious": session.CanPrevious}
	if session.Artwork != "" {
		s["artwork"] = session.Artwork
	}
	if session.Duration != 0 {
		s["duration"] = session.Duration
	}
	a.sendPublic(S{"type": "systemMedia", "session": s})
}

// CheckPermissions reports each runtime permission ("CAMERA" or "android.permission.CAMERA") as
// "granted", "prompt" (never answered on Android) or "denied". Desktops have no per-app permission prompt: every name is granted.
func (a *App) CheckPermissions(names ...string) (map[string]string, error) {
	return a.permissions("check", names)
}

// RequestPermissions shows Android's prompt for the permissions not granted yet (each must be in
// the manifest: package.json tarve.android.permissions or tarve build --permission) and returns
// every state. It blocks until the user answers: call it from a goroutine, then Post the result.
func (a *App) RequestPermissions(names ...string) (map[string]string, error) {
	return a.permissions("request", names)
}

func (a *App) permissions(action string, names []string) (map[string]string, error) {
	results := map[string]string{}
	if len(names) == 0 {
		return results, nil
	}
	list := make([]any, len(names))
	for i, name := range names {
		list[i] = name
	}
	var timeout time.Duration
	if action == "check" {
		timeout = 10 * time.Second
	}
	ev, err := a.Request(S{"type": "permissions", "action": action, "permissions": list}, timeout)
	if err != nil {
		return nil, err
	}
	if msg, _ := ev["error"].(string); msg != "" {
		return nil, errors.New(msg)
	}
	states, _ := ev["results"].(map[string]any)
	for name, state := range states {
		if s, ok := state.(string); ok {
			results[name] = s
		}
	}
	return results, nil
}

// fastDiff diffs only what can differ: the nodes compiled anew and the ones native edited.
// Every other node of next is the committed one, which observed holds too.
func (a *App) fastDiff(previous, next *CompiledTree) ([]mutation, bool) {
	if previous.Root.ID != next.Root.ID {
		return nil, false
	}
	var creates, patches, children, removes []mutation
	ids := func(n *NNode) []string {
		out := make([]string, len(n.Children))
		for i, c := range n.Children {
			out[i] = c.ID
		}
		return out
	}
	created := 0
	visit := func(n *NNode) {
		id := n.ID
		old := previous.Nodes[id]
		if old == nil {
			created++
			creates = append(creates, mutation{kind: "create", node: n})
			if len(n.Children) > 0 {
				children = append(children, mutation{kind: "children", id: id, children: ids(n)})
			}
			return
		}
		if old == n || a.carried[old] == n {
			return
		}
		if propertiesChanged(old, n) {
			patches = append(patches, mutation{kind: "patch", node: n})
		}
		if !sameChildren(old, n) {
			children = append(children, mutation{kind: "children", id: id, children: ids(n)})
		}
	}
	for _, n := range next.fresh {
		if next.Nodes[n.ID] != n {
			continue
		}
		if old := previous.Nodes[n.ID]; old != nil && old.Kind != n.Kind {
			return nil, false
		}
		visit(n)
	}
	for id := range a.edited {
		if n := next.Nodes[id]; n != nil && !isFresh(next, n) {
			visit(n)
		}
	}
	if len(next.Nodes)-created != len(previous.Nodes) {
		for id := range previous.Nodes {
			if next.Nodes[id] == nil {
				if _, ok := next.Nodes[id]; !ok {
					removes = append(removes, mutation{kind: "remove", id: id})
				}
			}
		}
	}
	out := append(creates, patches...)
	out = append(out, children...)
	return append(out, removes...), true
}

func isFresh(t *CompiledTree, n *NNode) bool {
	if t.freshSet == nil {
		t.freshSet = make(map[*NNode]bool, len(t.fresh))
		for _, f := range t.fresh {
			t.freshSet[f] = true
		}
	}
	return t.freshSet[n]
}

var traceStart = time.Now()

var tracing = os.Getenv("TARVE_TRACE") == "1"

func trace(label string) {
	if tracing {
		fmt.Fprintf(os.Stderr, "[tarve] %-9s %7.2f ms\n", label, float64(time.Since(traceStart).Microseconds())/1000)
	}
}
