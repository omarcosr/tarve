package tarve

import (
	"fmt"
	"math"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"sync"
	"sync/atomic"
)

// NNode is a compiled native node (@tarve/protocol NativeNode).
type NNode struct {
	ID       string
	Kind     string
	Style    S
	Children []*NNode
	// F holds the node's other fields (text, control, svg, value, …).
	F map[string]any
	// style is the interned Style: equal styles share it.
	style *interned
}

func (n *NNode) set(key string, value any) {
	if n.F == nil {
		n.F = map[string]any{}
	}
	n.F[key] = value
}

// Handlers are a node's event handlers, by prop name (onClick, onScroll…).
type Handlers = map[string]any

// CompiledTree is @tarve/core CompiledTree.
type CompiledTree struct {
	Document S
	Root     *NNode
	Window   S
	Handlers map[string]Handlers
	// HandlerOrder lists the ids with handlers in compile order.
	HandlerOrder []string
	// UsesViewport: a style has breakpoints, so the app renders again when the width crosses one.
	UsesViewport bool
	// ReadsViewportSize: the view read Viewport(), so any resize renders it again.
	ReadsViewportSize bool
	// Environment is the environment key the render read (viewport.go), "" when it read none.
	Environment string
	// SafeArea is the safe area key Viewport() gave the render, "" when it read none.
	SafeArea string
	// fresh are the nodes not reused from base, the tree this one was compiled against.
	fresh    []*NNode
	freshSet map[*NNode]bool
	base     *CompiledTree
	Nodes    map[string]*NNode
	Media    map[string]*MediaRequest
	ownNodes bool
	// counts are a shadow's (App.observed) fields with native's count of the user's edits at the
	// last change the app saw (seenEdits), and the gen of the shadow that change reached.
	counts map[string]editCount
	// gen tells a shadow from the one it replaced (App.nativeShadow).
	gen uint64
	// refs are the nodes' "ref" props, in tree order.
	refs []refEntry
	// AutoFocus are the ids of the nodes rendered with autoFocus, in document order.
	AutoFocus []string
	// devOverlay: the dev error overlay, standing in for the view without removing it.
	devOverlay bool
}

type memoEntry struct {
	memo     *Memo
	props    Props
	group    string
	theme    *Theme
	font     *interned
	result   []*NNode
	ids      []string
	nodes    []*NNode
	handlers map[string]Handlers
	media    map[string]*MediaRequest
	nested   []string
	idSet    map[string]bool
	// autoFocus are the subtree's autoFocus ids, restored when it is reused.
	autoFocus []string
	// breakpoint is the breakpoint, orientation and environment the subtree was styled for
	// (viewportKey); "" when it reads none.
	breakpoint string
	// owners are the component instances in the subtree, in tree order (a reuse renders them
	// again), hung from ownerParent; refs: a node in it has a "ref".
	owners      []*componentOwner
	ownerParent *owner
	refs        bool
}

// renderScope holds what outlives one render of a view: memoized subtrees, component state and
// instances, style tables. No package variable points at the scope being rendered: the compiler
// hands it to what it renders (a control's place, the media bar), and what reads it later (a
// handler) took it then, so apps on different goroutines render at once and share no render state.
type renderScope struct {
	memos  map[string]*memoEntry
	state  map[string]any
	owners *ownerRegistry
	epoch  int
	// lastNodes and lastHandlers size the next render's maps.
	lastNodes, lastHandlers int
	// styles are the style caches kept between renders (tablesFor).
	styles *styleTables
	// compiling: a render of the scope is in progress.
	compiling bool
	// windowChildren edits the children of the view's Window as the compiler reaches it (the
	// drawn menu bar, toasts); nil leaves them.
	windowChildren func([]Child) []Child
	// app is the app that renders the scope (nil for a test's); focusRequest is the id a
	// component asked it to focus after its next commit (requestFocus), "" for none;
	// renderRequest: a built-in control's handler changed state its render reads (requestRender).
	app           *App
	focusRequest  string
	renderRequest bool
	// mu guards state: the workers of a list compiled in parallel read it too.
	mu sync.Mutex
}

func newRenderScope() *renderScope {
	return &renderScope{memos: map[string]*memoEntry{}, state: map[string]any{}, styles: &styleTables{}}
}

// scopedState is @tarve/core scopedState: one value per key in a render scope.
func scopedState[T any](scope *renderScope, key string, create func() T) T {
	scope.mu.Lock()
	defer scope.mu.Unlock()
	if v, ok := scope.state[key]; ok {
		return v.(T)
	}
	v := create()
	scope.state[key] = v
	return v
}

// takeFocusRequest is the scope's pending focus request, now taken, with any requestRender.
func (s *renderScope) takeFocusRequest() string {
	id := s.focusRequest
	s.focusRequest = ""
	s.renderRequest = false
	return id
}

// requestRender: a built-in control's handler changed state of its own that its render reads (an
// uncontrolled Select opening), so the app renders after the handler under NoRenderAfterHandlers too.
func (s *renderScope) requestRender() { s.renderRequest = true }

