package tarve

import (
	"errors"
	"fmt"
	"math"
	"reflect"
	"time"
	"unsafe"
)

// Ref holds a value while what it refers to is mounted (@tarve/core createRef): the *Element of a
// node whose "ref" prop it is, or what a component hands over with Expose. Current is the zero
// value otherwise.
type Ref[T any] struct{ Current T }

func NewRef[T any]() *Ref[T] { return &Ref[T]{} }

// ElementRef is the ref a node's "ref" prop takes; a func(*Element) is the callback form (called
// with the element once the node is mounted, with nil once it is removed).
type ElementRef = Ref[*Element]

type refHolder interface {
	setRef(value any)
	heldRef() any
}

func (r *Ref[T]) setRef(value any) {
	if value == nil {
		var zero T
		r.Current = zero
		return
	}
	r.Current = value.(T)
}

func (r *Ref[T]) heldRef() any { return any(r.Current) }

// refEntry is a node's "ref" prop, in tree order, and the instance the node renders in (what its
// callback panics with goes to the boundary around it).
type refEntry struct {
	id    string
	ref   any
	owner *owner
}

// attachRef gives ref its value: a Ref's Current, or a call of a callback.
func attachRef(ref, value any) {
	switch r := ref.(type) {
	case refHolder:
		r.setRef(value)
	case func(*Element):
		e, _ := value.(*Element)
		r(e)
	default:
		callRef(ref, value)
	}
}

// detachRef takes value back from ref: a callback is called with nil, a Ref still holding it is cleared.
func detachRef(ref, value any) {
	switch r := ref.(type) {
	case refHolder:
		if same(r.heldRef(), value) {
			r.setRef(nil)
		}
	case func(*Element):
		r(nil)
	default:
		callRef(ref, nil)
	}
}

func callRef(ref, value any) {
	fn := reflect.ValueOf(ref)
	if fn.Kind() != reflect.Func || fn.Type().NumIn() != 1 {
		panic(fmt.Errorf("tarve: a ref is a *Ref or a func of one argument, not %T", ref))
	}
	arg := reflect.Zero(fn.Type().In(0))
	if value != nil {
		arg = reflect.ValueOf(value)
	}
	fn.Call([]reflect.Value{arg})
}

// funcValue is the closure a func value points to: Go has no == for funcs, and reflect gives only
// their code, which every closure of one func literal shares.
func funcValue(f any) unsafe.Pointer {
	return (*[2]unsafe.Pointer)(unsafe.Pointer(&f))[1]
}

// Element is a mounted node, what a "ref" prop gets (@tarve/core ElementHandle): the app's
// element calls bound to its id. It stays the same while the node stays.
type Element struct {
	ID  string
	app *App
}

// Focus gives the node keyboard focus (App.Focus).
func (e *Element) Focus(options ...FocusOptions) { e.app.Focus(e.ID, options...) }

// Blur gives keyboard focus up if the node has it.
func (e *Element) Blur() { e.app.Blur(e.ID) }

// ScrollTo sets a scroll area's own offsets (App.ScrollTo).
func (e *Element) ScrollTo(x, y *float64, smooth bool) { e.app.ScrollTo(e.ID, x, y, smooth) }

// ScrollToItem scrolls a VirtualList to an item (App.ScrollToItem).
func (e *Element) ScrollToItem(index int, offset float64, smooth bool) {
	e.app.ScrollToItem(e.ID, index, offset, smooth)
}

// ScrollIntoView scrolls the scroll areas around the node until it shows (DOM scrollIntoView).
func (e *Element) ScrollIntoView(options ...ScrollIntoViewOptions) {
	e.app.ScrollIntoView(e.ID, options...)
}

// Measure returns the node's laid-out box (App.Layout); false when native did not answer.
func (e *Element) Measure() (LayoutBox, bool) {
	boxes, err := e.app.Layout(e.ID)
	if err != nil {
		return LayoutBox{}, false
	}
	box, ok := boxes[e.ID]
	return box, ok
}

// Media drives the node when it is an <audio> (App.Media).
func (e *Element) Media() MediaController { return e.app.Media(e.ID) }

// ScrollIntoViewOptions are DOM scrollIntoView's: Block ("start" by default) and Inline ("nearest"
// by default) are "start", "center", "end" or "nearest".
type ScrollIntoViewOptions struct {
	Block, Inline string
	Smooth        bool
}

