package tarve

import (
	"math"
	"strconv"
)

// ScrollInfo says what moved a scroll container: "user", "program" or "layout".
type ScrollInfo struct{ Source string }

// VirtualListMeasurement is a rendered row's measured height (variable lists).
type VirtualListMeasurement struct {
	Key    string
	Height float64
}

const fillEstimate = 800

type variableListState struct {
	heights         map[string]float64
	effectiveOffset float64
	lastExternal    *float64
	anchorKey       string
	hasAnchor       bool
	anchorInset     float64
	anchorEdge      string
	followingTail   bool
	lastFollowTail  bool
	scrollRequest   *scrollRequest
	focusedKey      string
	lastSeenEpoch   int
}

type scrollRequest struct {
	generation int
	index      int
	offset     float64
	smooth     bool
}

type variableListStore struct {
	states         map[string]*variableListState
	nextGeneration int
	lastSweep      int
}

func itemToken(key any) string {
	if s, ok := key.(string); ok {
		return "s:" + s
	}
	k, _ := jsString(key)
	return "n:" + k
}

func upperBoundPrefix(prefix []float64, offset float64) int {
	low, high := 0, len(prefix)-1
	for low < high {
		mid := (low + high) / 2
		if prefix[mid+1] <= offset {
			low = mid + 1
		} else {
			high = mid
		}
	}
	return min(low, len(prefix)-2)
}

// viewportStyle is the list's own style: its height, or filling its parent (fill) at the height it
// was last measured.
func viewportStyle(style S, height float64, fill bool) S {
	if fill {
		return merge(S{"flex": 1, "minHeight": 0}, style)
	}
	return merge(style, S{"height": height, "shrink": 0})
}

// VirtualList renders only the rows in view.
// Props: id, count (item count), itemHeight (fixed) or estimatedItemHeight (variable), height (unset: fills its parent),
// offset, overscan (2), keyForItem func(int) any, renderItem func(int) Child, header Child and headerHeight
// (fixed lists: a header that stays at the top while the rows scroll under it), contentWidth (fixed
// lists: the rows' and header's width in px, the list scrolling sideways too while they are wider
// than it and filled by them while narrower; a sideways scroll alone paints natively and calls no
// onScroll), keepMounted (fixed lists: the index of an item kept
// mounted while it is out of view, parked out of sight, so what it holds, an edit under way or the
// focus, stays as the list scrolls), onScroll func(offset, max float64, info ScrollInfo),
// alignment, followTail, style; other props go to the Scroll.
// typeAheadLabel func(int) string with itemFocusId func(int) string: typing while an item has focus
// moves it to the next item, mounted or not, whose name (typeAheadLabel; "" skips the item, a
// disabled one) starts with the text, as TypeAheadMatch finds it; itemFocusId names the node in an
// item that takes focus.
// offset is where the list opens: keep it from onScroll; a later value moves the rows it mounts,
// not the viewport, which App.ScrollTo (a ref's Element.ScrollTo) scrolls.
func VirtualList(p Props) *VNode { return jsx(virtualListType, p) }

// VirtualList renders where the compiler reaches it, from what its scope keeps (the measured
// height, a variable list's item heights); it calls the app's renderItem as it renders.
var virtualListType = &controlType{render: virtualList, serial: always}

func virtualList(p Props, at place) Child {
	fill := p["height"] == nil
	if fill {
		id := str(p, "id")
		if id == "" {
			panic("tarve: VirtualList without a height needs an id to remember its measured height")
		}
		heights := scopedState(at.scope, "tarve.filledHeights", func() map[string]float64 { return map[string]float64{} })
		h, ok := heights[id]
		if !ok {
			h = fillEstimate
		}
		onSize, _ := p["onSize"].(func(Size))
		p = copyProps(p)
		p["height"] = h
		scope := at.scope
		p["onSize"] = func(size Size) {
			if was, ok := heights[id]; size.Height > 0 && (!ok || was != size.Height) {
				heights[id] = size.Height
				scope.requestRender()
			}
			if onSize != nil {
				onSize(size)
			}
		}
	}
	if p["estimatedItemHeight"] != nil {
		return variableVirtualList(p, at.scope, fill)
	}
	return fixedVirtualList(p, at.scope, fill)
}

func listRest(p Props) Props {
	rest := Props{}
	for k, v := range p {
		switch k {
		case "count", "itemHeight", "estimatedItemHeight", "height", "offset", "overscan", "keyForItem", "renderItem", "onScroll", "alignment", "followTail", "header", "headerHeight", "style",
			"typeAheadLabel", "itemFocusId", "contentWidth", "keepMounted":
		default:
			rest[k] = v
		}
	}
	return rest
}