// renderRequested reports whether the scope's next commit has something to do since its last
// render: a requestRender or a focus request.
func (s *renderScope) renderRequested() bool { return s.renderRequest || s.focusRequest != "" }

func (s *renderScope) invalidate(id string) {
	for path, e := range s.memos {
		if e.idSet == nil {
			e.idSet = set(e.ids...)
		}
		if e.idSet[id] {
			delete(s.memos, path)
		}
	}
}

type compiler struct {
	debug, visible bool
	scope          *renderScope
	handlers       map[string]Handlers
	order          []string
	memoDepth      int
	idLog          []string
	nodes          map[string]*NNode
	media          map[string]*MediaRequest
	window         S
	theme          *Theme
	font           *interned
	t, base        *tables
	memoSeen       map[string]bool
	memoSeenLog    []string
	focusRing      S
	initialFont    map[string]any
	// pos is the position of the element being visited among its element siblings.
	pos          *position
	width        float64
	height       float64
	usesViewport bool
	// prev are the last render's nodes: an equal node is reused, so the diff skips it by pointer.
	prev  map[string]*NNode
	fresh []*NNode
	// owners are the scope's component instances, once one renders; anyRefs: a node has a "ref".
	owners  *ownerRegistry
	anyRefs bool
	// autoFocus are the ids of the nodes rendered with autoFocus, in document order.
	autoFocus []string
	// inScene: compiling inside a <scene>, where its entity kinds may be.
	inScene bool
	// onWorker: compiling part of a list on another goroutine (visitParallel); stop is set once a
	// worker of that list leaves it, and the others stop at their next item.
	onWorker bool
	stop     *atomic.Bool
	// goroutine is the compile's goroutine id, 0 when it began alone (renderSet).
	goroutine uint64
}

func compileTree(view func() Child, debug bool, renderer string, scope *renderScope, visible bool, viewport *Size, prev *CompiledTree) *CompiledTree {
	if scope == nil {
		scope = newRenderScope()
	}
	if scope.compiling {
		panic("tarve: the view rendered again while it rendered")
	}
	scope.compiling = true
	defer func() { scope.compiling = false }()
	scope.epoch++
	n := scope.lastNodes
	// Until the Window chooses its theme, the one the scope's tables were last kept for: a render
	// under an unchanged theme keeps them, and the fonts interned there that memo entries compare.
	theme := LightTheme
	if last := scope.styles.current; last != nil {
		theme = last.theme
	}
	c := &compiler{debug: debug, visible: visible, scope: scope, handlers: make(map[string]Handlers, scope.lastHandlers), nodes: make(map[string]*NNode, n), media: map[string]*MediaRequest{}, theme: theme, memoSeen: map[string]bool{},
		idLog: make([]string, 0, n), width: -1, height: -1}
	c.t = scope.tablesFor(theme)
	c.font = c.intern(1, S{})
	if prev != nil {
		c.prev = prev.Nodes
	}
	if c.owners = scope.owners; c.owners != nil {
		c.owners.begin()
	}
	renders.begin(c)
	defer renders.end(c)
	reads := c.startViewport(viewport)
	roots := c.visit(view(), "root", "", nil)
	readsSize, environment := reads()
	for path := range scope.memos {
		if !c.memoSeen[path] {
			delete(scope.memos, path)
		}
	}
	scope.lastNodes, scope.lastHandlers = len(c.nodes)+16, len(c.handlers)+16
	if len(roots) != 1 || roots[0].Kind != "window" || c.window == nil {
		panic("tarve: render() requires one Window root")
	}
	root := roots[0]
	titleBars := 0
	for _, n := range c.nodes {
		if n != nil && n.Kind == "titlebar" {
			titleBars++
		}
	}
	if titleBars > 1 {
		panic("tarve: Window can contain only one TitleBar")
	}
	if titleBars == 1 || c.window["decorations"] == false {
		root.Style = merge(root.Style)
		bg, _ := root.Style["background"].(string)
		if titleBars == 1 {
			c.window["decorations"] = false
			if _, ok := root.Style["borderWidth"]; !ok {
				root.Style["borderWidth"] = 1
			}
		}
		if _, ok := root.Style["borderColor"]; !ok {
			root.Style["borderColor"] = windowBorder(bg, c.theme)
		}
		if _, ok := root.Style["radius"]; !ok && titleBars == 1 {
			root.Style["radius"] = RadiusMd
		}
		if root == c.prev[root.ID] {
			copied := *root
			root = &copied
			c.nodes[root.ID] = root
			c.fresh = append(c.fresh, root)
		}
		root.style = c.intern(0, root.Style)
		root.Style = root.style.style
	}
	if c.usesViewport && root.F["reportSize"] != true {
		if root == c.prev[root.ID] {
			copied := *root
			copied.F = merge(root.F)
			root = &copied
			c.nodes[root.ID] = root
			c.fresh = append(c.fresh, root)
		}
		root.set("reportSize", true)
	}
	doc := S{"version": ProtocolVersion, "renderer": renderer, "window": c.window, "root": root}
	var refs []refEntry
	if c.anyRefs {
		for _, id := range c.order {
			if h := c.handlers[id]; h["ref"] != nil {
				o, _ := h["refOwner"].(*owner)
				refs = append(refs, refEntry{id, h["ref"], o})
			}
		}
	}
	tree := &CompiledTree{Document: doc, Root: root, Window: c.window, Handlers: c.handlers, HandlerOrder: c.order, Nodes: c.nodes, Media: c.media, UsesViewport: c.usesViewport, ReadsViewportSize: readsSize, Environment: environment, fresh: c.fresh, base: prev, refs: refs, AutoFocus: c.autoFocus}
	if readsSize {
		tree.SafeArea = safeAreaKey()
	}
	return tree
}