// LayoutBox is a node's laid-out box (@tarve/protocol LayoutBox): the content size, the border box
// in the window, and a scroll area's offsets and how far each axis scrolls.
type LayoutBox struct {
	Width, Height, X, Y, BorderWidth, BorderHeight float64
	ScrollX, ScrollY, ScrollMaxX, ScrollMaxY       float64
}

// Layout returns the laid-out boxes of nodes ids, after a queued render (app.layout()).
func (a *App) Layout(ids ...string) (map[string]LayoutBox, error) {
	if a.ended || a.closing {
		return nil, errors.New("tarve: native window is closed")
	}
	if a.queued.Load() {
		a.renderQueued()
	}
	ev, err := a.requestSync(S{"type": "layout", "ids": ids}, time.Second)
	if err != nil {
		return nil, err
	}
	raw, _ := ev["boxes"].(map[string]any)
	boxes := make(map[string]LayoutBox, len(raw))
	for id, v := range raw {
		m, ok := v.(map[string]any)
		if !ok {
			continue
		}
		boxes[id] = LayoutBox{Width: fnum(m["width"]), Height: fnum(m["height"]), X: fnum(m["x"]), Y: fnum(m["y"]),
			BorderWidth: fnum(m["borderWidth"]), BorderHeight: fnum(m["borderHeight"]),
			ScrollX: fnum(m["scrollX"]), ScrollY: fnum(m["scrollY"]), ScrollMaxX: fnum(m["scrollMaxX"]), ScrollMaxY: fnum(m["scrollMaxY"])}
	}
	return boxes, nil
}

// ScrollTo sets a scroll area's offsets; a nil axis stays where it is.
func (a *App) ScrollTo(id string, x, y *float64, smooth bool) {
	c := S{"type": "scrollTo", "id": id}
	if x != nil {
		c["x"] = math.Max(0, *x)
	}
	if y != nil {
		c["y"] = math.Max(0, *y)
	}
	if smooth {
		c["smooth"] = true
	}
	a.sendAfterRender(c)
}

// scrollAreasAround returns the ids of the scroll nodes around node id, innermost first.
func scrollAreasAround(root *NNode, id string) []string {
	var above []*NNode
	var find func(n *NNode) bool
	find = func(n *NNode) bool {
		if n.ID == id {
			return true
		}
		above = append(above, n)
		for _, child := range n.Children {
			if find(child) {
				return true
			}
		}
		above = above[:len(above)-1]
		return false
	}
	if !find(root) {
		return nil
	}
	var areas []string
	for i := len(above) - 1; i >= 0; i-- {
		if above[i].Kind == "scroll" {
			areas = append(areas, above[i].ID)
		}
	}
	return areas
}

// alignDelta is how far a box from start to end must move to sit at align in a viewport from
// viewStart to viewEnd (CSS scrollIntoView).
func alignDelta(start, end, viewStart, viewEnd float64, align string) float64 {
	switch align {
	case "start":
		return start - viewStart
	case "end":
		return end - viewEnd
	case "center":
		return (start+end)/2 - (viewStart+viewEnd)/2
	}
	if start >= viewStart && end <= viewEnd {
		return 0
	}
	if start < viewStart || end-start > viewEnd-viewStart {
		return start - viewStart
	}
	return end - viewEnd
}