// listTypeAhead is the onTypeAhead of a list with typeAheadLabel and itemFocusId (nil without
// them): focus goes to the next item the text names, after reveal mounted it when the list has not.
// The item with focus is a mounted one: those from start to end, or retained (-1 for none), which
// the list keeps mounted out of its window.
func listTypeAhead(scope *renderScope, p Props, count, start, end, retained int, reveal func(int)) func(TypeAheadEvent) {
	label, _ := p["typeAheadLabel"].(func(int) string)
	focusID, _ := p["itemFocusId"].(func(int) string)
	if label == nil || focusID == nil {
		return nil
	}
	focus := focusLater(scope)
	return func(e TypeAheadEvent) {
		from := -1
		if retained >= 0 && focusID(retained) == e.Target {
			from = retained
		}
		for i := start; from < 0 && i < end; i++ {
			if focusID(i) == e.Target {
				from = i
			}
		}
		next := TypeAheadMatch(e.Query, count, label, from)
		if next < 0 {
			return
		}
		reveal(next)
		focus(focusID(next))
	}
}

func overscanOf(p Props) int {
	if f, ok := num(p["overscan"]); ok {
		if f < 0 || f != math.Trunc(f) {
			panic("tarve: VirtualList overscan must be a nonnegative integer")
		}
		return int(f)
	}
	return 2
}

func fixedVirtualList(p Props, scope *renderScope, fill bool) *VNode {
	count := int(numOr(p, "count", 0))
	itemHeight, height, offset := numOr(p, "itemHeight", 0), numOr(p, "height", fillEstimate), numOr(p, "offset", 0)
	overscan := overscanOf(p)
	if itemHeight <= 0 || height <= 0 || offset < 0 {
		panic("tarve: VirtualList requires positive fixed heights and a nonnegative offset")
	}
	headerHeight := numOr(p, "headerHeight", 0)
	if headerHeight < 0 {
		panic("tarve: VirtualList requires a nonnegative headerHeight")
	}
	contentWidth, wide := num(p["contentWidth"])
	if wide && (!finite(contentWidth) || contentWidth < 0) {
		panic("tarve: VirtualList contentWidth must be a nonnegative number")
	}
	keyFor, _ := p["keyForItem"].(func(int) any)
	render, _ := p["renderItem"].(func(int) Child)
	total := headerHeight + float64(count)*itemHeight
	scroll := math.Min(offset, math.Max(0, total-height))
	// The header covers the top of the viewport: the rows in view are the ones below it.
	start := max(0, int(math.Floor(scroll/itemHeight))-overscan)
	end := min(count, int(math.Ceil((scroll+height-headerHeight)/itemHeight))+overscan)
	children := []Child{}
	if header, ok := p["header"]; ok && header != nil {
		children = append(children, Row(Props{"key": "header", "style": S{"position": "sticky", "top": 0, "width": "100%", "height": headerHeight, "shrink": 0}, "children": header}))
	}
	if start > 0 {
		children = append(children, Row(Props{"key": "before", "style": S{"height": float64(start) * itemHeight, "shrink": 0}}))
	} else {
		children = append(children, nil)
	}
	row := func(i int) *VNode {
		var key any = i
		if keyFor != nil {
			key = keyFor(i)
		}
		return Row(Props{"key": key, "style": S{"width": "100%", "height": itemHeight, "shrink": 0}, "children": render(i)})
	}
	for i := start; i < end; i++ {
		children = append(children, row(i))
	}
	if end < count {
		children = append(children, Row(Props{"key": "after", "style": S{"height": float64(count-end) * itemHeight, "shrink": 0}}))
	} else {
		children = append(children, nil)
	}
	if k, ok := num(p["keepMounted"]); ok && k == math.Trunc(k) && k >= 0 && int(k) < count && (int(k) < start || int(k) >= end) {
		children = append(children, parkedRow(row(int(k))))
	} else {
		children = append(children, nil)
	}
	q := listRest(p)
	q["onScroll"] = p["onScroll"]
	onScroll, _ := p["onScroll"].(func(float64, float64, ScrollInfo))
	if onTypeAhead := listTypeAhead(scope, p, count, start, end, -1, func(index int) {
		revealFixedItem(count, index, itemHeight, height, offset, headerHeight, onScroll)
	}); onTypeAhead != nil {
		q["onTypeAhead"] = onTypeAhead
	}
	q["control"] = S{"role": "virtualList", "value": scroll}
	q["style"] = viewportStyle(styleOf(p), height, fill)
	inner := S{"width": "100%"}
	if wide {
		q["orientation"] = "both"
		inner = S{"width": contentWidth, "minWidth": "100%"}
	}
	q["children"] = Column(Props{"style": inner, "children": children})
	return Scroll(q)
}