// controlType is a built-in control the compiler renders where it reaches it, from its place.
// render reads the element's props and never changes them: an element is a value, kept by the
// app or shown in many places, and a list compiled in parallel renders it on several goroutines.
// serial reports whether rendering one with these props calls the app's functions (a DataGrid
// column's Render) or changes its scope's state; nil, never. A list compiled in parallel renders
// the others on its workers.
type controlType struct {
	render func(Props, place) Child
	serial func(Props) bool
}

func always(Props) bool { return true }

// place is where the compiler renders a control: its path (React's useId: the id its root node
// takes without one of its own), the font it inherits there and the render scope (its state, the
// app its handlers focus in).
type place struct {
	path  string
	font  *interned
	scope *renderScope
}

// direction is the textDirection a control inherits at its place, or own when it sets one
// (@tarve/core renderDirection).
func (at place) direction(own any) string {
	if own == nil && at.font != nil {
		own = at.font.style["textDirection"]
	}
	if own == "rtl" {
		return "rtl"
	}
	return "ltr"
}

// logicalArrow is what a left-to-right control means by key: under right-to-left, ArrowLeft and ArrowRight swap.
func logicalArrow(key, direction string) string {
	if direction == "ltr" {
		return key
	}
	switch key {
	case "ArrowLeft":
		return "ArrowRight"
	case "ArrowRight":
		return "ArrowLeft"
	}
	return key
}

func (c *compiler) claim(id string) {
	if _, taken := c.nodes[id]; taken {
		panic("tarve: duplicate node id: " + id)
	}
	c.nodes[id] = nil
	if c.memoDepth > 0 {
		c.idLog = append(c.idLog, id)
	}
}

func (c *compiler) seeMemo(path string) {
	if !c.memoSeen[path] {
		c.memoSeen[path] = true
		c.memoSeenLog = append(c.memoSeenLog, path)
	}
}

func isPrimitive(v Child) bool {
	switch v.(type) {
	case string:
		return true
	}
	_, ok := num(v)
	return ok
}

func (c *compiler) visitMemo(m *Memo, props Props, path, group string) []*NNode {
	c.seeMemo(path)
	if prev := c.scope.memos[path]; prev != nil && prev.memo == m && prev.group == group && prev.theme == c.theme &&
		prev.font == c.font && (prev.breakpoint == "" || prev.breakpoint == c.viewportKey(strings.Contains(prev.breakpoint, "x"))) && m.Equal(prev.props, props) &&
		(prev.owners == nil || ownersAlive(prev.owners)) {
		if prev.breakpoint != "" {
			c.usesViewport = true
		}
		for _, id := range prev.ids {
			c.claim(id)
		}
		for _, n := range prev.nodes {
			c.nodes[n.ID] = n
		}
		for _, id := range prev.ids {
			if h := prev.handlers[id]; h != nil {
				c.handlers[id] = h
				c.order = append(c.order, id)
			}
		}
		for id, r := range prev.media {
			c.media[id] = r
		}
		c.autoFocus = append(c.autoFocus, prev.autoFocus...)
		for _, p := range prev.nested {
			c.seeMemo(p)
		}
		if prev.owners != nil {
			prev.ownerParent = c.ownerRegistry().reuse(prev.owners, prev.ownerParent)
		}
		if prev.refs {
			c.anyRefs = true
		}
		prev.props = props
		return prev.result
	}
	seenBefore := len(c.memoSeenLog)
	mark := len(c.idLog)
	ownersBefore := 0
	if c.owners != nil {
		ownersBefore = len(c.owners.log)
	}
	window := c.window
	font, theme := c.font, c.theme
	focusBefore := len(c.autoFocus)
	outerViewport := c.usesViewport
	c.usesViewport = false
	c.memoDepth++
	sizeReads := viewportReads.Load()
	result := c.visit(m.Render(props), path, group, nil)
	exact := viewportReads.Load() != sizeReads
	c.memoDepth--
	readViewport := c.usesViewport || exact
	c.usesViewport = outerViewport || readViewport
	if (window == nil) != (c.window == nil) {
		delete(c.scope.memos, path)
		return result
	}
	e := &memoEntry{memo: m, props: props, group: group, theme: theme, font: font, result: result,
		handlers: map[string]Handlers{}, media: map[string]*MediaRequest{}}
	if len(c.autoFocus) > focusBefore {
		e.autoFocus = slices.Clone(c.autoFocus[focusBefore:])
	}
	if readViewport {
		c.usesViewport = true
		e.breakpoint = c.viewportKey(exact)
	}
	seen := map[string]bool{}
	for _, id := range c.idLog[mark:] {
		if _, live := c.nodes[id]; seen[id] || !live {
			continue
		}
		seen[id] = true
		e.ids = append(e.ids, id)
		if n := c.nodes[id]; n != nil {
			e.nodes = append(e.nodes, n)
		}
		if h := c.handlers[id]; h != nil {
			e.handlers[id] = h
			if c.anyRefs && h["ref"] != nil {
				e.refs = true
			}
		}
		if r := c.media[id]; r != nil {
			e.media[id] = r
		}
	}
	if c.owners != nil && len(c.owners.log) > ownersBefore {
		e.owners = slices.Clone(c.owners.log[ownersBefore:])
		e.ownerParent = c.owners.currentOwner()
	}
	e.nested = append([]string(nil), c.memoSeenLog[seenBefore:]...)
	c.scope.memos[path] = e
	return result
}

