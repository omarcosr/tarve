package tarve

import (
	"encoding/json"
	"math"
)

// SizeEvent is onSize's func(SizeEvent) form: the content box (Width, Height, without padding and
// border) and BorderBox, the whole box with them.
type SizeEvent struct {
	Width, Height float64
	BorderBox     Size
}

// TransitionEndEvent is onTransitionEnd's: the property ("opacity", "transform", "layout"…) whose
// transition finished.
type TransitionEndEvent struct{ Property string }

// Portal is a View drawn over the window (portal: true), out of its parent's clip and stacking.
func Portal(p Props, kids ...Child) *VNode {
	p = props(p, kids)
	p["portal"] = true
	return container("view", p, nil)
}

// ScrollArea is Scroll.
func ScrollArea(p Props, kids ...Child) *VNode { return Scroll(p, kids...) }

// List is a regular, non-virtual list: every item stays mounted and can have any height. Props:
// items (a slice) with renderItem(func(item any, index int) Child) and keyForItem(func(item any,
// index int) any), or children; gap (0); and Scroll's props.
func List(p Props, kids ...Child) *VNode {
	p = props(p, kids)
	renderItem, _ := p["renderItem"].(func(item any, index int) Child)
	keyForItem, _ := p["keyForItem"].(func(item any, index int) any)
	gap := p["gap"]
	if gap == nil {
		gap = 0
	}
	content := p["children"]
	if items := p["items"]; items != nil {
		if renderItem == nil {
			panic("tarve: List with items requires renderItem")
		}
		list := reflectSlice(items)
		rows := make([]Child, len(list))
		for i, item := range list {
			var key any = i
			if keyForItem != nil {
				key = keyForItem(item, i)
			}
			rows[i] = Column(Props{"key": key, "style": S{"width": "100%", "shrink": 0}, "children": renderItem(item, i)})
		}
		content = rows
	}
	without(p, "items", "renderItem", "keyForItem", "gap", "children")
	p["children"] = Column(Props{"gap": gap, "style": S{"width": "100%"}, "children": content})
	return Scroll(p)
}

// overflowSizes are an Overflow's measured sizes, kept across renders.
type overflowSizes struct {
	container, inset, more *float64
	items                  map[any]float64
}

// OverflowVisibleCount is how many leading items fit in available next to each other (gap apart),
// keeping room for the overflow control (more) when some do not. Unknown sizes (NaN) count as
// fitting: they are shown so the next layout measures them. A NaN available fits them all.
func OverflowVisibleCount(sizes []float64, available, gap, more float64) int {
	if math.IsNaN(available) {
		return len(sizes)
	}
	known := func(v float64) float64 {
		if math.IsNaN(v) {
			return 0
		}
		return v
	}
	total := 0.0
	for i, size := range sizes {
		total += known(size)
		if i > 0 {
			total += gap
		}
	}
	if total <= available+0.5 {
		return len(sizes)
	}
	used, count := more, 0
	for _, size := range sizes {
		used += known(size) + gap
		if used > available+0.5 {
			break
		}
		count++
	}
	return count
}

// Overflow is a row (or column) that shows the leading items that fit and hands the rest to
// renderOverflow(hidden), like a toolbar's "more" menu, from the sizes native reports (onSize).
// Props: id (required: it remembers the sizes), items (a slice), renderItem(func(item any, index
// int) Child), renderOverflow(func(hidden []any) Child), itemKey(func(item any, index int) any),
// gap (0), direction ("row", "column"), max (space on the main axis: the box grows with its items
// up to it), onSize, style.
func Overflow(p Props) *VNode { return jsx(overflowType, p) }

// Overflow renders where the compiler reaches it, from the sizes its scope keeps; it calls the
// app's renderItem and renderOverflow as it renders.
var overflowType = &controlType{render: overflow, serial: always}