// ScrollIntoView scrolls each Scroll around node id, innermost first, until it shows (DOM
// scrollIntoView); it reads the layout synchronously (App.Layout).
func (a *App) ScrollIntoView(id string, options ...ScrollIntoViewOptions) {
	var o ScrollIntoViewOptions
	if len(options) > 0 {
		o = options[0]
	}
	if a.ended || a.closing {
		return
	}
	if a.queued.Load() {
		a.renderQueued()
	}
	if a.committed == nil {
		return
	}
	areas := scrollAreasAround(a.committed.Root, id)
	if len(areas) == 0 {
		return
	}
	boxes, err := a.Layout(append([]string{id}, areas...)...)
	if err != nil {
		a.reportError("bridge", err)
		return
	}
	box, ok := boxes[id]
	if !ok {
		return
	}
	block, inline := o.Block, o.Inline
	if block == "" {
		block = "start"
	}
	if inline == "" {
		inline = "nearest"
	}
	// Layout boxes are where nodes sit unscrolled: on screen, each sits back by its scroll areas' offsets.
	var scrolledX, scrolledY float64
	for _, area := range areas {
		scrolledX += boxes[area].ScrollX
		scrolledY += boxes[area].ScrollY
	}
	x, y := box.X-scrolledX, box.Y-scrolledY
	for _, area := range areas {
		view, ok := boxes[area]
		if !ok {
			continue
		}
		// An area's own offsets move what it holds, not the area.
		scrolledX -= view.ScrollX
		scrolledY -= view.ScrollY
		viewX, viewY := view.X-scrolledX, view.Y-scrolledY
		nextX, nextY := view.ScrollX, view.ScrollY
		if view.ScrollMaxX > 0 {
			nextX = math.Min(math.Max(view.ScrollX+alignDelta(x, x+box.BorderWidth, viewX, viewX+view.BorderWidth, inline), 0), view.ScrollMaxX)
		}
		if view.ScrollMaxY > 0 {
			nextY = math.Min(math.Max(view.ScrollY+alignDelta(y, y+box.BorderHeight, viewY, viewY+view.BorderHeight, block), 0), view.ScrollMaxY)
		}
		if nextX == view.ScrollX && nextY == view.ScrollY {
			continue
		}
		var px, py *float64
		if nextX != view.ScrollX {
			px = &nextX
		}
		if nextY != view.ScrollY {
			py = &nextY
		}
		a.ScrollTo(area, px, py, o.Smooth)
		x -= nextX - view.ScrollX
		y -= nextY - view.ScrollY
	}
}

// commitLifecycle: a render is on screen (refs its nodes' refs). Refs of nodes gone (or given
// another ref: another *Ref or func) are cleared, removed instances clean up, the new refs are set,
// and new instances mount.
func (a *App) commitLifecycle(refs []refEntry) {
	var attach []refEntry
	if len(a.refList) > 0 || len(refs) > 0 {
		var next map[string]any
		if len(refs) > 0 {
			next = make(map[string]any, len(refs))
			for _, entry := range refs {
				next[entry.id] = entry.ref
			}
		}
		for _, entry := range a.refList {
			ref := next[entry.id]
			if ref != nil && same(ref, entry.ref) {
				continue
			}
			element := a.elements[entry.id]
			if ref == nil {
				delete(a.elements, entry.id)
			}
			delete(a.attachedRefs, entry.id)
			a.refCall(entry.owner, func() { detachRef(entry.ref, element) })
		}
		if a.attachedRefs == nil {
			a.attachedRefs, a.elements = map[string]any{}, map[string]*Element{}
		}
		for _, entry := range refs {
			if old, ok := a.attachedRefs[entry.id]; ok && same(old, entry.ref) {
				a.attachedRefs[entry.id] = entry.ref
				continue
			}
			attach = append(attach, entry)
		}
		a.refList = refs
	}
	between := func() {
		for _, entry := range attach {
			element := a.elements[entry.id]
			if element == nil {
				element = &Element{ID: entry.id, app: a}
				a.elements[entry.id] = element
			}
			a.attachedRefs[entry.id] = entry.ref
			a.refCall(entry.owner, func() { attachRef(entry.ref, element) })
		}
	}
	r := a.scope.owners
	if r == nil {
		between()
		return
	}
	a.lifecycleCall(func() { r.commit(a, between) })
}

// endLifecycle: the app closed; every ref is cleared and every instance removed.
func (a *App) endLifecycle() {
	for _, entry := range a.refList {
		element := a.elements[entry.id]
		a.lifecycleCall(func() { detachRef(entry.ref, element) })
	}
	a.refList, a.attachedRefs, a.elements = nil, nil, nil
	a.lifecycleCall(a.scope.disposeOwners)
}

// abandonLifecycle: a render did not reach the screen; the instances it made go.
func (a *App) abandonLifecycle() {
	if r := a.scope.owners; r != nil {
		a.lifecycleCall(r.abandon)
	}
}

func (a *App) lifecycleCall(fn func()) {
	if r, panicked := capture(fn); panicked {
		a.reportError("lifecycle", asError(r))
	}
}

// refCall runs a ref's call: a panic goes to the boundary around o, the instance its node renders
// in, else to Options.OnError.
func (a *App) refCall(o *owner, fn func()) {
	r, panicked := capture(fn)
	if !panicked {
		return
	}
	// The root owner (no parent) reports to the app: the loop stops below it.
	for at := o; at != nil && at.parent != nil; at = at.parent {
		if at.catch != nil && at.catch(r) {
			return
		}
	}
	a.reportError("lifecycle", asError(r))
}