func (c *compiler) defaultFocusRing() S {
	if c.focusRing == nil {
		c.focusRing = merge(S{"outlineColor": T.Ring}, LightTheme.FocusOutline, c.theme.FocusOutline)
	}
	return c.focusRing
}

func (c *compiler) initial() map[string]any {
	if c.initialFont == nil {
		c.initialFont = map[string]any{"fontFamily": FontFamily, "fontSize": FontSize, "fontWeight": 400, "lineHeight": LineHeight,
			"foreground": resolveStyleString("foreground", T.Foreground, c.theme)}
	}
	return c.initialFont
}

func (c *compiler) visit(child Child, path, group string, out []*NNode) []*NNode {
	switch v := child.(type) {
	case nil, bool:
		return out
	case []Child:
		if len(v) >= parallelMin && workers > 1 && parallelSafe(v) {
			return c.visitParallel(v, path, group, out)
		}
		elements := 0
		for _, item := range v {
			if el, ok := item.(*VNode); ok && el != nil {
				elements++
			}
		}
		return c.visitRange(v, 0, len(v), 0, elements, path, group, out)
	case []*VNode:
		list := make([]Child, len(v))
		for i, n := range v {
			if n != nil {
				list[i] = n
			}
		}
		return c.visit(list, path, group, out)
	case *VNode:
		if v == nil {
			return out
		}
		return c.visitNode(v, path, group, out)
	}
	if s, ok := jsString(child); ok {
		c.claim(path)
		delete(c.nodes, path)
		return c.visit(Text(Props{"id": path, "children": s}), path, group, out)
	}
	panic(fmt.Sprintf("tarve: unsupported child %T", child))
}

var inputLike = set("input", "textarea")

// code is the type of an element that is no native kind, for the caller to run: the app's code (a
// Memo, a component, a function, a boundary) or a control's. Every element the compiler runs is
// taken from here, so a worker of a list compiled in parallel that reaches one only the render's
// goroutine runs leaves the list to it (visitParallel).
func (c *compiler) code(v *VNode) any {
	if c.onWorker && !compilesOnWorker(v) {
		panic(leaveWorker{})
	}
	return v.Type
}