func overflow(p Props, at place) Child {
	p = copyProps(p)
	id := str(p, "id")
	items := reflectSlice(p["items"])
	renderItem, _ := p["renderItem"].(func(item any, index int) Child)
	renderOverflow, _ := p["renderOverflow"].(func(hidden []any) Child)
	itemKey, _ := p["itemKey"].(func(item any, index int) any)
	gap := numOr(p, "gap", 0)
	direction := orString(p["direction"], "row")
	if direction != "row" && direction != "column" {
		panic("tarve: Unsupported Overflow direction: " + direction)
	}
	maxValue, hasMax := num(p["max"])
	if hasMax && !(maxValue >= 0) {
		panic("tarve: Overflow max must be a non-negative number: " + formatNumber(maxValue))
	}
	onSize := p["onSize"]
	style := styleOf(p)
	without(p, "items", "renderItem", "renderOverflow", "itemKey", "gap", "direction", "max", "onSize", "style")
	all := scopedState(at.scope, "tarve.overflow.sizes", func() map[string]*overflowSizes { return map[string]*overflowSizes{} })
	store := all[id]
	if store == nil {
		store = &overflowSizes{items: map[any]float64{}}
		all[id] = store
	}
	row := direction == "row"
	scope := at.scope
	// measured: a measure the fit is decided from changed, so what fits is decided again.
	measured := func(was *float64, now float64) {
		if was == nil || *was != now {
			scope.requestRender()
		}
	}
	main := func(size SizeEvent, border bool) float64 {
		box := Size{size.Width, size.Height}
		if border {
			box = size.BorderBox
		}
		if row {
			return box.Width
		}
		return box.Height
	}
	keys := make([]any, len(items))
	for i, item := range items {
		keys[i] = i
		if itemKey != nil {
			keys[i] = itemKey(item, i)
		}
	}
	if len(store.items) > len(keys) {
		live := map[any]bool{}
		for _, k := range keys {
			live[k] = true
		}
		for k := range store.items {
			if !live[k] {
				delete(store.items, k)
			}
		}
	}
	available := math.NaN()
	if hasMax {
		inset := 0.0
		if store.inset != nil {
			inset = *store.inset
		}
		available = math.Max(0, maxValue-inset)
	} else if store.container != nil {
		available = *store.container
	}
	sizes := make([]float64, len(keys))
	for i, k := range keys {
		if v, ok := store.items[k]; ok {
			sizes[i] = v
		} else {
			sizes[i] = math.NaN()
		}
	}
	more := 0.0
	if renderOverflow != nil && store.more != nil {
		more = *store.more
	}
	visible := OverflowVisibleCount(sizes, available, gap, more)
	children := make([]Child, 0, len(items)+1)
	for i, item := range items {
		key, shown := keys[i], i < visible
		s := S{"shrink": 0}
		if !shown {
			s["display"] = "none"
		}
		children = append(children, jsx("view", Props{"key": key, "style": s, "children": renderItem(item, i),
			"onSize": func(size SizeEvent) {
				if shown {
					v := main(size, true)
					if was, ok := store.items[key]; ok {
						measured(&was, v)
					} else {
						measured(nil, v)
					}
					store.items[key] = v
				}
			}}))
	}
	if renderOverflow != nil && visible < len(items) {
		children = append(children, jsx("view", Props{"key": "\x00overflow", "style": S{"shrink": 0}, "children": renderOverflow(items[visible:]),
			"onSize": func(size SizeEvent) {
				v := main(size, true)
				measured(store.more, v)
				store.more = &v
			}}))
	}
	align := "stretch"
	if row {
		align = "center"
	}
	base := S{"direction": direction, "align": align, "overflow": "hidden", "minWidth": 0, "minHeight": 0, "shrink": 1}
	if hasMax {
		if row {
			base["maxWidth"] = maxValue
		} else {
			base["maxHeight"] = maxValue
		}
	}
	p["id"], p["gap"] = id, gap
	p["onSize"] = func(size SizeEvent) {
		c, b := main(size, false), main(size, true)
		inset := b - c
		measured(store.container, c)
		measured(store.inset, inset)
		store.container, store.inset = &c, &inset
		switch f := onSize.(type) {
		case func(SizeEvent):
			f(size)
		case func(Size):
			f(Size{size.Width, size.Height})
		}
	}
	p["style"] = merge(base, style)
	p["children"] = children
	kind := "column"
	if row {
		kind = "row"
	}
	return container(kind, p, nil)
}

// presenceState is an AnimatePresence boundary's state, kept per render scope by id.
type presenceState struct {
	last             *VNode
	exiting, removed bool
	wait             *exitWait
	lastSeen         int
}

// exitWait is an exit's motionWait prop. Its key tells the exit's end from an earlier one's still
// on its way.
type exitWait struct {
	key     int
	command S
	// heard: a native node carries it. A component child may hand only onTransitionEnd on to its
	// node: awaited are then the exit's properties that did not end yet.
	heard   bool
	awaited map[string]bool
}

type presenceStore struct {
	states    map[string]*presenceState
	lastSweep int
	exits     int
}

var presenceProperties = []string{"width", "height", "top", "right", "bottom", "left", "opacity", "radius"}

func transitionFor(style S, property string) S {
	transition, _ := style["transition"].(S)
	if t, ok := transition[property].(S); ok {
		return t
	}
	t, _ := transition["all"].(S)
	return t
}

// AnimatePresence keeps one native child alive while its exit targets are animated by the native
// renderer: keep the boundary mounted and toggle present. Props: id (stable), present, children
// (one element), enter (S: initial values on mount), exit (S: targets held until their transitions
// end), transition (S: replaces the child's style transition). Use it as an element:
// E(AnimatePresence, props, child).
func AnimatePresence(p Props) Child {
	v := jsx(presenceType, p)
	if child, ok := p["children"].(*VNode); ok && child != nil && v.Key == nil {
		v.Key = child.Key
	}
	return v
}