// parkedRow is row mounted out of sight, out of the flow (variableVirtualList's retained row, a
// fixed list's keepMounted one).
func parkedRow(r *VNode) *VNode {
	r.Props = copyProps(r.Props)
	r.Props["style"] = merge(styleOf(r.Props), S{"position": "absolute", "top": -1_000_000, "left": 0, "width": "100%", "shrink": 0})
	return r
}

// revealFixedItem scrolls item index of a fixed-height list of count items into view as focus
// would: the least that shows it below the header, which the offset the owner keeps takes before
// the item is focused. It returns that offset.
func revealFixedItem(count, index int, itemHeight, height, offset, headerHeight float64, onScroll func(float64, float64, ScrollInfo)) float64 {
	total := headerHeight + float64(count)*itemHeight
	scroll := math.Min(offset, math.Max(0, total-height))
	top := float64(index) * itemHeight
	next := math.Min(math.Max(scroll, headerHeight+top+itemHeight-height), top)
	if onScroll != nil && next != scroll {
		onScroll(next, math.Max(0, total-height), ScrollInfo{Source: "program"})
	}
	return next
}

func (s *variableListStore) state(id string, epoch int) *variableListState {
	if epoch > s.lastSweep {
		for k, st := range s.states {
			if st.lastSeenEpoch < epoch-1 {
				delete(s.states, k)
			}
		}
		s.lastSweep = epoch
	}
	if st := s.states[id]; st != nil {
		st.lastSeenEpoch = epoch
		return st
	}
	st := &variableListState{heights: map[string]float64{}, anchorEdge: "top", lastSeenEpoch: epoch}
	s.states[id] = st
	return st
}