func (c *compiler) visitNode(child *VNode, path, group string, out []*NNode) []*NNode {
	pos := c.pos
	c.pos = nil
	kind, isKind := child.Type.(string)
	if !isKind {
		switch t := c.code(child).(type) {
		case *Memo:
			return append(out, c.visitMemo(t, child.Props, path, group)...)
		case *ComponentType:
			return c.visitOwned(t, child.Props, path, group, out)
		case *boundaryType:
			return c.visitBoundary(child.Props, path, group, out)
		case *controlType:
			return c.visit(t.render(child.Props, place{path, c.font, c.scope}), path, group, out)
		case Component:
			return c.visit(t(child.Props), path, group, out)
		case func(Props) Child:
			return c.visit(t(child.Props), path, group, out)
		case func(Props) *VNode:
			return c.visit(t(child.Props), path, group, out)
		}
	}
	p := child.Props
	switch kind {
	case fragmentType:
		return c.visit(p["children"], path, group, out)
	case "window", "audio", "video", "canvas", "surface":
		// They compile on the render's goroutine (compilesOnWorker).
		if c.onWorker {
			panic(leaveWorker{})
		}
		if kind == "window" && c.window == nil && c.scope.windowChildren != nil {
			var children []Child
			switch raw := p["children"].(type) {
			case nil:
			case []Child:
				children = append(children, raw...)
			default:
				children = []Child{raw}
			}
			p = copyProps(p)
			p["children"] = c.scope.windowChildren(children)
		}
		if !child.native && kind == "audio" {
			id := str(p, "id")
			if id == "" {
				id = path
			}
			c.media[id] = mediaRequest(p)
			return c.visit(expandAudio(p, id, c.scope), path, group, out)
		}
		if !child.native && kind == "canvas" {
			return c.visit(expandCanvas(p, path), path, group, out)
		}
	}
	scene := sceneKind(kind)
	if !child.native && scene != notScene {
		return c.visit(expandScene(kind, p, path), path, group, out)
	}
	if !child.intrinsic {
		pos = nil
	}
	if !child.native {
		if expanded := expandIntrinsic(child, path); expanded != nil {
			if v, ok := expanded.(*VNode); ok && kind == "div" {
				v.intrinsic = true
				c.pos = pos
			}
			return c.visit(expanded, path, group, out)
		}
	}
	if !nativeKinds[kind] {
		panic("tarve: unknown native component: " + kind)
	}
	if scene == sceneEntity && !c.inScene {
		panic("tarve: <" + kind + "> must be inside a <scene>.")
	}
	// One pass over the props: a node has a few, and the compiler asks about thirty.
	var (
		id                                          string
		style                                       S
		rawControl                                  any
		children                                    Child
		handlers                                    Handlers
		fields                                      map[string]any
		rovingTrue, notFocusable, focusableTrue     bool
		keys, autoFocus, disabled                   bool
		drop, fileDrop, size, pointer, closeHandle  bool
		selection, focusWithin, typeAhead, dataDrop bool
		paste, textClient                           bool
		hasDropTarget, hasFileDropTarget            bool
		hasDataDropTarget, load                     bool
		pointerHandlers                             int
		uaMargin                                    float64
		aria, ariaProps                             S
	)
	setField := func(k string, v any) {
		if fields == nil {
			fields = make(map[string]any, 4)
		}
		fields[k] = v
	}
	for k, v := range p {
		if v == nil {
			continue
		}
		switch k {
		case "id":
			id, _ = v.(string)
		case "style":
			style, _ = v.(S)
		case "control":
			rawControl = v
		case "children":
			children = v
		case "rovingGroup":
			rovingTrue = v == true
		case "focusable":
			notFocusable, focusableTrue = v == false, v == true
			setField(k, v)
		case "textClient":
			textClient = true
			setField(k, textClientValue(v))
		case "autoFocus":
			autoFocus = v == true
		case "keepFocus":
			if v == true {
				setField(k, true)
			}
		case "native", "frames":
			if v == true && kind == "surface" {
				setField(k, true)
			}
		case "canvas":
			if kind == "canvas" {
				setField(k, v)
			}
		case "scene3d":
			if scene != notScene {
				setField(k, v)
			}
		case "src":
			if kind == "model" {
				setField(k, v)
			}
		case "disabled":
			disabled = truthy(v)
			setField(k, v)
		case "language", "path", "showLineNumbers", "wordDiff", "maxLines", "highlight", "oldText", "newText", "svg",
			"collapsedPaths", "value", "placeholder", "inputType", "scrollSpeed", "scrollOrientation", "virtualList", "modal",
			"portal", "dismissOnOutside", "dragRegion", "draggable", "windowAction", "motionFrom", "maxLength", "inert", "disableAutoDimming",
			"inputMode", "enterKeyHint", "autoCapitalize", "paused", "layout":
			setField(k, v)
		case "autoCorrect", "spellCheck":
			// HTML's "on"/"off" and "true"/"false" as the booleans native takes.
			setField(k, v == true || v == "on" || v == "true")
		case "motionWait":
			if wait, ok := v.(*exitWait); ok {
				wait.heard = true
				setField(k, wait.command)
			}
		case "dropTarget":
			hasDropTarget = true
			setField(k, v)
		case "fileDropTarget":
			hasFileDropTarget = true
			setField(k, v)
		case "dataDropTarget":
			hasDataDropTarget = true
			setField(k, v)
		case "dropEffect":
			setField(k, v)
		case "submitOnEnter", "readOnly", "followTail":
			setField(k, v == true)
		case "uaMargin":
			uaMargin, _ = num(v)
		case "ref":
			// It travels with the handlers: memo entries keep and restore it with them, and the
			// instance it renders in, whose boundary catches what its callback panics with.
			if handlers == nil {
				handlers = make(Handlers, 2)
			}
			handlers[k] = v
			if c.owners != nil && c.owners.current != nil {
				handlers["refOwner"] = &c.owners.current.owner
			}
			c.anyRefs = true
		case "aria":
			aria, _ = asMap(v)
		case "role":
			if ariaProps == nil {
				ariaProps = S{}
			}
			ariaProps["role"] = ariaText(v)
		default:
			if attribute, ok := ariaAttributes[k]; ok {
				if ariaProps == nil {
					ariaProps = S{}
				}
				ariaProps[attribute.key] = ariaValue(v, attribute.kind)
			} else if len(k) > 2 && k[0] == 'o' && k[1] == 'n' && handlerProps[k] {
				if handlers == nil {
					handlers = make(Handlers, 2)
				}
				handlers[k] = v
				switch k {
				case "onDrop", "onDragEnter", "onDragLeave":
					drop = true
				case "onFileDrop", "onFileDragEnter", "onFileDragLeave":
					fileDrop = true
				case "onDataDrop", "onDataDragEnter", "onDataDragOver", "onDataDragLeave":
					dataDrop = true
				case "onSize":
					size = true
				case "onLongPress":
					setField("longPress", true)
				case "onPinch":
					setField("pinch", true)
				case "onPointerMove", "onPointerLeave":
					pointer = true
				case "onPointerDown", "onPointerUp", "onPointerCancel":
					pointerHandlers |= 1
				case "onDoubleClick":
					pointerHandlers |= 2
				case "onWheel":
					pointerHandlers |= 4
				case "onContextMenu":
					pointerHandlers |= 8
				case "onSelectionChange":
					selection = true
				case "onPasteText":
					paste = true
				case "onLoad":
					load = true
				case "onFocusEnter", "onFocusLeave":
					focusWithin = true
				case "onTypeAhead":
					typeAhead = true
				case "onCloseRequest":
					closeHandle = true
				case "onKeyDown":
					keys = true
				}
			}
		}
	}
	if aria != nil || ariaProps != nil {
		setField("aria", merge(aria, ariaProps))
	}
	if id == "" {
		id = path
	}
	c.claim(id)
	if kind == "window" {
		c.windowOptions(p, style)
	}
	if handlers != nil {
		c.handlers[id] = handlers
		c.order = append(c.order, id)
	}
	var control S
	if ctl, ok := asMap(rawControl); ok {
		control = merge(ctl)
	}
	role, _ := control["role"].(string)
	childGroup := group
	semanticRoving := false
	switch role {
	case "radiogroup", "tablist", "navigation", "togglegroup", "tree", "grid":
		childGroup = id
	case "radio", "tab", "menuitem", "toggle", "treeitem", "row", "gridcell":
		semanticRoving = true
	}
	if (semanticRoving || rovingTrue) && control != nil {
		if group != "" {
			control["group"] = group
		} else {
			delete(control, "group")
		}
	}
	style = foldVariants(style, c.theme, variantContext{pos: pos, width: c.viewportWidth(), height: c.viewportHeight(), usedViewport: &c.usesViewport, direction: c.font.style["textDirection"]})
	if uaMargin != 0 && style["margin"] == nil {
		size := numberOr(style["fontSize"], numberOr(c.font.style["fontSize"], FontSize))
		vertical := math.Round(uaMargin*size*100) / 100
		style = merge(style, S{"margin": S{"top": vertical, "bottom": vertical, "left": 0, "right": 0}})
	}
	isText := kind == "text" || kind == "button"
	isRichLeaf := kind == "markdown" || kind == "code" || kind == "diff"
	if autoFocus && interactiveKinds[kind] && !notFocusable && !disabled {
		c.autoFocus = append(c.autoFocus, id)
	}
	focus := (interactiveKinds[kind] && !notFocusable) || role == "otpSlot"
	// A window's is the ring of a scroll area NavigateFocus rests on, which styles none of its own.
	ringed := focus || kind == "window"
	custom := ringed && (style["focus"] != nil || style["focusVisible"] != nil || role == "otpSlot")
	var entry *resolvedEntry
	if custom {
		raw := merge(style)
		fv, _ := asMap(style["focusVisible"])
		raw["focusVisible"] = merge(S{"outlineColor": T.Ring}, LightTheme.FocusOutline, c.theme.FocusOutline, focusOutlineOverrides(style["focus"]), fv)
		if role == "otpSlot" {
			f, _ := asMap(style["focus"])
			raw["focus"] = merge(raw["focusVisible"].(S), f)
		}
		entry = c.resolveEntry(raw)
	} else {
		entry = c.resolveEntry(style)
	}
	class := uint8(0)
	if kind == "text" || kind == "markdown" {
		class = 1
	} else if isText || isRichLeaf || inputLike[kind] {
		class = 2
	}
	parentFont := c.font
	d := c.derive(derivedKey{entry: entry, ring: ringed && !custom, class: class, font: parentFont})
	shared := d.style
	resolved := shared.style
	var kids []*NNode
	if !isText && !isRichLeaf && children != nil {
		c.font = d.childFont
		// As the TypeScript reconciler names them: a list's items `<id>/<index>` or `<id>/k:<key>`, a single child `<id>/c`.
		base := id + "/c"
		switch children.(type) {
		case []Child, []*VNode:
			base = id
		}
		if scene == sceneRoot {
			outerScene := c.inScene
			c.inScene = true
			kids = c.visit(children, base, childGroup, nil)
			c.inScene = outerScene
		} else {
			kids = c.visit(children, base, childGroup, nil)
		}
		c.font = parentFont
	}
	if kids == nil {
		kids = noChildren
	}
	if scene != notScene {
		for _, k := range kids {
			if sceneKind(k.Kind) != sceneEntity {
				panic("tarve: <" + k.Kind + "> cannot be inside a <" + kind + ">: a scene holds only <group>, <camera>, <light>, <mesh>, <model>, <instances>, <buffer>, <texture> and <compute>.")
			}
		}
	}
	node := &NNode{ID: id, Kind: kind, Style: resolved, Children: kids, style: shared, F: fields}
	switch kind {
	case "text":
		ws, _ := resolved["whiteSpace"].(string)
		if ws == "" {
			ws = "normal"
		}
		text, runs := c.inlineText(id, children, ws, resolved)
		node.set("text", text)
		if len(runs) > 0 {
			node.set("runs", runs)
		}
	case "button":
		node.set("text", textContent(children))
	case "code":
		node.set("text", p["code"])
	case "markdown", "diff":
		node.set("source", p["source"])
	case "video":
		node.set("fit", orString(p["fit"], "contain"))
	case "image":
		if p["src"] != nil {
			src, _ := p["src"].(string)
			if src == "" {
				panic("tarve: Image src must be a non-empty string")
			}
			node.set("src", nativeAssetPath(src))
			node.set("fit", orString(p["fit"], "cover"))
		}
	case "window":
		if closeHandle {
			node.set("closeIntercept", true)
		}
	}
	if drop && !hasDropTarget {
		node.set("dropTarget", true)
	}
	if fileDrop && !hasFileDropTarget {
		node.set("fileDropTarget", true)
	}
	if dataDrop && !hasDataDropTarget {
		node.set("dataDropTarget", true)
	}
	if size {
		node.set("reportSize", true)
	}
	if pointer {
		node.set("reportPointer", true)
	}
	if pointerHandlers != 0 {
		node.set("pointerHandlers", pointerHandlers)
	}
	if selection && inputLike[kind] {
		node.set("reportSelection", true)
	}
	if paste && inputLike[kind] {
		node.set("reportPaste", true)
	}
	if load && kind == "image" {
		node.set("reportLoad", true)
	}
	// focusable on a node that is no control (a surface, a view): it takes keyboard focus, keys reach
	// the app, and Enter/Space are no clicks. A text client takes it too.
	focusTarget := (focusableTrue || textClient) && focusTargetKinds[kind]
	if focusTarget {
		node.set("focusTarget", true)
		if autoFocus && !disabled {
			c.autoFocus = append(c.autoFocus, id)
		}
	}
	// As the TypeScript reconciler: keys reach onKeyDown from an input, a textarea or a focus target.
	if keys && (kind == "input" || kind == "textarea" || focusTarget) {
		node.set("reportKeys", true)
	}
	if focusWithin {
		node.set("reportFocusWithin", true)
	}
	if typeAhead {
		node.set("reportTypeAhead", true)
	}
	if isRichLeaf {
		syntax := map[string]any{}
		for k, v := range c.theme.Syntax {
			syntax[k] = v
		}
		if o, ok := asMap(p["syntaxTheme"]); ok {
			for k, v := range o {
				syntax[k] = v
			}
		}
		node.set("syntaxTheme", syntax)
	}
	if control != nil {
		node.set("control", control)
	}
	if group != "" && (rovingTrue || semanticRoving) {
		node.set("rovingGroup", group)
	}
	if old := c.prev[id]; old != nil && old.Kind == kind && old.style == shared && sameNodes(old.Children, kids) && sameValue(old.F, node.F) {
		node = old
	} else {
		c.fresh = append(c.fresh, node)
	}
	c.nodes[id] = node
	return append(out, node)
}