// AnimatePresence renders where the compiler reaches it, keeping its state in its scope as it renders.
var presenceType = &controlType{render: animatePresence, serial: always}

func animatePresence(p Props, at place) Child {
	id := str(p, "id")
	if id == "" {
		panic("tarve: AnimatePresence requires a stable id")
	}
	child, ok := p["children"].(*VNode)
	if !ok || child == nil {
		panic("tarve: AnimatePresence requires exactly one VNode child")
	}
	present := truthy(p["present"])
	enter, _ := p["enter"].(S)
	exit, _ := p["exit"].(S)
	transition, _ := p["transition"].(S)
	store := scopedState(at.scope, "tarve.presence", func() *presenceStore { return &presenceStore{states: map[string]*presenceState{}} })
	epoch := at.scope.epoch
	if epoch > store.lastSweep {
		for key, state := range store.states {
			if state.lastSeen < epoch-1 {
				delete(store.states, key)
			}
		}
		store.lastSweep = epoch
	}
	state := store.states[id]
	if state == nil {
		state = &presenceState{}
		store.states[id] = state
	}
	state.lastSeen = epoch
	clone := func(v *VNode, style S, motionFrom any) *VNode {
		q := copyProps(v.Props)
		q["style"] = style
		if motionFrom != nil {
			q["motionFrom"] = motionFrom
		}
		return &VNode{Type: v.Type, Props: q, Key: v.Key, native: v.native, intrinsic: v.intrinsic}
	}
	withTransition := func(style S) S {
		if transition != nil {
			return merge(style, S{"transition": transition})
		}
		return style
	}
	if present {
		state.last, state.exiting, state.removed = child, false, false
		var from any = child.Props["motionFrom"]
		if enter != nil {
			from = enter
		}
		return clone(child, withTransition(merge(styleOf(child.Props))), from)
	}
	v := state.last
	if v == nil || state.removed {
		return Fragment()
	}
	style := withTransition(merge(styleOf(v.Props), exit))
	if !state.exiting {
		awaited := exitingProperties(v, style, exit)
		state.exiting = true
		if len(awaited) == 0 {
			state.removed, state.last = true, nil
			return Fragment()
		}
		store.exits++
		state.wait = &exitWait{key: store.exits, command: S{"key": store.exits, "properties": awaited}, awaited: map[string]bool{}}
		for _, property := range awaited {
			state.wait.awaited[property] = true
		}
	}
	leaving := clone(v, style, nil)
	remove := func() {
		state.removed, state.exiting, state.last = true, false, nil
		at.scope.requestRender()
	}
	leaving.Props["motionWait"] = state.wait
	leaving.Props["onMotionSettled"] = func(key int) {
		if state.exiting && key == state.wait.key {
			remove()
		}
	}
	previous := v.Props["onTransitionEnd"]
	leaving.Props["onTransitionEnd"] = func(e TransitionEndEvent) {
		if wait := state.wait; state.exiting && !wait.heard && wait.awaited[e.Property] {
			delete(wait.awaited, e.Property)
			if len(wait.awaited) == 0 {
				remove()
			}
		}
		switch f := previous.(type) {
		case func(TransitionEndEvent):
			f(e)
		case func(string):
			f(e.Property)
		}
	}
	return leaving
}

func exitingProperties(v *VNode, style, exit S) []string {
	var awaited []string
	own := styleOf(v.Props)
	for _, property := range presenceProperties {
		target, ok := num(exit[property])
		if !ok || !finite(target) {
			continue
		}
		current, ok := num(own[property])
		if !ok || !finite(current) {
			switch property {
			case "opacity":
				current, ok = 1, true
			case "radius":
				current, ok = 0, true
			}
		}
		if !ok || math.Abs(current-target) <= 2.220446049250313e-16 {
			continue
		}
		t := transitionFor(style, property)
		duration, delay := 200.0, 0.0
		if d, ok := num(t["duration"]); ok {
			duration = d
		}
		if d, ok := num(t["delay"]); ok {
			delay = d
		}
		if finite(duration) && duration > 0 && finite(delay) && delay >= 0 {
			awaited = append(awaited, property)
		}
	}
	if transform, ok := exit["transform"]; ok && transform != nil {
		a, _ := json.Marshal(transform)
		b, _ := json.Marshal(own["transform"])
		if string(a) != string(b) {
			duration := 200.0
			if d, ok := num(transitionFor(style, "transform")["duration"]); ok {
				duration = d
			}
			if finite(duration) && duration > 0 {
				awaited = append(awaited, "transform")
			}
		}
	}
	return awaited
}