func variableVirtualList(p Props, scope *renderScope, fill bool) *VNode {
	id := str(p, "id")
	if id == "" {
		panic("tarve: variable VirtualList requires a stable id")
	}
	count := int(numOr(p, "count", 0))
	estimated, height, offset := numOr(p, "estimatedItemHeight", 0), numOr(p, "height", fillEstimate), numOr(p, "offset", 0)
	overscan := overscanOf(p)
	alignment := orString(p["alignment"], "top")
	followTail := truthy(p["followTail"])
	if estimated <= 0 || height <= 0 || offset < 0 {
		panic("tarve: variable VirtualList requires a positive estimatedItemHeight/height and nonnegative offset")
	}
	keyFor, _ := p["keyForItem"].(func(int) any)
	render, _ := p["renderItem"].(func(int) Child)
	onScroll, _ := p["onScroll"].(func(float64, float64, ScrollInfo))
	rawKeys := make([]any, count)
	keys := make([]string, count)
	unique := make(map[string]int, count)
	for i := range keys {
		rawKeys[i] = keyFor(i)
		keys[i] = itemToken(rawKeys[i])
		unique[keys[i]] = i
	}
	if len(unique) != count {
		panic("tarve: variable VirtualList requires unique keyForItem values")
	}
	store := scopedState(scope, "tarve.variableLists", func() *variableListStore { return &variableListStore{states: map[string]*variableListState{}} })
	st := store.state(id, scope.epoch)
	for k := range st.heights {
		if _, ok := unique[k]; !ok {
			delete(st.heights, k)
		}
	}
	if st.focusedKey != "" {
		if _, ok := unique[st.focusedKey]; !ok {
			st.focusedKey = ""
		}
	}
	prefix := make([]float64, count+1)
	for i := 0; i < count; i++ {
		h, ok := st.heights[keys[i]]
		if !ok {
			h = estimated
		}
		prefix[i+1] = prefix[i] + h
	}
	total := prefix[count]
	maxScroll := math.Max(0, total-height)
	firstRender := st.lastExternal == nil
	externalChanged := firstRender || math.Abs(offset-*st.lastExternal) > 1e-6
	if followTail && !st.lastFollowTail {
		st.followingTail = true
	}
	if !followTail {
		st.followingTail = false
	}
	st.lastFollowTail = followTail
	requested, hasRequested := 0.0, false
	if st.scrollRequest != nil && count > 0 {
		idx := min(st.scrollRequest.index, count-1)
		requested, hasRequested = math.Max(0, math.Min(prefix[idx]+st.scrollRequest.offset, maxScroll)), true
	}
	switch {
	case hasRequested && !st.scrollRequest.smooth:
		st.effectiveOffset = requested
	case followTail && st.followingTail:
		st.effectiveOffset = maxScroll
	case firstRender && alignment == "bottom":
		st.effectiveOffset = maxScroll
	case externalChanged:
		st.effectiveOffset = offset
	case st.hasAnchor:
		if i, ok := unique[st.anchorKey]; ok {
			if st.anchorEdge == "bottom" {
				st.effectiveOffset = prefix[i+1] + st.anchorInset - height
			} else {
				st.effectiveOffset = prefix[i] + st.anchorInset
			}
		}
	}
	scroll := math.Max(0, math.Min(st.effectiveOffset, maxScroll))
	st.effectiveOffset = scroll
	first := 0
	if count > 0 {
		first = upperBoundPrefix(prefix, scroll)
	}
	last := first
	for last < count && prefix[last] < scroll+height {
		last++
	}
	start := max(0, first-overscan)
	end := min(count, max(first+1, last)+overscan)
	if count > 0 {
		anchor := first
		if alignment == "bottom" {
			anchor = max(first, last-1)
		}
		st.anchorKey, st.hasAnchor = keys[anchor], true
		if alignment == "bottom" {
			st.anchorInset = scroll + height - prefix[anchor+1]
		} else {
			st.anchorInset = scroll - prefix[anchor]
		}
	} else {
		st.anchorKey, st.hasAnchor, st.anchorInset = "", false, 0
	}
	st.anchorEdge = alignment
	ext := offset
	st.lastExternal = &ext
	row := func(i int) *VNode {
		return Row(Props{"key": rawKeys[i], "style": S{"width": "100%", "shrink": 0}, "children": render(i)})
	}
	children := []Child{nil}
	if start > 0 {
		children[0] = Row(Props{"key": "before", "style": S{"height": prefix[start], "shrink": 0}})
	}
	for i := start; i < end; i++ {
		children = append(children, row(i))
	}
	var after Child
	if end < count {
		after = Row(Props{"key": "after", "style": S{"height": total - prefix[end], "shrink": 0}})
	}
	children = append(children, after)
	retainedKey, retained := "", -1
	if i, ok := unique[st.focusedKey]; ok && st.focusedKey != "" && (i < start || i >= end) {
		retainedKey, retained = st.focusedKey, i
		children = append(children, parkedRow(row(i)))
	} else {
		children = append(children, nil)
	}
	rendered := make([]any, 0, end-start)
	for _, k := range keys[start:end] {
		rendered = append(rendered, k)
	}
	vl := S{"estimatedItemHeight": estimated, "itemCount": count, "windowStart": start, "windowEnd": end, "renderedKeys": rendered,
		"alignment": alignment, "followTail": followTail}
	if retainedKey != "" {
		vl["retainedKey"] = retainedKey
	}
	if hasRequested && st.scrollRequest != nil {
		r := S{"generation": st.scrollRequest.generation, "offset": requested}
		if st.scrollRequest.smooth {
			r["smooth"] = true
		}
		vl["scrollRequest"] = r
	}
	q := listRest(p)
	q["id"] = id
	q["onScroll"] = func(next, nextMax float64, info ScrollInfo) {
		if next != st.effectiveOffset || st.scrollRequest != nil {
			scope.requestRender()
		}
		st.effectiveOffset = next
		e := offset
		st.lastExternal = &e
		st.followingTail = followTail && math.Abs(next-nextMax) <= 0.5
		st.scrollRequest = nil
		if onScroll != nil {
			onScroll(next, nextMax, info)
		}
	}
	q["onVirtualListLayout"] = func(items []VirtualListMeasurement) {
		for _, m := range items {
			if _, ok := unique[m.Key]; !ok || m.Height <= 0 || math.IsInf(m.Height, 0) || math.IsNaN(m.Height) {
				continue
			}
			if was, ok := st.heights[m.Key]; !ok || was != m.Height {
				scope.requestRender()
			}
			st.heights[m.Key] = m.Height
		}
	}
	scrollToItem := func(index int, itemOffset float64, smooth bool) {
		if index < 0 || math.IsInf(itemOffset, 0) || math.IsNaN(itemOffset) {
			return
		}
		st.followingTail = false
		store.nextGeneration++
		st.scrollRequest = &scrollRequest{generation: store.nextGeneration, index: index, offset: itemOffset, smooth: smooth}
		scope.requestRender()
	}
	q["onVirtualListScrollToItem"] = scrollToItem
	// An item out of view scrolls to the top, as scrollToItem does, in the render that focuses it.
	if onTypeAhead := listTypeAhead(scope, p, count, start, end, retained, func(index int) {
		if index < first || index >= last {
			scrollToItem(index, 0, false)
		}
	}); onTypeAhead != nil {
		q["onTypeAhead"] = onTypeAhead
	}
	q["onVirtualListFocus"] = func(key *string) {
		next := ""
		if key != nil {
			next = *key
		}
		if next != st.focusedKey {
			st.focusedKey = next
			scope.requestRender()
		}
	}
	q["control"] = S{"role": "virtualList", "value": scroll}
	q["virtualList"] = vl
	q["style"] = viewportStyle(styleOf(p), height, fill)
	q["children"] = Column(Props{"style": S{"width": "100%"}, "children": children})
	return Scroll(q)
}

var _ = strconv.Itoa