func (c *compiler) windowOptions(p Props, style S) {
	if c.window != nil {
		panic("tarve: this bootstrap supports one Window per app")
	}
	c.theme = chooseTheme(p["theme"])
	setRenderedTheme(c.theme)
	c.t = c.scope.tablesFor(c.theme)
	c.font = c.intern(1, c.font.style)
	width, height := numOr(p, "width", 1120), numOr(p, "height", 820)
	title := str(p, "title")
	if _, ok := p["title"]; !ok {
		title = "Tarve"
	}
	bg, _ := style["background"].(string)
	if bg == "" {
		bg = T.Background
	}
	resizable := true
	if r, ok := p["resizable"].(bool); ok {
		resizable = r
	}
	position := p["position"]
	if position == nil {
		position = "center"
	}
	limit := func(name string, least, most float64) (float64, bool) {
		v, ok := p[name]
		if !ok || v == nil {
			return 0, false
		}
		f, isNum := num(v)
		if !isNum || !(f >= least && f <= most) {
			panic(fmt.Sprintf("tarve: Window %s must be a number from %v to %v", name, least, most))
		}
		return f, true
	}
	maxWidth, hasMaxWidth := limit("maxWidth", 1, 32767)
	maxHeight, hasMaxHeight := limit("maxHeight", 1, 32767)
	// The default minimum never exceeds the requested size (a small widget stays small) or the maximum.
	minWidth, minHeight := min(780, width), min(580, height)
	if hasMaxWidth {
		minWidth = min(minWidth, maxWidth)
	}
	if hasMaxHeight {
		minHeight = min(minHeight, maxHeight)
	}
	c.window = S{"title": title, "width": width, "height": height,
		"minWidth": numOr(p, "minWidth", minWidth), "minHeight": numOr(p, "minHeight", minHeight),
		"background": resolveStyleString("background", bg, c.theme), "decorations": !truthy(p["frameless"]), "resizable": resizable,
		"position": position, "debug": c.debug, "visible": c.visible}
	if hasMaxWidth {
		if maxWidth < fnum(c.window["minWidth"]) {
			panic("tarve: Window maxWidth must not be below minWidth")
		}
		c.window["maxWidth"] = maxWidth
	}
	if hasMaxHeight {
		if maxHeight < fnum(c.window["minHeight"]) {
			panic("tarve: Window maxHeight must not be below minHeight")
		}
		c.window["maxHeight"] = maxHeight
	}
	if ratio, ok := limit("aspectRatio", 0.01, 100); ok {
		c.window["aspectRatio"] = ratio
	}
	if zoom, ok := limit("zoom", 0.25, 5); ok && zoom != 1 {
		c.window["zoom"] = zoom
	}
	for _, flag := range []string{"clickThrough", "contentProtection", "allWorkspaces", "zoomShortcuts"} {
		if truthy(p[flag]) {
			c.window[flag] = true
		}
	}
	if l := str(p, "level"); l != "" && l != "normal" {
		c.window["level"] = l
	}
	if truthy(p["maximized"]) {
		c.window["maximized"] = true
	}
	if truthy(p["skipTaskbar"]) {
		c.window["skipTaskbar"] = true
	}
	if a := str(p, "activation"); a == "never" || a == "whileEditing" {
		c.window["activation"] = a
	}
	if ch := str(p, "chrome"); ch == "none" || ch == "roundSmall" {
		c.window["chrome"] = ch
	}
	// As the `dark` variant: a dark theme is what `prefers-color-scheme` in SVGs reads.
	if l := luminance(c.theme.Colors["background"]); l >= 0 && l < 0.5 {
		c.window["colorScheme"] = "dark"
	}
	backdrop, ok := asMap(p["backdrop"])
	if !ok {
		backdrop = map[string]any{"material": p["backdrop"]}
	}
	material, _ := backdrop["material"].(string)
	if material != "" && material != "none" {
		c.window["backdrop"] = material
	}
	keep := truthy(backdrop["keepWhenInactive"])
	if keep {
		if material != "acrylic" {
			panic(`tarve: Window backdrop keepWhenInactive needs material "acrylic" (blur always stays; mica cannot)`)
		}
		c.window["backdropKeepInactive"] = true
	}
	if tint, ok := backdrop["tint"].(string); ok {
		if !(material == "acrylic" && keep) {
			panic(`tarve: Window backdrop tint applies to "acrylic" with keepWhenInactive; tint "blur" with an alpha window background, and the system Mica and Acrylic choose their own`)
		}
		c.window["backdropTint"] = resolveStyleString("background", tint, c.theme)
	}
}

func focusOutlineOverrides(v any) S {
	m, _ := asMap(v)
	out := S{}
	for _, k := range []string{"outlineWidth", "outlineColor", "outlineOffset", "outlineRadius", "outlineStyle"} {
		if m[k] != nil {
			out[k] = m[k]
		}
	}
	return out
}

func orString(v any, fallback string) string {
	if s, ok := v.(string); ok && s != "" {
		return s
	}
	return fallback
}

var remoteURL = regexp.MustCompile(`(?i)^https?://`)

func nativeAssetPath(src string) string {
	if remoteURL.MatchString(src) {
		return src
	}
	if abs, err := filepath.Abs(src); err == nil {
		return abs
	}
	return src
}

// plainText joins string and number children, or reports false when an element is among them.
func plainText(children Child) (string, bool) {
	switch v := children.(type) {
	case nil, bool:
		return "", true
	case string:
		return strings.ReplaceAll(strings.ReplaceAll(v, "\r\n", "\n"), "\r", "\n"), true
	case []Child:
		var b strings.Builder
		for _, c := range v {
			s, ok := plainText(c)
			if !ok {
				return "", false
			}
			b.WriteString(s)
		}
		return b.String(), true
	}
	if s, ok := jsString(children); ok {
		return s, true
	}
	return "", false
}

func needsCollapse(s string) bool {
	for i := 0; i < len(s); i++ {
		switch s[i] {
		case '\t', '\n', '\f':
			return true
		case ' ':
			if i+1 < len(s) && s[i+1] == ' ' {
				return true
			}
		}
	}
	return false
}

var whiteSpaces = regexp.MustCompile("[ \t\n\f]+")

// textContent is the text of a button's children.
func textContent(children Child) string {
	switch v := children.(type) {
	case nil, bool:
		return ""
	case []Child:
		var b strings.Builder
		for _, c := range v {
			b.WriteString(textContent(c))
		}
		return b.String()
	case *VNode:
		if v == nil {
			return ""
		}
		return textContent(v.Props["children"])
	}
	s, _ := jsString(children)
	return s
}
